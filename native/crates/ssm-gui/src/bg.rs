//! 백그라운드 작업. 옛 앱의 루프 두 개(3초 로컬 사용량, 90초 계정·OAuth)를 스레드로.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ssm_core::{Account, OauthRound, Paths, SessionUsage, UsageAggregator, UsageReport};

pub enum Msg {
    Usage(UsageReport),
    SessionUsages(HashMap<String, SessionUsage>),
    /// (pane id, 찾은 세션 id)
    NewSession(String, String),
    Oauth(Box<OauthRound>),
    /// 다른 앱이 방금 조회해 둔 디스크 캐시 (같이 씀)
    OauthCached(Option<ssm_core::OauthUsage>, Vec<ssm_core::AccountOauthUsage>),
    Accounts(Vec<Account>),
    Error(String),
    /// 업데이트 확인 결과 (어떻게 확인했는지, 결과)
    UpdateChecked(UpdateKind, Result<Option<ssm_core::update::Release>, String>),
    /// 업데이트 설치 파일 받기 진행 (0~100) / 끝 (설치 파일 경로)
    UpdateProgress(u8),
    UpdateDownloaded(Result<std::path::PathBuf, String>),
    /// Claude Code hook 한 건
    Hook(crate::hook::HookMsg),
    /// Claude Code 실행 파일 점검 진행 단계
    BinStage(ssm_core::claude_bin::Stage),
    /// Claude Code 실행 파일 점검·업데이트 끝
    BinDone(Box<ssm_core::claude_bin::MaintainReport>),
}

/// 업데이트 확인 방식 (옛 앱 v1.2.6): 시작 직후는 바로 묻고, 6시간마다는 표시만, 수동은 결과를 알림
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateKind {
    Startup,
    Background,
    Manual,
}

/// 새 세션 id 를 찾아야 하는 pane
#[derive(Clone)]
pub struct Probe {
    pub pane_id: String,
    pub since_ms: i64,
    pub project: Option<String>,
}

#[derive(Default)]
pub struct Wanted {
    pub sessions: HashSet<String>,
    pub probes: Vec<Probe>,
}

pub struct Bg {
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub wanted: Arc<Mutex<Wanted>>,
    oauth_kick: Sender<()>,
    usage_kick: Sender<()>,
    update_kick: Sender<UpdateKind>,
    bin_kick: Sender<()>,
    /// hook 을 받는 로컬 포트 (0 이면 못 엶)
    pub hook_port: u16,
}

impl Bg {
    pub fn start(paths: Paths) -> Self {
        let (tx, rx) = mpsc::channel();
        let wanted = Arc::new(Mutex::new(Wanted::default()));

        let (usage_kick, usage_rx) = mpsc::channel::<()>();
        {
            let (tx, paths, wanted) = (tx.clone(), paths.clone(), wanted.clone());
            std::thread::Builder::new()
                .name("usage".into())
                .spawn(move || {
                    let mut agg = UsageAggregator::new();
                    let mut last: Option<u64> = None;
                    let mut last_sessions: HashMap<String, SessionUsage> = HashMap::new();
                    loop {
                        let report = agg.aggregate(&paths, None);
                        let sig = report.today.total();
                        if last != Some(sig) {
                            last = Some(sig);
                            let _ = tx.send(Msg::Usage(report));
                        }
                        let (sids, probes) = {
                            let w = wanted.lock().unwrap();
                            (w.sessions.iter().cloned().collect::<Vec<_>>(), w.probes.clone())
                        };
                        let mut map = HashMap::new();
                        for sid in sids {
                            if let Some(u) = agg.session_usage(&paths, &sid) {
                                map.insert(sid, u);
                            }
                        }
                        if map != last_sessions {
                            last_sessions = map.clone();
                            let _ = tx.send(Msg::SessionUsages(map));
                        }
                        for p in probes {
                            if let Some(sid) = paths.find_new_session_since(p.since_ms, p.project.as_deref()) {
                                let _ = tx.send(Msg::NewSession(p.pane_id.clone(), sid));
                            }
                        }
                        let _ = usage_rx.recv_timeout(Duration::from_secs(3));
                    }
                })
                .expect("usage thread");
        }

        let (oauth_kick, oauth_rx) = mpsc::channel::<()>();
        {
            let (tx, paths) = (tx.clone(), paths.clone());
            std::thread::Builder::new()
                .name("oauth".into())
                .spawn(move || loop {
                    // 확인용 창은 조회하지 않음 (API 요청 제한 방지)
                    if std::env::args().any(|a| a == "--dev-offscreen") {
                        return;
                    }
                    // 다른 앱이 80초 안에 조회했으면 그 결과를 같이 씀 (여러 개 켜도 요청이 몰리지 않게)
                    let fresh = std::fs::metadata(paths.oauth_cache_multi_file()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < Duration::from_secs(80));
                    if fresh {
                        let (def, multi) = paths.restore_oauth_caches();
                        let _ = tx.send(Msg::OauthCached(def, paths.cached_usages_per_account(&multi)));
                    } else {
                        let round = paths.oauth_round();
                        let _ = tx.send(Msg::Oauth(Box::new(round)));
                    }
                    let _ = oauth_rx.recv_timeout(Duration::from_secs(90));
                })
                .expect("oauth thread");
        }

        let (update_kick, update_rx) = mpsc::channel::<UpdateKind>();
        {
            let tx = tx.clone();
            std::thread::Builder::new()
                .name("update".into())
                .spawn(move || {
                    // 확인용 창·개발 실행(cargo run)은 자동 확인 안 함 (수동은 됨)
                    // 확인용: TABSY_UPDATE_TEST_VER=2.0.0 이면 그 버전인 척 자동 확인 (개발판에서 업데이트 흐름 시험)
                    let test_ver = std::env::var("TABSY_UPDATE_TEST_VER").ok().filter(|_| cfg!(debug_assertions));
                    let auto = test_ver.is_some() || (!std::env::args().any(|a| a == "--dev-offscreen") && !cfg!(debug_assertions));
                    let mut kind = if auto { Some(UpdateKind::Startup) } else { None };
                    loop {
                        if let Some(k) = kind {
                            let r = ssm_core::update::check_for_update(test_ver.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")));
                            let _ = tx.send(Msg::UpdateChecked(k, r));
                        }
                        // 6시간마다 (옛 앱 UPDATE_CHECK_INTERVAL_MS)
                        kind = match update_rx.recv_timeout(Duration::from_secs(6 * 60 * 60)) {
                            Ok(k) => Some(k),
                            Err(mpsc::RecvTimeoutError::Timeout) => auto.then_some(UpdateKind::Background),
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        };
                    }
                })
                .expect("update thread");
        }

        // Claude Code 실행 파일: 시작할 때 한 번, 그 뒤 6시간마다(Tabsy 업데이트 확인과 같은 주기) 점검·업데이트.
        // 각 세션은 자동 업데이트를 끄고 띄우므로 업데이트는 여기서만 (여러 claude 가 동시에 exe 를 바꿔 끼우다 부딪히지 않게)
        let (bin_kick, bin_rx) = mpsc::channel::<()>();
        {
            let (tx, home) = (tx.clone(), paths.home.clone());
            std::thread::Builder::new()
                .name("claude-bin".into())
                .spawn(move || loop {
                    let report = if crate::persist_enabled() {
                        let mut cfg = ssm_core::claude_bin::MaintainConfig::new(&home, ssm_core::find_claude(), true);
                        // 끝까지 돌리는 테스트용 (개발판만): 작은 가짜 claude.exe 를 깨진 것으로 보지 않게
                        if crate::test_home() {
                            if let Some(n) = std::env::var("TABSY_TEST_MIN_EXE_BYTES").ok().and_then(|v| v.parse().ok()) {
                                cfg.min_bytes = n;
                            }
                        }
                        ssm_core::claude_bin::maintain(&cfg, |st| {
                            let _ = tx.send(Msg::BinStage(st));
                        })
                    } else {
                        // 확인용 숨긴 창은 사용자의 claude 를 건드리지 않음
                        ssm_core::claude_bin::MaintainReport { notes: vec!["확인용 실행이라 점검을 건너뜀".into()], ..Default::default() }
                    };
                    for n in &report.notes {
                        eprintln!("[claude-bin] {n}");
                    }
                    let _ = tx.send(Msg::BinDone(Box::new(report)));
                    match bin_rx.recv_timeout(Duration::from_secs(6 * 60 * 60)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                })
                .expect("claude-bin thread");
        }

        // Claude Code hook → 앱 (127.0.0.1 임의 포트, 한 줄 = 한 건)
        let hook_port = match std::net::TcpListener::bind("127.0.0.1:0") {
            Ok(l) => {
                let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
                let tx = tx.clone();
                std::thread::Builder::new()
                    .name("hooks".into())
                    .spawn(move || {
                        use std::io::BufRead;
                        for conn in l.incoming().flatten() {
                            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                            for line in std::io::BufReader::new(conn).lines().map_while(Result::ok) {
                                if let Some(m) = crate::hook::parse_line(&line) {
                                    let _ = tx.send(Msg::Hook(m));
                                }
                            }
                        }
                    })
                    .ok();
                port
            }
            Err(_) => 0,
        };

        Self { tx, rx, wanted, oauth_kick, usage_kick, update_kick, bin_kick, hook_port }
    }

    /// Claude Code 실행 파일 지금 점검·업데이트
    pub fn check_claude_bin(&self) {
        let _ = self.bin_kick.send(());
    }

    pub fn kick_oauth(&self) {
        let _ = self.oauth_kick.send(());
    }

    pub fn check_update(&self, kind: UpdateKind) {
        let _ = self.update_kick.send(kind);
    }

    /// 설치 파일 받기 (진행률은 UpdateProgress 로)
    pub fn download_update(&self, rel: ssm_core::update::Release) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut last = 255u8;
            let r = ssm_core::update::download(&rel, |got, total| {
                if let Some(t) = total.filter(|t| *t > 0) {
                    let pct = (got * 100 / t).min(100) as u8;
                    if pct != last {
                        last = pct;
                        let _ = tx.send(Msg::UpdateProgress(pct));
                    }
                }
            });
            let _ = tx.send(Msg::UpdateDownloaded(r));
        });
    }

    pub fn kick_usage(&self) {
        let _ = self.usage_kick.send(());
    }

    /// 한 번짜리 작업 (계정 새로고침 등)
    pub fn run(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }
}
