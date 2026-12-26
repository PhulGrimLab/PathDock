//! PathDock의 UI 없는 핵심 로직(원본 PathDock.Core의 Rust 포팅). 모든 모듈은 화면 라이브러리에 의존하지 않는다.
/// 화면에 보이는 제품 이름. WPF판(PathDock)과 구별한다.
pub const APP_NAME: &str = "PathDock Rust";

pub mod loc;
pub mod logger;
pub mod settings;
pub mod paths;
pub mod explorer;
pub mod fileops;
pub mod terminal;
pub mod cleanup;
pub mod win;
