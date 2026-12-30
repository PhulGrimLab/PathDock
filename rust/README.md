# PathDock Rust

C#/WPF PathDock(`../src`)을 Rust(egui/eframe)로 옮긴 판이다. 원본 소스는 그대로 두었다.
WPF판과 구별하도록 창 제목·제목 표시줄·정보 창은 `PathDock Rust`, 실행 파일은 `pathdock-rust.exe`다.

## 빌드와 실행

```powershell
cd rust
cargo build --release      # target\release\pathdock-rust.exe (실행 시 관리자 권한 요구, 원본과 같음)
cargo run                  # 디버그 빌드는 관리자 권한을 요구하지 않음
cargo test                 # 단위 테스트 + 화면 없는 UI 테스트(실제 PowerShell/cmd 사용, 파일은 임시 폴더)
cargo test --lib -- --ignored    # 휴지통 삭제(항목 1개가 남음), 일반 권한 열기(관리자 셸에서, 콘솔 창이 잠깐 뜸)
```

- 요구 사항: Windows 10 1809 이상, Rust stable(MSVC). 1.100.0에서 확인했다.
- 데이터 폴더: `%APPDATA%\PathDock.Rust` (원본과 따로 둔다. 처음 실행 때만 원본 `settings.json`을 읽어 온다). 일반 권한으로 실행할 때는 `PATHDOCK_DATA_DIR`로 바꿀 수 있다(관리자 권한이면 무시). 보안 관련 변경은 `CHANGELOG.md`.

## 구조

| 위치 | 내용 |
|---|---|
| `src/explorer.rs`, `fileops.rs`, `paths.rs`, `settings.rs`, `cleanup.rs` | 화면과 무관한 핵심 로직 |
| `src/terminal/` | ConPTY, VT 파서, 화면 버퍼, 셸 상태 |
| `src/win.rs` | 셸/클립보드/휴지통/시스템 사용량 등 Windows 연동 |
| `src/app.rs`, `chrome.rs`, `explorer_view.rs`, `terminal_view.rs`, `dialogs.rs` | 화면과 동작 |
| `src/ui_tests.rs` | egui_kittest로 앱을 구동하는 테스트 |

## 원본과 다른 점

화면 배치, 색, 치수는 WPF판 화면에 맞췄다(제목 표시줄도 직접 그린다). 옮기지 않았거나 다르게 만든 것:

- Mica 배경, 고대비 테마 추종, 시작 화면(스플래시) 없음.
- 설정/PC 정리/정보/확인 창은 별도 창이 아니라 앱 안에 겹쳐 뜬다(옮길 수 없음).
- 최대화 버튼에 Windows 11 스냅 배치 메뉴가 뜨지 않음.
- 목록 열 너비, 드라이브 열, 상위 폴더 열 너비를 끌어서 바꿀 수 없음(탐색기/터미널 높이 비율은 가능).
- 목록에서 글자를 쳐서 항목 찾기 없음(Ctrl+F 검색 사용).
- 이미지 보기에서 200% 이상일 때의 픽셀 그대로(최근접) 확대 없음.
- 터미널의 기울임꼴 미표시, 굵은 글씨는 겹쳐 그려 흉내냄.
- 접근성(화면 읽기) 이름이 일부 위젯에 없음.

화면 비교용 그림은 `PATHDOCK_SHOTS=<저장 폴더>`, `PATHDOCK_SHOT_DIR=<보여 줄 폴더>`(안에 `src`, `pics` 폴더)를 지정하고
`cargo test --bin pathdock-rust screenshots -- --ignored`로 만든다.

## 확인 상태

자동 테스트로 확인: 설정/경로/파일 작업/정션 처리/정리 범위, VT 파서, 실제 PowerShell·cmd의 경로 동기화와 보류 이동,
UI의 이동·새 폴더·이름 변경·삭제 확인·끌어 놓기·배치 전환·이미지 보기·터미널 탭, PDF 첫 쪽, 휴지통 삭제, 일반 권한 열기.

2026-12-26 추가 확인: 터미널 한글 IME 입력(사용자 직접 확인, 대체로 정상), 클립보드 함수와 Windows 셸의 복사/잘라내기 양방향 호환(임시 도구로 호출),
두 번째 실행 시 기존 창 앞으로 가져오기.

아직 사람이 확인하지 않음: 앱 화면과 실제 탐색기 창 사이의 복사/붙여넣기, 네트워크 로그인,
계산기, 휴지통 비우기, PC 정리의 실제 삭제와 메모리 정리, 연결 프로그램 선택/속성 창,
여러 모니터·DPI 배율.
