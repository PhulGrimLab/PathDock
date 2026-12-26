//! 글꼴, 아이콘, 색, 공통 위젯.
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Response, RichText, Ui};
use pathdock::explorer::FileCategory;
use std::sync::Arc;

pub mod icon {
    pub const BACK: &str = "\u{E72B}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const UP: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const COPY: &str = "\u{E8C8}";
    pub const CHECK: &str = "\u{E73E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SAVE: &str = "\u{E74E}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E711}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const DESKTOP: &str = "\u{E7F4}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const CALCULATOR: &str = "\u{E8EF}";
    pub const BROOM: &str = "\u{EA99}";
    pub const THEME: &str = "\u{E790}";
    pub const HELP: &str = "\u{E897}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const NETWORK: &str = "\u{E968}";
    pub const USB: &str = "\u{E88E}";
    pub const CD: &str = "\u{E958}";
    pub const PICTURE: &str = "\u{EB9F}";
    pub const SINGLE: &str = "\u{E739}";
    pub const DUAL: &str = "\u{E89F}";
    pub const QUAD: &str = "\u{F0E2}";
}

pub fn category_icon(c: FileCategory) -> (&'static str, Color32) {
    use FileCategory::*;
    let (glyph, rgb) = match c {
        Folder => (icon::FOLDER, 0xF0B429),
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

/// 테마별 강조색.
pub struct Palette {
    pub address_bg: Color32,
    pub address_border: Color32,
    pub drive_bg: Color32,
    pub active_border: Color32,
    pub secondary: Color32,
    pub card: Color32,
    pub selection: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            address_bg: hex(0x1E2F45),
            address_border: hex(0x3B5A80),
            drive_bg: hex(0x1B2433),
            active_border: hex(0xFFC83D),
            secondary: hex(0xA8A8A8),
            card: hex(0x262626),
            selection: hex(0x2D4A6E),
        }
    } else {
        Palette {
            address_bg: hex(0xE6EFFA),
            address_border: hex(0x9DB8D9),
            drive_bg: hex(0xE8EEF7),
            active_border: hex(0xD9480F),
            secondary: hex(0x595959),
            card: hex(0xFFFFFF),
            selection: hex(0xC7DCF7),
        }
    }
}

fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, icon_family())
}

pub fn icon_text(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).font(icon_font(size))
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
    let korean = load("korean", &["malgun.ttf", "gulim.ttc"]);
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
            (Heading, FontId::proportional(font_size + 2.0)),
            (Monospace, FontId::monospace(font_size)),
        ]
        .into();
        style.spacing.interact_size.y = font_size + 10.0;
        style.interaction.selectable_labels = false;
        let weak = palette(style.visuals.dark_mode).secondary;
        style.visuals.weak_text_color = Some(weak);
        for w in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.noninteractive,
            &mut style.visuals.widgets.open,
        ] {
            w.corner_radius = egui::CornerRadius::same(2);
        }
    });
}

/// 아이콘 버튼(툴팁 포함).
pub fn icon_button(ui: &mut Ui, glyph: &str, tooltip: &str, enabled: bool) -> Response {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    ui.add_enabled(enabled, egui::Button::new(icon_text(glyph, size))).on_hover_text(tooltip)
}

/// 색이 있는 아이콘 + 글자 버튼. label이 None이면 아이콘만.
pub fn tool_button(ui: &mut Ui, glyph: &str, color: Color32, label: Option<&str>, tooltip: &str) -> Response {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let mut job = egui::text::LayoutJob::default();
    let text_color = ui.visuals().text_color();
    job.append(glyph, 0.0, egui::TextFormat { font_id: icon_font(size), color, valign: egui::Align::Center, ..Default::default() });
    if let Some(label) = label {
        let font_id = egui::TextStyle::Body.resolve(ui.style());
        job.append(label, 6.0, egui::TextFormat { font_id, color: text_color, valign: egui::Align::Center, ..Default::default() });
    }
    ui.add(egui::Button::new(job).frame_when_inactive(false)).on_hover_text(tooltip)
}

/// 채워진 색 버튼.
pub fn colored_button(ui: &mut Ui, glyph: &str, label: &str, fill: Color32) -> Response {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let mut job = egui::text::LayoutJob::default();
    let format = |font_id| egui::TextFormat { font_id, color: Color32::WHITE, valign: egui::Align::Center, ..Default::default() };
    job.append(glyph, 0.0, format(icon_font(size)));
    if !label.is_empty() {
        job.append(label, 5.0, format(egui::TextStyle::Body.resolve(ui.style())));
    }
    ui.add(egui::Button::new(job).fill(fill))
}
