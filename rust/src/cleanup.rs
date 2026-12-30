//! PC 정리: 정해진 캐시/임시 폴더의 크기 계산과 삭제, 메모리 정리.
use crate::{paths, win};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_INFO_EX,
    FILE_DISPOSITION_INFO_EX_FLAGS, FileDispositionInfoEx, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    FileDispositionInfo,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
};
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

fn under(base: Option<String>, parts: &[&str]) -> Option<PathBuf> {
    Some(parts.iter().fold(PathBuf::from(base?), |p, s| p.join(s)))
}

pub fn folder_specs() -> Vec<FolderSpec> {
    let day = Some(Duration::from_secs(24 * 60 * 60));
    let local = |p: &[&str]| under(win::known_folder(&FOLDERID_LocalAppData), p);
    let common = |p: &[&str]| under(win::known_folder(&FOLDERID_ProgramData), p);
    let windows = |p: &[&str]| under(Some(win::windows_directory()), p);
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
        vec![local(&["Temp"])],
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
    let known = |id| win::known_folder(id).unwrap_or_default();
    let profile = win::user_profile();
    let protected = [
        win::windows_directory(),
        known(&FOLDERID_ProgramData),
        known(&FOLDERID_ProgramFiles),
        known(&FOLDERID_ProgramFilesX86),
        profile.clone(),
        known(&FOLDERID_Documents),
        win::desktop_folder(),
        win::downloads_folder(),
    ];
    !protected.iter().filter(|p| !p.is_empty()).any(|p| {
        let p = p.trim_end_matches('\\').to_uppercase();
        p == full || p.starts_with(&format!("{full}\\"))
    })
}

fn visit(root: &str, dir: &Path, spec: &FolderSpec, cutoff: Option<SystemTime>, delete: bool, totals: &mut Totals, cancel: &AtomicBool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let entries: Vec<_> = entries.flatten().collect();
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // symlink_metadata를 다시 읽는다: 열거한 뒤 링크로 바뀌었을 수 있다.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        if is_link(&meta) || (dir == Path::new(root) && spec.skip_top_level.iter().any(|s| s.eq_ignore_ascii_case(&name))) {
            continue;
        }
        let old_enough = |m: &std::fs::Metadata| cutoff.is_none_or(|c| m.modified().is_ok_and(|t| t < c));
        if meta.is_dir() {
            let old = old_enough(&meta);
            visit(root, &entry.path(), spec, cutoff, delete, totals, cancel);
            if delete && spec.file_prefixes.is_empty() && old {
                delete_inside(root, &entry.path()); // 폴더는 비어 있을 때만 지워진다.
            }
            continue;
        }
        let lower = name.to_lowercase();
        if !old_enough(&meta) || !(spec.file_prefixes.is_empty() || spec.file_prefixes.iter().any(|p| lower.starts_with(p))) {
            continue;
        }
        if !delete || delete_inside(root, &entry.path()) {
            totals.bytes += meta.len();
            totals.files += 1;
        } else {
            totals.skipped += 1;
        }
    }
}

/// 열거한 뒤 상위 폴더가 정션으로 바뀔 수 있으므로, 연 핸들이 root 안에 있는지 확인하고 그 핸들로 지운다.
fn delete_inside(root: &str, path: &Path) -> bool {
    delete_handle_inside(root, path, false)
}

/// allow_link면 reparse point 자체(파일 링크, 클라우드 파일)도 지운다. 가리키는 대상은 건드리지 않는다.
pub fn delete_handle_inside(root: &str, path: &Path, allow_link: bool) -> bool {
    const DELETE: u32 = 0x0001_0000;
    const READ_ATTRIBUTES: u32 = 0x80;
    const WRITE_ATTRIBUTES: u32 = 0x100;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    if crate::fileops::check_exact_path(&path.to_string_lossy()).is_err() {
        return false;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .access_mode(DELETE | READ_ATTRIBUTES | WRITE_ATTRIBUTES)
        .share_mode(7)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)
    else {
        return false;
    };
    let inside = paths::final_path(&file).is_some_and(|p| p.to_uppercase().starts_with(&format!("{}\\", root.to_uppercase())));
    if !inside || !file.metadata().is_ok_and(|m| allow_link || !is_link(&m)) {
        return false;
    }
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0),
    };
    let posix = unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    posix.is_ok() || delete_on_close(&file)
}

/// FAT/exFAT나 일부 네트워크 드라이브는 위 방식을 지원하지 않는다. 같은 핸들에 예전 방식으로 표시한다.
fn delete_on_close(file: &std::fs::File) -> bool {
    let Ok(meta) = file.metadata() else { return false };
    let mut permissions = meta.permissions();
    let readonly = permissions.readonly();
    if readonly {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        if file.set_permissions(permissions.clone()).is_err() {
            return false;
        }
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    let done = unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .is_ok();
    if !done && readonly {
        permissions.set_readonly(true);
        let _ = file.set_permissions(permissions);
    }
    done
}

/// delete가 false면 크기만 센다.
pub fn run(spec: &FolderSpec, delete: bool, cancel: &AtomicBool) -> Totals {
    let mut totals = Totals::default();
    let cutoff = spec.older_than.and_then(|age| SystemTime::now().checked_sub(age));
    for folder in &spec.folders {
        if !folder.is_dir() || !is_safe_root(folder) {
            continue;
        }
        // 중간 폴더가 정션이면 다른 곳을 지우게 되므로 건너뛴다.
        let root = folder.to_string_lossy().trim_end_matches('\\').to_string();
        let real = paths::real_path(&root);
        if real.trim_end_matches('\\').eq_ignore_ascii_case(&root) {
            visit(&root, folder, spec, cutoff, delete, &mut totals, cancel);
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
    fn delete_refuses_what_a_junction_leads_outside() {
        let dir = temp_dir("cleanjunction");
        let root = paths::real_path(&dir.join("root").to_string_lossy());
        std::fs::create_dir_all(&root).unwrap();
        let root = paths::real_path(&root);
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("outside").join("keep"), "1").unwrap();
        let link = Path::new(&root).join("swapped");
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &link.to_string_lossy(), &dir.join("outside").to_string_lossy()])
            .output()
            .unwrap();
        assert!(ok.status.success());
        assert!(!delete_inside(&root, &link.join("keep")));
        assert!(dir.join("outside").join("keep").exists());

        let readonly = Path::new(&root).join("r.tmp");
        std::fs::write(&readonly, "1").unwrap();
        let mut permissions = std::fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&readonly, permissions).unwrap();
        assert!(delete_inside(&root, &readonly));
        assert!(!readonly.exists());
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(dir);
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
