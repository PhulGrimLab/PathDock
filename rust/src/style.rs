//! 글꼴, 아이콘, 색, 공통 위젯. 색과 치수는 WPF판(App.xaml, Themes/Generic.xaml, ThemeService)의 화면에서 옮겼다.
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use pathdock::explorer::FileCategory;
use std::sync::Arc;

pub mod icon {
    pub const BACK: &str = "\u{E72B}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const UP: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const SYNC: &str = "\u{E895}";
    pub const COPY: &str = "\u{E8C8}";
    pub const CHECK: &str = "\u{E73E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SAVE: &str = "\u{E74E}";
    pub const ERASER: &str = "\u{E75C}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E711}";
    pub const SEARCH: &str = "\u{E721}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const DESKTOP: &str = "\u{E7F4}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const CALCULATOR: &str = "\u{E8EF}";
    pub const BROOM: &str = "\u{EA99}";
    pub const SUN: &str = "\u{E706}";
    pub const MOON: &str = "\u{E708}";
    pub const HELP: &str = "\u{E9CE}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const LANGUAGE: &str = "\u{E8C1}";
    pub const FONT_SIZE: &str = "\u{E8D2}";
    pub const PALETTE: &str = "\u{E790}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const CONSOLE: &str = "\u{E756}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const FOLDER_FILL: &str = "\u{E8D5}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const NETWORK: &str = "\u{E968}";
    pub const USB: &str = "\u{E88E}";
    pub const CD: &str = "\u{E958}";
    pub const PICTURE: &str = "\u{EB9F}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const WINDOW_CLOSE: &str = "\u{E8BB}";
}

pub fn category_icon(c: FileCategory) -> (&'static str, Color32) {
    use FileCategory::*;
    let (glyph, rgb) = match c {
        Folder => (icon::FOLDER_FILL, 0xF0B429),
        Code => ("\u{E943}", 0x3B9EF5),
        Document => ("\u{E8A5}", 0x8F9BB3),
        Data => ("\u{E9F9}", 0x2FB87A),
        Image => (icon::PICTURE, 0xE06CC0),
        Audio => ("\u{E8D6}", 0xA97AEA),
        Video => ("\u{E714}", 0xEF625E),
        Archive => ("\u{F012}", 0xE8933C),
        Executable => ("\u{ECAA}", 0x2EB5C2),
        Library => ("\u{E7B8}", 0x7C8CF0),
        Other => ("\u{E7C3}", 0x9AA0A6),
    };
    (glyph, hex(rgb))
}

pub const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// 0xAARRGGBB.
pub fn argb(v: u32) -> Color32 {
    hex(v & 0x00FF_FFFF)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: Color32,
    pub terminal_band: Color32,
    pub status: Color32,
    pub splitter: Color32,
    pub card: Color32,
    pub card_header: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub control_border: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub accent: Color32,
    pub accent_bar: Color32,
    pub accent_text: Color32,
    pub favorites: Color32,
    pub chip: Color32,
    pub chip_border: Color32,
    pub address_bg: Color32,
    pub address_border: Color32,
    pub drive_bg: Color32,
    pub drive_header: Color32,
    pub drive_card: Color32,
    pub active_border: Color32,
    pub selection: Color32,
    pub hover: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            base: hex(0x202020),
            terminal_band: hex(0x1C1C1C),
            status: hex(0x282828),
            splitter: hex(0x2C2C2C),
            card: hex(0x2B2B2B),
            card_header: hex(0x3A3A3A),
            border: hex(0x8E8E8E),
            divider: hex(0x1F1F1F),
            control: hex(0x2D2D2D),
            control_hover: hex(0x383838),
            control_border: hex(0x373737),
            text: hex(0xFFFFFF),
            secondary: hex(0xCCCCCC),
            tertiary: hex(0x969696),
            accent: hex(0x0067C0),
            accent_bar: hex(0x4CB0F9),
            accent_text: hex(0x4CA8F0),
            favorites: hex(0x1B2C3A),
            chip: hex(0x283846),
            chip_border: hex(0x8D959B),
            address_bg: hex(0x1E2F45),
            address_border: hex(0x3B5A80),
            drive_bg: hex(0x1B2433),
            drive_header: hex(0x2E3644),
            drive_card: hex(0x28313F),
            active_border: hex(0xFFC83D),
            selection: hex(0x3C3C3C),
            hover: hex(0x343434),
        }
    } else {
        Palette {
            base: hex(0xF3F3F3),
            terminal_band: hex(0xF3F3F3),
            status: hex(0xF9F9F9),
            splitter: hex(0xFBFBFB),
            card: hex(0xFBFBFB),
            card_header: hex(0xFAFAFA),
            border: hex(0x868686),
            divider: hex(0xE5E5E5),
            control: hex(0xFBFBFB),
            control_hover: hex(0xF0F0F0),
            control_border: hex(0xE0E0E0),
            text: hex(0x1A1A1A),
            secondary: hex(0x595959),
            tertiary: hex(0x6B6B6B),
            accent: hex(0x0067C0),
            accent_bar: hex(0x0067C0),
            accent_text: hex(0x0067C0),
            favorites: hex(0xCCDDEB),
            chip: hex(0xF0F5F9),
            chip_border: hex(0x717A82),
            address_bg: hex(0xE6EFFA),
            address_border: hex(0x9DB8D9),
            drive_bg: hex(0xE8EEF7),
            drive_header: hex(0xF1F4F8),
            drive_card: hex(0xF8FAFD),
            active_border: hex(0xD9480F),
            selection: hex(0xE6E6E6),
            hover: hex(0xF0F0F0),
        }
    }
}

pub fn of(ui: &Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, icon_family())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

pub fn icon_text(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).font(icon_font(size))
}

/// 화면 글자 크기(설정값). Body 스타일의 크기다.
pub fn font_size(ui: &Ui) -> f32 {
    egui::TextStyle::Body.resolve(ui.style()).size
}

/// 시스템 글꼴을 읽어 한글과 아이콘을 표시할 수 있게 한다.
pub fn install_fonts(ctx: &egui::Context) {
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut fonts = FontDefinitions::default();
    let mut load = |name: &str, files: &[&str]| {
        let data = files.iter().find_map(|f| std::fs::read(format!(r"{windir}\Fonts\{f}")).ok())?;
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        Some(name.to_string())
    };
    let ui = load("ui", &["segoeui.ttf"]);
    let ui_bold = load("ui_bold", &["seguisb.ttf", "segoeuib.ttf"]);
    let korean = load("korean", &["malgun.ttf", "gulim.ttc"]);
    let korean_bold = load("korean_bold", &["malgunbd.ttf", "malgun.ttf"]);
    let mono = load("mono", &["CascadiaMono.ttf", "consola.ttf"]);
    let symbols = load("symbols", &["seguisym.ttf"]);
    let icons = load("iconfont", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    for (i, name) in [ui, korean.clone()].into_iter().flatten().enumerate() {
        proportional.insert(i, name);
    }
    proportional.extend(symbols.clone());
    let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
    for (i, name) in [mono, korean].into_iter().flatten().enumerate() {
        monospace.insert(i, name);
    }
    monospace.extend(symbols);
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(semibold_family(), [ui_bold, korean_bold].into_iter().flatten().chain(fallback.clone()).collect());
    fonts.families.insert(icon_family(), icons.into_iter().chain(fallback).collect());
    ctx.set_fonts(fonts);
}

/// 테마와 글꼴 크기 적용.
pub fn apply(ctx: &egui::Context, dark: bool, font_size: f32) {
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|style| {
        use egui::TextStyle::*;
        style.text_styles = [
            (Small, FontId::proportional(font_size - 1.0)),
            (Body, FontId::proportional(font_size)),
            (Button, FontId::proportional(font_size)),
            (Heading, bold(font_size + 2.0)),
            (Monospace, FontId::monospace(font_size)),
        ]
        .into();
        style.spacing.interact_size.y = font_size + 14.0;
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.icon_width = 18.0;
        style.interaction.selectable_labels = false;
        // WPF판에는 목록 끝의 흐림 효과가 없다.
        style.spacing.scroll.fade.strength = 0.0;
        let p = palette(style.visuals.dark_mode);
        let v = &mut style.visuals;
        v.override_text_color = Some(p.text);
        v.weak_text_color = Some(p.secondary);
        v.panel_fill = p.base;
        v.window_fill = p.base;
        v.extreme_bg_color = p.control;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, if v.dark_mode { p.accent_bar } else { p.accent });
        let v = &mut style.visuals.widgets;
        for (w, fill) in [(&mut v.inactive, p.control), (&mut v.hovered, p.control_hover), (&mut v.active, p.control_hover), (&mut v.open, p.control_hover)] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, p.control_border);
            w.corner_radius = CornerRadius::same(2);
            w.expansion = 0.0;
        }
        v.noninteractive.corner_radius = CornerRadius::same(2);
        v.noninteractive.bg_stroke = Stroke::new(1.0, p.control_border);
    });
}

/// 직접 배치하는 버튼. 글자/아이콘은 호출한 쪽이 `paint`로 그린다. `label`은 화면 읽기용 이름.
#[derive(Clone, Copy)]
pub struct Look {
    pub fill: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub radius: u8,
}

impl Look {
    pub fn control(p: &Palette) -> Self {
        Look { fill: p.control, hover: p.control_hover, border: p.control_border, radius: 2 }
    }

    pub fn address(p: &Palette) -> Self {
        Look { fill: p.address_bg, hover: p.address_border, border: p.address_border, radius: 2 }
    }

    pub fn filled(fill: Color32, hover: Color32) -> Self {
        Look { fill, hover, border: fill, radius: 2 }
    }

    pub fn flat(p: &Palette) -> Self {
        Look { fill: Color32::TRANSPARENT, hover: p.hover, border: Color32::TRANSPARENT, radius: 2 }
    }
}

pub fn button(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, look: Look, enabled: bool, label: &str) -> Response {
    let id = ui.scope_id().with(("button", id));
    let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if enabled && response.hovered() { look.hover } else { look.fill };
    let fill = if enabled { fill } else { fill.gamma_multiply(0.6) };
    let border = if enabled { look.border } else { look.border.gamma_multiply(0.4) };
    ui.painter().rect(rect, CornerRadius::same(look.radius), fill, Stroke::new(1.0, border), StrokeKind::Inside);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// 가운데에 아이콘을 그린 버튼.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(ui: &mut Ui, rect: Rect, id: &str, glyph: &str, size: f32, color: Color32, look: Look, enabled: bool, tip: &str) -> Response {
    let response = button(ui, rect, (id, rect.min.x as i32, rect.min.y as i32), look, enabled, tip);
    let color = if enabled { color } else { color.gamma_multiply(0.45) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon_font(size), color);
    if tip.is_empty() { response } else { response.on_hover_text(tip) }
}

/// 한 줄 글자(넘치면 …). 그린 폭을 돌려준다.
pub fn text(ui: &Ui, rect: Rect, value: &str, font: FontId, color: Color32, align: egui::Align) -> f32 {
    let mut job = egui::text::LayoutJob::single_section(value.to_string(), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let width = galley.size().x;
    let x = match align {
        egui::Align::Min => rect.left(),
        egui::Align::Center => rect.center().x - width / 2.0,
        egui::Align::Max => rect.right() - width,
    };
    ui.painter().galley(pos2(x, (rect.center().y - galley.size().y / 2.0).round()), galley, color);
    width
}

pub fn text_width(ui: &Ui, value: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(value.to_string(), font, Color32::WHITE).size().x
}

pub fn icon_at(ui: &Ui, center: egui::Pos2, glyph: &str, size: f32, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, glyph, icon_font(size), color);
}

pub const CARD_HEADER: f32 = 31.0;

pub struct Card {
    /// 머리글 안쪽(좌우 여백 10).
    pub header: Rect,
    pub body: Rect,
}

/// PanelCard: 테두리 카드 + 머리글 띠(아이콘, 제목). 제목 뒤의 버튼은 호출한 쪽이 `header` 오른쪽에 둔다.
pub fn card(ui: &mut Ui, rect: Rect, glyph: &str, title: &str, title_room: f32, fill: Color32, header_fill: Color32) -> Card {
    let p = of(ui);
    let height = (font_size(ui) + 19.0).max(CARD_HEADER);
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), height.min(rect.height())));
    let radius = CornerRadius::same(2);
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_filled(head, radius, header_fill);
    ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, p.border));
    ui.painter().rect_stroke(rect, radius, Stroke::new(1.0, p.border), StrokeKind::Inside);
    let inner = head.shrink2(vec2(10.0, 0.0));
    icon_at(ui, pos2(inner.left() + 7.0, head.center().y), glyph, 13.0, p.accent_text);
    let title_rect = Rect::from_min_max(pos2(inner.left() + 21.0, head.top()), pos2((inner.right() - title_room).max(inner.left() + 40.0), head.bottom()));
    text(ui, title_rect, title, bold(font_size(ui)), p.text, egui::Align::Min);
    Card { header: inner, body: Rect::from_min_max(pos2(rect.left(), head.bottom()), rect.max).shrink2(vec2(1.0, 0.0)) }
}

/// 얇은 진행 막대.
pub fn bar(ui: &Ui, rect: Rect, ratio: f32, color: Color32) {
    let p = of(ui);
    let line = Rect::from_center_size(rect.center(), vec2(rect.width(), 1.0));
    ui.painter().rect_filled(line, CornerRadius::ZERO, p.border);
    let filled = Rect::from_min_size(rect.min, vec2(rect.width() * ratio.clamp(0.0, 1.0), rect.height()));
    ui.painter().rect_filled(filled, CornerRadius::same(2), color);
}

/// 둥근 손잡이 슬라이더(지난 구간은 옅은 선 위에 그대로). log면 로그 눈금.
pub fn slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32, log: bool) -> Response {
    let p = of(ui);
    let (min, max) = (*range.start(), *range.end());
    let to_ratio = |v: f32| if log { (v / min).ln() / (max / min).ln() } else { (v - min) / (max - min) };
    let from_ratio = |r: f32| if log { min * (max / min).powf(r) } else { min + (max - min) * r };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 18.0, 4.0));
    if (response.clicked() || response.dragged()) && let Some(pos) = response.interact_pointer_pos() {
        let next = from_ratio(((pos.x - track.left()) / track.width()).clamp(0.0, 1.0));
        if next != *value {
            *value = next;
            response.mark_changed();
        }
    }
    let ratio = if max > min { to_ratio(value.clamp(min, max)).clamp(0.0, 1.0) } else { 0.0 };
    ui.painter().rect_filled(track, CornerRadius::same(2), p.tertiary);
    let knob = pos2(track.left() + track.width() * ratio, rect.center().y);
    ui.painter().circle(knob, 9.0, p.control, Stroke::new(1.0, p.control_border));
    ui.painter().circle_filled(knob, if response.hovered() || response.dragged() { 7.0 } else { 6.0 }, p.accent_bar);
    response
}

/// 강조색으로 채우는 체크 상자 + 글자.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str, enabled: bool) -> Response {
    let p = of(ui);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = (!label.is_empty()).then(|| ui.painter().layout_no_wrap(label.to_string(), font, p.text));
    let extra = galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(vec2(20.0 + extra, 22.0), sense);
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    let square = Rect::from_min_size(pos2(rect.left(), rect.center().y - 10.0), vec2(20.0, 20.0));
    let alpha = if enabled { 1.0 } else { 0.5 };
    if *checked {
        ui.painter().rect_filled(square, CornerRadius::same(3), p.accent_bar.gamma_multiply(alpha));
        let mark = if ui.visuals().dark_mode { Color32::BLACK } else { Color32::WHITE };
        icon_at(ui, square.center(), icon::CHECK, 12.0, mark);
    } else {
        ui.painter().rect(square, CornerRadius::same(3), p.control, Stroke::new(1.0, p.tertiary.gamma_multiply(alpha)), StrokeKind::Inside);
    }
    if let Some(galley) = galley {
        ui.painter().galley(pos2(square.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *checked, label));
    response
}

/// 콤보 상자의 화살표(꺾쇠).
pub fn chevron(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    icon_at(ui, rect.center(), icon::CHEVRON_DOWN, 10.0, visuals.fg_stroke.color);
}

/// 대화상자의 제목 있는 묶음(PanelCard).
pub fn section(ui: &mut Ui, glyph: &str, title: &str, add: impl FnOnce(&mut Ui)) {
    let p = of(ui);
    let frame = egui::Frame::NONE.fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(2);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_HEADER), Sense::hover());
        ui.painter().rect_filled(head, CornerRadius::same(2), p.card_header);
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, p.border));
        icon_at(ui, pos2(head.left() + 17.0, head.center().y), glyph, 13.0, p.accent_text);
        text(ui, head.with_min_x(head.left() + 31.0), title, bold(font_size(ui)), p.text, egui::Align::Min);
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    });
    ui.add_space(14.0);
}

/// 대화상자 아래의 버튼. primary는 강조색으로 채운다.
pub fn dialog_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    let p = of(ui);
    let text = RichText::new(label);
    let button = if primary {
        let (fill, color) = if ui.visuals().dark_mode { (p.accent_bar, Color32::BLACK) } else { (p.accent, Color32::WHITE) };
        egui::Button::new(text.color(color)).fill(fill)
    } else {
        egui::Button::new(text)
    };
    ui.add_enabled(enabled, button.min_size(vec2(80.0, 29.0)))
}

/// 임시 저장이 필요한 값(테스트와 그리기에서 공용).
pub fn id(name: &str) -> Id {
    Id::unique(name)
}
