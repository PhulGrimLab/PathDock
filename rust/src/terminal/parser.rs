//! VT 시퀀스 파서. ConPTY 읽기 스레드 하나가 소유한다. 화면에 쓰고, 셸 신호는 [`ParserEvent`]로 돌려준다.
use super::screen::{BOLD, INVERSE, ITALIC, Screen, UNDERLINE};

const MAX_OSC: usize = 4096;
const MAX_PARAMS: usize = 32;

#[derive(Debug, PartialEq)]
pub enum ParserEvent {
    /// 셸에 돌려보낼 응답(장치 속성, 커서 위치 등).
    Reply(String),
    Cwd(String),
    Prompt,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    EscapeIntermediate,
    Csi,
    Osc,
    StringIgnore,
}

const BASE16: [u32; 16] = [
    0xFF0C0C0C, 0xFFC50F1F, 0xFF13A10E, 0xFFC19C00, 0xFF0037DA, 0xFF881798, 0xFF3A96DD, 0xFFCCCCCC, 0xFF767676,
    0xFFE74856, 0xFF16C60C, 0xFFF9F1A5, 0xFF3B78FF, 0xFFB4009E, 0xFF61D6D6, 0xFFF2F2F2,
];

/// 256색 팔레트(0xFFRRGGBB). 범위를 벗어나면 0(기본색).
pub fn palette(index: u32) -> u32 {
    let rgb = |r: u32, g: u32, b: u32| 0xFF00_0000 | (r << 16) | (g << 8) | b;
    let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
    match index {
        0..=15 => BASE16[index as usize],
        16..=231 => {
            let i = index - 16;
            rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        232..=255 => {
            let g = 8 + (index - 232) * 10;
            rgb(g, g, g)
        }
        _ => 0,
    }
}

#[derive(Default)]
pub struct Parser {
    state: State,
    utf8: Vec<u8>,
    params: Vec<u32>,
    current: Option<u32>,
    prefix: Option<char>,
    osc: String,
    /// 이 토큰이 붙은 제목만 셸 신호로 믿는다.
    marker_token: Option<String>,
}

impl Parser {
    pub fn with_token(token: impl Into<String>) -> Self {
        Self { marker_token: Some(token.into()), ..Self::default() }
    }

    pub fn feed(&mut self, data: &[u8], screen: &mut Screen, events: &mut Vec<ParserEvent>) {
        self.utf8.extend_from_slice(data);
        let buffer = std::mem::take(&mut self.utf8);
        let mut rest: &[u8] = &buffer;
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    text.chars().for_each(|c| self.process(c, screen, events));
                    break;
                }
                Err(e) => {
                    let (valid, after) = rest.split_at(e.valid_up_to());
                    std::str::from_utf8(valid).unwrap_or_default().chars().for_each(|c| self.process(c, screen, events));
                    let Some(bad) = e.error_len() else {
                        self.utf8 = after.to_vec(); // 다음 조각에서 이어지는 글자.
                        break;
                    };
                    self.process('\u{FFFD}', screen, events);
                    rest = &after[bad..];
                }
            }
        }
    }

    fn process(&mut self, c: char, b: &mut Screen, ev: &mut Vec<ParserEvent>) {
        match self.state {
            State::Ground => match c {
                '\x1b' => self.state = State::Escape,
                c if c < ' ' => execute(c, b),
                '\x7f' => {}
                c => b.put(c as u32),
            },
            State::Escape => self.escape(c, b),
            State::EscapeIntermediate => {
                if c >= '0' {
                    self.state = State::Ground;
                }
            }
            State::Csi => self.csi(c, b, ev),
            State::Osc => match c {
                '\x07' => {
                    self.dispatch_osc(ev);
                    self.state = State::Ground;
                }
                '\x1b' => {
                    self.dispatch_osc(ev); // ESC \ 종결: '\'는 Escape 상태에서 소비한다.
                    self.state = State::Escape;
                }
                c if self.osc.len() < MAX_OSC => self.osc.push(c),
                _ => {}
            },
            State::StringIgnore => match c {
                '\x07' => self.state = State::Ground,
                '\x1b' => self.state = State::Escape,
                _ => {}
            },
        }
    }

    fn escape(&mut self, c: char, b: &mut Screen) {
        self.state = State::Ground;
        match c {
            '[' => {
                self.params.clear();
                self.current = None;
                self.prefix = None;
                self.state = State::Csi;
            }
            ']' => {
                self.osc.clear();
                self.state = State::Osc;
            }
            'P' | 'X' | '^' | '_' => self.state = State::StringIgnore,
            '(' | ')' | '*' | '+' | '#' | '%' | ' ' => self.state = State::EscapeIntermediate,
            '\x1b' => self.state = State::Escape,
            'M' => b.reverse_index(),
            'D' => b.line_feed(),
            'E' => {
                b.carriage_return();
                b.line_feed();
            }
            '7' => b.save_cursor(),
            '8' => b.restore_cursor(),
            'c' => {
                b.set_alternate(false);
                b.set_scroll_region(0, b.rows - 1);
                b.cursor_visible = true;
                b.erase_display(2);
                b.move_to(0, 0);
                reset_sgr(b);
            }
            c if c < ' ' => execute(c, b),
            _ => {}
        }
    }

    fn csi(&mut self, c: char, b: &mut Screen, ev: &mut Vec<ParserEvent>) {
        match c {
            '0'..='9' => self.current = Some((self.current.unwrap_or(0) * 10 + (c as u32 - '0' as u32)).min(65535)),
            ';' | ':' => {
                let v = self.current.take().unwrap_or(0);
                self.add_param(v);
            }
            '?' | '>' | '<' | '=' => self.prefix = Some(c),
            ' '..='/' => {}
            '@'..='~' => {
                if self.current.is_some() || !self.params.is_empty() {
                    let v = self.current.take().unwrap_or(0);
                    self.add_param(v);
                }
                self.dispatch_csi(c, b, ev);
                self.state = State::Ground;
            }
            '\x1b' => self.state = State::Escape,
            c if c < ' ' => execute(c, b),
            _ => self.state = State::Ground,
        }
    }

    fn add_param(&mut self, v: u32) {
        if self.params.len() < MAX_PARAMS {
            self.params.push(v);
        }
    }

    /// 0이거나 없으면 기본값.
    fn p(&self, index: usize, default: u32) -> isize {
        self.params.get(index).copied().filter(|v| *v != 0).unwrap_or(default) as isize
    }

    fn dispatch_csi(&mut self, f: char, b: &mut Screen, ev: &mut Vec<ParserEvent>) {
        if self.prefix == Some('?') && (f == 'h' || f == 'l') {
            for mode in &self.params {
                match mode {
                    25 => b.cursor_visible = f == 'h',
                    47 | 1047 | 1049 => b.set_alternate(f == 'h'),
                    _ => {}
                }
            }
            return;
        }
        if self.prefix.is_some() && f != 'c' {
            return;
        }
        let (n, x, y) = (self.p(0, 1), b.cursor_x as isize, b.cursor_y as isize);
        let count = n as usize;
        let mode = self.params.first().copied().unwrap_or(0);
        match f {
            'A' => b.move_by(0, -n),
            'B' => b.move_by(0, n),
            'C' => b.move_by(n, 0),
            'D' => b.move_by(-n, 0),
            'E' => b.move_to(0, y + n),
            'F' => b.move_to(0, y - n),
            'G' => b.move_to(n - 1, y),
            'd' => b.move_to(x, n - 1),
            'H' | 'f' => b.move_to(self.p(1, 1) - 1, n - 1),
            's' => b.save_cursor(),
            'u' => b.restore_cursor(),
            'J' => b.erase_display(mode),
            'K' => b.erase_line(mode),
            'L' => b.insert_lines(count),
            'M' => b.delete_lines(count),
            'P' => b.delete_chars(count),
            '@' => b.insert_chars(count),
            'X' => b.erase_chars(count),
            'S' => b.scroll_up(count),
            'T' => b.scroll_down(count),
            'r' => b.set_scroll_region(count - 1, self.p(1, b.rows as u32) as usize - 1),
            'm' => self.sgr(b),
            'n' if mode == 6 => reply(ev, format!("\x1b[{};{}R", b.cursor_y + 1, b.cursor_x.min(b.cols - 1) + 1)),
            'n' if mode == 5 => reply(ev, "\x1b[0n".into()),
            // 다른 접두사(`?` 등)는 질의가 아니라 응답 모양이다.
            'c' if matches!(self.prefix, None | Some('>')) => {
                let text = if self.prefix == Some('>') { "\x1b[>0;0;0c" } else { "\x1b[?1;0c" };
                reply(ev, text.into());
            }
            _ => {}
        }
    }

    fn sgr(&mut self, b: &mut Screen) {
        if self.params.is_empty() {
            reset_sgr(b);
            return;
        }
        let mut i = 0;
        while i < self.params.len() {
            let p = self.params[i];
            match p {
                38 | 48 => {
                    let color = match self.params.get(i + 1) {
                        Some(5) if i + 2 < self.params.len() => {
                            i += 2;
                            palette(self.params[i])
                        }
                        Some(2) if i + 4 < self.params.len() => {
                            i += 4;
                            let c = |k: usize| self.params[k] & 0xFF;
                            0xFF00_0000 | (c(i - 2) << 16) | (c(i - 1) << 8) | c(i)
                        }
                        _ => return, // 형식 오류: 나머지를 버린다.
                    };
                    if p == 38 { b.cur_fg = color } else { b.cur_bg = color }
                }
                0 => reset_sgr(b),
                1 => b.cur_attr |= BOLD,
                3 => b.cur_attr |= ITALIC,
                4 => b.cur_attr |= UNDERLINE,
                7 => b.cur_attr |= INVERSE,
                22 => b.cur_attr &= !BOLD,
                23 => b.cur_attr &= !ITALIC,
                24 => b.cur_attr &= !UNDERLINE,
                27 => b.cur_attr &= !INVERSE,
                30..=37 => b.cur_fg = palette(p - 30),
                39 => b.cur_fg = 0,
                40..=47 => b.cur_bg = palette(p - 40),
                49 => b.cur_bg = 0,
                90..=97 => b.cur_fg = palette(p - 90 + 8),
                100..=107 => b.cur_bg = palette(p - 100 + 8),
                _ => {}
            }
            i += 1;
        }
    }

    fn dispatch_osc(&mut self, ev: &mut Vec<ParserEvent>) {
        let (command, payload) = self.osc.split_once(';').unwrap_or((&self.osc, ""));
        match command {
            "0" | "2" => {
                // 제목 신호: "PD:{토큰}:{번호}:{경로}"
                let prefix = match &self.marker_token {
                    Some(t) => format!("PD:{t}:"),
                    None => "PD:".into(),
                };
                let Some((_, path)) = payload.strip_prefix(&prefix).and_then(|r| r.split_once(':')) else { return };
                // cmd 프롬프트는 "?시각"을 붙인다. 명령 실행 중에는 그 뒤에 " - 명령"이 붙으므로 신호로 보지 않는다.
                let (path, time) = path.split_once('?').unwrap_or((path, ""));
                if !time.chars().all(|c| c.is_ascii_digit() || " :.,".contains(c)) {
                    return;
                }
                if !path.is_empty() {
                    ev.push(ParserEvent::Cwd(path.to_string()));
                }
                ev.push(ParserEvent::Prompt);
            }
            "9" if self.marker_token.is_none() => {
                if let Some(p) = payload.strip_prefix("9;") {
                    ev.push(ParserEvent::Cwd(p.trim_matches('"').to_string()));
                }
            }
            "133" if self.marker_token.is_none() && payload.starts_with('A') => ev.push(ParserEvent::Prompt),
            _ => {} // OSC 52(클립보드 쓰기) 등은 무시한다.
        }
    }
}

/// 한 번에 받은 출력에 대한 응답 수 상한. 질의를 가득 담은 파일이 셸 입력을 채우지 않게 한다.
const MAX_REPLIES: usize = 16;

fn reply(ev: &mut Vec<ParserEvent>, text: String) {
    if ev.iter().filter(|e| matches!(e, ParserEvent::Reply(_))).count() < MAX_REPLIES {
        ev.push(ParserEvent::Reply(text));
    }
}

fn execute(c: char, b: &mut Screen) {
    match c {
        '\r' => b.carriage_return(),
        '\n' | '\x0b' | '\x0c' => b.line_feed(),
        '\x08' => b.backspace(),
        '\t' => b.tab(),
        _ => {}
    }
}

fn reset_sgr(b: &mut Screen) {
    b.cur_fg = 0;
    b.cur_bg = 0;
    b.cur_attr = 0;
}
