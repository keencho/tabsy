//! 모든 창이 같이 쓰는 상태: 세션 데이터 · 사용량 · 백그라운드 작업 · 설정 · 닫은 탭.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use gpui_kit::*;
use ssm_core::{Account, AccountOauthUsage, AppConfig, ClaudeExe, OauthUsage, Paths, SessionInfo, SessionUsage, UsageReport};
use ssm_term::ThemeDef;

use crate::bg::{self, Bg};
use crate::prefs::Prefs;
use crate::terminal_view::TermLook;
use crate::theme::Pal;
use crate::util;

/// Claude Code 권한 모드: (값, 이름, 설명)
pub const PERMISSION_MODES: &[(&str, &str, &str)] = &[
    ("", "Claude 설정 따름", "Claude Code 설정(defaultMode)대로"),
    ("manual", "매번 묻기", "파일 수정·명령 실행마다 허락을 물음"),
    ("acceptEdits", "수정 자동 허용", "파일 수정은 바로, 명령 실행은 물음"),
    ("auto", "자동", "Claude Code 가 안전한지 판단해 알아서 허용"),
    ("plan", "계획만", "파일을 바꾸지 않고 계획만 세움"),
    ("bypassPermissions", "전부 건너뛰기", "아무것도 묻지 않음 (위험)"),
];

/// 실행 인자의 권한 모드를 바꿈 (기존 권한 인자는 지움).
/// 전부 건너뛰기 = `--dangerously-skip-permissions` (옛 앱과 같음),
/// 그 외 = `--permission-mode <모드>` + `--allow-dangerously-skip-permissions` (Shift+Tab 으로 bypass 까지 갈 수 있게, 옛 앱 v1.2.1)
pub fn apply_permission_mode(args: &mut Vec<String>, mode: &str) {
    args.retain(|a| a != "--dangerously-skip-permissions" && a != "--allow-dangerously-skip-permissions");
    if let Some(i) = args.iter().position(|a| a == "--permission-mode") {
        args.drain(i..(i + 2).min(args.len()));
    }
    if mode == "bypassPermissions" {
        args.push("--dangerously-skip-permissions".into());
        return;
    }
    if !mode.is_empty() {
        args.push("--permission-mode".into());
        args.push(mode.into());
    }
    args.push("--allow-dangerously-skip-permissions".into());
}

/// 인자의 --session-id / --resume 값을 바꿔 끼움
fn set_session_arg(args: &mut Vec<String>, flag: &str, id: &str) {
    if let Some(i) = args.iter().position(|a| a == "--session-id" || a == "--resume") {
        args.drain(i..(i + 2).min(args.len()));
    }
    args.push(flag.into());
    args.push(id.into());
}

/// 모든 창이 보고 각자 처리하는 명령
#[derive(Clone, Debug)]
pub enum WsCmd {
    /// 이 세션들의 탭·pane 을 닫음 (삭제 전)
    CloseSessions(Vec<String>),
    /// 이 세션이 열린 탭으로 이동하고 창을 앞으로
    FocusSession(String),
    /// 업데이트 설치를 물어봄 (메인 창만)
    AskUpdate,
    /// 모든 창의 작업 표시줄 깜빡임 끄기 (Tabsy 창이 앞으로 옴)
    StopFlash,
    /// 차례를 기다리던 pane 을 이제 실행 (그 pane 이 있는 창이 처리)
    StartPane(String),
    /// 메인 창에 알림 창 띄우기
    Alert(String),
}

/// 순서대로 열 때 앞 pane 의 SessionStart 를 기다리는 최대 시간
pub const START_GAP_MAX: Duration = Duration::from_secs(5);
/// claude 가 스스로 끝난 pane 을 다음 실행 때 다시 열지 않기까지 기다리는 시간.
/// Windows 종료·재부팅 때는 claude 가 Tabsy 보다 먼저 끝날 수 있어서, 막 끝난 pane 은 잠깐 복원 기록에 남겨 둠
pub const EXITED_GRACE: Duration = Duration::from_secs(15);

/// Claude Code 실행 파일 점검 상태. 점검·업데이트 중에는 claude 를 새로 띄우지 않고 기다림
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum BinPhase {
    /// 다른 Tabsy 가 점검하는 중이라 차례를 기다림
    WaitingLock,
    #[default]
    Checking,
    Updating,
    Ready,
    /// 점검이 끝났지만 claude 를 쓸 수 없음 (그래도 실행은 해 봄)
    Broken(String),
}

#[derive(Default)]
pub struct BinState {
    pub phase: BinPhase,
    pub version: Option<String>,
    /// 마지막 점검 결과 한 줄
    pub message: Option<String>,
    pub last: Option<ssm_core::claude_bin::MaintainReport>,
    /// 쓸 수 없다는 알림을 이미 띄움 (다시 정상이 되면 풀림)
    alerted: bool,
}

impl BinPhase {
    pub fn label(&self) -> Option<&'static str> {
        match self {
            BinPhase::WaitingLock => Some("Claude Code 점검 차례를 기다리는 중…"),
            BinPhase::Checking => Some("Claude Code 점검 중…"),
            BinPhase::Updating => Some("Claude Code 업데이트 중…"),
            BinPhase::Ready | BinPhase::Broken(_) => None,
        }
    }
}

/// 점검 결과 한 줄 요약
fn bin_summary(r: &ssm_core::claude_bin::MaintainReport) -> String {
    let mut parts = vec![];
    // 버전 자체는 따로 보여 주므로, 바뀌었을 때만
    if let (Some(a), Some(b)) = (&r.version_before, &r.version) {
        if a != b {
            parts.push(format!("{a} → {b} 업데이트됨"));
        }
    }
    if !r.repaired.is_empty() {
        parts.push(format!("실행 파일 되살림 ({})", r.repaired.join(", ")));
    }
    if !r.cleaned.removed.is_empty() {
        parts.push(format!("남은 업데이트 파일 {}개 정리", r.cleaned.removed.len()));
    }
    if let Some(u) = r.update.as_ref().filter(|u| !u.success) {
        parts.push(if u.gave_up_waiting { "업데이트가 오래 걸려 기다리기를 그만둠".to_string() } else { "업데이트 실패".to_string() });
    }
    if let Some(b) = &r.broken {
        parts.push(b.clone());
    }
    if r.lock_timeout {
        parts.push("다른 Tabsy 가 점검 중이라 건너뜀".into());
    }
    parts.join(" · ")
}

/// claude 실행 파일: PATH 에서 찾고, 없는데 네이티브 설치면(업데이트가 꼬여 claude.exe 만 사라진 경우) 그 자리를 씀
/// (점검이 끝나기 전에는 띄우지 않으니, 되살린 뒤 그 경로로 실행됨)
pub fn pick_claude_exe(home: &std::path::Path) -> ClaudeExe {
    let found = ssm_core::find_claude();
    if found.path.is_none() {
        let d = ssm_core::claude_bin::BinDirs::for_home(home);
        if d.is_native_install() {
            return ClaudeExe { path: Some(d.exe()), kind: ssm_core::ClaudeKind::Direct };
        }
    }
    found
}

/// hook 으로 받은 pane 상태 (탭 점)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookState {
    /// 프롬프트를 받고 일하는 중
    Working,
    /// 권한(허락)을 기다림
    Permission,
    /// 한동안 입력을 기다림 (알림)
    Waiting,
    /// 답은 마쳤지만 백그라운드 작업(서브에이전트·셸)이 아직 돌고 있음. 끝나면 claude 가 다시 깨어남
    Background,
    /// 답을 마침
    Done,
}

#[derive(Clone, Debug)]
pub struct PaneStatus {
    pub state: HookState,
    pub detail: String,
    /// 바뀔 때마다 오르는 번호 (창이 새 알림인지 알 때 씀)
    pub seq: u64,
}

impl HookState {
    pub fn label(self) -> &'static str {
        match self {
            HookState::Working => "작업 중",
            HookState::Background => "백그라운드 작업 중",
            HookState::Permission => "권한 요청",
            HookState::Waiting => "입력 대기",
            HookState::Done => "완료",
        }
    }
}

/// 업데이트 상태
#[derive(Default)]
pub struct UpdateState {
    /// 확인된 새 버전
    pub available: Option<ssm_core::update::Release>,
    pub checking: bool,
    /// 받는 중이면 진행률
    pub downloading: Option<u8>,
    /// 수동 확인 결과 문구 (설정 창에 잠깐 표시)
    pub message: Option<String>,
}

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// pane 을 다시 띄우거나 복제할 때 쓰는 실행 정보
#[derive(Clone, Debug)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    /// claude 로 띄운 것만 Some (cmd 같은 셸은 None)
    pub account: Option<String>,
    pub session_id: Option<String>,
}

impl LaunchSpec {
    pub fn is_claude(&self) -> bool {
        self.account.is_some()
    }
}

#[derive(Default)]
pub struct Data {
    pub sessions: Vec<SessionInfo>,
    pub project_labels: HashMap<String, String>,
    pub favorites: HashSet<String>,
    pub pinned: Vec<ssm_core::PinnedProject>,
    /// 최상위 폴더 경로
    pub roots: Vec<String>,
    pub accounts: Vec<Account>,
    pub label_map: HashMap<String, String>,
    pub session_map: HashMap<String, String>,
    pub load_error: Option<String>,
}

#[derive(Default)]
pub struct Usage {
    pub report: Option<UsageReport>,
    pub oauth: Option<OauthUsage>,
    pub per_account: Vec<AccountOauthUsage>,
    pub sessions: HashMap<String, SessionUsage>,
}

/// 새 세션 id 를 아직 모르는 pane
struct Probe {
    since_ms: i64,
    cwd: Option<String>,
}

pub struct Shared {
    pub paths: Paths,
    pub cfg: AppConfig,
    pub exe: ClaudeExe,
    pub theme: &'static ThemeDef,
    pub pal: Pal,
    pub prefs: Prefs,
    prefs_saved: Prefs,
    pub data: Data,
    pub usage: Usage,
    pub bg: Bg,
    /// 닫은 탭 (Ctrl+Shift+T)
    pub closed: Vec<(LaunchSpec, String)>,
    /// pane id → 상태줄이 따라가는 세션
    pub tracked: HashMap<String, String>,
    probes: HashMap<String, Probe>,
    pub next_id: u64,
    /// 설정에서 기본 글자 크기를 바꾼 횟수 (열린 탭이 따라갈 때만 씀; Ctrl+휠은 안 올림)
    pub size_rev: u64,
    /// 열려 있는 claude pane (open-sessions.json 과 같은 내용, terminal_id = pane id)
    pub open: Vec<ssm_core::OpenSessionEntry>,
    /// 프로그램이 끝난 pane
    pub exited: HashSet<String>,
    /// pane 이 끝난 시각 (복원 기록에서 빼는 시점)
    exited_at: HashMap<String, Instant>,
    /// 지난번 실행의 창·탭 배치 (시작할 때 한 번 꺼내 씀)
    restore_layout: Option<ssm_core::OpenLayout>,
    /// 시작 복원이 끝나 배치를 저장해도 됨 (그 전에 빈 배치로 덮지 않게)
    layout_ready: bool,
    /// 마지막으로 저장한 배치 (바뀔 때만 저장)
    last_layout: Option<ssm_core::OpenLayout>,
    /// Claude Code 실행 파일 점검 상태
    pub bin: BinState,
    /// 실행 차례를 기다리는 pane (앞부터)
    start_queue: VecDeque<String>,
    /// 아직 실행 안 한 대기 pane
    waiting: HashSet<String>,
    /// 지금 막 실행한 pane 과 그 시각 (SessionStart 가 오면 다음)
    starting: Option<(String, Instant)>,
    /// 지금 활성 탭의 세션 (사이드바 강조)
    pub active_session: Option<String>,
    /// 세션 목록을 다시 읽은 횟수 (탭 자동 제목이 따라갈 때 씀)
    pub data_rev: u64,
    /// 창 사이 명령 (순번, 명령)
    pub cmds: Vec<(u64, WsCmd)>,
    cmd_seq: u64,
    pub update: UpdateState,
    /// 업데이트 설치를 시작해서 앱을 끝내야 함
    pub quit_requested: bool,
    /// pane id → hook 상태
    pub pane_status: HashMap<String, PaneStatus>,
    status_seq: u64,
    /// pane id → hook 이 알려 준 지금 세션 id (/clear·갈래치기로 바뀔 수 있음)
    pub pane_sid: HashMap<String, String>,
    /// claude 에 붙이는 hooks 설정 파일
    hooks_file: Option<std::path::PathBuf>,
    /// 열린 창들 (탭을 다른 창에 놓을 때 찾음)
    pub windows: Vec<(AnyWindowHandle, WeakEntity<crate::workspace::Workspace>)>,
    _poll: Task<()>,
}

impl Shared {
    pub fn new(paths: Paths, cx: &mut Context<Self>) -> Self {
        let cfg = paths.load_config();
        let theme = ssm_term::theme_by_id(cfg.terminal_theme.as_deref());
        let prefs: Prefs = paths.load_native();
        let bg = Bg::start(paths.clone());
        let poll = cx.spawn(async move |this, cx| {
            let mut ticks = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                ticks += 1;
                if this
                    .update(cx, |this, cx| {
                        let mut changed = this.handle_bg();
                        // 대기 pane 을 순서대로 하나씩 실행
                        changed |= this.pump_starts();
                        // 창·탭 배치가 바뀌었으면 저장 (Tabsy 업데이트로 끝나기 직전에도 여기서 먼저 저장됨)
                        this.save_layout_if_changed(cx);
                        this.update_wanted();
                        // 10초마다, 대화 전 세션이 있으면 3초마다 (첫 메시지 뒤 목록에 올라오는 걸 빨리 반영)
                        if ticks % 25 == 0 || (ticks % 8 == 0 && !this.pending_sessions().is_empty()) {
                            this.reload();
                            changed = true;
                        }
                        // 확인용 숨긴 창은 사용자 설정을 저장하지 않음
                        if this.prefs != this.prefs_saved && !crate::offscreen() {
                            let _ = this.paths.save_native(&this.prefs);
                            this.prefs_saved = this.prefs.clone();
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let (oauth, multi) = paths.restore_oauth_caches();
        let mut s = Self {
            exe: pick_claude_exe(&paths.home),
            pal: Pal::new(theme),
            theme,
            cfg,
            prefs_saved: prefs.clone(),
            prefs,
            data: Data::default(),
            usage: Usage { oauth, per_account: paths.cached_usages_per_account(&multi), ..Default::default() },
            bg,
            closed: vec![],
            tracked: HashMap::new(),
            probes: HashMap::new(),
            next_id: 1,
            size_rev: 0,
            open: vec![],
            exited: HashSet::new(),
            exited_at: HashMap::new(),
            // 확인용 숨긴 창은 사용자 기록을 건드리지 않음
            restore_layout: crate::persist_enabled().then(|| paths.load_last_layout()),
            layout_ready: false,
            last_layout: None,
            bin: BinState::default(),
            start_queue: VecDeque::new(),
            waiting: HashSet::new(),
            starting: None,
            active_session: None,
            data_rev: 0,
            cmds: vec![],
            cmd_seq: 0,
            update: UpdateState::default(),
            quit_requested: false,
            pane_status: HashMap::new(),
            status_seq: 0,
            pane_sid: HashMap::new(),
            hooks_file: paths.app_dir().ok().and_then(|d| crate::hook::write_settings(&d)),
            windows: vec![],
            _poll: poll,
            paths,
        };
        s.reload();
        s
    }

    pub fn look(&self) -> TermLook {
        TermLook {
            theme: self.theme.term,
            family: self.prefs.term_font.clone().into(),
            fallbacks: vec![self.prefs.ko_font.clone(), "D2Coding".into(), "Malgun Gothic".into()],
            font_size: self.prefs.term_size,
            line_height: self.prefs.line_height,
            letter_spacing: self.prefs.letter_spacing,
            // 색 보정 없이 원래 색 그대로 (Claude Code 의 흐린 힌트·diff 배경, 옛 앱과 같음)
            min_contrast: 1.0,
            cursor_blink: self.prefs.cursor_blink,
            search: ssm_term::SearchColors { matched: self.theme.ui.bg4, current: self.theme.ui.accent },
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn reload(&mut self) {
        self.data_rev += 1;
        let p = &self.paths;
        match p.scan_all_sessions() {
            Ok(s) => {
                self.data.sessions = s;
                self.data.load_error = None;
            }
            Err(e) => self.data.load_error = Some(e),
        }
        self.data.project_labels = p.load_project_labels();
        self.data.favorites = p.get_favorite_sessions().unwrap_or_default().into_iter().collect();
        self.data.pinned = p.load_pinned_projects();
        self.data.roots = p.load_project_roots();
        self.data.accounts = p.load_accounts();
        self.data.label_map = p.load_label_account_map();
        self.data.session_map = p.load_session_account_map();
    }

    fn handle_bg(&mut self) -> bool {
        let mut changed = false;
        while let Ok(m) = self.bg.rx.try_recv() {
            changed = true;
            match m {
                bg::Msg::Usage(r) => self.usage.report = Some(r),
                bg::Msg::SessionUsages(m) => self.usage.sessions = m,
                bg::Msg::NewSession(pane_id, sid) => {
                    if self.probes.remove(&pane_id).is_some() {
                        self.tracked.insert(pane_id, sid);
                        self.reload();
                    }
                }
                bg::Msg::Oauth(round) => {
                    if let Some(list) = round.refreshed_accounts {
                        self.data.accounts = list;
                    }
                    if let Some(u) = round.default_usage {
                        self.usage.oauth = Some(u);
                    }
                    self.usage.per_account = round.per_account;
                }
                bg::Msg::OauthCached(def, per) => {
                    if def.is_some() {
                        self.usage.oauth = def;
                    }
                    if !per.is_empty() {
                        self.usage.per_account = per;
                    }
                }
                bg::Msg::Accounts(list) => self.data.accounts = list,
                bg::Msg::UpdateChecked(kind, r) => {
                    self.update.checking = false;
                    match r {
                        Ok(Some(rel)) => {
                            self.update.available = Some(rel);
                            self.update.message = None;
                            // 시작 직후·수동 확인은 바로 묻고, 6시간 확인은 사이드바 표시만
                            if kind != bg::UpdateKind::Background {
                                self.push_cmd(WsCmd::AskUpdate);
                            }
                        }
                        Ok(None) => {
                            if kind == bg::UpdateKind::Manual {
                                self.update.message = Some(format!("최신 버전입니다 (v{APP_VERSION})."));
                            }
                        }
                        Err(e) => {
                            if kind == bg::UpdateKind::Manual {
                                self.update.message = Some(format!("업데이트 확인 실패: {e}"));
                            }
                        }
                    }
                }
                bg::Msg::UpdateProgress(p) => self.update.downloading = Some(p),
                bg::Msg::Hook(m) => self.on_hook(m),
                bg::Msg::UpdateDownloaded(r) => {
                    self.update.downloading = None;
                    match r {
                        Ok(path) => {
                            match ssm_core::update::launch_installer(&path) {
                                // 설치 파일이 앱을 바꿔 끼우고 다시 띄움 → 여기서는 끝냄 (열린 세션 기록은 남아 다시 열림)
                                Ok(()) => self.quit_requested = true,
                                Err(e) => self.update.message = Some(format!("업데이트 설치 실패: {e}")),
                            }
                        }
                        Err(e) => self.update.message = Some(format!("업데이트 설치 실패: {e}")),
                    }
                }
                bg::Msg::Error(e) => eprintln!("{e}"),
                bg::Msg::BinStage(st) => {
                    use ssm_core::claude_bin::Stage;
                    self.bin.phase = match st {
                        Stage::WaitingLock => BinPhase::WaitingLock,
                        Stage::Checking => BinPhase::Checking,
                        Stage::Updating => BinPhase::Updating,
                    };
                }
                bg::Msg::BinDone(r) => self.on_bin_done(*r),
            }
        }
        changed
    }

    fn update_wanted(&mut self) {
        let mut w = self.bg.wanted.lock().unwrap();
        w.sessions = self.tracked.values().cloned().collect();
        w.probes = self.probes.iter().map(|(id, p)| bg::Probe { pane_id: id.clone(), since_ms: p.since_ms, project: p.cwd.clone() }).collect();
    }

    /// 새 pane 등록: --resume 이면 바로 추적, 새 세션이면 찾기 시작
    pub fn register_pane(&mut self, pane_id: &str, spec: &LaunchSpec) {
        match &spec.session_id {
            Some(sid) => {
                self.tracked.insert(pane_id.to_string(), sid.clone());
            }
            None if spec.is_claude() => {
                self.probes.insert(pane_id.to_string(), Probe { since_ms: util::now_ms() - 5000, cwd: spec.cwd.clone() });
            }
            None => {}
        }
    }

    pub fn unregister_pane(&mut self, pane_id: &str) {
        self.waiting.remove(pane_id);
        self.tracked.remove(pane_id);
        self.probes.remove(pane_id);
        // 닫힌 pane 의 권한 요청·완료 표시도 지움 (안 지우면 작업 표시줄 뱃지에 계속 남음)
        self.pane_status.remove(pane_id);
    }

    /// 열렸지만 아직 목록에 없는 세션 (첫 메시지 전) → 사이드바 임시 행 (옛 앱 v1.2.7)
    pub fn pending_sessions(&self) -> Vec<SessionInfo> {
        let listed: HashSet<&str> = self.data.sessions.iter().map(|s| s.session_id.as_str()).collect();
        let norm = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let mut seen = HashSet::new();
        let mut out = vec![];
        for e in &self.open {
            if self.exited.contains(&e.terminal_id) || e.cwd.is_empty() || listed.contains(e.session_id.as_str()) || !seen.insert(e.session_id.clone()) {
                continue;
            }
            let folder = self
                .data
                .sessions
                .iter()
                .find(|s| norm(&s.project_path) == norm(&e.cwd))
                .map(|s| s.project_folder.clone())
                .unwrap_or_else(|| ssm_core::encode_path_to_folder(&e.cwd));
            let t = if e.started_at.is_empty() { chrono::Utc::now().to_rfc3339() } else { e.started_at.clone() };
            out.push(SessionInfo {
                session_id: e.session_id.clone(),
                first_prompt: String::new(),
                summary: String::new(),
                message_count: 0,
                created: t.clone(),
                modified: t,
                git_branch: String::new(),
                project_path: e.cwd.clone(),
                project_folder: folder,
                labels: vec![],
                custom_title: String::new(),
                account_name: if e.account_name.is_empty() { ssm_core::DEFAULT_ACCOUNT_NAME.into() } else { e.account_name.clone() },
                ai_title: String::new(),
                is_oneshot: false,
            });
        }
        out
    }

    /// 열린 세션 id (끝난 pane 제외, 중복 제거)
    /// 세션의 hook 상태 (그 세션을 띄운 창 중 가장 급한 것: 권한 > 작업 > 완료)
    pub fn session_state(&self, sid: &str) -> Option<HookState> {
        let rank = |h: HookState| match h {
            HookState::Permission => 3,
            HookState::Working | HookState::Background => 2,
            HookState::Done | HookState::Waiting => 1,
        };
        self.pane_sid
            .iter()
            .filter(|(_, s)| s.as_str() == sid)
            .filter_map(|(pane, _)| self.pane_status.get(pane).map(|p| p.state))
            .max_by_key(|h| rank(*h))
    }

    pub fn open_session_ids(&self) -> HashSet<String> {
        self.open.iter().filter(|e| !self.exited.contains(&e.terminal_id)).map(|e| e.session_id.clone()).collect()
    }

    /// 띄우기 직전: 같은 --session-id 가 이미 열려 있으면 claude 가 거부하므로
    /// 대화 파일이 있으면 --resume 으로, 없으면 새 id 로 (옛 앱 pty_spawn 규칙)
    pub fn prepare_spawn(&self, spec: &mut LaunchSpec) {
        if !spec.is_claude() {
            return;
        }
        // hooks 설정 붙이기 (상태 표시용, 사용자 설정에 더해짐)
        if let Some(f) = &self.hooks_file {
            if !spec.args.iter().any(|a| a == "--settings") {
                spec.args.push("--settings".into());
                spec.args.push(f.to_string_lossy().to_string());
            }
        }
        let Some(i) = spec.args.iter().position(|a| a == "--session-id") else { return };
        let Some(id) = spec.args.get(i + 1).cloned() else { return };
        // 대화 파일이 이미 있으면 (닫은 탭 다시 열기·복제 등) --session-id 는 거부되므로 --resume 으로
        if self.paths.session_jsonl_exists(&id) {
            set_session_arg(&mut spec.args, "--resume", &id);
        } else if self.open_session_ids().contains(&id) {
            let new_id = uuid::Uuid::new_v4().to_string();
            set_session_arg(&mut spec.args, "--session-id", &new_id);
            spec.session_id = Some(new_id);
        }
    }

    /// pane 을 띄웠으면 열린 세션으로 기록
    pub fn remember_open(&mut self, pane_id: &str, spec: &LaunchSpec, title: &str) {
        let (Some(sid), Some(account)) = (spec.session_id.clone(), spec.account.clone()) else { return };
        let prefix = self.exe.command_prefix().1;
        let claude_args = if spec.args.starts_with(&prefix) { &spec.args[prefix.len()..] } else { &spec.args[..] };
        let (_, mut args) = ssm_core::split_session_args(claude_args);
        // hooks 설정은 기록하지 않음 (옛 앱이 복원할 때 필요 없음)
        if let Some(i) = args.iter().position(|a| a == "--settings") {
            args.drain(i..(i + 2).min(args.len()));
        }
        let env = spec.env.iter().filter(|(k, _)| k == "CLAUDE_CONFIG_DIR").cloned().collect();
        self.open.push(ssm_core::OpenSessionEntry {
            terminal_id: pane_id.to_string(),
            session_id: sid,
            cwd: spec.cwd.clone().unwrap_or_default(),
            args,
            env,
            title: title.to_string(),
            account_name: account,
            started_at: chrono::Utc::now().to_rfc3339(),
        });
    }

    /// 사용자가 직접 닫은 pane: 다음 실행 때 복원하지 않음
    pub fn forget_open(&mut self, pane_id: &str) {
        self.open.retain(|e| e.terminal_id != pane_id);
        self.exited.remove(pane_id);
        self.exited_at.remove(pane_id);
        self.waiting.remove(pane_id);
    }

    /// pane 의 프로그램이 끝남
    pub fn mark_exited(&mut self, pane_id: &str) {
        self.exited.insert(pane_id.to_string());
        self.exited_at.entry(pane_id.to_string()).or_insert_with(Instant::now);
    }

    /// 지난번 창·탭 배치 (설정이 켜져 있고 대화 파일이 있는 세션만). 한 번만 꺼냄
    pub fn take_restore(&mut self) -> Option<ssm_core::OpenLayout> {
        self.layout_ready = true;
        let layout = self.restore_layout.take()?;
        if !self.cfg.restore_sessions() {
            return None;
        }
        let paths = self.paths.clone();
        Some(layout.sanitize(|e| paths.session_jsonl_exists(&e.session_id)))
    }

    /// 복원 기록 한 줄 → 다시 띄울 실행 정보와 제목
    pub fn spec_from_entry(&self, e: &ssm_core::OpenSessionEntry) -> (LaunchSpec, String) {
        let account = if e.account_name.is_empty() { ssm_core::DEFAULT_ACCOUNT_NAME.to_string() } else { e.account_name.clone() };
        if let Some(acc) = self.account(&account) {
            self.paths.ensure_claude_theme(acc, self.claude_theme());
        }
        let (program, mut args) = self.exe.command_prefix();
        args.extend(e.args.iter().cloned());
        args.push("--resume".into());
        args.push(e.session_id.clone());
        let mut env = vec![("TERM".to_string(), "xterm-256color".to_string())];
        env.extend(e.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        let spec = LaunchSpec {
            program,
            args,
            cwd: (!e.cwd.is_empty()).then(|| e.cwd.clone()),
            env,
            env_remove: ssm_core::inherited_env_to_remove(),
            account: Some(account),
            session_id: Some(e.session_id.clone()),
        };
        let title = if e.title.is_empty() { "claude".to_string() } else { e.title.clone() };
        (spec, title)
    }

    // ───────── 순서대로 실행 ─────────

    /// claude 를 지금 띄워도 되는지 (Claude Code 점검·업데이트 중이 아님)
    pub fn gate_open(&self) -> bool {
        matches!(self.bin.phase, BinPhase::Ready | BinPhase::Broken(_))
    }

    /// 대기 pane 을 실행 줄 맨 뒤에
    pub fn enqueue_start(&mut self, pane_id: &str) {
        self.waiting.insert(pane_id.to_string());
        self.start_queue.push_back(pane_id.to_string());
    }

    /// 대기 pane 을 실행함
    pub fn mark_started(&mut self, pane_id: &str) {
        self.waiting.remove(pane_id);
    }

    /// 아직 실행 안 한 대기 pane 수
    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_waiting(&self, pane_id: &str) -> bool {
        self.waiting.contains(pane_id)
    }

    /// 앞 pane 이 떴으면(SessionStart·끝남·닫힘·시간 초과) 다음 대기 pane 실행을 창에 알림. 알렸으면 true
    pub fn pump_starts(&mut self) -> bool {
        if !self.gate_open() {
            return false;
        }
        if let Some((id, at)) = &self.starting {
            let closed = !self.open.iter().any(|e| &e.terminal_id == id) && !self.waiting.contains(id);
            let done = self.pane_sid.contains_key(id) || self.exited.contains(id) || closed || at.elapsed() > START_GAP_MAX;
            if !done {
                return false;
            }
            self.starting = None;
        }
        while let Some(id) = self.start_queue.pop_front() {
            if self.waiting.contains(&id) {
                self.starting = Some((id.clone(), Instant::now()));
                self.push_cmd(WsCmd::StartPane(id));
                return true;
            }
        }
        false
    }

    // ───────── 창·탭 배치 저장 ─────────

    /// 지금 모든 창의 배치. 세션이 아닌 pane(cmd 셸)과 끝난 지 오래된 pane 은 뺌.
    /// (Workspace 를 읽으므로 Workspace 를 고치는 중에는 부르면 안 됨)
    pub fn layout_now(&self, cx: &App) -> ssm_core::OpenLayout {
        let windows = self.windows.iter().filter_map(|(_, w)| w.upgrade()).map(|w| w.read(cx).snapshot(&self.open)).collect();
        let gone = |id: &str| self.exited_at.get(id).is_some_and(|t| t.elapsed() > EXITED_GRACE);
        ssm_core::OpenLayout { version: ssm_core::open_sessions::LAYOUT_VERSION, windows }.sanitize(|e| !gone(&e.terminal_id))
    }

    /// 배치가 바뀌었으면 저장 (open-layout.json + 탭 순서의 open-sessions.json)
    pub fn save_layout_if_changed(&mut self, cx: &App) {
        if !self.layout_ready || !crate::persist_enabled() {
            return;
        }
        let l = self.layout_now(cx);
        if self.last_layout.as_ref() != Some(&l) && self.paths.save_open_layout(&l).is_ok() {
            self.last_layout = Some(l);
        }
    }

    fn on_bin_done(&mut self, r: ssm_core::claude_bin::MaintainReport) {
        self.bin.phase = match &r.broken {
            Some(b) => BinPhase::Broken(b.clone()),
            None => BinPhase::Ready,
        };
        if r.version.is_some() {
            self.bin.version = r.version.clone();
        }
        self.bin.message = Some(bin_summary(&r)).filter(|m| !m.is_empty());
        // 되살렸으면 그 경로로 (원래 찾은 파일이 없을 때만 다시 찾음)
        if self.exe.path.as_ref().is_none_or(|p| !p.exists()) {
            self.exe = pick_claude_exe(&self.paths.home);
        }
        match &r.broken {
            Some(b) if !self.bin.alerted => {
                self.bin.alerted = true;
                self.push_cmd(WsCmd::Alert(format!(
                    "Claude Code 를 실행할 수 없습니다.\n{b}\n\n자동 복구도 실패했습니다. PowerShell 에서 다시 설치해 주세요:\nirm https://claude.ai/install.ps1 | iex"
                )));
            }
            Some(_) => {}
            None => self.bin.alerted = false,
        }
        self.bin.last = Some(r);
    }

    pub fn remember_closed(&mut self, spec: LaunchSpec, title: String) {
        if spec.is_claude() {
            self.closed.push((spec, title));
            if self.closed.len() > 20 {
                self.closed.remove(0);
            }
        }
    }

    // ───────── 세션·계정 도우미 ─────────

    pub fn account(&self, name: &str) -> Option<&Account> {
        self.data.accounts.iter().find(|a| a.name == name)
    }

    pub fn session(&self, sid: &str) -> Option<&SessionInfo> {
        self.data.sessions.iter().find(|s| s.session_id == sid)
    }

    /// 세션 계정: 세션 고정 > 라벨 매핑 > 세션 기록 > default
    pub fn session_account(&self, s: &SessionInfo) -> String {
        let name = ssm_core::resolve_account_name_with(Some(&s.session_id), &s.labels, &self.data.accounts, &self.data.session_map, &self.data.label_map);
        if name == ssm_core::DEFAULT_ACCOUNT_NAME && !s.account_name.is_empty() && self.account(&s.account_name).is_some() {
            return s.account_name.clone();
        }
        name
    }

    pub fn project_label(&self, folder: &str) -> Option<&String> {
        self.data.project_labels.get(folder).filter(|s| !s.is_empty())
    }

    fn set_status(&mut self, pane: &str, state: HookState, detail: String) {
        self.status_seq += 1;
        self.pane_status.insert(pane.to_string(), PaneStatus { state, detail, seq: self.status_seq });
    }

    /// Claude Code hook 처리
    fn on_hook(&mut self, m: crate::hook::HookMsg) {
        let pane = m.pane.as_str();
        let s = |k: &str| m.data.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        match m.event.as_str() {
            "SessionStart" => {
                // /clear·갈래치기로 세션 id 가 바뀌면 추적·복원 기록도 새 id 로
                let sid = s("session_id");
                if !sid.is_empty() {
                    self.tracked.insert(pane.to_string(), sid.clone());
                    self.probes.remove(pane);
                    self.pane_sid.insert(pane.to_string(), sid.clone());
                    for e in self.open.iter_mut().filter(|e| e.terminal_id == pane) {
                        if e.session_id != sid {
                            e.session_id = sid.clone();
                        }
                    }
                }
                self.pane_status.remove(pane);
            }
            "UserPromptSubmit" => self.set_status(pane, HookState::Working, String::new()),
            // 도구를 쓰기 시작함: 끝난 뒤(초록) 에이전트 완료 알림 등으로 다시 일을 시작해도 파랑으로
            "PreToolUse" => {
                if !matches!(self.pane_status.get(pane).map(|p| p.state), Some(HookState::Working)) {
                    self.set_status(pane, HookState::Working, String::new());
                }
            }
            "PermissionRequest" => self.set_status(pane, HookState::Permission, s("tool_name")),
            "Notification" => {
                let msg = s("message");
                let kind = s("notification_type");
                if kind.contains("permission") || msg.to_lowercase().contains("permission") {
                    self.set_status(pane, HookState::Permission, msg);
                } else if !matches!(self.pane_status.get(pane).map(|p| p.state), Some(HookState::Done | HookState::Background)) {
                    self.set_status(pane, HookState::Waiting, msg);
                }
            }
            "Stop" => {
                let (state, detail) = stop_state(&m.data);
                self.set_status(pane, state, detail);
            }
            "SessionEnd" => {
                self.pane_status.remove(pane);
            }
            _ => {}
        }
    }

    /// (권한 요청 탭 수, 완료·입력 대기 탭 수) — 모든 창 합계 (작업 표시줄 뱃지·창 제목)
    pub fn attention(&self) -> (usize, usize) {
        let mut perm = 0;
        let mut done = 0;
        for st in self.pane_status.values() {
            match st.state {
                HookState::Permission => perm += 1,
                HookState::Done | HookState::Waiting => done += 1,
                HookState::Working | HookState::Background => {}
            }
        }
        (perm, done)
    }

    /// 권한 요청·완료·입력 대기 표시를 모두 지움 (설정의 수동 초기화). 작업 중 표시는 남김
    pub fn clear_attention(&mut self) {
        self.pane_status.retain(|_, st| matches!(st.state, HookState::Working | HookState::Background));
    }

    /// 사용자가 pane 에 키를 눌렀으면: 권한 요청은 답한 것으로 보고 다시 작업 중
    pub fn on_typed(&mut self, pane: &str) {
        if matches!(self.pane_status.get(pane).map(|p| p.state), Some(HookState::Permission)) {
            self.set_status(pane, HookState::Working, String::new());
        }
    }

    /// 보고 있는 pane 의 완료·입력 대기 표시는 지움
    pub fn clear_seen(&mut self, pane: &str) -> bool {
        if matches!(self.pane_status.get(pane).map(|p| p.state), Some(HookState::Done | HookState::Waiting)) {
            self.pane_status.remove(pane);
            return true;
        }
        false
    }

    /// claude pane 에 줄 환경 변수 (hook 이 이 pane 을 알게)
    pub fn hook_env(&self, pane_id: &str) -> Vec<(String, String)> {
        if self.bg.hook_port == 0 || self.hooks_file.is_none() {
            return vec![];
        }
        vec![(crate::hook::ENV_PORT.into(), self.bg.hook_port.to_string()), (crate::hook::ENV_PANE.into(), pane_id.to_string())]
    }

    pub fn push_cmd(&mut self, c: WsCmd) {
        self.cmd_seq += 1;
        self.cmds.push((self.cmd_seq, c));
        if self.cmds.len() > 50 {
            self.cmds.remove(0);
        }
    }

    pub fn last_cmd_seq(&self) -> u64 {
        self.cmd_seq
    }

    /// 탭 제목 `프로젝트:제목` (옛 앱 buildTabTitle: 직접 이름 > 자동 제목 > 라벨 > 첫 프롬프트 40자)
    pub fn tab_title(&self, sid: Option<&str>, path: &str, folder: &str) -> String {
        let project = self.project_label(folder).cloned().unwrap_or_else(|| util::last_segment(path));
        let title = sid.and_then(|id| self.session(id)).and_then(|s| {
            if !s.custom_title.is_empty() {
                Some(s.custom_title.clone())
            } else if !s.ai_title.is_empty() {
                Some(s.ai_title.clone())
            } else if let Some(l) = s.labels.first() {
                Some(l.clone())
            } else {
                let t = util::session_title(s);
                (t != "(내용 없음)").then(|| util::take_chars(&t, 40))
            }
        });
        match (project.is_empty(), title) {
            (false, Some(t)) => format!("{project}:{t}"),
            (false, None) => project,
            (true, Some(t)) => t,
            (true, None) => "Claude".into(),
        }
    }

    /// claude 실행 정보 (옛 open_session 의 인자·계정 규칙)
    pub fn claude_spec(&self, sid: Option<&str>, path: &str, model: Option<&str>, account: Option<&str>) -> LaunchSpec {
        let acc = self.paths.resolve_launch_account(sid, account);
        // Claude Code 테마를 앱 테마(라이트·다크)에 맞춤
        self.paths.ensure_claude_theme(&acc, self.claude_theme());
        let mut cmd = self.paths.build_claude_command(&self.exe, sid, model, false, &acc);
        apply_permission_mode(&mut cmd.args, &self.permission_mode());
        // 새 세션도 id 를 미리 정해서 바로 추적 (옛 앱 v1.2.0 --session-id)
        let sid = match sid {
            Some(s) => s.to_string(),
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                cmd.args.push("--session-id".into());
                cmd.args.push(id.clone());
                id
            }
        };
        LaunchSpec { program: cmd.program, args: cmd.args, cwd: Some(path.to_string()), env: cmd.env, env_remove: cmd.env_remove, account: Some(acc.name), session_id: Some(sid) }
    }

    /// 세션 재개용 실행 정보 + 제목
    pub fn resume_spec(&self, sid: &str, model: Option<&str>, account: Option<&str>) -> Option<(LaunchSpec, String)> {
        let s = self.session(sid)?;
        let account = account.map(str::to_string).unwrap_or_else(|| self.session_account(s));
        let spec = self.claude_spec(Some(sid), &s.project_path, model, Some(&account));
        Some((spec, self.tab_title(Some(sid), &s.project_path, &s.project_folder)))
    }

    /// 지금 쓸 권한 모드 ("" = Claude 설정 따름)
    pub fn permission_mode(&self) -> String {
        match &self.prefs.permission_mode {
            Some(m) => m.clone(),
            None if self.cfg.skip_permissions() => "bypassPermissions".into(),
            None => String::new(),
        }
    }

    /// 권한 모드 바꾸기 (옛 앱과 같이 쓰는 config.json 의 '권한 무시' 도 맞춰 둠)
    pub fn set_permission_mode(&mut self, mode: &str) {
        self.prefs.permission_mode = Some(mode.to_string());
        let _ = self.paths.set_skip_permissions(mode == "bypassPermissions");
        self.cfg = self.paths.load_config();
    }

    /// 앱 테마에 맞는 Claude Code 테마. ansi 판은 터미널 색(앱 테마)을 그대로 쓰지만 diff 배경 같은 truecolor 색이 빠짐
    pub fn claude_theme(&self) -> &'static str {
        match (self.theme.light, self.prefs.claude_ansi) {
            (true, true) => "light-ansi",
            (false, true) => "dark-ansi",
            (true, false) => "light",
            (false, false) => "dark",
        }
    }

    /// 모든 계정의 Claude Code 테마를 앱 테마에 맞춤 (앱 테마를 바꿀 때)
    pub fn sync_claude_theme(&self) {
        let want = self.claude_theme();
        for a in &self.data.accounts {
            self.paths.ensure_claude_theme(a, want);
        }
        self.paths.ensure_claude_theme(&Account::default_account(), want);
    }

    pub fn set_theme(&mut self, id: &str, cx: &mut App) {
        self.theme = ssm_term::theme_by_id(Some(id));
        self.pal = Pal::new(self.theme);
        let _ = self.paths.set_terminal_theme(id);
        self.cfg = self.paths.load_config();
        crate::theme::apply(self.theme, &self.prefs.ui_font, &self.prefs.term_font, self.prefs.ui_size, cx);
        self.sync_claude_theme();
    }
}

/// 끝나면 claude 가 결과를 받아 답을 이어 쓰는 백그라운드 작업. 이게 돌면 완료로 넘기지 않는다
fn wakes_claude(kind: &str) -> bool {
    matches!(kind, "subagent" | "workflow")
}

/// Stop hook 입력 → 상태.
/// 서브에이전트·워크플로가 돌면 완료가 아니라 백그라운드 (끝나면 claude 가 다시 깨어나 일함).
/// 셸 등은 서버·감시처럼 안 끝나는 게 흔해서 완료로 넘기고, 툴팁에 실행 중이라고만 남긴다.
fn stop_state(data: &serde_json::Value) -> (HookState, String) {
    let running: Vec<&str> = data
        .get("background_tasks")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter(|t| t.get("status").and_then(|s| s.as_str()) == Some("running")).map(|t| t.get("type").and_then(|s| s.as_str()).unwrap_or("")).collect())
        .unwrap_or_default();
    if running.is_empty() {
        return (HookState::Done, String::new());
    }
    let count = |f: &dyn Fn(&str) -> bool| running.iter().filter(|t| f(t)).count();
    let parts: Vec<String> = [
        ("서브에이전트", count(&|t| t == "subagent")),
        ("워크플로", count(&|t| t == "workflow")),
        ("셸", count(&|t| t == "shell")),
        ("작업", count(&|t| !matches!(t, "subagent" | "workflow" | "shell"))),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(name, n)| format!("{name} {n}개"))
    .collect();
    let detail = format!("{} 실행 중", parts.join(", "));
    if running.iter().any(|t| wakes_claude(t)) {
        (HookState::Background, detail)
    } else {
        (HookState::Done, detail)
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_permission_mode, stop_state, HookState};

    #[test]
    fn stop_waits_for_background_tasks() {
        let none = serde_json::json!({ "background_tasks": [] });
        assert_eq!(stop_state(&none), (HookState::Done, String::new()));
        assert_eq!(stop_state(&serde_json::json!({})), (HookState::Done, String::new()));
        // 실제 claude 2.1.333 이 보낸 모양
        let running = serde_json::json!({ "background_tasks": [
            { "id": "a1", "type": "subagent", "status": "running", "description": "Sleep 30", "agent_type": "general-purpose" },
            { "id": "b1", "type": "shell", "status": "running", "description": "Sleep 20", "command": "sleep 20" },
            { "id": "c1", "type": "shell", "status": "completed", "description": "old" }
        ]});
        assert_eq!(stop_state(&running), (HookState::Background, "서브에이전트 1개, 셸 1개 실행 중".to_string()));
        // 셸만 돌면 완료 (개발 서버·감시처럼 안 끝나는 셸 때문에 초록이 안 뜨지 않게)
        let shell = serde_json::json!({ "background_tasks": [{ "id": "b1", "type": "shell", "status": "running" }] });
        assert_eq!(stop_state(&shell), (HookState::Done, "셸 1개 실행 중".to_string()));
        let wf = serde_json::json!({ "background_tasks": [{ "id": "w", "type": "workflow", "status": "running" }] });
        assert_eq!(stop_state(&wf), (HookState::Background, "워크플로 1개 실행 중".to_string()));
        // 처음 보는 종류는 막지 않음
        let other = serde_json::json!({ "background_tasks": [{ "id": "m", "type": "monitor", "status": "running" }] });
        assert_eq!(stop_state(&other), (HookState::Done, "작업 1개 실행 중".to_string()));
    }

    #[test]
    fn permission_mode_args() {
        let mut a: Vec<String> = ["--resume", "x", "--dangerously-skip-permissions"].map(String::from).to_vec();
        apply_permission_mode(&mut a, "plan");
        assert_eq!(a, ["--resume", "x", "--permission-mode", "plan", "--allow-dangerously-skip-permissions"]);
        apply_permission_mode(&mut a, "auto");
        assert_eq!(a, ["--resume", "x", "--permission-mode", "auto", "--allow-dangerously-skip-permissions"]);
        apply_permission_mode(&mut a, "");
        assert_eq!(a, ["--resume", "x", "--allow-dangerously-skip-permissions"]);
        apply_permission_mode(&mut a, "bypassPermissions");
        assert_eq!(a, ["--resume", "x", "--dangerously-skip-permissions"]);
    }
}
