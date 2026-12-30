//! 설정(settings.json). 형식(PascalCase 키, 열거형은 문자열)은 C#판과 같다.
//! C#판과 같이 쓰면 서로 덮어쓰므로 데이터 폴더는 따로(%APPDATA%\PathDock.Rust) 두고, 처음 실행 때만 C#판 설정을 읽어 온다.
use windows::Win32::UI::Shell::FOLDERID_RoamingAppData;
use crate::{logger, paths};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const MAX_FAVORITES: usize = 10;
pub const PANE_COUNT: usize = 4;
pub const DEFAULT_QUAD_EXPLORER_RATIO: f64 = 0.78;
pub const DEFAULT_UI_FONT_SIZE: f64 = 12.0;
pub const MIN_UI_FONT_SIZE: f64 = 10.0;
pub const MAX_UI_FONT_SIZE: f64 = 20.0;
pub const DEFAULT_TERMINAL_FONT_SIZE: f64 = 14.0;
pub const MIN_TERMINAL_FONT_SIZE: f64 = 10.0;
pub const MAX_TERMINAL_FONT_SIZE: f64 = 28.0;
pub const DEFAULT_TERMINAL_THEME: &str = "Campbell";

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default, rename_all = "PascalCase")]
pub struct FavoriteEntry {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum SyncMode {
    #[default]
    Bidirectional,
    ExplorerToTerminal,
    TerminalToExplorer,
    Off,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum ExplorerLayout {
    Quad,
    Dual,
    #[default]
    Single,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum TerminalShell {
    #[default]
    PowerShell,
    CommandPrompt,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(default, rename_all = "PascalCase")]
pub struct AppSettings {
    pub favorites: Vec<FavoriteEntry>,
    pub sync_mode: SyncMode,
    pub last_path: String,
    pub layout: ExplorerLayout,
    pub pane_paths: Vec<String>,
    pub active_pane: i64,
    pub window_left: Option<f64>,
    pub window_top: Option<f64>,
    pub window_width: f64,
    pub window_height: f64,
    pub window_maximized: bool,
    pub explorer_ratio: f64,
    pub quad_explorer_ratio: f64,
    pub theme: String,
    pub ui_font_size: f64,
    pub terminal_font_size: f64,
    pub terminal_theme: String,
    pub terminal_foreground: String,
    pub terminal_background: String,
    pub start_at_last_path: bool,
    pub show_hidden_files: bool,
    pub terminal_shell: TerminalShell,
    pub language: String,
    pub terminal_collapsed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            favorites: Vec::new(),
            sync_mode: SyncMode::default(),
            last_path: String::new(),
            layout: ExplorerLayout::default(),
            pane_paths: Vec::new(),
            active_pane: 0,
            window_left: None,
            window_top: None,
            window_width: 1100.0,
            window_height: 750.0,
            window_maximized: false,
            explorer_ratio: 0.6,
            quad_explorer_ratio: DEFAULT_QUAD_EXPLORER_RATIO,
            theme: "Dark".into(),
            ui_font_size: DEFAULT_UI_FONT_SIZE,
            terminal_font_size: DEFAULT_TERMINAL_FONT_SIZE,
            terminal_theme: DEFAULT_TERMINAL_THEME.into(),
            terminal_foreground: String::new(),
            terminal_background: String::new(),
            start_at_last_path: true,
            show_hidden_files: false,
            terminal_shell: TerminalShell::default(),
            language: String::new(),
            terminal_collapsed: false,
        }
    }
}

fn within(v: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if v.is_finite() { v.clamp(min, max) } else { fallback }
}

impl AppSettings {
    /// 손으로 고친 값이나 손상된 값을 안전한 범위로 맞춘다.
    pub fn sanitize(mut self) -> Self {
        self.favorites.truncate(MAX_FAVORITES);
        self.pane_paths.truncate(PANE_COUNT);
        self.active_pane = self.active_pane.clamp(0, PANE_COUNT as i64 - 1);
        self.window_width = within(self.window_width, 200.0, 20000.0, 1100.0);
        self.window_height = within(self.window_height, 150.0, 20000.0, 750.0);
        self.window_left = self.window_left.filter(|v| v.abs() <= 100000.0);
        self.window_top = self.window_top.filter(|v| v.abs() <= 100000.0);
        self.explorer_ratio = within(self.explorer_ratio, 0.0, 1.0, 0.6);
        self.quad_explorer_ratio = within(self.quad_explorer_ratio, 0.0, 1.0, DEFAULT_QUAD_EXPLORER_RATIO);
        self.ui_font_size = within(self.ui_font_size, MIN_UI_FONT_SIZE, MAX_UI_FONT_SIZE, DEFAULT_UI_FONT_SIZE);
        self.terminal_font_size = within(
            self.terminal_font_size,
            MIN_TERMINAL_FONT_SIZE,
            MAX_TERMINAL_FONT_SIZE,
            DEFAULT_TERMINAL_FONT_SIZE,
        );
        self
    }
}

/// JSON의 null 값은 "없음"으로 보고 기본값을 쓴다.
fn strip_nulls(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(strip_nulls);
        }
        serde_json::Value::Array(a) => {
            a.retain(|v| !v.is_null());
            a.iter_mut().for_each(strip_nulls);
        }
        _ => {}
    }
}

fn parse(text: &str) -> Result<AppSettings, serde_json::Error> {
    let mut v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    strip_nulls(&mut v);
    Ok(serde_json::from_value::<AppSettings>(v)?.sanitize())
}

/// 데이터 폴더. 일반 권한으로 실행할 때는 PATHDOCK_DATA_DIR로 바꿀 수 있다.
pub fn data_dir() -> PathBuf {
    choose_data_dir(data_dir_override(crate::win::is_elevated()), appdata())
}

/// 관리자 권한이면 무시한다. 일반 권한이 사용자 환경 변수로 쓰기 위치를 바꿀 수 있기 때문이다.
fn data_dir_override(elevated: bool) -> Option<PathBuf> {
    let value = std::env::var("PATHDOCK_DATA_DIR").ok().filter(|v| !v.trim().is_empty())?;
    (!elevated).then(|| PathBuf::from(value))
}

fn choose_data_dir(over: Option<PathBuf>, appdata: PathBuf) -> PathBuf {
    over.unwrap_or_else(|| appdata.join("PathDock.Rust"))
}

fn appdata() -> PathBuf {
    let from_env = || std::env::var_os("APPDATA").map(PathBuf::from);
    let known = || crate::win::known_folder(&FOLDERID_RoamingAppData).map(PathBuf::from);
    let found = if crate::win::is_elevated() { known() } else { from_env() };
    found.unwrap_or_else(|| PathBuf::from("."))
}

pub struct SettingsService {
    file: PathBuf,
    /// 처음 실행 때 읽어 올 C#판 설정(읽기만 한다). 데이터 폴더를 환경 변수로 지정했으면 없음.
    import_from: Option<PathBuf>,
}

impl SettingsService {
    pub fn new(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let import_from = data_dir_override(crate::win::is_elevated())
            .is_none()
            .then(|| appdata().join("PathDock").join("settings.json"));
        Self { file: dir.join("settings.json"), import_from }
    }

    pub fn load(&self) -> AppSettings {
        if !self.file.exists() {
            if let Some(old) = &self.import_from
                && let Ok(text) = std::fs::read_to_string(old)
                && let Ok(s) = parse(&text)
            {
                logger::info(format!("C#판 설정을 읽어 왔습니다: {}", old.display()));
                return s;
            }
            return AppSettings::default();
        }
        match std::fs::read_to_string(&self.file) {
            Ok(text) => parse(&text).unwrap_or_else(|e| {
                logger::warn(format!("설정 로드 실패, 기본값 사용: {e}"));
                let bad = self.file.with_extension("json.bad");
                if std::fs::copy(&self.file, &bad).is_ok() {
                    logger::warn(format!("손상된 설정 파일을 보관했습니다: {}", bad.display()));
                }
                AppSettings::default()
            }),
            Err(e) => {
                logger::warn(format!("설정 로드 실패, 기본값 사용: {e}"));
                AppSettings::default()
            }
        }
    }

    pub fn save(&self, settings: &AppSettings) {
        let result = serde_json::to_string_pretty(settings)
            .map_err(std::io::Error::other)
            .and_then(|json| paths::write_atomic(&self.file, &json));
        if let Err(e) = result {
            logger::warn(format!("설정 저장 실패: {e}"));
        }
    }
}

/// 데이터 폴더마다 다른 단일 실행 이름(대문자 전체 경로의 SHA-256 앞 8바이트).
pub fn single_instance_name(dir: &Path) -> String {
    let full = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let text = full.to_string_lossy().trim_end_matches(['\\', '/']).to_uppercase();
    Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02X}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_csharp_format() {
        let json = r#"{"Favorites":[{"Name":"a","Path":"C:\\a"},null],"SyncMode":"Off","Layout":"Quad","ActivePane":9,
                       "WindowLeft":null,"TerminalShell":"CommandPrompt","LastPath":null,"UiFontSize":99,"Unknown":1}"#;
        let s = parse(json).unwrap();
        assert_eq!(s.favorites.len(), 1);
        assert_eq!(s.sync_mode, SyncMode::Off);
        assert_eq!(s.layout, ExplorerLayout::Quad);
        assert_eq!(s.active_pane, 3);
        assert_eq!(s.terminal_shell, TerminalShell::CommandPrompt);
        assert_eq!(s.ui_font_size, MAX_UI_FONT_SIZE);
        assert!(s.start_at_last_path);
        let out = serde_json::to_string(&s).unwrap();
        assert!(out.contains("\"SyncMode\":\"Off\""));
    }

    #[test]
    fn corrupt_file_is_backed_up() {
        let dir = crate::paths::tests::temp_dir("settings");
        std::fs::write(dir.join("settings.json"), "{ not json").unwrap();
        let mut service = SettingsService::new(&dir);
        service.import_from = None;
        assert_eq!(service.load().window_width, 1100.0);
        assert!(dir.join("settings.json.bad").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn instance_name_ignores_case_and_trailing_separator() {
        assert_eq!(single_instance_name(Path::new(r"C:\Data\")), single_instance_name(Path::new(r"c:\data")));
    }
}

#[cfg(test)]
mod data_dir_tests {
    use super::*;

    #[test]
    fn elevated_process_ignores_the_data_folder_variable() {
        // 다른 테스트가 쓰지 않는 값만 넣고 바로 지운다.
        // SAFETY: 이 변수를 읽는 테스트는 이것뿐이다.
        unsafe { std::env::set_var("PATHDOCK_DATA_DIR", r"C:\elsewhere") };
        assert_eq!(data_dir_override(false), Some(PathBuf::from(r"C:\elsewhere")));
        assert_eq!(data_dir_override(true), None);
        unsafe { std::env::remove_var("PATHDOCK_DATA_DIR") };
    }
}
