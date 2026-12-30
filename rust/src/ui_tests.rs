//! 화면 없이 앱을 구동해 클릭/키 입력 흐름을 확인한다(실제 셸 사용, 파일은 임시 폴더만).
//! 시스템 클립보드와 휴지통은 건드리지 않는다.
use crate::app::{Action, App};
use crate::dialogs::Dialog;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pathdock::settings::{ExplorerLayout, SettingsService};
use pathdock::{loc, paths};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Fixture {
    harness: Harness<'static, Option<App>>,
    dir: PathBuf,
    work: String,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pathdock-ui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(work.join("alpha")).unwrap();
        std::fs::write(work.join("note.txt"), "hello").unwrap();
        std::fs::write(work.join("alpha").join("inner.rs"), "fn main() {}").unwrap();
        let image = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 4, y as u8 * 5, 128]));
        image.save(work.join("pic.png")).unwrap();
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let work = paths::normalize(&work.to_string_lossy()).unwrap();
        let settings = serde_json::json!({ "PanePaths": [work, work, work, work], "Language": "ko" });
        std::fs::write(data.join("settings.json"), settings.to_string()).unwrap();
        loc::apply_code("ko");
        let service = SettingsService::new(&data);
        let settings = service.load();
        let mut init = Some((settings, service, data));
        let harness = Harness::builder().with_size(egui::vec2(1500.0, 900.0)).with_max_steps(8).with_step_dt(0.02).with_accessibility_check(false).build_ui_state(
            move |ui, app: &mut Option<App>| {
                if let Some((settings, service, data)) = init.take() {
                    *app = Some(App::new(ui.ctx().clone(), 0, settings, service, None, &data));
                    return; // 글꼴은 다음 프레임부터 적용된다.
                }
                let app = app.as_mut().unwrap();
                app.poll();
                app.draw(ui);
                app.run_actions();
            },
            None,
        );
        Fixture { harness, dir, work }
    }

    fn app(&mut self) -> &mut App {
        self.harness.state_mut().as_mut().unwrap()
    }

    fn step(&mut self) {
        self.harness.step();
    }

    fn wait(&mut self, what: &str, f: impl Fn(&mut App) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            if f(self.app()) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "대기 시간 초과: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ready(&mut self) {
        self.wait("목록과 셸 준비", |a| {
            a.panes[0].rows.len() == 3 && a.terminal.session().is_some_and(|s| s.state().idle && s.state().cwd.is_some())
        });
    }

    fn center(&self, label: &str) -> egui::Pos2 {
        self.harness.get_by_label(label).rect().center()
    }

    fn click_at(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
        let modifiers = Modifiers::NONE;
        self.harness.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            self.harness.event(egui::Event::PointerButton { pos, button, pressed, modifiers });
        }
        self.step();
    }

    fn click(&mut self, label: &str) {
        let pos = self.center(label);
        self.click_at(pos, egui::PointerButton::Primary);
    }

    fn double_click(&mut self, label: &str) {
        let pos = self.center(label);
        self.click_at(pos, egui::PointerButton::Primary);
        self.click_at(pos, egui::PointerButton::Primary);
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.harness.run_steps(6); // 키 누름/뗌이 프레임을 나눠 전달된다.
    }

    fn text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.into()));
        self.step();
    }

    fn cwd(app: &mut App) -> String {
        app.terminal.session().and_then(|s| s.state().cwd.clone()).unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut app) = self.harness.state_mut().take() {
            app.terminal.tabs.clear();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn explorer_and_terminal_stay_in_sync() {
    let mut f = Fixture::new("sync");
    f.ready();
    let work = f.work.clone();
    let alpha = paths::join(&work, "alpha");

    // 폴더 두 번 클릭 → 탐색기와 터미널이 함께 이동.
    f.double_click("alpha");
    f.wait("탐색기 이동", |a| paths::are_same(a.panes[0].path(), &alpha) && !a.panes[0].loading);
    f.wait("터미널 따라오기", |a| paths::are_same(&Fixture::cwd(a), &alpha));

    // Backspace → 상위 폴더, 방금 나온 폴더가 선택된다.
    f.key(Modifiers::NONE, Key::Backspace);
    f.wait("상위로", |a| paths::are_same(a.panes[0].path(), &work) && !a.panes[0].loading);
    assert!(f.app().panes[0].selected.contains("alpha"));
    f.wait("터미널 상위로", |a| paths::are_same(&Fixture::cwd(a), &work));

    // 터미널에서 직접 cd → 탐색기가 따라온다.
    f.click("terminal-screen");
    f.text("cd alpha");
    f.key(Modifiers::NONE, Key::Enter);
    f.wait("탐색기 따라오기", |a| paths::are_same(a.panes[0].path(), &alpha) && !a.panes[0].loading);

    // 터미널에 초점이 있으면 Backspace/F2/Delete는 셸의 것이다.
    f.text("x");
    f.key(Modifiers::NONE, Key::Backspace);
    assert!(f.app().dialog.is_none());
    assert!(paths::are_same(f.app().panes[0].path(), &alpha));
}

#[test]
fn file_operations_through_dialogs() {
    let mut f = Fixture::new("files");
    f.ready();
    let work = PathBuf::from(f.work.clone());

    // 시작 직후에는 터미널에 초점이 있다. 목록을 누르면 단축키가 목록 것이 된다.
    f.click("pic.png");
    // Ctrl+Shift+N → 기본 이름 그대로 Enter.
    f.key(Modifiers::CTRL | Modifiers::SHIFT, Key::N);
    assert!(matches!(f.app().dialog, Some(Dialog::Input { .. })));
    f.step();
    f.key(Modifiers::NONE, Key::Enter);
    f.wait("새 폴더", |a| a.panes[0].rows.iter().any(|r| r.item.name == "새 폴더"));
    assert!(work.join("새 폴더").is_dir());

    // F2: 확장자를 뺀 부분이 선택되어 있어 바로 치면 된다.
    f.wait("목록 갱신 완료", |a| !a.panes[0].loading);
    f.click("note.txt");
    f.key(Modifiers::NONE, Key::F2);
    f.step();
    f.text("renamed");
    f.key(Modifiers::NONE, Key::Enter);
    f.wait("이름 변경", |a| a.panes[0].rows.iter().any(|r| r.item.name == "renamed.txt"));
    assert!(work.join("renamed.txt").is_file() && !work.join("note.txt").exists());

    // Delete는 확인 창을 띄우고, 확인 창의 Enter는 취소다.
    f.wait("목록 갱신 완료", |a| !a.panes[0].loading);
    f.click("renamed.txt");
    f.key(Modifiers::NONE, Key::Delete);
    assert!(matches!(f.app().dialog, Some(Dialog::Confirm { .. })));
    f.step();
    f.key(Modifiers::NONE, Key::Enter);
    assert!(f.app().dialog.is_none());
    assert!(work.join("renamed.txt").is_file());

    // 끌어 놓기(같은 드라이브) = 이동.
    let source = work.join("renamed.txt").to_string_lossy().into_owned();
    let dest = work.join("alpha").to_string_lossy().into_owned();
    f.app().actions.push(Action::Drop { pane: 0, sources: vec![source], dest, ctrl: false, shift: false });
    f.wait("이동", |a| a.transfer.is_none() && work.join("alpha").join("renamed.txt").is_file());
    f.wait("알림", |a| a.info.as_ref().is_some_and(|i| !i.1));
}

#[test]
fn drag_and_drop_with_the_pointer() {
    let mut f = Fixture::new("drag");
    f.ready();
    let work = PathBuf::from(f.work.clone());
    let (from, to) = (f.center("note.txt"), f.center("alpha"));
    let button = egui::PointerButton::Primary;
    let modifiers = Modifiers::NONE;
    f.harness.event(egui::Event::PointerMoved(from));
    f.harness.event(egui::Event::PointerButton { pos: from, button, pressed: true, modifiers });
    f.step();
    for t in [0.3, 0.6, 1.0] {
        f.harness.event(egui::Event::PointerMoved(from.lerp(to, t)));
        f.step();
    }
    f.harness.event(egui::Event::PointerButton { pos: to, button, pressed: false, modifiers });
    f.step();
    f.wait("끌어 놓아 이동", |a| a.transfer.is_none() && work.join("alpha").join("note.txt").is_file());
}

#[test]
fn layouts_image_view_and_windows() {
    let mut f = Fixture::new("views");
    f.ready();
    f.app().actions.push(Action::SetLayout(ExplorerLayout::Quad));
    f.wait("4분할", |a| a.panes.iter().all(|p| p.rows.len() == 3));
    f.app().actions.push(Action::SetLayout(ExplorerLayout::Single));
    f.step();

    f.app().panes[0].image_mode = true;
    f.step();
    let deadline = Instant::now();
    while f.harness.query_by_label_contains("64×48").is_none() {
        assert!(deadline.elapsed() < Duration::from_secs(20), "이미지 정보가 보이지 않음");
        std::thread::sleep(Duration::from_millis(30));
        f.step();
    }
    f.app().panes[0].image_mode = false;

    for action in [Action::OpenSettings, Action::OpenAbout, Action::ToggleTheme, Action::NewTab] {
        f.app().actions.push(action);
        f.step();
        f.step();
        f.key(Modifiers::NONE, Key::Escape);
        f.app().settings_open = false;
        f.app().about = None;
    }
    assert_eq!(f.app().terminal.tabs.len(), 2);
    f.key(Modifiers::CTRL, Key::Tab);
    assert_eq!(f.app().terminal.selected, 0);
    f.key(Modifiers::CTRL | Modifiers::SHIFT, Key::W);
    assert_eq!(f.app().terminal.tabs.len(), 1);
}

#[test]
fn keys_in_a_confirm_dialog_do_not_reach_the_shell() {
    let mut f = Fixture::new("modal");
    f.ready();
    f.click("terminal-screen");
    f.text("echo pd-should-not-run");
    // 줄바꿈이 있는 붙여넣기는 확인 창을 띄운다.
    f.harness.event(egui::Event::Paste("a\nb".into()));
    f.harness.run_steps(3);
    assert!(matches!(f.app().dialog, Some(Dialog::Confirm { .. })));
    f.key(Modifiers::NONE, Key::Enter); // 취소
    assert!(f.app().dialog.is_none());
    std::thread::sleep(Duration::from_millis(500));
    f.harness.run_steps(3);
    assert!(f.app().terminal.session().unwrap().state().idle, "Enter가 셸에 전달되었다");
}

#[test]
fn enter_in_a_text_box_does_not_open_the_selection() {
    let mut f = Fixture::new("enter");
    f.ready();
    let work = f.work.clone();
    // 열려도 안전하도록 폴더를 선택해 둔다.
    f.click("alpha");
    f.key(Modifiers::CTRL, Key::F);
    f.text("al");
    f.key(Modifiers::NONE, Key::Enter);
    assert!(paths::are_same(f.app().panes[0].path(), &work), "검색창의 Enter가 선택 항목을 열었다");

    f.app().panes[0].filter.clear();
    f.app().panes[0].refresh_view();
    f.step();
    f.click("alpha");
    let address = f.harness.get_all_by_value(&work).next().expect("주소창").rect().center();
    f.click_at(address, egui::PointerButton::Primary);
    f.key(Modifiers::NONE, Key::Enter);
    f.wait("주소창 이동", |a| !a.panes[0].loading);
    assert!(paths::are_same(f.app().panes[0].path(), &work), "주소창의 Enter가 선택 항목을 열었다");
}

#[test]
fn image_view_acts_on_the_picture_shown() {
    let mut f = Fixture::new("shown");
    f.ready();
    let work = PathBuf::from(f.work.clone());
    std::fs::copy(work.join("pic.png"), work.join("pic2.png")).unwrap();
    f.app().actions.push(Action::Refresh(0));
    f.wait("새 그림", |a| a.panes[0].rows.len() == 4 && !a.panes[0].loading);
    let shown = |f: &mut Fixture| {
        let pane = &f.app().panes[0];
        pane.selected_items().iter().map(|i| i.name.clone()).collect::<Vec<_>>()
    };

    // 목록에서 폴더를 고른 채 이미지 보기로 바꾸면 보이지 않는 폴더가 대상이 되면 안 된다.
    f.click("alpha");
    f.app().panes[0].image_mode = true;
    f.harness.run_steps(3);
    assert_eq!(shown(&mut f), ["pic.png"]);

    f.key(Modifiers::NONE, Key::ArrowDown);
    assert_eq!(shown(&mut f), ["pic2.png"]);

    // 정렬이 바뀌어도 같은 그림을 가리킨다.
    f.app().panes[0].sort = Some((pathdock::explorer::SortKey::Name, false));
    f.app().panes[0].refresh_view();
    f.harness.run_steps(3);
    assert_eq!(shown(&mut f), ["pic2.png"]);
    let pane = &f.app().panes[0];
    assert_eq!(pane.image_items()[pane.image_selected].name, "pic2.png");
}

#[test]
fn going_back_while_busy_drops_the_pending_move() {
    let mut f = Fixture::new("pending");
    f.ready();
    let work = f.work.clone();
    let alpha = paths::join(&work, "alpha");
    f.click("terminal-screen");
    f.text("Start-Sleep 3");
    f.key(Modifiers::NONE, Key::Enter);
    f.app().actions.push(Action::Navigate(0, alpha.clone()));
    f.wait("이동 보류", |a| a.terminal.session().is_some_and(|s| s.state().pending.is_some()));
    f.app().actions.push(Action::Navigate(0, work.clone()));
    f.wait("되돌아감", |a| paths::are_same(a.panes[0].path(), &work) && !a.panes[0].loading);
    f.wait("명령 종료", |a| a.terminal.session().is_some_and(|s| s.state().idle));
    std::thread::sleep(Duration::from_millis(1500));
    f.harness.run_steps(3);
    assert!(paths::are_same(&Fixture::cwd(f.app()), &work), "터미널만 이전 목적지로 갔다");
}

#[test]
fn late_recycle_bin_answer_keeps_the_open_dialog() {
    let mut f = Fixture::new("late");
    f.ready();
    f.app().dialog = Some(Dialog::confirm("t", "m", Action::Quit));
    f.app().recycle_info(Some((3, 10)));
    assert!(matches!(&f.app().dialog, Some(Dialog::Confirm { action: Action::Quit, .. })));
}

#[test]
fn shift_selection_follows_items_after_resort() {
    let mut f = Fixture::new("resort");
    f.ready();
    let pane = &mut f.app().panes[0];
    let at = |pane: &crate::pane::Pane, name: &str| (0..pane.view.len()).find(|i| pane.row_at(*i).unwrap().item.name == name).unwrap();
    let start = at(pane, "note.txt");
    pane.click(start, false, false);
    pane.sort = Some((pathdock::explorer::SortKey::Name, false));
    pane.refresh_view();
    let end = at(pane, "pic.png");
    pane.click(end, false, true);
    assert_eq!(pane.selected.iter().collect::<Vec<_>>(), ["note.txt", "pic.png"]);
}

/// 화면 확인용 그림을 만든다(화면 없이 렌더링).
/// `PATHDOCK_SHOTS=<폴더>`와 `PATHDOCK_SHOT_DIR=<보여 줄 폴더>`를 지정하고 `cargo test screenshots -- --ignored`.
#[test]
#[ignore]
fn screenshots() {
    let out = PathBuf::from(std::env::var("PATHDOCK_SHOTS").expect("PATHDOCK_SHOTS"));
    let demo = std::env::var("PATHDOCK_SHOT_DIR").expect("PATHDOCK_SHOT_DIR");
    let sub = paths::join(&demo, "src");
    let pics = paths::join(&demo, "pics");
    let shot = |name: &str, layout: &str, theme: &str, first: &str, act: &dyn Fn(&mut App)| {
        let dir = std::env::temp_dir().join(format!("pathdock-shot-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = serde_json::json!({
            "PanePaths": [first, sub, demo, sub], "LastPath": first, "Layout": layout, "Theme": theme, "Language": "ko",
            "Favorites": [{"Name": "demo", "Path": demo}],
        });
        std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
        loc::apply_code("ko");
        let service = SettingsService::new(&dir);
        let settings = service.load();
        let mut init = Some((settings, service, dir.clone()));
        let mut harness = Harness::builder().with_size(egui::vec2(1500.0, 920.0)).with_step_dt(0.02).with_accessibility_check(false).wgpu().build_ui_state(
            move |ui, app: &mut Option<App>| {
                if let Some((settings, service, data)) = init.take() {
                    *app = Some(App::new(ui.ctx().clone(), 0, settings, service, None, &data));
                    return;
                }
                let app = app.as_mut().unwrap();
                app.poll();
                app.draw(ui);
                app.run_actions();
            },
            None,
        );
        let run = |harness: &mut Harness<'static, Option<App>>, seconds: f32| {
            let start = Instant::now();
            while start.elapsed().as_secs_f32() < seconds {
                harness.step();
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        run(&mut harness, 2.5);
        act(harness.state_mut().as_mut().unwrap());
        run(&mut harness, 2.5);
        harness.render().expect("렌더링").save(out.join(format!("{name}.png"))).unwrap();
        harness.state_mut().take().unwrap().terminal.tabs.clear();
        let _ = std::fs::remove_dir_all(&dir);
    };
    shot("r_single", "Single", "Dark", &demo, &|_| {});
    shot("r_quad", "Quad", "Light", &demo, &|_| {});
    shot("r_dual", "Dual", "Dark", &demo, &|_| {});
    shot("r_image", "Single", "Dark", &pics, &|a| a.panes[0].image_mode = true);
    shot("r_settings", "Single", "Dark", &demo, &|a| a.actions.push(Action::OpenSettings));
    shot("r_cleanup", "Single", "Dark", &demo, &|a| a.actions.push(Action::OpenCleanup));
    shot("r_about", "Single", "Dark", &demo, &|a| a.actions.push(Action::OpenAbout));
    shot("r_confirm", "Single", "Light", &demo, &|a| {
        a.dialog = Some(Dialog::confirm("삭제", "'data.bin'을(를) 휴지통으로 보낼까요?", Action::Quit));
    });
}

#[test]
fn right_button_drag_does_not_move_files() {
    let mut f = Fixture::new("rdrag");
    f.ready();
    let work = PathBuf::from(f.work.clone());
    let (from, to) = (f.center("note.txt"), f.center("alpha"));
    // 이미 선택한 파일을 끄는 경우: 선택이 있어야 옮길 대상이 생긴다.
    for pressed in [true, false] {
        f.harness.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        f.step();
    }
    std::thread::sleep(Duration::from_millis(50));
    for _ in 0..20 {
        f.step(); // 두 번 누르기로 묶이지 않게 시간을 보낸다.
    }
    let button = egui::PointerButton::Secondary;
    let modifiers = Modifiers::NONE;
    f.harness.event(egui::Event::PointerMoved(from));
    f.harness.event(egui::Event::PointerButton { pos: from, button, pressed: true, modifiers });
    f.step();
    for t in [0.3, 0.6, 1.0] {
        f.harness.event(egui::Event::PointerMoved(from.lerp(to, t)));
        f.step();
    }
    f.harness.event(egui::Event::PointerButton { pos: to, button, pressed: false, modifiers });
    for _ in 0..30 {
        f.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(work.join("note.txt").is_file() && !work.join("alpha").join("note.txt").exists());
}

#[test]
fn folder_ending_in_a_dot_is_not_replaced_by_its_sibling() {
    let mut f = Fixture::new("dotnav");
    f.ready();
    let dotted = format!("{}.", paths::join(&f.work, "alpha"));
    let before = f.app().panes[0].path().to_string();
    f.app().actions.push(Action::Navigate(0, dotted));
    for _ in 0..30 {
        f.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(f.app().panes[0].path(), before);
}
