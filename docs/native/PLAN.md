# 네이티브 전환 계획 (Tauri → Rust + egui)

브랜치 `native`, worktree `C:\workspace\simple-claude-code-session-manager-native`.
목표: 지금 앱의 모든 기능을 웹뷰·xterm.js 없이 Rust 로 다시 만든다. 데이터 파일은 100% 호환 (옛 버전과 번갈아 켜도 이어짐).
시제품: `C:\workspace\ssm-native-proto` (alacritty_terminal 0.26 + eframe 0.36 wgpu, 한글 IME 조합 확인됨).

## 구조

```
native/                      ← 개발 중 새 앱 (끝나면 루트로 올리고 src/, src-tauri/ 삭제)
  Cargo.toml (workspace)
  crates/
    ssm-core/    데이터 파일·세션 스캔·계정·사용량 집계·OAuth (UI 없음, 단위 테스트)
    ssm-term/    PTY(ConPTY) + alacritty_terminal 상태 + egui 터미널 위젯
    ssm-app/     egui 앱: 창·탭·분할·사이드바·설정·다이얼로그
  assets/fonts/  내장 글꼴 (+ 라이선스)
```

- PTY 는 alacritty 의 tty 대신 portable-pty(ConPTY) + 우리 읽기 스레드 → `vte::ansi::Processor` 로 `Term` 에 먹임.
  이유: 원시 바이트 로그(verbose), 자식 pid(Job Object 로 고아 방지), cmd shim 처리를 직접 쥐어야 함.
- 창 여러 개 = egui 다중 viewport(한 프로세스). PTY 는 앱이 들고 있으므로 탭 분리·합치기 = Pane 을 옮기기만 (serialize/adopt/재실행 없음 → env·계정 유실 버그도 자연히 사라짐).
- 백그라운드: 스레드 + 채널, 끝나면 `ctx.request_repaint()`.

## 데이터 호환 (그대로 읽고 씀)

앱 폴더 `~/.simple-claude-manager/` (없고 `~/.keencho-claude` 있으면 rename 마이그레이션)
- `config.json` `{terminal_theme, log_dir, claude_verbose, skip_permissions}` (null 그대로 씀, pretty). 새 설정(글꼴·창 위치·사이드바 등)은 `native.json` 따로 (옛 버전이 config.json 을 저장하면 모르는 키를 지워 버리므로)
- 로그 `logs/claude-{%Y%m%d-%H%M%S}-{terminal_id 앞8}.log` 원시 바이트, verbose 켰을 때만

`~/.claude/` (계정 무관, 기본 홈)
- `session-labels.json` `{"labels":{sid:[..]}}` 읽을 때 문자열/빈문자열/배열 모두 허용, 쓸 땐 배열
- `project-labels.json` `{folder: label}` · `session-titles.json` `{sid: title}` · `favorite-sessions.json` `[sid]`
- `accounts.json` `[{name, config_dir, alias, email, subscription, org_name, logged_in}]` 없거나 깨지면 [default], default 없으면 앞에 끼움
- `label-account-map.json` `{label: account}` · `session-account-map.json` `{sid: account}`
- `oauth-usage-cache.json` (default 계정, compact) · `oauth-usage-cache-multi.json` `{account: OauthUsage}`
  OauthUsage `{fiveHour, sevenDay, sevenDaySonnet?, sevenDayScoped?{label,utilization,resets_at}}`, Q=`{utilization, resets_at}` (읽을 땐 snake/camel 별칭 모두)

Claude 쪽 (계정 root = default `~/.claude`, 그 외 config_dir 또는 `~/.claude-accounts/{name}`)
- `projects/<folder>/<sid>.jsonl`, `projects/<folder>/<sid>/`, `projects/<folder>/sessions-index.json` (originalPath, entries[]), `.credentials.json` claudeAiOauth.accessToken
- 폴더명 → 경로: `--`→`:\`, `-` 는 `\`/`-` 백트래킹으로 실제 존재하는 경로

창 위치·크기: 새로 저장 (window-state 플러그인 파일은 안 씀). 사이드바 폭·위치·숨김·접힘·상태바 표시 (지금은 localStorage 5키) → config 에 옮겨 저장.

## 기능 체크리스트 (빠짐없이)

### 세션 목록 (사이드바)
- [ ] 스캔: 모든 계정 projects, rayon, sessions-index 우선 / 없으면 jsonl 앞 30줄 첫 user 프롬프트(200자), message_count≈크기/2048, mtime·ctime
- [ ] 정렬: modified 내림차순 (문자열 비교 버그 → 시각으로 비교해 고침)
- [ ] 트리: 프로젝트 라벨 그룹(같은 라벨 2개+ 폴더 = 그룹, "N개 프로젝트", 세션에 경로 힌트) / 라벨 1폴더 / 라벨 없음. 라벨 있는 것 먼저 + ko 가나다순
- [ ] 접기 상태 저장, 헤더 클릭 토글, 카운트
- [ ] 세션 행: 제목(custom > first_prompt > "(내용 없음)"), 즐겨찾기 별, 메타(경로힌트·계정 배지(default 아닐 때, tooltip email·구독)·라벨 3개·브랜치·timeAgo)
- [ ] 검색: first_prompt·summary·labels·custom_title·project_path·git_branch·프로젝트 라벨, 대소문자 무시 즉시
- [ ] 필터 칩: 프로젝트 라벨(전체/라벨, 2개+만 카운트) · 세션 태그(+ "라벨 없음"), 다시 누르면 해제, 프로젝트 고르면 태그 초기화
- [ ] 빈 상태 문구 3종, 통계 `전체 N · 표시 M`
- [ ] 더블클릭 = 재개 (새 창 토글 반영)
- [ ] 하단: 폴더 열기(폴더 고르기 → 새 세션), 권한 무시 토글(저장, 기본 true), 새 창 토글(저장 안 함), 설정, 새로고침
- [ ] 사이드바 리사이즈(260~500), 왼/오 위치, 숨기기(애니메이션 + 가장자리 pill 버튼)
- [ ] 우클릭 세션: 재개(계정) / 새 창에서 재개 / Sonnet·Opus로 재개 / 다른 계정으로 재개… / 계정 고정…(확인=피커, 취소=고정 해제) / 즐겨찾기 / 제목 편집 / 라벨 편집(쉼표) / 삭제
- [ ] 우클릭 그룹: 그룹 라벨 편집(폴더 전부) / 그룹 세션 전체 삭제
- [ ] 우클릭 폴더: 새 세션 / 새 창에서 / Sonnet·Opus로 / 계정 선택해서… / 프로젝트 라벨 편집 / 프로젝트 세션 전체 삭제
- [ ] 삭제: jsonl + sid 폴더 + index entries + labels·titles·smap 정리, 빈 프로젝트 폴더 정리, 재진입 방지
- [ ] 계정 결정: session 고정 > 라벨 매핑(순서대로) > default
- [ ] (새) 세션 목록 자동 갱신 (폴더 감시 또는 주기)

### 실행
- [ ] 인자: `--resume sid`, `--model m`, `--dangerously-skip-permissions`(설정), env `CLAUDE_CONFIG_DIR`(default 아닐 때, 폴더 생성), `TERM=xterm-256color`
- [ ] claude 찾기: PATH 에서 .exe 면 직접, .cmd shim 이면 `cmd.exe /c`
- [ ] 부모가 Claude Code 일 때 상속되는 `CLAUDE_CODE_*`/`CLAUDECODE` env 지움 (시제품에서 발견)
- [ ] 종료: 프로세스 트리 kill (taskkill /T /F 기다리지 않기, ~10ms) + **Job Object KILL_ON_JOB_CLOSE** (강제 종료 시 고아 방지, 기존 미해결)
- [ ] 탭/pane 닫기는 비동기, 창/앱 닫기는 정리 기다림 (150ms 넘으면 "세션 정리 중…")
- [ ] 탭 제목 `프로젝트:제목`(custom > 라벨[0] > 프롬프트 40자), 중복이면 ` (n)`
- [ ] (새) OSC 제목 반영 여부 선택
- [ ] verbose 로그 tee

### 터미널
- [ ] alacritty_terminal 렌더: 색(256/트루컬러/테마), 굵게·흐리게·밑줄·취소선·반전, 넓은 글자, 커서 모양·깜빡임, minimumContrast 4.5 비슷하게, 줄간격 1.08
- [ ] 한글 IME 조합 (깜빡임 원인 확인·수정), 후보창 위치
- [ ] 입력: Shift/Ctrl+Enter = `ESC CR`, 전체 키 매핑, Alt 조합
- [ ] 복사·붙여넣기: Ctrl+C(선택 있으면 복사), Ctrl+Shift+C/V, Ctrl+V(텍스트 아니면 ^V 넘겨 이미지), bracketed paste, 우클릭 메뉴
- [ ] 선택: 드래그, 더블클릭 단어, (새) 세줄클릭 줄
- [ ] 링크 클릭 (WebLinks), 스크롤백 10000, 휠, Shift+PgUp/Dn
- [ ] 글자 크기 Ctrl+휠 (8~28, 활성 pane)
- [ ] 끝남 표시 `[세션 종료됨]`, 헤더 흐림
- [ ] 리사이즈 → PTY resize

### 탭·분할·창
- [ ] 탭: 클릭·X·가운데 클릭 닫기, 끌어서 순서 바꾸기, 브로드캐스트 점
- [ ] 분할(좌우, 최대 3): 같은 세션 분할(cwd·env·계정 상속), 다른 세션으로 분할(피커 — 지금 깨짐, 세션 목록으로 다시 만듦)
- [ ] pane 헤더(2개+ 또는 줌일 때): 제목·줌·닫기, 더블클릭 줌, 끌기
- [ ] 구분선 드래그(최소 10%), 더블클릭 1:1, Alt+Shift+←/→ ±3%
- [ ] 줌, Alt+←/→ pane 이동, Ctrl+Shift+W pane 닫기, Ctrl+Shift+Enter 줌, Ctrl+Shift+5 분할
- [ ] 브로드캐스트(탭 단위, 빨간 테두리) — 단축키 충돌 정리
- [ ] 탭 우클릭: 같은 창/새 창에 복제, 분할 2종, 브로드캐스트, 닫기
- [ ] pane 우클릭: 복사/붙여넣기, 분할 2종, 줌, 닫기
- [ ] 끌어 놓기: 탭→다른 탭 화면(좌/우 반쪽)=분할 합치기, 탭→창 밖=새 창, 탭→다른 창=합치기, pane 헤더→재정렬/다른 탭/탭바 빈곳(새 탭)/창 밖
- [ ] 새 창 1100×720, 메인 창 마지막 탭 닫아도 유지, term 창은 탭 0이면 닫힘
- [ ] 창 제목 = 활성 pane 제목

### 상태줄 (창마다)
- [ ] 세션(모델 점·토큰·모델·시작→마지막) · 5h · 주간 · 주간 모델별 (막대·%·리셋, tooltip 카운트다운)
- [ ] 세션 id: --resume 또는 새 세션 탐색(같은 cwd 로 좁혀 버그 수정), 찾으면 pane 에 기억
- [ ] 3초 세션 사용량, 30초 다시 그림, Ctrl+Shift+B 토글(모든 창 동기)

### 설정 (6 섹션, 기본 "사용량")
- [ ] 사용량: Rate Limit(5h·주간·주간 모델별·주간 Sonnet, 90/70 색, 카운트다운·시각), 오늘/이번 주/전체 카드, 모델별 도넛 2개 (sonnet 파랑·opus #a78bfa·haiku 초록·fable #fb7185)
- [ ] 계정: 카드(표시명·기본·이메일·구독·로그인 여부), 로그인(새 창 `claude`, 탭 `로그인: name`), 별명, 새로고침, 삭제(폴더는 남김), 추가(3단계 안내), 전체 새로고침, 라벨→계정 매핑 추가/삭제
- [ ] 테마: 21개 5그룹 카드(배경·#순위·샘플 2줄·6색 점·설명), 클릭 즉시 모든 창 적용
- [ ] 외관: 사이드바 위치, 상태줄 표시, (새) 글꼴·크기·줄간격·배율·화면 테마 연동
- [ ] 로그: 폴더 표시·열기·변경·기본값·전체 삭제, verbose
- [ ] 데이터: Claude 폴더 열기, 내보내기(labels·project-labels·titles 3키), 가져오기(덮어쓰기 확인)

### 백그라운드
- [ ] 3초 로컬 사용량 집계(오늘 합 바뀔 때만 알림): 오늘/주(로컬 7일)/전체, 모델별(sonnet>opus>haiku>fable)
- [ ] 90초: 모든 계정 `claude auth status`(창 없이, JSON loggedIn/email/subscriptionType/orgName) → accounts.json, 계정별 OAuth `GET https://api.anthropic.com/api/oauth/usage` (Bearer, `anthropic-beta: oauth-2025-04-20`, 6초), five_hour/seven_day 없으면 limits[] kind session/weekly_all/weekly_scoped 폴백
- [ ] 시작 시 디스크 캐시 복원
- [ ] (개선) 집계 결과 캐시: 매 3초 전체 jsonl 다시 읽지 않고 바뀐 파일만

### 다이얼로그
- [ ] alert / confirm(danger) / prompt(기본값 전체 선택) / 계정 피커, Enter·Esc·바깥 클릭

### 글꼴 (새)
- [ ] 세 자리: 화면 / 터미널 영문 / 터미널 한글, 크기·줄간격
- [ ] 내장: D2Coding, 나눔고딕코딩, Pretendard, JetBrains Mono, Cascadia Code, Fira Code, Geist Mono, Maple Mono, IBM Plex Mono … (라이선스 동봉)
- [ ] PC 설치 글꼴: Windows Fonts + 사용자 글꼴 폴더 스캔, 터미널 자리는 고정폭만, 견본 미리보기

### peek 에서 가져올 것 (본체 다음)
- [ ] 커맨드 팔레트 Ctrl+K (세션·프로젝트·동작 검색)
- [ ] 단축키 보기 `?` + 바꾸기, Ctrl+Shift+T 닫은 탭 다시 열기
- [ ] 화면 테마 전체 연동 (지금은 bg·accent·border 만 따름)
- [ ] 열고 닫는 애니메이션

### 지금 깨져 있는 것 (그대로 옮기지 않고 고침)
- 다른 세션으로 분할 피커 (미등록 커맨드) → 다시 만듦
- Ctrl+Shift+C 복사 (DevTools 차단에 먹힘) → 동작하게
- Ctrl+Shift+B 상태줄/브로드캐스트 충돌 → 브로드캐스트 다른 키
- 사이드바 사용량 칩 `#usage-status` (안 보임) → 넣을지 결정
- 창 옮기면 계정 env 사라짐 → 구조상 사라짐
- 새 세션 id 오탐 → cwd 로 좁힘
- 다른 창 출력이 큐에 쌓이는 누수 → 구조상 사라짐

## 단계

0. worktree·뼈대·실행 스크립트 (`native\dev.cmd`)
1. ssm-core: 데이터 파일 전부 + 스캔 + 계정 + 사용량 + OAuth (옛 앱 데이터로 테스트)
2. ssm-term: 시제품 위젯을 portable-pty 기반으로 + Job Object + 로그 + IME 깜빡임
3. 단일 창 본체: 사이드바 전체·탭·실행·다이얼로그·상태줄
4. 설정 6 섹션 + 테마 21개 + 글꼴
5. 분할·브로드캐스트·줌·끌어 놓기·다중 창
6. peek 기능 (팔레트·단축키·애니메이션) + 다듬기
7. 배포: release exe, 아이콘, (설치 파일 여부 결정), 옛 Tauri 코드 삭제

각 단계 끝: `cargo test`, 실제로 띄워 화면 캡처로 확인, 옛 앱과 같은 데이터로 대조.

## 결정 (2026-11-29)
- 배포: exe 하나 (설치 파일 없음). 글꼴·아이콘 exe 에 포함
- 사이드바 사용량 칩(계정별 5h·주간): 살려서 넣음
- 새 설정은 `~/.simple-claude-manager/native.json`
