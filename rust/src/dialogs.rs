//! 확인/입력 창, 설정, PC 정리, 정보 창.
use crate::app::{Action, App, Msg};
use crate::style::{self, icon};
use eframe::egui::{self, Id, Key, Layout, Modal, RichText, ScrollArea, Ui};
use pathdock::settings::{
    DEFAULT_TERMINAL_FONT_SIZE, DEFAULT_UI_FONT_SIZE, MAX_TERMINAL_FONT_SIZE, MAX_UI_FONT_SIZE, MIN_TERMINAL_FONT_SIZE,
    MIN_UI_FONT_SIZE, TerminalShell, data_dir,
};
use pathdock::terminal::text::{THEMES, parse_color, resolve_theme, theme_index};
use pathdock::{APP_NAME, cleanup, explorer, fileops, loc, paths, win};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum InputKind {
    Rename { pane: usize, path: String, is_dir: bool },
    NewFolder { pane: usize, parent: String },
    Favorite(usize),
}

pub enum Dialog {
    Confirm { title: String, message: String, action: Action },
    Input { title: String, label: String, value: String, error: String, kind: InputKind, first: bool },
}

impl Dialog {
    /// 버튼은 WPF판처럼 항상 예/아니요다.
    pub fn confirm(title: impl Into<String>, message: impl Into<String>, action: Action) -> Self {
        Dialog::Confirm { title: title.into(), message: message.into(), action }
    }

    pub fn input(title: impl Into<String>, label: impl Into<String>, value: String, kind: InputKind) -> Self {
        Dialog::Input { title: title.into(), label: label.into(), value, error: String::new(), kind, first: true }
    }
}

pub enum CleanupMessage {
    Scanned { generation: u64, index: usize, bytes: u64 },
    Finished { generation: u64, text: String },
    Status { generation: u64, text: String },
}

struct CleanupItem {
    name: String,
    description: String,
    checked: bool,
    bytes: Option<u64>,
    size_text: String,
}

pub struct CleanupState {
    items: Vec<CleanupItem>,
    status: String,
    busy: bool,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

pub struct AboutState {
    build: String,
    windows: String,
}

/// 실행 파일이 만들어진 시각(지역 시간).
pub fn build_time() -> String {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| explorer::format_time(std::os::windows::fs::MetadataExt::last_write_time(&m)))
        .unwrap_or_default()
}

impl AboutState {
    pub fn new() -> Self {
        Self { build: build_time(), windows: win::windows_version() }
    }
}

/// 창의 제목 줄(제목 + 닫기). 닫기를 눌렀으면 true.
fn title_row(ui: &mut Ui, title: &str) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(title);
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            close = ui.add(egui::Button::new(style::icon_text(icon::WINDOW_CLOSE, 10.0)).frame(false)).clicked();
        });
    });
    ui.add_space(10.0);
    close
}

fn window_frame(ctx: &egui::Context) -> egui::Frame {
    let style = ctx.global_style();
    let p = style::palette(style.visuals.dark_mode);
    egui::Frame::NONE.fill(p.base).stroke(egui::Stroke::new(1.0, p.border)).inner_margin(egui::Margin::symmetric(24, 16))
}

/// 목록에서 휴지통과 메모리의 위치(폴더 항목 뒤).
fn special_items() -> (usize, usize) {
    let folders = cleanup::folder_specs().len();
    (folders, folders + 1)
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        self.message_dialog(ctx);
        self.settings_window(ctx);
        self.cleanup_window(ctx);
        self.about_window(ctx);
    }

    fn message_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.dialog else { return };
        let mut close = false;
        let mut run = None;
        let mut submit = false;
        let modal = Modal::new(Id::unique("message_dialog")).frame(window_frame(ctx)).show(ctx, |ui| {
            match dialog {
                Dialog::Confirm { title, message, action, .. } => {
                    ui.set_width(392.0);
                    close |= title_row(ui, title);
                    ui.horizontal_top(|ui| {
                        ui.label(style::icon_text(icon::WARNING, 20.0).color(style::hex(0xF7B500)));
                        ui.add_space(8.0);
                        ScrollArea::vertical().max_height(260.0).show(ui, |ui| ui.add(egui::Label::new(message.as_str()).wrap()));
                    });
                    ui.add_space(18.0);
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        // 기본 버튼은 아니요(Enter/Esc).
                        let no = style::dialog_button(ui, loc::t("아니요", "No"), true, true);
                        if no.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            close = true;
                        }
                        if style::dialog_button(ui, loc::t("예", "Yes"), false, true).clicked() {
                            run = Some(action.clone());
                            close = true;
                        }
                    });
                }
                Dialog::Input { title, label, value, error, first, .. } => {
                    ui.set_width(372.0);
                    close |= title_row(ui, title);
                    ui.label(label.as_str());
                    ui.add_space(4.0);
                    let id = Id::unique("dialog_input");
                    let mut output = egui::TextEdit::singleline(value).id(id).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 6)).show(ui);
                    if std::mem::take(first) {
                        // 확장자를 뺀 부분만 선택해 바로 새 이름을 칠 수 있게 한다.
                        output.response.request_focus();
                        let stem = match value.rfind('.') {
                            Some(dot) if dot > 0 => value[..dot].chars().count(),
                            _ => value.chars().count(),
                        };
                        let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem));
                        output.state.cursor.set_char_range(Some(range));
                        output.state.store(ui.ctx(), id);
                    }
                    if !error.is_empty() {
                        ui.colored_label(style::hex(0xE5484D), error.as_str());
                    }
                    ui.add_space(16.0);
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        if style::dialog_button(ui, loc::t("취소", "Cancel"), false, true).clicked() {
                            close = true;
                        }
                        if style::dialog_button(ui, loc::t("확인", "OK"), true, true).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            submit = true;
                        }
                    });
                }
            }
        });
        if modal.should_close() {
            close = true;
        }
        if submit {
            self.submit_input();
        } else if close {
            self.dialog = None;
        }
        if let Some(action) = run {
            self.actions.push(action);
        }
    }

    fn submit_input(&mut self) {
        let Some(Dialog::Input { value, error, kind, .. }) = &mut self.dialog else { return };
        let name = value.trim().to_string();
        let result = match kind {
            InputKind::Favorite(slot) => {
                if name.is_empty() {
                    *error = loc::t("이름을 입력하세요.", "Enter a name.").into();
                    return;
                }
                let slot = *slot;
                self.dialog = None;
                if let Some(f) = self.settings.favorites.get_mut(slot) {
                    f.name = name;
                    self.save_settings();
                }
                return;
            }
            InputKind::Rename { pane, path, is_dir } => {
                // 앞에 공백이 있는 이름은 그대로 확인해도 바뀌지 않아야 한다.
                if name == paths::leaf(path) || value.as_str() == paths::leaf(path) {
                    self.dialog = None;
                    return;
                }
                fileops::rename(path, &name).map(|new| (*pane, new, is_dir.then(|| path.clone())))
            }
            InputKind::NewFolder { pane, parent } => fileops::create_folder(parent, &name).map(|new| (*pane, new, None)),
        };
        match result {
            Err(e) => *error = e.to_string(),
            Ok((pane, new, _)) => {
                self.dialog = None;
                let folder = self.panes[pane].path().to_string();
                self.navigate(pane, &folder, crate::app::Origin::Reload(false), Some(new));
            }
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut close = false;
        let modal = Modal::new(Id::unique("settings")).frame(window_frame(ctx)).show(ctx, |ui| {
            ui.set_width(412.0);
            close |= title_row(ui, loc::t("설정", "Settings"));
            ScrollArea::vertical().max_height(ui.ctx().content_rect().height() - 150.0).show(ui, |ui| self.settings_body(ui));
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                close |= style::dialog_button(ui, loc::t("닫기", "Close"), true, true).clicked();
            });
        });
        if (close || modal.should_close()) && self.dialog.is_none() {
            self.settings_open = false;
            self.save_settings();
        }
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut restyle = false;
        ui.spacing_mut().combo_width = ui.available_width();
        style::section(ui, icon::LANGUAGE, loc::t("언어", "Language"), |ui| {
        let korean = loc::is_korean();
        egui::ComboBox::from_id_salt("language").icon(style::chevron).width(ui.available_width()).selected_text(if korean { "한국어" } else { "English" }).show_ui(ui, |ui| {
            for (code, label) in [("ko", "한국어"), ("en", "English")] {
                if ui.selectable_label(korean == (code == "ko"), label).clicked() {
                    self.settings.language = code.into();
                    loc::apply_code(code);
                }
            }
        });
        ui.label(RichText::new(loc::t("바꾸면 화면이 바로 바뀝니다.", "The display changes immediately.")).weak());
        });
        style::section(ui, icon::FONT_SIZE, loc::t("글자 크기", "Font size"), |ui| {
        ui.spacing_mut().slider_width = 220.0;
        ui.horizontal(|ui| {
            ui.add_sized([60.0, 22.0], egui::Label::new(loc::t("화면", "Interface")));
            let mut size = self.settings.ui_font_size as f32;
            let response = style::slider(ui, &mut size, MIN_UI_FONT_SIZE as f32..=MAX_UI_FONT_SIZE as f32, ui.available_width() - 40.0, false);
            // 끄는 중에 화면 전체가 바뀌면 손잡이가 따라 움직이므로 놓을 때 적용한다.
            if response.changed() {
                self.settings.ui_font_size = size.round() as _;
            }
            restyle |= response.drag_stopped() || response.clicked();
            ui.label(format!("{}", self.settings.ui_font_size));
        });
        ui.horizontal(|ui| {
            ui.add_sized([60.0, 22.0], egui::Label::new(loc::t("터미널", "Terminal")));
            let mut size = self.settings.terminal_font_size as f32;
            let range = MIN_TERMINAL_FONT_SIZE as f32..=MAX_TERMINAL_FONT_SIZE as f32;
            if style::slider(ui, &mut size, range, ui.available_width() - 40.0, false).changed() {
                self.settings.terminal_font_size = size.round() as _;
            }
            ui.label(format!("{}", self.settings.terminal_font_size));
        });
        ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
            if ui.button(loc::t("기본 크기로", "Default sizes")).clicked() {
                self.settings.ui_font_size = DEFAULT_UI_FONT_SIZE;
                self.settings.terminal_font_size = DEFAULT_TERMINAL_FONT_SIZE;
                restyle = true;
            }
        });
        });
        style::section(ui, icon::FOLDER, loc::t("시작", "Startup"), |ui| {
        style::checkbox(ui, &mut self.settings.start_at_last_path, loc::t("마지막으로 열었던 폴더에서 시작 (끄면 사용자 폴더에서 시작)", "Start in the last opened folder (off: your user folder)"), true);
        });
        style::section(ui, icon::PALETTE, loc::t("터미널 색상", "Terminal colors"), |ui| {
        let current = theme_index(&self.settings.terminal_theme);
        let theme_name = |i: usize| match THEMES[i].key {
            "Campbell" => loc::t("기본 (어두움)", "Default (dark)"),
            "Light" => loc::t("밝음", "Light"),
            _ => THEMES[i].name,
        };
        egui::ComboBox::from_id_salt("terminal_theme").icon(style::chevron).width(ui.available_width()).selected_text(theme_name(current)).show_ui(ui, |ui| {
            for (i, theme) in THEMES.iter().enumerate() {
                if ui.selectable_label(i == current, theme_name(i)).clicked() {
                    self.settings.terminal_theme = theme.key.into();
                }
            }
        });
        let resolved = resolve_theme(&self.settings.terminal_theme, &self.settings.terminal_foreground, &self.settings.terminal_background);
        let mut invalid = false;
        for (label, value, color) in [
            (loc::t("글자색", "Text"), &mut self.settings.terminal_foreground, resolved.foreground),
            (loc::t("배경색", "Background"), &mut self.settings.terminal_background, resolved.background),
        ] {
            ui.horizontal(|ui| {
                ui.add_sized([60.0, 28.0], egui::Label::new(label));
                let hint = loc::t("#RRGGBB (비우면 테마 기본값)", "#RRGGBB (empty: theme color)");
                let width = ui.available_width() - 38.0;
                ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(egui::Margin::symmetric(10, 6)));
                let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                let stroke = egui::Stroke::new(1.0, style::of(ui).tertiary);
                ui.painter().rect(rect, egui::CornerRadius::same(4), style::argb(color), stroke, egui::StrokeKind::Inside);
                invalid |= !value.trim().is_empty() && parse_color(value).is_none();
            });
        }
        if invalid {
            ui.colored_label(
                ui.visuals().error_fg_color,
                loc::t(
                    "글자색·배경색 형식이 올바르지 않습니다. #RRGGBB 형식(예: #FFD700)으로 입력하세요. 그 전까지는 테마 색을 씁니다.",
                    "Invalid color. Use #RRGGBB (for example #FFD700). The theme color is used until then.",
                ),
            );
        }
        ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
            if ui.button(loc::t("기본 색으로", "Default colors")).clicked() {
                self.settings.terminal_theme = pathdock::settings::DEFAULT_TERMINAL_THEME.into();
                self.settings.terminal_foreground.clear();
                self.settings.terminal_background.clear();
            }
        });
        });
        style::section(ui, icon::CONSOLE, loc::t("터미널 셸", "Terminal shell"), |ui| {
        let shell = self.settings.terminal_shell;
        let shell_name = |s| match s {
            TerminalShell::PowerShell => "PowerShell",
            TerminalShell::CommandPrompt => loc::t("명령 프롬프트 (cmd)", "Command Prompt (cmd)"),
        };
        egui::ComboBox::from_id_salt("shell").icon(style::chevron).width(ui.available_width()).selected_text(shell_name(shell)).show_ui(ui, |ui| {
            for option in [TerminalShell::PowerShell, TerminalShell::CommandPrompt] {
                if ui.selectable_label(shell == option, shell_name(option)).clicked() && shell != option {
                    let busy = self.terminal.tabs.get(self.terminal.selected).is_some_and(|t| t.is_running());
                    if busy {
                        self.dialog = Some(Dialog::confirm(
                            loc::t("터미널 셸 변경", "Change terminal shell"),
                            loc::t(
                                "선택한 탭에서 명령이 실행 중입니다. 셸을 바꾸면 그 작업이 끝납니다. 계속할까요?",
                                "A command is running in the selected tab. Changing the shell ends it. Continue?",
                            ),
                            Action::ChangeShell(option),
                        ));
                    } else {
                        self.actions.push(Action::ChangeShell(option));
                    }
                }
            }
        });
        ui.label(RichText::new(loc::t("바꾸면 터미널이 새 셸로 바로 다시 시작됩니다(같은 폴더에서).", "Changing this restarts the terminal with the new shell (same folder).")).weak());
        });
        style::section(ui, icon::DELETE, loc::t("초기화", "Reset"), |ui| {
        ui.horizontal(|ui| {
        ui.label(loc::t("등록한 즐겨찾기 10칸을 모두 비웁니다.", "Clears all 10 favorite slots."));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
        let reset = egui::Button::new(RichText::new(loc::t("즐겨찾기 초기화", "Reset favorites")).color(egui::Color32::WHITE)).fill(style::hex(0xF44336));
        if ui.add(reset).clicked() {
            self.dialog = Some(Dialog::confirm(
                loc::t("즐겨찾기 초기화", "Reset favorites"),
                loc::t("모든 즐겨찾기를 비울까요?", "Clear all favorites?"),
                Action::ResetFavorites,
            ));
        }
        });
        });
        });
        if restyle {
            style::apply(&ctx, self.settings.theme != "Light", self.settings.ui_font_size as f32);
        }
    }

    pub fn open_cleanup(&mut self) {
        let item = |name: &str, description: &str| CleanupItem {
            name: name.into(),
            description: description.into(),
            checked: true,
            bytes: None,
            size_text: String::new(),
        };
        let mut items: Vec<CleanupItem> =
            cleanup::folder_specs().iter().map(|s| item(loc::t(s.korean, s.english), loc::t(s.description_ko, s.description_en))).collect();
        items.push(item(loc::t("휴지통", "Recycle Bin"), loc::t("모든 드라이브의 휴지통을 비움", "Empties the Recycle Bin of every drive")));
        items.push(item(
            loc::t("메모리 정리", "Free memory"),
            loc::t(
                "다른 프로그램이 잡고 있는 여분의 메모리를 Windows에 돌려줌(효과는 일시적이며 열어 둔 프로그램은 그대로)",
                "Returns spare memory held by other programs to Windows (temporary; open programs stay as they are)",
            ),
        ));
        self.cleanup = Some(CleanupState { items, status: String::new(), busy: false, generation: 0, cancel: Arc::default() });
        self.scan_cleanup();
    }

    fn scan_cleanup(&mut self) {
        let Some(state) = &mut self.cleanup else { return };
        state.generation += 1;
        state.cancel.store(true, Ordering::Relaxed);
        state.cancel = Arc::default();
        state.busy = false;
        let (_, memory) = special_items();
        for (i, item) in state.items.iter_mut().enumerate() {
            item.bytes = None;
            item.size_text = if i == memory {
                win::memory_status().map_or_else(String::new, |(used, _, _)| {
                    let used = explorer::format_size(used);
                    loc::ts(format!("사용 중 {used}"), format!("{used} in use"))
                })
            } else {
                loc::t("검사 중…", "Scanning…").into()
            };
        }
        let (generation, cancel, tx, ctx) = (state.generation, state.cancel.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let send = |index, bytes| {
                let _ = tx.send(Msg::Cleanup(CleanupMessage::Scanned { generation, index, bytes }));
                ctx.request_repaint();
            };
            send(special_items().0, win::recycle_bin_query().map_or(0, |r| r.1));
            for (i, spec) in cleanup::folder_specs().iter().enumerate() {
                let totals = cleanup::run(spec, false, &cancel);
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                send(i, totals.bytes);
            }
        });
    }

    fn start_cleanup(&mut self) {
        let Some(state) = &mut self.cleanup else { return };
        state.busy = true;
        let selected: Vec<bool> = state.items.iter().map(|i| i.checked).collect();
        let (generation, cancel, tx, ctx) = (state.generation, state.cancel.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let send = |m| {
                let _ = tx.send(Msg::Cleanup(m));
                ctx.request_repaint();
            };
            let (mut freed, mut skipped) = (0u64, 0u64);
            let (recycle, memory) = special_items();
            for (i, spec) in cleanup::folder_specs().iter().enumerate() {
                if selected.get(i) == Some(&true) && !cancel.load(Ordering::Relaxed) {
                    let name = loc::t(spec.korean, spec.english);
                    send(CleanupMessage::Status { generation, text: loc::ts(format!("{name} 정리 중…"), format!("Cleaning {name}…")) });
                    let t = cleanup::run(spec, true, &cancel);
                    freed += t.bytes;
                    skipped += t.skipped;
                }
            }
            if selected[recycle] && !cancel.load(Ordering::Relaxed) {
                let before = win::recycle_bin_query().map_or(0, |r| r.1);
                if win::recycle_bin_empty().is_ok() {
                    freed += before;
                }
            }
            let size = explorer::format_size(freed);
            let mut text = loc::ts(format!("정리했습니다: {size} 확보."), format!("Done: freed {size}."));
            if skipped > 0 {
                let n = explorer::group_digits(skipped);
                text += &loc::ts(format!(" 사용 중이어서 건너뛴 파일 {n}개."), format!(" Skipped {n} file(s) in use."));
            }
            // 메모리 정리는 마지막에(지운 뒤의 상태를 정리).
            if selected[memory] && !cancel.load(Ordering::Relaxed) {
                let before = win::memory_status().map_or(0, |m| m.0);
                let n = cleanup::trim_memory(&cancel);
                let freed = explorer::format_size(before.saturating_sub(win::memory_status().map_or(0, |m| m.0)));
                text += &loc::ts(format!(" 메모리: 프로세스 {n}개에서 {freed} 확보."), format!(" Memory: freed {freed} from {n} processes."));
            }
            send(CleanupMessage::Finished { generation, text });
        });
    }

    pub fn cleanup_message(&mut self, message: CleanupMessage) {
        let Some(state) = &mut self.cleanup else { return };
        match message {
            CleanupMessage::Scanned { generation, index, bytes } if generation == state.generation => {
                if let Some(item) = state.items.get_mut(index) {
                    item.bytes = Some(bytes);
                    item.size_text = explorer::format_size(bytes);
                }
            }
            CleanupMessage::Status { generation, text } if generation == state.generation => state.status = text,
            CleanupMessage::Finished { generation, text } if generation == state.generation => {
                state.status = text;
                state.busy = false;
                self.refresh_drives();
                self.scan_cleanup();
            }
            _ => {}
        }
    }

    fn cleanup_window(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.cleanup else { return };
        let (mut close, mut rescan, mut start) = (false, false, false);
        let modal = Modal::new(Id::unique("cleanup")).frame(window_frame(ctx)).show(ctx, |ui| {
            ui.set_width(552.0);
            close |= title_row(ui, loc::t("PC 정리", "Clean up PC"));
            ui.add(egui::Label::new(loc::t(
                "Windows에 쌓인 임시 파일과 캐시를 지워 저장 공간을 확보하고, 메모리를 정리합니다. 문서나 설정은 지우지 않습니다.",
                "Frees disk space by deleting temp files and caches that pile up in Windows, and trims memory. Your documents and settings are not touched.",
            ))
            .wrap());
            ui.add_space(8.0);
            let (_, memory) = special_items();
            style::section(ui, icon::BROOM, loc::t("정리할 항목", "Items to clean"), |ui| {
                ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 300.0).max(120.0)).show(ui, |ui| {
                    for item in &mut state.items {
                        ui.horizontal(|ui| {
                            style::checkbox(ui, &mut item.checked, "", !state.busy);
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width() - 110.0);
                                ui.label(RichText::new(&item.name).font(style::bold(style::font_size(ui))));
                                ui.add(egui::Label::new(&item.description).wrap());
                            });
                            ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
                                let color = style::of(ui).accent_text;
                                ui.label(RichText::new(&item.size_text).color(color));
                            });
                        });
                        ui.add_space(8.0);
                    }
                });
            });
            let total: u64 = state.items.iter().enumerate().filter(|(i, x)| x.checked && *i != memory).filter_map(|(_, x)| x.bytes).sum();
            let size = explorer::format_size(total);
            ui.label(
                RichText::new(loc::ts(
                    format!("선택한 항목에서 약 {size}를 확보할 수 있습니다."),
                    format!("About {size} can be freed from the selected items."),
                ))
                .font(style::bold(style::font_size(ui))),
            );
            ui.label(RichText::new(&state.status).weak());
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let any = state.items.iter().any(|i| i.checked);
                close |= style::dialog_button(ui, loc::t("닫기", "Close"), false, true).clicked();
                start = style::dialog_button(ui, loc::t("정리 시작", "Clean up"), true, !state.busy && any).clicked();
                rescan = style::dialog_button(ui, loc::t("다시 검사", "Rescan"), false, !state.busy).clicked();
                if state.busy {
                    ui.spinner();
                }
            });
        });
        if (close || modal.should_close()) && self.dialog.is_none() {
            state.cancel.store(true, Ordering::Relaxed);
            self.cleanup = None;
            return;
        }
        if rescan {
            state.status.clear();
            self.scan_cleanup();
        } else if start {
            self.dialog = Some(Dialog::confirm(
                loc::t("PC 정리", "Clean up PC"),
                loc::t(
                    "선택한 항목의 파일을 영구 삭제합니다(휴지통을 거치지 않습니다). 계속할까요?",
                    "Files of the selected items will be permanently deleted (not moved to the Recycle Bin). Continue?",
                ),
                Action::StartCleanup,
            ));
        }
    }

    pub fn run_cleanup(&mut self) {
        self.start_cleanup();
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if self.about.is_none() {
            return;
        }
        let mut close = false;
        let mut open = None;
        let data = data_dir().to_string_lossy().into_owned();
        let logs = paths::join(&data, "logs");
        let version = env!("CARGO_PKG_VERSION");
        let logo = self.logo(ctx);
        let Some(about) = &self.about else { return };
        let modal = Modal::new(Id::unique("about")).frame(window_frame(ctx)).show(ctx, |ui| {
            ui.set_width(524.0);
            close |= title_row(ui, loc::t("PathDock Rust 정보", "About PathDock Rust"));
            ScrollArea::vertical().max_height(ui.ctx().content_rect().height() - 150.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((logo.id(), egui::vec2(72.0, 72.0))));
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(APP_NAME).font(style::bold(28.0)));
                        ui.label(loc::ts(format!("버전 {version}"), format!("Version {version}")));
                    });
                });
                ui.add_space(12.0);
                ui.add(egui::Label::new(loc::t(
                    "폴더 즐겨찾기 · 파일 탐색 · 내장 터미널을 한 화면에 묶은 개발자용 작업 공간",
                    "A developer workspace that brings folder favorites, file browsing and a built-in terminal into one window",
                ))
                .wrap());
                ui.add_space(12.0);
                style::section(ui, icon::KEYBOARD, loc::t("기능과 단축키", "Features and shortcuts"), |ui| {
                    ui.add(egui::Label::new(loc::t(
                        "즐겨찾기 10칸(빈 칸 클릭=현재 폴더 등록, 우클릭=편집) · 탐색기 · 내장 터미널(PowerShell/명령 프롬프트, 여러 탭) · 탐색기와 터미널의 경로 동기화(양방향/단방향/끄기).",
                        "10 favorite slots (click an empty one to register the current folder, right-click to edit) · explorer · built-in terminal (PowerShell/Command Prompt, tabs) · explorer/terminal path sync (both ways, one way, off).",
                    ))
                    .wrap());
                    ui.add_space(6.0);
                    ui.spacing_mut().interact_size.y = 16.0;
                    let color = style::of(ui).accent_text;
                    egui::Grid::new("shortcuts").spacing(egui::vec2(24.0, 4.0)).show(ui, |ui| {
                        for (keys, ko, en) in [
                            ("Enter / Backspace", "폴더·파일 열기 / 위 폴더로 (파일 목록)", "Open / parent folder (file list)"),
                            ("F2 / Delete", "이름 변경 / 삭제 - 휴지통으로", "Rename / delete to Recycle Bin"),
                            ("Ctrl+Shift+N", "새 폴더", "New folder"),
                            ("Ctrl+C / X / V", "파일 복사 / 잘라내기 / 붙여넣기", "Copy / cut / paste files"),
                            ("F5", "새로 고침", "Refresh"),
                            ("Ctrl+F", "이름 검색 (Esc로 해제)", "Search names (Esc clears)"),
                            ("Ctrl+Alt+C / E / L", "계산기 / 휴지통 비우기 / PC 정리", "Calculator / empty Recycle Bin / clean up"),
                            ("Ctrl+Shift+T / W", "터미널 새 탭 / 현재 탭 닫기", "New terminal tab / close tab"),
                            ("Ctrl+Tab / Ctrl+Shift+Tab", "다음 / 이전 터미널 탭", "Next / previous terminal tab"),
                            ("Ctrl+C", "터미널: 선택이 있으면 복사, 없으면 실행 중단", "Terminal: copy selection, otherwise interrupt"),
                            ("Ctrl+Shift+C / Ctrl+V", "터미널: 복사 / 붙여넣기", "Terminal: copy / paste"),
                        ] {
                            ui.label(RichText::new(keys).color(color));
                            ui.label(loc::t(ko, en));
                            ui.end_row();
                        }
                    });
                });
                style::section(ui, icon::INFO, loc::t("제품 정보", "Product"), |ui| {
                    let row = |ui: &mut Ui, key: &str, value: &mut dyn FnMut(&mut Ui)| {
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(egui::vec2(80.0, 18.0), Layout::left_to_right(egui::Align::Min), |ui| {
                                ui.set_min_width(80.0);
                                ui.label(key);
                            });
                            ui.vertical(|ui| value(ui));
                        });
                        ui.add_space(2.0);
                    };
                    row(ui, loc::t("제작", "Author"), &mut |ui| {
                        ui.label(RichText::new("PhulgrimLab").font(style::bold(style::font_size(ui))));
                    });
                    row(ui, loc::t("문의", "Contact"), &mut |ui| {
                        if ui.link("phulgrimlab@gmail.com").clicked() {
                            open = Some("mailto:phulgrimlab@gmail.com".to_string());
                        }
                    });
                    for (k, v) in [
                        (loc::t("사용 기술", "Technologies"), "Rust, egui/eframe, Windows ConPTY"),
                        (loc::t("데이터 폴더", "Data folder"), data.as_str()),
                        (loc::t("로그 폴더", "Log folder"), logs.as_str()),
                    ] {
                        row(ui, k, &mut |ui| {
                            ui.add(egui::Label::new(v).wrap());
                        });
                    }
                });
                ui.label(format!("{} {} · {}", loc::t("빌드", "Built"), about.build, about.windows));
                ui.label(RichText::new("© 2026 PhulgrimLab. All rights reserved.").weak());
            });
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                close |= style::dialog_button(ui, loc::t("닫기", "Close"), true, true).clicked();
                if style::dialog_button(ui, loc::t("로그 폴더 열기", "Open log folder"), false, true).clicked() {
                    open = Some(logs.clone());
                }
                if style::dialog_button(ui, loc::t("정보 복사", "Copy info"), false, true).clicked() {
                    let info = format!(
                        "{APP_NAME} {version}\r\n{} {} · {}\r\nPhulgrimLab · phulgrimlab@gmail.com",
                        loc::t("빌드", "Built"),
                        about.build,
                        about.windows
                    );
                    self.actions.push(Action::CopyText(info));
                }
            });
        });
        if let Some(target) = open {
            self.actions.push(Action::OpenAsUser(target));
        }
        if close || modal.should_close() {
            self.about = None;
        }
    }
}
