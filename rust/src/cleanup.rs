//! PC 정리: 정해진 캐시/임시 폴더의 크기 계산과 삭제, 메모리 정리.
use crate::{paths, win};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::ProcessStatus::{EmptyWorkingSet, EnumProcesses};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA};

pub struct FolderSpec {
    pub korean: &'static str,
    pub english: &'static str,
    pub description_ko: &'static str,
    pub description_en: &'static str,
    pub folders: Vec<PathBuf>,
    /// 이 시간보다 오래된 파일만.
    pub older_than: Option<Duration>,
    pub file_prefixes: &'static [&'static str],
    pub skip_top_level: &'static [&'static str],
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Totals {
    pub bytes: u64,
    pub files: u64,
    pub skipped: u64,
}

fn env_path(name: &str, parts: &[&str]) -> Option<PathBuf> {
    let base = std::env::var_os(name).filter(|v| !v.is_empty())?;
    Some(parts.iter().fold(PathBuf::from(base), |p, s| p.join(s)))
}

pub fn folder_specs() -> Vec<FolderSpec> {
    let day = Some(Duration::from_secs(24 * 60 * 60));
    let local = |p: &[&str]| env_path("LOCALAPPDATA", p);
    let common = |p: &[&str]| env_path("ProgramData", p);
    let windows = |p: &[&str]| env_path("SystemRoot", p);
    let spec = |korean, english, description_ko, description_en, folders: Vec<Option<PathBuf>>, older_than| FolderSpec {
        korean,
        english,
        description_ko,
        description_en,
        folders: folders.into_iter().flatten().collect(),
        older_than,
        file_prefixes: &[],
        skip_top_level: &[],
    };
    let mut user_temp = spec(
        "사용자 임시 파일",
        "User temp files",
        "프로그램이 만들어 두고 지우지 않은 임시 파일(최근 24시간 안에 바뀐 파일은 남김)",
        "Leftover temp files from programs (files changed in the last 24 hours are kept)",
        vec![Some(std::env::temp_dir())],
        day,
    );
    user_temp.skip_top_level = &[".net"];
    let mut thumbnails = spec(
        "썸네일 캐시",
        "Thumbnail cache",
        "탐색기 미리 보기 그림 캐시(다시 열면 자동으로 만들어짐)",
        "Explorer thumbnail cache (rebuilt automatically when folders are opened)",
        vec![local(&["Microsoft", "Windows", "Explorer"])],
        None,
    );
    thumbnails.file_prefixes = &["thumbcache_", "iconcache_"];
    vec![
        user_temp,
        spec(
            "Windows 임시 파일",
            "Windows temp files",
            "Windows 폴더의 임시 파일(최근 24시간 안에 바뀐 파일은 남김)",
            "Temp files in the Windows folder (files changed in the last 24 hours are kept)",
            vec![windows(&["Temp"])],
            day,
        ),
        spec(
            "Windows 업데이트 내려받은 파일",
            "Windows Update downloads",
            "업데이트 설치 파일 캐시(최근 24시간 안에 바뀐 파일은 남김, 필요하면 Windows가 다시 내려받음)",
            "Cached update installers (files changed in the last 24 hours are kept; Windows downloads them again if needed)",
            vec![windows(&["SoftwareDistribution", "Download"])],
            day,
        ),
        thumbnails,
        spec(
            "인터넷 임시 파일",
            "Internet temporary files",
            "Windows 인터넷 구성 요소가 저장한 임시 파일",
            "Temporary files stored by Windows internet components",
            vec![local(&["Microsoft", "Windows", "INetCache"])],
            None,
        ),
        spec(
            "오류 보고서와 충돌 덤프",
            "Error reports and crash dumps",
            "프로그램이 멈췄을 때 남은 보고서와 덤프 파일",
            "Reports and dump files left after program crashes",
            vec![
                local(&["Microsoft", "Windows", "WER"]),
                common(&["Microsoft", "Windows", "WER", "ReportArchive"]),
                common(&["Microsoft", "Windows", "WER", "ReportQueue"]),
                local(&["CrashDumps"]),
            ],
            None,
        ),
        spec(
            "그래픽 셰이더 캐시",
            "Graphics shader cache",
            "DirectX가 저장한 셰이더 캐시(게임/앱이 다시 만들며 처음 한 번 조금 느릴 수 있음)",
            "Shader cache stored by DirectX (apps rebuild it, the first run may be a bit slower)",
            vec![local(&["D3DSCache"])],
            None,
        ),
    ]
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_attributes() & paths::ATTR_REPARSE != 0
}

/// 드라이브 루트, 링크, 그리고 사용자/시스템의 중요한 폴더(또는 그 상위)는 지우지 않는다.
pub fn is_safe_root(folder: &Path) -> bool {
    let Some(full) = paths::normalize(&folder.to_string_lossy()) else { return false };
    let full = full.trim_end_matches('\\').to_uppercase();
    if full.len() < paths::root_len(&format!("{full}\\")) {
        return false;
    }
    match std::fs::symlink_metadata(folder) {
        Ok(m) if !is_link(&m) => {}
        _ => return false,
    }
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    let profile = win::user_profile();
    let protected = [
        var("SystemRoot"),
        profile.clone(),
        paths::join(&profile, "Documents"),
        win::desktop_folder(),
        var("ProgramFiles"),
        win::downloads_folder(),
    ];
    !protected.iter().filter(|p| !p.is_empty()).any(|p| {
        let p = p.trim_end_matches('\\').to_uppercase();
        p == full || p.starts_with(&format!("{full}\\"))
    })
}

fn visit(dir: &Path, is_root: bool, spec: &FolderSpec, cutoff: Option<SystemTime>, delete: bool, totals: &mut Totals, cancel: &AtomicBool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let entries: Vec<_> = entries.flatten().collect();
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // symlink_metadata를 다시 읽는다: 열거한 뒤 링크로 바뀌었을 수 있다.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        if is_link(&meta) || (is_root && spec.skip_top_level.iter().any(|s| s.eq_ignore_ascii_case(&name))) {
            continue;
        }
        let old_enough = |m: &std::fs::Metadata| cutoff.is_none_or(|c| m.modified().is_ok_and(|t| t < c));
        if meta.is_dir() {
            let old = old_enough(&meta);
            visit(&entry.path(), false, spec, cutoff, delete, totals, cancel);
            if delete && spec.file_prefixes.is_empty() && old {
                let _ = std::fs::remove_dir(entry.path()); // 비어 있을 때만 성공한다.
            }
            continue;
        }
        let lower = name.to_lowercase();
        if !old_enough(&meta) || !(spec.file_prefixes.is_empty() || spec.file_prefixes.iter().any(|p| lower.starts_with(p))) {
            continue;
        }
        if !delete || delete_file(&entry.path(), &meta) {
            totals.bytes += meta.len();
            totals.files += 1;
        } else {
            totals.skipped += 1;
        }
    }
}

fn delete_file(path: &Path, meta: &std::fs::Metadata) -> bool {
    let mut permissions = meta.permissions();
    let read_only = permissions.readonly();
    if read_only {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        if std::fs::set_permissions(path, permissions.clone()).is_err() {
            return false;
        }
    }
    if std::fs::remove_file(path).is_ok() {
        return true;
    }
    if read_only {
        permissions.set_readonly(true); // 못 지웠으면 속성을 원래대로.
        let _ = std::fs::set_permissions(path, permissions);
    }
    false
}

/// delete가 false면 크기만 센다.
pub fn run(spec: &FolderSpec, delete: bool, cancel: &AtomicBool) -> Totals {
    let mut totals = Totals::default();
    let cutoff = spec.older_than.and_then(|age| SystemTime::now().checked_sub(age));
    for folder in &spec.folders {
        if folder.is_dir() && is_safe_root(folder) {
            visit(folder, true, spec, cutoff, delete, &mut totals, cancel);
        }
    }
    totals
}

/// 다른 프로세스들의 작업 집합을 비운다. 성공한 프로세스 수.
pub fn trim_memory(cancel: &AtomicBool) -> usize {
    let mut ids = vec![0u32; 8192];
    let mut bytes = 0;
    if unsafe { EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut bytes) }.is_err() {
        return 0;
    }
    let own = unsafe { GetCurrentProcessId() };
    ids.iter()
        .take(bytes as usize / 4)
        .filter(|id| **id != 0 && **id != own)
        .take_while(|_| !cancel.load(Ordering::Relaxed))
        .filter(|id| unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, false, **id) else { return false };
            let ok = EmptyWorkingSet(handle).is_ok();
            let _ = CloseHandle(handle);
            ok
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::tests::temp_dir;

    #[test]
    fn protected_roots_are_refused() {
        assert!(!is_safe_root(Path::new(r"C:\")));
        assert!(!is_safe_root(Path::new(r"C:\Users")));
        assert!(!is_safe_root(Path::new(&win::user_profile())));
        assert!(!is_safe_root(Path::new(r"C:\Windows")));
    }

    #[test]
    fn cleans_only_inside_and_skips_links() {
        let dir = temp_dir("cleanup");
        let target = dir.join("target");
        let outside = dir.join("outside");
        std::fs::create_dir_all(target.join("sub")).unwrap();
        std::fs::create_dir_all(target.join(".net")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(target.join("sub").join("a.tmp"), "12345").unwrap();
        std::fs::write(target.join(".net").join("keep"), "1").unwrap();
        std::fs::write(outside.join("keep"), "1").unwrap();
        let link = target.join("link");
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &link.to_string_lossy(), &outside.to_string_lossy()])
            .output()
            .unwrap();
        assert!(ok.status.success());

        let spec = FolderSpec {
            korean: "",
            english: "",
            description_ko: "",
            description_en: "",
            folders: vec![target.clone()],
            older_than: None,
            file_prefixes: &[],
            skip_top_level: &[".net"],
        };
        let no = AtomicBool::new(false);
        assert_eq!(run(&spec, false, &no).bytes, 5);
        assert_eq!(run(&spec, true, &no).files, 1);
        assert!(!target.join("sub").exists());
        assert!(target.join(".net").join("keep").exists());
        assert!(outside.join("keep").exists());
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(dir);
    }
}
