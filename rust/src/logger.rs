//! 비동기 파일 로거. Owner: main, Lifetime: 프로세스 전체. 호출은 어느 스레드에서나 가능(채널에 넣기만 한다),
//! 파일 쓰기는 전용 스레드 하나만 한다. 로거가 초기화되지 않았으면(시험) 조용히 버린다.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use windows::Win32::System::SystemInformation::GetLocalTime;

const QUEUE_CAPACITY: usize = 2048;
const RETENTION_DAYS: u64 = 14;

enum Message {
    Line(String),
    Stop,
}

static SENDER: OnceLock<SyncSender<Message>> = OnceLock::new();

pub struct LoggerGuard(Option<JoinHandle<()>>);

impl Drop for LoggerGuard {
    fn drop(&mut self) {
        if let Some(tx) = SENDER.get() {
            let _ = tx.send(Message::Stop);
        }
        if let Some(t) = self.0.take() {
            let _ = t.join();
        }
    }
}

pub fn init(data_dir: &Path) -> LoggerGuard {
    let dir = data_dir.join("logs");
    let (tx, rx) = sync_channel(QUEUE_CAPACITY);
    if SENDER.set(tx).is_err() {
        return LoggerGuard(None);
    }
    let thread = std::thread::Builder::new()
        .name("logger".into())
        .spawn(move || write_loop(dir, rx))
        .ok();
    LoggerGuard(thread)
}

fn write_loop(dir: PathBuf, rx: Receiver<Message>) {
    // 링크로 바뀐 폴더에는 쓰지 않는다(관리자 권한 앱이 링크를 따라 다른 곳에 쓰지 않도록).
    if fs::create_dir_all(&dir).is_err() || crate::paths::is_reparse_point(&dir) {
        return;
    }
    delete_old(&dir);
    while let Ok(Message::Line(line)) = rx.recv() {
        let now = unsafe { GetLocalTime() };
        let path = dir.join(format!("pathdock-{:04}{:02}{:02}.log", now.wYear, now.wMonth, now.wDay));
        if crate::paths::is_reparse_point(&path) {
            continue;
        }
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn delete_old(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let limit = std::time::Duration::from_secs(RETENTION_DAYS * 24 * 3600);
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if name.starts_with("pathdock-") && name.ends_with(".log") && old.is_some_and(|a| a > limit) {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn push(level: &str, message: &str) {
    let Some(tx) = SENDER.get() else { return };
    let now = unsafe { GetLocalTime() };
    // 파일 이름 등에 섞인 제어 문자로 로그 줄이 위조되지 않게 공백으로 바꾼다.
    let clean: String = message.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = format!(
        "{:02}:{:02}:{:02}.{:03} [{level}] {clean}",
        now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
    );
    let _ = tx.try_send(Message::Line(line)); // 큐가 가득 차면 버린다: 호출 스레드를 막지 않는다.
}

pub fn info(message: impl AsRef<str>) {
    push("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    push("WARN", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    push("ERROR", message.as_ref());
}
