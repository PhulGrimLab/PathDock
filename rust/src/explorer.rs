//! 폴더 목록, 이동 이력, 드라이브, 파일 종류, 정렬, 폴더 크기 계산/캐시, 미리보기 대상 판정. 모두 화면과 무관하다.
use crate::{loc, logger, paths};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetErrorMode};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::HSTRING;

#[derive(Clone, Debug)]
pub struct FileItem {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub size: u64,
    /// 마지막 수정 시각(FILETIME, UTC).
    pub modified: u64,
    pub hidden: bool,
}

/// "yyyy-MM-dd HH:mm"(현지 시각).
pub fn format_time(filetime: u64) -> String {
    let ft = FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return String::new();
        }
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute)
}

fn read_items(path: &str, include_hidden: bool, dirs_only: bool) -> io::Result<Vec<FileItem>> {
    let mut result = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let Ok(entry) = entry else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let attrs = meta.file_attributes();
        let is_dir = attrs & paths::ATTR_DIRECTORY != 0;
        let hidden = attrs & (paths::ATTR_HIDDEN | paths::ATTR_SYSTEM) != 0;
        if (hidden && !include_hidden) || (dirs_only && !is_dir) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        result.push(FileItem {
            full_path: paths::join(path, &name),
            name,
            is_dir,
            size: if is_dir { 0 } else { meta.file_size() },
            modified: meta.last_write_time(),
            hidden,
        });
    }
    Ok(result)
}

/// 폴더 내용(폴더 먼저, 이름순). 폴더에 접근할 수 없으면 오류.
pub fn list(path: &str, include_hidden: bool) -> io::Result<Vec<FileItem>> {
    let mut items = read_items(path, include_hidden, false)?;
    items.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| cmp_ignore_case(&a.name, &b.name)));
    Ok(items)
}

/// 하위 폴더만. 읽을 수 없으면 빈 목록.
pub fn list_dirs(path: &str, include_hidden: bool) -> Vec<FileItem> {
    let mut items = read_items(path, include_hidden, true).unwrap_or_default();
    items.sort_by(|a, b| cmp_ignore_case(&a.name, &b.name));
    items
}

pub fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    a.chars().flat_map(char::to_uppercase).cmp(b.chars().flat_map(char::to_uppercase))
}

/// 숫자 덩어리는 값으로 비교하는 이름 정렬("a2" < "a10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let trim = |s: &[char]| s.iter().skip_while(|c| **c == '0').copied().collect::<Vec<_>>();
            let (da, db) = (trim(&a[si..i]), trim(&b[sj..j]));
            let c = da.len().cmp(&db.len()).then_with(|| da.cmp(&db));
            if c != Ordering::Equal {
                return c;
            }
        } else {
            let c = a[i].to_uppercase().cmp(b[j].to_uppercase());
            if c != Ordering::Equal {
                return c;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Modified,
    Size,
}

/// 정렬에 필요한 값: (폴더인지, 이름, 수정 시각, 크기 - 아직 모르면 None).
pub type SortFields<'a> = (bool, &'a str, u64, Option<u64>);

/// 폴더 먼저, 그 안에서 기준 열. 동률은 이름 오름차순.
pub fn compare(a: SortFields, b: SortFields, key: SortKey, ascending: bool) -> Ordering {
    let dir = |o: Ordering| if ascending { o } else { o.reverse() };
    b.0.cmp(&a.0)
        .then_with(|| match key {
            SortKey::Name => dir(natural_cmp(a.1, b.1)),
            SortKey::Modified => dir(a.2.cmp(&b.2)),
            SortKey::Size => dir(a.3.cmp(&b.3)),
        })
        .then_with(|| natural_cmp(a.1, b.1))
}

/// 뒤로/앞으로 이력.
#[derive(Default)]
pub struct History {
    entries: Vec<String>,
    index: usize,
}

impl History {
    pub fn current(&self) -> Option<&str> {
        self.entries.get(self.index).map(String::as_str)
    }
    pub fn can_back(&self) -> bool {
        self.index > 0
    }
    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
    /// 새 위치를 기록한다. 같은 경로면 그대로 두고 false.
    pub fn push(&mut self, path: &str) -> bool {
        if self.current().is_some_and(|c| paths::are_same(c, path)) {
            return false;
        }
        self.entries.truncate(if self.entries.is_empty() { 0 } else { self.index + 1 });
        self.entries.push(path.to_string());
        self.index = self.entries.len() - 1;
        true
    }
    pub fn peek(&self, delta: isize) -> Option<&str> {
        self.index.checked_add_signed(delta).and_then(|i| self.entries.get(i)).map(String::as_str)
    }
    pub fn step(&mut self, delta: isize) {
        if let Some(i) = self.index.checked_add_signed(delta).filter(|i| *i < self.entries.len()) {
            self.index = i;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DriveKind {
    Removable,
    Fixed,
    Network,
    CdRom,
    Ram,
}

#[derive(Clone, Debug)]
pub struct DriveEntry {
    pub root: String,
    pub label: String,
    pub kind: DriveKind,
    pub total: u64,
    pub free: u64,
}

impl DriveEntry {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
    pub fn used_ratio(&self) -> f64 {
        if self.total > 0 { self.used() as f64 / self.total as f64 } else { 0.0 }
    }
}

pub fn drive_kind(root: &str) -> Option<DriveKind> {
    match unsafe { GetDriveTypeW(&HSTRING::from(root)) } {
        2 => Some(DriveKind::Removable),
        3 => Some(DriveKind::Fixed),
        4 => Some(DriveKind::Network),
        5 => Some(DriveKind::CdRom),
        6 => Some(DriveKind::Ram),
        _ => None,
    }
}

/// 드라이브 목록과 용량. 네트워크 드라이브가 느릴 수 있으니 UI 스레드 밖에서 부른다.
pub fn list_drives() -> Vec<DriveEntry> {
    // 미디어가 없는 드라이브에서 Windows 오류 창이 뜨지 않게 한다.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS) };
    let mask = unsafe { GetLogicalDrives() };
    let mut result = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i) as char);
        let Some(kind) = drive_kind(&root) else { continue };
        let wide = HSTRING::from(root.as_str());
        let (mut total, mut free) = (0u64, 0u64);
        let mut label = String::new();
        unsafe {
            let mut name = [0u16; 261];
            if GetVolumeInformationW(&wide, Some(&mut name), None, None, None, None).is_ok() {
                label = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
                if GetDiskFreeSpaceExW(&wide, Some(&mut free), Some(&mut total), None).is_err() {
                    (total, free) = (0, 0);
                }
            }
        }
        result.push(DriveEntry { root, label, kind, total, free });
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileCategory {
    Folder,
    Code,
    Document,
    Data,
    Image,
    Audio,
    Video,
    Archive,
    Executable,
    Library,
    Other,
}

/// 소문자 확장자(점 없이). 없으면 빈 문자열.
pub fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn in_list(name: &str, list: &str) -> bool {
    let ext = extension(name);
    !ext.is_empty() && list.split(' ').any(|e| e == ext)
}

pub fn categorize(name: &str, is_dir: bool) -> FileCategory {
    if is_dir {
        return FileCategory::Folder;
    }
    use FileCategory::*;
    const TABLE: &[(FileCategory, &str)] = &[
        (Code, "cs vb fs c cpp cc h hpp py js ts tsx jsx java kt go rs swift php rb lua ps1 psm1 bat cmd sh sql xaml html htm css scss xml csproj vcxproj sln slnx props targets"),
        (Document, "txt md rtf doc docx pdf ppt pptx hwp hwpx odt log"),
        (Data, "json yaml yml toml ini cfg conf csv tsv xls xlsx db sqlite config resx"),
        (Image, "png jpg jpeg gif bmp webp ico svg tif tiff heic"),
        (Audio, "mp3 wav flac aac ogg m4a wma"),
        (Video, "mp4 mkv avi mov wmv webm flv"),
        (Archive, "zip 7z rar tar gz bz2 xz nupkg iso cab"),
        (Executable, "exe msi lnk com appx msix"),
        (Library, "dll"),
    ];
    TABLE.iter().find(|(_, l)| in_list(name, l)).map(|(c, _)| *c).unwrap_or(Other)
}

pub const PREVIEW_MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;

pub fn is_image(name: &str) -> bool {
    in_list(name, "png jpg jpeg gif bmp ico tif tiff webp")
}

pub fn is_pdf(name: &str) -> bool {
    extension(name) == "pdf"
}

pub fn is_text(name: &str) -> bool {
    in_list(name, "txt md log json xml csv ini yaml yml cs py js ts html css sql sh bat ps1")
}

/// 관리자 권한 앱에서 문서류는 일반 권한(탐색기)으로 열고, 실행 파일/스크립트는 그대로 실행한다.
pub fn opens_as_normal_user(name: &str) -> bool {
    !in_list(name, "exe com bat cmd msi msc scr cpl ps1 vbs vbe wsf lnk")
}

/// 천 단위 쉼표.
pub fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        return format!("{bytes} B");
    }
    let text = format!("{v:.1}");
    format!("{} {}", text.strip_suffix(".0").unwrap_or(&text), UNITS[i])
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextPreview {
    pub text: String,
    /// 파일 전체를 읽었을 때만 총 줄 수.
    pub total_lines: Option<usize>,
    pub file_bytes: u64,
}

pub const TEXT_PREVIEW_LINES: usize = 20;
const TEXT_PREVIEW_BYTES: u64 = 64 * 1024;
const TEXT_PREVIEW_LINE_CHARS: usize = 120;

/// 텍스트 파일의 앞부분. 이진 파일이거나 읽을 수 없으면 None.
pub fn read_text_preview(path: &str) -> Option<TextPreview> {
    let file = std::fs::OpenOptions::new().read(true).share_mode(7).open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut bytes = Vec::new();
    file.take(TEXT_PREVIEW_BYTES).read_to_end(&mut bytes).ok()?;
    let whole = bytes.len() as u64 >= length;
    let utf16 = |b: &[u8], f: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| f(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        b if b.contains(&0) => return None,
        b => {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
            let mut s = String::from_utf8_lossy(b).into_owned();
            if !whole && s.ends_with('\u{FFFD}') {
                s.pop(); // 읽다가 끊긴 마지막 글자.
            }
            s
        }
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let shown: Vec<String> = lines
        .iter()
        .take(TEXT_PREVIEW_LINES)
        .map(|l| {
            let l = l.replace('\t', "    ");
            if l.chars().count() > TEXT_PREVIEW_LINE_CHARS {
                l.chars().take(TEXT_PREVIEW_LINE_CHARS).chain(['…']).collect()
            } else {
                l
            }
        })
        .collect();
    Some(TextPreview { text: shown.join("\n"), total_lines: whole.then_some(lines.len()), file_bytes: length })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct FolderStats {
    pub total_size: u64,
    pub files: u64,
    pub folders: u64,
    pub incomplete: bool,
}

/// 이 크기에 이르면 더 세지 않는다(표시는 "5 GB 이상").
pub const SIZE_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

/// 하위 전체 크기와 개수. 링크는 따라가지 않고 숨김은 포함한다. 취소되면 None.
pub fn folder_stats(path: &str, cancel: &AtomicBool) -> Option<FolderStats> {
    let mut stats = FolderStats::default();
    let mut pending = vec![PathBuf::from(path)];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            stats.incomplete = true;
            continue;
        };
        for entry in entries {
            if cancel.load(AtomicOrdering::Relaxed) {
                return None;
            }
            let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                stats.incomplete = true;
                continue;
            };
            let attrs = meta.file_attributes();
            if attrs & paths::ATTR_REPARSE != 0 {
                continue;
            }
            if attrs & paths::ATTR_DIRECTORY != 0 {
                stats.folders += 1;
                pending.push(entry.path());
            } else {
                stats.files += 1;
                stats.total_size += meta.file_size();
                if stats.total_size >= SIZE_LIMIT {
                    return Some(stats);
                }
            }
        }
    }
    Some(stats)
}

const CACHE_TTL_SECS: u64 = 30 * 60;
const CACHE_MAX: usize = 5000;

#[derive(Clone, Serialize, Deserialize)]
struct CacheEntry {
    stats: FolderStats,
    computed: u64,
    folder_write: u64,
}

#[derive(PartialEq, Debug)]
pub enum Freshness {
    Missing,
    Fresh(FolderStats),
    Stale(FolderStats),
}

/// 폴더 크기 캐시. 여러 계산 스레드와 UI가 함께 쓴다(내부 Mutex).
pub struct FolderSizeCache {
    entries: Mutex<HashMap<String, CacheEntry>>,
    file: Option<PathBuf>,
}

fn now_secs() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0)
}

fn write_time(path: &str) -> u64 {
    std::fs::metadata(path).map(|m| m.last_write_time()).unwrap_or(0)
}

fn cache_key(path: &str) -> Option<String> {
    paths::normalize(path).map(|p| p.to_uppercase())
}

impl FolderSizeCache {
    pub fn new(dir: Option<&Path>) -> Self {
        Self { entries: Mutex::default(), file: dir.map(|d| d.join("folder-size-cache.json")) }
    }

    pub fn lookup(&self, path: &str) -> Freshness {
        let Some(entry) = cache_key(path).and_then(|k| self.entries.lock().unwrap().get(&k).cloned()) else {
            return Freshness::Missing;
        };
        let young = now_secs().saturating_sub(entry.computed) < CACHE_TTL_SECS;
        if young && write_time(path) == entry.folder_write { Freshness::Fresh(entry.stats) } else { Freshness::Stale(entry.stats) }
    }

    pub fn store(&self, path: &str, stats: FolderStats) {
        let Some(key) = cache_key(path) else { return };
        let entry = CacheEntry { stats, computed: now_secs(), folder_write: write_time(path) };
        let mut map = self.entries.lock().unwrap();
        map.insert(key, entry);
        if map.len() > CACHE_MAX * 2 {
            trim(&mut map);
        }
    }

    /// 이 폴더와 하위, 그리고 모든 상위 폴더의 값을 버린다.
    pub fn invalidate_with_ancestors(&self, path: &str) {
        let Some(key) = cache_key(path) else { return };
        let prefix = format!("{}\\", key.trim_end_matches('\\'));
        let mut map = self.entries.lock().unwrap();
        map.retain(|k, _| *k != key && !k.starts_with(&prefix));
        let mut parent = paths::parent(&key);
        while let Some(p) = parent {
            map.remove(&p);
            parent = paths::parent(&p);
        }
    }

    pub fn load(&self) {
        let Some(file) = &self.file else { return };
        let Ok(text) = std::fs::read_to_string(file) else { return };
        match serde_json::from_str::<HashMap<String, CacheEntry>>(&text) {
            Ok(mut loaded) => {
                trim(&mut loaded);
                logger::info(format!("폴더 크기 캐시 로드: {}개", loaded.len()));
                *self.entries.lock().unwrap() = loaded;
            }
            Err(e) => logger::warn(format!("폴더 크기 캐시 로드 실패, 비어 있는 캐시로 시작: {e}")),
        }
    }

    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut snapshot = self.entries.lock().unwrap().clone();
        trim(&mut snapshot);
        let result = serde_json::to_string(&snapshot).map_err(io::Error::other).and_then(|j| paths::write_atomic(file, &j));
        if let Err(e) = result {
            logger::warn(format!("폴더 크기 캐시 저장 실패: {e}"));
        }
    }
}

/// 오래된 것부터 버려 상한까지 줄인다.
fn trim(map: &mut HashMap<String, CacheEntry>) {
    if map.len() <= CACHE_MAX {
        return;
    }
    let mut ages: Vec<u64> = map.values().map(|e| e.computed).collect();
    ages.sort_unstable_by(|a, b| b.cmp(a));
    let cutoff = ages[CACHE_MAX - 1];
    let mut kept = 0;
    map.retain(|_, e| {
        let keep = e.computed >= cutoff && kept < CACHE_MAX;
        kept += usize::from(keep);
        keep
    });
}

/// 개수 문구. 1000개 이상은 "1천개 이상", 5GB 한도에서 멈춘 경우는 "N개 이상".
pub fn count_part(n: u64, over_limit: bool, singular: &str, plural: &str) -> String {
    let number = if n >= 1000 {
        loc::t("1천개 이상", "1,000+").to_string()
    } else if over_limit {
        loc::ts(format!("{}개 이상", group_digits(n)), format!("{}+", group_digits(n)))
    } else {
        group_digits(n)
    };
    if loc::is_korean() || singular.is_empty() {
        number
    } else if n >= 1000 || over_limit {
        format!("{number} {plural}")
    } else {
        loc::plural(n, singular, plural)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::tests::temp_dir;

    #[test]
    fn formats() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1 MB");
        assert_eq!(group_digits(1234567), "1,234,567");
        assert!(opens_as_normal_user("a.PDF"));
        assert!(!opens_as_normal_user("a.Exe"));
        assert!(opens_as_normal_user("Makefile"));
        assert!(opens_as_normal_user("a.exe."));
        assert_eq!(categorize("x.RS", false), FileCategory::Code);
    }

    #[test]
    fn natural_order_and_folders_first() {
        assert_eq!(natural_cmp("a2", "A10"), Ordering::Less);
        assert_eq!(natural_cmp("x007", "x7"), Ordering::Equal);
        let dir = (true, "z", 0, Some(1));
        let file = (false, "a", 0, Some(9));
        assert_eq!(compare(dir, file, SortKey::Name, false), Ordering::Less);
        assert_eq!(compare(dir, file, SortKey::Size, false), Ordering::Less);
    }

    #[test]
    fn history_drops_forward_entries() {
        let mut h = History::default();
        h.push(r"C:\a");
        h.push(r"C:\b");
        assert!(!h.push(r"c:\B\"));
        h.step(-1);
        assert!(h.can_forward());
        h.push(r"C:\c");
        assert!(!h.can_forward());
        assert_eq!(h.peek(-1), Some(r"C:\a"));
    }

    #[test]
    fn listing_stats_cache_and_preview() {
        let dir = temp_dir("explorer");
        let d = dir.to_string_lossy().into_owned();
        std::fs::create_dir_all(dir.join("sub").join("deep")).unwrap();
        std::fs::write(dir.join("sub").join("deep").join("f.bin"), [0u8; 100]).unwrap();
        std::fs::write(dir.join("t.txt"), "a\tb\r\nsecond\r\n").unwrap();
        let items = list(&d, false).unwrap();
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["sub", "t.txt"]);
        assert!(!format_time(items[0].modified).is_empty());

        let stats = folder_stats(&d, &AtomicBool::new(false)).unwrap();
        assert_eq!((stats.folders, stats.files), (2, 2));
        assert_eq!(folder_stats(&d, &AtomicBool::new(true)), None);

        let cache = FolderSizeCache::new(Some(&dir));
        cache.store(&d, stats);
        assert_eq!(cache.lookup(&d), Freshness::Fresh(stats));
        cache.invalidate_with_ancestors(&paths::join(&d, "sub"));
        assert_eq!(cache.lookup(&d), Freshness::Missing);

        let p = read_text_preview(&paths::join(&d, "t.txt")).unwrap();
        assert_eq!((p.text.as_str(), p.total_lines), ("a    b\nsecond", Some(2)));
        assert!(read_text_preview(&paths::join(&d, "sub\\deep\\f.bin")).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
