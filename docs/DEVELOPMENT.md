# 개발 노트

## 구조

```
native/
  crates/
    ssm-core/   데이터 파일, 세션 스캔, 계정, 사용량, 업데이트 확인 (화면 없음)
    ssm-term/   PTY(ConPTY) + alacritty_terminal, 키 입력 변환, 테마
    ssm-gui/    GPUI 화면 (exe 이름 tabsy)
  vendor/gpui-component/   손가락 커서를 넣은 gpui-component 0.11 (Cargo.toml 의 [patch])
  assets/       글꼴, 아이콘, ConPTY(conpty.dll, OpenConsole.exe)
```

`ssm-gui` 안에서 자주 보는 파일:

| 파일 | 하는 일 |
|---|---|
| `shared.rs` | 모든 창이 같이 쓰는 상태 (세션 목록, 사용량, 열린 세션, hook 상태, 업데이트) |
| `workspace.rs` | 창 하나: 탭·분할·탭 줄·상태 바·창 사이 명령 처리 |
| `terminal_view.rs` | 터미널 그리기, 키·IME·마우스, 검색 바, 스크롤바 |
| `sidebar.rs` | 세션 목록, 우클릭 메뉴 |
| `settings.rs` | 설정 창 |
| `hook.rs` | Claude Code hook 받기 |
| `bg.rs` | 백그라운드 작업 (사용량 3초, OAuth 90초, 업데이트 6시간, hook 포트) |

## 실행

```
cd native
cargo run -p ssm-gui --bin tabsy
```

직접 빌드한 exe(디버그 빌드)는 개발판입니다. 창 제목에 `(dev)`가 붙고, 앱 전용 파일을 따로 씁니다.

| 운영판 (설치본) | 개발판 |
|---|---|
| `native.json` | `native-dev.json` (처음 켤 때 운영판 것을 복사) |
| `open-sessions.json` | `open-sessions-dev.json` |
| `tabsy-hooks.json` | `tabsy-hooks-dev.json` |

`config.json`(테마, 권한 모드 등)과 `~/.claude/` 아래 세션 이름·라벨은 둘이 같이 씁니다. 그래서 설치된 Tabsy를 켜 둔 채로 개발판을 띄워도 열린 세션이나 창 배치가 섞이지 않습니다.

빌드 결과물을 작게 유지하려고 개발 빌드는 라이브러리 디버그 정보를 빼고, 우리 코드는 줄 번호만 남깁니다 (`native/Cargo.toml`).

## 상태 표시 (hook)

Tabsy가 claude를 띄울 때:

1. `--settings tabsy-hooks.json`을 붙입니다. 이 파일에는 hook마다 `tabsy.exe --hook=<이벤트>`를 실행하라고 적혀 있습니다.
2. 환경 변수 `TABSY_HOOK_PORT`(앱이 듣는 127.0.0.1 포트)와 `TABSY_PANE`(pane id)를 넣습니다.
3. hook으로 실행된 `tabsy.exe`는 창을 띄우지 않고 stdin의 JSON을 그 포트로 넘긴 뒤 바로 끝납니다. stdout에는 아무것도 쓰지 않습니다.

| 이벤트 | 탭 점 |
|---|---|
| `UserPromptSubmit`, `PreToolUse` | 파랑 (작업 중). `PreToolUse`는 claude를 기다리게 하지 않게 `async`로 실행 |
| `PermissionRequest`, 권한 관련 `Notification` | 주황 (권한 요청) |
| `Stop` | 초록 (완료) |
| `SessionStart` | 세션 id 갱신 (/clear, 갈래치기) |

초록은 탭을 누르거나, 터미널을 누르거나, 키를 칠 때 지웁니다. 작업 표시줄 뱃지는 주황 + 초록 탭 수이고, 상태가 바뀔 때마다 갱신해서 창이 최소화돼 있어도 바뀝니다. 깜빡임은 창이 뒤에 있을 때만 걸고, Tabsy 창 어느 것이든 앞으로 오면 모든 창에서 끕니다.

Claude Code 테마는 `--settings`로 붙이는 `tabsy-hooks.json`에 같이 넣습니다. Claude Code는 `--settings` → `~/.claude/settings.json` → `~/.claude.json` 순서로 테마를 찾으므로(2.1.358에서 확인) 사용자 파일은 고치지 않습니다. 기본은 Claude 기본 색(`dark`/`light`, diff 배경 있음)이고, 설정 → 외관의 'Claude Code 색을 터미널 테마에 맞추기'를 켜면 `dark-ansi`/`light-ansi`(터미널 16색만, diff 배경 없음)입니다.

## 단축키

`keymap.rs`의 `ACTIONS`가 기본 키 표입니다. 바꾼 키만 `native.json`의 `keymap`에 저장하고, `workspace.rs`의 `capture_keys`가 누른 키를 `action_for`로 찾아 실행합니다. 설정에서 새 키를 받을 때는 `intercept_keystrokes`로 대화상자 Esc 등보다 먼저 가로챕니다. Ctrl+글자 하나(Claude Code·터미널 제어 키), 수정키 없는 키, 복사·붙여넣기 같은 키는 거부합니다.

## 확인용 실행

`--dev-offscreen`을 붙이면 화면 밖에 숨긴 창으로 뜨고, 사용자 설정·열린 세션 기록을 저장하지 않습니다. `--dev-control=<포트>`를 같이 붙이면 127.0.0.1 포트로 클릭·키 입력·캡처 명령을 받습니다 (`devctl.rs`). 캡처(`shot`)는 `--features devshot`으로 빌드해야 합니다.

## 배포

1. `native/Cargo.toml`의 `[workspace.package] version`을 올립니다.
   - 새 기능이 있으면 둘째 자리 (`2.1.2` → `2.2.0`), 고친 것만 있으면 셋째 자리 (`2.2.0` → `2.2.1`), 크게 갈아엎으면 첫째 자리 (`2.x` → `3.0.0`)
   - 한 번 배포한 번호로 되돌리거나 더 낮은 번호를 쓰지 않습니다. 설치된 앱은 더 높은 번호만 업데이트로 받습니다.
2. 커밋하고 `master`에 올린 뒤 같은 번호로 태그를 답니다 (`v2.0.1`).
3. GitHub Actions(`.github/workflows/release.yml`)가 release 빌드 → cargo-packager로 NSIS 설치 파일 → minisign 서명 → `latest.json`을 만들어 Releases에 올립니다.

설치된 Tabsy는 켤 때와 6시간마다 `latest.json`을 확인합니다. 서명 키는 예전 Tauri 앱과 같은 시크릿(`TAURI_SIGNING_PRIVATE_KEY`)이라 예전 앱도 이 주소로 Tabsy를 받습니다. 저장소 이름을 바꿔도 GitHub가 예전 주소를 넘겨 주니, 예전 이름(`simple-claude-code-session-manager`)으로 새 저장소를 만들지 마세요.

설치 파일은 예전 앱(`%LOCALAPPDATA%\Simple Claude Code Session Manager`)이 있으면 조용히 지우고 설치합니다 (`ssm-gui/Cargo.toml`의 `preinstall-section`).
