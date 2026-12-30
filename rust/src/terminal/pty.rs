//! Windows 의사 콘솔(ConPTY)과 그 안의 셸 프로세스. 읽기/대기/쓰기 스레드를 하나씩 둔다.
//! 입력은 큐에 넣고 쓰기 스레드가 파이프에 쓰므로 자식이 입력을 읽지 않아도 호출 측은 멈추지 않는다.
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{HSTRING, PWSTR};

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

pub struct Pty {
    /// 닫으면 None(이후의 크기 변경은 무시).
    console: Arc<Mutex<Option<isize>>>,
    /// 대기 스레드와 함께 가진다. 둘 다 놓아야 닫히므로 닫힌(재사용된) 핸들을 건드리지 않는다.
    process: Arc<OwnedHandle>,
    input: Sender<Vec<u8>>,
    closed: Arc<AtomicBool>,
}

fn pipe() -> io::Result<(HANDLE, HANDLE)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    unsafe { CreatePipe(&mut read, &mut write, None, 0) }?;
    Ok((read, write))
}

fn owned_file(h: HANDLE) -> File {
    File::from(unsafe { OwnedHandle::from_raw_handle(h.0) })
}

fn size(cols: usize, rows: usize) -> COORD {
    COORD { X: cols.clamp(1, 1000) as i16, Y: rows.clamp(1, 1000) as i16 }
}

/// 현재 환경에 extra를 덮어쓴 환경 블록.
fn environment_block(
    base: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    extra: &[(&str, &str)],
) -> Vec<u16> {
    let mut vars: std::collections::BTreeMap<String, (String, String)> = base
        .filter(|(k, _)| !crate::win::is_runtime_injection_var(&k.to_string_lossy()))
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .map(|(k, v)| (k.to_uppercase(), (k, v)))
        .collect();
    for (k, v) in extra {
        vars.insert(k.to_uppercase(), (k.to_string(), v.to_string()));
    }
    let mut block: Vec<u16> = vars.values().flat_map(|(k, v)| format!("{k}={v}\0").encode_utf16().collect::<Vec<_>>()).collect();
    block.push(0);
    block
}

impl Pty {
    /// 셸을 시작한다. `on_output`은 읽기 스레드, `on_exit`은 대기 스레드에서 부른다(Drop으로 끝낸 경우에는 부르지 않는다).
    pub fn spawn(
        command_line: &str,
        cwd: Option<&str>,
        cols: usize,
        rows: usize,
        extra_env: &[(&str, &str)],
        mut on_output: impl FnMut(&[u8]) + Send + 'static,
        on_exit: impl FnOnce(u32) + Send + 'static,
    ) -> io::Result<Pty> {
        let (in_read, in_write) = pipe()?;
        let in_write = owned_file(in_write);
        let (out_read, out_write) = match pipe() {
            Ok(p) => p,
            Err(e) => {
                let _ = unsafe { CloseHandle(in_read) };
                return Err(e);
            }
        };
        let out_read = owned_file(out_read);
        let console = unsafe { CreatePseudoConsole(size(cols, rows), in_read, out_write, 0) };
        // 의사 콘솔 쪽 끝점은 복제되므로 우리 사본은 닫는다.
        unsafe {
            let _ = CloseHandle(in_read);
            let _ = CloseHandle(out_write);
        }
        let console = console?;

        let process = unsafe { start_process(console, command_line, cwd, extra_env) }.inspect_err(|_| unsafe {
            ClosePseudoConsole(console);
        })?;

        let process = Arc::new(process);
        let closed = Arc::new(AtomicBool::new(false));
        let mut reader = out_read;
        std::thread::Builder::new().name("conpty-read".into()).spawn({
            let closed = closed.clone();
            move || {
                let mut buf = [0u8; 8192];
                // 닫은 뒤에도 끝까지 비워야 ClosePseudoConsole이 멈추지 않는다.
                while let Ok(n @ 1..) = reader.read(&mut buf) {
                    if !closed.load(Ordering::Relaxed) {
                        on_output(&buf[..n]);
                    }
                }
            }
        })?;
        std::thread::Builder::new().name("conpty-wait".into()).spawn({
            let closed = closed.clone();
            let process = process.clone();
            move || {
                let mut code = 0;
                unsafe {
                    WaitForSingleObject(raw(&process), INFINITE);
                    let _ = GetExitCodeProcess(raw(&process), &mut code);
                }
                if !closed.load(Ordering::Relaxed) {
                    on_exit(code);
                }
            }
        })?;
        let (input, queue) = channel::<Vec<u8>>();
        std::thread::Builder::new().name("conpty-write".into()).spawn(move || {
            let mut writer = in_write;
            for data in queue {
                if writer.write_all(&data).is_err() {
                    break; // 셸이 이미 끝남.
                }
            }
        })?;
        Ok(Pty { console: Arc::new(Mutex::new(Some(console.0))), process, input, closed })
    }

    pub fn write(&self, data: &[u8]) {
        let _ = self.input.send(data.to_vec());
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        if let Some(h) = *self.console.lock().unwrap() {
            let _ = unsafe { ResizePseudoConsole(HPCON(h), size(cols, rows)) };
        }
    }
}

unsafe fn start_process(console: HPCON, command_line: &str, cwd: Option<&str>, extra_env: &[(&str, &str)]) -> io::Result<OwnedHandle> {
    unsafe {
        let mut bytes = 0usize;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut bytes);
        let mut attributes = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(attributes.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes)?;
        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // 표준 핸들을 비워 두어야 자식이 의사 콘솔만 쓴다.
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.lpAttributeList = list;
        let mut command: Vec<u16> = command_line.encode_utf16().chain([0]).collect();
        let environment = environment_block(std::env::vars_os(), extra_env);
        let cwd = cwd.map(HSTRING::from);
        let mut pi = PROCESS_INFORMATION::default();
        let result = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            Some(console.0 as *const c_void),
            size_of::<HPCON>(),
            None,
            None,
        )
        .and_then(|()| {
            CreateProcessW(
                None,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                Some(environment.as_ptr().cast()),
                cwd.as_ref().map_or(windows::core::PCWSTR::null(), |c| windows::core::PCWSTR(c.as_ptr())),
                &si.StartupInfo,
                &mut pi,
            )
        });
        DeleteProcThreadAttributeList(list);
        result?;
        let _ = CloseHandle(pi.hThread);
        Ok(OwnedHandle::from_raw_handle(pi.hProcess.0))
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // 이미 끝난 프로세스면 실패할 뿐이다.
        unsafe {
            let _ = TerminateProcess(raw(&self.process), 0);
        }
        // ClosePseudoConsole은 출력이 비워질 때까지 멈출 수 있어 별도 스레드에서 부른다.
        if let Some(h) = self.console.lock().unwrap().take() {
            std::thread::spawn(move || unsafe { ClosePseudoConsole(HPCON(h)) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_drops_injection_variables_and_applies_overrides() {
        let base = [("Path", "a"), ("COR_PROFILER_PATH", "evil.dll"), ("PSModulePath", "user")];
        let base = base.iter().map(|(k, v)| (k.into(), v.into()));
        let block = String::from_utf16(&environment_block(base, &[("PSModulePath", "system")])).unwrap();
        let vars: Vec<&str> = block.split('\0').filter(|s| !s.is_empty()).collect();
        assert_eq!(vars, ["Path=a", "PSModulePath=system"]);
    }
}
