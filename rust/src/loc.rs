//! 화면 문구 언어(한국어/영어). Owner: 프로세스 전체. 원자값 하나라 어느 스레드에서나 안전하다.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn is_korean() -> bool {
    !ENGLISH.load(Ordering::Relaxed)
}

pub fn set_english(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

/// 설정 값("ko"/"en"/"")을 적용한다. 비어 있으면 OS 표시 언어를 따른다.
pub fn apply_code(code: &str) {
    let english = match code.to_ascii_lowercase().as_str() {
        "ko" => false,
        "en" => true,
        // 언어 ID의 하위 10비트가 기본 언어(0x12 = 한국어).
        _ => (unsafe { GetUserDefaultUILanguage() } & 0x3FF) != 0x12,
    };
    set_english(english);
}

/// 현재 언어의 문구를 고른다.
pub fn t<'a>(korean: &'a str, english: &'a str) -> &'a str {
    if is_korean() { korean } else { english }
}

/// 만들어진 문자열용(format! 결과).
pub fn ts(korean: String, english: String) -> String {
    if is_korean() { korean } else { english }
}

/// 영어 단수/복수: "1 file", "2 files".
pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", crate::explorer::group_digits(n), if n == 1 { one } else { many })
}
