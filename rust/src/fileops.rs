//! 파일 조작: 이름 검사/변경, 새 폴더, 복사/이동(진행률·취소), 휴지통 삭제, 끌어 놓기 규칙.
//! 링크(정션/심볼릭 링크)인 폴더는 따라가지 않는다. 호출 스레드 제한은 없고, 오래 걸리는 작업은 UI 스레드 밖에서 부른다.
use crate::explorer::{DriveKind, drive_kind};
use crate::{loc, paths};
use std::ffi::c_void;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Storage::FileSystem::{
    COPYPROGRESSROUTINE_PROGRESS, CopyFileExW, LPPROGRESS_ROUTINE_CALLBACK_REASON, MoveFileExW, MOVE_FILE_FLAGS,
};
use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW};
use windows::Win32::Foundation::HANDLE;
use windows::core::{HSTRING, PCWSTR};

fn err(korean: impl Into<String>, english: impl Into<String>) -> io::Error {
    io::Error::other(loc::ts(korean.into(), english.into()))
}

fn cancelled() -> io::Error {
    io::Error::from(io::ErrorKind::Interrupted)
}

pub fn is_cancelled(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Interrupted
}

/// 이름을 쓸 수 없는 이유. 쓸 수 있으면 None.
pub fn validate_name(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some(loc::t("이름을 입력하세요.", "Enter a name."));
    }
    if name == "." || name == ".." {
        return Some(loc::t("사용할 수 없는 이름입니다.", "This name cannot be used."));
    }
    if name.chars().any(|c| c < ' ' || "\\/:*?\"<>|".contains(c)) {
        return Some(loc::t(
            "이름에 \\ / : * ? \" < > | 문자는 쓸 수 없습니다.",
            "A name cannot contain any of these characters: \\ / : * ? \" < > |",
        ));
    }
    if name.ends_with(['.', ' ']) {
        return Some(loc::t("이름은 마침표나 공백으로 끝날 수 없습니다.", "A name cannot end with a period or a space."));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9');
    if numbered || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return Some(loc::t(
            "Windows 예약 이름(CON, PRN, AUX, NUL, COM1~9, LPT1~9)은 쓸 수 없습니다.",
            "Windows reserved names (CON, PRN, AUX, NUL, COM1-9, LPT1-9) cannot be used.",
        ));
    }
    None
}

fn exists(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn not_found() -> io::Error {
    err("대상을 찾을 수 없습니다.", "The item could not be found.")
}

/// 덮어쓰지 않는 이름 바꾸기(std::fs::rename은 기존 파일을 덮어쓴다).
fn move_no_replace(from: &str, to: &str) -> io::Result<()> {
    unsafe { MoveFileExW(&HSTRING::from(from), &HSTRING::from(to), MOVE_FILE_FLAGS(0)) }.map_err(io::Error::from)
}

pub fn rename(path: &str, new_name: &str) -> io::Result<String> {
    if let Some(e) = validate_name(new_name) {
        return Err(io::Error::other(e));
    }
    check_exact_path(path)?;
    let parent = paths::parent(path).ok_or_else(|| err("루트는 이름을 바꿀 수 없습니다.", "A root folder cannot be renamed."))?;
    let target = paths::join(&parent, new_name);
    if !exists(path) {
        return Err(not_found());
    }
    if path == target {
        return Ok(target);
    }
    if paths::eq_ignore_case(path, &target) {
        // 대소문자만 바꾸는 경우: 임시 이름을 거친다.
        let nanos = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or(0);
        let temp = paths::join(&parent, &format!("~pd_{nanos:x}"));
        move_no_replace(path, &temp)?;
        if let Err(e) = move_no_replace(&temp, &target) {
            let _ = move_no_replace(&temp, path);
            return Err(e);
        }
    } else {
        if exists(&target) {
            return Err(err(format!("같은 이름이 이미 있습니다: {new_name}"), format!("An item with the same name already exists: {new_name}")));
        }
        move_no_replace(path, &target)?;
    }
    Ok(target)
}

pub fn create_folder(parent: &str, name: &str) -> io::Result<String> {
    if let Some(e) = validate_name(name) {
        return Err(io::Error::other(e));
    }
    let target = paths::join(parent, name);
    if exists(&target) {
        return Err(err(format!("같은 이름이 이미 있습니다: {name}"), format!("An item with the same name already exists: {name}")));
    }
    std::fs::create_dir(&target)?;
    Ok(target)
}

pub fn suggest_new_folder_name(parent: &str) -> String {
    let base = loc::t("새 폴더", "New folder");
    let mut name = base.to_string();
    let mut n = 2;
    while exists(&paths::join(parent, &name)) {
        name = format!("{base} ({n})");
        n += 1;
    }
    name
}

/// 대상 폴더에 같은 이름이 있으면 "이름 - 복사 (n).ext".
pub fn unique_target(dest: &str, name: &str, is_dir: bool) -> String {
    let target = paths::join(dest, name);
    if !exists(&target) {
        return target;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if !is_dir && i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let copy = loc::t("복사", "Copy");
    (1..)
        .map(|n| {
            let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
            paths::join(dest, &format!("{stem} - {copy}{suffix}{ext}"))
        })
        .find(|c| !exists(c))
        .expect("unbounded")
}

/// path가 folder 자신이거나 그 안인지(링크를 푼 실제 위치로 비교).
pub fn is_inside(path: &str, folder: &str) -> bool {
    let p = paths::real_path(path).trim_end_matches('\\').to_uppercase();
    let f = paths::real_path(folder).trim_end_matches('\\').to_uppercase();
    p == f || p.starts_with(&format!("{f}\\"))
}

struct CopyState<'a> {
    reported: i64,
    progress: &'a mut dyn FnMut(u64),
    cancel: &'a AtomicBool,
}

unsafe extern "system" fn copy_callback(
    _total: i64,
    transferred: i64,
    _stream_size: i64,
    _stream_transferred: i64,
    _stream: u32,
    _reason: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _source: HANDLE,
    _destination: HANDLE,
    data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    let state = unsafe { &mut *(data as *mut CopyState) };
    let delta = transferred - state.reported;
    if delta > 0 {
        state.reported = transferred;
        (state.progress)(delta as u64);
    }
    // 1 = PROGRESS_CANCEL(반쯤 만든 파일은 Windows가 지운다).
    COPYPROGRESSROUTINE_PROGRESS(u32::from(state.cancel.load(Ordering::Relaxed)))
}

/// Windows는 끝의 점과 공백을 떼고 해석해, 그런 이름에 작업하면 옆의 다른 항목에 적용된다.
pub fn check_exact_path(path: &str) -> io::Result<()> {
    let odd = path.split('\\').any(|part| part != "." && part != ".." && (part.ends_with('.') || part.ends_with(' ')));
    if odd {
        return Err(err(
            format!("이름이 점이나 공백으로 끝나는 항목은 다른 항목과 혼동될 수 있어 작업하지 않습니다: {path}"),
            format!("Names ending in a dot or space can be mistaken for another item, so nothing was done: {path}"),
        ));
    }
    Ok(())
}

/// 파일 하나 복사. CopyFileExW는 속성, 수정 시각, 대체 데이터 스트림(Zone.Identifier 포함)을 함께 옮긴다.
fn copy_file(source: &str, target: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    const FAIL_IF_EXISTS: u32 = 0x1;
    let mut state = CopyState { reported: 0, progress, cancel };
    let result = unsafe {
        CopyFileExW(
            &HSTRING::from(source),
            &HSTRING::from(target),
            Some(copy_callback),
            Some(&mut state as *mut _ as *const c_void),
            None,
            windows::Win32::Storage::FileSystem::COPYFILE_FLAGS(FAIL_IF_EXISTS),
        )
    };
    match result {
        Ok(()) => Ok(()),
        Err(_) if cancel.load(Ordering::Relaxed) => Err(cancelled()),
        Err(e) => Err(e.into()),
    }
}

/// 복사한 원본. 이동에서는 여기에 적힌 것만, 그 뒤 바뀌지 않았을 때 지운다.
#[derive(Default)]
struct Copied {
    files: Vec<(std::path::PathBuf, Stamp)>,
    /// 바깥 폴더부터.
    dirs: Vec<std::path::PathBuf>,
    skipped_links: bool,
}

type Stamp = (u64, u64);

fn stamp(path: &Path) -> io::Result<Stamp> {
    let m = std::fs::metadata(path)?;
    Ok((m.file_size(), m.last_write_time()))
}

fn copy_dir(source: &Path, target: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool, done: &mut Copied) -> io::Result<()> {
    std::fs::create_dir(target)?;
    done.dirs.push(source.to_path_buf());
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata()?;
        let attrs = meta.file_attributes();
        let child = paths::join(target, &name);
        check_exact_path(&entry.path().to_string_lossy())?;
        if attrs & paths::ATTR_DIRECTORY != 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            if attrs & paths::ATTR_REPARSE != 0 {
                done.skipped_links = true; // 링크는 따라가지 않는다(순환 방지).
                continue;
            }
            copy_dir(&entry.path(), &child, progress, cancel, done)?;
        } else {
            let before = stamp(&entry.path())?;
            copy_file(&entry.path().to_string_lossy(), &child, progress, cancel)?;
            done.files.push((entry.path(), before));
        }
    }
    Ok(())
}

fn copy_into_core(source: &str, dest: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool) -> io::Result<(String, Copied)> {
    check_exact_path(source)?;
    let trimmed = source.trim_end_matches('\\');
    let meta = std::fs::metadata(source).map_err(|_| not_found())?;
    let is_dir = meta.is_dir();
    if is_dir && is_inside(dest, source) {
        return Err(err("폴더를 자기 자신 안으로 복사할 수 없습니다.", "A folder cannot be copied into itself."));
    }
    let target = unique_target(dest, paths::leaf(trimmed), is_dir);
    let mut done = Copied::default();
    if is_dir {
        // 링크 자체를 끌어 온 경우에도 그 안을 읽어 복사한다(원본 링크는 건드리지 않는다).
        let result = copy_dir(Path::new(source), &target, progress, cancel, &mut done);
        if let Err(e) = result {
            if is_cancelled(&e) {
                let _ = std::fs::remove_dir_all(&target); // 방금 만든 반쯤 복사된 결과만 지운다.
            }
            return Err(e);
        }
    } else {
        let before = stamp(Path::new(source))?;
        copy_file(source, &target, progress, cancel)?;
        done.files.push((source.into(), before));
    }
    Ok((target, done))
}

pub fn copy_into(source: &str, dest: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool) -> io::Result<String> {
    let (copied, done) = copy_into_core(source, dest, progress, cancel)?;
    if done.skipped_links {
        return Err(err(
            format!("링크 폴더(정션/심볼릭 링크, 클라우드 폴더 등)는 복사하지 않았습니다. 나머지는 복사했습니다: {copied}"),
            format!("Linked folders (junctions, symbolic links, cloud folders) were not copied. Everything else was: {copied}"),
        ));
    }
    Ok(copied)
}

/// 다른 드라이브로 옮긴다: 복사한 뒤, 복사해 둔 그대로인 원본만 지운다.
fn move_across(source: &str, dest: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool) -> io::Result<String> {
    let (copied, done) = copy_into_core(source, dest, progress, cancel)?;
    if done.skipped_links {
        return Err(err(
            format!("폴더 안에 링크(정션/심볼릭 링크)가 있어 복사만 하고 원본은 지우지 않았습니다: {copied}"),
            format!("The folder contains links (junctions/symbolic links), so it was copied but the original was not deleted: {copied}"),
        ));
    }
    let mut kept = 0;
    for (file, before) in &done.files {
        if stamp(file).ok() != Some(*before) || remove_copied(file).is_err() {
            kept += 1;
        }
    }
    // 비어 있는 폴더만 지워진다. 복사 뒤에 생긴 파일이 있으면 남는다.
    for dir in done.dirs.iter().rev() {
        let _ = std::fs::remove_dir(dir);
    }
    if kept > 0 || done.dirs.first().is_some_and(|d| d.exists()) {
        return Err(err(
            format!("복사는 했지만, 그 사이 새로 생기거나 바뀌었거나 지울 수 없는 원본은 남겨 두었습니다: {copied}"),
            format!("Copied, but originals that are new, changed or cannot be deleted were kept: {copied}"),
        ));
    }
    Ok(copied)
}

fn remove_copied(file: &Path) -> io::Result<()> {
    std::fs::remove_file(file).or_else(|_| {
        let mut permissions = std::fs::metadata(file)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(file, permissions)?;
        std::fs::remove_file(file)
    })
}

pub fn move_into(source: &str, dest: &str, progress: &mut dyn FnMut(u64), cancel: &AtomicBool) -> io::Result<String> {
    check_exact_path(source)?;
    let meta = std::fs::symlink_metadata(source).map_err(|_| not_found())?;
    let is_dir = meta.file_attributes() & paths::ATTR_DIRECTORY != 0;
    let is_link = meta.file_attributes() & paths::ATTR_REPARSE != 0;
    let trimmed = source.trim_end_matches('\\');
    let dest_full = paths::normalize(dest).ok_or_else(not_found)?;
    if paths::parent(trimmed).is_some_and(|p| paths::are_same(&p, &dest_full)) {
        return Ok(source.to_string());
    }
    if is_dir && !is_link && is_inside(dest, source) {
        return Err(err("폴더를 자기 자신 안으로 옮길 수 없습니다.", "A folder cannot be moved into itself."));
    }
    let root = |p: &str| p[..paths::root_len(p)].to_uppercase();
    if root(trimmed) == root(&dest_full) {
        let target = unique_target(&dest_full, paths::leaf(trimmed), is_dir);
        move_no_replace(trimmed, &target)?;
        return Ok(target);
    }
    if is_link && is_dir {
        return Err(err("링크 폴더는 다른 드라이브로 옮길 수 없습니다.", "A linked folder cannot be moved to another drive."));
    }
    move_across(source, &dest_full, progress, cancel)
}

/// 진행률 분모: 파일 또는 폴더 전체 크기(링크 제외, 읽을 수 없는 항목은 건너뜀).
pub fn measure_bytes(path: &str, cancel: &AtomicBool) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0;
    let mut pending = vec![std::path::PathBuf::from(path)];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if cancel.load(Ordering::Relaxed) {
                return total;
            }
            let Ok(m) = entry.metadata() else { continue };
            if m.file_attributes() & paths::ATTR_REPARSE != 0 {
                continue;
            }
            if m.is_dir() { pending.push(entry.path()) } else { total += m.len() }
        }
    }
    total
}

/// 휴지통이 있는(고정) 드라이브인지.
pub fn uses_recycle_bin(path: &str) -> bool {
    let root = &path[..paths::root_len(path)];
    !root.is_empty() && !root.starts_with(r"\\") && drive_kind(root) == Some(DriveKind::Fixed)
}

/// 휴지통으로 삭제. 휴지통에 담을 수 없으면 Windows가 다시 묻는다(조용히 영구 삭제하지 않는다).
pub fn delete_to_recycle_bin(path: &str) -> io::Result<()> {
    check_exact_path(path)?;
    if !exists(path) {
        return Err(not_found());
    }
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted.as_bool() {
        return Err(err("삭제를 취소했습니다.", "The delete was cancelled."));
    }
    if code != 0 {
        return Err(err(format!("삭제하지 못했습니다(코드 0x{code:X})."), format!("The delete failed (code 0x{code:X}).")));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropEffect {
    None,
    Copy,
    Move,
}

/// 끌어 놓기 동작: Ctrl=복사, Shift=이동, 그 밖에는 같은 드라이브면 이동·아니면 복사.
pub fn decide_drop(sources: &[String], dest: &str, ctrl: bool, shift: bool) -> DropEffect {
    let Some(dest) = paths::normalize(dest).filter(|d| Path::new(d).is_dir()) else { return DropEffect::None };
    if sources.is_empty() || sources.iter().any(|s| Path::new(s).is_dir() && is_inside(&dest, s)) {
        return DropEffect::None;
    }
    let root = |p: &str| p[..paths::root_len(p)].to_uppercase();
    let wanted = if ctrl {
        DropEffect::Copy
    } else if shift || sources.iter().all(|s| root(s) == root(&dest)) {
        DropEffect::Move
    } else {
        DropEffect::Copy
    };
    let all_there = sources.iter().all(|s| paths::parent(s.trim_end_matches('\\')).is_some_and(|p| paths::are_same(&p, &dest)));
    if wanted == DropEffect::Move && all_there { DropEffect::None } else { wanted }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::tests::temp_dir;

    #[test]
    fn name_validation() {
        for bad in ["", " ", "..", "a:b", "a\\b", "x.", "x ", "CON", "nul.txt", "com1", "a\u{1}"] {
            assert!(validate_name(bad).is_some(), "{bad:?}");
        }
        for good in ["a", "COM0", "console", "새 폴더", ".git"] {
            assert!(validate_name(good).is_none(), "{good:?}");
        }
    }

    #[test]
    fn rename_copy_move_in_temp() {
        let dir = temp_dir("fileops");
        let d = dir.to_string_lossy().into_owned();
        let no = AtomicBool::new(false);
        let a = create_folder(&d, "a").unwrap();
        assert!(create_folder(&d, "a").is_err());
        std::fs::write(paths::join(&a, "f.txt"), "hello").unwrap();

        let b = rename(&a, "A").unwrap();
        assert!(b.ends_with('A'));
        std::fs::write(paths::join(&d, "g"), "x").unwrap();
        assert!(rename(&b, "g").is_err(), "덮어쓰지 않는다");

        let mut bytes = 0;
        let copy = copy_into(&b, &d, &mut |n| bytes += n, &no).unwrap();
        assert!(copy.contains(" - "), "{copy}");
        assert_eq!(bytes, 5);
        assert_eq!(measure_bytes(&copy, &no), 5);
        assert!(copy_into(&b, &b, &mut |_| {}, &no).is_err(), "자기 안으로 복사 불가");

        let moved = move_into(&paths::join(&copy, "f.txt"), &d, &mut |_| {}, &no).unwrap();
        assert_eq!(std::fs::read_to_string(&moved).unwrap(), "hello");

        let cancel = AtomicBool::new(true);
        assert!(is_cancelled(&copy_into(&b, &d, &mut |_| {}, &cancel).unwrap_err()));

        let one = [moved.clone()];
        assert_eq!(decide_drop(&one, &d, false, false), DropEffect::None);
        assert_eq!(decide_drop(&one, &d, true, false), DropEffect::Copy);
        assert_eq!(decide_drop(&one, &b, false, false), DropEffect::Move);
        assert_eq!(decide_drop(std::slice::from_ref(&b), &b, false, false), DropEffect::None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn move_across_keeps_files_that_appear_during_the_copy() {
        let dir = temp_dir("moveacross");
        let d = dir.to_string_lossy().into_owned();
        let no = AtomicBool::new(false);
        let src = create_folder(&d, "src").unwrap();
        let sub = create_folder(&src, "sub").unwrap();
        std::fs::write(paths::join(&sub, "a.txt"), "hello").unwrap();
        let dest = create_folder(&d, "dest").unwrap();
        let late = paths::join(&src, "late.txt");
        let result = move_across(&src, &dest, &mut |_| std::fs::write(&late, "new").unwrap(), &no);
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&late).unwrap(), "new");
        assert!(!Path::new(&sub).exists(), "복사한 것은 지운다");

        std::fs::remove_file(&late).unwrap();
        std::fs::write(&late, "again").unwrap();
        move_across(&src, &create_folder(&d, "dest2").unwrap(), &mut |_| {}, &no).unwrap();
        assert!(!Path::new(&src).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_ending_in_a_dot_do_not_touch_the_sibling() {
        let dir = temp_dir("dotname");
        let d = dir.to_string_lossy().into_owned();
        let no = AtomicBool::new(false);
        let plain = paths::join(&d, "foo");
        std::fs::write(&plain, "plain").unwrap();
        let dotted = paths::join(&d, "foo.");
        std::fs::write(format!(r"\\?\{dotted}"), "dotted").unwrap();
        let dest = create_folder(&d, "dest").unwrap();
        assert!(rename(&dotted, "bar").is_err());
        assert!(move_into(&dotted, &dest, &mut |_| {}, &no).is_err());
        assert!(copy_into(&dotted, &dest, &mut |_| {}, &no).is_err());
        assert!(copy_into(&d, &create_folder(&std::env::temp_dir().to_string_lossy(), &format!("pd-dot-{}", std::process::id())).unwrap(), &mut |_| {}, &no).is_err());
        assert_eq!(std::fs::read_to_string(&plain).unwrap(), "plain");
        let _ = std::fs::remove_file(format!(r"\\?\{dotted}"));
        let _ = std::fs::remove_dir_all(paths::join(&std::env::temp_dir().to_string_lossy(), &format!("pd-dot-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn junctions_are_not_followed() {
        let dir = temp_dir("junction");
        let d = dir.to_string_lossy().into_owned();
        let no = AtomicBool::new(false);
        let outside = create_folder(&d, "outside").unwrap();
        std::fs::write(paths::join(&outside, "keep.txt"), "keep").unwrap();
        let src = create_folder(&d, "src").unwrap();
        let link = paths::join(&src, "link");
        let status = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &link, &outside]).output().unwrap();
        assert!(status.status.success());

        let dest = create_folder(&d, "dest").unwrap();
        assert!(copy_into(&src, &dest, &mut |_| {}, &no).is_err(), "건너뛴 링크를 알린다");
        assert!(!Path::new(&paths::join(&paths::join(&dest, "src"), "link")).exists());
        std::fs::remove_dir_all(&src).unwrap();
        assert!(Path::new(&paths::join(&outside, "keep.txt")).exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
