//! Windows 셸/시스템 연동.
use crate::{explorer, logger, paths};
use std::ffi::c_void;
use std::io;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, FILETIME, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM,
    WAIT_OBJECT_0,
};
use windows::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection3W, WNetGetConnectionW};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IDispatch, IServiceProvider,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData, GetClipboardSequenceNumber,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{GetSystemWindowsDirectoryW, GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentThreadId, GetSystemTimes, INFINITE,
    OpenProcessToken, SetEvent, WaitForSingleObject,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::UI::Shell::{
    FOLDERID_Downloads, IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellView, IShellWindows, KF_FLAG_DEFAULT,
    SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOSOUND, SHGetKnownFolderPath, FOLDERID_Profile,
    SHQUERYRBINFO, SHQueryRecycleBinW, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, BSTR, GUID, HSTRING, Interface, PCWSTR, PWSTR, w};

pub fn downloads_folder() -> String {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            if !s.is_empty() {
                return s;
            }
        }
    }
    paths::join(&user_profile(), "Downloads")
}

pub fn user_profile() -> String {
    known_folder(&FOLDERID_Profile).unwrap_or_else(|| r"C:\".into())
}

// 관리자 권한으로 지우거나 실행할 위치는 일반 권한이 바꿀 수 있는 환경 변수에서 읽지 않는다.
pub fn known_folder(id: &GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        (!s.is_empty()).then_some(s)
    }
}

/// .NET 런타임이 시작할 때 임의의 DLL을 읽어 들이게 하는 환경 변수. 일반 권한이 사용자 환경 변수로 넣을 수 있다.
pub fn is_runtime_injection_var(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["COR_", "CORECLR_", "COMPLUS_", "APPDOMAIN_MANAGER_"].iter().any(|p| name.starts_with(p)) || name == "DOTNET_STARTUP_HOOKS"
}

pub fn windows_directory() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() { r"C:\Windows".into() } else { String::from_utf16_lossy(&buf[..n]) }
}

pub fn desktop_folder() -> String {
    use windows::Win32::UI::Shell::FOLDERID_Desktop;
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            return s;
        }
    }
    paths::join(&user_profile(), "Desktop")
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

fn init_com() {
    // 이미 초기화된 스레드에서는 실패해도 문제없다.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

#[derive(Debug, PartialEq)]
pub enum LaunchResult {
    Ok,
    /// 사용자가 UAC 등에서 취소.
    Cancelled,
    Failed,
}

pub fn shell_execute(file: &str, parameters: Option<&str>, directory: Option<&str>, verb: Option<&str>) -> LaunchResult {
    init_com();
    let file = HSTRING::from(file);
    let parameters = parameters.map(HSTRING::from);
    let directory = directory.map(HSTRING::from);
    let verb_text = verb.map(HSTRING::from);
    let opt = |s: &Option<HSTRING>| s.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: if verb == Some("properties") { SEE_MASK_INVOKEIDLIST } else { 0 },
        lpVerb: opt(&verb_text),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: opt(&parameters),
        lpDirectory: opt(&directory),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => LaunchResult::Ok,
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => LaunchResult::Cancelled,
        Err(_) => LaunchResult::Failed,
    }
}

/// 탐색기(일반 권한)에게 열기를 맡긴다.
fn open_unelevated(path: &str, directory: &str, verb: &str) -> windows::core::Result<()> {
    init_com();
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&GUID::from_u128(0x9BA05972_F6A8_11CF_A442_00A0C90A8F39), None, CLSCTX_LOCAL_SERVER)?;
        let location = VARIANT::from(0i32);
        let empty = VARIANT::default();
        let mut hwnd = 0i32;
        let desktop: IDispatch = windows.FindWindowSW(&location, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let view: IShellView = browser.QueryActiveShellView()?;
        let background: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
        let folder_view: IShellFolderViewDual = background.cast()?;
        let shell: IShellDispatch2 = folder_view.Application()?.cast()?;
        shell.ShellExecute(
            &BSTR::from(path),
            &VARIANT::from(BSTR::new()),
            &VARIANT::from(BSTR::from(directory)),
            &VARIANT::from(BSTR::from(verb)),
            &VARIANT::from(1i32),
        )
    }
}

/// 주소(mailto:, ms-...:)나 폴더를 일반 권한으로 연다. 실패해도 관리자 권한으로 대신 열지 않는다.
pub fn open_as_user(target: &str) -> LaunchResult {
    if !is_elevated() {
        return shell_execute(target, None, None, None);
    }
    match open_unelevated(target, "", "open") {
        Ok(()) => LaunchResult::Ok,
        Err(e) => {
            logger::warn(format!("일반 권한 열기 실패: {target}: {e}"));
            LaunchResult::Failed
        }
    }
}

/// 파일 열기. 관리자 권한일 때 문서류는 일반 권한으로 연다.
pub fn open_file(path: &str, verb: &str) -> LaunchResult {
    let directory = paths::parent(path).unwrap_or_default();
    if is_elevated() && (verb == "openas" || explorer::opens_as_normal_user(paths::leaf(path))) {
        return match open_unelevated(path, &directory, verb) {
            Ok(()) => LaunchResult::Ok,
            Err(e) => {
                // 관리자 권한으로 대신 열지 않는다.
                logger::warn(format!("일반 권한 열기 실패: {path}: {e}"));
                LaunchResult::Failed
            }
        };
    }
    shell_execute(path, None, Some(&directory), Some(verb))
}

pub fn show_in_explorer(path: &str) -> LaunchResult {
    let windir = windows_directory();
    shell_execute(&paths::join(&windir, "explorer.exe"), Some(&format!("/select,\"{path}\"")), None, None)
}

// ---- 클립보드 ----

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

struct Clipboard;

impl Clipboard {
    fn open() -> io::Result<Self> {
        // 다른 프로그램이 잠깐 붙잡고 있을 수 있다.
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Err(io::Error::other("clipboard busy"))
    }

    fn set(&self, format: u32, bytes: &[u8]) -> io::Result<()> {
        unsafe {
            let memory: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let p = GlobalLock(memory);
            if p.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
            let _ = GlobalUnlock(memory);
            if let Err(e) = SetClipboardData(format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(e.into());
            }
        }
        Ok(())
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let p = GlobalLock(memory);
            if p.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(p.cast::<u8>(), GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(data)
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn utf16_bytes(units: impl Iterator<Item = u16>) -> Vec<u8> {
    units.flat_map(u16::to_le_bytes).collect()
}

fn utf16_units(bytes: &[u8]) -> Vec<u16> {
    bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect()
}

pub fn set_clipboard_text(text: &str) -> io::Result<()> {
    let clipboard = Clipboard::open()?;
    unsafe { EmptyClipboard() }?;
    clipboard.set(CF_UNICODETEXT, &utf16_bytes(text.encode_utf16().chain([0])))
}

pub fn clipboard_text() -> Option<String> {
    let units = utf16_units(&Clipboard::open().ok()?.get(CF_UNICODETEXT)?);
    let len = units.iter().position(|c| *c == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..len]))
}

fn drop_effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

/// 탐색기와 호환되는 파일 복사/잘라내기.
pub fn set_clipboard_files(files: &[String], cut: bool) -> io::Result<()> {
    // DROPFILES 헤더: pFiles=20, pt=(0,0), fNC=0, fWide=1
    let mut data = Vec::new();
    for v in [20u32, 0, 0, 0, 1] {
        data.extend(v.to_le_bytes());
    }
    data.extend(utf16_bytes(files.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0])));
    let clipboard = Clipboard::open()?;
    unsafe { EmptyClipboard() }?;
    clipboard.set(CF_HDROP, &data)?;
    clipboard.set(drop_effect_format(), &if cut { 2u32 } else { 5u32 }.to_le_bytes())
}

/// (파일 목록, 잘라내기인지).
pub fn clipboard_files() -> Option<(Vec<String>, bool)> {
    let clipboard = Clipboard::open().ok()?;
    let data = clipboard.get(CF_HDROP)?;
    let offset = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?) as usize;
    let wide = u32::from_le_bytes(data.get(16..20)?.try_into().ok()?) != 0;
    if !wide {
        return None;
    }
    let files: Vec<String> = utf16_units(data.get(offset..)?)
        .split(|c| *c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        // 상대 경로는 이 앱의 작업 폴더 기준으로 해석되므로 받지 않는다.
        .filter(|f| std::path::Path::new(f).is_absolute())
        .collect();
    let effect = clipboard.get(drop_effect_format()).and_then(|d| Some(u32::from_le_bytes(d.get(0..4)?.try_into().ok()?))).unwrap_or(0);
    (!files.is_empty()).then_some((files, effect & 2 != 0 && effect & 1 == 0))
}

/// 클립보드 내용이 바뀔 때마다 늘어나는 번호.
pub fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn clear_clipboard() {
    if Clipboard::open().is_ok() {
        let _ = unsafe { EmptyClipboard() };
    }
}

// ---- 네트워크 로그인 ----

/// 접근 실패한 네트워크 위치에 Windows 로그인 창으로 연결한다. 연결되면 true.
pub fn network_logon(path: &str, owner: isize) -> bool {
    let (local, remote) = match paths::unc_share_root(path) {
        Some(share) => (None, share),
        None => {
            let b = path.as_bytes();
            if b.len() < 2 || b[1] != b':' || !b[0].is_ascii_alphabetic() {
                return false;
            }
            let local = path[..2].to_string();
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let r = unsafe { WNetGetConnectionW(&HSTRING::from(local.as_str()), Some(PWSTR(buf.as_mut_ptr())), &mut len) };
            let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
            // 1201: 기억된 드라이브가 지금 끊겨 있음(원격 이름은 채워져 온다).
            if !matches!(r.0, 0 | 1201) || end == 0 {
                return false;
            }
            (Some(local), String::from_utf16_lossy(&buf[..end]))
        }
    };
    let mut local_w: Option<Vec<u16>> = local.map(|l| l.encode_utf16().chain([0]).collect());
    let mut remote_w: Vec<u16> = remote.encode_utf16().chain([0]).collect();
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpLocalName: local_w.as_mut().map_or(PWSTR::null(), |l| PWSTR(l.as_mut_ptr())),
        lpRemoteName: PWSTR(remote_w.as_mut_ptr()),
        ..Default::default()
    };
    let r = unsafe { WNetAddConnection3W(Some(HWND(owner as *mut c_void)), &resource, None, None, CONNECT_INTERACTIVE) };
    r.0 == 0
}

// ---- 휴지통 ----

/// (항목 수, 바이트).
pub fn recycle_bin_query() -> Option<(u64, u64)> {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut info) }.ok()?;
    let (items, size) = (info.i64NumItems, info.i64Size);
    Some((items.max(0) as u64, size.max(0) as u64))
}

pub fn recycle_bin_empty() -> io::Result<()> {
    match unsafe { SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOSOUND) } {
        Ok(()) => Ok(()),
        Err(e) if e.code().0 as u32 == 0x8000_FFFF => Ok(()), // 이미 비어 있음.
        Err(e) => Err(e.into()),
    }
}

// ---- 계산기 ----

unsafe extern "system" fn find_calculator(hwnd: HWND, found: LPARAM) -> BOOL {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        let mut title = [0u16; 128];
        let n = GetWindowTextW(hwnd, &mut title) as usize;
        let title = String::from_utf16_lossy(&title[..n]);
        if ["ApplicationFrameWindow", "CalcFrame"].contains(&class.as_str()) && ["계산기", "Calculator"].contains(&title.as_str()) {
            *(found.0 as *mut isize) = hwnd.0 as isize;
            return false.into();
        }
    }
    true.into()
}

pub fn bring_to_front(window: isize) {
    let hwnd = HWND(window as *mut c_void);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let current = GetCurrentThreadId();
        let foreground = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let attached = foreground != current && AttachThreadInput(current, foreground, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(current, foreground, false);
        }
    }
}

/// 열려 있는 계산기가 있으면 앞으로, 없으면 실행.
pub fn open_calculator() {
    let mut found = 0isize;
    // 콜백이 false를 돌려주면 EnumWindows는 오류를 돌려주므로 결과는 보지 않는다.
    let _ = unsafe { EnumWindows(Some(find_calculator), LPARAM(&mut found as *mut _ as isize)) };
    if found != 0 {
        bring_to_front(found);
    } else {
        let windir = windows_directory();
        // 계산기는 관리자 권한이 필요 없다(프로토콜 처리기는 일반 권한이 바꿀 수 있다).
        open_as_user(&format!(r"{windir}\System32\calc.exe"));
    }
}

// ---- 단일 실행 ----

pub struct SingleInstance {
    _mutex: HANDLE,
    event: isize,
}

impl SingleInstance {
    /// 첫 실행이면 Some. 이미 실행 중이면 그 창을 앞으로 나오게 알리고 None.
    pub fn acquire(name: &str) -> Option<SingleInstance> {
        unsafe {
            let mutex = CreateMutexW(None, false, &HSTRING::from(format!(r"Local\PathDock.Rust-{name}")));
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let event = CreateEventW(None, false, false, &HSTRING::from(format!(r"Local\PathDock.Rust-{name}-show")));
            match (mutex, event) {
                (Ok(mutex), Ok(event)) if !existed => Some(SingleInstance { _mutex: mutex, event: event.0 as isize }),
                (Ok(_), Ok(event)) => {
                    let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
                    let _ = SetEvent(event);
                    None
                }
                // 보호할 수 없으면(권한 등) 막지 않고 계속한다.
                _ => Some(SingleInstance { _mutex: HANDLE::default(), event: 0 }),
            }
        }
    }

    pub fn listen(&self, on_show: impl Fn() + Send + 'static) {
        let event = self.event;
        if event == 0 {
            return;
        }
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(event as *mut c_void), INFINITE) } == WAIT_OBJECT_0 {
                on_show();
            }
        });
    }
}

// ---- 시스템 사용량 ----

#[derive(Clone, Copy, Default, Debug)]
pub struct SystemUsage {
    pub cpu: f64,
    pub memory: f64,
    pub memory_used: u64,
    pub memory_total: u64,
    pub gpu: Option<f64>,
}

pub fn memory_status() -> Option<(u64, u64, u32)> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some((m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys, m.dwMemoryLoad))
}

fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    (v(idle), v(kernel) + v(user)) // kernel 시간에 idle이 포함되어 있다.
}

struct GpuCounter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl GpuCounter {
    fn open() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let mut counter = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut counter) != 0 {
                PdhCloseQuery(query);
                return None;
            }
            PdhCollectQueryData(query); // 증분 계산의 기준.
            Some(Self { query, counter })
        }
    }

    /// 엔진 종류별 합 중 최댓값.
    fn sample(&self) -> Option<f64> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let (mut bytes, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) != PDH_MORE_DATA {
                return None;
            }
            let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items)) != 0 {
                return None;
            }
            let mut per_type = std::collections::HashMap::<String, f64>::new();
            for item in std::slice::from_raw_parts(items, count as usize) {
                if item.FmtValue.CStatus > 1 {
                    continue;
                }
                let name = item.szName.to_string().unwrap_or_default();
                let kind = name.rsplit_once("engtype_").map_or("unknown", |(_, k)| k).to_string();
                *per_type.entry(kind).or_default() += item.FmtValue.Anonymous.doubleValue;
            }
            Some(per_type.values().fold(0.0f64, |a, b| a.max(*b)).clamp(0.0, 100.0))
        }
    }
}

/// 별도 스레드에서 2초마다(첫 값은 1초 뒤) 측정해 알린다. false를 돌려주면 멈춘다.
pub fn start_monitor(on_sample: impl Fn(SystemUsage) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let gpu = GpuCounter::open();
        let mut previous = cpu_times();
        let mut delay = 1;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(delay));
            delay = 2;
            let now = cpu_times();
            let (idle, total) = (now.0.saturating_sub(previous.0), now.1.saturating_sub(previous.1));
            previous = now;
            let cpu = if total == 0 { 0.0 } else { ((1.0 - idle as f64 / total as f64) * 100.0).clamp(0.0, 100.0) };
            let (used, all, load) = memory_status().unwrap_or_default();
            let usage = SystemUsage {
                cpu,
                memory: f64::from(load),
                memory_used: used,
                memory_total: all,
                gpu: gpu.as_ref().and_then(GpuCounter::sample),
            };
            if !on_sample(usage) {
                break;
            }
        }
    });
}

// ---- 기타 ----

/// "yyyy-MM-dd (ddd) HH:mm:ss".
pub fn clock_text() -> String {
    let t = unsafe { GetLocalTime() };
    let days = if crate::loc::is_korean() {
        ["일", "월", "화", "수", "목", "금", "토"]
    } else {
        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
    };
    format!(
        "{:04}-{:02}-{:02} ({}) {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, days[t.wDayOfWeek as usize % 7], t.wHour, t.wMinute, t.wSecond
    )
}

/// 파일 이름용 "yyyyMMdd-HHmmss".
pub fn file_stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn registry_string(key: PCWSTR, value: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut bytes = size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)) };
    (r.0 == 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]))
}

pub fn windows_version() -> String {
    let key = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let build = registry_string(key, w!("CurrentBuildNumber")).unwrap_or_default();
    let display = registry_string(key, w!("DisplayVersion")).unwrap_or_default();
    let name = if build.parse::<u32>().unwrap_or(0) >= 22000 { "Windows 11" } else { "Windows 10" };
    format!("{name} {display} (build {build})")
}

/// 파일 선택 저장 창. 취소하면 None.
pub fn save_file_dialog(owner: isize, default_name: &str, initial_dir: &str) -> Option<String> {
    use windows::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW};
    let mut file: Vec<u16> = default_name.encode_utf16().collect();
    file.resize(1024, 0);
    let filter: Vec<u16> = "Text (*.txt)\0*.txt\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
    let dir = HSTRING::from(initial_dir);
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut c_void),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: PCWSTR(dir.as_ptr()),
        lpstrDefExt: w!("txt"),
        Flags: OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        return None;
    }
    let len = file.iter().position(|c| *c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&file[..len]))
}

/// 쪽 비율을 지키되 높이가 폭의 4배를 넘지 않게 한다(세로로 긴 쪽이 메모리를 다 쓰지 않도록).
fn pdf_render_size(page_width: f32, page_height: f32, width: u32) -> (u32, u32) {
    let ratio = f64::from(page_height.max(1.0)) / f64::from(page_width.max(1.0));
    let max_height = f64::from(width) * 4.0;
    let height = f64::from(width) * ratio;
    if height <= max_height {
        (width.max(1), (height.round() as u32).max(1))
    } else {
        (((max_height / ratio).round() as u32).max(1), max_height as u32)
    }
}

/// PDF 첫 쪽을 흰 바탕 PNG로. (png 바이트, 전체 쪽 수)
pub fn pdf_first_page(path: &str, width: u32) -> Option<(Vec<u8>, u32)> {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    init_com_multithreaded();
    let run = || -> windows::core::Result<Option<(Vec<u8>, u32)>> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
        let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
        let pages = document.PageCount()?;
        if pages == 0 {
            return Ok(None);
        }
        let page = document.GetPage(0)?;
        let options = PdfPageRenderOptions::new()?;
        let size = page.Size()?;
        let (width, height) = pdf_render_size(size.Width, size.Height, width);
        options.SetDestinationWidth(width)?;
        options.SetDestinationHeight(height)?;
        options.SetBackgroundColor(windows::UI::Color { A: 255, R: 255, G: 255, B: 255 })?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&stream, &options)?.join()?;
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut data = vec![0u8; size as usize];
        reader.ReadBytes(&mut data)?;
        Ok(Some((data, pages)))
    };
    run().ok().flatten()
}

fn init_com_multithreaded() {
    use windows::Win32::System::Com::COINIT_MULTITHREADED;
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_queries() {
        assert!(!user_profile().is_empty());
        assert!(!downloads_folder().is_empty());
        assert!(memory_status().unwrap().1 > 0);
        assert!(windows_version().contains("build"));
        assert!(clock_text().len() > 20);
    }

    #[test]
    fn tall_pdf_pages_are_bounded() {
        assert_eq!(pdf_render_size(200.0, 300.0, 240), (240, 360));
        let (w, h) = pdf_render_size(3.0, 14400.0, 240);
        assert!(w >= 1 && h <= 960, "{w}x{h}");
    }

    #[test]
    fn runtime_injection_variables() {
        for bad in ["COR_ENABLE_PROFILING", "cor_profiler_path", "COMPlus_Version", "APPDOMAIN_MANAGER_ASM", "DOTNET_STARTUP_HOOKS"] {
            assert!(is_runtime_injection_var(bad), "{bad}");
        }
        for good in ["PATH", "DOTNET_ROOT", "CORP_PROXY"] {
            assert!(!is_runtime_injection_var(good), "{good}");
        }
    }

    #[test]
    fn pdf_first_page_renders() {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let xref = pdf.len();
        pdf += "xref\n0 4\n0000000000 65535 f \n";
        offsets.iter().for_each(|o| pdf += &format!("{o:010} 00000 n \n"));
        pdf += &format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        let dir = crate::paths::tests::temp_dir("pdf");
        let file = dir.join("a.pdf");
        std::fs::write(&file, pdf).unwrap();
        let (png, pages) = pdf_first_page(&file.to_string_lossy(), 240).expect("PDF 렌더링");
        assert_eq!(pages, 1);
        assert!(png.starts_with(b"\x89PNG"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 임시 파일 하나가 휴지통에 남는다: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn recycle_bin_delete() {
        let dir = crate::paths::tests::temp_dir("recycle");
        let file = paths::join(&dir.to_string_lossy(), "pathdock-recycle-test.txt");
        std::fs::write(&file, "x").unwrap();
        let before = recycle_bin_query().unwrap().0;
        crate::fileops::delete_to_recycle_bin(&file).unwrap();
        assert!(!std::path::Path::new(&file).exists());
        assert!(recycle_bin_query().unwrap().0 > before, "영구 삭제가 아니라 휴지통으로");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 콘솔 창이 잠깐 뜬다. 관리자 권한에서 실행해야 의미가 있다.
    #[test]
    #[ignore]
    fn unelevated_open_drops_privileges() {
        let dir = crate::paths::tests::temp_dir("unelevated");
        let script = dir.join("probe.cmd");
        let result = dir.join("result.txt");
        std::fs::write(&script, "@whoami /groups > \"%~dp0result.tmp\"\r\n@move /y \"%~dp0result.tmp\" \"%~dp0result.txt\" >nul\r\n").unwrap();
        open_unelevated(&script.to_string_lossy(), &dir.to_string_lossy(), "open").unwrap();
        for _ in 0..100 {
            if result.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let groups = String::from_utf8_lossy(&std::fs::read(&result).expect("스크립트가 실행되지 않음")).into_owned();
        assert!(is_elevated(), "시험 자체가 관리자 권한이어야 한다");
        assert!(groups.contains("S-1-16-8192"), "중간 무결성 수준이어야 한다: {groups}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
