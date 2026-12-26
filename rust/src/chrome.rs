//! 창의 큰 배치: 도구 줄, 즐겨찾기 띠, 상태 표시줄, 알림, 전역 단축키.
use crate::app::{Action, App};
use crate::explorer_view::in_rect;
use crate::style::{self, icon};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Key, Layout, Modifiers, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2,
};
use pathdock::settings::{ExplorerLayout, MAX_FAVORITES, SyncMode};
use pathdock::{loc, win};
use std::time::Duration;

const SIDEBAR_WIDTH: f32 = 220.0;

impl App {
    fn global_keys(&mut self, ctx: &egui::Context) {
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        let count = self.terminal.tabs.len().max(1);
        let selected = self.terminal.selected;
        ctx.input_mut(|i| {
            if i.consume_key(ctrl_shift, Key::T) {
                self.actions.push(Action::NewTab);
            }
            if i.consume_key(ctrl_shift, Key::W) {
                self.actions.push(Action::CloseTab(selected));
            }
            // Shift가 있는 쪽을 먼저(consume_key는 여분의 Shift를 허용한다).
            if i.consume_key(ctrl_shift, Key::Tab) {
                self.actions.push(Action::SelectTab((selected + count - 1) % count));
            }
            if i.consume_key(Modifiers::CTRL, Key::Tab) {
                self.actions.push(Action::SelectTab((selected + 1) % count));
            }
            if i.consume_key(ctrl_alt, Key::C) {
                self.actions.push(Action::Calculator);
            }
            if i.consume_key(ctrl_alt, Key::E) {
                self.actions.push(Action::AskEmptyRecycleBin);
            }
            if i.consume_key(ctrl_alt, Key::L) {
                self.actions.push(Action::OpenCleanup);
            }
        });
    }

    fn modal_open(&self) -> bool {
        self.dialog.is_some() || self.settings_open || self.cleanup.is_some() || self.about.is_some()
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        // 좁으면 아이콘만 보여 준다.
        let wide = ui.available_width() >= 1500.0 + (self.settings.ui_font_size as f32 - 12.0) * 40.0;
        let label = |text: &'static str| wide.then_some(text);
        ui.horizontal(|ui| {
            for (layout, glyph, tip) in [
                (ExplorerLayout::Single, icon::SINGLE, loc::t("창 1개", "Single pane")),
                (ExplorerLayout::Dual, icon::DUAL, loc::t("좌우 2개", "Two panes")),
                (ExplorerLayout::Quad, icon::QUAD, loc::t("4분할", "Four panes")),
            ] {
                let size = ui.text_style_height(&egui::TextStyle::Body);
                if ui.selectable_label(self.settings.layout == layout, style::icon_text(glyph, size)).on_hover_text(tip).clicked() {
                    self.actions.push(Action::SetLayout(layout));
                }
            }
            ui.separator();
            if ui.add(egui::Button::new(RichText::new("PathDock").strong()).frame(false)).on_hover_text(loc::t("정보", "About")).clicked() {
                self.actions.push(Action::OpenAbout);
            }
            ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).weak().small());
            if style::tool_button(ui, icon::DESKTOP, style::hex(0x4FC3F7), label(loc::t("바탕화면", "Desktop")), loc::t("바탕화면", "Desktop"))
                .clicked()
            {
                self.actions.push(Action::OpenKnown(win::desktop_folder()));
            }
            if style::tool_button(ui, icon::DOWNLOAD, style::hex(0x66BB6A), label(loc::t("다운로드", "Downloads")), loc::t("다운로드", "Downloads"))
                .clicked()
            {
                self.actions.push(Action::OpenKnown(win::downloads_folder()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if style::tool_button(ui, icon::THEME, style::hex(0xF5B83D), label(loc::t("테마", "Theme")), loc::t("밝게/어둡게", "Light/dark"))
                    .clicked()
                {
                    self.actions.push(Action::ToggleTheme);
                }
                if style::tool_button(ui, icon::SETTINGS, style::hex(0xA78BFA), label(loc::t("설정", "Settings")), loc::t("설정", "Settings"))
                    .clicked()
                {
                    self.actions.push(Action::OpenSettings);
                }
                if style::tool_button(ui, icon::BROOM, style::hex(0x34C38F), label(loc::t("정리", "Clean up")), "Ctrl+Alt+L").clicked() {
                    self.actions.push(Action::OpenCleanup);
                }
                if style::tool_button(ui, icon::DELETE, style::hex(0xF2994A), label(loc::t("휴지통", "Recycle Bin")), "Ctrl+Alt+E").clicked() {
                    self.actions.push(Action::AskEmptyRecycleBin);
                }
                if style::tool_button(ui, icon::CALCULATOR, style::hex(0x4F8CFF), label(loc::t("계산기", "Calculator")), "Ctrl+Alt+C")
                    .clicked()
                {
                    self.actions.push(Action::Calculator);
                }
                ui.add_space(8.0);
                let clock = ui.add(egui::Label::new(win::clock_text()).sense(Sense::click()));
                if clock.on_hover_text(loc::t("두 번 클릭: 알림 센터", "Double-click: notification center")).double_clicked() {
                    win::shell_execute("ms-actioncenter:", None, None, None);
                }
            });
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    fn favorites_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let sync_width = 190.0;
            let width = ui.available_width() - sync_width;
            // 한 줄에 10개가 좁으면 5개씩 두 줄.
            let per_row = if width / MAX_FAVORITES as f32 >= 100.0 { MAX_FAVORITES } else { 5 };
            let chip = vec2((width / per_row as f32 - ui.spacing().item_spacing.x).max(40.0), ui.spacing().interact_size.y);
            ui.vertical(|ui| {
                for row in 0..MAX_FAVORITES / per_row {
                    ui.horizontal(|ui| {
                        for slot in row * per_row..(row + 1) * per_row {
                            self.favorite_chip(ui, slot, chip);
                        }
                    });
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.sync_selector(ui));
        });
    }

    fn favorite_chip(&mut self, ui: &mut Ui, slot: usize, size: egui::Vec2) {
        let entry = self.settings.favorites.get(slot).filter(|f| !f.path.is_empty()).cloned();
        let text = match &entry {
            Some(f) => RichText::new(&f.name),
            None => RichText::new(loc::t("등록", "Add")).weak(),
        };
        let response = ui.add_sized(size, egui::Button::new(text).truncate());
        let response = match &entry {
            Some(f) => response.on_hover_text(&f.path),
            None => response.on_hover_text(loc::t("현재 폴더 등록", "Register the current folder")),
        };
        if response.clicked() {
            self.actions.push(match &entry {
                Some(f) => Action::OpenKnown(f.path.clone()),
                None => Action::RegisterFavorite(slot),
            });
        }
        response.context_menu(|ui| {
            let exists = entry.is_some();
            let mut item = |ui: &mut Ui, enabled: bool, label: &str, action: Action| {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    self.actions.push(action);
                    ui.close();
                }
            };
            item(ui, true, loc::t("현재 폴더를 이 칸에 등록", "Register current folder here"), Action::RegisterFavorite(slot));
            item(ui, exists, loc::t("이름 바꾸기...", "Rename..."), Action::RenameFavorite(slot));
            item(ui, exists && slot > 0, loc::t("왼쪽으로 이동", "Move left"), Action::MoveFavorite(slot, -1));
            item(ui, exists && slot + 1 < MAX_FAVORITES, loc::t("오른쪽으로 이동", "Move right"), Action::MoveFavorite(slot, 1));
            item(ui, exists, loc::t("이 칸 비우기", "Clear this slot"), Action::ClearFavorite(slot));
        });
    }

    fn sync_name(mode: SyncMode) -> &'static str {
        match mode {
            SyncMode::Bidirectional => loc::t("양방향", "Both ways"),
            SyncMode::ExplorerToTerminal => loc::t("탐색기 → 터미널", "Explorer → Terminal"),
            SyncMode::TerminalToExplorer => loc::t("터미널 → 탐색기", "Terminal → Explorer"),
            SyncMode::Off => loc::t("동기화 끄기", "Sync off"),
        }
    }

    fn sync_selector(&mut self, ui: &mut Ui) {
        let current = self.settings.sync_mode;
        egui::ComboBox::from_id_salt("sync_mode").width(160.0).selected_text(Self::sync_name(current)).show_ui(ui, |ui| {
            for mode in [SyncMode::Bidirectional, SyncMode::ExplorerToTerminal, SyncMode::TerminalToExplorer, SyncMode::Off] {
                if ui.selectable_label(mode == current, Self::sync_name(mode)).clicked() && mode != current {
                    self.settings.sync_mode = mode;
                    self.save_settings();
                    self.sync_terminal();
                }
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let mode = Self::sync_name(self.settings.sync_mode);
            ui.label(RichText::new(loc::ts(format!("경로 동기화: {mode}"), format!("Path sync: {mode}"))).weak().small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Some(u) = self.usage else { return };
                let meter = |ui: &mut Ui, label: &str, value: Option<f64>, tip: String| {
                    let text = value.map_or_else(|| format!("{label} N/A"), |v| format!("{label} {v:.0}%"));
                    let warning = value.is_some_and(|v| v >= 85.0);
                    let fill = if warning { style::hex(0xE5484D) } else { style::hex(0x3B9EF5) };
                    let bar = egui::ProgressBar::new(value.unwrap_or(0.0) as f32 / 100.0).desired_width(70.0).desired_height(6.0).fill(fill);
                    ui.add(bar).on_hover_text(tip);
                    ui.label(RichText::new(text).small());
                };
                let (used, total) = (pathdock::explorer::format_size(u.memory_used), pathdock::explorer::format_size(u.memory_total));
                meter(ui, loc::t("메모리", "Memory"), Some(u.memory), format!("{used} / {total}"));
                ui.add_space(10.0);
                meter(ui, "GPU", u.gpu, String::from("GPU"));
                ui.add_space(10.0);
                meter(ui, "CPU", Some(u.cpu), String::from("CPU"));
            });
        });
    }

    /// 탐색 영역 아래쪽에 겹쳐 보이는 알림.
    fn info_bar(&mut self, ctx: &egui::Context, explorer: Rect) {
        let Some((message, warning, until)) = self.info.clone() else { return };
        ctx.request_repaint_after(until.saturating_duration_since(std::time::Instant::now()));
        egui::Area::new(egui::Id::unique("info_bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(explorer.left() + 12.0, explorer.bottom() - 52.0))
            .show(ctx, |ui| {
                let (title, fill) = if warning {
                    (loc::t("알림", "Notice"), style::hex(0x8A5A00))
                } else {
                    (loc::t("완료", "Done"), style::hex(0x1E6B34))
                };
                egui::Frame::NONE.fill(fill).corner_radius(4).inner_margin(10).show(ui, |ui| {
                    ui.set_width((explorer.width() - 44.0).max(200.0));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).strong().color(Color32::WHITE));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(style::icon_text(icon::CLOSE, 10.0).color(Color32::WHITE)).frame(false)).clicked() {
                                self.info = None;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(message).color(Color32::WHITE)).truncate());
                            });
                        });
                    });
                });
            });
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.modal_open() {
            self.global_keys(&ctx);
        }
        egui::Frame::NONE.inner_margin(8).show(ui, |ui| {
            self.toolbar(ui);
            ui.separator();
            self.favorites_bar(ui);
            ui.add_space(6.0);

            let mut body = ui.available_rect_before_wrap();
            ui.allocate_rect(body, Sense::hover());
            let status_height = ui.text_style_height(&egui::TextStyle::Body) + 8.0;
            let status = Rect::from_min_max(pos2(body.left(), body.bottom() - status_height), body.max);
            body.max.y = status.top() - 4.0;

            // 탐색기와 터미널의 높이 비율(4분할은 따로 저장).
            let quad = self.settings.layout == ExplorerLayout::Quad;
            let ratio = if quad { self.settings.quad_explorer_ratio } else { self.settings.explorer_ratio };
            let splitter = 6.0;
            let explorer_height = if self.settings.terminal_collapsed {
                body.height() - ui.spacing().interact_size.y - 14.0
            } else {
                (body.height() * ratio.clamp(0.15, 0.85) as f32).min(body.height() - 120.0).max(120.0)
            };
            let explorer = Rect::from_min_size(body.min, vec2(body.width(), explorer_height));
            let split = Rect::from_min_size(pos2(body.left(), explorer.bottom()), vec2(body.width(), splitter));
            let terminal = Rect::from_min_max(pos2(body.left(), split.bottom()), body.max);

            let side = Rect::from_min_size(explorer.min, vec2(SIDEBAR_WIDTH, explorer.height()));
            in_rect(ui, side, "sidebar", |ui| self.sidebar(ui));
            let panes = Rect::from_min_max(pos2(side.right() + 6.0, explorer.top()), explorer.max);
            self.pane_area(ui, panes);

            if !self.settings.terminal_collapsed {
                let handle = ui.interact(split, ui.scope_id().with("splitter"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeVertical);
                if handle.dragged() && let Some(p) = handle.interact_pointer_pos() {
                    let value = f64::from((p.y - body.top()) / body.height()).clamp(0.15, 0.85);
                    if quad {
                        self.settings.quad_explorer_ratio = value;
                    } else {
                        self.settings.explorer_ratio = value;
                    }
                }
                if handle.hovered() || handle.dragged() {
                    ui.painter().rect_filled(split.shrink(1.5), CornerRadius::same(2), ui.visuals().widgets.hovered.bg_fill);
                }
            }
            ui.scope_builder(UiBuilder::new().id_salt("terminal_area").max_rect(terminal), |ui| {
                ui.set_clip_rect(terminal);
                self.terminal_panel(ui);
            });
            in_rect(ui, status, "status", |ui| self.status_bar(ui));
            self.info_bar(&ctx, explorer);
        });

        // 아무 위젯도 초점을 갖지 않으면 키는 파일 목록의 것이다.
        if !self.modal_open() && ctx.memory(|m| m.focused().is_none()) && !egui::Popup::is_any_open(&ctx) {
            self.list_keys();
        }
        self.drag_hint(&ctx);
        self.dialogs(&ctx);
    }
}
