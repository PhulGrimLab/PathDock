# PathDock Rust 인수인계 (2027-01-01)

## 요청
"C:\Works_PhulGrimLab\PathDock 코드를 확인하고 RUST로 만들어 주세요. 새 브랜치나 별도 폴더에서 진행"
이후 요청으로 화면을 WPF판과 최대한 같게 맞추고, 이름을 `PathDock Rust`(`pathdock-rust.exe`)로 구분했다.

## 위치와 git 상태
- 작업 폴더: `C:\Works_PhulGrimLab\PathDock-rust` (git worktree, 브랜치 `rust-port`, 기준 커밋 6690562)
- 코드 최신 커밋: `1af0c48`(2026-12-30, 취약점 개선). `origin/rust-port`와 같음.
- `main`에는 합치지 않음.
- 미추적: `rust\REVIEW.md`(2026-12-26 리뷰, 기준 91f71e0). 이후 수정이 모두 반영된 문서가 아니므로 남은 위험은 `CHANGELOG.md`를 본다.

## 완료
- egui/eframe 1차 포팅, WPF판 화면 맞추기.
- 코드 리뷰에서 찾은 버그와 취약점 수정. 동작 변화와 수정 목록은 `CHANGELOG.md`.
- 2027-01-01 release 빌드 성공: `rust\target\release\pathdock-rust.exe` (약 9.6MB, 관리자 권한 요구).
- 2027-01-01 `1af0c48` 사본에서 `cargo test` 51개 통과(평소 제외 3개는 안 돌림), `cargo clippy --all-targets` 경고 없음.
- 사람이 확인: 터미널 한글 IME(대체로 정상).
- 임시 도구로 확인: 클립보드 함수와 Windows 셸의 복사/잘라내기 양방향. 두 번째 실행 시 기존 창이 앞으로 옴.

빌드 방법, 구조, 원본과 다른 점은 `README.md`.

## 사용자 결정
- `.exe`, `.bat`, `.lnk` 등을 두 번 누르면 확인 없이 관리자 권한으로 실행하는 동작은 **유지**한다(2027-01-01). `CHANGELOG.md` "남은 위험" 첫 항목은 이것으로 결정됨.

## 남은 일
1. 실제 환경 확인 (자동 테스트나 임시 도구로만 봤거나 아직 안 본 것)
   - 앱 화면과 탐색기 창 사이의 복사/붙여넣기
   - 네트워크 로그인, 계산기, 연결 프로그램 선택/속성 창
   - 휴지통 비우기, PC 정리의 실제 삭제와 메모리 정리 — **사용자 확인 없이 실행하지 않는다**
   - 창 끌기/가장자리 크기 조절, 여러 모니터/DPI
   - FAT/exFAT(USB)와 네트워크 드라이브로의 드라이브 간 이동
2. 남은 위험 (`CHANGELOG.md`)
   - "속성" 메뉴가 `HKCU` 등록 명령을 따를 수 있는지 관리자 권한에서 시험 키로 재현
   - 설정 저장 시에도 실제 위치 확인(상위 폴더 정션)
   - 실행 파일은 `Program Files`에 설치 권장
3. 확인 후 `main` 병합 여부 결정.

## 참고
- 휴지통 시험으로 `pathdock-recycle-test.txt`가 휴지통에 남아 있을 수 있음.
- 설정 폴더는 `%APPDATA%\PathDock.Rust`. 시험 때 `PATHDOCK_DATA_DIR`로 임시 폴더를 지정할 수 있으나 **관리자 권한이면 무시된다**(디버그 빌드를 일반 권한으로 실행할 것).
- 화면 비교 캡처는 `README.md` "원본과 다른 점" 참고.
