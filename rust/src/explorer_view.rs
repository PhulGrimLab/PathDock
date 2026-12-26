//! 탐색 영역 그리기: 드라이브, 폴더 영역(주소창, 상위 폴더 열, 파일 목록, 이미지 보기), 목록 단축키.
use crate::app::{Action, App};
use crate::images::{Preview, THUMBNAIL, VIEWER, VIEWER_MAX};
use crate::style::{self, icon};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Rect, Response, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use pathdock::explorer::{self, DriveKind, FileItem, SortKey};
use pathdock::settings::ExplorerLayout;
use pathdock::{loc, paths};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// 창 사이에서 끌고 있는 파일.
pub struct DragFiles(pub Vec<String>);

/// rect 안에만 그리는 하위 Ui.
pub fn in_rect(ui: &mut Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::top_down(Align::Min)), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        add(ui);
    });
}

const ROW_HEIGHT: f32 = 29.0;

impl App {
    /// 왼쪽 열: 드라이브 카드 묶음.
    pub fn sidebar(&mut self, ui: &mut Ui, rect: Rect) {
        let p = style::of(ui);
        let a = self.active;
        let size = style::font_size(ui);
        let card = style::card(ui, rect, icon::DRIVE, loc::t("드라이브", "Drives"), 0.0, p.drive_bg, p.drive_header);
        in_rect(ui, card.body.shrink2(vec2(5.0, 6.0)), "drive_list", |ui| {
            ScrollArea::vertical().id_salt("drives").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let current = paths::root_len(self.panes[a].path());
                let current = self.panes[a].path().get(..current).unwrap_or("").to_string();
                for drive in &self.drives {
                    let glyph = match drive.kind {
                        DriveKind::Network => icon::NETWORK,
                        DriveKind::Removable => icon::USB,
                        DriveKind::CdRom => icon::CD,
                        _ => icon::DRIVE,
                    };
                    let letter = drive.root.trim_end_matches('\\');
                    let title = if drive.label.is_empty() {
                        match drive.kind {
                            DriveKind::Network => format!("{letter} ({})", loc::t("네트워크 드라이브", "Network drive")),
                            DriveKind::Removable => format!("{letter} ({})", loc::t("이동식 디스크", "Removable disk")),
                            DriveKind::CdRom => format!("{letter} ({})", loc::t("CD/DVD 드라이브", "CD/DVD drive")),
                            _ => format!("{letter} ({})", loc::t("로컬 디스크", "Local Disk")),
                        }
                    } else {
                        format!("{letter} ({})", drive.label)
                    };
                    let detail = if drive.total == 0 {
                        loc::t("준비되지 않음", "Not ready").to_string()
                    } else {
                        let used = explorer::format_size(drive.total.saturating_sub(drive.free));
                        let total = explorer::format_size(drive.total);
                        let percent = drive.used_ratio() * 100.0;
                        loc::ts(format!("{used} 사용 / {total} ({percent:.0}%)"), format!("{used} of {total} used ({percent:.0}%)"))
                    };
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), size + 54.0), Sense::click());
                    let selected = drive.root.eq_ignore_ascii_case(&current);
                    let fill = if response.hovered() { p.control_hover } else { p.drive_card };
                    let stroke = if selected { Stroke::new(2.0, p.accent) } else { Stroke::new(1.0, p.border) };
                    ui.painter().rect(rect, CornerRadius::same(2), fill, stroke, StrokeKind::Inside);
                    let inner = rect.shrink2(vec2(11.0, 8.0));
                    style::icon_at(ui, pos2(inner.left() + 7.0, inner.top() + 9.0), glyph, 15.0, p.accent_text);
                    let line = Rect::from_min_size(pos2(inner.left() + 22.0, inner.top()), vec2(inner.width() - 22.0, 18.0));
                    style::text(ui, line, &title, style::bold(size), p.text, Align::Min);
                    let color = if drive.used_ratio() >= 0.9 { style::hex(0xE5484D) } else { p.accent_bar };
                    let meter = Rect::from_min_size(pos2(inner.left(), inner.top() + 24.0), vec2(inner.width(), 4.0));
                    style::bar(ui, meter, drive.used_ratio() as f32, color);
                    let line = Rect::from_min_size(pos2(inner.left(), meter.bottom() + 4.0), vec2(inner.width(), 16.0));
                    style::text(ui, line, &detail, egui::FontId::proportional(size - 1.0), p.secondary, Align::Min);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
                    if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(detail).clicked() {
                        self.actions.push(Action::Navigate(a, drive.root.clone()));
                    }
                }
            });
        });
    }

    /// 폴더 영역 배치: 경로 탭(주소창)과 카드. 한 경로 / 2묶음 / 4분할.
    pub fn pane_area(&mut self, ui: &mut Ui, area: Rect) {
        let p = style::of(ui);
        let visible = self.visible_panes();
        let columns = if visible.len() > 1 { 2 } else { 1 };
        let rows = if visible.len() > 2 { 2 } else { 1 };
        // 2묶음은 8, 4분할은 16(가운데에 가는 선).
        let gap = if rows > 1 { 16.0 } else { 8.0 };
        let tab = 38.0;
        let width = ((area.width() - gap * (columns - 1) as f32) / columns as f32).floor();
        let top = area.top() + tab + 8.0;
        let height = ((area.bottom() - top - (rows - 1) as f32 * (gap + tab + 8.0)) / rows as f32).floor();
        for (slot, pane) in visible.iter().copied().enumerate() {
            let (column, row) = (slot % columns, slot / columns);
            let x = area.left() + column as f32 * (width + gap);
            let y = area.top() + row as f32 * (tab + 8.0 + height + gap);
            let address = Rect::from_min_size(pos2(x, y), vec2(width, tab));
            let card = Rect::from_min_size(pos2(x, y + tab + 8.0), vec2(width, height));
            self.address_bar(ui, pane, address);
            self.pane_ui(ui, pane, card);
            if ui.rect_contains_pointer(card.union(address).expand(4.0)) && ui.input(|i| i.pointer.any_pressed()) {
                self.actions.push(Action::Activate(pane));
            }
            if visible.len() > 1 && pane == self.active {
                ui.painter().rect_stroke(card.expand(4.0), CornerRadius::same(4), Stroke::new(3.0, p.active_border), StrokeKind::Inside);
            }
        }
        if rows > 1 {
            ui.painter().vline(area.left() + width + gap / 2.0, area.y_range(), Stroke::new(1.0, p.border));
            ui.painter().hline(area.x_range(), top + height + gap / 2.0, Stroke::new(1.0, p.border));
        }
    }

    fn address_bar(&mut self, ui: &mut Ui, i: usize, rect: Rect) {
        let p = style::of(ui);
        let size = style::font_size(ui) + 2.0;
        let id = ui.scope_id().with(("address", i));
        let focused = ui.memory(|m| m.has_focus(id));
        let border = if focused { p.accent } else { p.address_border };
        ui.painter().rect(rect, CornerRadius::same(2), p.address_bg, Stroke::new(1.0, border), StrokeKind::Inside);
        style::icon_at(ui, pos2(rect.left() + 19.0, rect.center().y), icon::FOLDER_OPEN, 15.0, p.accent_text);

        let copy = Rect::from_min_size(pos2(rect.right() - 54.0, rect.top() + 8.0), vec2(50.0, rect.height() - 19.0));
        let pane = &self.panes[i];
        let copied = pane.copied_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        if copied {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let glyph = if copied { icon::CHECK } else { icon::COPY };
        let look = style::Look::filled(style::hex(0xC2410C), style::hex(0xE0561A));
        let tip = loc::t("현재 경로 복사", "Copy current path");
        if style::icon_button(ui, copy, "copy_path", glyph, 12.0, Color32::WHITE, look, true, tip).clicked() {
            let path = self.panes[i].path().to_string();
            self.panes[i].copied_at = Some(Instant::now());
            self.actions.push(Action::CopyText(path));
        }
        let pane = &mut self.panes[i];
        if pane.loading {
            let spinner = Rect::from_center_size(pos2(copy.left() - 14.0, rect.center().y), vec2(14.0, 14.0));
            ui.put(spinner, egui::Spinner::new().size(14.0));
        }
        let edit = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top() + 3.0), pos2(copy.left() - 26.0, rect.bottom() - 3.0));
        let response = ui.put(
            edit,
            egui::TextEdit::singleline(&mut pane.path_text)
                .id(id)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::proportional(size))
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin::ZERO)
                .desired_width(edit.width()),
        );
        if response.lost_focus() {
            if ui.input(|x| x.key_pressed(Key::Enter)) {
                self.actions.push(Action::Navigate(i, pane.path_text.trim().to_string()));
            } else {
                pane.path_text = pane.path().to_string();
            }
        }
    }

    fn pane_ui(&mut self, ui: &mut Ui, i: usize, mut area: Rect) {
        let depth = self.panes[i].ancestors.len();
        if depth > 0 && self.settings.layout != ExplorerLayout::Quad {
            let (width, gap): (f32, f32) = if depth == 1 { (140.0, 6.0) } else { (169.0, 7.0) };
            let width = width.min((area.width() - 300.0).max(0.0) / depth as f32);
            if width > 60.0 {
                for level in 0..depth {
                    let rect = Rect::from_min_size(area.min, vec2(width, area.height()));
                    self.ancestor_column(ui, i, level, rect);
                    area.min.x += width + gap;
                }
            }
        }
        self.file_panel(ui, i, area);
    }

    fn ancestor_column(&mut self, ui: &mut Ui, i: usize, level: usize, rect: Rect) {
        if level >= self.panes[i].ancestors.len() {
            return;
        }
        // 그리는 동안 self를 함께 쓰므로 목록을 잠시 꺼낸다.
        let ancestors = std::mem::take(&mut self.panes[i].ancestors);
        let column = &ancestors[level];
        let p = style::of(ui);
        let size = style::font_size(ui);
        let hidden_above = level == 0 && paths::parent(&column.path).is_some();
        let leaf = paths::leaf(column.path.trim_end_matches('\\'));
        let title = if leaf.is_empty() { column.path.clone() } else { leaf.to_string() };
        let title = if hidden_above { format!("…\\{title}") } else { title };
        let room = if hidden_above { 26.0 } else { 0.0 };
        let card = style::card(ui, rect, icon::FOLDER_OPEN, &title, room, p.card, p.card_header);
        ui.interact(card.header, ui.scope_id().with(("ancestor_title", i, level)), Sense::hover()).on_hover_text(&column.path);
        if hidden_above {
            let button = Rect::from_min_size(pos2(card.header.right() - 20.0, card.header.center().y - 10.0), vec2(26.0, 20.0));
            let tip = loc::t("가려진 위쪽 폴더로 올라가기", "Go up to the hidden parent folder");
            if style::icon_button(ui, button, "ancestor_up", icon::UP, 12.0, p.text, style::Look::flat(&p), true, tip).clicked() {
                self.actions.push(Action::Navigate(i, paths::parent(&column.path).unwrap_or_default()));
            }
        }
        in_rect(ui, card.body.shrink2(vec2(5.0, 6.0)), ("ancestor", i, level), |ui| {
            if column.dirs.is_empty() {
                ui.label(RichText::new(loc::t("하위 폴더 없음", "No subfolders")).weak());
                return;
            }
            ScrollArea::vertical().id_salt(("ancestor_scroll", &column.path)).auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for dir in &column.dirs {
                    let current = dir.name.eq_ignore_ascii_case(&column.child);
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), size + 16.0), Sense::click());
                    if current || response.hovered() {
                        let fill = if current { p.selection } else { p.hover };
                        ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
                    }
                    if current {
                        let marker = Rect::from_center_size(pos2(rect.left() + 5.0, rect.center().y), vec2(3.0, 14.0));
                        ui.painter().rect_filled(marker, CornerRadius::same(1), p.accent);
                    }
                    let (glyph, color) = style::category_icon(explorer::FileCategory::Folder);
                    style::icon_at(ui, pos2(rect.left() + 22.0, rect.center().y), glyph, 13.0, color);
                    style::text(ui, rect.with_min_x(rect.left() + 36.0), &dir.name, egui::FontId::proportional(size), p.text, Align::Min);
                    if response.clicked() {
                        self.actions.push(Action::Navigate(i, dir.full_path.clone()));
                    }
                    self.drop_target(ui, &response, i, &dir.full_path);
                }
            });
        });
        self.panes[i].ancestors = ancestors;
    }

    /// 폴더 위에 놓기.
    fn drop_target(&mut self, ui: &Ui, response: &Response, pane: usize, folder: &str) {
        if response.dnd_hover_payload::<DragFiles>().is_some() {
            ui.painter().rect_stroke(
                response.rect,
                CornerRadius::same(2),
                Stroke::new(1.5, ui.visuals().selection.stroke.color),
                StrokeKind::Inside,
            );
        }
        if let Some(files) = response.dnd_release_payload::<DragFiles>() {
            let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
            self.actions.push(Action::Drop { pane, sources: files.0.clone(), dest: folder.to_string(), ctrl, shift });
        }
    }

    fn file_panel(&mut self, ui: &mut Ui, i: usize, rect: Rect) {
        let p = style::of(ui);
        let path = self.panes[i].path();
        let leaf = paths::leaf(path.trim_end_matches('\\'));
        let title = if leaf.is_empty() { path } else { leaf }.to_string();
        // 머리글 오른쪽: 이미지 보기 | 간격 16 | 위로 4 새로 고침 4 검색.
        let search_width = (rect.width() - 280.0).clamp(90.0, 170.0);
        let room = 44.0 * 3.0 + 16.0 + 8.0 + search_width;
        let card = style::card(ui, rect, icon::FOLDER, &title, room, p.card, p.card_header);
        self.file_header(ui, i, card.header, search_width);

        let footer = style::font_size(ui) + 17.0;
        let extra = if self.transfer.as_ref().is_some_and(|t| t.pane == i && t.started.elapsed() >= Duration::from_millis(300)) { 34.0 } else { 0.0 };
        let split = (card.body.bottom() - footer - extra).max(card.body.top());
        let body = Rect::from_min_max(card.body.min, pos2(card.body.right(), split)).shrink2(vec2(4.0, 3.0));
        in_rect(ui, body, ("body", i), |ui| {
            if self.panes[i].image_mode {
                self.image_view(ui, i);
            } else {
                self.file_table(ui, i);
            }
        });
        ui.painter().hline(card.body.x_range(), split + 0.5, Stroke::new(1.0, p.divider));
        let foot = Rect::from_min_max(pos2(card.body.left() + 12.0, split + 1.0), pos2(card.body.right() - 12.0, card.body.bottom()));
        self.file_footer(ui, i, foot);
    }

    fn file_header(&mut self, ui: &mut Ui, i: usize, header: Rect, search_width: f32) {
        let p = style::of(ui);
        let y = header.center().y - 13.0;
        let search = Rect::from_min_size(pos2(header.right() + 6.0 - search_width, y), vec2(search_width, 26.0));
        let refresh = Rect::from_min_size(pos2(search.left() - 48.0, y), vec2(44.0, 26.0));
        let up = Rect::from_min_size(pos2(refresh.left() - 48.0, y), vec2(44.0, 26.0));
        let image = Rect::from_min_size(pos2(up.left() - 60.0, y), vec2(44.0, 26.0));

        let image_on = self.panes[i].image_mode;
        let look = if image_on { style::Look::filled(p.accent_bar, p.accent_bar) } else { style::Look::control(&p) };
        let color = if image_on && ui.visuals().dark_mode { Color32::BLACK } else if image_on { Color32::WHITE } else { p.text };
        let tip = loc::t("이미지 보기 모드 - 이 폴더의 이미지를 썸네일 목록과 큰 그림으로 보기", "Image view - show this folder's images as thumbnails with a large preview");
        if style::icon_button(ui, image, "image_mode", icon::PICTURE, 13.0, color, look, true, tip).clicked() {
            self.panes[i].image_mode = !image_on;
        }
        let can_up = paths::parent(self.panes[i].path()).is_some();
        let look = if can_up { style::Look::address(&p) } else { style::Look::control(&p) };
        if style::icon_button(ui, up, "list_up", icon::UP, 13.0, p.text, look, can_up, loc::t("상위 폴더", "Parent folder")).clicked() {
            self.actions.push(Action::Up(i));
        }
        let look = style::Look::filled(style::hex(0x2E7D32), style::hex(0x3E9B44));
        let tip = loc::t("새로 고침 (F5) - 폴더 크기도 다시 계산", "Refresh (F5) - recalculates folder sizes too");
        if style::icon_button(ui, refresh, "list_refresh", icon::REFRESH, 13.0, Color32::WHITE, look, true, tip).clicked() {
            self.actions.push(Action::Refresh(i));
        }

        let id = ui.scope_id().with(("filter", i));
        let focused = ui.memory(|m| m.has_focus(id));
        ui.painter().rect(search, CornerRadius::same(2), p.control_hover, Stroke::new(1.0, p.control_border), StrokeKind::Inside);
        let line = if focused { p.accent_bar } else { p.tertiary };
        ui.painter().hline(search.x_range(), search.bottom() - 1.0, Stroke::new(if focused { 2.0 } else { 1.0 }, line));
        style::icon_at(ui, pos2(search.left() + 14.0, search.center().y), icon::SEARCH, 12.0, p.secondary);
        let edit = Rect::from_min_max(pos2(search.left() + 27.0, search.top() + 2.0), pos2(search.right() - 4.0, search.bottom() - 3.0));
        let pane = &mut self.panes[i];
        let response = ui.put(
            edit,
            egui::TextEdit::singleline(&mut pane.filter)
                .id(id)
                .frame(egui::Frame::NONE)
                .hint_text(RichText::new(loc::t("이름 검색 (Ctrl+F)", "Search names (Ctrl+F)")).color(p.tertiary))
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin::ZERO)
                .desired_width(edit.width()),
        );
        if std::mem::take(&mut pane.focus_filter) {
            response.request_focus();
        }
        if response.changed() {
            pane.refresh_view();
        }
        if response.lost_focus() && ui.input(|x| x.key_pressed(Key::Escape)) {
            pane.filter.clear();
            pane.refresh_view();
        }
    }

    fn file_footer(&mut self, ui: &mut Ui, i: usize, rect: Rect) {
        let p = style::of(ui);
        let size = style::font_size(ui);
        let line = Rect::from_min_size(rect.min, vec2(rect.width(), (size + 16.0).min(rect.height())));
        let summary = self.panes[i].summary();
        style::text(ui, line, &summary, egui::FontId::proportional(size), p.secondary, Align::Min);
        let response = ui.interact(line, ui.scope_id().with(("summary", i)), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &summary));
        response.on_hover_text(summary);

        // 짧게 끝나는 작업에는 진행 막대를 띄우지 않는다.
        let Some(t) = self.transfer.as_ref().filter(|t| t.pane == i) else { return };
        if t.started.elapsed() < Duration::from_millis(300) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        let (done, total) = (t.done.load(Ordering::Relaxed), t.total.load(Ordering::Relaxed));
        let ratio = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
        let label = if t.moving { loc::t("이동 중...", "Moving...") } else { loc::t("복사 중...", "Copying...") };
        let text = format!("{label} {} / {} ({:.0}%)", explorer::format_size(done), explorer::format_size(total), ratio * 100.0);
        let cancel = Rect::from_min_size(pos2(rect.right() - 60.0, line.bottom() + 2.0), vec2(60.0, 24.0));
        let area = Rect::from_min_max(pos2(rect.left(), line.bottom()), pos2(cancel.left() - 10.0, line.bottom() + 20.0));
        style::text(ui, area, &text, egui::FontId::proportional(size), p.text, Align::Min);
        style::bar(ui, Rect::from_min_size(area.left_bottom() + vec2(0.0, 2.0), vec2(area.width(), 6.0)), ratio, p.accent_bar);
        let label = loc::t("취소", "Cancel");
        let response = style::button(ui, cancel, ("cancel_transfer", i), style::Look::control(&p), true, label);
        style::text(ui, cancel, label, egui::FontId::proportional(size), p.text, Align::Center);
        if response.clicked() {
            self.actions.push(Action::CancelTransfer);
        }
    }

    fn file_menu(&mut self, ui: &mut Ui, i: usize) {
        let pane = &self.panes[i];
        let selected: Vec<(String, bool)> = pane.selected_items().iter().map(|x| (x.full_path.clone(), x.is_dir)).collect();
        let any = !selected.is_empty();
        let one = (selected.len() == 1).then(|| selected[0].clone());
        let folder = pane.path().to_string();
        let mut hidden = self.settings.show_hidden_files;
        let item = |ui: &mut Ui, enabled: bool, label: &str| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(label)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if item(ui, any, loc::t("복사 (Ctrl+C)", "Copy (Ctrl+C)")) {
            self.actions.push(Action::CopyFiles(i, false));
        }
        if item(ui, any, loc::t("잘라내기 (Ctrl+X)", "Cut (Ctrl+X)")) {
            self.actions.push(Action::CopyFiles(i, true));
        }
        if item(ui, true, loc::t("붙여넣기 (Ctrl+V)", "Paste (Ctrl+V)")) {
            self.actions.push(Action::Paste(i));
        }
        ui.separator();
        if item(ui, one.is_some(), loc::t("이름 변경 (F2)", "Rename (F2)")) {
            self.actions.push(Action::Rename(i));
        }
        if item(ui, any, loc::t("삭제 - 휴지통 (Delete)", "Delete - Recycle Bin (Delete)")) {
            self.actions.push(Action::Delete(i));
        }
        if item(ui, true, loc::t("새 폴더 (Ctrl+Shift+N)", "New folder (Ctrl+Shift+N)")) {
            self.actions.push(Action::NewFolder(i));
        }
        if ui.checkbox(&mut hidden, loc::t("숨김 파일 표시 (Ctrl+H)", "Show hidden files (Ctrl+H)")).changed() {
            self.actions.push(Action::ToggleHidden);
            ui.close();
        }
        ui.separator();
        let item = |ui: &mut Ui, enabled: bool, label: &str| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(label)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if item(ui, one.is_some(), loc::t("열기 (Enter)", "Open (Enter)")) && let Some((p, d)) = one.clone() {
            self.actions.push(Action::Open(i, p, d));
        }
        if item(ui, one.as_ref().is_some_and(|o| !o.1), loc::t("연결 프로그램 선택...", "Open with...")) && let Some((p, _)) = one.clone() {
            self.actions.push(Action::OpenWith(p));
        }
        if item(ui, one.is_some(), loc::t("탐색기에서 보기", "Show in File Explorer")) && let Some((p, _)) = one.clone() {
            self.actions.push(Action::ShowInExplorer(p));
        }
        if item(ui, true, loc::t("경로 복사 (Ctrl+Shift+C)", "Copy path (Ctrl+Shift+C)")) {
            self.actions.push(Action::CopyPath(i));
        }
        if item(ui, any, loc::t("터미널에 경로 입력 (Ctrl+Shift+V)", "Type path into terminal (Ctrl+Shift+V)")) {
            self.actions.push(Action::SendToTerminal(i));
        }
        if item(ui, true, loc::t("속성 (Alt+Enter)", "Properties (Alt+Enter)")) {
            self.actions.push(Action::Properties(one.map_or(folder, |o| o.0)));
        }
    }

    fn file_table(&mut self, ui: &mut Ui, i: usize) {
        let p = style::of(ui);
        let size = style::font_size(ui);
        let scale = size / 12.0;
        let fixed = [128.0 * scale, 88.0 * scale, 150.0 * scale];
        let name_width = (ui.available_width() - fixed.iter().sum::<f32>() - 4.0).max(110.0 * scale);
        let widths = [name_width, fixed[0], fixed[1], fixed[2]];
        let total: f32 = widths.iter().sum();
        let row_height = ROW_HEIGHT + size - 12.0;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ScrollArea::horizontal().id_salt(("table_h", i)).auto_shrink(false).show(ui, |ui| {
            ui.set_min_width(total);
            // 머리글(누르면 정렬).
            let headers = [
                (loc::t("이름", "Name"), Some(SortKey::Name)),
                (loc::t("수정한 날짜", "Date modified"), Some(SortKey::Modified)),
                (loc::t("크기", "Size"), Some(SortKey::Size)),
                (loc::t("하위 항목", "Contents"), None),
            ];
            ui.horizontal(|ui| {
                for (width, (label, key)) in widths.iter().zip(headers) {
                    let sense = if key.is_some() { Sense::click() } else { Sense::hover() };
                    let (rect, response) = ui.allocate_exact_size(vec2(*width, row_height), sense);
                    if response.hovered() && key.is_some() {
                        ui.painter().rect_filled(rect, CornerRadius::same(2), p.hover);
                    }
                    let pane = &mut self.panes[i];
                    let mark = match (pane.sort, key) {
                        (Some((k, asc)), Some(key)) if k == key => if asc { " ▲" } else { " ▼" },
                        // 기본 순서(폴더 먼저, 이름 오름차순).
                        (None, Some(SortKey::Name)) => " ▲",
                        _ => "",
                    };
                    style::text(ui, rect.shrink2(vec2(8.0, 0.0)), &format!("{label}{mark}"), style::bold(size), p.text, Align::Min);
                    if let Some(key) = key.filter(|_| response.clicked()) {
                        let ascending = match pane.sort {
                            Some((k, asc)) if k == key => !asc,
                            None => key != SortKey::Name,
                            _ => true,
                        };
                        pane.sort = Some((key, ascending));
                        pane.refresh_view();
                    }
                }
            });
            let count = self.panes[i].view.len();
            let mut area = ScrollArea::vertical().id_salt(("table_v", i, self.panes[i].path().to_string())).auto_shrink(false);
            if std::mem::take(&mut self.panes[i].scroll_to_cursor) {
                let visible = ui.available_height();
                let top = self.panes[i].cursor as f32 * row_height;
                let previous: f32 = ui.data(|d| d.get_temp(egui::Id::unique(("scroll", i)))).unwrap_or(0.0);
                let offset = if top < previous {
                    top
                } else if top + row_height > previous + visible {
                    top + row_height - visible
                } else {
                    previous
                };
                area = area.vertical_scroll_offset(offset.max(0.0));
            }
            let output = area.show_rows(ui, row_height, count, |ui, range| {
                for v in range {
                    self.file_row(ui, i, v, &widths, row_height);
                }
                // 남는 빈 곳: 선택 해제, 메뉴.
                let rest = ui.available_size().max(vec2(0.0, row_height));
                let (_, response) = ui.allocate_exact_size(rest, Sense::click());
                if response.clicked() {
                    self.panes[i].selected.clear();
                    ui.memory_mut(|m| m.stop_text_input());
                }
                response.context_menu(|ui| self.file_menu(ui, i));
            });
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(("scroll", i)), output.state.clamped_offset().y));
            // 목록의 빈 곳에 놓으면 현재 폴더로.
            let rect = output.inner_rect;
            if ui.rect_contains_pointer(rect)
                && ui.input(|x| x.pointer.any_released())
                && let Some(files) = egui::DragAndDrop::take_payload::<DragFiles>(ui.ctx())
            {
                let (ctrl, shift) = ui.input(|x| (x.modifiers.ctrl, x.modifiers.shift));
                let dest = self.panes[i].path().to_string();
                self.actions.push(Action::Drop { pane: i, sources: files.0.clone(), dest, ctrl, shift });
            }
        });
    }

    fn file_row(&mut self, ui: &mut Ui, i: usize, v: usize, widths: &[f32; 4], height: f32) {
        let pane = &self.panes[i];
        let Some(row) = pane.row_at(v) else { return };
        let item = row.item.clone();
        let texts = [explorer::format_time(item.modified), row.size_text(), row.count_text()];
        let selected = pane.selected.contains(&item.name);
        let total: f32 = widths.iter().sum();
        let (rect, response) = ui.allocate_exact_size(vec2(total.max(ui.available_width()), height), Sense::click_and_drag());
        let p = style::of(ui);
        let size = style::font_size(ui);
        if selected || response.hovered() {
            let fill = if selected { p.selection } else { p.hover };
            ui.painter().rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(2), fill);
        }
        if selected {
            let marker = Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 14.0));
            ui.painter().rect_filled(marker, CornerRadius::same(1), p.accent);
        }
        let opacity = if item.hidden { 0.55 } else { 1.0 };
        let text_color = p.text.gamma_multiply(opacity);
        let (glyph, color) = style::category_icon(explorer::categorize(&item.name, item.is_dir));
        style::icon_at(ui, pos2(rect.left() + 15.0, rect.center().y), glyph, size + 2.0, color.gamma_multiply(opacity));
        let font = egui::FontId::proportional(size);
        let name_rect = Rect::from_min_size(rect.min, vec2(widths[0], height));
        style::text(ui, name_rect.with_min_x(rect.left() + 31.0), &item.name, font.clone(), text_color, Align::Min);
        let mut x = name_rect.right();
        for (k, text) in texts.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[k + 1], height));
            style::text(ui, cell.shrink2(vec2(8.0, 0.0)), text, font.clone(), text_color, Align::Min);
            x = cell.right();
        }

        // 화면 읽기 도구(와 자동 테스트)가 줄을 이름으로 찾을 수 있게 한다.
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &item.name));
        let (ctrl, shift) = ui.input(|x| (x.modifiers.ctrl, x.modifiers.shift));
        if response.double_clicked() {
            self.actions.push(Action::Open(i, item.full_path.clone(), item.is_dir));
        } else if response.clicked() {
            self.panes[i].click(v, ctrl, shift);
        }
        if (response.secondary_clicked() || response.drag_started()) && !selected {
            self.panes[i].select_only(v);
        }
        if response.clicked() || response.secondary_clicked() {
            ui.memory_mut(|m| m.stop_text_input());
        }
        if response.drag_started() {
            response.dnd_set_drag_payload(DragFiles(self.panes[i].selected_paths()));
        }
        if item.is_dir {
            self.drop_target(ui, &response, i, &item.full_path);
        }
        response.context_menu(|ui| self.file_menu(ui, i));
        let over_name = response.hover_pos().is_some_and(|p| p.x < name_rect.right());
        if over_name && !response.dragged() && (explorer::is_image(&item.name) || explorer::is_pdf(&item.name) || explorer::is_text(&item.name)) && !item.is_dir {
            response.on_hover_ui_at_pointer(|ui| self.preview_tooltip(ui, &item));
        }
    }

    fn preview_tooltip(&mut self, ui: &mut Ui, item: &FileItem) {
        let text = explorer::is_text(&item.name);
        let preview = if text { self.previews.text(item, ui.ctx()) } else { self.previews.picture(item, THUMBNAIL, ui.ctx()) };
        match preview {
            Preview::Loading => {
                ui.spinner();
            }
            Preview::Picture(p) => {
                let size = p.texture.resolution_vec2();
                let scale = (240.0 / size.x).min(240.0 / size.y).min(1.0);
                ui.image((p.texture.id(), size * scale));
                ui.label(RichText::new(p.info()).weak());
            }
            Preview::Text(t) => {
                ui.set_max_width(480.0);
                ui.add(egui::Label::new(RichText::new(&t.text).monospace()).extend());
                let size = explorer::format_size(t.file_bytes);
                let shown = explorer::TEXT_PREVIEW_LINES;
                let info = match t.total_lines {
                    Some(0) => loc::t("빈 파일", "Empty file").to_string(),
                    Some(n) if n > shown => loc::ts(format!("{n}줄 중 앞 {shown}줄"), format!("First {shown} of {n} lines")),
                    Some(n) => loc::ts(format!("{n}줄"), loc::plural(n as u64, "line", "lines")),
                    None => loc::ts(format!("앞 {shown}줄 · {size}"), format!("First {shown} lines · {size}")),
                };
                ui.label(RichText::new(info).weak());
            }
            Preview::Failed => {
                ui.label(RichText::new(loc::t("미리보기를 표시할 수 없습니다", "No preview available")).weak());
            }
        }
    }

    fn image_view(&mut self, ui: &mut Ui, i: usize) {
        let images = self.panes[i].image_items();
        if images.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(loc::t("이 폴더에는 이미지가 없습니다", "There are no images in this folder")).weak());
            });
            return;
        }
        let index = self.panes[i].image_selected.min(images.len() - 1);
        self.panes[i].image_selected = index;
        let area = ui.available_rect_before_wrap();
        let list_width = (area.width() * 0.3).min(170.0);
        let list = Rect::from_min_size(area.min, vec2(list_width, area.height()));
        in_rect(ui, list, ("thumbs", i), |ui| {
            let p = style::of(ui);
            let size = style::font_size(ui);
            let height = 92.0 + size;
            let mut scroll = ScrollArea::vertical().id_salt(("thumb_scroll", i)).auto_shrink(false);
            if std::mem::take(&mut self.panes[i].scroll_to_cursor) {
                let step = height + ui.spacing().item_spacing.y;
                scroll = scroll.vertical_scroll_offset((index as f32 * step - ui.available_height() / 2.0).max(0.0));
            }
            scroll.show_rows(ui, height, images.len(), |ui, range| {
                for k in range {
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                    if k == index {
                        ui.painter().rect(rect, CornerRadius::same(2), p.selection, Stroke::new(1.0, p.border), StrokeKind::Inside);
                    } else if response.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(2), p.hover);
                    }
                    let frame = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(rect.width() - 8.0, 80.0));
                    ui.painter().rect_filled(frame, CornerRadius::same(4), p.control_hover);
                    if let Preview::Picture(picture) = self.previews.picture(&images[k], THUMBNAIL, ui.ctx()) {
                        let shown = picture.texture.resolution_vec2();
                        let scale = (frame.width() / shown.x).min(frame.height() / shown.y).min(1.0);
                        let target = Rect::from_center_size(frame.center(), shown * scale);
                        ui.painter().image(picture.texture.id(), target, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    let label = Rect::from_min_max(pos2(frame.left(), frame.bottom() + 3.0), pos2(frame.right(), rect.bottom() - 2.0));
                    style::text(ui, label, &images[k].name, egui::FontId::proportional(size), p.text, Align::Center);
                    if response.on_hover_text(&images[k].name).clicked() {
                        self.panes[i].image_selected = k;
                        self.panes[i].image_view = Default::default();
                        self.panes[i].selected = [images[k].name.clone()].into();
                    }
                }
            });
        });
        let viewer = Rect::from_min_max(pos2(list.right() + 8.0, area.top()), area.max);
        in_rect(ui, viewer, ("viewer", i), |ui| self.zoom_viewer(ui, i, &images, index));
    }

    fn zoom_viewer(&mut self, ui: &mut Ui, i: usize, images: &[FileItem], index: usize) {
        let item = &images[index];
        let area = ui.available_rect_before_wrap();
        let line = ui.text_style_height(&egui::TextStyle::Body);
        // 슬라이더, 배율 버튼, 이름, 정보의 네 줄.
        let bottom = line * 2.0 + 58.0;
        let canvas = Rect::from_min_max(area.min, pos2(area.right(), (area.bottom() - bottom).max(area.top() + 20.0)));
        let preview = self.previews.picture(item, VIEWER, ui.ctx());
        let Preview::Picture(mut picture) = preview else {
            let text = if matches!(preview, Preview::Loading) {
                loc::t("불러오는 중…", "Loading…")
            } else {
                loc::t("이미지를 열 수 없습니다", "Cannot open the image")
            };
            ui.painter().text(canvas.center(), Align2::CENTER_CENTER, text, egui::TextStyle::Body.resolve(ui.style()), ui.visuals().weak_text_color());
            return;
        };
        let (iw, ih) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
        // 확대 비율은 원본 픽셀 대비 화면 물리 픽셀(100% = 1:1).
        let ppp = ui.ctx().pixels_per_point();
        let fit = (canvas.width() * ppp / iw).min(canvas.height() * ppp / ih).max(0.001);
        let (min_zoom, max_zoom) = (fit.min(1.0), fit.max(8.0));
        let mut view = self.panes[i].image_view;
        let mut zoom = view.zoom.unwrap_or(fit).clamp(min_zoom, max_zoom);
        let response = ui.interact(canvas, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let display = |z: f32| vec2(iw * z / ppp, ih * z / ppp);
        if response.hovered() {
            let (scroll, pointer) = ui.input_mut(|x| (std::mem::take(&mut x.smooth_scroll_delta.y), x.pointer.hover_pos()));
            if scroll != 0.0 && let Some(pointer) = pointer {
                // 마우스가 가리키는 지점을 고정한 채 확대/축소.
                let old = display(zoom);
                let origin = canvas.center() - vec2(view.center.0 * old.x, view.center.1 * old.y);
                let at = (pointer - origin) / old;
                zoom = (zoom * 1.0015f32.powf(scroll)).clamp(min_zoom, max_zoom);
                let new = display(zoom);
                let shift = pointer - canvas.center();
                view.center = (at.x - shift.x / new.x, at.y - shift.y / new.y);
                view.zoom = Some(zoom);
            }
        }
        if response.double_clicked() {
            view.zoom = if view.zoom.is_some() { None } else { Some(1.0) };
            zoom = view.zoom.unwrap_or(fit).clamp(min_zoom, max_zoom);
        }
        let size = display(zoom);
        if response.dragged() {
            let d = response.drag_delta();
            view.center = (view.center.0 - d.x / size.x, view.center.1 - d.y / size.y);
        }
        let limit = |c: f32, shown: f32, room: f32| if shown <= room { 0.5 } else { c.clamp(room / 2.0 / shown, 1.0 - room / 2.0 / shown) };
        view.center = (limit(view.center.0, size.x, canvas.width()), limit(view.center.1, size.y, canvas.height()));
        // 화면에 필요한 해상도가 읽어 둔 것보다 크면 큰 것을 읽는다.
        let have = picture.texture.resolution()[0] as f32;
        if zoom * iw > have * 1.05 && (have as u32) < picture.width.min(VIEWER_MAX)
            && let Preview::Picture(large) = self.previews.picture(item, VIEWER_MAX, ui.ctx())
        {
            picture = large;
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let origin = canvas.center() - vec2(view.center.0 * size.x, view.center.1 * size.y);
        ui.painter_at(canvas).image(picture.texture.id(), Rect::from_min_size(origin, size), uv, Color32::WHITE);

        if size.x > canvas.width() + 1.0 || size.y > canvas.height() + 1.0 {
            let max = vec2(140.0f32.min(canvas.width() * 0.3), 100.0f32.min(canvas.height() * 0.3));
            let scale = (max.x / iw).min(max.y / ih);
            let map = Rect::from_min_size(canvas.right_bottom() - vec2(iw, ih) * scale - vec2(8.0, 8.0), vec2(iw, ih) * scale);
            let painter = ui.painter_at(canvas);
            painter.image(picture.texture.id(), map, uv, Color32::WHITE);
            painter.rect_stroke(map, CornerRadius::ZERO, Stroke::new(1.0, Color32::GRAY), StrokeKind::Outside);
            let shown = vec2((canvas.width() / size.x).min(1.0), (canvas.height() / size.y).min(1.0));
            let window = Rect::from_center_size(
                map.min + vec2(view.center.0 * map.width(), view.center.1 * map.height()),
                vec2(shown.x * map.width(), shown.y * map.height()),
            );
            painter.rect_stroke(window, CornerRadius::ZERO, Stroke::new(1.5, style::hex(0xFFC83D)), StrokeKind::Inside);
            let mini = ui.interact(map, ui.scope_id().with("minimap"), Sense::click_and_drag());
            if (mini.clicked() || mini.dragged()) && let Some(p) = mini.interact_pointer_pos() {
                view.center = ((p.x - map.left()) / map.width(), (p.y - map.top()) / map.height());
            }
        }

        let controls = Rect::from_min_max(pos2(area.left(), canvas.bottom() + 4.0), area.max);
        in_rect(ui, controls, ("zoom_controls", i), |ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
            ui.spacing_mut().interact_size.y = 20.0;
            ui.spacing_mut().button_padding = vec2(8.0, 1.0);
            ui.horizontal(|ui| {
                let mut value = zoom;
                let width = (ui.available_width() - 60.0).max(40.0);
                if style::slider(ui, &mut value, min_zoom..=max_zoom, width, true).changed() {
                    view.zoom = Some(value);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{:.0}%", zoom * 100.0)).font(style::bold(line - 4.0)));
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - 250.0) / 2.0).max(0.0));
                if ui.button(loc::t("맞춤", "Fit")).clicked() {
                    view = Default::default();
                }
                for percent in [50, 100, 200, 400] {
                    if ui.button(format!("{percent}%")).clicked() {
                        view.zoom = Some(percent as f32 / 100.0);
                    }
                }
            });
            ui.vertical_centered(|ui| {
                ui.add(egui::Label::new(RichText::new(&item.name).font(style::bold(style::font_size(ui)))).truncate());
                let info = format!("{} / {} · {}", index + 1, images.len(), picture.info());
                ui.label(RichText::new(info).weak());
            });
        });
        self.panes[i].image_view = view;
    }

    /// 파일 목록 단축키. 글자 입력칸이나 터미널에 초점이 없을 때만 부른다.
    pub fn list_keys(&mut self) {
        let i = self.active;
        let (events, modifiers) = self.ctx.input(|x| (x.events.clone(), x.modifiers));
        if modifiers.ctrl {
            self.ctrl_seen = Instant::now();
        }
        let page = 10isize;
        for event in events {
            match event {
                egui::Event::Copy => self.actions.push(Action::CopyFiles(i, false)),
                egui::Event::Cut => self.actions.push(Action::CopyFiles(i, true)),
                // 클립보드에 파일만 있으면 egui는 Ctrl+V를 알려 주지 않는다. 키를 뗄 때의 신호로 처리한다.
                egui::Event::Key { key: Key::V, pressed: false, modifiers, .. }
                    if !modifiers.shift && !modifiers.alt && (modifiers.ctrl || self.ctrl_seen.elapsed() < Duration::from_millis(500)) =>
                {
                    self.actions.push(Action::Paste(i));
                }
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let pane = &mut self.panes[i];
                    let cursor = pane.cursor as isize;
                    match key {
                        Key::F if m.ctrl => pane.focus_filter = true,
                        Key::C if m.ctrl && m.shift => self.actions.push(Action::CopyPath(i)),
                        Key::V if m.ctrl && m.shift => self.actions.push(Action::SendToTerminal(i)),
                        Key::N if m.ctrl && m.shift => self.actions.push(Action::NewFolder(i)),
                        Key::H if m.ctrl => self.actions.push(Action::ToggleHidden),
                        Key::A if m.ctrl => {
                            let names = pane.view.iter().map(|v| pane.rows[*v].item.name.clone()).collect();
                            pane.selected = names;
                        }
                        Key::Enter if m.alt => {
                            let target = pane.selected_paths().into_iter().next().unwrap_or_else(|| pane.path().to_string());
                            self.actions.push(Action::Properties(target));
                        }
                        Key::Enter => {
                            if let [item] = pane.selected_items().as_slice() {
                                self.actions.push(Action::Open(i, item.full_path.clone(), item.is_dir));
                            }
                        }
                        Key::Backspace => self.actions.push(Action::Up(i)),
                        Key::F2 => self.actions.push(Action::Rename(i)),
                        Key::F5 => self.actions.push(Action::Refresh(i)),
                        Key::Delete => self.actions.push(Action::Delete(i)),
                        Key::ArrowLeft if m.alt => self.actions.push(Action::Back(i)),
                        Key::ArrowRight if m.alt => self.actions.push(Action::Forward(i)),
                        Key::ArrowUp if m.alt => self.actions.push(Action::Up(i)),
                        Key::ArrowUp | Key::ArrowDown if pane.image_mode => {
                            let delta = if key == Key::ArrowUp { -1 } else { 1 };
                            let count = pane.image_items().len() as isize;
                            pane.image_selected = (pane.image_selected as isize + delta).clamp(0, (count - 1).max(0)) as usize;
                            pane.image_view = Default::default();
                            pane.scroll_to_cursor = true;
                        }
                        Key::ArrowUp => {
                            let to = if pane.selected.is_empty() { cursor } else { cursor - 1 };
                            pane.move_cursor(to, m.shift);
                        }
                        Key::ArrowDown => {
                            let to = if pane.selected.is_empty() { cursor } else { cursor + 1 };
                            pane.move_cursor(to, m.shift);
                        }
                        Key::PageUp => pane.move_cursor(cursor - page, m.shift),
                        Key::PageDown => pane.move_cursor(cursor + page, m.shift),
                        Key::Home => pane.move_cursor(0, m.shift),
                        Key::End => pane.move_cursor(isize::MAX, m.shift),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// 끌고 있는 동안 마우스 옆에 무엇을 할지 보여 준다.
    pub fn drag_hint(&self, ctx: &egui::Context) {
        let Some(files) = egui::DragAndDrop::payload::<DragFiles>(ctx) else { return };
        let Some(pointer) = ctx.pointer_hover_pos() else { return };
        ctx.set_cursor_icon(CursorIcon::Grabbing);
        let n = files.0.len();
        let effect = ctx.input(|i| {
            if i.modifiers.ctrl {
                loc::t("복사", "Copy")
            } else if i.modifiers.shift {
                loc::t("이동", "Move")
            } else {
                loc::t("이동/복사", "Move/Copy")
            }
        });
        egui::Area::new(egui::Id::unique("drag_hint"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pointer + vec2(14.0, 14.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let what = if n == 1 {
                        paths::leaf(&files.0[0]).to_string()
                    } else {
                        loc::ts(format!("{n}개 항목"), format!("{n} items"))
                    };
                    ui.label(format!("{effect}: {what}"));
                });
            });
    }
}
