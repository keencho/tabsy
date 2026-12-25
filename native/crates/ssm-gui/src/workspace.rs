//! 창 하나: (메인이면 사이드바) · 탭 · 좌우 분할 pane · 상태줄 · 단축키 · 끌어 놓기 · 여러 창.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssm_term::SpawnOptions;

use crate::prefs::SidebarPos;
use crate::shared::{LaunchSpec, Shared};
use crate::terminal_view::{TermEvent, TerminalView};
use crate::theme::Pal;
use crate::util;

pub type IconName = gpui_kit::assets::IconName;

pub const MAX_PANES: usize = 3;
const SIDEBAR_MIN: f32 = 240.0;
const SIDEBAR_MAX: f32 = 520.0;

pub struct Pane {
    pub id: String,
    pub view: Entity<TerminalView>,
    pub base_title: String,
    pub title: String,
    pub launch: LaunchSpec,
    pub exited: bool,
    /// 아직 실행 안 한 대기 pane (순서대로 열기·Claude Code 점검 중)
    pub waiting: bool,
    _sub: Option<Subscription>,
}

/// 대기 pane 에 띄우는 안내
/// (분할한 좁은 pane 에서도 잘리지 않게 짧게)
const WAIT_TEXT: &str = "\x1b[2m차례를 기다리는 중…\x1b[0m\r\n";

/// 다른 창으로 옮길 때 넘기는 pane (구독은 받는 창에서 새로)
pub struct MovedPane {
    id: String,
    view: Entity<TerminalView>,
    base_title: String,
    title: String,
    launch: LaunchSpec,
    exited: bool,
    waiting: bool,
}

pub struct Tab {
    pub id: u64,
    pub panes: Vec<Pane>,
    /// 왼쪽→오른쪽 비율 (합 1)
    pub ratios: Vec<f32>,
    pub focused: usize,
    pub zoomed: Option<usize>,
    pub broadcast: bool,
}

impl Tab {
    pub fn title(&self) -> &str {
        self.panes.get(self.focused).or(self.panes.first()).map(|p| p.title.as_str()).unwrap_or("Terminal")
    }

    fn normalize(&mut self) {
        let n = self.panes.len().max(1);
        if self.ratios.len() != self.panes.len() {
            self.ratios = vec![1.0 / n as f32; self.panes.len()];
        }
        let sum: f32 = self.ratios.iter().sum();
        if sum > 0.0 {
            self.ratios.iter_mut().for_each(|r| *r /= sum);
        }
        self.focused = self.focused.min(self.panes.len().saturating_sub(1));
        if self.zoomed.is_some_and(|z| z >= self.panes.len()) || self.panes.len() < 2 {
            self.zoomed = None;
        }
    }
}

pub struct Workspace {
    pub shared: Entity<Shared>,
    pub is_main: bool,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub search: Entity<InputState>,
    pub query: String,
    pub filters_open: bool,
    pub project_filter: Option<String>,
    /// 최상위 폴더 경로로 거르기
    pub root_filter: Option<String>,
    /// Some("") = 라벨 없음
    pub tag_filter: Option<String>,
    last_term_size: f32,
    last_size_rev: u64,
    /// 탭이 없을 때 단축키를 받을 포커스
    root_focus: FocusHandle,
    /// 마지막으로 처리한 창 사이 명령 순번
    last_cmd: u64,
    /// pane 별로 마지막에 본 hook 상태 번호
    seen_status: HashMap<String, u64>,
    /// 터미널 스크롤바를 잡고 있음
    sb_dragging: bool,
    /// 마지막으로 그린 뱃지 (권한 요청인지, 수)
    last_badge: Option<Option<(bool, usize)>>,
    badge_at: std::time::Instant,
    /// 마지막으로 정한 창 제목. 바뀔 때만 다시 정함
    /// (매 프레임 SetWindowText 를 하면 작업 표시줄 단추가 다시 그려져 깜빡임 박자가 흐트러지고 강조가 풀림)
    last_title: String,
    /// 창이 앞으로 온 시각. 창을 켜려고 누른 첫 클릭은 '확인'으로 치지 않음 (강조만 끄고 뱃지·초록 점은 남김)
    activated_at: Option<std::time::Instant>,
    /// 탭 자동 제목을 맞춘 세션 목록 순번
    title_rev: u64,
    /// 끌고 있는 탭과 마지막 마우스 위치 (창 밖에 놓으면 새 창으로)
    tab_drag: Option<(usize, Point<Pixels>)>,
    /// 잠깐 띄우는 알림 (글자, 띄운 순번)
    toast: Option<(SharedString, u64)>,
    toast_seq: u64,
    /// 탭 줄 가로 스크롤
    tab_scroll: ScrollHandle,
    /// 마지막으로 보이게 스크롤한 활성 탭
    scrolled_for: usize,
    /// 창 위치·크기 ([x, y, 너비, 높이], 최대화) — 다음 실행 때 같은 자리에 (보조 창)
    pub bounds: Option<([f32; 4], bool)>,
    _subs: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
}

/// 새 창을 열고 거기에 탭 하나로 실행
pub fn open_in_new_window(shared: Entity<Shared>, spec: LaunchSpec, title: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let _ = cx.update(|cx| {
            let opts = crate::window_options(false, cx);
            if let Ok((h, _)) = gpui_kit::open_window(opts, cx, move |window, cx| {
                cx.new(|cx| {
                    let mut ws = Workspace::new(shared, false, vec![], window, cx);
                    ws.open_tab(spec, title, window, cx);
                    ws
                })
            }) {
                crate::place_offscreen(h, -3500, cx);
            }
        });
    })
    .detach();
}

impl Workspace {
    pub fn new(shared: Entity<Shared>, is_main: bool, moved: Vec<Vec<MovedPane>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("세션 · 라벨 · 경로 검색"));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, state, ev: &InputEvent, _w, cx| {
                if let InputEvent::Change = ev {
                    this.query = state.read(cx).value().to_string();
                    cx.notify();
                }
            }),
            // 공유 상태가 바뀌면: 창 사이 명령 처리 후 다시 그림
            cx.observe_in(&shared, window, |this, _, window, cx| {
                this.process_cmds(window, cx);
                cx.notify();
            }),
        ];
        // 창 닫기: 메인이면 앱 끝 (모든 프로세스는 Job Object 로 정리), 아니면 이 창의 pane 만 정리
        let ws = cx.entity().downgrade();
        let handle = window.window_handle();
        shared.update(cx, |s, _| {
            s.windows.retain(|(_, w)| w.upgrade().is_some());
            s.windows.push((handle, ws.clone()));
        });
        // 이 창이 앞으로 오면 모든 Tabsy 창의 깜빡임을 끔 (작업 표시줄 단추가 하나로 묶여 있어서)
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.activated_at = Some(std::time::Instant::now());
                crate::stop_flash(window);
                this.shared.update(cx, |s, cx| {
                    s.push_cmd(crate::shared::WsCmd::StopFlash);
                    cx.notify();
                });
            }
        })
        .detach();
        // 창 위치·크기 기억: 메인은 native.json, 모든 창은 복원 배치에 (확인용 숨긴 창은 기록 안 함)
        if crate::persist_enabled() {
            cx.observe_window_bounds(window, |this, window, cx| {
                let Some(geo) = window_geo(window) else { return };
                this.bounds = Some(geo);
                if this.is_main && !crate::offscreen() {
                    this.shared.update(cx, |s, _| {
                        s.prefs.window = Some(geo.0);
                        s.prefs.maximized = geo.1;
                    });
                }
            })
            .detach();
        }
        let sh = shared.clone();
        window.on_window_should_close(cx, move |_, cx| {
            // 메인을 닫으면 앱이 끝나므로 그 전에 지금 배치(다른 창 포함)를 저장
            if ws.upgrade().is_some_and(|w| w.read(cx).is_main) {
                sh.update(cx, |s, cx| s.save_layout_if_changed(cx));
            }
            let _ = ws.update(cx, |this, cx| {
                if this.is_main {
                    let s = this.shared.read(cx);
                    let _ = s.paths.save_native(&s.prefs);
                    cx.quit();
                } else {
                    this.kill_all(cx);
                }
            });
            true
        });
        let mut tasks = vec![];
        if let Some(port) = crate::devctl::port_from_args().filter(|_| is_main) {
            let rx = crate::devctl::start(port);
            tasks.push(cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_millis(15)).await;
                while let Ok(cmd) = rx.try_recv() {
                    let this = this.clone();
                    // "w<N> 명령" 은 그 창에서 (이 창 작업 밖에서 실행해야 다른 창을 읽을 수 있음)
                    let target = cx
                        .update(|_, cx| crate::devctl::target_window(&this, &cmd.line, cx))
                        .ok()
                        .flatten();
                    let ans = match target {
                        Some((h, wk, rest)) => cx.update_window(h, |_, window, cx| crate::devctl::run(&wk, &rest, window, cx)).unwrap_or_else(|_| "창 없음".into()),
                        None => cx.update(|window, cx| crate::devctl::run(&this, &cmd.line, window, cx)).unwrap_or_else(|_| "창 없음".into()),
                    };
                    let _ = cmd.reply.send(ans);
                }
            }));
        }
        let first_cmd = shared.read(cx).last_cmd_seq();
        let mut ws = Self {
            shared,
            is_main,
            tabs: vec![],
            active: 0,
            search,
            query: String::new(),
            filters_open: false,
            project_filter: None,
            root_filter: None,
            tag_filter: None,
            last_term_size: 0.0,
            last_size_rev: 0,
            last_cmd: first_cmd,
            root_focus: cx.focus_handle(),
            seen_status: HashMap::new(),
            last_badge: None,
            badge_at: std::time::Instant::now(),
            last_title: String::new(),
            activated_at: None,
            sb_dragging: false,
            title_rev: 0,
            tab_drag: None,
            toast: None,
            toast_seq: 0,
            tab_scroll: ScrollHandle::new(),
            scrolled_for: usize::MAX,
            bounds: window_geo(window),
            _subs: subs,
            _tasks: tasks,
        };
        for panes in moved {
            ws.adopt_tab(panes, window, cx);
        }
        ws.focus_active(window, cx);
        crate::set_window_icons(window);
        ws
    }

    pub fn pal(&self, cx: &App) -> Pal {
        self.shared.read(cx).pal
    }

    // ───────── pane 만들기·옮기기 ─────────

    fn subscribe_pane(&self, pane_id: &str, view: &Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let pid = pane_id.to_string();
        cx.subscribe_in(view, window, move |this, _view, ev: &TermEvent, window, cx| this.on_term_event(&pid, ev, window, cx))
    }

    /// pane 실행 옵션 (claude 면 hook 알림 변수 + 자동 업데이트 끄기)
    fn spawn_options(&self, id: &str, spec: &LaunchSpec, cx: &App) -> SpawnOptions {
        let s = self.shared.read(cx);
        let log_path = if s.cfg.verbose() { s.paths.new_log_file_path(id).ok() } else { None };
        let mut env = spec.env.clone();
        if spec.is_claude() {
            env.extend(s.hook_env(id));
            // 예전 기록으로 복원한 세션 등 어디서 만든 실행 정보든 빠짐없이
            let (k, v) = ssm_core::claude_bin::NO_AUTO_UPDATE_ENV;
            if !env.iter().any(|(e, _)| e == k) {
                env.push((k.to_string(), v.to_string()));
            }
        }
        SpawnOptions { program: spec.program.clone(), args: spec.args.clone(), cwd: spec.cwd.clone(), env, env_remove: spec.env_remove.clone(), log_path, rows: 30, cols: 100 }
    }

    /// 차례를 기다리는 pane (프로세스 없이 안내만). 실행 줄 맨 뒤에 넣음
    fn waiting_pane(&mut self, mut spec: LaunchSpec, title: String, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let id = uuid::Uuid::new_v4().to_string();
        self.shared.update(cx, |s, _| s.prepare_spawn(&mut spec));
        let look = self.shared.read(cx).look();
        let view = cx.new(|cx| TerminalView::idle(WAIT_TEXT, look, cx));
        self.shared.update(cx, |s, cx| {
            s.register_pane(&id, &spec);
            s.remember_open(&id, &spec, &title);
            s.enqueue_start(&id);
            cx.notify();
        });
        let sub = self.subscribe_pane(&id, &view, window, cx);
        Pane { id, view, base_title: title.clone(), title, launch: spec, exited: false, waiting: true, _sub: Some(sub) }
    }

    /// 대기 pane 을 이제 실행 (이 창에 없으면 아무것도 안 함)
    pub fn start_waiting(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some((ti, pi)) = self.find_pane(pane_id) else { return };
        if !self.tabs[ti].panes[pi].waiting {
            return;
        }
        let (spec, view) = {
            let p = &self.tabs[ti].panes[pi];
            (p.launch.clone(), p.view.clone())
        };
        let opts = self.spawn_options(pane_id, &spec, cx);
        let r = view.update(cx, |v, cx| v.start(&opts, cx));
        let p = &mut self.tabs[ti].panes[pi];
        p.waiting = false;
        p.exited = r.is_err();
        let id = pane_id.to_string();
        self.shared.update(cx, |s, cx| {
            s.mark_started(&id);
            if r.is_err() {
                s.mark_exited(&id);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// 지금 배치 (복원 기록용). 세션이 아닌 pane 은 세션 id 를 비워 두면 저장할 때 빠짐
    pub fn snapshot(&self, open: &[ssm_core::OpenSessionEntry]) -> ssm_core::WindowLayout {
        let entry = |pane_id: &str| {
            open.iter().find(|e| e.terminal_id == pane_id).cloned().unwrap_or_else(|| ssm_core::OpenSessionEntry {
                terminal_id: pane_id.to_string(),
                session_id: String::new(),
                cwd: String::new(),
                args: vec![],
                env: Default::default(),
                title: String::new(),
                account_name: String::new(),
                started_at: String::new(),
            })
        };
        let tabs = self
            .tabs
            .iter()
            .map(|t| ssm_core::TabLayout { panes: t.panes.iter().map(|p| entry(&p.id)).collect(), ratios: t.ratios.clone(), focused: t.focused, zoomed: t.zoomed, broadcast: t.broadcast })
            .collect();
        ssm_core::WindowLayout { is_main: self.is_main, bounds: self.bounds.map(|b| b.0), maximized: self.bounds.is_some_and(|b| b.1), active_tab: self.active, tabs }
    }

    /// 지난번 배치대로 탭·분할을 만들고 pane 은 모두 대기로 (왼쪽 탭·왼쪽 pane 부터 실행 줄에)
    pub fn restore_tabs(&mut self, wl: &ssm_core::WindowLayout, window: &mut Window, cx: &mut Context<Self>) {
        for t in &wl.tabs {
            let mut panes: Vec<Pane> = vec![];
            for e in &t.panes {
                let (spec, title) = self.shared.read(cx).spec_from_entry(e);
                let mut titles = self.all_titles();
                titles.extend(panes.iter().map(|p| p.title.clone()));
                let title = dedupe_title(&title, &titles);
                panes.push(self.waiting_pane(spec, title, window, cx));
            }
            if panes.is_empty() {
                continue;
            }
            for p in &panes {
                p.view.update(cx, |v, _| v.route_input = t.broadcast);
            }
            let id = self.shared.update(cx, |s, _| s.alloc_id());
            let mut tab = Tab { id, panes, ratios: t.ratios.clone(), focused: t.focused, zoomed: t.zoomed, broadcast: t.broadcast };
            tab.normalize();
            self.tabs.push(tab);
        }
        self.active = wl.active_tab.min(self.tabs.len().saturating_sub(1));
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn spawn_pane(&mut self, mut spec: LaunchSpec, title: String, window: &mut Window, cx: &mut Context<Self>) -> Result<Pane, String> {
        // Claude Code 점검·업데이트 중이면 끝난 뒤 차례로 (exe 를 바꿔 끼우는 도중에 띄우지 않게)
        if spec.is_claude() && !self.shared.read(cx).gate_open() {
            return Ok(self.waiting_pane(spec, title, window, cx));
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.shared.update(cx, |s, _| s.prepare_spawn(&mut spec));
        let look = self.shared.read(cx).look();
        let opts = self.spawn_options(&id, &spec, cx);
        let view = cx.new(|cx| TerminalView::new(&opts, look, window, cx));
        let view = match view.read(cx).error.clone() {
            Some(e) => return Err(e),
            None => view,
        };
        self.shared.update(cx, |s, cx| {
            s.register_pane(&id, &spec);
            s.remember_open(&id, &spec, &title);
            cx.notify();
        });
        let sub = self.subscribe_pane(&id, &view, window, cx);
        Ok(Pane { id, view, base_title: title.clone(), title, launch: spec, exited: false, waiting: false, _sub: Some(sub) })
    }

    fn adopt_tab(&mut self, moved: Vec<MovedPane>, window: &mut Window, cx: &mut Context<Self>) {
        let panes: Vec<Pane> = moved
            .into_iter()
            .map(|m| {
                let sub = self.subscribe_pane(&m.id, &m.view, window, cx);
                Pane { id: m.id, view: m.view, base_title: m.base_title, title: m.title, launch: m.launch, exited: m.exited, waiting: m.waiting, _sub: Some(sub) }
            })
            .collect();
        if panes.is_empty() {
            return;
        }
        let id = self.shared.update(cx, |s, _| s.alloc_id());
        let n = panes.len();
        self.tabs.push(Tab { id, panes, ratios: vec![1.0 / n as f32; n], focused: 0, zoomed: None, broadcast: false });
        self.active = self.tabs.len() - 1;
        self.focus_active(window, cx);
    }

    fn take_pane(p: Pane) -> MovedPane {
        MovedPane { id: p.id, view: p.view, base_title: p.base_title, title: p.title, launch: p.launch, exited: p.exited, waiting: p.waiting }
    }

    fn all_titles(&self) -> Vec<String> {
        self.tabs.iter().flat_map(|t| t.panes.iter().map(|p| p.title.clone())).collect()
    }

    /// 새 탭으로 열기
    pub fn open_tab(&mut self, spec: LaunchSpec, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = dedupe_title(&title, &self.all_titles());
        match self.spawn_pane(spec, title, window, cx) {
            Ok(p) => {
                let id = self.shared.update(cx, |s, _| s.alloc_id());
                self.tabs.push(Tab { id, panes: vec![p], ratios: vec![1.0], focused: 0, zoomed: None, broadcast: false });
                self.active = self.tabs.len() - 1;
                self.focus_active(window, cx);
            }
            Err(e) => crate::dialogs::alert(window, cx, &format!("실행 실패: {e}")),
        }
        cx.notify();
    }

    /// 새 창 또는 이 창에 열기
    /// 아래쪽에 잠깐 알림 띄우기 (1.4초 뒤 사라짐)
    pub fn show_toast(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some((text.into(), seq));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1400)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(_, s)| *s == seq) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 세션을 기본적으로 새 창에서 열지 (설정)
    pub fn new_window(&self, cx: &App) -> bool {
        self.shared.read(cx).prefs.open_new_window
    }

    pub fn open(&mut self, spec: LaunchSpec, title: String, new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !new_window {
            return self.open_tab(spec, title, window, cx);
        }
        open_in_new_window(self.shared.clone(), spec, title, cx);
    }

    /// 설정이 바뀌면 열린 터미널에도 반영 (글꼴·테마·줄간격·깜빡임; 글자 크기는 기본값을 쓰던 pane 만)
    fn sync_looks(&mut self, cx: &mut Context<Self>) {
        let (look, rev) = {
            let s = self.shared.read(cx);
            (s.look(), s.size_rev)
        };
        let size_changed = rev != self.last_size_rev;
        self.last_size_rev = rev;
        let old_size = self.last_term_size;
        self.last_term_size = look.font_size;
        for t in &self.tabs {
            for p in &t.panes {
                let v = p.view.read(cx);
                let stale = v.look.family != look.family || v.look.fallbacks != look.fallbacks || v.look.line_height != look.line_height || v.look.letter_spacing != look.letter_spacing || v.look.cursor_blink != look.cursor_blink || v.look.theme.bg != look.theme.bg || v.look.theme.fg != look.theme.fg;
                let resize = size_changed && (v.look.font_size - old_size).abs() < 0.01;
                if stale || resize {
                    let look = look.clone();
                    p.view.update(cx, |v, cx| {
                        let size = if resize { look.font_size } else { v.look.font_size };
                        v.look = look;
                        v.look.font_size = size;
                        cx.notify();
                    });
                }
            }
        }
    }

    pub fn resume(&mut self, sid: &str, model: Option<&str>, account: Option<&str>, new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        // 이미 열린 세션을 그냥 재개하면 새 탭 대신 그 탭으로 이동 (옛 앱 v1.2.4)
        if model.is_none() && account.is_none() && !new_window && self.shared.read(cx).open_session_ids().contains(sid) {
            let sid = sid.to_string();
            self.shared.update(cx, |s, cx| {
                s.push_cmd(crate::shared::WsCmd::FocusSession(sid));
                cx.notify();
            });
            return;
        }
        let Some((spec, title)) = self.shared.read(cx).resume_spec(sid, model, account) else { return };
        self.open(spec, title, new_window, window, cx);
        self.shared.read(cx).bg.kick_usage();
    }

    /// 세션 갈래치기: 지금까지 대화를 복사한 새 세션으로 재개 (--fork-session). 새 id 는 hook 이 알려 줌
    pub fn fork_session(&mut self, sid: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mut spec, title)) = self.shared.read(cx).resume_spec(sid, None, None) else { return };
        spec.args.push("--fork-session".into());
        let nw = self.new_window(cx);
        // 원래 세션 탭과 이름이 같아 헷갈리지 않게
        self.open(spec, format!("{title} (갈래)"), nw, window, cx);
    }

    /// 다른 권한 모드로 재개
    pub fn resume_with_mode(&mut self, sid: &str, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mut spec, title)) = self.shared.read(cx).resume_spec(sid, None, None) else { return };
        crate::shared::apply_permission_mode(&mut spec.args, mode);
        let nw = self.new_window(cx);
        self.open(spec, title, nw, window, cx);
        self.shared.read(cx).bg.kick_usage();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_new(&mut self, path: &str, folder: &str, model: Option<&str>, account: Option<&str>, new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (spec, title) = {
            let s = self.shared.read(cx);
            (s.claude_spec(None, path, model, account), s.tab_title(None, path, folder))
        };
        self.open(spec, title, new_window, window, cx);
    }

    fn on_term_event(&mut self, pane_id: &str, ev: &TermEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ti, pi)) = self.find_pane(pane_id) else { return };
        match ev {
            TermEvent::Copied(t) => self.show_toast(util::copied_label(t), cx),
            // 스크롤바를 잡는 동안은 사이드바 손잡이를 없앰 (오른쪽으로 벗어나도 잡히지 않게)
            TermEvent::ScrollbarDrag(on) => self.sb_dragging = *on,
            TermEvent::Typed => {
                let id = pane_id.to_string();
                self.shared.update(cx, |s, cx| {
                    if matches!(s.pane_status.get(&id).map(|p| p.state), Some(crate::shared::HookState::Permission)) {
                        s.on_typed(&id);
                        cx.notify();
                    } else if s.clear_seen(&id) {
                        cx.notify();
                    }
                });
                return;
            }
            TermEvent::Title(t) => {
                if self.shared.read(cx).prefs.osc_titles && !t.trim().is_empty() {
                    self.tabs[ti].panes[pi].title = t.clone();
                }
            }
            TermEvent::Exited => {
                self.tabs[ti].panes[pi].exited = true;
                let id = pane_id.to_string();
                self.shared.update(cx, |s, cx| {
                    s.mark_exited(&id);
                    cx.notify();
                });
            }
            TermEvent::Focused => {
                self.tabs[ti].focused = pi;
                self.active = ti;
                // 창을 켜려고 누른 클릭이면 완료 표시를 지우지 않음 (작업 표시줄 강조만 꺼지고 뱃지는 남게)
                // (활성화 알림이 클릭보다 늦게 올 수도 있어서 '아직 비활성' 도 같이 봄)
                let activating = !window.is_window_active() || self.activated_at.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                if !activating {
                    let id = pane_id.to_string();
                    self.shared.update(cx, |s, cx| {
                        if s.clear_seen(&id) {
                            cx.notify();
                        }
                    });
                }
            }
            TermEvent::Input(bytes) => {
                // 브로드캐스트: 탭 안 살아 있는 pane 모두에
                for p in self.tabs[ti].panes.iter().filter(|p| !p.exited) {
                    p.view.read(cx).term.write(bytes);
                }
            }
            TermEvent::Zoom(d) => {
                let v = self.tabs[ti].panes[pi].view.clone();
                let size = v.update(cx, |v, cx| {
                    v.look.font_size = (v.look.font_size + *d as f32).clamp(8.0, 28.0);
                    cx.notify();
                    v.look.font_size
                });
                self.remember_size(size, cx);
            }
        }
        cx.notify();
    }

    /// 창 사이 명령 처리 (세션 탭 닫기, 세션 탭으로 이동, 업데이트 묻기)
    /// 작업 표시줄 뱃지 (권한 요청 + 완료 탭 수). 상태가 바뀔 때마다 불려서 최소화 중에도 갱신됨.
    /// Explorer 가 다시 시작되면 뱃지가 사라지므로 30초마다 다시 붙임
    fn update_badge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let badge = self.badge_value(cx);
        let stale = badge.is_some() && self.badge_at.elapsed() > Duration::from_secs(30);
        if self.last_badge != Some(badge) || stale {
            self.last_badge = Some(badge);
            self.badge_at = std::time::Instant::now();
            crate::set_badge(window, badge);
        }
    }

    /// 뱃지·창 제목 숫자 (권한 요청인지, 권한 요청 + 완료 탭 수). 옵션이 꺼져 있으면 None
    fn badge_value(&self, cx: &App) -> Option<(bool, usize)> {
        let s = self.shared.read(cx);
        if !(s.prefs.notify_dots && s.prefs.notify_badge) {
            return None;
        }
        let (perm, done) = s.attention();
        (perm + done > 0).then_some((perm > 0, perm + done))
    }

    fn process_cmds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_badge(window, cx);
        // hook 이 알려 준 새 세션 id 따라가기 + 새 권한 요청·완료는 창이 뒤에 있으면 깜빡여 알림
        {
            let s = self.shared.read(cx);
            let mut alert = false;
            for t in &mut self.tabs {
                for p in &mut t.panes {
                    if let Some(sid) = s.pane_sid.get(&p.id) {
                        if p.launch.session_id.as_ref() != Some(sid) {
                            p.launch.session_id = Some(sid.clone());
                        }
                    }
                    if let Some(st) = s.pane_status.get(&p.id) {
                        let seen = self.seen_status.get(&p.id).copied().unwrap_or(0);
                        if st.seq > seen {
                            self.seen_status.insert(p.id.clone(), st.seq);
                            if matches!(st.state, crate::shared::HookState::Permission | crate::shared::HookState::Done) {
                                alert = true;
                            }
                        }
                    }
                }
            }
            if alert && s.prefs.notify_dots && s.prefs.notify_flash {
                // 이미 앞에 있는지는 flash_window 가 Windows 에 직접 물어봄 (GPUI 의 활성 표시는 잠깐 늦을 수 있음)
                crate::flash_window(window);
            }
        }
        let (cmds, quit) = {
            let s = self.shared.read(cx);
            (s.cmds.iter().filter(|(n, _)| *n > self.last_cmd).cloned().collect::<Vec<_>>(), s.quit_requested)
        };
        if quit && self.is_main {
            cx.quit();
            return;
        }
        for (n, c) in cmds {
            self.last_cmd = n;
            match c {
                crate::shared::WsCmd::CloseSessions(ids) => {
                    for ti in (0..self.tabs.len()).rev() {
                        for pi in (0..self.tabs.get(ti).map_or(0, |t| t.panes.len())).rev() {
                            let hit = self.tabs[ti].panes[pi].launch.session_id.as_ref().is_some_and(|s| ids.contains(s));
                            if hit {
                                self.close_pane(ti, pi, window, cx);
                            }
                        }
                    }
                }
                crate::shared::WsCmd::FocusSession(sid) => {
                    let found = self.tabs.iter().enumerate().find_map(|(ti, t)| t.panes.iter().position(|p| !p.exited && p.launch.session_id.as_deref() == Some(sid.as_str())).map(|pi| (ti, pi)));
                    if let Some((ti, pi)) = found {
                        self.active = ti;
                        self.tabs[ti].focused = pi;
                        self.focus_active(window, cx);
                        window.activate_window();
                    }
                }
                crate::shared::WsCmd::StopFlash => crate::stop_flash(window),
                crate::shared::WsCmd::StartPane(id) => self.start_waiting(&id, cx),
                crate::shared::WsCmd::Alert(text) => {
                    if self.is_main {
                        crate::dialogs::alert(window, cx, &text);
                    }
                }
                crate::shared::WsCmd::AskUpdate => {
                    if self.is_main {
                        self.ask_update(window, cx);
                    }
                }
            }
        }
    }

    /// 업데이트 설치 확인 창 (옛 앱 문구)
    pub fn ask_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel) = self.shared.read(cx).update.available.clone() else { return };
        if self.shared.read(cx).update.downloading.is_some() {
            return;
        }
        let shared = self.shared.clone();
        let msg = format!(
            "새 버전 {} 이 있습니다 (현재 {}).\n\n지금 설치하면 앱이 재시작됩니다. 열려 있던 세션은 재시작 후 다시 열립니다(설정 > 세션 복원이 켜져 있을 때).",
            rel.version,
            crate::shared::APP_VERSION
        );
        crate::dialogs::confirm(window, cx, "업데이트", &msg, "설치", false, move |_, cx| {
            shared.update(cx, |s, cx| {
                s.update.downloading = Some(0);
                s.bg.download_update(rel.clone());
                cx.notify();
            });
        });
    }

    /// 세션 목록이 바뀌면 탭 제목을 세션 이름·자동 제목에 맞춤 (옛 앱 v1.2.4·1.2.5)
    fn sync_titles(&mut self, cx: &mut Context<Self>) {
        // 프로그램 제목을 안 쓰면(설정을 끄면) 이미 바뀐 제목도 원래 제목으로
        if !self.shared.read(cx).prefs.osc_titles {
            for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes) {
                if p.title != p.base_title {
                    p.title = p.base_title.clone();
                }
            }
        }
        let rev = self.shared.read(cx).data_rev;
        if rev == self.title_rev {
            return;
        }
        self.title_rev = rev;
        let s = self.shared.read(cx);
        for t in &mut self.tabs {
            for p in &mut t.panes {
                let Some(sid) = p.launch.session_id.as_deref().filter(|_| p.launch.is_claude()) else { continue };
                let Some(x) = s.session(sid) else { continue };
                let mut want = s.tab_title(Some(sid), &x.project_path, &x.project_folder);
                // 갈래치기한 탭은 원래 세션과 이름이 같아서 표시를 계속 붙여 둠
                if p.launch.args.iter().any(|a| a == "--fork-session") {
                    want.push_str(" (갈래)");
                }
                if p.base_title != want {
                    if p.title == p.base_title {
                        p.title = want.clone();
                    }
                    p.base_title = want;
                }
            }
        }
    }

    /// 탭 이름 바꾸기: claude 탭은 세션 이름(session-titles.json)으로 저장 → 사이드바·같은 세션 탭이 같이 바뀜
    pub fn rename_tab(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.tabs.get(ti).and_then(|t| t.panes.get(t.focused)) else { return };
        let sid = p.launch.session_id.clone().filter(|_| p.launch.is_claude());
        let pane_id = p.id.clone();
        match sid {
            Some(sid) => {
                let cur = self.shared.read(cx).session(&sid).map(|x| x.custom_title.clone()).unwrap_or_default();
                let shared = self.shared.clone();
                crate::dialogs::prompt(window, cx, "세션 이름", "비우면 삭제됩니다.", &cur, move |t, _, cx| {
                    shared.update(cx, |s, cx| {
                        let _ = s.paths.set_session_title(&sid, t.trim());
                        s.reload();
                        cx.notify();
                    });
                });
            }
            None => {
                let cur = p.title.clone();
                let ws = cx.entity().downgrade();
                crate::dialogs::prompt(window, cx, "탭 이름", "", &cur, move |t, _, cx| {
                    let _ = ws.update(cx, |this, cx| {
                        if let Some((ti, pi)) = this.find_pane(&pane_id) {
                            let p = &mut this.tabs[ti].panes[pi];
                            p.title = t.trim().to_string();
                            p.base_title = p.title.clone();
                            cx.notify();
                        }
                    });
                });
            }
        }
    }

    /// 탭·pane 의 세션 삭제 (열린 탭을 먼저 닫고 300ms 뒤 지움: 죽은 claude 가 파일을 다시 만들지 않게)
    pub fn delete_pane_session(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.tabs.get(ti).and_then(|t| t.panes.get(pi)) else { return };
        let Some(sid) = p.launch.session_id.clone() else { return };
        let name = p.base_title.split_once(':').map(|(_, n)| n.to_string()).unwrap_or_else(|| p.base_title.clone());
        let shared = self.shared.clone();
        crate::dialogs::confirm(window, cx, "세션 삭제", &format!("\"{name}\" 세션을 삭제할까요?\n열려 있는 탭도 함께 닫힙니다."), "삭제", true, move |_, cx| {
            delete_sessions_after_closing(&shared, vec![sid.clone()], cx);
        });
    }

    /// 마지막으로 바꾼 글자 크기를 기억 → 다음에 여는 세션도 이 크기로 (열린 다른 탭은 그대로)
    fn remember_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.last_term_size = size;
        self.shared.update(cx, |s, _| s.prefs.term_size = size);
    }

    fn find_pane(&self, pane_id: &str) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(ti, t)| t.panes.iter().position(|p| p.id == pane_id).map(|pi| (ti, pi)))
    }

    pub fn focus_active(&self, window: &mut Window, cx: &mut App) {
        if let Some(p) = self.tabs.get(self.active).and_then(|t| t.panes.get(t.focused)) {
            let f = p.view.read(cx).focus.clone();
            window.focus(&f, cx);
        } else {
            window.focus(&self.root_focus, cx);
        }
    }

    fn kill_pane(&self, p: &Pane, cx: &mut App) {
        p.view.update(cx, |v, _| v.term.kill());
        self.shared.update(cx, |s, cx| {
            s.unregister_pane(&p.id);
            s.forget_open(&p.id);
            s.remember_closed(p.launch.clone(), p.base_title.clone());
            cx.notify();
        });
    }

    /// 보조 창을 닫을 때: 그 창의 세션은 다음 실행 때 복원하지 않음 (옛 앱과 같음)
    pub fn kill_all(&mut self, cx: &mut App) {
        for t in &self.tabs {
            for p in &t.panes {
                p.view.update(cx, |v, _| v.term.kill());
                self.shared.update(cx, |s, cx| {
                    s.forget_open(&p.id);
                    s.pane_status.remove(&p.id);
                    cx.notify();
                });
            }
        }
    }

    // ───────── 탭·pane 동작 ─────────

    pub fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        let t = self.tabs.remove(i);
        for p in &t.panes {
            self.kill_pane(p, cx);
        }
        self.after_tab_removed(window, cx);
    }

    fn after_tab_removed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        // 메인이 아닌 창은 탭이 없으면 닫힘 (옛 앱과 같음)
        if self.tabs.is_empty() && !self.is_main {
            window.remove_window();
            return;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn close_pane(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if pi >= t.panes.len() {
            return;
        }
        let p = t.panes.remove(pi);
        t.ratios.remove(pi);
        t.normalize();
        let empty = t.panes.is_empty();
        self.kill_pane(&p, cx);
        if empty {
            self.tabs.remove(ti);
            self.after_tab_removed(window, cx);
        } else {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// 오른쪽에 분할 (spec 이 None 이면 포커스 pane 과 같은 실행 정보)
    pub fn split(&mut self, ti: usize, spec: Option<(LaunchSpec, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(ti) else { return };
        if t.panes.len() >= MAX_PANES {
            return;
        }
        let f = t.focused;
        let (spec, title) = spec.unwrap_or_else(|| (t.panes[f].launch.clone(), t.panes[f].base_title.clone()));
        let title = dedupe_title(&title, &self.all_titles());
        match self.spawn_pane(spec, title, window, cx) {
            Ok(p) => {
                let t = &mut self.tabs[ti];
                let half = t.ratios[f] / 2.0;
                t.ratios[f] = half;
                t.ratios.insert(f + 1, half);
                t.panes.insert(f + 1, p);
                t.focused = f + 1;
                t.zoomed = None;
                t.normalize();
                self.focus_active(window, cx);
            }
            Err(e) => crate::dialogs::alert(window, cx, &format!("분할 실패: {e}")),
        }
        cx.notify();
    }

    pub fn toggle_zoom(&mut self, ti: usize, pi: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(ti) {
            if t.panes.len() > 1 {
                t.zoomed = if t.zoomed.is_some() { None } else { Some(pi) };
                t.focused = pi.min(t.panes.len() - 1);
            }
        }
        cx.notify();
    }

    pub fn toggle_broadcast(&mut self, ti: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(ti) {
            t.broadcast = !t.broadcast;
            let b = t.broadcast;
            for p in &t.panes {
                p.view.update(cx, |v, _| v.route_input = b);
            }
        }
        cx.notify();
    }

    pub(crate) fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        if let Some(id) = active_id {
            self.active = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        }
    }

    /// 탭 from 을 탭 into 에 분할로 합치기 (pane 합 3 이하)
    pub(crate) fn merge_tab(&mut self, from: usize, into: usize, window: &mut Window, cx: &mut Context<Self>) {
        if from == into || from >= self.tabs.len() || into >= self.tabs.len() {
            return;
        }
        if self.tabs[from].panes.len() + self.tabs[into].panes.len() > MAX_PANES {
            return;
        }
        let src = self.tabs.remove(from);
        let into = if from < into { into - 1 } else { into };
        let b = self.tabs[into].broadcast;
        for p in &src.panes {
            p.view.update(cx, |v, _| v.route_input = b);
        }
        let t = &mut self.tabs[into];
        t.panes.extend(src.panes);
        t.ratios = vec![];
        t.normalize();
        self.active = into;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// pane 을 빼서 새 탭으로
    pub(crate) fn pane_to_new_tab(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if t.panes.len() < 2 {
            return;
        }
        let p = t.panes.remove(pi);
        t.ratios.remove(pi);
        t.normalize();
        p.view.update(cx, |v, _| v.route_input = false);
        let id = self.shared.update(cx, |s, _| s.alloc_id());
        self.tabs.push(Tab { id, panes: vec![p], ratios: vec![1.0], focused: 0, zoomed: None, broadcast: false });
        self.active = self.tabs.len() - 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// 탭을 새 창으로 옮김 (프로세스는 그대로)
    pub fn detach_tab(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ti >= self.tabs.len() || (!self.is_main && self.tabs.len() == 1) {
            return;
        }
        let t = self.tabs.remove(ti);
        let moved: Vec<MovedPane> = t.panes.into_iter().map(Self::take_pane).collect();
        let shared = self.shared.clone();
        self.after_tab_removed(window, cx);
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                let opts = crate::window_options(false, cx);
                if let Ok((h, _)) = gpui_kit::open_window(opts, cx, move |window, cx| cx.new(|cx| Workspace::new(shared, false, vec![moved], window, cx))) {
                    crate::place_offscreen(h, -3500, cx);
                }
            });
        })
        .detach();
    }

    /// 탭을 창 밖에 놓았을 때: 새 창으로 옮김 (탭이 하나뿐인 보조 창은 그대로)
    fn drop_tab_outside(&mut self, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, last)) = self.tab_drag.take() else { return };
        let size = window.viewport_size();
        let outside = |p: Point<Pixels>| p.x < px(0.0) || p.y < px(0.0) || p.x > size.width || p.y > size.height;
        if !(outside(pos) || outside(last)) {
            return;
        }
        // 놓은 곳이 다른 창 위면 그 창으로 합침, 아니면 새 창
        let screen = window.bounds().origin + pos;
        let me = window.window_handle();
        let others: Vec<_> = self.shared.read(cx).windows.iter().filter(|(h, w)| *h != me && w.upgrade().is_some()).cloned().collect();
        let target = others.into_iter().find(|(h, _)| h.update(cx, |_, w, _| w.bounds().contains(&screen)).unwrap_or(false));
        match target {
            Some((h, w)) => self.send_tab(from, h, w, window, cx),
            None => self.detach_tab(from, window, cx),
        }
    }

    /// 탭을 다른 창으로 보냄 (프로세스는 그대로). 보내고 빈 보조 창은 닫힘.
    pub fn send_tab(&mut self, ti: usize, handle: AnyWindowHandle, target: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        if ti >= self.tabs.len() || target.upgrade().is_none() {
            return;
        }
        let t = self.tabs.remove(ti);
        let moved: Vec<MovedPane> = t.panes.into_iter().map(Self::take_pane).collect();
        self.after_tab_removed(window, cx);
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = target.update(cx, |w, cx| {
                        w.adopt_tab(moved, window, cx);
                        cx.notify();
                    });
                    if !std::env::args().any(|a| a == "--dev-offscreen") {
                        window.activate_window();
                    }
                });
            });
        })
        .detach();
    }

    /// 보조 창의 탭을 메인 창으로
    pub fn send_tab_to_main(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        let main = self.shared.read(cx).windows.iter().find(|(_, w)| w.upgrade().is_some_and(|w| w.read(cx).is_main)).cloned();
        if let Some((h, w)) = main {
            self.send_tab(ti, h, w, window, cx);
        }
    }

    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.shared.update(cx, |s, _| s.closed.pop());
        if let Some((spec, title)) = last {
            self.open_tab(spec, title, window, cx);
        }
    }

    pub fn duplicate_tab(&mut self, ti: usize, new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.tabs.get(ti).and_then(|t| t.panes.get(t.focused)) else { return };
        let (spec, title) = (p.launch.clone(), p.base_title.clone());
        self.open(spec, title, new_window, window, cx);
    }

    pub(crate) fn set_ratio(&mut self, ti: usize, divider: usize, frac: f32) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if divider + 1 >= t.ratios.len() {
            return;
        }
        let before: f32 = t.ratios[..divider].iter().sum();
        let pair = t.ratios[divider] + t.ratios[divider + 1];
        let a = (frac - before).clamp(pair * 0.1, pair * 0.9);
        t.ratios[divider] = a;
        t.ratios[divider + 1] = pair - a;
    }

    // ───────── 단축키 ─────────

    fn capture_keys(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let key = k.key.as_str();
        let n = self.tabs.len();
        let ti = self.active;
        // 바꿀 수 있는 단축키 (설정 → 단축키)
        let act = crate::keymap::combo_of(k).and_then(|c| crate::keymap::action_for(&self.shared.read(cx).prefs.keymap, &c));
        if let Some(id) = act {
            let has_tab = n > 0;
            let done = match id {
                "sidebar" => {
                    self.shared.update(cx, |s, cx| {
                        s.prefs.sidebar_hidden = !s.prefs.sidebar_hidden;
                        cx.notify();
                    });
                    true
                }
                "palette" => {
                    crate::palette::open(self, window, cx);
                    true
                }
                "settings" => {
                    crate::settings::open(self.shared.clone(), window, cx);
                    true
                }
                "statusbar" => {
                    self.shared.update(cx, |s, cx| {
                        s.prefs.statusbar_visible = !s.prefs.statusbar_visible;
                        cx.notify();
                    });
                    true
                }
                "reopen" => {
                    self.reopen_closed(window, cx);
                    true
                }
                "closePane" if has_tab => {
                    let pi = self.tabs[ti].focused;
                    self.close_pane(ti, pi, window, cx);
                    true
                }
                "split" if has_tab => {
                    self.split(ti, None, window, cx);
                    true
                }
                "splitOther" if has_tab => {
                    self.pick_session_for_split(ti, window, cx);
                    true
                }
                "zoom" if has_tab => {
                    let pi = self.tabs[ti].focused;
                    self.toggle_zoom(ti, pi, cx);
                    true
                }
                "broadcast" if has_tab => {
                    self.toggle_broadcast(ti, cx);
                    true
                }
                _ => false,
            };
            if done {
                // 팔레트·설정처럼 다른 곳에 초점을 주는 것은 그대로 둠
                if !matches!(id, "palette" | "settings" | "splitOther") {
                    self.focus_active(window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let mut handled = true;
        match (m.control, m.shift, m.alt) {
            (true, false, false) if key == "tab" && n > 0 => self.active = (self.active + 1) % n,
            (true, true, false) if key == "tab" && n > 0 => self.active = (self.active + n - 1) % n,
            (false, false, true) if (key == "left" || key == "right") && n > 0 => {
                let t = &mut self.tabs[ti];
                let len = t.panes.len();
                if len > 1 {
                    t.focused = if key == "left" { (t.focused + len - 1) % len } else { (t.focused + 1) % len };
                }
            }
            (false, true, true) if (key == "left" || key == "right") && n > 0 => {
                let t = &self.tabs[ti];
                if t.panes.len() > 1 {
                    let d = if t.focused + 1 < t.panes.len() { t.focused } else { t.focused - 1 };
                    let before: f32 = t.ratios[..=d].iter().sum();
                    self.set_ratio(ti, d, before + if key == "left" { -0.03 } else { 0.03 });
                }
            }
            (true, _, false) if (key == "=" || key == "+" || key == "-" || key == "0") && n > 0 => {
                let base = crate::prefs::Prefs::default().term_size;
                let t = &self.tabs[ti];
                let v = t.panes[t.focused].view.clone();
                let size = v.update(cx, |v, cx| {
                    v.look.font_size = match key {
                        "-" => (v.look.font_size - 1.0).max(8.0),
                        "0" => base,
                        _ => (v.look.font_size + 1.0).min(28.0),
                    };
                    cx.notify();
                    v.look.font_size
                });
                self.remember_size(size, cx);
            }
            _ => handled = false,
        }
        if handled {
            self.focus_active(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// 다른 세션을 골라 분할
    pub fn pick_session_for_split(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        crate::sidebar::session_picker(self.shared.clone(), window, cx, move |sid, window, cx| {
            let _ = ws.update(cx, |this, cx| {
                let spec = this.shared.read(cx).resume_spec(&sid, None, None);
                if let Some(spec) = spec {
                    this.split(ti, Some(spec), window, cx);
                }
            });
        });
    }

    // ───────── 그리기 ─────────

    fn render_tabs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal(cx);
        let ws = cx.entity().downgrade();
        // 활성 탭이 바뀌면 보이게 스크롤
        if self.scrolled_for != self.active {
            self.scrolled_for = self.active;
            self.tab_scroll.scroll_to_item(self.active);
        }
        let mut bar = h_flex().id("tabs").h_full().flex_1().min_w_0().overflow_x_scroll().track_scroll(&self.tab_scroll);
        for (i, t) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let exited = t.panes.iter().all(|p| p.exited);
            let title = t.title().to_string();
            let drag = DraggedTab { from: i, title: title.clone(), pal };
            let can_split = t.panes.len() < MAX_PANES && t.panes.get(t.focused).is_some_and(|p| p.launch.is_claude());
            let broadcast = t.broadcast;
            let tab_sid = t.panes.get(t.focused).filter(|p| p.launch.is_claude()).and_then(|p| p.launch.session_id.clone());
            // hook 상태: 권한 요청 > 작업 중 > 완료·입력 대기
            let status = {
                use crate::shared::HookState::*;
                let s = self.shared.read(cx);
                let mut best: Option<(crate::shared::HookState, String)> = None;
                for p in &t.panes {
                    if let Some(st) = s.pane_status.get(&p.id) {
                        let rank = |h: crate::shared::HookState| match h {
                            Permission => 3,
                            Working | Background => 2,
                            Done | Waiting => 1,
                        };
                        if best.as_ref().is_none_or(|(b, _)| rank(st.state) > rank(*b)) {
                            best = Some((st.state, st.detail.clone()));
                        }
                    }
                }
                best
            };
            let status_tip = status.as_ref().map(|(st, d)| if d.is_empty() { st.label().to_string() } else { format!("{}: {d}", st.label()) });
            let show_dots = self.shared.read(cx).prefs.notify_dots;
            let status_color = status.as_ref().filter(|_| show_dots).map(|(st, _)| match st {
                crate::shared::HookState::Permission => pal.warn,
                crate::shared::HookState::Working | crate::shared::HookState::Background => pal.accent,
                _ => pal.ok,
            });
            let (tip_kind, deletable) = {
                let s = self.shared.read(cx);
                match tab_sid.as_deref().and_then(|id| s.session(id)) {
                    Some(x) if !x.custom_title.is_empty() => ("직접 붙인 이름", true),
                    Some(x) if !x.ai_title.is_empty() => ("자동 제목 (Claude가 붙임)", true),
                    Some(_) => ("", true),
                    None => ("", false),
                }
            };
            bar = bar.child(
                h_flex()
                    .id(("tab", t.id as usize))
                    .relative()
                    .h_full()
                    .group(SharedString::from(format!("tab-{}", t.id)))
                    // 너비: 제목 길이만큼 (최대 220), 탭이 많으면 다 같이 줄어듦 (최소 112, 그다음은 가로 스크롤)
                    .min_w(px(112.0))
                    .max_w(px(220.0))
                    .flex_shrink(1.0)
                    .tooltip({
                        let mut tip = if tip_kind.is_empty() { title.clone() } else { format!("{title}\n{tip_kind}") };
                        if let Some(st) = &status_tip {
                            tip.push_str(&format!("\n{st}"));
                        }
                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    // 제목은 가운데. 활성 탭만 X 자리를 비움 (다른 탭은 마우스 올리면 X 가 끝을 덮음)
                    .pl(px(26.0))
                    .pr(px(26.0))
                    .gap_1p5()
                    .justify_center()
                    .border_r_1()
                    .border_color(pal.border)
                    .cursor_pointer()
                    .bg(pal.panel)
                    .when(!active, |e| e.hover(|s| s.bg(pal.raised)))
                    // 활성 탭: 아래에 얇은 강조색 줄
                    .when(active, |e| e.child(div().absolute().left_0().right_0().bottom_0().h(px(2.0)).bg(pal.accent)))
                    .on_drag(drag, |d: &DraggedTab, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<DraggedTab>(move |s, _, _, _| s.border_l_2().border_color(pal.accent))
                    .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| {
                        this.move_tab(d.from, i);
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
                    .when(broadcast, |e| e.child(div().flex_none().size(px(7.0)).rounded_full().bg(pal.danger)))
                    .when_some(status_color.filter(|_| !broadcast), |e, c| e.child(div().flex_none().size(px(7.0)).rounded_full().bg(c)))
                    .child(div().min_w_0().truncate().text_sm().text_center().text_color(if exited || !active { pal.dim } else { pal.fg }).child(title))
                    .child(
                        div()
                            .id(("tabx", t.id as usize))
                            .cursor_pointer()
                            .absolute()
                            .right(px(4.0))
                            .top(px(8.0))
                            .size(px(20.0))
                            
                            .when(!active, |e| e.invisible().group_hover(SharedString::from(format!("tab-{}", t.id)), |s| s.visible()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(pal.dim)
                            .hover(|s| s.bg(pal.hover).text_color(pal.fg))
                            .child(Icon::new(IconName::X).xsmall())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.active = i;
                        this.focus_active(window, cx);
                        let ids: Vec<String> = this.tabs.get(i).map(|t| t.panes.iter().map(|p| p.id.clone()).collect()).unwrap_or_default();
                        this.shared.update(cx, |s, cx| {
                            let mut any = false;
                            for id in &ids {
                                any |= s.clear_seen(id);
                            }
                            if any {
                                cx.notify();
                            }
                        });
                        if ev.click_count() >= 2 {
                            this.rename_tab(i, window, cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx)))
                    .context_menu({
                        let ws = ws.clone();
                        let is_main = self.is_main;
                        move |menu, _, _| {
                            let act = |label: &str, f: fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>)| {
                                let ws = ws.clone();
                                PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                    let _ = ws.update(cx, |this, cx| f(this, i, window, cx));
                                })
                            };
                            let mut m = menu
                                .item(act("이름 변경", |w, i, win, cx| w.rename_tab(i, win, cx)).icon(IconName::Pencil))
                                .when(deletable, |m| {
                                    m.item(act("갈래치기 (복사본으로 새 탭)", |w, i, win, cx| {
                                        if let Some(sid) = w.tabs.get(i).and_then(|t| t.panes.get(t.focused)).and_then(|p| p.launch.session_id.clone()) {
                                            w.fork_session(&sid, win, cx);
                                        }
                                    }))
                                })
                                .separator()
                                .item(act("같은 창에 탭 복제", |w, i, win, cx| w.duplicate_tab(i, false, win, cx)).icon(IconName::Copy))
                                .item(act("새 창에 탭 복제", |w, i, win, cx| w.duplicate_tab(i, true, win, cx)))
                                .separator();
                            if can_split {
                                m = m
                                    .item(act("세로로 분할 (같은 세션)", |w, i, win, cx| w.split(i, None, win, cx)).icon(IconName::Columns2))
                                    .item(act("세로로 분할 (다른 세션...)", |w, i, win, cx| w.pick_session_for_split(i, win, cx)))
                                    .separator();
                            }
                            m.item(act(if broadcast { "브로드캐스트 끄기" } else { "브로드캐스트 켜기 (Ctrl+Alt+B)" }, |w, i, _, cx| w.toggle_broadcast(i, cx)).icon(IconName::Radio))
                                .item(act("새 창으로 옮기기", |w, i, win, cx| w.detach_tab(i, win, cx)).icon(IconName::ExternalLink))
                                .when(!is_main, |m| m.item(act("메인 창으로 옮기기", |w, i, win, cx| w.send_tab_to_main(i, win, cx))))
                                .separator()
                                .item(act("탭 닫기", |w, i, win, cx| w.close_tab(i, win, cx)).icon(IconName::X))
                                .when(deletable, |m| {
                                    m.item(act("세션 삭제…", |w, i, win, cx| {
                                        let pi = w.tabs.get(i).map_or(0, |t| t.focused);
                                        w.delete_pane_session(i, pi, win, cx)
                                    }).icon(IconName::Trash))
                                })
                        }
                    }),
            );
        }
        // 빈 곳에 놓으면 맨 뒤로
        let bar = bar.child(
            div()
                .id("tabs-end")
                .flex_1()
                .h_full()
                .drag_over::<DraggedTab>(move |s, _, _, _| s.border_l_2().border_color(pal.accent))
                .on_drop(cx.listener(|this, d: &DraggedTab, window, cx| {
                    let last = this.tabs.len().saturating_sub(1);
                    this.move_tab(d.from, last);
                    this.focus_active(window, cx);
                    cx.notify();
                })),
        );
        // 넘치면: 좌우로 넘기기 + 모든 탭 목록
        let max = self.tab_scroll.max_offset().x;
        let off = -self.tab_scroll.offset().x;
        let overflow = max > px(1.0);
        let nav = |id: &'static str, icon: IconName, enabled: bool, dx: f32| {
            div()
                .id(id)
                .flex_none()
                .size(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .text_color(if enabled { pal.fg } else { pal.dim.opacity(0.4) })
                .when(enabled, |e| e.cursor_pointer().hover(|s| s.bg(pal.hover)))
                .child(Icon::new(icon).small())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut o = this.tab_scroll.offset();
                    let max = this.tab_scroll.max_offset().x;
                    o.x = (o.x - px(dx)).clamp(-max, px(0.0));
                    this.tab_scroll.set_offset(o);
                    cx.notify();
                }))
        };
        let list = {
            let ws = ws.clone();
            let items: Vec<(usize, String)> = self.tabs.iter().enumerate().map(|(i, t)| (i, t.title().to_string())).collect();
            let cur = self.active;
            Button::new("tab-list").icon(IconName::ChevronDown).ghost().small().tooltip("모든 탭").dropdown_menu(move |menu, _, _| {
                let mut m = menu;
                for (i, title) in &items {
                    let (ws, i) = (ws.clone(), *i);
                    m = m.item(PopupMenuItem::new(title.clone()).checked(i == cur).on_click(move |_, window, cx| {
                        let _ = ws.update(cx, |this, cx| {
                            this.active = i;
                            this.focus_active(window, cx);
                            cx.notify();
                        });
                    }));
                }
                m
            })
        };
        h_flex()
            .h(px(36.0))
            .flex_none()
            .bg(pal.panel)
            .border_b_1()
            .border_color(pal.border)
            .child(bar)
            .when(overflow, |e| {
                e.child(
                    h_flex()
                        .flex_none()
                        .h_full()
                        .px_1()
                        .gap_0p5()
                        .border_l_1()
                        .border_color(pal.border)
                        .child(nav("tab-left", IconName::ChevronLeft, off > px(1.0), -240.0))
                        .child(nav("tab-right", IconName::ChevronRight, off < max - px(1.0), 240.0))
                        .child(list),
                )
            })
    }

    fn render_panes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal(cx);
        let ti = self.active;
        let ws = cx.entity().downgrade();
        let Some(t) = self.tabs.get_mut(ti) else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(pal.term_bg)
                .child(div().text_xl().font_semibold().text_color(pal.fg).child("Claude Code 세션을 선택하세요"))
                .child(div().text_sm().text_color(pal.dim).child("사이드바에서 세션을 더블클릭하거나, 프로젝트를 오른쪽 클릭해 새 세션을 시작하세요."))
                .into_any_element();
        };
        t.normalize();
        let multi = t.panes.len() > 1;
        let zoomed = t.zoomed;
        let broadcast = t.broadcast;
        let focused = t.focused;
        let tab_id = t.id;
        let n = t.panes.len();
        let mut row = h_flex().id(("panes", tab_id as usize)).size_full().bg(pal.term_bg);
        for (pi, p) in t.panes.iter().enumerate() {
            if zoomed.is_some_and(|z| z != pi) {
                continue;
            }
            let ratio = if zoomed.is_some() { 1.0 } else { t.ratios[pi] };
            let is_focus = pi == focused;
            let claude = p.launch.is_claude();
            let mut col = v_flex().h_full().min_w_0().flex_basis(relative(ratio)).flex_grow_1().flex_shrink_1();
            if multi {
                col = col.child(
                    h_flex()
                        .id(("ph", pi))
                        .cursor_pointer()
                        .h(px(26.0))
                        .flex_none()
                        .px_2()
                        .gap_1()
                        .bg(if is_focus { pal.raised } else { pal.panel })
                        .border_b_1()
                        .border_color(if is_focus { pal.accent } else { pal.border })
                        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(if p.exited || !is_focus { pal.dim } else { pal.fg }).child(p.title.clone()))
                        .child(small_btn(("pz", pi), if zoomed.is_some() { IconName::Minimize2 } else { IconName::Maximize2 }, pal).on_click(cx.listener(move |this, _, _, cx| this.toggle_zoom(ti, pi, cx))))
                        .child(small_btn(("pc", pi), IconName::X, pal).on_click(cx.listener(move |this, _, window, cx| this.close_pane(ti, pi, window, cx))))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            if ev.click_count() >= 2 {
                                this.toggle_zoom(ti, pi, cx);
                            } else if let Some(t) = this.tabs.get_mut(ti) {
                                t.focused = pi;
                                this.focus_active(window, cx);
                                cx.notify();
                            }
                        })),
                );
            }
            col = col.child(
                div()
                    .id(("term", pi))
                    .flex_1()
                    .min_h_0()
                    .when(broadcast, |e| e.border_1().border_color(pal.danger.opacity(0.7)))
                    .child(p.view.clone())
                    .context_menu({
                        let ws = ws.clone();
                        let view = p.view.clone();
                        let pane_deletable = p.launch.is_claude() && p.launch.session_id.as_deref().is_some_and(|id| self.shared.read(cx).session(id).is_some());
                        move |menu, _, cx| {
                            let has_sel = view.read(cx).term.has_selection();
                            let (v1, v2) = (view.clone(), view.clone());
                            let act = |label: &str, f: fn(&mut Workspace, usize, usize, &mut Window, &mut Context<Workspace>)| {
                                let ws = ws.clone();
                                PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                    let _ = ws.update(cx, |this, cx| f(this, ti, pi, window, cx));
                                })
                            };
                            let mut m = menu
                                .item(PopupMenuItem::new(if has_sel { "복사" } else { "복사 (선택 없음)" }).icon(IconName::Copy).disabled(!has_sel).on_click(move |_, _, cx| {
                                    v1.update(cx, |v, cx| {
                                        v.copy_selection(cx);
                                    });
                                }))
                                .item(PopupMenuItem::new("붙여넣기").icon(IconName::ClipboardPaste).on_click(move |_, _, cx| v2.update(cx, |v, cx| v.paste(cx))))
                                .separator();
                            if n < MAX_PANES && claude {
                                m = m
                                    .item(act("세로로 분할 (같은 세션)", |w, ti, _, win, cx| w.split(ti, None, win, cx)).icon(IconName::Columns2))
                                    .item(act("세로로 분할 (다른 세션...)", |w, ti, _, win, cx| w.pick_session_for_split(ti, win, cx)))
                                    .separator();
                            }
                            if multi {
                                m = m
                                    .item(act(if zoomed.is_some() { "전체화면 해제" } else { "전체화면 (Ctrl+Shift+Enter)" }, |w, ti, pi, _, cx| w.toggle_zoom(ti, pi, cx)).icon(IconName::Maximize2))
                                    .item(act("새 탭으로 빼기", |w, ti, pi, win, cx| w.pane_to_new_tab(ti, pi, win, cx)))
                                    .separator();
                            }
                            m.item(act("pane 닫기", |w, ti, pi, win, cx| w.close_pane(ti, pi, win, cx)).icon(IconName::X))
                                .when(pane_deletable, |m| m.item(act("세션 삭제…", |w, ti, pi, win, cx| w.delete_pane_session(ti, pi, win, cx)).icon(IconName::Trash)))
                        }
                    }),
            );
            row = row.child(col);
            // 구분선 (끌어서 비율 조절, 더블클릭 1:1)
            if zoomed.is_none() && pi + 1 < n {
                row = row.child(
                    div()
                        .id(("div", pi))
                        .w(px(5.0))
                        .h_full()
                        .flex_none()
                        .bg(pal.border)
                        .cursor_col_resize()
                        .hover(|s| s.bg(pal.accent.opacity(0.5)))
                        .on_drag(DraggedDivider { tab: ti, index: pi }, |d, _, _, cx| cx.new(|_| d.clone()))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                if let Some(t) = this.tabs.get_mut(ti) {
                                    let pair = t.ratios[pi] + t.ratios[pi + 1];
                                    t.ratios[pi] = pair / 2.0;
                                    t.ratios[pi + 1] = pair / 2.0;
                                }
                                cx.notify();
                            }
                        })),
                );
            }
        }
        row.on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<DraggedDivider>, _, cx| {
            let d = ev.drag(cx).clone();
            let frac = (ev.event.position.x - ev.bounds.left()) / ev.bounds.size.width;
            this.set_ratio(d.tab, d.index, frac);
            cx.notify();
        }))
        // 다른 탭을 여기에 놓으면 분할로 합치기
        .drag_over::<DraggedTab>(move |s, _, _, _| s.border_2().border_color(pal.accent.opacity(0.6)))
        .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| this.merge_tab(d.from, ti, window, cx)))
        .into_any_element()
    }

    fn render_status(&self, cx: &App) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let mut row = h_flex().h(px(26.0)).flex_none().px_3().gap_3().text_xs().text_color(pal.dim).bg(pal.panel).border_t_1().border_color(pal.border);
        let pane = self.tabs.get(self.active).and_then(|t| t.panes.get(t.focused));
        let mut any = false;
        if let Some(u) = pane.and_then(|p| s.tracked.get(&p.id)).and_then(|sid| s.usage.sessions.get(sid)) {
            any = true;
            row = row.child(
                h_flex()
                    .gap_1p5()
                    .child(div().size(px(7.0)).rounded_full().bg(model_color(u.model.as_deref(), pal)))
                    .child("세션")
                    .child(div().text_color(pal.fg).font_semibold().child(util::format_tokens(u.totals.total())))
                    .child(format!("{} · {}→{}", u.model.clone().unwrap_or_default(), util::clock(u.first_ts.as_deref()), util::clock(u.last_ts.as_deref()))),
            );
        }
        if let Some(o) = &s.usage.oauth {
            any = true;
            row = row.child(quota("5h", o.five_hour.utilization, o.five_hour.resets_at.as_deref(), pal)).child(quota("주간", o.seven_day.utilization, o.seven_day.resets_at.as_deref(), pal));
            if let Some(sc) = &o.seven_day_scoped {
                row = row.child(quota(&format!("주간 {}", sc.label.clone().unwrap_or_else(|| "모델".into())), sc.utilization, sc.resets_at.as_deref(), pal));
            }
        }
        if !any {
            row = row.child("세션을 열면 사용량이 표시됩니다");
        }
        row = row.child(div().flex_1());
        // Claude Code 점검·업데이트 중이거나 세션을 차례로 여는 중
        match (s.bin.phase.label(), s.waiting_count()) {
            (Some(l), _) => row = row.child(div().text_color(pal.accent).child(l)),
            (None, n) if n > 0 => row = row.child(div().text_color(pal.accent).child(format!("세션 {n}개 차례로 여는 중…"))),
            _ => {}
        }
        if self.tabs.get(self.active).is_some_and(|t| t.broadcast) {
            row = row.child(div().text_color(pal.danger).child("● 브로드캐스트"));
        }
        if let Some(p) = pane {
            let v = p.view.read(cx);
            let (c, r) = v.term.grid_size();
            row = row.child(format!("{c}×{r} · {:.0}pt", v.look.font_size));
        }
        row
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, statusbar, sidebar_w, sidebar_pos, sidebar_hidden) = {
            let s = self.shared.read(cx);
            (s.pal, s.prefs.statusbar_visible, s.prefs.sidebar_width, s.prefs.sidebar_pos, s.prefs.sidebar_hidden)
        };
        let font = cx.theme().font_family.clone();
        if self.last_term_size == 0.0 {
            self.last_term_size = self.shared.read(cx).prefs.term_size;
        }
        self.sync_looks(cx);
        // 창 제목 = 활성 탭 제목
        self.sync_titles(cx);
        // 지금 보고 있는 세션 (사이드바 강조): 앞에 있는 창 기준. 완료 표시는 탭을 누르거나 키를 칠 때까지 남김
        if window.is_window_active() {
            let cur = self.tabs.get(self.active).and_then(|t| t.panes.get(t.focused)).and_then(|p| p.launch.session_id.clone());
            if self.shared.read(cx).active_session != cur {
                self.shared.update(cx, |s, cx| {
                    s.active_session = cur;
                    cx.notify();
                });
            }
        }
        // 창 제목: 권한 요청 + 완료 탭 수 (작업 표시줄 뱃지는 update_badge 에서)
        let badge = self.badge_value(cx);
        let base = self.tabs.get(self.active).map(|t| t.title().to_string()).map(|t| if cfg!(debug_assertions) { format!("{t} — Tabsy (dev)") } else { t }).unwrap_or_else(|| crate::APP_TITLE.into());
        let title = match badge {
            Some((_, n)) => format!("({n}) {base}"),
            None => base,
        };
        if title != self.last_title {
            window.set_window_title(&title);
            self.last_title = title;
        }

        let tabs = self.render_tabs(cx);
        let panes = self.render_panes(cx);
        let toast = self.toast.clone().map(|(text, seq)| {
            div().absolute().bottom(px(if statusbar { 40.0 } else { 16.0 })).left_0().right_0().flex().justify_center().child(
                h_flex()
                    .id(("toast", seq as usize))
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(pal.border)
                    .shadow_md()
                    .text_sm()
                    .text_color(pal.fg)
                    .child(Icon::new(IconName::Check).small().text_color(pal.accent))
                    .child(text)
                    .with_animation(("toast-in", seq as usize), Animation::new(Duration::from_millis(120)), |e, t| e.opacity(t)),
            )
        });
        let main = v_flex()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(tabs)
            .child(div().flex_1().min_h_0().child(panes))
            .when(statusbar, |e| e.child(self.render_status(cx)))
            .children(toast);

        let root = h_flex()
            .size_full()
            .bg(pal.bg)
            .text_color(pal.fg)
            .font_family(font)
            .track_focus(&self.root_focus)
            .capture_key_down(cx.listener(Self::capture_keys))
            // 탭을 창 밖으로 끌어 놓으면 새 창으로 (누르는 동안 마우스를 잡고 있어 창 밖에서 놓아도 알림이 옴)
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<DraggedTab>, _, _| {
                if let Some(d) = ev.dragged_item().downcast_ref::<DraggedTab>() {
                    this.tab_drag = Some((d.from, ev.event.position));
                }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, window, cx| this.drop_tab_outside(ev.position, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.tab_drag = None));
        if !self.is_main {
            return root.child(main);
        }
        let right = sidebar_pos == SidebarPos::Right;
        if sidebar_hidden {
            let edge = div()
                .id("sidebar-open")
                .w(px(14.0))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .bg(pal.panel)
                .cursor_pointer()
                .text_color(pal.dim)
                .hover(|s| s.bg(pal.raised).text_color(pal.fg))
                .child(Icon::new(if right { IconName::ChevronLeft } else { IconName::ChevronRight }).xsmall())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shared.update(cx, |s, cx| {
                        s.prefs.sidebar_hidden = false;
                        cx.notify();
                    })
                }));
            return if right { root.child(main).child(edge) } else { root.child(edge).child(main) };
        }
        let sidebar = crate::sidebar::render(self, px(sidebar_w), window, cx);
        // 손잡이: 화면 배치에서 빼고 경계선 위에 투명하게 겹침 (보이는 건 원래 1px 경계선, 잡히는 폭만 10px)
        let handle = div()
            .id("sidebar-resize")
            // 아래 터미널에 마우스가 넘어가지 않게 (크기 조절 중 글자가 선택되지 않게)
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(10.0))
            // 대부분 사이드바 쪽에 걸침 (터미널 쪽은 2px만: 터미널 스크롤바와 안 겹치게)
            .when(right, |e| e.right(px(sidebar_w - 8.0)).justify_start())
            .when(!right, |e| e.left(px(sidebar_w - 8.0)).justify_end())
            .group("sb-resize")
            .flex()
            .cursor_col_resize()
            // 올리면 경계 자리에 강조선
            // 강조선은 경계 자리에
            .child(div().w(px(2.0)).h_full().when(right, |e| e.ml(px(1.0))).when(!right, |e| e.mr(px(1.0))).group_hover("sb-resize", |s| s.bg(pal.accent.opacity(0.7))))
            .on_drag(SidebarResize, |r, _, _, cx| cx.new(|_| r.clone()));
        let root = root.on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<SidebarResize>, _, cx| {
            let x = if right { ev.bounds.right() - ev.event.position.x } else { ev.event.position.x - ev.bounds.left() };
            let w = f32::from(x).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
            this.shared.update(cx, |s, cx| {
                if (s.prefs.sidebar_width - w).abs() > 0.5 {
                    s.prefs.sidebar_width = w;
                    cx.notify();
                }
            });
        }));
        let root = root.relative();
        let handle = (!self.sb_dragging).then_some(handle);
        if right {
            root.child(main).child(sidebar).children(handle)
        } else {
            root.child(sidebar).child(main).children(handle)
        }
    }
}

// ───────── 작은 부품 ─────────

/// 창 위치·크기 ([x, y, 너비, 높이], 최대화). 너무 작으면(최소화 등) None
fn window_geo(window: &Window) -> Option<([f32; 4], bool)> {
    let (b, max) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    if f32::from(b.size.width) < 100.0 || f32::from(b.size.height) < 100.0 {
        return None;
    }
    Some(([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)], max))
}

/// 지난번 보조 창을 같은 자리에 다시 열고 탭·분할을 대기 pane 으로 채움 (지금 바로, 실행 줄 순서를 지키려고)
pub fn open_restored_window(shared: Entity<Shared>, wl: ssm_core::WindowLayout, cx: &mut App) {
    let mut opts = crate::window_options(false, cx);
    if !crate::offscreen() {
        if let Some([x, y, w, h]) = wl.bounds {
            let b = Bounds::new(point(px(x), px(y)), size(px(w.max(640.0)), px(h.max(400.0))));
            let probe = Bounds::new(b.origin, size(px(200.0), px(60.0)));
            if cx.displays().iter().any(|d| d.bounds().intersects(&probe)) {
                opts.window_bounds = Some(if wl.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) });
            }
        }
    }
    if let Ok((h, _)) = gpui_kit::open_window(opts, cx, move |window, cx| {
        cx.new(|cx| {
            let mut ws = Workspace::new(shared, false, vec![], window, cx);
            ws.restore_tabs(&wl, window, cx);
            ws
        })
    }) {
        crate::place_offscreen(h, -3500, cx);
    }
}

/// 사이드바 너비 끌기 표식
#[derive(Clone)]
pub struct SidebarResize;

impl Render for SidebarResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// 분할 구분선 끌기 표식
#[derive(Clone)]
pub struct DraggedDivider {
    tab: usize,
    index: usize,
}

impl Render for DraggedDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// 끌고 있는 탭
#[derive(Clone)]
pub struct DraggedTab {
    from: usize,
    title: String,
    pal: Pal,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        div().px_3().py_1p5().rounded_md().bg(pal.raised).border_1().border_color(pal.accent).text_sm().text_color(pal.fg).shadow_lg().child(self.title.clone())
    }
}

pub fn small_btn(id: impl Into<ElementId>, icon: IconName, pal: Pal) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .cursor_pointer()
        .text_color(pal.dim)
        .hover(|s| s.bg(pal.hover).text_color(pal.fg))
        .child(Icon::new(icon).xsmall())
}

pub fn quota(label: &str, pct: f64, reset: Option<&str>, pal: Pal) -> impl IntoElement {
    let clock = util::reset_clock(reset);
    let tip = util::reset_countdown(reset);
    h_flex()
        .id(SharedString::from(format!("q-{label}")))
        .gap_1p5()
        .child(label.to_string())
        .child(div().w(px(56.0)).h(px(6.0)).rounded_full().bg(pal.hover).child(div().h_full().rounded_full().bg(pal.pct(pct)).w(relative((pct / 100.0).clamp(0.0, 1.0) as f32))))
        .child(div().text_color(pal.fg).child(format!("{pct:.0}%")))
        .when(!clock.is_empty(), |e| e.child(clock))
        .when(!tip.is_empty(), |e| e.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
}

pub fn model_color(model: Option<&str>, pal: Pal) -> Hsla {
    let m = model.unwrap_or("").to_lowercase();
    let c = if m.contains("sonnet") {
        0x60a5fa
    } else if m.contains("opus") {
        0xa78bfa
    } else if m.contains("haiku") {
        0x34d399
    } else if m.contains("fable") {
        0xfb7185
    } else {
        return pal.dim;
    };
    rgb(c).into()
}

/// 제목이 겹치면 ` (n)` 붙이기 (옛 앱 dedupeTitle)
pub fn dedupe_title(base: &str, existing: &[String]) -> String {
    if !existing.iter().any(|t| t == base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base} ({n})")).find(|c| !existing.contains(c)).unwrap_or_default()
}

/// 열린 세션 탭을 먼저 닫고 300ms 뒤 f 실행 (죽은 claude 가 대화 파일을 다시 만들지 않게, 옛 앱 v1.2.6)
pub fn after_closing_sessions(shared: &Entity<Shared>, ids: Vec<String>, cx: &mut App, f: impl FnOnce(&mut Shared) + 'static) {
    let open = shared.read(cx).open_session_ids();
    let to_close: Vec<String> = ids.into_iter().filter(|id| open.contains(id)).collect();
    let wait = !to_close.is_empty();
    if wait {
        shared.update(cx, |s, cx| {
            s.push_cmd(crate::shared::WsCmd::CloseSessions(to_close));
            cx.notify();
        });
    }
    let shared = shared.clone();
    cx.spawn(async move |cx| {
        if wait {
            cx.background_executor().timer(Duration::from_millis(300)).await;
        }
        let _ = cx.update(|cx| {
            shared.update(cx, |s, cx| {
                f(s);
                s.reload();
                cx.notify();
            })
        });
    })
    .detach();
}

/// 세션 삭제 (모든 계정에서 대화 파일을 찾아 지움)
pub fn delete_sessions_after_closing(shared: &Entity<Shared>, ids: Vec<String>, cx: &mut App) {
    let ids2 = ids.clone();
    after_closing_sessions(shared, ids, cx, move |s| {
        for id in &ids2 {
            if let Some((path, account)) = s.paths.find_session_jsonl(id) {
                let folder = path.parent().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                let _ = s.paths.delete_session(id, &folder, Some(&account));
            }
        }
    });
}
