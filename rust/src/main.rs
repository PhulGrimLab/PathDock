#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chrome;
mod dialogs;
mod explorer_view;
mod images;
mod pane;
mod style;
mod terminal_view;
#[cfg(test)]
mod ui_tests;

use app::{Action, App};
use dialogs::Dialog;
use eframe::egui;
use pathdock::settings::{SettingsService, data_dir, single_instance_name};
use pathdock::{APP_NAME, loc, logger, win};

impl eframe::App for App {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.track_window(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed {
            let running = self.terminal.tabs.iter().filter(|t| t.is_running()).count();
            if running > 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::confirm(
                    loc::t("종료 확인", "Confirm exit"),
                    loc::ts(
                        format!("명령이 실행 중인 터미널 탭이 {running}개 있습니다. 종료하면 그 작업이 모두 끝납니다. 종료할까요?"),
                        format!("{running} terminal tab(s) are running commands. Exiting ends all of them. Exit?"),
                    ),
                    Action::Quit,
                ));
            }
        }
        self.draw(ui);
        self.run_actions();
    }

    /// 창 배경도 테마를 따른다(기본값은 어두운 색 고정).
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

impl App {
    /// 최대화하지 않았을 때의 창 위치와 크기를 기억한다.
    fn track_window(&mut self, ctx: &egui::Context) {
        ctx.input(|i| {
            let v = i.viewport();
            if v.minimized == Some(true) {
                return;
            }
            self.settings.window_maximized = v.maximized == Some(true);
            if !self.settings.window_maximized
                && let (Some(outer), Some(inner)) = (v.outer_rect, v.inner_rect)
            {
                self.settings.window_left = Some(f64::from(outer.min.x));
                self.settings.window_top = Some(f64::from(outer.min.y));
                self.settings.window_width = f64::from(inner.width());
                self.settings.window_height = f64::from(inner.height());
            }
        });
    }
}

/// 저장한 위치가 지금의 화면 밖이면 쓰지 않는다.
fn on_screen(left: f64, top: f64, width: f64) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };
    let metric = |m| f64::from(unsafe { GetSystemMetrics(m) });
    let (x, y) = (metric(SM_XVIRTUALSCREEN), metric(SM_YVIRTUALSCREEN));
    let (w, h) = (metric(SM_CXVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN));
    left + width > x + 80.0 && left < x + w - 80.0 && top >= y - 10.0 && top < y + h - 60.0
}

fn main() -> eframe::Result {
    // 스레드를 만들기 전에 지운다. 이 앱이 띄우는 관리자 권한 프로세스에 물려주지 않는다.
    for (name, _) in std::env::vars_os() {
        if win::is_runtime_injection_var(&name.to_string_lossy()) {
            // SAFETY: 아직 스레드가 하나뿐이다.
            unsafe { std::env::remove_var(&name) };
        }
    }
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Some(single) = win::SingleInstance::acquire(&single_instance_name(&dir)) else { return Ok(()) };
    let _logger = logger::init(&dir);
    std::panic::set_hook(Box::new(|info| logger::error(format!("패닉: {info}"))));
    let service = SettingsService::new(&dir);
    let settings = service.load();
    loc::apply_code(&settings.language);
    logger::info(format!("시작: {APP_NAME} {} elevated={}", env!("CARGO_PKG_VERSION"), win::is_elevated()));

    let extra = (settings.ui_font_size as f32 - 12.0) * 25.0;
    let min = egui::vec2(1000.0 + extra, 600.0 + extra);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        // WPF판처럼 제목 표시줄을 직접 그린다.
        .with_decorations(false)
        .with_inner_size([settings.window_width as f32, settings.window_height as f32])
        .with_min_inner_size(min)
        .with_maximized(settings.window_maximized)
        .with_clamp_size_to_monitor_size(true);
    if let (Some(left), Some(top)) = (settings.window_left, settings.window_top)
        && on_screen(left, top, settings.window_width)
    {
        viewport = viewport.with_position([left as f32, top as f32]);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../src/PathDock.App/Assets/PathDock.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, persist_window: false, ..Default::default() };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            let (ctx, hwnd) = (cc.egui_ctx.clone(), app::window_handle(cc));
            Ok(Box::new(App::new(ctx, hwnd, settings, service, Some(single), &dir)))
        }),
    )
}
