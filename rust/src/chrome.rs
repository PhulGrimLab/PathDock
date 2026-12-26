//! 창의 큰 배치: 제목 표시줄, 즐겨찾기 띠, 이동 버튼 줄, 터미널 띠, 상태 표시줄, 알림, 전역 단축키.
//! 치수는 WPF판 MainWindow.xaml을 따른다.
use crate::app::{Action, App};
use crate::explorer_view::in_rect;
use crate::style::{self, Look, icon};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Modifiers, Rect, ResizeDirection, RichText, Sense, Stroke,
    StrokeKind, Ui, ViewportCommand, pos2, vec2,
};
use pathdock::settings::{ExplorerLayout, MAX_FAVORITES, SyncMode};
use pathdock::{APP_NAME, explorer, loc, paths, win};
use std::time::Duration;

const TITLE_HEIGHT: f32 = 48.0;
const FAVORITES_HEIGHT: f32 = 52.0;
pub const SIDEBAR_WIDTH: f32 = 220.0;
const NAV_HEIGHT: f32 = 38.0;
const SPLITTER: f32 = 5.0;
const STATUS_HEIGHT: f32 = 27.0;

/// 왼쪽에서 오른쪽으로 rect를 잘라 내는 도우미.
fn take(x: &mut f32, center_y: f32, width: f32, height: f32) -> Rect {
    let rect = Rect::from_min_size(pos2(*x, (center_y - height / 2.0).round()), vec2(width, height));
    *x += width;
    rect
}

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

    /// 창 가장자리를 끌어 크기를 바꾼다(기본 테두리가 없으므로 직접 처리).
    fn window_resize(ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized == Some(true)) {
            return;
        }
        let area = ctx.content_rect();
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let edge = 5.0;
        let (w, e) = (p.x <= area.left() + edge, p.x >= area.right() - edge);
        let (n, s) = (p.y <= area.top() + edge, p.y >= area.bottom() - edge);
        use ResizeDirection::*;
        let (direction, cursor) = match (n, s, w, e) {
            (true, _, true, _) => (NorthWest, CursorIcon::ResizeNorthWest),
            (true, _, _, true) => (NorthEast, CursorIcon::ResizeNorthEast),
            (_, true, true, _) => (SouthWest, CursorIcon::ResizeSouthWest),
            (_, true, _, true) => (SouthEast, CursorIcon::ResizeSouthEast),
            (true, ..) => (North, CursorIcon::ResizeNorth),
            (_, true, ..) => (South, CursorIcon::ResizeSouth),
            (_, _, true, _) => (West, CursorIcon::ResizeWest),
            (_, _, _, true) => (East, CursorIcon::ResizeEast),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }

    fn title_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let p = style::of(ui);
        let ctx = ui.ctx().clone();
        let size = style::font_size(ui);
        let maximized = ctx.input(|i| i.viewport().maximized == Some(true));
        // 빈 곳: 끌어서 이동, 두 번 클릭해서 최대화. 버튼보다 먼저 만들어 아래에 둔다.
        let drag = ui.interact(bar, ui.scope_id().with("title_drag"), Sense::click_and_drag());
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let y = bar.center().y - 1.0;

        // 창 조작 버튼.
        let mut right = bar.right();
        for (glyph, tip, kind) in [
            (icon::WINDOW_CLOSE, loc::t("닫기", "Close"), 0),
            (if maximized { icon::RESTORE } else { icon::MAXIMIZE }, loc::t("최대화", "Maximize"), 1),
            (icon::MINIMIZE, loc::t("최소화", "Minimize"), 2),
        ] {
            let rect = Rect::from_min_size(pos2(right - 44.0, bar.top()), vec2(44.0, 32.0));
            let look = if kind == 0 { Look::filled(Color32::TRANSPARENT, style::hex(0xC42B1C)) } else { Look::flat(&p) };
            let look = Look { radius: 0, border: Color32::TRANSPARENT, ..look };
            if style::icon_button(ui, rect, "caption", glyph, 10.0, p.text, look, true, "").on_hover_text(tip).clicked() {
                ctx.send_viewport_cmd(match kind {
                    0 => ViewportCommand::Close,
                    1 => ViewportCommand::Maximized(!maximized),
                    _ => ViewportCommand::Minimized(true),
                });
            }
            right -= 44.0;
        }

        // 좁으면 버튼 글자를 감추고 아이콘만 남긴다.
        let wide = bar.width() >= 1800.0 + (size - 12.0) * 60.0;
        let bold = style::bold(size);
        let width = |ui: &Ui, label: &str| if wide { style::text_width(ui, label, style::bold(size)) + 40.0 } else { 36.0 };

        let draw = |ui: &mut Ui, rect: Rect, glyph: &str, color: Color32, label: &str, tip: &str| {
            let response = style::button(ui, rect, ("title", label), Look::control(&p), true, label);
            if wide {
                style::icon_at(ui, pos2(rect.left() + 18.0, rect.center().y), glyph, 14.0, color);
                style::text(ui, rect.with_min_x(rect.left() + 30.0), label, style::bold(size), p.text, Align::Min);
            } else {
                style::icon_at(ui, rect.center(), glyph, 14.0, color);
            }
            response.on_hover_text(tip).clicked()
        };

        let mut x = bar.left() + 12.0;
        // 로고 + 이름(누르면 정보 창).
        let name_width = style::text_width(ui, APP_NAME, bold.clone());
        let about = take(&mut x, y, name_width + 39.0, 27.0);
        if style::button(ui, about, "about", Look { fill: Color32::TRANSPARENT, ..Look::control(&p) }, true, APP_NAME)
            .on_hover_text(loc::t("PathDock Rust 정보", "About PathDock Rust"))
            .clicked()
        {
            self.actions.push(Action::OpenAbout);
        }
        let logo = Rect::from_center_size(pos2(about.left() + 12.0, y), vec2(16.0, 16.0));
        let texture = self.logo(&ctx);
        ui.painter().image(texture.id(), logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        style::text(ui, about.with_min_x(about.left() + 27.0), APP_NAME, bold.clone(), p.text, Align::Min);
        x += 3.0;
        let version = loc::ts(format!("v1.0 · 빌드 {}", self.build_date()), format!("v1.0 · built {}", self.build_date()));
        let version_width = style::text_width(ui, &version, egui::FontId::proportional(size));
        let rect = take(&mut x, y, version_width, 26.0);
        style::text(ui, rect.expand2(vec2(2.0, 0.0)), &version, egui::FontId::proportional(size), p.secondary, Align::Min);
        x += 6.0;
        let desktop = loc::t("바탕화면", "Desktop");
        let rect = take(&mut x, y, width(ui, desktop), 25.0);
        if draw(ui, rect, icon::DESKTOP, style::hex(0x4FC3F7), desktop, desktop) {
            self.actions.push(Action::OpenKnown(win::desktop_folder()));
        }
        x += 6.0;
        let downloads = loc::t("다운로드", "Downloads");
        let rect = take(&mut x, y, width(ui, downloads), 25.0);
        if draw(ui, rect, icon::DOWNLOAD, style::hex(0x66BB6A), downloads, downloads) {
            self.actions.push(Action::OpenKnown(win::downloads_folder()));
        }

        // 배치 버튼 3개(4분할, 2묶음, 한 경로).
        x += 35.0;
        for (layout, tip) in [
            (ExplorerLayout::Quad, loc::t("폴더 4개: 각각 다른 폴더를 2열 2행으로", "4 folders: independent folders in 2 columns x 2 rows")),
            (ExplorerLayout::Dual, loc::t("폴더 2묶음: 각각 상위 폴더 열 + 폴더", "2 folder pairs: each with a parent-folder column")),
            (ExplorerLayout::Single, loc::t("한 경로: 상위 폴더 3개와 현재 폴더", "One path: three parent folders and the current folder")),
        ] {
            let rect = take(&mut x, y, 42.0, 26.0);
            x += 6.0;
            let selected = self.settings.layout == layout;
            let look = Look { radius: 4, ..if selected { Look::filled(p.accent, p.accent) } else { Look::address(&p) } };
            let response = style::button(ui, rect, ("layout", tip), look, true, tip);
            if selected {
                ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(2.0, p.active_border), StrokeKind::Inside);
            }
            layout_picture(ui, rect.center() - vec2(12.0, 8.0), layout, if selected { Color32::WHITE } else { p.secondary });
            if response.on_hover_text(tip).clicked() {
                self.actions.push(Action::SetLayout(layout));
            }
        }
        let left_end = x;

        // 오른쪽 버튼(오른쪽에서 왼쪽으로).
        let mut x = right - 5.0;
        let dark = self.settings.theme != "Light";
        let buttons: [(&str, Color32, &str, &str, Action); 5] = [
            (if dark { icon::SUN } else { icon::MOON }, style::hex(0xF5B83D), loc::t("테마", "Theme"), loc::t("밝게/어둡게", "Light/dark"), Action::ToggleTheme),
            (icon::SETTINGS, style::hex(0xA78BFA), loc::t("설정", "Settings"), loc::t("설정", "Settings"), Action::OpenSettings),
            (icon::BROOM, style::hex(0x34C38F), loc::t("정리", "Clean up"), loc::t("PC 정리 (Ctrl+Alt+L)", "Clean up PC (Ctrl+Alt+L)"), Action::OpenCleanup),
            (icon::DELETE, style::hex(0xF2994A), loc::t("휴지통", "Recycle Bin"), loc::t("휴지통 비우기 (Ctrl+Alt+E)", "Empty Recycle Bin (Ctrl+Alt+E)"), Action::AskEmptyRecycleBin),
            (icon::CALCULATOR, style::hex(0x4F8CFF), loc::t("계산기", "Calculator"), loc::t("계산기 (Ctrl+Alt+C)", "Calculator (Ctrl+Alt+C)"), Action::Calculator),
        ];
        for (glyph, color, label, tip, action) in buttons {
            let w = width(ui, label);
            let rect = Rect::from_min_size(pos2(x - w, (y - 12.5).round()), vec2(w, 25.0));
            x -= w + 6.0;
            if draw(ui, rect, glyph, color, label, tip) {
                self.actions.push(action);
            }
        }
        x -= 8.0;
        let clock = win::clock_text();
        let font = egui::FontId::proportional(size + 2.0);
        let w = style::text_width(ui, &clock, font.clone());
        if x - w > left_end + 8.0 {
            let rect = Rect::from_min_size(pos2(x - w, y - 12.0), vec2(w, 24.0));
            style::text(ui, rect.expand2(vec2(2.0, 0.0)), &clock, font, p.text, Align::Min);
            if ui
                .interact(rect, ui.scope_id().with("clock"), Sense::click())
                .on_hover_text(loc::t("더블 클릭: 달력 열기", "Double-click: open calendar"))
                .double_clicked()
            {
                self.actions.push(Action::OpenAsUser("ms-actioncenter:".into()));
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn favorites_bar(&mut self, ui: &mut Ui, band: Rect) {
        let p = style::of(ui);
        ui.painter().rect_filled(band, CornerRadius::ZERO, p.favorites);
        for y in [band.top() + 0.5, band.bottom() - 0.5] {
            ui.painter().hline(band.x_range(), y, Stroke::new(1.0, p.border));
        }
        let content = band.shrink2(vec2(12.0, 0.0));
        // 동기화 선택(오른쪽).
        let combo = Rect::from_min_size(pos2(content.right() - 150.0, content.center().y - 17.0), vec2(150.0, 34.0));
        let label = loc::t("경로 동기화", "Path sync");
        let size = style::font_size(ui);
        let label_width = style::text_width(ui, label, egui::FontId::proportional(size));
        let label_rect = Rect::from_min_size(pos2(combo.left() - label_width - 8.0, combo.top()), vec2(label_width + 2.0, combo.height()));
        style::text(ui, label_rect, label, egui::FontId::proportional(size), p.secondary, Align::Min);
        style::icon_at(ui, pos2(label_rect.left() - 13.0, combo.center().y), icon::SYNC, 13.0, p.accent_text);
        in_rect(ui, combo, "sync", |ui| self.sync_selector(ui));

        // 칩 10칸(왼쪽). 좁으면 5칸씩 두 줄.
        let room = label_rect.left() - 20.0 - 16.0 - content.left();
        let per_row = if room / MAX_FAVORITES as f32 >= 96.0 { MAX_FAVORITES } else { 5 };
        let rows = MAX_FAVORITES / per_row;
        let step = vec2(room / per_row as f32, 29.0);
        let top = content.center().y - (rows as f32 * step.y - 3.0) / 2.0;
        for slot in 0..MAX_FAVORITES {
            let min = pos2(content.left() + (slot % per_row) as f32 * step.x, top + (slot / per_row) as f32 * step.y);
            let height = if rows > 1 { 23.0 } else { 26.0 };
            self.favorite_chip(ui, slot, Rect::from_min_size(min.round(), vec2(step.x - 6.0, height)));
        }
    }

    fn favorite_chip(&mut self, ui: &mut Ui, slot: usize, rect: Rect) {
        let p = style::of(ui);
        let entry = self.settings.favorites.get(slot).filter(|f| !f.path.is_empty()).cloned();
        let name = entry.as_ref().map_or_else(|| loc::t("등록", "Add").to_string(), |f| f.name.clone());
        let look = Look { fill: p.chip, hover: p.control_hover, border: p.chip_border, radius: 2 };
        let response = style::button(ui, rect, ("favorite", slot), look, true, &format!("{} {name}", slot + 1));
        let size = style::font_size(ui);
        let badge = Rect::from_min_size(rect.min + vec2(4.0, (rect.height() - 18.0) / 2.0), vec2(18.0, 18.0));
        let badge_fill = if entry.is_some() { p.accent } else { p.chip_border };
        ui.painter().rect_filled(badge, CornerRadius::same(2), badge_fill);
        style::text(ui, badge, &(slot + 1).to_string(), style::bold(size - 1.0), Color32::WHITE, Align::Center);
        let (glyph, glyph_color, text_color) = match &entry {
            Some(_) => (icon::FOLDER, p.accent_text, p.text),
            None => (icon::ADD, p.tertiary, p.tertiary),
        };
        style::icon_at(ui, pos2(badge.right() + 13.0, rect.center().y), glyph, 12.0, glyph_color);
        let label = Rect::from_min_max(pos2(badge.right() + 24.0, rect.top()), pos2(rect.right() - 4.0, rect.bottom()));
        style::text(ui, label, &name, egui::FontId::proportional(size), text_color, Align::Min);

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
            item(ui, true, loc::t("현재 폴더를 이 칸에 등록", "Register current folder in this slot"), Action::RegisterFavorite(slot));
            item(ui, exists, loc::t("이름 바꾸기...", "Rename..."), Action::RenameFavorite(slot));
            item(ui, exists && slot > 0, loc::t("왼쪽으로 이동", "Move left"), Action::MoveFavorite(slot, -1));
            item(ui, exists && slot + 1 < MAX_FAVORITES, loc::t("오른쪽으로 이동", "Move right"), Action::MoveFavorite(slot, 1));
            ui.separator();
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
        let p = style::of(ui);
        ui.spacing_mut().interact_size.y = 34.0;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = p.chip;
        let current = self.settings.sync_mode;
        egui::ComboBox::from_id_salt("sync_mode").icon(style::chevron).width(150.0).selected_text(Self::sync_name(current)).show_ui(ui, |ui| {
            for mode in [SyncMode::Bidirectional, SyncMode::ExplorerToTerminal, SyncMode::TerminalToExplorer, SyncMode::Off] {
                if ui.selectable_label(mode == current, Self::sync_name(mode)).clicked() && mode != current {
                    self.settings.sync_mode = mode;
                    self.save_settings();
                    self.sync_terminal();
                }
            }
        });
    }

    /// 이동 버튼 4개: 드라이브 열 폭을 균등하게 채운다.
    fn nav_buttons(&mut self, ui: &mut Ui, row: Rect) {
        let p = style::of(ui);
        let a = self.active;
        let pane = &self.panes[a];
        let (back, forward) = (pane.history.can_back(), pane.history.can_forward());
        let up = paths::parent(pane.path()).is_some();
        let width = (row.width() - 18.0) / 4.0;
        for (k, (glyph, tip, enabled, action)) in [
            (icon::BACK, loc::t("뒤로", "Back"), back, Action::Back(a)),
            (icon::FORWARD, loc::t("앞으로", "Forward"), forward, Action::Forward(a)),
            (icon::UP, loc::t("상위 폴더", "Parent folder"), up, Action::Up(a)),
            (icon::REFRESH, loc::t("새로 고침 - 폴더 크기와 드라이브 용량도 다시 계산", "Refresh - recalculates folder sizes and drive capacity too"), true, Action::Refresh(a)),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect::from_min_size(pos2(row.left() + k as f32 * (width + 6.0), row.top()), vec2(width, row.height()));
            let look = if enabled { Look::address(&p) } else { Look::control(&p) };
            if style::icon_button(ui, rect, "nav", glyph, 17.0, p.text, look, enabled, tip).clicked() {
                self.actions.push(action);
                if k == 3 {
                    self.refresh_drives();
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let p = style::of(ui);
        ui.painter().rect_filled(bar, CornerRadius::ZERO, p.status);
        ui.painter().hline(bar.x_range(), bar.top() + 0.5, Stroke::new(1.0, p.border));
        let size = style::font_size(ui);
        let y = bar.center().y;
        let font = egui::FontId::proportional(size);
        let small = egui::FontId::proportional(size - 1.0);
        style::icon_at(ui, pos2(bar.left() + 19.0, y), icon::SYNC, 13.0, p.secondary);
        let mode = Self::sync_name(self.settings.sync_mode);
        let summary = loc::ts(format!("경로 동기화: {mode}"), format!("Path sync: {mode}"));
        let mut right = bar.right() - 12.0;
        if let Some(u) = self.usage {
            let (used, total) = (explorer::format_size(u.memory_used), explorer::format_size(u.memory_total));
            for (label, value, shown) in [
                (loc::t("메모리", "Memory"), Some(u.memory), format!("{used} / {total} ({:.0}%)", u.memory)),
                ("GPU", u.gpu, u.gpu.map_or_else(|| "N/A".to_string(), |v| format!("{v:.0}%"))),
                ("CPU", Some(u.cpu), format!("{:.0}%", u.cpu)),
            ] {
                let width = style::text_width(ui, &shown, small.clone()).max(38.0);
                let rect = Rect::from_min_max(pos2(right - width, bar.top()), pos2(right, bar.bottom()));
                style::text(ui, rect, &shown, small.clone(), p.text, Align::Min);
                right -= width + 7.0;
                let color = if value.is_some_and(|v| v >= 85.0) { style::hex(0xE5484D) } else { p.accent_bar };
                let meter = Rect::from_min_size(pos2(right - 56.0, y - 2.5), vec2(56.0, 5.0));
                style::bar(ui, meter, value.unwrap_or(0.0) as f32 / 100.0, color);
                right -= 56.0 + 6.0;
                let width = style::text_width(ui, label, style::bold(size - 1.0));
                let rect = Rect::from_min_max(pos2(right - width, bar.top()), pos2(right, bar.bottom()));
                style::text(ui, rect.expand2(vec2(1.0, 0.0)), label, style::bold(size - 1.0), p.secondary, Align::Min);
                right -= width + 14.0;
            }
        }
        let rect = Rect::from_min_max(pos2(bar.left() + 32.0, bar.top()), pos2(right.max(bar.left() + 32.0), bar.bottom()));
        style::text(ui, rect, &summary, font, p.secondary, Align::Min);
    }

    /// 탐색 영역 아래쪽에 겹쳐 보이는 알림.
    fn info_bar(&mut self, ctx: &egui::Context, explorer: Rect) {
        let Some((message, warning, until)) = self.info.clone() else { return };
        ctx.request_repaint_after(until.saturating_duration_since(std::time::Instant::now()));
        egui::Area::new(style::id("info_bar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(explorer.left() + 12.0, explorer.bottom() - 14.0))
            .show(ctx, |ui| {
                let dark = ui.visuals().dark_mode;
                let p = style::palette(dark);
                let (title, glyph, color) = if warning {
                    (loc::t("알림", "Notice"), icon::WARNING, style::hex(0xF7B500))
                } else {
                    (loc::t("완료", "Done"), icon::INFO, p.accent_bar)
                };
                let fill = match (dark, warning) {
                    (true, true) => style::hex(0x433519),
                    (false, true) => style::hex(0xFFF4CE),
                    (true, false) => style::hex(0x2D2D2D),
                    (false, false) => style::hex(0xF6F6F6),
                };
                egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.0, p.border)).corner_radius(2).inner_margin(12).show(ui, |ui| {
                    ui.set_width((explorer.width() - 50.0).max(200.0));
                    ui.horizontal(|ui| {
                        ui.label(style::icon_text(glyph, 15.0).color(color));
                        ui.label(RichText::new(title).font(style::bold(style::font_size(ui))));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(style::icon_text(icon::CLOSE, 10.0)).frame(false)).clicked() {
                                self.info = None;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(message).truncate());
                            });
                        });
                    });
                });
            });
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let keys_taken = self.modal_open() || ctx.memory(|m| m.focused().is_some()) || egui::Popup::is_any_open(&ctx);
        if !self.modal_open() {
            self.global_keys(&ctx);
        }
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let p = style::of(ui);
        let extra = style::font_size(ui) - 12.0;
        ui.painter().rect_filled(area, CornerRadius::ZERO, p.base);

        let title = Rect::from_min_size(area.min, vec2(area.width(), TITLE_HEIGHT));
        self.title_bar(ui, title);
        let favorites = Rect::from_min_size(title.left_bottom(), vec2(area.width(), FAVORITES_HEIGHT));
        self.favorites_bar(ui, favorites);
        let status = Rect::from_min_max(pos2(area.left(), area.bottom() - STATUS_HEIGHT - extra), area.max);

        // 탐색기와 터미널의 높이 비율(4분할은 따로 저장).
        let quad = self.settings.layout == ExplorerLayout::Quad;
        let ratio = if quad { self.settings.quad_explorer_ratio } else { self.settings.explorer_ratio };
        let body = Rect::from_min_max(favorites.left_bottom(), pos2(area.right(), status.top()));
        let collapsed = self.settings.terminal_collapsed;
        let splitter = if collapsed { 0.0 } else { SPLITTER };
        let explorer_height = if collapsed {
            body.height() - style::CARD_HEADER - extra - 18.0
        } else {
            let room = body.height() - splitter;
            (room * ratio.clamp(0.15, 0.85) as f32).min(room - 128.0).max(260.0).round()
        };
        let explorer = Rect::from_min_size(body.min, vec2(body.width(), explorer_height));
        let split = Rect::from_min_size(explorer.left_bottom(), vec2(body.width(), splitter));
        let terminal = Rect::from_min_max(split.left_bottom(), body.max);

        // 탐색기 띠: 위쪽 줄에 이동 버튼과 경로 탭, 아래에 드라이브 | 폴더 영역.
        let inner = Rect::from_min_max(explorer.min + vec2(12.0, 10.0), explorer.max - vec2(12.0, 10.0));
        let nav = Rect::from_min_size(inner.min, vec2(SIDEBAR_WIDTH, NAV_HEIGHT));
        self.nav_buttons(ui, nav);
        let side = Rect::from_min_max(pos2(inner.left(), nav.bottom() + 8.0), pos2(nav.right(), inner.bottom()));
        self.sidebar(ui, side);
        let panes = Rect::from_min_max(pos2(nav.right() + 6.0, inner.top()), inner.max);
        self.pane_area(ui, panes);

        if !collapsed {
            ui.painter().rect_filled(split, CornerRadius::ZERO, p.splitter);
            let handle = ui.interact(split.expand2(vec2(0.0, 1.0)), ui.scope_id().with("splitter"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeVertical);
            if handle.dragged() && let Some(pos) = handle.interact_pointer_pos() {
                let value = f64::from((pos.y - body.top()) / body.height()).clamp(0.15, 0.85);
                if quad {
                    self.settings.quad_explorer_ratio = value;
                } else {
                    self.settings.explorer_ratio = value;
                }
            }
        }
        ui.painter().rect_filled(terminal, CornerRadius::ZERO, p.terminal_band);
        let card = Rect::from_min_max(terminal.min + vec2(12.0, 8.0), terminal.max - vec2(12.0, 10.0));
        self.terminal_panel(ui, card);
        self.status_bar(ui, status);
        self.info_bar(&ctx, explorer);
        Self::window_resize(&ctx);

        // 아무 위젯도 초점을 갖지 않으면 키는 파일 목록의 것이다.
        // 입력칸·창이 이번 프레임의 Enter를 처리하며 초점을 놓거나 닫혔을 수 있어, 그리기 전 상태도 본다.
        if !keys_taken && !self.modal_open() && ctx.memory(|m| m.focused().is_none()) && !egui::Popup::is_any_open(&ctx) {
            self.list_keys();
        }
        self.drag_hint(&ctx);
        self.dialogs(&ctx);
    }
}

/// 배치 버튼의 24×16 그림.
fn layout_picture(ui: &Ui, origin: egui::Pos2, layout: ExplorerLayout, color: Color32) {
    let fill = |x: f32, y: f32, w: f32, h: f32, color: Color32| {
        ui.painter().rect_filled(Rect::from_min_size(origin.round() + vec2(x, y), vec2(w, h)), CornerRadius::ZERO, color);
    };
    match layout {
        ExplorerLayout::Quad => {
            for (x, y) in [(1.0, 1.0), (13.0, 1.0), (1.0, 9.0), (13.0, 9.0)] {
                fill(x, y, 10.0, 6.0, color);
            }
        }
        ExplorerLayout::Dual => {
            for (x, w) in [(1.0, 2.0), (4.0, 6.0), (14.0, 2.0), (17.0, 6.0)] {
                fill(x, 1.0, w, 14.0, color);
            }
            fill(11.0, 0.0, 2.0, 16.0, color.gamma_multiply(0.45));
        }
        ExplorerLayout::Single => {
            for (x, w) in [(1.0, 2.0), (4.0, 2.0), (7.0, 2.0), (10.0, 13.0)] {
                fill(x, 1.0, w, 14.0, color);
            }
        }
    }
}
