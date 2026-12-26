//! 탐색 영역 그리기: 이동 버튼과 드라이브, 탐색 창(주소창, 상위 폴더 열, 파일 목록, 이미지 보기), 목록 단축키.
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

fn clipped_text(ui: &Ui, rect: Rect, text: &str, color: Color32, right: bool) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let x = if right { rect.right() - galley.size().x } else { rect.left() };
    ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
}

impl App {
    /// 왼쪽 열: 이동 버튼과 드라이브.
    pub fn sidebar(&mut self, ui: &mut Ui) {
        let a = self.active;
        let dark = ui.visuals().dark_mode;
        ui.horizontal(|ui| {
            let pane = &self.panes[a];
            let (back, forward) = (pane.history.can_back(), pane.history.can_forward());
            let up = paths::parent(pane.path()).is_some();
            if style::icon_button(ui, icon::BACK, loc::t("뒤로", "Back"), back).clicked() {
                self.actions.push(Action::Back(a));
            }
            if style::icon_button(ui, icon::FORWARD, loc::t("앞으로", "Forward"), forward).clicked() {
                self.actions.push(Action::Forward(a));
            }
            if style::icon_button(ui, icon::UP, loc::t("상위 폴더", "Up one level"), up).clicked() {
                self.actions.push(Action::Up(a));
            }
            if style::colored_button(ui, icon::REFRESH, "", style::hex(0x2E7D32))
                .on_hover_text(loc::t("새로 고침 (F5)", "Refresh (F5)"))
                .clicked()
            {
                self.actions.push(Action::Refresh(a));
            }
        });
        ui.add_space(6.0);
        let fill = style::palette(dark).drive_bg;
        egui::Frame::NONE.fill(fill).corner_radius(2).inner_margin(6).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ScrollArea::vertical().id_salt("drives").show(ui, |ui| {
                for drive in &self.drives {
                    let glyph = match drive.kind {
                        DriveKind::Network => icon::NETWORK,
                        DriveKind::Removable => icon::USB,
                        DriveKind::CdRom => icon::CD,
                        _ => icon::DRIVE,
                    };
                    let title = if drive.label.is_empty() {
                        drive.root.trim_end_matches('\\').to_string()
                    } else {
                        format!("{} ({})", drive.label, drive.root.trim_end_matches('\\'))
                    };
                    let card = ui
                        .scope_builder(UiBuilder::new().id_salt(&drive.root).sense(Sense::click()), |ui| {
                            ui.horizontal(|ui| {
                                ui.label(style::icon_text(glyph, 16.0));
                                ui.add(egui::Label::new(title).truncate());
                            });
                            let low = drive.used_ratio() >= 0.9;
                            let color = if low { style::hex(0xE5484D) } else { style::hex(0x3B9EF5) };
                            ui.add(egui::ProgressBar::new(drive.used_ratio() as f32).desired_height(6.0).fill(color));
                            let text = if drive.total == 0 {
                                loc::t("준비되지 않음", "Not ready").to_string()
                            } else {
                                let (free, total) = (explorer::format_size(drive.free), explorer::format_size(drive.total));
                                loc::ts(format!("{free} 남음 / {total}"), format!("{free} free of {total}"))
                            };
                            ui.label(RichText::new(text).weak().small());
                        })
                        .response;
                    if card.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.actions.push(Action::Navigate(a, drive.root.clone()));
                    }
                    ui.add_space(8.0);
                }
            });
        });
    }

    /// 탐색 창 배치: 1개 / 좌우 2개 / 2×2.
    pub fn pane_area(&mut self, ui: &mut Ui, area: Rect) {
        let gap = 8.0;
        let visible = self.visible_panes();
        let columns = if visible.len() > 1 { 2 } else { 1 };
        let rows = if visible.len() > 2 { 2 } else { 1 };
        let size = vec2(
            (area.width() - gap * (columns - 1) as f32) / columns as f32,
            (area.height() - gap * (rows - 1) as f32) / rows as f32,
        );
        for (slot, pane) in visible.iter().copied().enumerate() {
            let min = area.min + vec2((slot % columns) as f32 * (size.x + gap), (slot / columns) as f32 * (size.y + gap));
            let rect = Rect::from_min_size(min, size);
            let inner = rect.shrink(4.0);
            in_rect(ui, inner, ("pane", pane), |ui| self.pane_ui(ui, pane));
            if ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.any_pressed()) {
                self.actions.push(Action::Activate(pane));
            }
            if visible.len() > 1 && pane == self.active {
                let color = style::palette(ui.visuals().dark_mode).active_border;
                ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(2.0, color), StrokeKind::Inside);
            }
        }
    }

    fn address_bar(&mut self, ui: &mut Ui, i: usize) {
        let colors = style::palette(ui.visuals().dark_mode);
        let frame = egui::Frame::NONE
            .fill(colors.address_bg)
            .stroke(Stroke::new(1.0, colors.address_border))
            .corner_radius(2)
            .inner_margin(egui::Margin::symmetric(8, 4));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                let pane = &mut self.panes[i];
                let copied = pane.copied_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
                if copied {
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
                let glyph = if copied { icon::CHECK } else { icon::COPY };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if style::colored_button(ui, glyph, "", style::hex(0xC2410C))
                        .on_hover_text(loc::t("경로 복사", "Copy path"))
                        .clicked()
                    {
                        pane.copied_at = Some(Instant::now());
                        self.actions.push(Action::CopyText(pane.path().to_string()));
                    }
                    if pane.loading {
                        ui.add(egui::Spinner::new().size(14.0));
                    }
                    let edit = egui::TextEdit::singleline(&mut pane.path_text)
                        .id_salt(("address", i))
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY);
                    let response = ui.add(edit);
                    if response.lost_focus() {
                        if ui.input(|x| x.key_pressed(Key::Enter)) {
                            self.actions.push(Action::Navigate(i, pane.path_text.trim().to_string()));
                        } else {
                            pane.path_text = pane.path().to_string();
                        }
                    }
                });
            });
        });
    }

    fn pane_ui(&mut self, ui: &mut Ui, i: usize) {
        self.address_bar(ui, i);
        ui.add_space(4.0);
        let mut area = ui.available_rect_before_wrap();
        let depth = self.panes[i].ancestors.len();
        if depth > 0 && self.settings.layout != ExplorerLayout::Quad {
            let width: f32 = if depth == 1 { 170.0 } else { 140.0 };
            let width = width.min((area.width() - 260.0).max(0.0) / depth as f32);
            if width > 60.0 {
                for level in 0..depth {
                    let rect = Rect::from_min_size(area.min, vec2(width, area.height()));
                    in_rect(ui, rect, ("ancestor", i, level), |ui| self.ancestor_column(ui, i, level));
                    area.min.x += width + 6.0;
                }
            }
        }
        in_rect(ui, area, ("list", i), |ui| self.file_panel(ui, i));
    }

    fn ancestor_column(&mut self, ui: &mut Ui, i: usize, level: usize) {
        if level >= self.panes[i].ancestors.len() {
            return;
        }
        // 그리는 동안 self를 함께 쓰므로 목록을 잠시 꺼낸다.
        let ancestors = std::mem::take(&mut self.panes[i].ancestors);
        let column = &ancestors[level];
        let fill = style::palette(ui.visuals().dark_mode).card;
        egui::Frame::NONE.fill(fill).corner_radius(2).inner_margin(4).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let hidden_above = level == 0 && paths::parent(&column.path).is_some();
            let leaf = paths::leaf(column.path.trim_end_matches('\\'));
            let title = if leaf.is_empty() { column.path.clone() } else { leaf.to_string() };
            ui.horizontal(|ui| {
                if hidden_above && style::icon_button(ui, icon::UP, loc::t("상위 폴더", "Up one level"), true).clicked() {
                    self.actions.push(Action::Navigate(i, paths::parent(&column.path).unwrap_or_default()));
                }
                let title = if hidden_above { format!("…\\{title}") } else { title };
                ui.add(egui::Label::new(RichText::new(title).strong()).truncate()).on_hover_text(&column.path);
            });
            ui.separator();
            if column.dirs.is_empty() {
                ui.label(RichText::new(loc::t("하위 폴더 없음", "No subfolders")).weak());
                return;
            }
            ScrollArea::vertical().id_salt(("ancestor_scroll", &column.path)).auto_shrink(false).show(ui, |ui| {
                for dir in &column.dirs {
                    let current = dir.name.eq_ignore_ascii_case(&column.child);
                    let height = ui.spacing().interact_size.y;
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                    if current || response.hovered() {
                        let fill = if current { style::palette(ui.visuals().dark_mode).selection } else { ui.visuals().widgets.hovered.weak_bg_fill };
                        ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
                    }
                    let (glyph, color) = style::category_icon(explorer::FileCategory::Folder);
                    ui.painter().text(rect.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, glyph, style::icon_font(14.0), color);
                    clipped_text(ui, rect.with_min_x(rect.left() + 24.0), &dir.name, ui.visuals().text_color(), false);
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

    fn file_panel(&mut self, ui: &mut Ui, i: usize) {
        let fill = style::palette(ui.visuals().dark_mode).card;
        egui::Frame::NONE.fill(fill).corner_radius(2).inner_margin(6).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.file_header(ui, i);
            ui.separator();
            let footer = ui.spacing().interact_size.y + 8.0;
            let mut body = ui.available_rect_before_wrap();
            body.max.y -= footer;
            in_rect(ui, body, ("body", i), |ui| {
                if self.panes[i].image_mode {
                    self.image_view(ui, i);
                } else {
                    self.file_table(ui, i);
                }
            });
            let foot = Rect::from_min_max(pos2(body.left(), body.bottom() + 4.0), pos2(body.right(), body.bottom() + footer));
            in_rect(ui, foot, ("foot", i), |ui| self.file_footer(ui, i));
        });
    }

    fn file_header(&mut self, ui: &mut Ui, i: usize) {
        ui.horizontal(|ui| {
            let path = self.panes[i].path();
            let leaf = paths::leaf(path.trim_end_matches('\\'));
            let title = if leaf.is_empty() { path } else { leaf }.to_string();
            let (glyph, color) = style::category_icon(explorer::FileCategory::Folder);
            ui.label(style::icon_text(glyph, 16.0).color(color));
            let width = (ui.available_width() - 330.0).max(40.0);
            ui.allocate_ui_with_layout(vec2(width, ui.spacing().interact_size.y), Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let pane = &mut self.panes[i];
                if pane.filter_open {
                    let edit = egui::TextEdit::singleline(&mut pane.filter)
                        .id_salt(("filter", i))
                        .hint_text(loc::t("이름 검색 (Esc 닫기)", "Filter by name (Esc)"))
                        .desired_width(170.0);
                    let response = ui.add(edit);
                    if pane.focus_filter {
                        response.request_focus();
                        pane.focus_filter = false;
                    }
                    if response.changed() {
                        pane.refresh_view();
                    }
                    if response.lost_focus() && ui.input(|x| x.key_pressed(Key::Escape)) {
                        pane.filter_open = false;
                        pane.filter.clear();
                        pane.refresh_view();
                    }
                }
                if ui.selectable_label(pane.image_mode, style::icon_text(icon::PICTURE, 14.0))
                    .on_hover_text(loc::t("이미지 보기", "Image view"))
                    .clicked()
                {
                    pane.image_mode = !pane.image_mode;
                }
                if style::icon_button(ui, "\u{E721}", loc::t("검색 (Ctrl+F)", "Filter (Ctrl+F)"), true).clicked() {
                    pane.filter_open = true;
                    pane.focus_filter = true;
                }
                if style::icon_button(ui, "\u{E8F4}", loc::t("새 폴더 (Ctrl+Shift+N)", "New folder (Ctrl+Shift+N)"), true).clicked() {
                    self.actions.push(Action::NewFolder(i));
                }
                if style::icon_button(ui, icon::DELETE, loc::t("삭제 (Delete)", "Delete (Delete)"), !pane.selected.is_empty()).clicked() {
                    self.actions.push(Action::Delete(i));
                }
            });
        });
    }

    fn file_footer(&mut self, ui: &mut Ui, i: usize) {
        ui.horizontal(|ui| {
            // 짧게 끝나는 작업에는 진행 막대를 띄우지 않는다.
            if let Some(t) = self.transfer.as_ref().filter(|t| t.pane == i) {
                if t.started.elapsed() >= Duration::from_millis(300) {
                    let (done, total) = (t.done.load(Ordering::Relaxed), t.total.load(Ordering::Relaxed));
                    let ratio = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
                    let label = if t.moving { loc::t("이동 중...", "Moving...") } else { loc::t("복사 중...", "Copying...") };
                    let text = format!(
                        "{label} {} / {} ({:.0}%)",
                        explorer::format_size(done),
                        explorer::format_size(total),
                        ratio * 100.0
                    );
                    if ui.button(loc::t("취소", "Cancel")).clicked() {
                        self.actions.push(Action::CancelTransfer);
                    }
                    ui.add(egui::ProgressBar::new(ratio).text(text).desired_width(ui.available_width()));
                    return;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            ui.add(egui::Label::new(RichText::new(self.panes[i].summary()).weak().small()).truncate());
        });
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
        let scale = self.settings.ui_font_size as f32 / 12.0;
        let fixed = [140.0 * scale, 130.0 * scale, 150.0 * scale];
        let name_width = (ui.available_width() - fixed.iter().sum::<f32>() - 12.0).max(200.0 * scale);
        let widths = [name_width, fixed[0], fixed[1], fixed[2]];
        let total: f32 = widths.iter().sum();
        let row_height = ui.spacing().interact_size.y;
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
                ui.spacing_mut().item_spacing.x = 0.0;
                for (width, (label, key)) in widths.iter().zip(headers) {
                    let sense = if key.is_some() { Sense::click() } else { Sense::hover() };
                    let (rect, response) = ui.allocate_exact_size(vec2(*width, row_height), sense);
                    if response.hovered() && key.is_some() {
                        ui.painter().rect_filled(rect, CornerRadius::same(2), ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    let pane = &mut self.panes[i];
                    let mark = match (pane.sort, key) {
                        (Some((k, asc)), Some(key)) if k == key => if asc { " ▲" } else { " ▼" },
                        _ => "",
                    };
                    let color = ui.visuals().weak_text_color();
                    clipped_text(ui, rect.shrink2(vec2(6.0, 0.0)), &format!("{label}{mark}"), color, key == Some(SortKey::Size));
                    if let Some(key) = key.filter(|_| response.clicked()) {
                        let ascending = !matches!(pane.sort, Some((k, true)) if k == key);
                        pane.sort = Some((key, ascending));
                        pane.refresh_view();
                    }
                }
            });
            let count = self.panes[i].view.len();
            let mut area = ScrollArea::vertical().id_salt(("table_v", i, self.panes[i].path().to_string())).auto_shrink(false);
            let spacing = ui.spacing().item_spacing.y;
            if std::mem::take(&mut self.panes[i].scroll_to_cursor) {
                let step = row_height + spacing;
                let visible = ui.available_height();
                let top = self.panes[i].cursor as f32 * step;
                let previous: f32 = ui.data(|d| d.get_temp(egui::Id::unique(("scroll", i)))).unwrap_or(0.0);
                let offset = if top < previous {
                    top
                } else if top + step > previous + visible {
                    top + step - visible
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
        if selected || response.hovered() {
            let fill = if selected { style::palette(ui.visuals().dark_mode).selection } else { ui.visuals().widgets.hovered.weak_bg_fill };
            ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
        }
        let opacity = if item.hidden { 0.55 } else { 1.0 };
        let text_color = ui.visuals().text_color().gamma_multiply(opacity);
        let weak = ui.visuals().weak_text_color().gamma_multiply(opacity);
        let (glyph, color) = style::category_icon(explorer::categorize(&item.name, item.is_dir));
        ui.painter().text(rect.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, glyph, style::icon_font(height * 0.62), color.gamma_multiply(opacity));
        let name_rect = Rect::from_min_size(rect.min, vec2(widths[0], height));
        clipped_text(ui, name_rect.with_min_x(rect.left() + 28.0), &item.name, text_color, false);
        let mut x = name_rect.right();
        for (k, text) in texts.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[k + 1], height));
            clipped_text(ui, cell.shrink2(vec2(6.0, 0.0)), text, weak, k == 1);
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
        let list_width = (area.width() * 0.26).clamp(96.0, 170.0);
        let list = Rect::from_min_size(area.min, vec2(list_width, area.height()));
        in_rect(ui, list, ("thumbs", i), |ui| {
            let height = 86.0;
            let mut scroll = ScrollArea::vertical().id_salt(("thumb_scroll", i)).auto_shrink(false);
            if std::mem::take(&mut self.panes[i].scroll_to_cursor) {
                let step = height + ui.spacing().item_spacing.y;
                scroll = scroll.vertical_scroll_offset((index as f32 * step - ui.available_height() / 2.0).max(0.0));
            }
            scroll.show_rows(ui, height, images.len(), |ui, range| {
                for k in range {
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                    let fill = if k == index { style::palette(ui.visuals().dark_mode).selection } else { ui.visuals().faint_bg_color };
                    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
                    if let Preview::Picture(p) = self.previews.picture(&images[k], THUMBNAIL, ui.ctx()) {
                        let size = p.texture.resolution_vec2();
                        let scale = ((rect.width() - 6.0) / size.x).min(80.0 / size.y).min(1.0);
                        let target = Rect::from_center_size(rect.center(), size * scale);
                        ui.painter().image(p.texture.id(), target, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    if response.on_hover_text(&images[k].name).clicked() {
                        self.panes[i].image_selected = k;
                        self.panes[i].image_view = Default::default();
                        self.panes[i].selected = [images[k].name.clone()].into();
                    }
                }
            });
        });
        let viewer = Rect::from_min_max(pos2(list.right() + 6.0, area.top()), area.max);
        in_rect(ui, viewer, ("viewer", i), |ui| self.zoom_viewer(ui, i, &images, index));
    }

    fn zoom_viewer(&mut self, ui: &mut Ui, i: usize, images: &[FileItem], index: usize) {
        let item = &images[index];
        let area = ui.available_rect_before_wrap();
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let bottom = line * 2.0 + ui.spacing().interact_size.y + 12.0;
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
            ui.horizontal(|ui| {
                if ui.button(loc::t("맞춤", "Fit")).clicked() {
                    view = Default::default();
                }
                for percent in [50, 100, 200, 400] {
                    if ui.button(format!("{percent}")).clicked() {
                        view.zoom = Some(percent as f32 / 100.0);
                    }
                }
                let mut value = zoom;
                let slider = egui::Slider::new(&mut value, min_zoom..=max_zoom).logarithmic(true).show_value(false);
                if ui.add(slider).changed() {
                    view.zoom = Some(value);
                }
                ui.label(format!("{:.0}%", zoom * 100.0));
            });
            ui.vertical_centered(|ui| {
                ui.add(egui::Label::new(&item.name).truncate());
                let info = format!("{} / {} · {}", index + 1, images.len(), picture.info());
                ui.label(RichText::new(info).weak().small());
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
                        Key::F if m.ctrl => {
                            pane.filter_open = true;
                            pane.focus_filter = true;
                        }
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
