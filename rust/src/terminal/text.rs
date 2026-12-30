//! 터미널 글자 처리: 선택 영역, 색 테마, 붙여넣기 방어, 경로 따옴표, 탭 제목.
use super::parser::palette;
use super::screen::{Screen, row_text};
use crate::settings::TerminalShell;

/// (줄, 열). 음수 줄은 스크롤백.
pub type CellPos = (isize, usize);

#[derive(Default)]
pub struct Selection {
    anchor: CellPos,
    end: CellPos,
    scrolled: u64,
    pub active: bool,
    pub dragging: bool,
}

impl Selection {
    pub fn begin(&mut self, cell: CellPos, scrolled_lines: u64) {
        (self.anchor, self.end, self.scrolled) = (cell, cell, scrolled_lines);
        self.active = false;
        self.dragging = true;
    }

    pub fn extend(&mut self, cell: CellPos) {
        self.end = cell;
        self.active = self.end != self.anchor;
    }

    /// 공백이 아닌 연속 글자를 선택한다.
    pub fn select_word(&mut self, s: &Screen, cell: CellPos) -> bool {
        let row = s.line(cell.0);
        let blank = |i: usize| row[i].ch == 0 || row[i].ch == ' ' as u32;
        // 전각 글자의 뒤 칸은 단어의 일부로 본다.
        let in_word = |i: usize| !blank(i) || row[i].attr & super::screen::WIDE_TRAIL != 0;
        if cell.1 >= row.len() || !in_word(cell.1) {
            return false;
        }
        let (mut from, mut to) = (cell.1, cell.1);
        while from > 0 && in_word(from - 1) {
            from -= 1;
        }
        while to + 1 < row.len() && in_word(to + 1) {
            to += 1;
        }
        (self.anchor, self.end) = ((cell.0, from), (cell.0, to));
        self.scrolled = s.scrolled_lines;
        self.active = true;
        true
    }

    /// 출력으로 화면이 밀린 만큼 선택도 옮긴다.
    pub fn follow_scroll(&mut self, s: &Screen) {
        if !self.active && !self.dragging || s.scrolled_lines == self.scrolled {
            return;
        }
        let shift = (s.scrolled_lines - self.scrolled).min(isize::MAX as u64 / 2) as isize;
        self.anchor.0 -= shift;
        self.end.0 -= shift;
        self.scrolled = s.scrolled_lines;
        let oldest = -(s.scrollback_len() as isize);
        if self.anchor.0.max(self.end.0) < oldest {
            self.active = false;
            self.dragging = false;
        } else {
            self.anchor.0 = self.anchor.0.max(oldest);
            self.end.0 = self.end.0.max(oldest);
        }
    }

    fn ordered(&self) -> (CellPos, CellPos) {
        if self.end < self.anchor { (self.end, self.anchor) } else { (self.anchor, self.end) }
    }

    /// 이 줄에서 선택된 열 범위(양 끝 포함).
    pub fn row_range(&self, line: isize, cols: usize) -> Option<(usize, usize)> {
        let (start, stop) = self.ordered();
        if !self.active || line < start.0 || line > stop.0 {
            return None;
        }
        let from = if line == start.0 { start.1 } else { 0 };
        let to = if line == stop.0 { stop.1 } else { cols.saturating_sub(1) };
        (to >= from).then_some((from, to))
    }

    pub fn extract(&self, s: &Screen) -> String {
        let (a, b) = self.ordered();
        let lines: Vec<String> = (a.0..=b.0)
            .map(|line| {
                let row = s.line(line);
                let from = if line == a.0 { a.1 } else { 0 };
                let to = if line == b.0 { b.1 + 1 } else { row.len() }.min(row.len());
                row_text(row.get(from..to).unwrap_or_default()).trim_end().to_string()
            })
            .collect();
        lines.join("\r\n")
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ColorScheme {
    pub key: &'static str,
    pub name: &'static str,
    pub background: u32,
    pub foreground: u32,
    pub ansi: [u32; 16],
}

impl ColorScheme {
    /// 셀의 색(Campbell RGB)을 현재 테마 색으로 바꾼다.
    pub fn themed(&self, argb: u32) -> u32 {
        (0..16).find(|i| palette(*i) == argb).map(|i| self.ansi[i as usize]).unwrap_or(argb)
    }
}

const fn opaque(c: [u32; 16]) -> [u32; 16] {
    let mut out = c;
    let mut i = 0;
    while i < 16 {
        out[i] |= 0xFF00_0000;
        i += 1;
    }
    out
}

pub const THEMES: [ColorScheme; 5] = [
    ColorScheme {
        key: "Campbell",
        name: "기본 (어두움)",
        background: 0xFF0C0C0C,
        foreground: 0xFFCCCCCC,
        ansi: opaque([
            0x0C0C0C, 0xC50F1F, 0x13A10E, 0xC19C00, 0x0037DA, 0x881798, 0x3A96DD, 0xCCCCCC, 0x767676, 0xE74856, 0x16C60C,
            0xF9F1A5, 0x3B78FF, 0xB4009E, 0x61D6D6, 0xF2F2F2,
        ]),
    },
    ColorScheme {
        key: "OneDark",
        name: "One Dark",
        background: 0xFF282C34,
        foreground: 0xFFABB2BF,
        ansi: opaque([
            0x3F4451, 0xE06C75, 0x98C379, 0xE5C07B, 0x61AFEF, 0xC678DD, 0x56B6C2, 0xABB2BF, 0x4F5666, 0xFF7A85, 0xA9D98A,
            0xF0CB8B, 0x7BBFFF, 0xD68BEB, 0x6CC6D3, 0xFFFFFF,
        ]),
    },
    ColorScheme {
        key: "Dracula",
        name: "Dracula",
        background: 0xFF282A36,
        foreground: 0xFFF8F8F2,
        ansi: opaque([
            0x21222C, 0xFF5555, 0x50FA7B, 0xF1FA8C, 0xBD93F9, 0xFF79C6, 0x8BE9FD, 0xF8F8F2, 0x6272A4, 0xFF6E6E, 0x69FF94,
            0xFFFFA5, 0xD6ACFF, 0xFF92DF, 0xA4FFFF, 0xFFFFFF,
        ]),
    },
    ColorScheme {
        key: "SolarizedDark",
        name: "Solarized Dark",
        background: 0xFF002B36,
        foreground: 0xFF839496,
        ansi: opaque([
            0x073642, 0xDC322F, 0x859900, 0xB58900, 0x268BD2, 0xD33682, 0x2AA198, 0xEEE8D5, 0x586E75, 0xE0603A, 0x8BA500,
            0xD9A400, 0x4AA3E8, 0xE0509A, 0x4CBDB3, 0xFDF6E3,
        ]),
    },
    ColorScheme {
        key: "Light",
        name: "밝음",
        background: 0xFFFFFFFF,
        foreground: 0xFF1E1E1E,
        ansi: opaque([
            0x000000, 0xCD3131, 0x00A000, 0x949800, 0x0451A5, 0xBC05BC, 0x0598BC, 0x555555, 0x666666, 0xCD3131, 0x14CE14,
            0xB5BA00, 0x0451A5, 0xBC05BC, 0x0598BC, 0xA5A5A5,
        ]),
    },
];

pub fn theme_index(key: &str) -> usize {
    THEMES.iter().position(|t| t.key.eq_ignore_ascii_case(key)).unwrap_or(0)
}

pub fn parse_color(text: &str) -> Option<u32> {
    let s = text.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok().map(|rgb| 0xFF00_0000 | rgb)
}

/// 테마에 사용자 글자/배경색을 덮어쓴 색 구성.
pub fn resolve_theme(key: &str, foreground: &str, background: &str) -> ColorScheme {
    let mut t = THEMES[theme_index(key)];
    t.foreground = parse_color(foreground).unwrap_or(t.foreground);
    t.background = parse_color(background).unwrap_or(t.background);
    t
}

/// 줄바꿈을 Enter(\r)로 통일하고 보이지 않는 제어 문자를 제거한다.
pub fn normalize_paste(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || *c == '\r' || *c == '\t').collect()
}

/// 붙여넣으면 바로 명령이 실행되는지.
pub fn paste_runs_commands(normalized: &str) -> bool {
    normalized.contains('\r')
}

pub fn paste_line_count(normalized: &str) -> usize {
    if normalized.is_empty() { 0 } else { normalized.trim_end_matches('\r').matches('\r').count() + 1 }
}

/// 확인 창에 보여줄 앞부분과 숨긴 줄 수.
pub fn paste_preview(normalized: &str, max_lines: usize, max_chars: usize) -> (String, usize) {
    let lines: Vec<&str> = normalized.trim_end_matches('\r').split('\r').collect();
    let shown: Vec<String> = lines
        .iter()
        .take(max_lines)
        .map(|l| if l.chars().count() > max_chars { l.chars().take(max_chars).chain(['…']).collect() } else { l.to_string() })
        .collect();
    (shown.join("\n"), lines.len().saturating_sub(max_lines))
}

/// PowerShell 작은따옴표 문자열 안에 넣기 위한 이스케이프(‘ ’ ‚ ‛도 작은따옴표로 취급된다).
pub fn escape_single_quoted(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let double = matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}');
            std::iter::once(c).chain(double.then_some(c))
        })
        .collect()
}

/// cmd가 `%이름%`으로 펼칠 수 있는 경로인지.
pub fn expands_in_cmd(path: &str) -> bool {
    path.matches('%').count() >= 2
}

/// 터미널 입력줄에 넣을 경로. 제어 문자가 있거나 안전하게 감쌀 수 없으면 None.
pub fn quote_path(path: &str, shell: TerminalShell) -> Option<String> {
    if path.is_empty() || path.chars().any(char::is_control) || (shell == TerminalShell::CommandPrompt && expands_in_cmd(path)) {
        return None;
    }
    Some(match shell {
        TerminalShell::CommandPrompt if path.contains(|c| " \t&()[]{}^=;!'+,`~@#%\"".contains(c)) => {
            format!("\"{}\"", path.replace('"', ""))
        }
        TerminalShell::PowerShell
            if path.contains(|c| " \t&()[]{}^=;!'+,`~@#$%\u{2018}\u{2019}\u{201A}\u{201B}\u{201C}\u{201D}\u{201E}".contains(c)) =>
        {
            format!("'{}'", escape_single_quoted(path))
        }
        _ => path.to_string(),
    })
}

pub fn join_paths(paths: &[String], shell: TerminalShell) -> String {
    let quoted: Vec<String> = paths.iter().filter_map(|p| quote_path(p, shell)).collect();
    if quoted.is_empty() { String::new() } else { quoted.join(" ") + " " }
}

pub fn tab_title(shell: TerminalShell, cwd: Option<&str>) -> String {
    let name = if shell == TerminalShell::CommandPrompt { "cmd" } else { "PowerShell" };
    let Some(path) = cwd.filter(|p| !p.trim().is_empty()) else { return name.into() };
    let trimmed = path.trim_end_matches(['\\', '/']);
    // UNC 공유 루트는 공유 이름만, 드라이브 루트는 "C:".
    let leaf = trimmed.rsplit('\\').next().unwrap_or(trimmed);
    format!("{name} · {leaf}")
}
