//! 터미널 패널: 탭, 화면 그리기, 키/마우스/IME 입력.
use crate::app::{Action, App};
use crate::dialogs::Dialog;
use crate::explorer_view::in_rect;
use crate::style::{self, icon};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontId, ImeEvent, Key, Modifiers, PointerButton, Rect,
    Sense, Stroke, Ui, pos2, vec2,
};
use pathdock::settings::TerminalShell;
use pathdock::terminal::screen::{BOLD, Cell, INVERSE, UNDERLINE, WIDE_TRAIL};
use pathdock::terminal::text::{self, CellPos, ColorScheme, Selection};
use pathdock::terminal::{Session, SessionEvent};
use pathdock::{loc, logger, win};

const MAX_TABS: usize = 8;
const WHEEL_LINES: f32 = 3.0;

pub struct Tab {
    pub session: Option<Session>,
    pub shell: TerminalShell,
    /// 처음 시작할 폴더.
    dir: String,
    pub exited: Option<u32>,
    failed: Option<String>,
    selection: Selection,
    /// 아래에서 위로 올라간 줄 수.
    scroll: usize,
    seen_scrolled: u64,
    wheel: f32,
    /// IME 조합 중인 글자.
    preedit: String,
}

impl Tab {
    pub fn is_running(&self) -> bool {
        self.exited.is_none() && self.session.as_ref().is_some_and(|s| !s.state().idle)
    }

    fn cwd(&self) -> Option<String> {
        self.session.as_ref().and_then(|s| s.state().cwd.clone())
    }

    fn title(&self) -> String {
        text::tab_title(self.shell, self.cwd().as_deref().or(Some(&self.dir)))
    }
}

#[derive(Default)]
pub struct TerminalPanel {
    pub tabs: Vec<Tab>,
    pub selected: usize,
    pub focus_requested: bool,
}

impl TerminalPanel {
    fn new_tab(dir: String, shell: TerminalShell) -> Tab {
        Tab {
            session: None,
            shell,
            dir,
            exited: None,
            failed: None,
            selection: Selection::default(),
            scroll: 0,
            seen_scrolled: 0,
            wheel: 0.0,
            preedit: String::new(),
        }
    }

    pub fn add_tab(&mut self, dir: String, shell: TerminalShell) -> bool {
        if self.tabs.len() >= MAX_TABS {
            return false;
        }
        self.tabs.push(Self::new_tab(dir, shell));
        self.selected = self.tabs.len() - 1;
        self.focus_requested = true;
        true
    }

    pub fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if self.selected > index || self.selected >= self.tabs.len() {
                self.selected = self.selected.saturating_sub(1);
            }
        }
    }

    /// 선택된 탭을 같은 폴더에서 다른 셸로 다시 시작한다.
    pub fn restart_selected(&mut self, shell: TerminalShell, fallback: String) {
        if let Some(tab) = self.tabs.get_mut(self.selected) {
            let dir = tab.cwd().unwrap_or(fallback);
            *tab = Self::new_tab(dir, shell);
            self.focus_requested = true;
        }
    }

    pub fn session(&self) -> Option<&Session> {
        self.tabs.get(self.selected).and_then(|t| t.session.as_ref())
    }

    pub fn after_input(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.selected) {
            t.scroll = 0;
            t.selection.active = false;
        }
    }

    /// (선택된 탭의 것인지, 신호).
    pub fn take_events(&mut self) -> Vec<(bool, SessionEvent)> {
        let mut result = Vec::new();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(session) = &tab.session else { continue };
            for event in session.take_events() {
                if let SessionEvent::Exited(code) = event {
                    tab.exited = Some(code);
                }
                result.push((i == self.selected, event));
            }
        }
        result
    }
}

/// 특수 키를 VT 시퀀스로. 해당 없으면 None.
fn key_sequence(key: Key, m: Modifiers) -> Option<String> {
    let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let cursor = |letter: char| {
        if modifier == 1 { format!("\x1b[{letter}") } else { format!("\x1b[1;{modifier}{letter}") }
    };
    let tilde = |code: u8| {
        if modifier == 1 { format!("\x1b[{code}~") } else { format!("\x1b[{code};{modifier}~") }
    };
    let function = |letter: char| {
        if modifier == 1 { format!("\x1bO{letter}") } else { format!("\x1b[1;{modifier}{letter}") }
    };
    if m.ctrl && !m.alt {
        let name = key.name();
        if name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase() {
            return Some(char::from(name.as_bytes()[0] - b'A' + 1).to_string());
        }
    }
    Some(match key {
        Key::Enter => "\r".into(),
        Key::Backspace => if m.ctrl { "\x08".into() } else { "\x7f".into() },
        Key::Tab => if m.shift { "\x1b[Z".into() } else { "\t".into() },
        Key::Escape => "\x1b".into(),
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Delete => tilde(3),
        Key::Insert => tilde(2),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => function('P'),
        Key::F2 => function('Q'),
        Key::F3 => function('R'),
        Key::F4 => function('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        _ => return None,
    })
}

struct Grid {
    origin: egui::Pos2,
    cell: egui::Vec2,
    cols: usize,
    rows: usize,
}

impl Grid {
    fn rect(&self, col: usize, row: usize, width: usize) -> Rect {
        Rect::from_min_size(
            self.origin + vec2(col as f32 * self.cell.x, row as f32 * self.cell.y),
            vec2(width as f32 * self.cell.x, self.cell.y),
        )
    }

    fn at(&self, p: egui::Pos2, scroll: usize) -> CellPos {
        let col = ((p.x - self.origin.x) / self.cell.x).floor().clamp(0.0, self.cols as f32 - 1.0) as usize;
        let row = ((p.y - self.origin.y) / self.cell.y).floor().clamp(0.0, self.rows as f32 - 1.0) as isize;
        (row - scroll as isize, col)
    }
}

fn colors(cell: &Cell, theme: &ColorScheme) -> (Color32, Option<Color32>) {
    let mut fg = if cell.fg == 0 { theme.foreground } else { theme.themed(cell.fg) };
    let mut bg = (cell.bg != 0).then(|| theme.themed(cell.bg));
    if cell.attr & INVERSE != 0 {
        (fg, bg) = (bg.unwrap_or(theme.background), Some(fg));
    }
    (style::argb(fg), bg.map(style::argb))
}

fn draw_line(painter: &egui::Painter, grid: &Grid, y: usize, cells: &[Cell], theme: &ColorScheme, font: &FontId) {
    let cells = &cells[..cells.len().min(grid.cols)];
    // 배경 먼저(넓은 글자가 옆 칸 배경에 가려지지 않게).
    for (x, cell) in cells.iter().enumerate() {
        if let Some(bg) = colors(cell, theme).1 {
            painter.rect_filled(grid.rect(x, y, 1).expand(0.25), CornerRadius::ZERO, bg);
        }
    }
    let flush = |start: usize, run: &mut String, style: (Color32, u8)| {
        if run.is_empty() {
            return;
        }
        let (color, attr) = style;
        let pos = grid.rect(start, y, 1).min;
        if !run.trim().is_empty() {
            painter.text(pos, Align2::LEFT_TOP, run.as_str(), font.clone(), color);
            if attr & BOLD != 0 {
                painter.text(pos + vec2(0.6, 0.0), Align2::LEFT_TOP, run.as_str(), font.clone(), color);
            }
        }
        if attr & UNDERLINE != 0 {
            let line = grid.rect(start, y, run.chars().count());
            painter.hline(line.x_range(), line.bottom() - 1.0, Stroke::new(1.0, color));
        }
        run.clear();
    };
    let mut run = String::new();
    let (mut start, mut style) = (0, (Color32::TRANSPARENT, 0));
    for (x, cell) in cells.iter().enumerate() {
        if cell.attr & WIDE_TRAIL != 0 {
            continue;
        }
        let current = (colors(cell, theme).0, cell.attr & (BOLD | UNDERLINE));
        let ch = if cell.ch == 0 { ' ' } else { char::from_u32(cell.ch).unwrap_or(' ') };
        if !ch.is_ascii() {
            // 비ASCII는 글꼴마다 폭이 달라 칸 위치에 하나씩 그린다.
            flush(start, &mut run, style);
            run.push(ch);
            flush(x, &mut run, current);
            continue;
        }
        if run.is_empty() || current != style {
            flush(start, &mut run, style);
            (start, style) = (x, current);
        }
        run.push(ch);
    }
    flush(start, &mut run, style);
}

impl App {
    /// 터미널 카드: 머리글(상태, 버튼) + 탭 줄 + 어두운 화면.
    pub fn terminal_panel(&mut self, ui: &mut Ui, rect: Rect) {
        let p = style::of(ui);
        let collapsed = self.settings.terminal_collapsed;
        let shell = self.terminal.tabs.get(self.terminal.selected).map_or(self.settings.terminal_shell, |t| t.shell);
        let title = if shell == TerminalShell::CommandPrompt {
            loc::t("터미널 - 명령 프롬프트", "Terminal - Command Prompt")
        } else {
            loc::t("터미널 - PowerShell", "Terminal - PowerShell")
        };
        let title_width = style::text_width(ui, title, style::bold(style::font_size(ui)));
        let room = (rect.width() - title_width - 50.0).max(0.0);
        let card = style::card(ui, rect, icon::CONSOLE, title, room, p.card, p.card_header);
        self.terminal_header(ui, card.header, card.header.left() + title_width + 30.0);
        if collapsed || self.terminal.tabs.is_empty() || card.body.height() < 30.0 {
            return;
        }
        let strip_height = style::font_size(ui) + 15.0;
        let strip = Rect::from_min_size(card.body.min, vec2(card.body.width(), strip_height));
        self.tab_strip(ui, strip);
        let screen = Rect::from_min_max(pos2(card.body.left(), strip.bottom()), card.body.max - vec2(0.0, 1.0));
        in_rect(ui, screen, "terminal_screen", |ui| self.terminal_grid(ui));
    }

    fn terminal_header(&mut self, ui: &mut Ui, header: Rect, left: f32) {
        let p = style::of(ui);
        let collapsed = self.settings.terminal_collapsed;
        let y = header.center().y - 10.0;
        let mut right = header.right() + 6.0;
        let chevron = if collapsed { icon::CHEVRON_UP } else { icon::CHEVRON_DOWN };
        let collapse = if collapsed { loc::t("터미널 펼치기", "Expand terminal") } else { loc::t("터미널 접기", "Collapse terminal") };
        for (glyph, tip, fill, hover, action) in [
            (chevron, collapse, 0x6A1B9A, 0x8E24AA, Action::ToggleTerminal),
            (icon::SAVE, loc::t("터미널 내용을 파일로 저장", "Save terminal contents to a file"), 0x1565C0, 0x1E88E5, Action::SaveTerminal),
            (icon::ERASER, loc::t("터미널 화면 지우기", "Clear terminal screen"), 0xC62828, 0xE53935, Action::ClearTerminal),
        ] {
            let rect = Rect::from_min_size(pos2(right - 50.0, y), vec2(50.0, 20.0));
            let look = style::Look::filled(style::hex(fill), style::hex(hover));
            if style::icon_button(ui, rect, "terminal_tool", glyph, 12.0, Color32::WHITE, look, true, tip).clicked() {
                self.actions.push(action);
            }
            right -= 54.0;
        }
        let help = Rect::from_center_size(pos2(right - 12.0, header.center().y), vec2(18.0, 18.0));
        style::icon_at(ui, help.center(), icon::HELP, 12.0, p.secondary);
        ui.interact(help, ui.scope_id().with("terminal_help"), Sense::hover()).on_hover_text(loc::t(
            "마우스 드래그: 글자 선택 (더블클릭: 단어)\nCtrl+C: 선택이 있으면 복사, 없으면 실행 중단\nCtrl+Shift+C: 복사\nCtrl+V: 붙여넣기\n우클릭: 선택이 있으면 복사, 없으면 붙여넣기\n휠: 지난 출력 보기",
            "Mouse drag: select text (double-click: word)\nCtrl+C: copy if there is a selection, otherwise interrupt\nCtrl+Shift+C: copy\nCtrl+V: paste\nRight-click: copy if there is a selection, otherwise paste\nWheel: scroll back through output",
        ));
        let Some((text, highlight)) = self.terminal_status() else { return };
        let font = if highlight { style::bold(style::font_size(ui)) } else { FontId::proportional(style::font_size(ui)) };
        let color = if highlight { style::hex(0xF7B500) } else { p.secondary };
        let area = Rect::from_min_max(pos2(left, header.top()), pos2((help.left() - 6.0).max(left), header.bottom()));
        style::text(ui, area, &text, font, color, Align::Max);
        let response = ui.interact(area, ui.scope_id().with("terminal_status"), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    }

    fn tab_strip(&mut self, ui: &mut Ui, strip: Rect) {
        let p = style::of(ui);
        let size = style::font_size(ui);
        ui.painter().rect_filled(strip, CornerRadius::ZERO, p.card_header);
        ui.painter().hline(strip.x_range(), strip.bottom() - 0.5, Stroke::new(1.0, p.border));
        let flat = style::Look { radius: 0, ..style::Look::flat(&p) };
        let add = Rect::from_min_size(pos2(strip.right() - 34.0, strip.top()), vec2(34.0, strip.height() - 1.0));
        let tip = loc::t("새 탭 (Ctrl+Shift+T)", "New tab (Ctrl+Shift+T)");
        if style::icon_button(ui, add, "tab_add", icon::ADD, 12.0, p.text, flat, true, tip).clicked() {
            self.actions.push(Action::NewTab);
        }
        let many = self.terminal.tabs.len() > 1;
        let close_width = if many { 22.0 } else { 0.0 };
        let room = (add.left() - strip.left()) / self.terminal.tabs.len().max(1) as f32;
        let mut x = strip.left();
        for i in 0..self.terminal.tabs.len() {
            let tab = &self.terminal.tabs[i];
            let selected = i == self.terminal.selected;
            let running = if tab.is_running() { "● " } else { "" };
            let title = format!("{running}{}", tab.title());
            let cwd = tab.cwd().unwrap_or_else(|| tab.dir.clone());
            let width = (style::text_width(ui, &title, FontId::proportional(size)) + 20.0).clamp(70.0, 170.0);
            let width = width.min((room - close_width - 1.0).max(30.0));
            let rect = Rect::from_min_size(pos2(x, strip.top()), vec2(width, strip.height() - 1.0));
            let whole = rect.with_max_x(rect.right() + close_width);
            if selected {
                ui.painter().rect_filled(whole, CornerRadius::ZERO, p.control);
            }
            let response = style::button(ui, rect, ("tab", i), flat, true, &title);
            style::text(ui, rect.shrink2(vec2(10.0, 0.0)), &title, FontId::proportional(size), p.text, Align::Center);
            let response = response.on_hover_text(cwd);
            if response.clicked() {
                self.actions.push(Action::SelectTab(i));
            }
            if response.middle_clicked() {
                self.actions.push(Action::CloseTab(i));
            }
            if many {
                let close = Rect::from_min_size(pos2(rect.right(), strip.top() + 2.0), vec2(20.0, strip.height() - 5.0));
                let tip = loc::t("탭 닫기 (Ctrl+Shift+W)", "Close tab (Ctrl+Shift+W)");
                if style::icon_button(ui, close, "tab_close", icon::CLOSE, 9.0, p.text, flat, true, tip).clicked() {
                    self.actions.push(Action::CloseTab(i));
                }
            }
            if selected {
                ui.painter().hline(whole.x_range(), strip.bottom() - 1.0, Stroke::new(2.0, p.accent));
            }
            x = whole.right() + 1.0;
        }
    }

    /// (상태 글자, 이동 보류 중인지).
    fn terminal_status(&self) -> Option<(String, bool)> {
        let tab = self.terminal.tabs.get(self.terminal.selected)?;
        let mut highlight = false;
        let text = if let Some(code) = tab.exited {
            loc::ts(format!("터미널 종료됨 (코드 {code})"), format!("Terminal exited (code {code})"))
        } else if let Some(error) = &tab.failed {
            error.clone()
        } else if let Some(session) = &tab.session {
            let state = session.state();
            if let Some(path) = &state.pending {
                highlight = true;
                loc::ts(format!("터미널 실행 중 - 이동 대기: {path}"), format!("Terminal busy - will move to: {path}"))
            } else if state.idle {
                loc::t("터미널: 대기 중(입력 가능)", "Terminal: ready").into()
            } else if state.cwd.is_none() {
                loc::t("터미널 시작 중...", "Terminal starting...").into()
            } else {
                loc::t("터미널: 명령 실행 중", "Terminal: running a command").into()
            }
        } else {
            loc::t("터미널 시작 중...", "Terminal starting...").into()
        };
        Some((text, highlight))
    }

    fn terminal_grid(&mut self, ui: &mut Ui) {
        let theme = text::resolve_theme(&self.settings.terminal_theme, &self.settings.terminal_foreground, &self.settings.terminal_background);
        let font = FontId::monospace(self.settings.terminal_font_size as f32);
        let cell = ui.ctx().fonts_mut(|f| vec2(f.glyph_width(&font, 'M'), f.row_height(&font).ceil()));
        let outer = ui.available_rect_before_wrap();
        if outer.height() < cell.y * 2.0 {
            return;
        }
        // 앞쪽 위젯 수가 바뀌어도 초점이 유지되도록 ID를 고정한다.
        let response = ui.interact(outer, style::id("terminal_screen_input"), Sense::click_and_drag());
        ui.painter().rect_filled(outer, CornerRadius::ZERO, style::argb(theme.background));
        let scrollbar = 10.0;
        let inner = Rect::from_min_max(outer.min + vec2(8.0, 6.0), outer.max - vec2(scrollbar, 6.0));
        let grid = Grid {
            origin: inner.min,
            cell,
            cols: ((inner.width() / cell.x) as usize).max(20),
            rows: ((inner.height() / cell.y) as usize).max(3),
        };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, "terminal-screen"));
        let id = response.id;
        if std::mem::take(&mut self.terminal.focus_requested) || response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if ui.memory(|m| m.has_focus(id)) {
            // Tab, 방향키, Esc는 셸이 쓴다.
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
        }
        let focused = ui.memory(|m| m.has_focus(id));

        let selected = self.terminal.selected;
        let ctx = ui.ctx().clone();
        let Some(tab) = self.terminal.tabs.get_mut(selected) else { return };
        if tab.session.is_none() && tab.failed.is_none() {
            let wake = ctx.clone();
            let dir = Some(tab.dir.as_str()).filter(|d| !d.is_empty());
            match Session::start(grid.cols, grid.rows, dir, tab.shell, move || wake.request_repaint()) {
                Ok(s) => tab.session = Some(s),
                Err(e) => {
                    logger::error(format!("터미널 시작 실패: {e}"));
                    tab.failed = Some(loc::ts(format!("터미널을 시작할 수 없습니다: {e}"), format!("Cannot start the terminal: {e}")));
                }
            }
        }
        let Some(session) = &tab.session else { return };
        session.resize(grid.cols, grid.rows);

        if focused {
            self.terminal_keys(ui, &grid);
        } else if let Some(tab) = self.terminal.tabs.get_mut(selected) {
            tab.preedit.clear();
        }
        self.terminal_mouse(ui, &response, &grid);

        let Some(tab) = self.terminal.tabs.get_mut(selected) else { return };
        let Some(session) = &tab.session else { return };
        let painter = ui.painter_at(outer);
        let state = session.state();
        let screen = &state.screen;
        let history = if screen.is_alternate() { 0 } else { screen.scrollback_len() };
        // 지난 출력을 보는 중에는 새 출력이 와도 같은 곳을 보여 준다.
        if tab.scroll > 0 {
            tab.scroll += screen.scrolled_lines.saturating_sub(tab.seen_scrolled) as usize;
        }
        tab.seen_scrolled = screen.scrolled_lines;
        tab.scroll = tab.scroll.min(history);
        tab.selection.follow_scroll(screen);

        for y in 0..grid.rows.min(screen.rows) {
            let line = y as isize - tab.scroll as isize;
            draw_line(&painter, &grid, y, screen.line(line), &theme, &font);
            if let Some((from, to)) = tab.selection.row_range(line, grid.cols) {
                let to = to.min(grid.cols - 1);
                if to >= from {
                    painter.rect_filled(grid.rect(from, y, to - from + 1), CornerRadius::ZERO, Color32::from_rgba_unmultiplied(30, 80, 255, 0x70));
                }
            }
        }

        let cursor = grid.rect(screen.cursor_x.min(grid.cols - 1), screen.cursor_y.min(grid.rows - 1), 1);
        if focused && tab.scroll == 0 {
            let color = style::argb(theme.foreground);
            if !tab.preedit.is_empty() {
                let galley = painter.layout_no_wrap(tab.preedit.clone(), font.clone(), color);
                let back = Rect::from_min_size(cursor.min, vec2(galley.size().x, cell.y));
                painter.rect_filled(back, CornerRadius::ZERO, style::argb(theme.background));
                painter.galley(cursor.min, galley, color);
                painter.hline(back.x_range(), back.bottom() - 1.0, Stroke::new(1.0, color));
            } else if screen.cursor_visible {
                painter.rect_filled(cursor, CornerRadius::ZERO, color.gamma_multiply(0.55));
            }
            // 한글 IME 조합 창 위치.
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Terminal,
                    rect: outer,
                    cursor_rect: cursor,
                    should_interrupt_composition: false,
                });
            });
        }

        if history > 0 {
            let track = Rect::from_min_max(pos2(outer.right() - scrollbar, outer.top()), outer.max);
            let total = (history + screen.rows) as f32;
            let height = (screen.rows as f32 / total * track.height()).max(20.0);
            let top = (history - tab.scroll) as f32 / history as f32 * (track.height() - height);
            let thumb = Rect::from_min_size(pos2(track.left() + 2.0, track.top() + top), vec2(scrollbar - 4.0, height));
            let bar = ui.interact(track, id.with("scrollbar"), Sense::click_and_drag());
            if let Some(p) = bar.interact_pointer_pos().filter(|_| bar.dragged() || bar.clicked()) {
                let ratio = ((p.y - track.top() - height / 2.0) / (track.height() - height).max(1.0)).clamp(0.0, 1.0);
                tab.scroll = history - (ratio * history as f32).round() as usize;
                tab.seen_scrolled = screen.scrolled_lines;
            }
            painter.rect_filled(thumb, CornerRadius::same(3), style::argb(theme.foreground).gamma_multiply(if bar.hovered() { 0.6 } else { 0.3 }));
        }
    }

    fn paste_into_terminal(&mut self, raw: &str) {
        let text = text::normalize_paste(raw);
        if text.is_empty() {
            return;
        }
        if text::paste_runs_commands(&text) {
            let (preview, hidden) = text::paste_preview(&text, 5, 80);
            let lines = text::paste_line_count(&text);
            let more = if hidden > 0 { loc::ts(format!("\n… 외 {hidden}줄"), format!("\n… and {hidden} more")) } else { String::new() };
            self.dialog = Some(Dialog::confirm(
                loc::t("붙여넣기 확인", "Confirm paste"),
                loc::ts(
                    format!("{lines}줄을 붙여넣으면 줄바꿈 때문에 바로 실행됩니다. 계속할까요?\n\n{preview}{more}"),
                    format!("Pasting {lines} line(s) will run them immediately because of the line breaks. Continue?\n\n{preview}{more}"),
                ),
                Action::PasteToTerminal(text),
            ));
        } else {
            self.actions.push(Action::PasteToTerminal(text));
        }
    }

    fn copy_selection(&mut self) -> bool {
        let Some(tab) = self.terminal.tabs.get_mut(self.terminal.selected) else { return false };
        let Some(session) = &tab.session else { return false };
        if !tab.selection.active {
            return false;
        }
        let text = tab.selection.extract(&session.state().screen);
        tab.selection.active = false;
        self.actions.push(Action::CopyText(text));
        true
    }

    fn terminal_keys(&mut self, ui: &Ui, grid: &Grid) {
        let events = ui.input(|i| i.events.clone());
        let shift_held = ui.input(|i| i.modifiers.shift);
        let selected = self.terminal.selected;
        for event in events {
            let Some(tab) = self.terminal.tabs.get_mut(selected) else { return };
            let composing = !tab.preedit.is_empty();
            let input = match event {
                Event::Text(t) => Some(t),
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    tab.preedit = text;
                    None
                }
                Event::Ime(ImeEvent::Commit(t)) => {
                    tab.preedit.clear();
                    Some(t)
                }
                Event::Copy => {
                    if !self.copy_selection() && !shift_held {
                        Some("\x03".into())
                    } else {
                        None
                    }
                }
                Event::Cut => Some("\x18".into()),
                Event::Paste(t) => {
                    self.paste_into_terminal(&t);
                    None
                }
                Event::Key { key, pressed: true, modifiers: m, .. } if !composing => {
                    if m.ctrl && m.shift && key == Key::C {
                        self.copy_selection();
                        None
                    } else if m.ctrl && m.shift && key == Key::V {
                        if let Some(t) = win::clipboard_text() {
                            self.paste_into_terminal(&t);
                        }
                        None
                    } else if m.shift && matches!(key, Key::PageUp | Key::PageDown) {
                        let page = grid.rows.saturating_sub(1);
                        tab.scroll = if key == Key::PageUp { tab.scroll + page } else { tab.scroll.saturating_sub(page) };
                        None
                    } else if m.ctrl && m.shift {
                        None // 앱 단축키.
                    } else {
                        key_sequence(key, m)
                    }
                }
                _ => None,
            };
            if let Some(input) = input.filter(|s| !s.is_empty())
                && let Some(tab) = self.terminal.tabs.get_mut(selected)
                && let Some(session) = &tab.session
                && tab.exited.is_none()
            {
                session.send_input(&input);
                tab.scroll = 0;
                tab.selection.active = false;
            }
        }
    }

    fn terminal_mouse(&mut self, ui: &Ui, response: &egui::Response, grid: &Grid) {
        let selected = self.terminal.selected;
        if response.hovered() {
            let lines: f32 = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => Some(delta.y * WHEEL_LINES),
                        Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => Some(delta.y / grid.cell.y),
                        Event::MouseWheel { unit: egui::MouseWheelUnit::Page, delta, .. } => Some(delta.y * grid.rows as f32),
                        _ => None,
                    })
                    .sum()
            });
            if let Some(tab) = self.terminal.tabs.get_mut(selected) {
                tab.wheel += lines;
                let whole = tab.wheel.trunc();
                tab.wheel -= whole;
                tab.scroll = (tab.scroll as isize + whole as isize).max(0) as usize;
            }
        }
        if response.secondary_clicked() {
            response.request_focus();
            if !self.copy_selection()
                && let Some(t) = win::clipboard_text()
            {
                self.paste_into_terminal(&t);
            }
            return;
        }
        let Some(tab) = self.terminal.tabs.get_mut(selected) else { return };
        let Some(session) = &tab.session else { return };
        let (pressed, down, origin) = ui.input(|i| {
            (i.pointer.button_pressed(PointerButton::Primary), i.pointer.button_down(PointerButton::Primary), i.pointer.interact_pos())
        });
        let Some(position) = origin else { return };
        let state = session.state();
        if response.double_clicked() {
            tab.selection.select_word(&state.screen, grid.at(position, tab.scroll));
            tab.selection.dragging = false;
        } else if pressed && response.contains_pointer() && position.x < response.rect.right() - 10.0 {
            tab.selection.begin(grid.at(position, tab.scroll), state.screen.scrolled_lines);
        } else if tab.selection.dragging && down {
            // 위/아래 밖으로 끌면 스크롤.
            if position.y < grid.origin.y {
                tab.scroll += 1;
                ui.ctx().request_repaint();
            } else if position.y > grid.origin.y + grid.cell.y * grid.rows as f32 {
                tab.scroll = tab.scroll.saturating_sub(1);
                ui.ctx().request_repaint();
            }
            tab.selection.extend(grid.at(position, tab.scroll));
        } else if !down {
            tab.selection.dragging = false;
        }
    }
}
