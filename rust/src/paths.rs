//! 경로 정규화, 안전한 파일 쓰기, 네트워크 경로 확인, 탐색기↔터미널 경로 동기화 판단.
use std::os::windows::io::AsRawHandle;
use crate::loc;
use crate::logger;
use crate::settings::SyncMode;
use std::collections::HashMap;
use std::io::{self, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetFinalPathNameByHandleW, GETFINALPATHNAMEBYHANDLE_FLAGS};

pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE: u32 = 0x400;
const UNC_CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const UNREACHABLE_MEMORY: Duration = Duration::from_secs(30);

/// 루트("C:\", "\\서버\공유")의 길이(바이트). 루트가 없으면 0.
pub fn root_len(path: &str) -> usize {
    let b = path.as_bytes();
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return 8 + unc_root_len(rest);
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return 4 + root_len(rest);
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        return 2 + unc_root_len(rest);
    }
    if b.len() >= 2 && b[1] == b':' {
        return if b.len() >= 3 && (b[2] == b'\\' || b[2] == b'/') { 3 } else { 2 };
    }
    usize::from(!b.is_empty() && (b[0] == b'\\' || b[0] == b'/'))
}

fn unc_root_len(rest: &str) -> usize {
    let mut parts = 0;
    for (i, c) in rest.char_indices() {
        if c == '\\' {
            parts += 1;
            if parts == 2 {
                return i;
            }
        }
    }
    rest.len()
}

/// 입력 문자열을 절대 경로로 정리한다. 형식이 잘못되었으면 None.
pub fn normalize(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let checked = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    if checked.contains(['<', '>', '|', '*', '?', '"', '\0']) {
        return None;
    }
    let mut full = std::path::absolute(trimmed).ok()?.to_string_lossy().into_owned();
    let root = root_len(&full);
    if full.len() > root {
        let kept = full.trim_end_matches(['\\', '/']).len().max(root);
        full.truncate(kept);
    }
    if full.len() >= 2 && full.as_bytes()[1] == b':' && full.as_bytes()[0].is_ascii_lowercase() {
        full[..1].make_ascii_uppercase();
    }
    Some(full)
}

/// Windows 방식 대소문자 무시 비교.
pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_uppercase).eq(b.chars().flat_map(char::to_uppercase))
}

pub fn are_same(a: &str, b: &str) -> bool {
    matches!((normalize(a), normalize(b)), (Some(a), Some(b)) if eq_ignore_case(&a, &b))
}

/// 상위 폴더. 루트면 None.
pub fn parent(path: &str) -> Option<String> {
    let root = root_len(path);
    if path.len() <= root {
        return None;
    }
    let cut = path.trim_end_matches('\\').rfind('\\')?;
    Some(path[..cut.max(root).min(path.len())].to_string())
}

/// 마지막 이름. 루트면 경로 전체.
pub fn leaf(path: &str) -> &str {
    if path.len() <= root_len(path) {
        return path;
    }
    let t = path.trim_end_matches('\\');
    t.rsplit(['\\', '/']).next().filter(|s| !s.is_empty()).unwrap_or(path)
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
}

pub fn is_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & ATTR_REPARSE != 0)
}

/// 임시 파일에 쓰고 이름을 바꿔 교체한다. 링크인 폴더에는 쓰지 않는다.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent()
        && is_reparse_point(dir)
    {
        return Err(io::Error::other(format!("폴더가 링크라서 쓰지 않습니다: {}", dir.display())));
    }
    let nanos = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or(0);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.{nanos:x}.tmp", std::process::id()));
    let tmp = PathBuf::from(name);
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn is_unc(path: &str) -> bool {
    (path.starts_with(r"\\") && !path.starts_with(r"\\?\")) || path.to_ascii_uppercase().starts_with(r"\\?\UNC\")
}

pub fn unc_share_root(path: &str) -> Option<String> {
    if !path.starts_with(r"\\") || path.starts_with(r"\\?\") {
        return None;
    }
    let mut parts = path[2..].split('\\').filter(|s| !s.is_empty());
    Some(format!(r"\\{}\{}", parts.next()?, parts.next()?))
}

pub fn is_network_path(path: &str) -> bool {
    if is_unc(path) {
        return true;
    }
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let root = windows::core::HSTRING::from(format!("{}:\\", b[0] as char));
        return unsafe { GetDriveTypeW(&root) } == 4; // DRIVE_REMOTE
    }
    false
}

static UNREACHABLE: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// 폴더가 있는지 확인하되 시간 제한을 둔다. 답이 없던 서버는 잠시 다시 묻지 않는다.
pub fn dir_exists_with_timeout(path: &str, timeout: Duration) -> bool {
    let server = path[..root_len(path)].to_uppercase();
    if UNREACHABLE.lock().unwrap().get(&server).is_some_and(|until| Instant::now() < *until) {
        return false;
    }
    let (tx, rx) = mpsc::channel();
    let owned = path.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(Path::new(&owned).is_dir());
    });
    rx.recv_timeout(timeout).unwrap_or_else(|_| {
        UNREACHABLE.lock().unwrap().insert(server, Instant::now() + UNREACHABLE_MEMORY);
        false
    })
}

/// 네트워크면 시간 제한을 두고, 아니면 바로 확인한다.
pub fn dir_exists(path: &str) -> bool {
    if is_network_path(path) { dir_exists_with_timeout(path, UNC_CHECK_TIMEOUT) } else { Path::new(path).is_dir() }
}

/// 링크(정션/심볼릭)를 모두 푼 실제 경로. 열 수 없으면 절대 경로 그대로.
pub fn real_path(path: &str) -> String {
    let full = normalize(path).unwrap_or_else(|| path.to_string());
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let Ok(file) = std::fs::OpenOptions::new().access_mode(0).share_mode(7).custom_flags(BACKUP_SEMANTICS).open(&full) else {
        return full;
    };
    final_path(&file).unwrap_or(full)
}

/// 열린 핸들이 실제로 가리키는 경로(정션/링크를 모두 푼 결과).
pub fn final_path(file: &std::fs::File) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let result = String::from_utf16_lossy(&buf[..n]);
    if let Some(unc) = result.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    Some(result.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(result))
}

/// 동기화 판단 결과. 호출 측(화면)이 대상에 전달한다.
#[derive(PartialEq, Debug)]
pub enum SyncDecision {
    /// 대상에 이 경로로 이동을 요청한다.
    Deliver(String),
    /// 사용자에게 알릴 경고.
    Warn(String),
    Ignore,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Direction {
    ExplorerToTerminal,
    TerminalToExplorer,
}

/// 한쪽 경로 변경을 다른 쪽에 전달할지 판단한다(루프 방지: 동기화로 생긴 변경은 다시 전달하지 않는다).
pub fn decide_sync(mode: SyncMode, direction: Direction, path: &str, from_sync: bool, target_current: Option<&str>) -> SyncDecision {
    let allowed = match direction {
        Direction::ExplorerToTerminal => matches!(mode, SyncMode::Bidirectional | SyncMode::ExplorerToTerminal),
        Direction::TerminalToExplorer => matches!(mode, SyncMode::Bidirectional | SyncMode::TerminalToExplorer),
    };
    if from_sync || !allowed {
        logger::info(format!("sync {direction:?} 무시: {} ({path})", if from_sync { "동기화로 발생한 변경" } else { "모드" }));
        return SyncDecision::Ignore;
    }
    let Some(normalized) = normalize(path).filter(|p| dir_exists(p)) else {
        logger::warn(format!("sync {direction:?} 실패: 경로 없음 ({path})"));
        return SyncDecision::Warn(loc::ts(
            format!("폴더를 찾을 수 없어 동기화하지 않았습니다: {path}"),
            format!("Not synced because the folder could not be found: {path}"),
        ));
    };
    if target_current.is_some_and(|c| are_same(c, &normalized)) {
        return SyncDecision::Ignore;
    }
    SyncDecision::Deliver(normalized)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("pathdock-test-{tag}-{}-{nanos:x}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn normalize_cases() {
        assert_eq!(normalize(r#"  "c:\Windows\"  "#).as_deref(), Some(r"C:\Windows"));
        assert_eq!(normalize(r"c:\").as_deref(), Some(r"C:\"));
        assert_eq!(normalize(r"C:\a\..\b").as_deref(), Some(r"C:\b"));
        assert_eq!(normalize("C:\\a|b"), None);
        assert_eq!(normalize("   "), None);
    }

    #[test]
    fn parent_and_leaf() {
        assert_eq!(parent(r"C:\a\b").as_deref(), Some(r"C:\a"));
        assert_eq!(parent(r"C:\a").as_deref(), Some(r"C:\"));
        assert_eq!(parent(r"C:\"), None);
        assert_eq!(parent(r"\\srv\share\x").as_deref(), Some(r"\\srv\share"));
        assert_eq!(parent(r"\\srv\share"), None);
        assert_eq!(leaf(r"C:\a\b"), "b");
        assert_eq!(leaf(r"C:\"), r"C:\");
    }

    #[test]
    fn sync_rules() {
        let dir = temp_dir("sync");
        let d = dir.to_string_lossy().into_owned();
        let go = |mode, from_sync, cur: Option<&str>| decide_sync(mode, Direction::ExplorerToTerminal, &d, from_sync, cur);
        assert!(matches!(go(SyncMode::Bidirectional, false, None), SyncDecision::Deliver(_)));
        assert_eq!(go(SyncMode::Bidirectional, true, None), SyncDecision::Ignore);
        assert_eq!(go(SyncMode::TerminalToExplorer, false, None), SyncDecision::Ignore);
        assert_eq!(go(SyncMode::Off, false, None), SyncDecision::Ignore);
        assert_eq!(go(SyncMode::Bidirectional, false, Some(&d.to_uppercase())), SyncDecision::Ignore);
        let missing = join(&d, "none");
        let r = decide_sync(SyncMode::Bidirectional, Direction::TerminalToExplorer, &missing, false, None);
        assert!(matches!(r, SyncDecision::Warn(_)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
