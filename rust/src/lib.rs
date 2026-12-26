//! PathDock의 UI 없는 핵심 로직(원본 PathDock.Core의 Rust 포팅). 모든 모듈은 화면 라이브러리에 의존하지 않는다.
pub mod loc;
pub mod logger;
pub mod settings;
pub mod paths;
pub mod explorer;
pub mod fileops;
pub mod terminal;
pub mod cleanup;
pub mod win;
