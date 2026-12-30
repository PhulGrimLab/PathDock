//! 터미널 세션: ConPTY + VT 파서 + 화면 버퍼 + 셸 상태(대기/실행 중, 현재 경로, 보류된 이동).
pub mod parser;
pub mod pty;
pub mod screen;
pub mod text;

use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;
use crate::settings::TerminalShell;
use crate::{logger, paths};
use parser::{Parser, ParserEvent};
use pty::Pty;
use screen::Screen;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    /// 셸의 현재 경로가 바뀜. from_request는 앱이 주입한 이동의 결과인지.
    Cwd { path: String, from_request: bool },
    Idle(bool),
    Exited(u32),
}

pub struct State {
    pub screen: Screen,
    parser: Parser,
    shell: TerminalShell,
    pub idle: bool,
    pub cwd: Option<String>,
    pub pending: Option<String>,
    /// 주입한 cd가 아직 끝나지 않았을 때의 목적지.
    heading: Option<String>,
    expected: Option<String>,
    events: Vec<SessionEvent>,
}

struct Shared {
    state: Mutex<State>,
    pty: Mutex<Option<Pty>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

pub struct Session {
    shared: Arc<Shared>,
}

fn system_directory() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() { r"C:\Windows\System32".into() } else { String::from_utf16_lossy(&buf[..n]) }
}

/// 셸 신호 위조를 막는 실행별 토큰.
fn new_token() -> String {
    format!("{:032x}", unsafe { CoCreateGuid() }.map(|g| g.to_u128()).unwrap_or_default())
}

/// 관리자만 쓸 수 있는 모듈 폴더. 사용자 모듈 폴더의 모듈(PSReadLine 등)은 -NoProfile이어도 자동으로
/// 로드되므로, 시작 전에 환경 변수로 검색 경로를 이것만 남긴다(-Command에서 바꾸면 이미 늦다).
fn system_module_path(system: &str) -> String {
    let program_files = crate::win::known_folder(&FOLDERID_ProgramFiles).unwrap_or_else(|| r"C:\Program Files".into());
    format!(r"{system}\WindowsPowerShell\v1.0\Modules;{program_files}\WindowsPowerShell\Modules")
}

pub fn shell_integration_command(token: &str) -> String {
    format!(
        "$global:__pdT='{token}';$global:__pdN=0;$global:__pdOrigPrompt=$function:prompt;\
         function global:prompt{{$p='';try{{if((Get-Location).Provider.Name -eq 'FileSystem'){{$p=(Get-Location).ProviderPath}}}}catch{{}};\
         $global:__pdN++;$Host.UI.RawUI.WindowTitle='PD:'+$global:__pdT+':'+$global:__pdN+':'+$p;& $global:__pdOrigPrompt}}"
    )
}

/// 자동으로 보낼 수 없는 경로면 None.
pub fn change_directory_command(shell: TerminalShell, path: &str) -> Option<String> {
    // 제어 문자는 명령을 끊고, cmd는 따옴표 안의 %변수%도 펼친다.
    if path.chars().any(char::is_control) || (shell == TerminalShell::CommandPrompt && text::expands_in_cmd(path)) {
        return None;
    }
    Some(match shell {
        TerminalShell::CommandPrompt => {
            let verb = if path.starts_with(r"\\") { "pushd" } else { "cd /d" };
            format!("{verb} \"{path}\"\r")
        }
        TerminalShell::PowerShell => format!("Set-Location -LiteralPath '{}'\r", text::escape_single_quoted(path)),
    })
}

impl Shared {
    fn write(&self, data: &str) {
        if let Some(pty) = self.pty.lock().unwrap().as_ref() {
            pty.write(data.as_bytes());
        }
    }

    /// 입력하던 줄을 Esc로 비우고 명령을 보낸다(뒤에 이어 붙어 엉뚱한 명령이 실행되지 않게).
    fn inject_cd(&self, path: &str) {
        let command = {
            let mut s = self.state.lock().unwrap();
            let Some(command) = change_directory_command(s.shell, path) else {
                logger::warn(format!("터미널로 보낼 수 없는 경로: {path}"));
                return;
            };
            s.expected = paths::normalize(path);
            s.heading = s.expected.clone();
            s.set_idle(false);
            command
        };
        logger::info(format!("터미널 cd 주입: {path}"));
        self.write(&format!("\x1b{command}"));
    }

    fn on_output(&self, data: &[u8]) {
        let mut replies = Vec::new();
        let mut cd = None;
        {
            let mut guard = self.state.lock().unwrap();
            let s = &mut *guard;
            let mut events = Vec::new();
            s.parser.feed(data, &mut s.screen, &mut events);
            for event in events {
                match event {
                    ParserEvent::Reply(r) => replies.push(r),
                    ParserEvent::Cwd(p) => s.cwd_reported(&p),
                    ParserEvent::Prompt => {
                        s.set_idle(true);
                        s.heading = None;
                        if let Some(p) = s.pending.take()
                            && !s.cwd.as_deref().is_some_and(|c| paths::are_same(c, &p))
                        {
                            cd = Some(p);
                        }
                    }
                }
            }
        }
        replies.iter().for_each(|r| self.write(r));
        if let Some(path) = cd {
            self.inject_cd(&path);
        }
        (self.wake)();
    }
}

impl State {
    fn set_idle(&mut self, idle: bool) {
        if self.idle != idle {
            self.idle = idle;
            self.events.push(SessionEvent::Idle(idle));
        }
    }

    fn cwd_reported(&mut self, path: &str) {
        let Some(path) = paths::normalize(path) else { return };
        if self.cwd.as_deref().is_some_and(|c| paths::are_same(c, &path)) {
            return;
        }
        self.cwd = Some(path.clone());
        let from_request = self.expected.as_deref().is_some_and(|e| paths::are_same(e, &path));
        if from_request {
            self.expected = None;
        }
        self.events.push(SessionEvent::Cwd { path, from_request });
    }
}

impl Session {
    /// 셸을 시작한다. `wake`는 화면이나 상태가 바뀔 때 임의의 스레드에서 불린다.
    pub fn start(
        cols: usize,
        rows: usize,
        cwd: Option<&str>,
        shell: TerminalShell,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Session> {
        let token = new_token();
        let parser = Parser::with_token(token.clone());
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                screen: Screen::new(cols, rows),
                parser,
                shell,
                idle: false,
                cwd: None,
                pending: None,
                heading: None,
                expected: None,
                events: Vec::new(),
            }),
            pty: Mutex::new(None),
            wake: Box::new(wake),
        });
        let system = system_directory();
        // 관리자 권한 셸이므로 일반 권한이 바꿀 수 있는 프로필(-NoProfile)과 AutoRun(/D)은 실행하지 않는다.
        let modules = system_module_path(&system);
        let power_shell_env = [("PSModulePath", modules.as_str())];
        let (command, env): (String, &[(&str, &str)]) = match shell {
            // -EncodedCommand는 PowerShell 5.1이 CLIXML을 출력해 화면을 더럽히므로 -Command로 넘긴다.
            TerminalShell::PowerShell => (
                format!(
                    "\"{system}\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoLogo -NoProfile -NoExit -ExecutionPolicy Bypass -Command \"{}\"",
                    shell_integration_command(&token)
                ),
                &power_shell_env,
            ),
            // cmd는 현재 폴더의 실행 파일을 먼저 찾는다. 관리자 권한 앱이 폴더를 따라 이동하므로 그 검색을 끈다.
            TerminalShell::CommandPrompt => (
                format!("\"{system}\\cmd.exe\" /D /K prompt $E]0;PD:{token}:0:$P?$T$E\\$P$G"),
                &[("NoDefaultCurrentDirectoryInExePath", "1")],
            ),
        };
        logger::info(format!("터미널 시작: shell={shell:?} cwd={cwd:?}"));
        // 시작 직후의 장치 질의 응답이 버려지지 않도록, pty를 저장할 때까지 잠금을 쥔다.
        let mut slot = shared.pty.lock().unwrap();
        let (out, exit) = (shared.clone(), shared.clone());
        let pty = Pty::spawn(
            &command,
            cwd,
            cols,
            rows,
            env,
            move |data| out.on_output(data),
            move |code| {
                logger::info(format!("터미널 종료: exit={code}"));
                exit.state.lock().unwrap().events.push(SessionEvent::Exited(code));
                (exit.wake)();
            },
        )?;
        *slot = Some(pty);
        drop(slot);
        Ok(Session { shared })
    }

    /// 화면과 상태. 그리는 동안만 짧게 잡는다.
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock().unwrap()
    }

    pub fn take_events(&self) -> Vec<SessionEvent> {
        std::mem::take(&mut self.shared.state.lock().unwrap().events)
    }

    /// 사용자 입력. Enter가 들어 있으면 실행 중으로 본다.
    pub fn send_input(&self, input: &str) {
        if input.contains('\r') {
            let mut s = self.state();
            s.set_idle(false);
            s.heading = None;
        }
        self.shared.write(input);
    }

    /// 셸이 향하는 폴더: 이동 중이면 그 목적지, 아니면 현재 폴더.
    pub fn heading(&self) -> Option<String> {
        let s = self.state();
        s.heading.clone().or_else(|| s.cwd.clone())
    }

    /// 보류한 이동을 버린다(그 뒤에 목적지가 바뀌었을 때).
    pub fn cancel_pending(&self) {
        self.state().pending = None;
    }

    pub fn can_cd(&self, path: &str) -> bool {
        change_directory_command(self.state().shell, path).is_some()
    }

    /// 셸을 path로 이동시킨다. 실행 중이면 마지막 요청만 보류했다가 다음 프롬프트에 적용하고 false.
    pub fn request_cd(&self, path: &str) -> bool {
        {
            let mut s = self.state();
            if !s.idle {
                s.pending = Some(path.to_string());
                logger::info(format!("터미널 Busy - 이동 보류: {path}"));
                return false;
            }
        }
        self.shared.inject_cd(path);
        true
    }

    pub fn clear_screen(&self) {
        let (idle, shell) = {
            let s = self.state();
            (s.idle, s.shell)
        };
        if idle {
            self.send_input(if shell == TerminalShell::CommandPrompt { "\x1bcls\r" } else { "\x1bClear-Host\r" });
        } else {
            let mut s = self.state();
            s.screen.erase_display(3);
            s.screen.move_to(0, 0);
        }
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        {
            let mut s = self.state();
            if s.screen.cols == cols && s.screen.rows == rows {
                return;
            }
            s.screen.resize(cols, rows);
        }
        if let Some(pty) = self.shared.pty.lock().unwrap().as_ref() {
            pty.resize(cols, rows);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 읽기 스레드가 Shared를 붙들고 있으므로 Pty는 여기서 꺼내 닫아야 한다.
        self.shared.pty.lock().unwrap().take();
    }
}

#[cfg(test)]
mod tests {
    use super::text::*;
    use super::*;
    use std::time::{Duration, Instant};

    fn feed(screen: &mut Screen, parser: &mut Parser, s: &[u8]) -> Vec<ParserEvent> {
        let mut ev = Vec::new();
        parser.feed(s, screen, &mut ev);
        ev
    }

    #[test]
    fn vt_basics() {
        let (mut s, mut p) = (Screen::new(10, 3), Parser::default());
        let korean = "한글".as_bytes();
        feed(&mut s, &mut p, &korean[..2]); // 글자 중간에서 끊긴 조각.
        feed(&mut s, &mut p, &korean[2..]);
        assert_eq!(s.visible_text(), "한글");
        assert_eq!(s.cursor_x, 4);
        feed(&mut s, &mut p, b"\x1b[2J\x1b[H\x1b[31mred\x1b[0m\r\n2\r\n3\r\n4");
        assert_eq!(s.visible_text(), "2\n3\n4");
        assert_eq!(s.scrollback_len(), 1);
        assert_eq!(s.line(-1)[0].fg, parser::palette(1));
        let ev = feed(&mut s, &mut p, b"\x1b[6n");
        assert_eq!(ev, [ParserEvent::Reply("\x1b[3;2R".into())]);
        feed(&mut s, &mut p, b"\x1b[?1049h\x1b[2;3r\x1b[999999S");
        s.resize(5, 2);
        feed(&mut s, &mut p, b"\x1b[?1049l\x1b[99;99H\x1b[99@\x1b[99P\x1b[99L\x1b[99Mz");
        assert_eq!((s.cols, s.rows), (5, 2));
    }

    #[test]
    fn running_command_title_is_not_a_prompt() {
        let mut s = Screen::new(10, 3);
        let mut p = Parser::with_token("abc");
        assert!(feed(&mut s, &mut p, b"\x1b]0;PD:abc:0:C:\\x?12:00:00.00 - ping -n 3 127.0.0.1\x07").is_empty());
    }

    #[test]
    fn device_queries_are_limited() {
        let mut s = Screen::new(10, 3);
        let mut p = Parser::with_token("abc");
        assert!(feed(&mut s, &mut p, b"\x1b[?1;0c").is_empty());
        assert_eq!(feed(&mut s, &mut p, &b"\x1b[c".repeat(1000)).len(), 16);
    }

    #[test]
    fn title_marker_needs_token() {
        let mut s = Screen::new(10, 3);
        let mut p = Parser::with_token("abc");
        assert!(feed(&mut s, &mut p, b"\x1b]0;PD:zzz:1:C:\\x\x07").is_empty());
        assert!(feed(&mut s, &mut p, b"\x1b]133;A\x07").is_empty());
        let ev = feed(&mut s, &mut p, b"\x1b]0;PD:abc:0:C:\\x?12:00\x1b\\");
        assert_eq!(ev, [ParserEvent::Cwd(r"C:\x".into()), ParserEvent::Prompt]);
    }

    #[test]
    fn paste_and_quoting() {
        assert_eq!(normalize_paste("a\r\nb\n\x1b[31m\t"), "a\rb\r[31m\t");
        assert_eq!(paste_line_count("a\rb\r"), 2);
        assert_eq!(quote_path(r"C:\a b\it's", TerminalShell::PowerShell).unwrap(), r"'C:\a b\it''s'");
        assert_eq!(quote_path(r"C:\a&b", TerminalShell::CommandPrompt).unwrap(), "\"C:\\a&b\"");
        assert_eq!(quote_path("a\nb", TerminalShell::PowerShell), None);
        assert_eq!(change_directory_command(TerminalShell::CommandPrompt, r"\\s\h").unwrap(), "pushd \"\\\\s\\h\"\r");
        assert_eq!(change_directory_command(TerminalShell::CommandPrompt, r"C:\%E%"), None);
        assert!(change_directory_command(TerminalShell::CommandPrompt, r"C:\100%").is_some());
        assert_eq!(change_directory_command(TerminalShell::PowerShell, "C:\\a\rcalc"), None);
        assert_eq!(quote_path(r"C:\%E%", TerminalShell::CommandPrompt), None);
        for quote in ['\u{201C}', '\u{201D}', '\u{201E}'] {
            let quoted = quote_path(&format!(r"C:\a{quote}"), TerminalShell::PowerShell).unwrap();
            assert!(quoted.starts_with('\''), "{quoted}");
        }
        let modules = system_module_path(r"C:\Windows\System32");
        let profile = crate::win::user_profile().to_lowercase();
        assert!(modules.split(';').all(|p| !p.to_lowercase().starts_with(&profile)), "{modules}");
        assert_eq!(tab_title(TerminalShell::PowerShell, Some(r"C:\")), "PowerShell · C:");
        assert_eq!(tab_title(TerminalShell::CommandPrompt, None), "cmd");
    }

    fn wait(session: &Session, what: &str, f: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !f(&session.state()) {
            assert!(start.elapsed() < Duration::from_secs(30), "{what} 대기 시간 초과:\n{}", session.state().screen.all_text());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// 실제 셸: 프롬프트 신호, 따옴표가 필요한 폴더로 cd, 실행 중 보류 이동, 출력, 종료.
    fn real_shell(shell: TerminalShell, slow_command: &str) {
        let dir = crate::paths::tests::temp_dir("pty");
        let special = dir.join("한글 & it's (x)");
        std::fs::create_dir_all(&special).unwrap();
        let (start, target) = (dir.to_string_lossy().into_owned(), special.to_string_lossy().into_owned());
        let session = Session::start(200, 30, Some(&start), shell, || {}).unwrap();
        wait(&session, "첫 프롬프트", |s| s.idle && s.cwd.is_some());

        assert!(session.request_cd(&target));
        wait(&session, "cd", |s| s.idle && s.cwd.as_deref().is_some_and(|c| paths::are_same(c, &target)));
        assert!(session.take_events().iter().any(|e| matches!(e, SessionEvent::Cwd { from_request: true, .. })));

        session.send_input(&format!("{slow_command}\r"));
        assert!(!session.request_cd(&start), "실행 중에는 보류");
        wait(&session, "보류 이동", |s| s.idle && s.cwd.as_deref().is_some_and(|c| paths::are_same(c, &start)));

        session.send_input("echo pd-%OS%-ok\r");
        wait(&session, "출력", |s| s.screen.all_text().contains(if shell == TerminalShell::CommandPrompt { "pd-Windows_NT-ok" } else { "pd-%OS%-ok" }));
        session.send_input("exit\r");
        let begin = Instant::now();
        while !session.take_events().iter().any(|e| matches!(e, SessionEvent::Exited(_))) {
            assert!(begin.elapsed() < Duration::from_secs(20), "종료 대기 시간 초과");
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(session);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn real_powershell() {
        real_shell(TerminalShell::PowerShell, "Start-Sleep -Seconds 2");
    }

    #[test]
    fn real_cmd() {
        real_shell(TerminalShell::CommandPrompt, "ping -n 3 127.0.0.1 >nul");
    }
}

