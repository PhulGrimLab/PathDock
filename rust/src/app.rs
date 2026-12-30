//! 앱 상태와 동작: 이동, 파일 작업, 터미널 동기화, 작업 스레드의 결과 처리.
//! 화면은 [`Action`]을 쌓고, 그린 뒤 여기서 한꺼번에 처리한다.
use crate::dialogs::{AboutState, CleanupMessage, CleanupState, Dialog, InputKind};
use crate::images::Previews;
use crate::pane::{Ancestor, Pane, Row};
use crate::style;
use crate::terminal_view::TerminalPanel;
use eframe::egui;
use pathdock::explorer::{self, DriveEntry, FolderSizeCache, FolderStats, Freshness};
use pathdock::paths::{Direction, SyncDecision, decide_sync};
use pathdock::settings::{AppSettings, ExplorerLayout, FavoriteEntry, PANE_COUNT, SettingsService, TerminalShell};
use pathdock::terminal::SessionEvent;
use pathdock::terminal::text::{join_paths, quote_path};
use pathdock::{fileops, loc, logger, paths, win};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Origin {
    /// 사용자가 연 것: 네트워크 위치면 로그인 창을 띄워 다시 시도한다.
    User,
    History(isize),
    /// 터미널이 이동해서 따라가는 것: 터미널에 되돌려 보내지 않는다.
    Sync,
    /// 같은 폴더 다시 읽기. true면 폴더 크기를 다시 계산한다.
    Reload(bool),
}

pub struct Listing {
    pub rows: Vec<Row>,
    pub ancestors: Vec<Ancestor>,
}

pub enum Msg {
    Listed { pane: usize, generation: u64, path: String, origin: Origin, result: io::Result<Listing>, select: Option<String> },
    Stats { pane: usize, generation: u64, name: String, stats: FolderStats },
    Drives(Vec<DriveEntry>),
    Usage(win::SystemUsage),
    ShowWindow,
    TransferDone { moving: bool, done: usize, errors: Vec<String>, cancelled: bool, clipboard: Option<u32>, dest: String, sources: Vec<String> },
    DeleteDone { errors: Vec<String>, paths: Vec<String> },
    RecycleInfo(Option<(u64, u64)>),
    RecycleEmptied(Result<(), String>),
    Cleanup(CleanupMessage),
}

#[derive(Clone)]
pub enum Action {
    Activate(usize),
    Navigate(usize, String),
    Back(usize),
    Forward(usize),
    Up(usize),
    Refresh(usize),
    Open(usize, String, bool),
    CopyFiles(usize, bool),
    Paste(usize),
    Drop { pane: usize, sources: Vec<String>, dest: String, ctrl: bool, shift: bool },
    CancelTransfer,
    Rename(usize),
    Delete(usize),
    DeleteConfirmed(Vec<String>),
    NewFolder(usize),
    ToggleHidden,
    OpenWith(String),
    ShowInExplorer(String),
    CopyPath(usize),
    CopyText(String),
    SendToTerminal(usize),
    Properties(String),
    SetLayout(ExplorerLayout),
    RegisterFavorite(usize),
    RenameFavorite(usize),
    MoveFavorite(usize, isize),
    ClearFavorite(usize),
    ResetFavorites,
    OpenKnown(String),
    /// 외부 프로그램으로 연다(관리자 권한을 넘기지 않는다).
    OpenAsUser(String),
    NewTab,
    CloseTab(usize),
    CloseTabConfirmed(usize),
    SelectTab(usize),
    ClearTerminal,
    SaveTerminal,
    PasteToTerminal(String),
    ToggleTerminal,
    ChangeShell(TerminalShell),
    Calculator,
    AskEmptyRecycleBin,
    EmptyRecycleBin,
    OpenCleanup,
    OpenSettings,
    OpenAbout,
    StartCleanup,
    ToggleTheme,
    Quit,
}

pub struct Transfer {
    pub moving: bool,
    pub started: Instant,
    pub done: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub cancel: Arc<AtomicBool>,
    pub pane: usize,
}

struct SizeJob {
    pane: usize,
    generation: u64,
    name: String,
    path: String,
    cancel: Arc<AtomicBool>,
}

pub struct App {
    pub ctx: egui::Context,
    pub hwnd: isize,
    pub settings: AppSettings,
    service: SettingsService,
    pub panes: [Pane; PANE_COUNT],
    pub active: usize,
    cache: Arc<FolderSizeCache>,
    size_jobs: Sender<SizeJob>,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub previews: Previews,
    pub drives: Vec<DriveEntry>,
    pub usage: Option<win::SystemUsage>,
    pub terminal: TerminalPanel,
    pub dialog: Option<Dialog>,
    pub settings_open: bool,
    pub cleanup: Option<CleanupState>,
    pub about: Option<AboutState>,
    pub info: Option<(String, bool, Instant)>,
    pub transfer: Option<Transfer>,
    pub actions: Vec<Action>,
    pub ctrl_seen: Instant,
    pub quit_confirmed: bool,
    /// 앱이 사는 동안 단일 실행 표시를 유지한다.
    _single: Option<win::SingleInstance>,
    logo: Option<egui::TextureHandle>,
    build_date: Option<String>,
}

fn depth(layout: ExplorerLayout) -> usize {
    match layout {
        ExplorerLayout::Quad => 0,
        ExplorerLayout::Dual => 1,
        ExplorerLayout::Single => 3,
    }
}

/// 작업 스레드에서: 목록, 캐시된 폴더 크기, 상위 폴더 열.
fn read_listing(path: &str, hidden: bool, ancestor_depth: usize, cache: &FolderSizeCache, force: bool) -> io::Result<Listing> {
    let rows = explorer::list(path, hidden)?
        .into_iter()
        .map(|item| {
            let (stats, stale) = match (item.is_dir, cache.lookup(&item.full_path)) {
                (true, Freshness::Fresh(s)) => (Some(s), force),
                (true, Freshness::Stale(s)) => (Some(s), true),
                _ => (None, false),
            };
            Row { item, stats, stale }
        })
        .collect();
    let mut ancestors = Vec::new();
    let mut child = path.to_string();
    while ancestors.len() < ancestor_depth {
        let Some(parent) = paths::parent(&child) else { break };
        ancestors.push(Ancestor { dirs: explorer::list_dirs(&parent, hidden), child: paths::leaf(&child).to_string(), path: parent.clone() });
        child = parent;
    }
    ancestors.reverse();
    Ok(Listing { rows, ancestors })
}

impl App {
    pub fn new(
        ctx: egui::Context,
        hwnd: isize,
        settings: AppSettings,
        service: SettingsService,
        single: Option<win::SingleInstance>,
        data_dir: &std::path::Path,
    ) -> Self {
        style::install_fonts(&ctx);
        style::apply(&ctx, settings.theme != "Light", settings.ui_font_size as f32);
        let (tx, rx) = channel();
        let cache = Arc::new(FolderSizeCache::new(Some(data_dir)));
        cache.load();

        let (size_jobs, size_queue) = channel::<SizeJob>();
        let size_queue = Arc::new(Mutex::new(size_queue));
        for _ in 0..2 {
            let (queue, tx, ctx, cache) = (size_queue.clone(), tx.clone(), ctx.clone(), cache.clone());
            std::thread::spawn(move || {
                lower_priority();
                loop {
                    let Ok(job) = queue.lock().unwrap().recv() else { break };
                    let Some(stats) = explorer::folder_stats(&job.path, &job.cancel) else { continue };
                    cache.store(&job.path, stats);
                    let _ = tx.send(Msg::Stats { pane: job.pane, generation: job.generation, name: job.name, stats });
                    ctx.request_repaint();
                }
            });
        }

        {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            win::start_monitor(move |usage| {
                let ok = tx.send(Msg::Usage(usage)).is_ok();
                ctx.request_repaint();
                ok
            });
        }
        if let Some(single) = &single {
            let (tx, ctx) = (tx.clone(), ctx.clone());
            single.listen(move || {
                let _ = tx.send(Msg::ShowWindow);
                // 최소화된 창은 다시 그리지 않으므로 여기서 직접 앞으로 가져온다.
                win::bring_to_front(hwnd);
                ctx.request_repaint();
            });
        }

        let active = settings.active_pane as usize;
        let active = if settings.layout == ExplorerLayout::Dual && active > 1 { 0 } else { active };
        let terminal = TerminalPanel::default();
        let mut app = Self {
            previews: Previews::new(&ctx),
            ctx,
            hwnd,
            settings,
            service,
            panes: Default::default(),
            active,
            cache,
            size_jobs,
            tx,
            rx,
            drives: Vec::new(),
            usage: None,
            terminal,
            dialog: None,
            settings_open: false,
            cleanup: None,
            about: None,
            info: None,
            transfer: None,
            actions: Vec::new(),
            ctrl_seen: Instant::now() - Duration::from_secs(60),
            quit_confirmed: false,
            logo: None,
            build_date: None,
            _single: single,
        };
        app.load_visible();
        let start = app.start_path(app.active);
        app.terminal.add_tab(start, app.settings.terminal_shell);
        app.refresh_drives();
        app
    }

    /// 저장해 둔 창 경로(없거나 응답이 없으면 사용자 폴더).
    fn start_path(&self, pane: usize) -> String {
        let saved = self
            .settings
            .pane_paths
            .get(pane)
            .filter(|p| !p.is_empty())
            .or_else(|| Some(&self.settings.last_path).filter(|p| !p.is_empty()));
        match saved.filter(|_| self.settings.start_at_last_path) {
            Some(p) if paths::dir_exists_with_timeout(p, Duration::from_secs(2)) => p.clone(),
            _ => win::user_profile(),
        }
    }

    /// 제목 표시줄의 로고(처음 쓸 때 한 번 만든다).
    pub fn logo(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        self.logo
            .get_or_insert_with(|| {
                let bytes = include_bytes!("../../src/PathDock.App/Assets/PathDock.png");
                let image = image::load_from_memory(bytes).map(|i| i.resize(32, 32, image::imageops::FilterType::Lanczos3).to_rgba8());
                let image = image.map_or_else(
                    |_| egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
                    |i| egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i),
                );
                ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
            })
            .clone()
    }

    /// 실행 파일을 만든 날짜(제목 표시줄의 "빌드").
    pub fn build_date(&mut self) -> String {
        self.build_date
            .get_or_insert_with(|| crate::dialogs::build_time().chars().take(10).collect())
            .clone()
    }

    pub fn visible_panes(&self) -> Vec<usize> {
        match self.settings.layout {
            ExplorerLayout::Single => vec![self.active],
            ExplorerLayout::Dual => vec![0, 1],
            ExplorerLayout::Quad => vec![0, 1, 2, 3],
        }
    }

    /// 보이는데 아직 읽지 않은 창을 읽는다.
    fn load_visible(&mut self) {
        for i in self.visible_panes() {
            if !self.panes[i].loaded_once {
                self.panes[i].loaded_once = true;
                let path = self.start_path(i);
                self.navigate(i, &path, Origin::User, None);
            }
        }
    }

    pub fn reload_visible(&mut self, force_sizes: bool) {
        for i in 0..PANE_COUNT {
            if !self.visible_panes().contains(&i) {
                self.panes[i].loaded_once = false;
                continue;
            }
            let path = self.panes[i].path().to_string();
            if !path.is_empty() {
                self.navigate(i, &path, Origin::Reload(force_sizes), None);
            }
        }
        self.load_visible();
    }

    pub fn navigate(&mut self, pane: usize, path: &str, origin: Origin, select: Option<String>) {
        // 정리(normalize)하면 끝의 점이 사라져 옆 폴더가 열린다.
        if let Err(e) = fileops::check_exact_path(path.trim_end_matches('\\')) {
            self.warn(e.to_string());
            return;
        }
        let p = &mut self.panes[pane];
        let Some(path) = paths::normalize(path) else {
            self.warn(loc::ts(format!("폴더를 열 수 없습니다: {path}"), format!("Cannot open the folder: {path}")));
            return;
        };
        p.generation += 1;
        p.loading = true;
        p.loaded_once = true;
        p.restart_jobs();
        if matches!(origin, Origin::User | Origin::Sync) {
            p.path_text = path.clone();
        }
        let generation = p.generation;
        let (tx, ctx, cache) = (self.tx.clone(), self.ctx.clone(), self.cache.clone());
        let (hidden, ancestor_depth, hwnd) = (self.settings.show_hidden_files, depth(self.settings.layout), self.hwnd);
        std::thread::spawn(move || {
            let force = matches!(origin, Origin::Reload(true));
            let mut result = read_listing(&path, hidden, ancestor_depth, &cache, force);
            if result.is_err() && origin == Origin::User && paths::is_network_path(&path) && win::network_logon(&path, hwnd) {
                result = read_listing(&path, hidden, ancestor_depth, &cache, force);
            }
            let _ = tx.send(Msg::Listed { pane, generation, path, origin, result, select });
            ctx.request_repaint();
        });
    }

    fn listed(&mut self, pane: usize, generation: u64, path: String, origin: Origin, result: io::Result<Listing>, select: Option<String>) {
        let p = &mut self.panes[pane];
        if generation != p.generation {
            return;
        }
        p.loading = false;
        let listing = match result {
            Ok(l) => l,
            Err(e) => {
                p.path_text = p.path().to_string();
                if p.history.current().is_none() {
                    // 처음부터 열 수 없으면 사용자 폴더로.
                    let home = win::user_profile();
                    if !paths::are_same(&path, &home) {
                        self.navigate(pane, &home, Origin::User, None);
                    }
                }
                let message = if e.kind() == io::ErrorKind::PermissionDenied {
                    loc::ts(format!("접근 권한이 없습니다: {path}"), format!("Access denied: {path}"))
                } else {
                    loc::ts(format!("폴더를 열 수 없습니다: {path}"), format!("Cannot open the folder: {path}"))
                };
                logger::warn(format!("{message}: {e}"));
                self.warn(message);
                return;
            }
        };
        let same = paths::are_same(p.path(), &path);
        match origin {
            Origin::History(delta) => p.history.step(delta),
            _ => {
                p.history.push(&path);
            }
        }
        p.path_text = path.clone();
        let jobs: Vec<SizeJob> = listing
            .rows
            .iter()
            .filter(|r| r.item.is_dir && (r.stats.is_none() || r.stale))
            .map(|r| SizeJob {
                pane,
                generation,
                name: r.item.name.clone(),
                path: r.item.full_path.clone(),
                cancel: p.cancel.clone(),
            })
            .collect();
        p.ancestors = listing.ancestors;
        p.set_listing(listing.rows, same);
        if let Some(select) = select {
            p.select_path(&select);
        }
        for job in jobs {
            let _ = self.size_jobs.send(job);
        }
        if !matches!(origin, Origin::Reload(_)) && !same {
            self.info = None;
            if pane == self.active && origin != Origin::Sync {
                self.sync_terminal();
            }
        }
    }

    /// 활성 창의 경로를 선택된 터미널 탭에 보낸다.
    pub fn sync_terminal(&mut self) {
        let path = self.panes[self.active].path().to_string();
        if path.is_empty() {
            return;
        }
        let Some(session) = self.terminal.session() else { return };
        let current = session.heading();
        session.cancel_pending(); // 새 목적지가 이전에 보류한 이동을 대신한다.
        match decide_sync(self.settings.sync_mode, Direction::ExplorerToTerminal, &path, false, current.as_deref()) {
            SyncDecision::Deliver(p) => {
                if session.can_cd(&p) {
                    session.request_cd(&p);
                } else {
                    self.warn(loc::t(
                        "이 경로는 터미널에 안전하게 보낼 수 없어 이동하지 않았습니다",
                        "This path cannot be sent to the terminal safely, so it did not change folder",
                    ));
                }
            }
            SyncDecision::Warn(m) => self.warn(m),
            SyncDecision::Ignore => {}
        }
    }

    fn follow_terminal(&mut self, path: &str, from_request: bool) {
        let current = self.panes[self.active].path().to_string();
        let current = Some(current.as_str()).filter(|c| !c.is_empty());
        match decide_sync(self.settings.sync_mode, Direction::TerminalToExplorer, path, from_request, current) {
            SyncDecision::Deliver(p) => self.navigate(self.active, &p, Origin::Sync, None),
            SyncDecision::Warn(m) => self.warn(m),
            SyncDecision::Ignore => {}
        }
    }

    pub fn success(&mut self, message: impl Into<String>) {
        self.info = Some((message.into(), false, Instant::now() + Duration::from_secs(5)));
    }

    pub fn warn(&mut self, message: impl Into<String>) {
        self.info = Some((message.into(), true, Instant::now() + Duration::from_secs(10)));
    }

    pub fn save_settings(&mut self) {
        self.settings.active_pane = self.active as i64;
        let current = &self.settings.pane_paths;
        self.settings.pane_paths = (0..PANE_COUNT)
            .map(|i| match self.panes[i].path() {
                "" => current.get(i).cloned().unwrap_or_default(),
                p => p.to_string(),
            })
            .collect();
        let last = self.panes[self.active].path();
        if !last.is_empty() {
            self.settings.last_path = last.to_string();
        }
        self.service.save(&self.settings);
    }

    pub fn refresh_drives(&self) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Drives(explorer::list_drives()));
            ctx.request_repaint();
        });
    }

    /// 작업 스레드 결과와 터미널 신호를 처리한다.
    pub fn poll(&mut self) {
        self.previews.poll(&self.ctx);
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Listed { pane, generation, path, origin, result, select } => {
                    self.listed(pane, generation, path, origin, result, select);
                }
                Msg::Stats { pane, generation, name, stats } => {
                    let p = &mut self.panes[pane];
                    if p.generation == generation
                        && let Some(row) = p.rows.iter_mut().find(|r| r.item.name == name)
                    {
                        row.stats = Some(stats);
                        row.stale = false;
                        if matches!(p.sort, Some((explorer::SortKey::Size, _))) {
                            p.refresh_view();
                        }
                    }
                }
                Msg::Drives(d) => self.drives = d,
                Msg::Usage(u) => self.usage = Some(u),
                Msg::ShowWindow => {
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Msg::TransferDone { moving, done, errors, cancelled, clipboard, dest, sources } => {
                    self.transfer = None;
                    // 그 사이 다른 것을 복사했으면 건드리지 않는다.
                    if clipboard == Some(win::clipboard_sequence()) && moving && errors.is_empty() && !cancelled {
                        win::clear_clipboard();
                    }
                    self.cache.invalidate_with_ancestors(&dest);
                    sources.iter().for_each(|s| self.cache.invalidate_with_ancestors(s));
                    if let Some(first) = errors.first() {
                        let n = errors.len();
                        self.warn(loc::ts(format!("붙여넣기 실패 {n}건 - {first}"), format!("{n} item(s) failed - {first}")));
                    } else if cancelled {
                        self.warn(loc::ts(
                            format!("취소했습니다(완료된 {done}개는 그대로 남아 있습니다)"),
                            format!("Cancelled ({done} finished item(s) were kept)"),
                        ));
                    } else if moving {
                        self.success(loc::t("이동을 마쳤습니다", "Move finished"));
                    } else {
                        self.success(loc::t("복사를 마쳤습니다", "Copy finished"));
                    }
                    self.reload_visible(false);
                    self.refresh_drives();
                }
                Msg::DeleteDone { errors, paths } => {
                    paths.iter().for_each(|p| self.cache.invalidate_with_ancestors(p));
                    if let Some(first) = errors.first() {
                        self.warn(first.clone());
                    }
                    self.reload_visible(false);
                    self.refresh_drives();
                }
                Msg::RecycleInfo(info) => self.recycle_info(info),
                Msg::RecycleEmptied(r) => match r {
                    Ok(()) => {
                        self.success(loc::t("휴지통을 비웠습니다.", "The Recycle Bin was emptied."));
                        self.refresh_drives();
                    }
                    Err(e) => self.warn(e),
                },
                Msg::Cleanup(m) => self.cleanup_message(m),
            }
        }
        let events = self.terminal.take_events();
        for (selected, event) in events {
            match event {
                SessionEvent::Cwd { path, from_request } if selected => self.follow_terminal(&path, from_request),
                SessionEvent::Cwd { .. } | SessionEvent::Idle(_) | SessionEvent::Exited(_) => {}
            }
        }
        if self.info.as_ref().is_some_and(|i| i.2 <= Instant::now()) {
            self.info = None;
        }
    }

    fn transfer(&mut self, pane: usize, sources: Vec<String>, dest: String, moving: bool, clipboard: Option<u32>) {
        if self.transfer.is_some() {
            self.warn(loc::t(
                "다른 복사/이동 작업이 진행 중입니다. 끝난 뒤에 다시 시도하세요",
                "Another copy/move is in progress. Try again after it finishes",
            ));
            return;
        }
        let t = Transfer {
            moving,
            started: Instant::now(),
            done: Arc::default(),
            total: Arc::default(),
            cancel: Arc::default(),
            pane,
        };
        let (done_bytes, total_bytes, cancel) = (t.done.clone(), t.total.clone(), t.cancel.clone());
        self.transfer = Some(t);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            total_bytes.store(sources.iter().map(|s| fileops::measure_bytes(s, &cancel)).sum(), Ordering::Relaxed);
            let (mut done, mut errors, mut cancelled) = (0, Vec::new(), false);
            let mut last_paint = Instant::now();
            for source in &sources {
                let size = fileops::measure_bytes(source, &cancel);
                let before = done_bytes.load(Ordering::Relaxed);
                let mut progress = |n| {
                    done_bytes.fetch_add(n, Ordering::Relaxed);
                    if last_paint.elapsed() > Duration::from_millis(100) {
                        last_paint = Instant::now();
                        ctx.request_repaint();
                    }
                };
                let result = if moving {
                    fileops::move_into(source, &dest, &mut progress, &cancel)
                } else {
                    fileops::copy_into(source, &dest, &mut progress, &cancel)
                };
                match result {
                    Ok(_) => done += 1,
                    Err(e) if fileops::is_cancelled(&e) => {
                        cancelled = true;
                        break;
                    }
                    Err(e) => errors.push(format!("{}: {e}", paths::leaf(source))),
                }
                // 같은 드라이브 이동처럼 진행 신호가 없는 항목도 막대를 채운다.
                done_bytes.store(before + size, Ordering::Relaxed);
            }
            errors.iter().for_each(|e| logger::warn(format!("복사/이동 실패: {e}")));
            let _ = tx.send(Msg::TransferDone { moving, done, errors, cancelled, clipboard, dest, sources });
            ctx.request_repaint();
        });
    }

    /// 휴지통 조회 결과로 확인 창을 띄운다. 늦게 도착해도 열려 있는 창은 바꾸지 않는다.
    pub(crate) fn recycle_info(&mut self, info: Option<(u64, u64)>) {
        if self.dialog.is_some() || self.settings_open || self.cleanup.is_some() || self.about.is_some() {
            self.warn(loc::t("다른 창이 열려 있어 휴지통 비우기를 취소했습니다.", "Emptying the Recycle Bin was cancelled because another window is open."));
            return;
        }
        match info {
            Some((0, _)) => self.success(loc::t("휴지통이 이미 비어 있습니다.", "The Recycle Bin is already empty.")),
            info => {
                let what = info.map_or_else(
                    || loc::t("휴지통의 항목", "the items in the Recycle Bin").to_string(),
                    |(n, bytes)| {
                        let (n, size) = (explorer::group_digits(n), explorer::format_size(bytes));
                        loc::ts(format!("휴지통의 {n}개 항목({size})"), format!("{n} item(s) ({size}) in the Recycle Bin"))
                    },
                );
                self.dialog = Some(Dialog::confirm(
                    loc::t("휴지통 비우기", "Empty Recycle Bin"),
                    loc::ts(
                        format!("{what}을 영구 삭제합니다. 되돌릴 수 없습니다. 계속할까요?"),
                        format!("Permanently delete {what}? This cannot be undone."),
                    ),
                    Action::EmptyRecycleBin,
                ));
            }
        }
    }

    fn open_item(&mut self, pane: usize, path: &str, is_dir: bool) {
        if is_dir {
            self.navigate(pane, path, Origin::User, None);
        } else if let Err(e) = fileops::check_exact_path(path) {
            self.warn(e.to_string());
        } else if win::open_file(path, "open") == win::LaunchResult::Failed {
            let name = paths::leaf(path);
            self.warn(loc::ts(
                format!("파일을 열 수 없습니다: {name} (연결된 프로그램이 없거나 일반 권한으로 실행할 수 없습니다)"),
                format!("Cannot open the file: {name} (no associated program, or it cannot be run without elevation)"),
            ));
        }
    }

    pub fn run_actions(&mut self) {
        while !self.actions.is_empty() {
            for action in std::mem::take(&mut self.actions) {
                self.run(action);
            }
        }
    }

    fn run(&mut self, action: Action) {
        match action {
            Action::Activate(i) => {
                if self.active != i {
                    self.active = i;
                    self.sync_terminal();
                }
            }
            Action::Navigate(i, path) => self.navigate(i, &path, Origin::User, None),
            Action::Back(i) | Action::Forward(i) => {
                let delta = if matches!(action, Action::Back(_)) { -1 } else { 1 };
                if let Some(p) = self.panes[i].history.peek(delta).map(str::to_string) {
                    self.navigate(i, &p, Origin::History(delta), None);
                }
            }
            Action::Up(i) => {
                let current = self.panes[i].path().to_string();
                if let Some(parent) = paths::parent(&current) {
                    self.navigate(i, &parent, Origin::User, Some(current));
                }
            }
            Action::Refresh(i) => {
                let path = self.panes[i].path().to_string();
                if !path.is_empty() {
                    self.navigate(i, &path, Origin::Reload(true), None);
                    self.refresh_drives();
                }
            }
            Action::Open(i, path, is_dir) => self.open_item(i, &path, is_dir),
            Action::CopyFiles(i, cut) => {
                let files = self.panes[i].selected_paths();
                if files.is_empty() {
                    return;
                }
                match win::set_clipboard_files(&files, cut) {
                    Ok(()) => {
                        let n = files.len();
                        self.success(if cut {
                            loc::ts(format!("{n}개를 잘라냈습니다"), format!("Cut {n} item(s)"))
                        } else {
                            loc::ts(format!("{n}개를 복사했습니다"), format!("Copied {n} item(s)"))
                        });
                    }
                    Err(_) => self.warn(loc::t("클립보드를 사용할 수 없습니다. 잠시 후 다시 시도하세요.", "The clipboard is busy. Try again.")),
                }
            }
            Action::Paste(i) => {
                let dest = self.panes[i].path().to_string();
                let sequence = win::clipboard_sequence();
                if let Some((files, cut)) = win::clipboard_files().filter(|_| !dest.is_empty()) {
                    self.transfer(i, files, dest, cut, Some(sequence));
                }
            }
            Action::Drop { pane, sources, dest, ctrl, shift } => {
                match fileops::decide_drop(&sources, &dest, ctrl, shift) {
                    fileops::DropEffect::None => {}
                    effect => self.transfer(pane, sources, dest, effect == fileops::DropEffect::Move, None),
                }
            }
            Action::CancelTransfer => {
                if let Some(t) = &self.transfer {
                    t.cancel.store(true, Ordering::Relaxed);
                }
            }
            Action::Rename(i) => {
                if let [item] = self.panes[i].selected_items().as_slice() {
                    let (path, name, is_dir) = (item.full_path.clone(), item.name.clone(), item.is_dir);
                    self.dialog = Some(Dialog::input(
                        loc::t("이름 변경", "Rename"),
                        loc::t("새 이름을 입력하세요.", "Enter a new name."),
                        name,
                        InputKind::Rename { pane: i, path, is_dir },
                    ));
                }
            }
            Action::NewFolder(i) => {
                let parent = self.panes[i].path().to_string();
                if !parent.is_empty() {
                    let name = fileops::suggest_new_folder_name(&parent);
                    self.dialog = Some(Dialog::input(
                        loc::t("새 폴더", "New folder"),
                        loc::t("새 폴더 이름을 입력하세요.", "Enter a name for the new folder."),
                        name,
                        InputKind::NewFolder { pane: i, parent },
                    ));
                }
            }
            Action::Delete(i) => {
                let items = self.panes[i].selected_paths();
                if items.is_empty() {
                    return;
                }
                let what = if items.len() == 1 {
                    format!("'{}'", paths::leaf(&items[0]))
                } else {
                    loc::ts(format!("선택한 {}개 항목", items.len()), format!("the {} selected items", items.len()))
                };
                let recycle = items.iter().all(|p| fileops::uses_recycle_bin(p));
                let message = if recycle {
                    loc::ts(format!("{what}을(를) 휴지통으로 보낼까요?"), format!("Move {what} to the Recycle Bin?"))
                } else {
                    loc::ts(
                        format!("{what}은(는) 휴지통을 쓸 수 없는 위치입니다. 영구 삭제될 수 있습니다. 계속할까요?"),
                        format!("{what} is in a location without a Recycle Bin and may be deleted permanently. Continue?"),
                    )
                };
                self.dialog = Some(Dialog::confirm(
                    loc::t("삭제 확인", "Confirm delete"),
                    message,
                    Action::DeleteConfirmed(items),
                ));
            }
            Action::DeleteConfirmed(items) => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let errors = items
                        .iter()
                        .filter_map(|p| fileops::delete_to_recycle_bin(p).err().map(|e| format!("{}: {e}", paths::leaf(p))))
                        .collect();
                    let _ = tx.send(Msg::DeleteDone { errors, paths: items });
                    ctx.request_repaint();
                });
            }
            Action::ToggleHidden => {
                self.settings.show_hidden_files = !self.settings.show_hidden_files;
                self.save_settings();
                self.reload_visible(false);
            }
            Action::OpenWith(path) => {
                if win::open_file(&path, "openas") == win::LaunchResult::Failed {
                    self.warn(loc::t("연결 프로그램 창을 열 수 없습니다.", "Cannot open the \"Open with\" window."));
                }
            }
            Action::ShowInExplorer(path) => {
                win::show_in_explorer(&path);
            }
            Action::Properties(path) => {
                if win::shell_execute(&path, None, None, Some("properties")) == win::LaunchResult::Failed {
                    self.warn(loc::t("속성 창을 열 수 없습니다.", "Cannot open the properties window."));
                }
            }
            Action::CopyPath(i) => {
                let mut list = self.panes[i].selected_paths();
                if list.is_empty() {
                    list = vec![self.panes[i].path().to_string()];
                }
                let n = list.len();
                if win::set_clipboard_text(&list.join("\r\n")).is_ok() {
                    self.success(if n == 1 {
                        loc::t("경로를 복사했습니다", "Path copied").to_string()
                    } else {
                        loc::ts(format!("경로 {n}개를 복사했습니다"), format!("{n} paths copied"))
                    });
                }
            }
            Action::CopyText(text) => {
                if win::set_clipboard_text(&text).is_err() {
                    self.warn(loc::t("클립보드를 사용할 수 없습니다. 잠시 후 다시 시도하세요.", "The clipboard is busy. Try again."));
                }
            }
            Action::SendToTerminal(i) => {
                let files = self.panes[i].selected_paths();
                let Some(tab) = self.terminal.tabs.get(self.terminal.selected) else { return };
                if tab.exited.is_some() {
                    self.warn(loc::t("터미널이 종료되어 경로를 입력할 수 없습니다", "The terminal has exited; the path cannot be typed"));
                } else if let Some(session) = &tab.session {
                    let text = join_paths(&files, tab.shell);
                    let skipped = files.iter().any(|f| quote_path(f, tab.shell).is_none());
                    if !text.is_empty() {
                        session.send_input(&text);
                        self.terminal.focus_requested = true;
                    }
                    if skipped {
                        self.warn(loc::t(
                            "안전하게 입력할 수 없는 경로는 터미널에 넣지 않았습니다",
                            "Paths that cannot be typed safely were left out",
                        ));
                    }
                }
            }
            Action::SetLayout(layout) => {
                self.settings.layout = layout;
                if layout == ExplorerLayout::Dual && self.active > 1 {
                    self.active = 0;
                    self.sync_terminal();
                }
                self.save_settings();
                self.reload_visible(false);
            }
            Action::RegisterFavorite(slot) => {
                let path = self.panes[self.active].path().to_string();
                if path.is_empty() {
                    return;
                }
                let favorites = &mut self.settings.favorites;
                if favorites.len() <= slot {
                    favorites.resize(slot + 1, FavoriteEntry::default());
                }
                let leaf = paths::leaf(path.trim_end_matches('\\'));
                let name = if leaf.is_empty() { path.clone() } else { leaf.to_string() };
                favorites[slot] = FavoriteEntry { name, path };
                self.save_settings();
            }
            Action::RenameFavorite(slot) => {
                if let Some(f) = self.settings.favorites.get(slot) {
                    self.dialog = Some(Dialog::input(
                        loc::t("즐겨찾기 이름 바꾸기", "Rename favorite"),
                        loc::t("새 이름을 입력하세요.", "Enter a new name."),
                        f.name.clone(),
                        InputKind::Favorite(slot),
                    ));
                }
            }
            Action::MoveFavorite(slot, delta) => {
                let Some(other) = slot.checked_add_signed(delta).filter(|o| *o < pathdock::settings::MAX_FAVORITES) else { return };
                let favorites = &mut self.settings.favorites;
                if favorites.len() <= slot.max(other) {
                    favorites.resize(slot.max(other) + 1, FavoriteEntry::default());
                }
                favorites.swap(slot, other);
                self.save_settings();
            }
            Action::ClearFavorite(slot) => {
                if let Some(f) = self.settings.favorites.get_mut(slot) {
                    *f = FavoriteEntry::default();
                    self.save_settings();
                }
            }
            Action::ResetFavorites => {
                self.settings.favorites.clear();
                self.save_settings();
            }
            Action::OpenAsUser(target) => {
                if win::open_as_user(&target) == win::LaunchResult::Failed {
                    self.warn(loc::ts(format!("열 수 없습니다: {target}"), format!("Cannot open: {target}")));
                }
            }
            Action::OpenKnown(path) => self.navigate(self.active, &path, Origin::User, None),
            Action::NewTab => {
                let dir = self.panes[self.active].path().to_string();
                let dir = if dir.is_empty() { win::user_profile() } else { dir };
                if !self.terminal.add_tab(dir, self.settings.terminal_shell) {
                    self.warn(loc::t("탭은 최대 8개까지 열 수 있습니다.", "You can open up to 8 tabs."));
                }
            }
            Action::CloseTab(i) => {
                if self.terminal.tabs.get(i).is_some_and(|t| t.is_running()) {
                    self.dialog = Some(Dialog::confirm(
                        loc::t("터미널 탭 닫기", "Close terminal tab"),
                        loc::t(
                            "이 탭에서 명령이 실행 중입니다. 닫으면 그 작업이 끝납니다. 닫을까요?",
                            "A command is running in this tab. Closing the tab ends it. Close it?",
                        ),
                        Action::CloseTabConfirmed(i),
                    ));
                } else {
                    self.run(Action::CloseTabConfirmed(i));
                }
            }
            Action::CloseTabConfirmed(i) => {
                self.terminal.close_tab(i);
                if self.terminal.tabs.is_empty() {
                    self.run(Action::NewTab);
                } else {
                    self.follow_selected_tab();
                }
            }
            Action::SelectTab(i) => {
                if i < self.terminal.tabs.len() && i != self.terminal.selected {
                    self.terminal.selected = i;
                    self.terminal.focus_requested = true;
                    self.follow_selected_tab();
                }
            }
            Action::ClearTerminal => {
                if let Some(s) = self.terminal.session() {
                    s.clear_screen();
                }
            }
            Action::SaveTerminal => self.save_terminal(),
            Action::PasteToTerminal(text) => {
                if let Some(s) = self.terminal.session() {
                    s.send_input(&text);
                    self.terminal.after_input();
                }
            }
            Action::ToggleTerminal => {
                self.settings.terminal_collapsed = !self.settings.terminal_collapsed;
                self.save_settings();
            }
            Action::ChangeShell(shell) => {
                self.settings.terminal_shell = shell;
                self.save_settings();
                let fallback = self.panes[self.active].path().to_string();
                self.terminal.restart_selected(shell, fallback);
            }
            Action::Calculator => win::open_calculator(),
            Action::AskEmptyRecycleBin => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::RecycleInfo(win::recycle_bin_query()));
                    ctx.request_repaint();
                });
            }
            Action::EmptyRecycleBin => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::RecycleEmptied(win::recycle_bin_empty().map_err(|e| e.to_string())));
                    ctx.request_repaint();
                });
            }
            Action::OpenCleanup => self.open_cleanup(),
            Action::OpenSettings => self.settings_open = true,
            Action::OpenAbout => self.about = Some(AboutState::new()),
            Action::StartCleanup => self.run_cleanup(),
            Action::ToggleTheme => {
                let light = self.settings.theme != "Light";
                self.settings.theme = if light { "Light" } else { "Dark" }.into();
                style::apply(&self.ctx, !light, self.settings.ui_font_size as f32);
                self.save_settings();
            }
            Action::Quit => {
                self.quit_confirmed = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// 탭을 바꾸면 탐색기가 그 탭의 경로를 따라간다.
    fn follow_selected_tab(&mut self) {
        let cwd = self.terminal.session().and_then(|s| s.state().cwd.clone());
        if let Some(cwd) = cwd {
            self.follow_terminal(&cwd, false);
        }
    }

    fn save_terminal(&mut self) {
        let Some(session) = self.terminal.session() else { return };
        let text = session.state().screen.all_text();
        let documents = paths::join(&win::user_profile(), "Documents");
        let name = format!("terminal-{}.txt", win::file_stamp());
        let Some(file) = win::save_file_dialog(self.hwnd, &name, &documents) else { return };
        let body = format!("\u{FEFF}{}", text.replace('\n', "\r\n"));
        match std::fs::write(&file, body) {
            Ok(()) => self.success(loc::ts(format!("저장했습니다: {file}"), format!("Saved: {file}"))),
            Err(e) => self.warn(loc::ts(format!("저장하지 못했습니다: {e}"), format!("Could not save: {e}"))),
        }
    }

    /// 종료 직전: 설정과 캐시를 저장하고 셸을 끝낸다.
    pub fn shutdown(&mut self) {
        self.save_settings();
        self.panes.iter().for_each(|p| p.cancel.store(true, Ordering::Relaxed));
        // 복사 중이면 취소하고, 반쯤 만든 결과가 지워질 때까지 잠깐 기다린다.
        if let Some(t) = &self.transfer {
            t.cancel.store(true, Ordering::Relaxed);
            let deadline = Instant::now() + Duration::from_secs(5);
            while let Ok(msg) = self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                if matches!(msg, Msg::TransferDone { .. }) {
                    break;
                }
            }
        }
        self.cache.save();
        self.terminal.tabs.clear();
        logger::info("종료");
    }
}

fn lower_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

pub fn window_handle(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}
