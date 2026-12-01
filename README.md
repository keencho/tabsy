# Tabsy

Claude Code 세션을 탭으로 다루는 Windows 데스크톱 앱입니다.
지난 세션을 찾아 이어서 열고, 여러 세션·계정을 탭과 분할 화면으로 나란히 씁니다.

> Tabsy는 개인 프로젝트이며 Anthropic과 관계가 없습니다. "Claude", "Claude Code"는 Anthropic의 상표입니다.

## 설치

[Releases](https://github.com/keencho/tabsy/releases/latest)에서 `tabsy_<버전>_x64-setup.exe`를 받아 실행합니다. 관리자 권한 없이 현재 사용자에게 설치됩니다.

- 새 버전은 앱이 알아서 확인합니다 (켤 때, 그리고 6시간마다). 설정 → "업데이트 확인"으로 바로 확인할 수도 있습니다.
- 예전 앱(Simple Claude Code Session Manager, v1.x)을 쓰고 있었다면 그 앱의 업데이트로 Tabsy가 설치되고, 예전 앱은 자동으로 지워집니다. 설정·세션 이름·라벨은 그대로 이어집니다.
- [Claude Code](https://docs.claude.com/en/docs/claude-code)가 설치되어 있어야 합니다.

## 주요 기능

**세션**
- 모든 프로젝트·계정의 세션을 사이드바에 모아 보기, 검색, 라벨·프로젝트 라벨로 묶기, 즐겨찾기
- 프로젝트 고정(세션이 없어도 사이드바에 남김), 프로젝트를 끌어서 순서 바꾸기
- 최상위 폴더 지정: 그 아래 폴더의 프로젝트를 한 덩어리로 묶어 보여 줌 (2단, 같은 단끼리 끌어서 순서 바꾸기)
- 더블클릭으로 이어서 열기, 이미 열린 세션은 그 탭으로 이동
- 다른 모델·계정·권한 모드로 재개, 갈래치기(대화를 복사한 새 세션)
- 앱을 껐다 켜면 창·탭 순서·분할·활성 탭까지 그대로 다시 엶. 왼쪽 탭부터 하나씩 차례로 띄움 (비정상 종료·Windows 업데이트 재부팅 포함)
- 첫 메시지 전 새 세션도 사이드바에 표시, Claude가 붙인 자동 제목 표시
- 탭 이름과 세션 이름이 서로 따라감

**터미널**
- 웹뷰 없이 직접 그리는 터미널 (GPU 렌더링, 한글 입력, 리가처, 최신 ConPTY 동봉)
- 탭·좌우 분할·전체화면, 탭을 끌어 다른 창으로 빼거나 붙이기, 브로드캐스트 입력
- Ctrl+F 스크롤백 검색, 끌어서 선택하면 바로 복사, Shift+Insert 붙여넣기, 링크 열기, 끌 수 있는 스크롤바

**알림**
- 탭 점: 작업 중(파랑) · 권한 요청(주황) · 완료(초록). 초록은 그 탭을 누르거나 키를 칠 때까지 남습니다.
- 작업 표시줄 아이콘에 확인 안 한 탭 수(빨간 뱃지), 창 제목 앞에도 같은 숫자
- 창이 뒤에 있을 때 끝나거나 권한을 물으면 작업 표시줄 단추가 깜빡이고 강조된 채 남습니다.
- 설정 → 세션 → 알림에서 셋을 따로 끌 수 있습니다.

**그 밖에**
- 여러 계정(CLAUDE_CONFIG_DIR) 관리와 계정별 사용량(5시간·주간 한도) 표시
- Claude Code 업데이트는 앱이 한 번만: 세션마다 하던 자동 업데이트를 끄고(`DISABLE_AUTOUPDATER`), 켤 때와 6시간마다 `claude update` 를 한 번 실행. 그동안 새 세션은 기다렸다가 열림. `claude.exe` 가 사라졌으면 받아 둔 원본(`~/.local/share/claude/versions`)으로 되살리고 남은 업데이트 파일을 정리 (설정 왼쪽 아래 "Claude Code 업데이트")
- 다크 테마 24종, 글꼴 선택(내장 + 설치된 글꼴), 터미널 줄 간격·자간
- 단축키 바꾸기 (설정 → 단축키)
- 훅·플러그인·스킬·MCP 보기 (설정 → Claude 구성, 프로젝트·세션 우클릭 → 이 프로젝트 구성). 항목마다 전역·레포·플러그인 출처 표시
- Claude 임시 파일 크기 보기와 끝난 세션 것 비우기 (설정 → 데이터)
- Ctrl+Shift+P 커맨드 팔레트

## 단축키

| 키 | 동작 |
|---|---|
| Ctrl+Shift+E | 사이드바 접기·펴기 |
| Ctrl+Shift+P | 커맨드 팔레트 (세션 찾기·명령) |
| Ctrl+F | 터미널 검색 |
| Ctrl+Tab / Ctrl+Shift+Tab | 다음 / 이전 탭 |
| Ctrl+Shift+T | 닫은 탭 다시 열기 |
| Ctrl+Shift+5 | 같은 세션으로 분할 |
| Ctrl+Shift+W | pane 닫기 |
| Ctrl+Shift+Enter | 전체화면 |
| Ctrl+, | 설정 |
| Ctrl+휠, Ctrl+= / - / 0 | 글자 크기 |
| Shift+Enter, Ctrl+Enter | 줄바꿈 |
| Ctrl+V, Ctrl+Shift+V, Shift+Insert | 붙여넣기 |

잠금 표시가 없는 단축키는 설정 → 단축키에서 바꿀 수 있습니다.

## 데이터

설정은 `~/.simple-claude-manager/`(`config.json`, `native.json`, `open-layout.json`, `open-sessions.json`)에, 세션 이름·라벨·즐겨찾기·계정은 `~/.claude/` 아래 JSON 파일에 저장합니다. 예전 앱과 같은 파일을 그대로 씁니다.

Tabsy가 연 세션에는 상태 표시용 hook 설정(`--settings`)을 붙입니다. 사용자의 Claude Code 설정 파일은 고치지 않습니다.

## 소스에서 빌드

[Rust](https://rustup.rs/) (stable)가 필요합니다.

```
cd native
cargo run -p ssm-gui --bin tabsy      # 개발 실행 (dev.cmd)
cargo build --release -p ssm-gui      # 배포용 exe
```

직접 빌드한 exe는 설치된 Tabsy와 따로 돌도록 `-dev`가 붙은 파일을 씁니다. 구조, 배포 방법은 [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)에 정리해 두었습니다.

## 라이선스

[MIT](LICENSE). 함께 배포하는 글꼴(OFL), ConPTY(MIT, Microsoft), gpui-component(Apache-2.0)는 각 라이선스를 따릅니다.
