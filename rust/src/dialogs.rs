//! 확인/입력 창, 설정, PC 정리, 정보 창.
use crate::app::{Action, App, Msg};
use crate::style::{self, icon};
use eframe::egui::{self, Id, Key, Modal, RichText, ScrollArea, Ui};
use pathdock::settings::{
    DEFAULT_TERMINAL_FONT_SIZE, DEFAULT_UI_FONT_SIZE, MAX_TERMINAL_FONT_SIZE, MAX_UI_FONT_SIZE, MIN_TERMINAL_FONT_SIZE,
    MIN_UI_FONT_SIZE, TerminalShell, data_dir,
};
use pathdock::terminal::text::{THEMES, parse_color, resolve_theme, theme_index};
use pathdock::{cleanup, explorer, fileops, loc, paths, win};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum InputKind {
    Rename { pane: usize, path: String, is_dir: bool },
    NewFolder { pane: usize, parent: String },
    Favorite(usize),
}

pub enum Dialog {
    Confirm { title: String, message: String, ok: String, action: Action },
    Input { title: String, label: String, value: String, error: String, kind: InputKind, first: bool },
}

impl Dialog {
    pub fn confirm(title: impl Into<String>, message: impl Into<String>, ok: impl Into<String>, action: Action) -> Self {
        Dialog::Confirm { title: title.into(), message: message.into(), ok: ok.into(), action }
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

impl AboutState {
    pub fn new() -> Self {
        let build = std::env::current_exe()
            .and_then(std::fs::metadata)
            .map(|m| explorer::format_time(std::os::windows::fs::MetadataExt::last_write_time(&m)))
            .unwrap_or_default();
        Self { build, windows: win::windows_version() }
    }
}

const RECYCLE: usize = 0;
const MEMORY: usize = 1;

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
        let modal = Modal::new(Id::unique("message_dialog")).show(ctx, |ui| {
            ui.set_width(420.0);
            match dialog {
                Dialog::Confirm { title, message, ok, action } => {
                    ui.heading(title.as_str());
                    ui.add_space(8.0);
                    ScrollArea::vertical().max_height(260.0).show(ui, |ui| ui.add(egui::Label::new(message.as_str()).wrap()));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button(ok.as_str()).clicked() {
                            run = Some(action.clone());
                            close = true;
                        }
                        // 기본 버튼은 취소(Enter/Esc).
                        let cancel = ui.button(loc::t("취소", "Cancel"));
                        if cancel.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            close = true;
                        }
                    });
                }
                Dialog::Input { title, label, value, error, first, .. } => {
                    ui.heading(title.as_str());
                    ui.add_space(8.0);
                    ui.label(label.as_str());
                    let id = Id::unique("dialog_input");
                    let mut output = egui::TextEdit::singleline(value).id(id).desired_width(f32::INFINITY).show(ui);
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
                        ui.colored_label(ui.visuals().error_fg_color, error.as_str());
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button(loc::t("확인", "OK")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            submit = true;
                        }
                        if ui.button(loc::t("취소", "Cancel")).clicked() {
                            close = true;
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
                if name == paths::leaf(path) {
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
        let modal = Modal::new(Id::unique("settings")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(loc::t("설정", "Settings"));
            ui.add_space(8.0);
            ScrollArea::vertical().max_height(ui.ctx().content_rect().height() - 140.0).show(ui, |ui| self.settings_body(ui));
            ui.add_space(8.0);
            close = ui.button(loc::t("닫기", "Close")).clicked();
        });
        if (close || modal.should_close()) && self.dialog.is_none() {
            self.settings_open = false;
            self.save_settings();
        }
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut restyle = false;
        ui.label(RichText::new(loc::t("언어 / Language", "Language / 언어")).strong());
        let korean = loc::is_korean();
        egui::ComboBox::from_id_salt("language").selected_text(if korean { "한국어" } else { "English" }).show_ui(ui, |ui| {
            for (code, label) in [("ko", "한국어"), ("en", "English")] {
                if ui.selectable_label(korean == (code == "ko"), label).clicked() {
                    self.settings.language = code.into();
                    loc::apply_code(code);
                }
            }
        });
        ui.add_space(10.0);
        ui.label(RichText::new(loc::t("글꼴 크기", "Font size")).strong());
        ui.horizontal(|ui| {
            ui.label(loc::t("화면", "UI"));
            let mut size = self.settings.ui_font_size;
            let slider = egui::Slider::new(&mut size, MIN_UI_FONT_SIZE..=MAX_UI_FONT_SIZE).step_by(1.0);
            let response = ui.add(slider);
            // 끄는 중에 화면 전체가 바뀌면 손잡이가 따라 움직이므로 놓을 때 적용한다.
            if response.changed() {
                self.settings.ui_font_size = size;
            }
            restyle |= response.drag_stopped() || (response.changed() && !response.dragged());
        });
        ui.horizontal(|ui| {
            ui.label(loc::t("터미널", "Terminal"));
            ui.add(egui::Slider::new(&mut self.settings.terminal_font_size, MIN_TERMINAL_FONT_SIZE..=MAX_TERMINAL_FONT_SIZE).step_by(1.0));
        });
        if ui.button(loc::t("기본 크기로", "Reset sizes")).clicked() {
            self.settings.ui_font_size = DEFAULT_UI_FONT_SIZE;
            self.settings.terminal_font_size = DEFAULT_TERMINAL_FONT_SIZE;
            restyle = true;
        }
        ui.add_space(10.0);
        ui.checkbox(&mut self.settings.start_at_last_path, loc::t("시작할 때 마지막 폴더 열기", "Open the last folder on startup"));
        ui.add_space(10.0);
        ui.label(RichText::new(loc::t("터미널 색", "Terminal colors")).strong());
        let current = theme_index(&self.settings.terminal_theme);
        let theme_name = |i: usize| match THEMES[i].key {
            "Campbell" => loc::t("기본 (어두움)", "Default (dark)"),
            "Light" => loc::t("밝음", "Light"),
            _ => THEMES[i].name,
        };
        egui::ComboBox::from_id_salt("terminal_theme").selected_text(theme_name(current)).show_ui(ui, |ui| {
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
                ui.label(label);
                ui.add(egui::TextEdit::singleline(value).hint_text("#RRGGBB").desired_width(90.0));
                let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 16.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, egui::CornerRadius::same(2), style::argb(color));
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
        if ui.button(loc::t("기본 색으로", "Reset colors")).clicked() {
            self.settings.terminal_theme = pathdock::settings::DEFAULT_TERMINAL_THEME.into();
            self.settings.terminal_foreground.clear();
            self.settings.terminal_background.clear();
        }
        ui.add_space(10.0);
        ui.label(RichText::new(loc::t("터미널 셸", "Terminal shell")).strong());
        let shell = self.settings.terminal_shell;
        let shell_name = |s| match s {
            TerminalShell::PowerShell => "PowerShell",
            TerminalShell::CommandPrompt => loc::t("명령 프롬프트 (cmd)", "Command Prompt (cmd)"),
        };
        egui::ComboBox::from_id_salt("shell").selected_text(shell_name(shell)).show_ui(ui, |ui| {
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
                            loc::t("변경", "Change"),
                            Action::ChangeShell(option),
                        ));
                    } else {
                        self.actions.push(Action::ChangeShell(option));
                    }
                }
            }
        });
        ui.add_space(10.0);
        if ui.button(loc::t("즐겨찾기 초기화", "Reset favorites")).clicked() {
            self.dialog = Some(Dialog::confirm(
                loc::t("즐겨찾기 초기화", "Reset favorites"),
                loc::t("모든 즐겨찾기를 비울까요?", "Clear all favorites?"),
                loc::t("초기화", "Reset"),
                Action::ResetFavorites,
            ));
        }
        if restyle {
            style::apply(&ctx, self.settings.theme != "Light", self.settings.ui_font_size as f32);
        }
    }

    pub fn open_cleanup(&mut self) {
        let mut items = vec![
            CleanupItem {
                name: loc::t("휴지통", "Recycle Bin").into(),
                description: loc::t("휴지통에 있는 모든 항목을 영구 삭제", "Permanently deletes everything in the Recycle Bin").into(),
                checked: true,
                bytes: None,
                size_text: String::new(),
            },
            CleanupItem {
                name: loc::t("메모리 정리", "Trim memory").into(),
                description: loc::t(
                    "다른 프로그램이 잡고 있는 작업 메모리를 비움(필요하면 다시 불러옴)",
                    "Empties the working memory of other programs (they reload it when needed)",
                )
                .into(),
                checked: false,
                bytes: None,
                size_text: String::new(),
            },
        ];
        items.extend(cleanup::folder_specs().iter().map(|s| CleanupItem {
            name: loc::t(s.korean, s.english).into(),
            description: loc::t(s.description_ko, s.description_en).into(),
            checked: true,
            bytes: None,
            size_text: String::new(),
        }));
        self.cleanup = Some(CleanupState { items, status: String::new(), busy: false, generation: 0, cancel: Arc::default() });
        self.scan_cleanup();
    }

    fn scan_cleanup(&mut self) {
        let Some(state) = &mut self.cleanup else { return };
        state.generation += 1;
        state.cancel.store(true, Ordering::Relaxed);
        state.cancel = Arc::default();
        state.busy = false;
        for (i, item) in state.items.iter_mut().enumerate() {
            item.bytes = None;
            item.size_text = if i == MEMORY {
                win::memory_status().map_or_else(String::new, |(used, total, _)| {
                    format!("{} / {}", explorer::format_size(used), explorer::format_size(total))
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
            send(RECYCLE, win::recycle_bin_query().map_or(0, |r| r.1));
            for (i, spec) in cleanup::folder_specs().iter().enumerate() {
                let totals = cleanup::run(spec, false, &cancel);
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                send(i + 2, totals.bytes);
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
            for (i, spec) in cleanup::folder_specs().iter().enumerate() {
                if selected.get(i + 2) == Some(&true) && !cancel.load(Ordering::Relaxed) {
                    let name = loc::t(spec.korean, spec.english);
                    send(CleanupMessage::Status { generation, text: loc::ts(format!("{name} 정리 중…"), format!("Cleaning {name}…")) });
                    let t = cleanup::run(spec, true, &cancel);
                    freed += t.bytes;
                    skipped += t.skipped;
                }
            }
            if selected[RECYCLE] && !cancel.load(Ordering::Relaxed) {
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
            if selected[MEMORY] && !cancel.load(Ordering::Relaxed) {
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
        let modal = Modal::new(Id::unique("cleanup")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(loc::t("PC 정리", "Clean up PC"));
            ui.label(loc::t(
                "Windows에 쌓인 임시 파일과 캐시를 지워 저장 공간을 확보하고, 메모리를 정리합니다. 문서나 설정은 지우지 않습니다.",
                "Frees disk space by deleting temp files and caches that pile up in Windows, and trims memory. Your documents and settings are not touched.",
            ));
            ui.add_space(8.0);
            ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 240.0).max(120.0)).show(ui, |ui| {
                for item in &mut state.items {
                    ui.horizontal(|ui| {
                        ui.add_enabled(!state.busy, egui::Checkbox::new(&mut item.checked, ""));
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 130.0);
                            ui.label(RichText::new(&item.name).strong());
                            ui.add(egui::Label::new(RichText::new(&item.description).weak().small()).wrap());
                        });
                        ui.label(&item.size_text);
                    });
                    ui.add_space(4.0);
                }
            });
            let total: u64 = state.items.iter().filter(|i| i.checked).filter_map(|i| i.bytes).sum();
            let size = explorer::format_size(total);
            ui.label(RichText::new(loc::ts(
                format!("선택한 항목에서 약 {size}를 확보할 수 있습니다."),
                format!("About {size} can be freed from the selected items."),
            ))
            .strong());
            ui.label(RichText::new(&state.status).weak());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let any = state.items.iter().any(|i| i.checked);
                rescan = ui.add_enabled(!state.busy, egui::Button::new(loc::t("다시 검사", "Rescan"))).clicked();
                start = ui.add_enabled(!state.busy && any, egui::Button::new(loc::t("정리 시작", "Clean up"))).clicked();
                close = ui.button(loc::t("닫기", "Close")).clicked();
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
                loc::t("정리", "Clean up"),
                Action::StartCleanup,
            ));
        }
    }

    pub fn run_cleanup(&mut self) {
        self.start_cleanup();
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let Some(about) = &self.about else { return };
        let mut close = false;
        let data = data_dir().to_string_lossy().into_owned();
        let logs = paths::join(&data, "logs");
        let version = env!("CARGO_PKG_VERSION");
        let modal = Modal::new(Id::unique("about")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new("PathDock").size(28.0).strong());
            ui.label(format!("{version} (Rust) · {} {}", loc::t("빌드", "Built"), about.build));
            ui.label(RichText::new(&about.windows).weak());
            ui.add_space(6.0);
            ui.add(egui::Label::new(loc::t(
                "폴더 즐겨찾기 · 파일 탐색 · 내장 터미널을 한 화면에 묶은 개발자용 작업 공간",
                "A developer workspace that brings folder favorites, file browsing and a built-in terminal into one window",
            ))
            .wrap());
            ui.add_space(8.0);
            egui::Grid::new("shortcuts").striped(true).show(ui, |ui| {
                for (keys, ko, en) in [
                    ("Ctrl+F", "이름 검색", "Filter by name"),
                    ("F2 / Delete", "이름 변경 / 삭제", "Rename / delete"),
                    ("F5 / Backspace", "새로 고침 / 상위 폴더", "Refresh / up one level"),
                    ("Ctrl+Shift+N", "새 폴더", "New folder"),
                    ("Ctrl+H", "숨김 파일 표시", "Show hidden files"),
                    ("Ctrl+Shift+C / V", "경로 복사 / 터미널에 입력", "Copy path / type into terminal"),
                    ("Ctrl+Shift+T / W", "터미널 탭 열기 / 닫기", "Open / close terminal tab"),
                    ("Ctrl+Tab", "다음 터미널 탭", "Next terminal tab"),
                    ("Ctrl+Alt+C / E / L", "계산기 / 휴지통 비우기 / PC 정리", "Calculator / empty Recycle Bin / clean up"),
                ] {
                    ui.label(RichText::new(keys).strong());
                    ui.label(loc::t(ko, en));
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            egui::Grid::new("facts").show(ui, |ui| {
                for (k, v) in [
                    (loc::t("제작", "Author"), "PhulgrimLab".to_string()),
                    (loc::t("문의", "Contact"), "phulgrimlab@gmail.com".to_string()),
                    (loc::t("사용 기술", "Technologies"), "Rust, egui/eframe, Windows ConPTY".to_string()),
                    (loc::t("데이터 폴더", "Data folder"), data.clone()),
                    (loc::t("로그 폴더", "Log folder"), logs.clone()),
                ] {
                    ui.label(RichText::new(k).weak());
                    ui.label(v);
                    ui.end_row();
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if style::tool_button(ui, icon::COPY, ui.visuals().text_color(), Some(loc::t("정보 복사", "Copy info")), "").clicked() {
                    let info = format!(
                        "PathDock {version} (Rust)\r\n{} {} · {}\r\nPhulgrimLab · phulgrimlab@gmail.com",
                        loc::t("빌드", "Built"),
                        about.build,
                        about.windows
                    );
                    self.actions.push(Action::CopyText(info));
                }
                if ui.button(loc::t("로그 폴더 열기", "Open log folder")).clicked() {
                    win::shell_execute(&logs, None, None, None);
                }
                if ui.button(loc::t("메일 보내기", "Send mail")).clicked() {
                    win::shell_execute("mailto:phulgrimlab@gmail.com", None, None, None);
                }
                close = ui.button(loc::t("닫기", "Close")).clicked();
            });
        });
        if close || modal.should_close() {
            self.about = None;
        }
    }
}
