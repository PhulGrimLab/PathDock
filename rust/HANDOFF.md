# PathDock Rust 포팅 인수인계 (2026-12-26, PC 재부팅 전)

## 요청
"C:\Works_PhulGrimLab\PathDock 코드를 확인하고 RUST로 만들어 주세요. 새 브랜치나 별도 폴더에서 진행"

## 위치와 git 상태
- 작업 폴더: `C:\Works_PhulGrimLab\PathDock-rust` (git worktree, 브랜치 `rust-port`, 기준 커밋 6690562)
- Rust 코드: `rust\` — `rust-port` 브랜치에 커밋하고 원격에 푸시함(2026-12-26, 사용자 요청). `main`에는 합치지 않음.
- 원본 저장소 `C:\Works_PhulGrimLab\PathDock`은 변경하지 않음(`.vscode/`는 원래 있던 미추적 폴더).

## 완료
- 전체 1차 포팅(egui/eframe), release 빌드 성공(`rust\target\release\pathdock-rust.exe`, 약 9.5MB, 관리자 권한 요구).
- `cargo test`: 27개 통과, 2개는 평소 제외(`--ignored`, 1회 통과). `cargo clippy --all-targets` 경고 0.
- 화면 확인: 어두운/밝은 테마, 1개/4분할, PowerShell/cmd 프롬프트.
- 빌드 방법, 구조, 원본과 다른 점: `rust\README.md`.

## 추가 작업: WPF판 화면 맞추기 (2026-12-26, 커밋·푸시함)
- 사용자 요청 "wpf 버전과 최대한 유사한 UI로". 화면 코드를 WPF 캡처 기준으로 다시 씀(직접 그린 제목 표시줄, 카드, 슬라이더 등).
- `cargo test` 27개 통과, clippy 경고 0, release 빌드와 실제 창/최대화 확인.
- 제품 이름을 `PathDock Rust`(exe `pathdock-rust.exe`)로 구분. 설정 폴더는 그대로 `%APPDATA%\PathDock.Rust`.
- 창 끌기/가장자리 크기 조절은 마우스로 직접 확인하지 않음.
- 비교용 캡처 테스트: README "원본과 다른 점" 참고. WPF판은 `dotnet build src/PathDock.App -c Release -p:Platform=x64` 후 `PATHDOCK_DATA_DIR`로 임시 설정을 줘서 띄움.

## 추가 확인 (2026-12-26)
- 터미널 한글 IME: 사용자가 직접 입력해 보고 "잘되는 것 같다"고 확인.
- 클립보드 복사/잘라내기: 앱 함수 ↔ Windows 셸 양방향 4가지 통과(임시 도구). 앱 화면과 탐색기 창으로는 확인 안 함.
- 두 번째 실행: 최소화된 기존 창이 앞으로 오고 프로세스 1개.
- 아래 1번은 완료, 2번은 화면에서의 확인만 남음, 3번의 "두 번째 실행"은 완료.

## 남은 일
1. **사용자 확인 필요 — 터미널 한글 IME** (`cargo run --release`, 터미널 클릭, 한글 상태)
   - `echo ` 뒤에 `한글` 천천히 입력: 조합 글자가 커서에 밑줄로, 조합 창이 커서 근처
   - 마지막 글자 조합 중 Enter: 글자가 한 번만 들어가고 실행
   - `안녕` 조합 중 Backspace: 자모 단위 삭제, 확정 글자는 남음
   - 조합 중 왼쪽 방향키: 확정 후 이동, 중복/누락 없음
   - 조합 중 파일 목록 클릭: 조합 글자가 남지 않음
2. 탐색기와 복사/잘라내기 양방향 확인.
3. 미확인: 네트워크 로그인, 계산기, 휴지통 비우기, PC 정리의 실제 삭제/메모리 정리, 속성/연결 프로그램 창,
   두 번째 실행 시 창 띄우기, 다중 모니터/DPI. 휴지통 비우기와 PC 정리는 **사용자 확인 없이 실행하지 않는다**.

## 참고
- 모니터링 세션 windm-63이 1차 보고를 받고 파일 검토에서 문제를 찾지 못함(테스트는 다시 돌리지 않음).
- 휴지통 시험으로 `pathdock-recycle-test.txt`가 휴지통에 남아 있음.
- 시험 실행 때 설정 폴더는 `PATHDOCK_DATA_DIR`로 임시 폴더를 지정하면 실제 설정을 건드리지 않음.
