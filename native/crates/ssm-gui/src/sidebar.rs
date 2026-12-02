//! 사이드바: 검색 · 라벨 칩 · 프로젝트 트리 · 우클릭 메뉴 · 계정별 사용량 · 아래 버튼들.
//! 묶는 규칙·정렬·문구는 옛 앱(main.ts renderTree/renderChips)과 같게.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable, StyledExt, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssm_core::SessionInfo;

use crate::dialogs;
use crate::shared::Shared;
use crate::theme::Pal;
use crate::util;
use crate::workspace::{IconName, Workspace};

struct Node {
    key: String,
    name: String,
    sub: Option<String>,
    is_group: bool,
    label: Option<String>,
    folder: String,
    path: String,
    /// 묶음에 든 프로젝트 (폴더, 경로). 세션이 남아 있는 폴더만
    members: Vec<(String, String)>,
    sessions: Vec<SessionInfo>,
    /// 고정한 프로젝트 (세션이 없어도 남음). 묶음 노드는 false
    pinned: bool,
    /// 최상위 폴더 노드. `sessions` 는 그 폴더에서 바로 연 세션, `children` 은 하위 폴더 프로젝트
    is_root: bool,
    children: Vec<Node>,
}

impl Node {
    fn project(key: String, name: String, folder: &str, path: &str, pinned: bool) -> Self {
        Node { key, name, sub: None, is_group: false, label: None, folder: folder.to_string(), path: path.to_string(), members: vec![], sessions: vec![], pinned, is_root: false, children: vec![] }
    }

    fn total(&self) -> usize {
        self.sessions.len() + self.children.iter().map(|c| c.sessions.len()).sum::<usize>()
    }
}

fn root_key(path: &str) -> String {
    format!("__root__:{}", ssm_core::norm_path(path))
}

/// 프로젝트가 들어갈 최상위 폴더와 상대 경로. 라벨이 있어도 최상위 폴더 안에 둠 (라벨 묶음은 같은 최상위 안에서만)
fn root_of<'a>(s: &'a Shared, path: &str) -> Option<(&'a str, String)> {
    ssm_core::nearest_root(path, &s.data.roots)
}

/// 같은 라벨을 단 폴더들 (세션이 남아 있거나 고정한 것만, 지운 폴더의 라벨로 부풀지 않게). `scope` 를 통과한 것만 셈
fn label_members(s: &Shared, label: &str, scope: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    let all = s.data.sessions.iter().map(|x| (&x.project_folder, &x.project_path)).chain(s.data.pinned.iter().map(|p| (&p.folder, &p.path)));
    let mut m: Vec<(String, String)> = Vec::new();
    for (folder, path) in all {
        if s.project_label(folder).is_some_and(|l| l == label) && scope(path) && !m.iter().any(|(f, _)| f == folder) {
            m.push((folder.clone(), path.clone()));
        }
    }
    m.sort_by(|a, b| util::ko_cmp(&util::last_segment(&a.1), &util::last_segment(&b.1)));
    m
}

fn matches(s: &Shared, x: &SessionInfo, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let has = |t: &str| t.to_lowercase().contains(q);
    has(&x.first_prompt) || has(&x.summary) || x.labels.iter().any(|l| has(l)) || has(&x.custom_title) || has(&x.ai_title) || has(&x.project_path) || has(&x.git_branch) || s.project_label(&x.project_folder).is_some_and(|l| has(l))
}

fn in_project(ws: &Workspace, s: &Shared, x: &SessionInfo) -> bool {
    in_scope(ws, s, &x.project_folder, &x.project_path)
}

/// 위쪽 칩(프로젝트 라벨·최상위 폴더) 거르기
fn in_scope(ws: &Workspace, s: &Shared, folder: &str, path: &str) -> bool {
    if let Some(r) = &ws.root_filter {
        return root_of(s, path).is_some_and(|(x, _)| ssm_core::norm_path(x) == ssm_core::norm_path(r));
    }
    ws.project_filter.as_ref().is_none_or(|l| s.project_label(folder) == Some(l))
}

fn in_tag(ws: &Workspace, x: &SessionInfo) -> bool {
    match &ws.tag_filter {
        None => true,
        Some(t) if t.is_empty() => x.labels.is_empty(),
        Some(t) => x.labels.iter().any(|l| l == t),
    }
}

/// `pins`: 세션이 없어도 보일 고정 프로젝트 (검색·태그 필터 중이면 비움)
/// `roots`: 보일 최상위 폴더 (검색·태그 필터 중이면 걸린 세션이 있는 것만 남김)
fn build_nodes(s: &Shared, list: Vec<SessionInfo>, pins: &[ssm_core::PinnedProject], roots: &[String], prune_roots: bool) -> Vec<Node> {
    // 최상위 폴더 아래 것은 먼저 떼어 냄
    let mut root_nodes: Vec<Node> = roots
        .iter()
        .map(|r| {
            let mut n = Node::project(root_key(r), util::last_segment(r), &ssm_core::sessions::encode_path_to_folder(r), r, false);
            n.is_root = true;
            n
        })
        .collect();
    let mut rest = Vec::new();
    for x in list {
        match root_of(s, &x.project_path) {
            Some((r, rel)) => match root_nodes.iter_mut().find(|n| n.key == root_key(r)) {
                Some(n) => root_child(n, r, &x.project_folder, &x.project_path, rel, s).sessions.push(x),
                None => rest.push(x),
            },
            None => rest.push(x),
        }
    }
    let mut rest_pins = Vec::new();
    for p in pins {
        match root_of(s, &p.path) {
            Some((r, rel)) => match root_nodes.iter_mut().find(|n| n.key == root_key(r)) {
                Some(n) => {
                    root_child(n, r, &p.folder, &p.path, rel, s);
                }
                None => rest_pins.push(p.clone()),
            },
            None => rest_pins.push(p.clone()),
        }
    }
    if prune_roots {
        root_nodes.retain(|n| n.total() > 0);
    }
    for n in &mut root_nodes {
        ssm_core::sort_sessions_by_modified(&mut n.sessions);
        for c in &mut n.children {
            ssm_core::sort_sessions_by_modified(&mut c.sessions);
        }
        n.children.sort_by(|a, b| util::ko_cmp(&a.name, &b.name));
        if let Some(order) = s.prefs.child_order.get(&n.key) {
            n.children.sort_by_key(|c| order.iter().position(|k| *k == c.key).unwrap_or(usize::MAX));
        }
    }
    root_nodes.sort_by(|a, b| util::ko_cmp(&a.name, &b.name));
    let mut nodes = root_nodes;
    nodes.extend(build_flat(s, rest, &rest_pins, roots));
    // 끌어서 정한 순서가 먼저, 나머지는 기본 순서 그대로 뒤에
    let order = &s.prefs.project_order;
    nodes.sort_by_key(|n| order.iter().position(|k| *k == n.key).unwrap_or(usize::MAX));
    nodes
}

/// 최상위 노드 안에서 그 폴더 자리: 최상위 폴더 자체면 노드 자신, 아니면 하위 프로젝트 (없으면 만듦).
/// 라벨이 있으면 라벨이 이름이 되고, 같은 최상위 안에서 같은 라벨끼리 한 묶음
fn root_child<'a>(n: &'a mut Node, root: &str, folder: &str, path: &str, rel: String, s: &Shared) -> &'a mut Node {
    if rel.is_empty() {
        return n;
    }
    let label = s.project_label(folder).filter(|l| !l.is_empty()).cloned();
    let key = match &label {
        Some(l) => format!("__childlabel__:{}:{l}", n.key),
        None => format!("__child__:{folder}"),
    };
    let i = match n.children.iter().position(|c| c.key == key) {
        Some(i) => i,
        None => {
            let pinned = s.data.pinned.iter().any(|p| p.folder == folder);
            let mut c = Node::project(key, rel.clone(), folder, path, pinned);
            if let Some(l) = label {
                let members = label_members(s, &l, |p| root_of(s, p).is_some_and(|(r, _)| r == root));
                c.is_group = members.len() >= 2;
                c.sub = Some(if c.is_group { format!("{}개 프로젝트", members.len()) } else { rel });
                c.pinned = !c.is_group && pinned;
                c.name = l.clone();
                c.label = Some(l);
                c.members = members;
            }
            n.children.push(c);
            n.children.len() - 1
        }
    };
    &mut n.children[i]
}

/// 최상위 폴더 밖 (또는 지금 안 보이는 최상위 안): 라벨 묶음과 낱개 프로젝트 (옛 방식)
fn build_flat(s: &Shared, list: Vec<SessionInfo>, pins: &[ssm_core::PinnedProject], roots: &[String]) -> Vec<Node> {
    // 라벨별 프로젝트. 보이는 최상위 폴더 안 것은 그쪽 묶음이라 뺌
    let flat = |p: &str| root_of(s, p).is_none_or(|(r, _)| !roots.iter().any(|x| x == r));
    let mut label_members: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for folder in list.iter().map(|x| &x.project_folder).chain(pins.iter().map(|p| &p.folder)) {
        if let Some(l) = s.project_label(folder).filter(|l| !l.is_empty()) {
            if !label_members.contains_key(l) {
                label_members.insert(l.clone(), self::label_members(s, l, flat));
            }
        }
    }
    let mut map: BTreeMap<String, Node> = BTreeMap::new();
    let node_for = |map: &mut BTreeMap<String, Node>, folder: &str, path: &str| -> String {
        let label = s.project_label(folder).cloned();
        let key = label.clone().unwrap_or_else(|| format!("__unlabeled__:{folder}"));
        map.entry(key.clone()).or_insert_with(|| {
            let members = label.as_ref().and_then(|l| label_members.get(l)).cloned().unwrap_or_default();
            let count = members.len();
            let is_group = count >= 2;
            let (name, sub) = match &label {
                Some(l) if is_group => (l.clone(), Some(format!("{count}개 프로젝트"))),
                Some(l) => (l.clone(), Some(util::last_segment(path))),
                None => (util::last_segment(path), None),
            };
            let pinned = !is_group && s.data.pinned.iter().any(|p| p.folder == folder);
            Node { key: key.clone(), name, sub, is_group, label, folder: folder.to_string(), path: path.to_string(), members, sessions: vec![], pinned, is_root: false, children: vec![] }
        });
        key
    };
    for x in list {
        let key = node_for(&mut map, &x.project_folder, &x.project_path);
        if let Some(n) = map.get_mut(&key) {
            n.sessions.push(x);
        }
    }
    for p in pins {
        node_for(&mut map, &p.folder, &p.path);
    }
    let mut nodes: Vec<Node> = map.into_values().collect();
    for n in &mut nodes {
        ssm_core::sort_sessions_by_modified(&mut n.sessions);
    }
    nodes.sort_by(|a, b| b.label.is_some().cmp(&a.label.is_some()).then_with(|| util::ko_cmp(&a.name, &b.name)));
    nodes
}

/// 끌고 있는 프로젝트 헤더. `parent` = 들어 있는 최상위 키 (맨 위 단이면 None). 같은 단끼리만 옮김
#[derive(Clone)]
struct DraggedProject {
    key: String,
    parent: Option<String>,
    index: usize,
    name: String,
    pal: Pal,
}

impl Render for DraggedProject {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        div().px_3().py_1p5().rounded_md().bg(pal.raised).border_1().border_color(pal.accent).text_sm().font_semibold().text_color(pal.fg).shadow_lg().child(self.name.clone())
    }
}

/// 순서를 저장할 자리: 맨 위 단이면 `project_order`, 최상위 안이면 `child_order[parent]`
fn order_of<'a>(s: &'a mut Shared, parent: &Option<String>) -> &'a mut Vec<String> {
    match parent {
        None => &mut s.prefs.project_order,
        Some(p) => s.prefs.child_order.entry(p.clone()).or_default(),
    }
}

/// `from` 을 `to` 자리로 옮긴 순서를 저장한다. 지금 안 보이는(필터로 숨은) 프로젝트의 순서는 뒤에 그대로 둔다.
fn move_project(s: &mut Shared, parent: &Option<String>, visible: &[String], from: &str, to: usize) {
    let mut keys: Vec<String> = visible.iter().filter(|k| *k != from).cloned().collect();
    keys.insert(to.min(keys.len()), from.to_string());
    let order = order_of(s, parent);
    let rest: Vec<String> = order.iter().filter(|k| !keys.contains(k)).cloned().collect();
    keys.extend(rest);
    *order = keys;
}

pub fn render(ws: &mut Workspace, width: Pixels, _window: &mut Window, cx: &mut Context<Workspace>) -> impl IntoElement {
    let shared = ws.shared.clone();
    let s = shared.read(cx);
    let pal = s.pal;
    let q = ws.query.trim().to_lowercase();
    // 일회성(claude -p / SDK) 세션은 설정을 켰을 때만, 대화 전 세션은 임시 행으로 같이
    let show_oneshot = s.cfg.show_oneshot();
    let pending = s.pending_sessions();
    let filtered: Vec<SessionInfo> = s
        .data
        .sessions
        .iter()
        .filter(|x| show_oneshot || !x.is_oneshot)
        .chain(pending.iter())
        .filter(|x| matches(s, x, &q) && in_project(ws, s, x) && in_tag(ws, x))
        .cloned()
        .collect();
    let total = s.data.sessions.iter().filter(|x| show_oneshot || !x.is_oneshot).count() + pending.len();
    let shown = filtered.len();
    let searching = !q.is_empty();
    // 고정 프로젝트: 검색·태그 필터 중엔 빈 프로젝트를 숨기고, 프로젝트 라벨 필터는 따름
    let pins: Vec<ssm_core::PinnedProject> = if searching || ws.tag_filter.is_some() {
        vec![]
    } else {
        s.data.pinned.iter().filter(|p| in_scope(ws, s, &p.folder, &p.path)).cloned().collect()
    };
    // 최상위 폴더: 라벨 칩을 골랐으면 숨기고, 최상위 칩을 골랐으면 그것만
    let roots: Vec<String> = match (&ws.root_filter, &ws.project_filter) {
        (Some(r), _) => s.data.roots.iter().filter(|x| ssm_core::norm_path(x) == ssm_core::norm_path(r)).cloned().collect(),
        (None, Some(_)) => vec![],
        (None, None) => s.data.roots.clone(),
    };
    let nodes = build_nodes(s, filtered, &pins, &roots, searching || ws.tag_filter.is_some());
    let load_error = s.data.load_error.clone();

    // 트리
    let mut tree = v_flex().gap_px();
    if let Some(e) = load_error {
        tree = tree.child(div().px_2().py_4().text_sm().text_color(pal.danger).child(format!("세션 로드 실패: {e}")));
    } else if total == 0 && nodes.is_empty() {
        tree = tree.child(note("세션이 없습니다", pal));
    } else if nodes.is_empty() {
        tree = tree.child(note("검색 결과 없음", pal));
    }
    let keys: Rc<Vec<String>> = Rc::new(nodes.iter().map(|n| n.key.clone()).collect());
    let is_collapsed = |key: &str, cx: &App| shared.read(cx).prefs.collapsed.contains(key) && !searching;
    for (i, node) in nodes.into_iter().enumerate() {
        let collapsed = is_collapsed(&node.key, cx);
        tree = tree.child(node_header(&node, None, i, keys.clone(), &shared, collapsed, pal, cx));
        if collapsed {
            continue;
        }
        // 최상위: 하위 프로젝트들 먼저, 그 폴더에서 바로 연 세션은 아래에. 왼쪽 안내선 안에 묶음
        let mut body = v_flex().gap_px();
        let child_keys: Rc<Vec<String>> = Rc::new(node.children.iter().map(|c| c.key.clone()).collect());
        for (j, c) in node.children.iter().enumerate() {
            let cc = is_collapsed(&c.key, cx);
            body = body.child(node_header(c, Some(node.key.clone()), j, child_keys.clone(), &shared, cc, pal, cx));
            if !cc {
                let mut inner = v_flex().gap_px();
                for x in &c.sessions {
                    inner = inner.child(session_row(ws, x, c.is_group, SESSION_PAD, cx));
                }
                if c.sessions.is_empty() && !c.is_group {
                    inner = inner.child(empty_pin_row(c, SESSION_PAD, pal, cx));
                }
                body = body.child(guide(inner, CHILD_GUIDE));
            }
        }
        for x in &node.sessions {
            body = body.child(session_row(ws, x, node.is_group, SESSION_PAD, cx));
        }
        if node.sessions.is_empty() && !node.is_group && node.children.is_empty() {
            body = body.child(empty_pin_row(&node, SESSION_PAD, pal, cx));
        }
        tree = tree.child(guide(body, TOP_GUIDE));
        tree = tree.child(div().h(px(4.0)));
    }

    let search = ws.search.clone();
    let filters_open = ws.filters_open;
    let (update_ver, downloading) = {
        let u = &shared.read(cx).update;
        (u.available.as_ref().map(|r| r.version.clone()).filter(|_| u.downloading.is_none()), u.downloading)
    };
    let right = shared.read(cx).prefs.sidebar_pos == crate::prefs::SidebarPos::Right;
    v_flex()
        .w(width)
        .h_full()
        .flex_none()
        .bg(pal.panel)
        .when(!right, |e| e.border_r_1())
        .when(right, |e| e.border_l_1())
        .border_color(pal.border)
        // 위: 검색 · 필터 · 숨기기
        .child(
            h_flex()
                .p_2()
                .gap_1()
                .child(div().flex_1().min_w_0().child(Input::new(&search).prefix(Icon::new(IconName::Search).small().text_color(pal.dim)).cleanable(true)))
                .child(icon_btn("filter", IconName::Funnel, "라벨 필터", if filters_open { pal.accent } else { pal.dim }, pal).on_click(cx.listener(|this, _, _, cx| {
                    this.filters_open = !this.filters_open;
                    cx.notify();
                })))
                .child(icon_btn("hide", if right { IconName::PanelRightClose } else { IconName::PanelLeftClose }, format!("사이드바 접기 ({})", crate::keymap::key_for(&shared.read(cx).prefs.keymap, "sidebar")), pal.dim, pal).on_click(cx.listener(|this, _, _, cx| {
                    this.shared.update(cx, |s, cx| {
                        s.prefs.sidebar_hidden = true;
                        cx.notify();
                    })
                }))),
        )
        .when(filters_open, |e| e.child(chips(ws, cx)))
        .child(div().id("tree").flex_1().overflow_y_scroll().px_1p5().child(tree))
        .child(usage_chips(&shared, cx))
        // 아래 한 줄: 폴더 열기 · (업데이트) · 개수·버전 · 설정 · 새로고침
        .child(
            h_flex()
                .px_2()
                .py_1p5()
                .gap_1()
                .border_t_1()
                .border_color(pal.border)
                .child(Button::new("open-folder").icon(Icon::new(IconName::FolderOpen)).label("폴더 열기").small().on_click(cx.listener(|this, _, window, cx| open_folder(this, window, cx))))
                .child(div().flex_1())
                .when_some(update_ver, |e, v| {
                    e.child(
                        div()
                            .id("update-btn")
                            .flex_none()
                            .px_1p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_xs()
                            .bg(pal.accent.opacity(0.15))
                            .text_color(pal.accent)
                            .hover(|st| st.bg(pal.accent.opacity(0.25)))
                            .child(format!("v{v} 업데이트"))
                            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("눌러서 설치").build(window, cx))
                            .on_click(cx.listener(|this, _, window, cx| this.ask_update(window, cx))),
                    )
                })
                .when_some(downloading, |e, p| e.child(div().flex_none().text_xs().text_color(pal.accent).child(format!("받는 중 {p}%"))))
                .child(
                    div()
                        .id("counts")
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(pal.dim)
                        .child(format!("{shown}/{total} · v{}", crate::shared::APP_VERSION))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("전체 {total}개 중 {shown}개 표시 · Tabsy v{}", crate::shared::APP_VERSION)).build(window, cx)),
                )
                .child(icon_btn("settings", IconName::Settings, "설정 (Ctrl+,)", pal.dim, pal).on_click(cx.listener(|this, _, window, cx| crate::settings::open(this.shared.clone(), window, cx))))
                .child(icon_btn("refresh", IconName::RefreshCw, "새로고침", pal.dim, pal).on_click(cx.listener(|this, _, _, cx| {
                    this.shared.update(cx, |s, cx| {
                        s.reload();
                        s.bg.kick_usage();
                        s.bg.kick_oauth();
                        cx.notify();
                    })
                }))),
        )
}

/// 메서드 사슬 중간에 함수를 끼우기
trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

/// 세션 줄 들여쓰기: 맨 위 단 프로젝트 안 / 최상위 폴더의 하위 프로젝트 안
/// 맨 위 단 안쪽 들여쓰기: 머리줄 이름 시작(여백 8 + 화살표 12 + 간격 6)에 맞춤
const TOP_GUIDE: f32 = 18.0;
/// 하위 프로젝트 안 들여쓰기 (바깥 단 안쪽 기준)
const CHILD_GUIDE: f32 = 18.0;
/// 세션 줄 왼쪽 여백
const SESSION_PAD: f32 = 8.0;

/// 한 단 들여 넣음. 구분선 없이 들여쓰기와 글자 굵기·밝기로만 계층을 보임
fn guide(rows: impl IntoElement, at: f32) -> impl IntoElement {
    div().ml(px(at)).child(rows)
}

/// 순서 메뉴: 위로·아래로 이동 (끌기 대신 쓸 수 있게) + 기본 순서로
fn order_items(menu: PopupMenu, ws: &WeakEntity<Workspace>, parent: &Option<String>, keys: &Rc<Vec<String>>, index: usize, has_order: bool) -> PopupMenu {
    let step = |label: &str, icon: IconName, to: Option<usize>| {
        let (ws, keys, parent) = (ws.clone(), keys.clone(), parent.clone());
        let from = keys.get(index).cloned().unwrap_or_default();
        PopupMenuItem::new(label.to_string()).icon(icon).disabled(to.is_none()).on_click(move |_, _, cx| {
            let Some(to) = to else { return };
            with_shared(&ws, cx, |s, cx| {
                move_project(s, &parent, &keys, &from, to);
                cx.notify();
            });
        })
    };
    let parent = parent.clone();
    let up = index.checked_sub(1);
    let down = Some(index + 1).filter(|i| *i < keys.len());
    let ws = ws.clone();
    menu.item(step("위로 이동", IconName::ArrowUp, up))
        .item(step("아래로 이동", IconName::ArrowDown, down))
        .when(has_order, |m| {
            m.item(PopupMenuItem::new("기본 순서로").icon(IconName::RotateCcw).on_click(move |_, _, cx| {
                with_shared(&ws, cx, |s, cx| {
                    order_of(s, &parent).clear();
                    cx.notify();
                });
            }))
        })
}

/// 세션이 없는 고정 프로젝트 아래: 누르면 새 세션
fn empty_pin_row(node: &Node, indent: f32, pal: Pal, cx: &mut Context<Workspace>) -> impl IntoElement {
    let (path, folder) = (node.path.clone(), node.folder.clone());
    h_flex()
        .id(SharedString::from(format!("pin-new-{}", node.key)))
        .h(px(24.0))
        .pl(px(indent))
        .pr_2()
        .gap_1p5()
        .rounded_md()
        .cursor_pointer()
        .text_xs()
        // 빈 프로젝트 자리 표시: 평소엔 아주 흐리게, 올리면 강조색
        .text_color(pal.dim.opacity(0.5))
        .hover(|s| s.bg(pal.raised).text_color(pal.accent))
        .child(Icon::new(IconName::Plus).xsmall())
        .child("새 세션")
        .on_click(cx.listener(move |this, _, window, cx| this.start_new(&path, &folder, None, None, false, window, cx)))
}

fn note(text: &str, pal: Pal) -> impl IntoElement {
    div().px_2().py_4().text_sm().text_color(pal.dim).child(text.to_string())
}

pub fn icon_btn(id: &'static str, icon: IconName, tip: impl Into<SharedString>, color: Hsla, pal: Pal) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    div()
        .id(id)
        .flex_none()
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .text_color(color)
        .hover(|s| s.bg(pal.raised).text_color(pal.fg))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(Icon::new(icon).small())
}

fn chip(id: SharedString, text: String, count: Option<usize>, active: bool, pal: Pal) -> Stateful<Div> {
    h_flex()
        .id(id)
        .px_2()
        .py_0p5()
        .gap_1()
        .rounded_full()
        .text_xs()
        .cursor_pointer()
        .bg(if active { pal.accent } else { pal.raised })
        .text_color(if active { gpui_kit::white() } else { pal.fg })
        .when(!active, |e| e.hover(|s| s.bg(pal.hover)))
        .child(text)
        .when_some(count, |e, c| e.child(div().opacity(0.7).child(c.to_string())))
}

fn chips(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let s = ws.shared.read(cx);
    let pal = s.pal;
    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    for l in s.data.project_labels.values().filter(|l| !l.is_empty()) {
        *groups.entry(l.clone()).or_default() += 1;
    }
    let mut groups: Vec<(String, usize)> = groups.into_iter().collect();
    groups.sort_by(|a, b| util::ko_cmp(&a.0, &b.0));
    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut none = 0;
    for x in s.data.sessions.iter().filter(|x| in_project(ws, s, x)) {
        if x.labels.is_empty() {
            none += 1;
        }
        for l in &x.labels {
            *tags.entry(l.clone()).or_default() += 1;
        }
    }
    let mut tags: Vec<(String, usize)> = tags.into_iter().collect();
    tags.sort_by(|a, b| util::ko_cmp(&a.0, &b.0));

    let mut roots = s.data.roots.clone();
    roots.sort_by(|a, b| util::ko_cmp(&util::last_segment(a), &util::last_segment(b)));

    let mut col = v_flex().px_3().pb_2().gap_1p5();
    if groups.is_empty() && roots.is_empty() && tags.is_empty() {
        return col.child(div().text_xs().text_color(pal.dim).child("라벨이 없습니다"));
    }
    if !groups.is_empty() || !roots.is_empty() {
        let mut row = h_flex().flex_wrap().gap_1();
        row = row.child(chip("pf-all".into(), "전체".into(), None, ws.project_filter.is_none() && ws.root_filter.is_none(), pal).on_click(cx.listener(|this, _, _, cx| {
            this.project_filter = None;
            this.root_filter = None;
            cx.notify();
        })));
        // 최상위 폴더 칩 (폴더 아이콘) 다음 프로젝트 라벨 칩
        for r in roots {
            let active = ws.root_filter.as_ref().is_some_and(|x| ssm_core::norm_path(x) == ssm_core::norm_path(&r));
            let r2 = r.clone();
            row = row.child(
                chip(format!("rf-{r}").into(), util::last_segment(&r), None, active, pal).child(Icon::new(IconName::Folder).xsmall()).flex_row_reverse().on_click(cx.listener(move |this, _, _, cx| {
                    this.root_filter = if active { None } else { Some(r2.clone()) };
                    this.project_filter = None;
                    this.tag_filter = None;
                    cx.notify();
                })),
            );
        }
        for (l, n) in groups {
            let active = ws.project_filter.as_ref() == Some(&l);
            let l2 = l.clone();
            row = row.child(chip(format!("pf-{l}").into(), l, (n >= 2).then_some(n), active, pal).on_click(cx.listener(move |this, _, _, cx| {
                this.project_filter = if active { None } else { Some(l2.clone()) };
                this.root_filter = None;
                this.tag_filter = None;
                cx.notify();
            })));
        }
        col = col.child(div().text_xs().text_color(pal.dim).child("프로젝트")).child(row);
    }
    let mut row = h_flex().flex_wrap().gap_1();
    row = row.child(chip("tf-all".into(), "전체".into(), None, ws.tag_filter.is_none(), pal).on_click(cx.listener(|this, _, _, cx| {
        this.tag_filter = None;
        cx.notify();
    })));
    for (t, n) in tags {
        let active = ws.tag_filter.as_ref() == Some(&t);
        let t2 = t.clone();
        row = row.child(chip(format!("tf-{t}").into(), t, Some(n), active, pal).on_click(cx.listener(move |this, _, _, cx| {
            this.tag_filter = if active { None } else { Some(t2.clone()) };
            cx.notify();
        })));
    }
    let active = ws.tag_filter.as_deref() == Some("");
    row = row.child(chip("tf-none".into(), "라벨 없음".into(), Some(none), active, pal).on_click(cx.listener(move |this, _, _, cx| {
        this.tag_filter = if active { None } else { Some(String::new()) };
        cx.notify();
    })));
    col.child(div().text_xs().text_color(pal.dim).child("세션 태그")).child(row)
}

/// 프로젝트 머리줄. `parent` = 최상위 폴더 안 하위 프로젝트면 그 최상위 키
#[allow(clippy::too_many_arguments)]
fn node_header(node: &Node, parent: Option<String>, index: usize, keys: Rc<Vec<String>>, shared: &Entity<Shared>, collapsed: bool, pal: Pal, cx: &mut Context<Workspace>) -> impl IntoElement {
    let key = node.key.clone();
    let drag = DraggedProject { key: node.key.clone(), parent: parent.clone(), index, name: node.name.clone(), pal };
    let has_order = {
        let p = &shared.read(cx).prefs;
        match &parent {
            None => !p.project_order.is_empty(),
            Some(r) => p.child_order.get(r).is_some_and(|o| !o.is_empty()),
        }
    };
    let menu_keys = keys.clone();
    let ws = cx.entity().downgrade();
    let (path, folder, label, is_group, is_root) = (node.path.clone(), node.folder.clone(), node.label.clone(), node.is_group, node.is_root);
    let is_child = parent.is_some();
    let members = node.members.clone();
    let pinned = node.pinned;
    let shown_children: Vec<String> = node.children.iter().map(|c| ssm_core::norm_path(&c.path)).collect();
    let (p_over, p_drop) = (parent.clone(), parent.clone());
    h_flex()
        .id(SharedString::from(format!("grp-{}", node.key)))
        // 맨 위 단은 종류와 상관없이 같은 크기·밝기. 최상위 폴더는 오른쪽 끝 폴더 아이콘으로만 구분
        // 하위 프로젝트는 들여쓰기 + 한 단계 낮은 밝기, 세션은 보통 굵기
        .h(px(28.0))
        .px_2()
        .gap_1p5()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(pal.raised))
        .child(Icon::new(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown }).xsmall().text_color(pal.dim))
        .map(|e| {
            let color = if is_group {
                pal.accent
            } else if is_child {
                pal.fg.opacity(0.86)
            } else {
                pal.fg
            };
            let name = div().min_w_0().truncate().text_sm().font_semibold().text_color(color).child(node.name.clone());
            // 폴더 이름은 툴팁으로. 묶음만 'N개 프로젝트' 를 흐리게
            e.child(name).when(is_group, |e| e.when_some(node.sub.clone(), |e, s| e.child(div().flex_none().text_xs().text_color(pal.dim).child(s))))
        })
        .child(div().flex_1())
        // 접혔을 때만 세션 수를 흐린 숫자로 (고정 여부는 메뉴에서 보임)
        // 최상위 폴더 표시는 숫자 앞에. 왼쪽 이름 줄과 오른쪽 숫자 줄은 다른 항목과 똑같이 맞춤
        // 펼치면 열린 폴더. 숫자 자리는 폭을 잡아 둬서 펼치고 접어도 아이콘이 움직이지 않음
        .when(is_root, |e| e.child(Icon::new(if collapsed { IconName::Folder } else { IconName::FolderOpen }).xsmall().text_color(pal.dim.opacity(0.8))))
        .when(is_root || (collapsed && node.total() > 0), |e| {
            e.child(h_flex().flex_none().min_w(px(12.0)).justify_end().text_xs().text_color(pal.dim.opacity(0.8)).when(collapsed && node.total() > 0, |e| e.child(node.total().to_string())))
        })
        .tooltip({
            let p = node.path.clone();
            move |window, cx| gpui_kit::component::tooltip::Tooltip::new(p.clone()).build(window, cx)
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            let k = key.clone();
            this.shared.update(cx, |s, cx| {
                if !s.prefs.collapsed.remove(&k) {
                    s.prefs.collapsed.insert(k);
                }
                cx.notify();
            });
        }))
        // 끌어서 순서 바꾸기: 위로 끌면 이 프로젝트 앞, 아래로 끌면 뒤에 놓임
        .on_drag(drag, |d: &DraggedProject, _, _, cx| cx.new(|_| d.clone()))
        .drag_over::<DraggedProject>(move |st, d, _, _| {
            if d.parent != p_over {
                st
            } else if d.index > index {
                st.rounded_none().border_t_2().border_color(pal.accent)
            } else if d.index < index {
                st.rounded_none().border_b_2().border_color(pal.accent)
            } else {
                st
            }
        })
        .on_drop(cx.listener(move |this, d: &DraggedProject, _, cx| {
            if d.index == index || d.parent != p_drop {
                return;
            }
            let (from, keys, parent) = (d.key.clone(), keys.clone(), p_drop.clone());
            this.shared.update(cx, |s, cx| {
                move_project(s, &parent, &keys, &from, index);
                cx.notify();
            });
        }))
        .context_menu(move |menu, window, cx| {
            let ws = ws.clone();
            if is_group {
                let label = label.clone().unwrap_or_default();
                let (w1, w2, w3, l1, l2, l3) = (ws.clone(), ws.clone(), ws.clone(), label.clone(), label.clone(), label.clone());
                let folders: Vec<String> = members.iter().map(|(f, _)| f.clone()).collect();
                let (f1, f2, f3) = (folders.clone(), folders.clone(), folders);
                // 새 세션: 묶음 안 프로젝트 고르기 + 다른 폴더(고르면 이 묶음에 넣고 시작)
                let new_in = {
                    let (ws, members, label) = (ws.clone(), members.clone(), label.clone());
                    move |m: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                        let mut m = m;
                        for (f, p) in &members {
                            let (ws, f, p) = (ws.clone(), f.clone(), p.clone());
                            m = m.item(PopupMenuItem::new(util::last_segment(&p)).icon(IconName::Folder).on_click(move |_, window, cx| {
                                let _ = ws.update(cx, |this, cx| this.start_new(&p, &f, None, None, false, window, cx));
                            }));
                        }
                        let (ws, label) = (ws.clone(), label.clone());
                        m.separator().item(PopupMenuItem::new("다른 폴더 선택… (이 묶음에 추가)").icon(IconName::FolderOpen).on_click(move |_, window, cx| {
                            let label = label.clone();
                            let _ = ws.update(cx, |this, cx| open_folder_into_group(this, label, window, cx));
                        }))
                    }
                };
                // 묶음에서 빼기: 그 프로젝트만 라벨 지움
                let remove = {
                    let (ws, members) = (ws.clone(), members.clone());
                    move |m: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                        let mut m = m;
                        for (f, p) in &members {
                            let (ws, f) = (ws.clone(), f.clone());
                            m = m.item(PopupMenuItem::new(util::last_segment(p)).on_click(move |_, _, cx| {
                                with_shared(&ws, cx, |s, cx| {
                                    let _ = s.paths.set_project_label(&f, "");
                                    s.reload();
                                    cx.notify();
                                });
                            }));
                        }
                        m
                    }
                };
                return menu
                    .submenu_with_icon(Some(Icon::new(IconName::Plus)), "새 세션 시작", window, cx, new_in)
                    .separator()
                    .item(PopupMenuItem::new("그룹 라벨 편집").icon(IconName::Pencil).on_click(move |_, window, cx| edit_group_label(&w1, &l1, &f1, window, cx)))
                    .submenu("묶음에서 빼기", window, cx, remove)
                    .item(PopupMenuItem::new("묶음 풀기").icon(IconName::Ungroup).on_click(move |_, window, cx| ungroup(&w3, &l3, &f3, window, cx)))
                    .separator()
                    .pipe(|m| order_items(m, &ws, &parent, &menu_keys, index, has_order))
                    .separator()
                    .item(PopupMenuItem::new("그룹 세션 전체 삭제").icon(IconName::Trash).on_click(move |_, window, cx| delete_group(&w2, &l2, &f2, window, cx)));
            }
            let new = |label: &str, model: Option<&'static str>, new_window: bool| {
                let (ws, path, folder) = (ws.clone(), path.clone(), folder.clone());
                PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                    let _ = ws.update(cx, |this, cx| this.start_new(&path, &folder, model, None, new_window, window, cx));
                })
            };
            let (wa, pa, fa) = (ws.clone(), path.clone(), folder.clone());
            let (wl, pl, fl) = (ws.clone(), path.clone(), folder.clone());
            let (wd, pd, fd) = (ws.clone(), path.clone(), folder.clone());
            let po = path.clone();
            let (wc, pc) = (ws.clone(), path.clone());
            let (wp, pp, fp) = (ws.clone(), path.clone(), folder.clone());
            let (wr, pr) = (ws.clone(), path.clone());
            menu.item(new("새 세션 시작", None, false).icon(IconName::Plus))
                .item(new("새 창에서 새 세션", None, true))
                .separator()
                .item(new("Sonnet으로 새 세션", Some("sonnet"), false))
                .item(new("Opus로 새 세션", Some("opus"), false))
                .separator()
                .item(PopupMenuItem::new("계정 선택해서 새 세션...").icon(IconName::User).on_click(move |_, window, cx| {
                    let Some(this) = wa.upgrade() else { return };
                    let accounts = this.read(cx).shared.read(cx).data.accounts.clone();
                    let (wa, pa, fa) = (wa.clone(), pa.clone(), fa.clone());
                    dialogs::pick_account(window, cx, accounts, move |acc, window, cx| {
                        let _ = wa.update(cx, |this, cx| {
                            let nw = this.new_window(cx);
                            this.start_new(&pa, &fa, None, Some(&acc), nw, window, cx)
                        });
                    });
                }))
                .separator()
                .when(!is_root, |m| {
                    m.item(PopupMenuItem::new("프로젝트 라벨 편집").icon(IconName::Tag).on_click(move |_, window, cx| edit_project_label(&wl, &fl, &pl, window, cx)))
                        .item(PopupMenuItem::new(if pinned { "고정 해제" } else { "프로젝트 고정" }).icon(if pinned { IconName::PinOff } else { IconName::Pin }).on_click(move |_, _, cx| {
                            with_shared(&wp, cx, |s, cx| {
                                if let Ok(l) = s.paths.set_project_pinned(&fp, &pp, !pinned) {
                                    s.data.pinned = l;
                                }
                                cx.notify();
                            });
                        }))
                })
                .pipe(|m| {
                    if is_root {
                        // 하위 폴더 추가: 바로 아래 폴더 중 아직 안 보이는 것 + 다른 폴더 고르기. 고르면 고정
                        let subs: Vec<String> = std::fs::read_dir(&pr)
                            .map(|rd| {
                                rd.flatten()
                                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                                    .map(|e| e.path().to_string_lossy().to_string())
                                    .filter(|p| !util::last_segment(p).starts_with('.') && !shown_children.contains(&ssm_core::norm_path(p)))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut subs = subs;
                        subs.sort_by(|a, b| util::ko_cmp(&util::last_segment(a), &util::last_segment(b)));
                        let (wa, root) = (wr.clone(), pr.clone());
                        let add = move |mut sm: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                            for p in &subs {
                                let (wa, p2) = (wa.clone(), p.clone());
                                sm = sm.item(PopupMenuItem::new(util::last_segment(p)).icon(IconName::Folder).on_click(move |_, _, cx| {
                                    with_shared(&wa, cx, |s, cx| {
                                        pin_folder(s, &p2);
                                        cx.notify();
                                    });
                                }));
                            }
                            let (wa, root) = (wa.clone(), root.clone());
                            sm.when(!subs.is_empty(), |m| m.separator()).item(PopupMenuItem::new("다른 폴더 선택…").icon(IconName::FolderOpen).on_click(move |_, _, cx| {
                                let Some(ws) = wa.upgrade() else { return };
                                let shared = ws.read(cx).shared.clone();
                                let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(format!("'{}' 안에 넣을 폴더 선택", util::last_segment(&root)).into()) });
                                cx.spawn(async move |cx| {
                                    let Ok(Ok(Some(paths))) = rx.await else { return };
                                    let Some(d) = paths.into_iter().next() else { return };
                                    shared.update(cx, |s, cx| {
                                        pin_folder(s, &d.to_string_lossy());
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }))
                        };
                        let wr2 = wr.clone();
                        return m.submenu_with_icon(Some(Icon::new(IconName::Plus)), "하위 폴더 추가", window, cx, add).item(PopupMenuItem::new("최상위 해제").icon(IconName::Folder).on_click(move |_, _, cx| {
                            with_shared(&wr2, cx, |s, cx| {
                                set_root(s, &pr, false);
                                cx.notify();
                            });
                        }));
                    }
                    // 이 폴더와 그 위 폴더들 중에서 고름 (드라이브 바로 아래까지, 이미 지정한 것은 뺌)
                    let roots = read_shared(&wr, cx, |s| s.data.roots.clone()).unwrap_or_default();
                    let picks: Vec<String> = ancestors(&pr).into_iter().filter(|a| !roots.iter().any(|r| ssm_core::norm_path(r) == ssm_core::norm_path(a))).collect();
                    if picks.is_empty() {
                        return m;
                    }
                    let wr = wr.clone();
                    m.submenu_with_icon(Some(Icon::new(IconName::Folder)), "최상위 폴더로 지정", window, cx, move |mut sm, _, _| {
                        for a in &picks {
                            let (wr, a2) = (wr.clone(), a.clone());
                            sm = sm.item(PopupMenuItem::new(a.clone()).on_click(move |_, _, cx| {
                                with_shared(&wr, cx, |s, cx| {
                                    set_root(s, &a2, true);
                                    cx.notify();
                                });
                            }));
                        }
                        sm
                    })
                })
                .separator()
                .pipe(|m| order_items(m, &ws, &parent, &menu_keys, index, has_order))
                .separator()
                .item(PopupMenuItem::new("폴더 열기").icon(IconName::FolderOpen).on_click(move |_, _, _| {
                    let _ = ssm_core::open_path_in_os(std::path::Path::new(&po));
                }))
                .item(PopupMenuItem::new("이 프로젝트 구성").icon(IconName::Settings).on_click(move |_, window, cx| {
                    let Some(this) = wc.upgrade() else { return };
                    let shared = this.read(cx).shared.clone();
                    crate::claude_config_view::open_for_project(shared, std::path::PathBuf::from(&pc), window, cx);
                }))
                .when(!is_root, |m| m.separator().item(PopupMenuItem::new("프로젝트 세션 전체 삭제").icon(IconName::Trash).on_click(move |_, window, cx| delete_project(&wd, &fd, &pd, window, cx))))
        })
}

/// `D:\a\b\c` → [`D:\a\b\c`, `D:\a\b`, `D:\a`] (드라이브 루트는 뺌)
fn ancestors(path: &str) -> Vec<String> {
    let segs: Vec<&str> = path.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
    (2..=segs.len()).rev().map(|n| segs[..n].join("\\")).collect()
}

/// 세션 없이 폴더를 고정해 사이드바에 띄움
fn pin_folder(s: &mut Shared, path: &str) {
    let path = path.trim_end_matches(['\\', '/']);
    let folder = ssm_core::sessions::encode_path_to_folder(path);
    if let Ok(l) = s.paths.set_project_pinned(&folder, path, true) {
        s.data.pinned = l;
    }
}

/// 최상위 폴더 지정·해제 (설정 화면에서도 씀)
pub fn set_root(s: &mut Shared, path: &str, on: bool) {
    if let Ok(l) = s.paths.set_project_root(path, on) {
        s.data.roots = l;
    }
    if !on {
        let k = root_key(path);
        s.prefs.child_order.remove(&k);
        s.prefs.project_order.retain(|x| *x != k);
    }
}

fn session_row(ws: &Workspace, x: &SessionInfo, path_hint: bool, indent: f32, cx: &mut Context<Workspace>) -> AnyElement {
    let s = ws.shared.read(cx);
    if x.message_count == 0 && x.first_prompt.is_empty() && s.session(&x.session_id).is_none() {
        return pending_row(ws, x, path_hint, indent, cx).into_any_element();
    }
    let pal = s.pal;
    let fav = s.data.favorites.contains(&x.session_id);
    let title = util::session_title(x);
    let is_open = s.open_session_ids().contains(&x.session_id);
    let is_active = s.active_session.as_deref() == Some(x.session_id.as_str());
    // 손이 필요한 상태만 점으로: 권한 대기 = 노랑, 작업 중 = 강조색. 완료·대기는 점 없음
    let state_color = s.session_state(&x.session_id).filter(|_| s.prefs.notify_dots).and_then(|st| match st {
        crate::shared::HookState::Permission => Some(pal.warn),
        crate::shared::HookState::Working | crate::shared::HookState::Background => Some(pal.accent),
        _ => None,
    });
    let name_kind = if !x.custom_title.is_empty() {
        "\n직접 붙인 이름"
    } else if !x.ai_title.is_empty() {
        "\n자동 제목 (Claude가 붙임)"
    } else {
        ""
    };
    let acc = s.account(&s.session_account(x)).filter(|a| !a.is_default()).cloned();
    let sid = x.session_id.clone();
    let folder = x.project_folder.clone();
    let project_path = x.project_path.clone();
    let new_window = ws.new_window(cx);

    // 시간은 제목 오른쪽에 흐리게 (옛 앱과 같음), 아래 줄은 폴더·계정·라벨·브랜치가 있을 때만
    let when = util::time_ago(&x.modified);
    let has_meta = path_hint || acc.is_some() || !x.labels.is_empty() || !x.git_branch.is_empty();
    let mut meta = h_flex().gap_2().text_xs().text_color(pal.dim).overflow_hidden();
    if path_hint {
        meta = meta.child(h_flex().gap_0p5().child(Icon::new(IconName::Folder).xsmall()).child(util::last_segment(&x.project_path)));
    }
    if let Some(a) = &acc {
        meta = meta.child(div().px_1p5().rounded_sm().bg(pal.accent.opacity(0.15)).text_color(pal.accent).child(crate::acct_label(a)));
    }
    for l in x.labels.iter().take(3) {
        meta = meta.child(div().px_1p5().rounded_sm().bg(pal.hover).text_color(pal.fg).child(l.clone()));
    }
    if !x.git_branch.is_empty() {
        meta = meta.child(h_flex().gap_0p5().child(Icon::new(IconName::GitBranch).xsmall()).child(x.git_branch.clone()));
    }
    let tip = match &acc {
        Some(a) => format!("{}\n계정: {} {}{name_kind}", x.project_path, crate::acct_label(a), [a.email.as_deref(), a.subscription.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
        None => format!("{}{name_kind}", x.project_path),
    };
    let tip = if is_open { format!("{tip}\n터미널에서 열려 있음") } else { tip };
    let acc_label = acc.as_ref().map(crate::acct_label).unwrap_or_else(|| "default".into());
    let s2 = sid.clone();
    let wsw = cx.entity().downgrade();
    v_flex()
        .id(SharedString::from(format!("s-{sid}")))
        .pl(px(indent))
        .pr_2()
        .py(px(5.0))
        .gap_0p5()
        .rounded_md()
        .cursor_pointer()
        .when(is_active, |e| e.bg(pal.raised))
        .hover(|st| st.bg(pal.raised))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(
            h_flex()
                .gap_1()
                .when_some(state_color, |e, c| e.child(div().flex_none().size(px(6.0)).mr_0p5().rounded_full().bg(c)))
                // 떠 있는 세션: 터미널 아이콘 (상태 점이 있으면 점이 대신)
                .when(is_open && state_color.is_none(), |e| e.child(Icon::new(IconName::SquareTerminal).xsmall().text_color(pal.accent)))
                .when(fav, |e| e.child(Icon::new(IconName::Star).xsmall().text_color(pal.star)))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(pal.fg.opacity(0.84)).child(title))
                .child(div().flex_none().text_xs().text_color(pal.dim.opacity(0.7)).child(when)),
        )
        .when(has_meta, |e| e.child(meta))
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            if ev.click_count() >= 2 {
                this.resume(&s2, None, None, new_window, window, cx);
            }
        }))
        .context_menu(move |menu, window, cx| {
            let ws = wsw.clone();
            let modes = {
                let (ws, sid) = (ws.clone(), sid.clone());
                move |m: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                    let mut m = m;
                    for (val, name, _) in crate::shared::PERMISSION_MODES.iter().skip(1) {
                        let (ws, sid) = (ws.clone(), sid.clone());
                        m = m.item(PopupMenuItem::new(*name).on_click(move |_, window, cx| {
                            let _ = ws.update(cx, |this, cx| this.resume_with_mode(&sid, val, window, cx));
                        }));
                    }
                    m
                }
            };
            let resume = |label: String, model: Option<&'static str>, nw: bool| {
                let (ws, sid) = (ws.clone(), sid.clone());
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = ws.update(cx, |this, cx| this.resume(&sid, model, None, nw, window, cx));
                })
            };
            let with = |label: &str, f: fn(&gpui_kit::WeakEntity<Workspace>, &str, &str, &mut Window, &mut App)| {
                let (ws, sid, folder) = (ws.clone(), sid.clone(), folder.clone());
                PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| f(&ws, &sid, &folder, window, cx))
            };
            menu.item(resume(format!("재개 ({acc_label})"), None, false).icon(IconName::Play))
                .item(resume("새 창에서 재개".into(), None, true))
                .separator()
                .item(resume("Sonnet으로 재개".into(), Some("sonnet"), false))
                .item(resume("Opus로 재개".into(), Some("opus"), false))
                .submenu("권한 모드로 재개", window, cx, modes)
                .item({
                    let (ws, sid) = (ws.clone(), sid.clone());
                    PopupMenuItem::new("갈래치기 (복사본으로 재개)").on_click(move |_, window, cx| {
                        let _ = ws.update(cx, |this, cx| this.fork_session(&sid, window, cx));
                    })
                })
                .separator()
                .item(with("다른 계정으로 재개...", resume_other_account).icon(IconName::User))
                .item(with("이 세션의 계정 고정...", pin_account))
                .separator()
                .item(with(if fav { "즐겨찾기 해제" } else { "즐겨찾기 추가" }, toggle_favorite).icon(IconName::Star))
                .separator()
                .item(with("제목 편집", edit_title).icon(IconName::Pencil))
                .item(with("라벨 편집", edit_labels).icon(IconName::Tag))
                .item(with("세션 ID 복사", |_, sid, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(sid.to_string()))).icon(IconName::Copy))
                .item({
                    let (ws, pp) = (ws.clone(), project_path.clone());
                    PopupMenuItem::new("이 프로젝트 구성").icon(IconName::Settings).on_click(move |_, window, cx| {
                        let Some(this) = ws.upgrade() else { return };
                        let shared = this.read(cx).shared.clone();
                        crate::claude_config_view::open_for_project(shared, std::path::PathBuf::from(&pp), window, cx);
                    })
                })
                .separator()
                .item(with("삭제", delete_session).icon(IconName::Trash))
        })
        .into_any_element()
}

/// 대화 전 세션 임시 행 (옛 앱 v1.2.7): 디스크엔 아무것도 안 씀
fn pending_row(ws: &Workspace, x: &SessionInfo, path_hint: bool, indent: f32, cx: &mut Context<Workspace>) -> impl IntoElement {
    let s = ws.shared.read(cx);
    let pal = s.pal;
    let is_active = s.active_session.as_deref() == Some(x.session_id.as_str());
    let sid = x.session_id.clone();
    let (s2, s3) = (sid.clone(), sid.clone());
    let wsw = cx.entity().downgrade();
    let when = util::time_ago(&x.modified);
    let mut meta = h_flex().gap_2().text_xs().text_color(pal.dim);
    if path_hint {
        meta = meta.child(h_flex().gap_0p5().child(Icon::new(IconName::Folder).xsmall()).child(util::last_segment(&x.project_path)));
    }
    v_flex()
        .id(SharedString::from(format!("p-{sid}")))
        .pl(px(indent))
        .pr_2()
        .py(px(5.0))
        .gap_0p5()
        .rounded_md()
        .cursor_pointer()
        .when(is_active, |e| e.bg(pal.raised))
        .hover(|st| st.bg(pal.raised))
        .child(
            h_flex()
                .gap_1()
                .child(Icon::new(IconName::SquareTerminal).xsmall().text_color(pal.accent))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(pal.dim).child("새 세션 (대화 전)"))
                .child(div().flex_none().text_xs().text_color(pal.dim.opacity(0.7)).child(when)),
        )
        .when(path_hint, |e| e.child(meta))
        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            if ev.click_count() >= 2 {
                let sid = s2.clone();
                this.shared.update(cx, |s, cx| {
                    s.push_cmd(crate::shared::WsCmd::FocusSession(sid));
                    cx.notify();
                });
            }
        }))
        .context_menu(move |menu, _, _| {
            let (w1, w2, w3) = (wsw.clone(), wsw.clone(), wsw.clone());
            let (a, b, c) = (s3.clone(), s3.clone(), s3.clone());
            menu.item(PopupMenuItem::new("탭으로 이동").icon(IconName::SquareTerminal).on_click(move |_, _, cx| {
                with_shared(&w1, cx, |s, cx| {
                    s.push_cmd(crate::shared::WsCmd::FocusSession(a.clone()));
                    cx.notify();
                });
            }))
            .item(PopupMenuItem::new("제목 편집").icon(IconName::Pencil).on_click(move |_, window, cx| edit_title(&w2, &b, "", window, cx)))
            .separator()
            .item(PopupMenuItem::new("탭 닫기").icon(IconName::X).on_click(move |_, _, cx| {
                with_shared(&w3, cx, |s, cx| {
                    s.push_cmd(crate::shared::WsCmd::CloseSessions(vec![c.clone()]));
                    cx.notify();
                });
            }))
        })
}

fn usage_chips(shared: &Entity<Shared>, cx: &App) -> impl IntoElement {
    let s = shared.read(cx);
    let pal = s.pal;
    let mut col = v_flex().px_3().pb_1().gap_1();
    for a in &s.usage.per_account {
        let name = s.account(&a.account_name).map(crate::acct_label).unwrap_or_else(|| a.account_name.clone());
        let row = h_flex().gap_2().text_xs().child(div().w(px(70.0)).truncate().text_color(pal.fg).child(name));
        let row = match &a.usage {
            Some(u) => row.child(mini_bar("5h", u.five_hour.utilization, pal)).child(mini_bar("주간", u.seven_day.utilization, pal)),
            None => {
                let full = a.error.clone().unwrap_or_default();
                let short = if !a.logged_in { "로그인 안 됨".to_string() } else if full.is_empty() { "불러오는 중".to_string() } else { util::short_usage_error(&full) };
                row.child(
                    div()
                        .id(SharedString::from(format!("uerr-{}", a.account_name)))
                        .text_color(pal.dim)
                        .truncate()
                        .child(short)
                        .when(!full.is_empty(), |e| e.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))),
                )
            }
        };
        col = col.child(row);
    }
    col
}

fn mini_bar(label: &str, pct: f64, pal: Pal) -> impl IntoElement {
    h_flex()
        .gap_1()
        .child(div().text_color(pal.dim).child(label.to_string()))
        .child(div().w(px(36.0)).h(px(5.0)).rounded_full().bg(pal.hover).child(div().h_full().rounded_full().bg(pal.pct(pct)).w(relative((pct / 100.0).clamp(0.0, 1.0) as f32))))
        .child(div().text_color(pal.fg).child(format!("{pct:.0}%")))
}

// ───────── 동작 (메뉴에서 부름) ─────────

fn with_shared<R>(ws: &WeakEntity<Workspace>, cx: &mut App, f: impl FnOnce(&mut Shared, &mut Context<Shared>) -> R) -> Option<R> {
    let ws = ws.upgrade()?;
    let shared = ws.read(cx).shared.clone();
    Some(shared.update(cx, f))
}

fn read_shared<R>(ws: &WeakEntity<Workspace>, cx: &App, f: impl FnOnce(&Shared) -> R) -> Option<R> {
    let ws = ws.upgrade()?;
    Some(f(ws.read(cx).shared.read(cx)))
}

fn resume_other_account(ws: &WeakEntity<Workspace>, sid: &str, _folder: &str, window: &mut Window, cx: &mut App) {
    let Some(accounts) = read_shared(ws, cx, |s| s.data.accounts.clone()) else { return };
    let (ws, sid) = (ws.clone(), sid.to_string());
    dialogs::pick_account(window, cx, accounts, move |acc, window, cx| {
        let _ = ws.update(cx, |this, cx| {
            let nw = this.new_window(cx);
            this.resume(&sid, None, Some(&acc), nw, window, cx)
        });
    });
}

fn pin_account(ws: &WeakEntity<Workspace>, sid: &str, _folder: &str, window: &mut Window, cx: &mut App) {
    let Some((cur, accounts)) = read_shared(ws, cx, |s| (s.data.session_map.get(sid).and_then(|n| s.account(n)).map(crate::acct_label).unwrap_or_else(|| "없음".into()), s.data.accounts.clone())) else { return };
    let (w1, w2, s1, s2) = (ws.clone(), ws.clone(), sid.to_string(), sid.to_string());
    dialogs::confirm_or_cancel(
        window,
        cx,
        "계정 고정",
        &format!("이 세션을 특정 계정으로 고정합니다.\n현재 고정: {cur}\n\n계정 선택 = 고정할 계정 고르기, 취소 = 고정 해제"),
        "계정 선택",
        false,
        move |window, cx| {
            let (w1, s1) = (w1.clone(), s1.clone());
            dialogs::pick_account(window, cx, accounts.clone(), move |acc, _, cx| {
                with_shared(&w1, cx, |s, cx| {
                    if let Ok(m) = s.paths.set_session_account_mapping(&s1, Some(acc)) {
                        s.data.session_map = m;
                    }
                    cx.notify();
                });
            });
        },
        move |_, cx| {
            with_shared(&w2, cx, |s, cx| {
                if let Ok(m) = s.paths.set_session_account_mapping(&s2, None) {
                    s.data.session_map = m;
                }
                cx.notify();
            });
        },
    );
}

fn toggle_favorite(ws: &WeakEntity<Workspace>, sid: &str, _folder: &str, _window: &mut Window, cx: &mut App) {
    with_shared(ws, cx, |s, cx| {
        let fav = !s.data.favorites.contains(sid);
        if let Ok(l) = s.paths.set_session_favorite(sid, fav) {
            s.data.favorites = l.into_iter().collect();
        }
        cx.notify();
    });
}

fn edit_title(ws: &WeakEntity<Workspace>, sid: &str, _folder: &str, window: &mut Window, cx: &mut App) {
    let Some(cur) = read_shared(ws, cx, |s| s.session(sid).map(|x| x.custom_title.clone()).unwrap_or_default()) else { return };
    let (ws, sid) = (ws.clone(), sid.to_string());
    dialogs::prompt(window, cx, "제목 편집", "비우면 삭제됩니다.", &cur, move |t, _, cx| {
        with_shared(&ws, cx, |s, cx| {
            let _ = s.paths.set_session_title(&sid, t.trim());
            s.reload();
            cx.notify();
        });
    });
}

fn edit_labels(ws: &WeakEntity<Workspace>, sid: &str, _folder: &str, window: &mut Window, cx: &mut App) {
    let Some(cur) = read_shared(ws, cx, |s| s.session(sid).map(|x| x.labels.join(", ")).unwrap_or_default()) else { return };
    let (ws, sid) = (ws.clone(), sid.to_string());
    dialogs::prompt(window, cx, "라벨 편집", "쉼표로 구분, 비우면 삭제됩니다.", &cur, move |t, _, cx| {
        let labels: Vec<String> = t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        with_shared(&ws, cx, |s, cx| {
            let _ = s.paths.set_labels(&sid, labels.clone());
            s.reload();
            cx.notify();
        });
    });
}

fn delete_session(ws: &WeakEntity<Workspace>, sid: &str, folder: &str, window: &mut Window, cx: &mut App) {
    let Some((desc, acc)) = read_shared(ws, cx, |s| {
        let x = s.session(sid);
        (x.map(|x| util::take_chars(&util::session_title(x), 40)).unwrap_or_else(|| sid.to_string()), x.map(|x| x.account_name.clone()).filter(|a| !a.is_empty()))
    }) else {
        return;
    };
    let Some(shared) = ws.upgrade().map(|w| w.read(cx).shared.clone()) else { return };
    let open = shared.read(cx).open_session_ids().contains(sid);
    let (sid, folder) = (sid.to_string(), folder.to_string());
    let msg = format!("\"{desc}\" 세션을 삭제할까요?{}", if open { "\n열려 있는 탭도 함께 닫힙니다." } else { "" });
    dialogs::confirm(window, cx, "세션 삭제", &msg, "삭제", true, move |_, cx| {
        let (sid2, folder, acc) = (sid.clone(), folder.clone(), acc.clone());
        crate::workspace::after_closing_sessions(&shared, vec![sid.clone()], cx, move |s| {
            let _ = s.paths.delete_session(&sid2, &folder, acc.as_deref());
        });
    });
}

fn edit_project_label(ws: &WeakEntity<Workspace>, folder: &str, path: &str, window: &mut Window, cx: &mut App) {
    let Some(cur) = read_shared(ws, cx, |s| s.project_label(folder).cloned().unwrap_or_default()) else { return };
    let (ws, folder) = (ws.clone(), folder.to_string());
    dialogs::prompt(window, cx, "프로젝트 라벨", &format!("{path}\n비우면 삭제됩니다."), &cur, move |t, _, cx| {
        with_shared(&ws, cx, |s, cx| {
            let _ = s.paths.set_project_label(&folder, t.trim());
            s.reload();
            cx.notify();
        });
    });
}

fn edit_group_label(ws: &WeakEntity<Workspace>, label: &str, folders: &[String], window: &mut Window, cx: &mut App) {
    let (ws, folders) = (ws.clone(), folders.to_vec());
    dialogs::prompt(window, cx, "그룹 라벨", &format!("{}개 프로젝트에 같이 적용됩니다. 비우면 모두 삭제.", folders.len()), label, move |t, _, cx| {
        with_shared(&ws, cx, |s, cx| {
            for f in &folders {
                let _ = s.paths.set_project_label(f, t.trim());
            }
            s.reload();
            cx.notify();
        });
    });
}

/// 묶음 풀기: 이 라벨이 붙은 프로젝트 전부에서 라벨을 지움 (세션은 그대로)
fn ungroup(ws: &WeakEntity<Workspace>, label: &str, folders: &[String], window: &mut Window, cx: &mut App) {
    let (ws, folders) = (ws.clone(), folders.to_vec());
    dialogs::confirm(window, cx, "묶음 풀기", &format!("\"{label}\" 묶음을 풀까요?\n프로젝트는 따로따로 보이고, 세션은 지워지지 않습니다."), "풀기", false, move |_, cx| {
        with_shared(&ws, cx, |s, cx| {
            for f in &folders {
                let _ = s.paths.set_project_label(f, "");
            }
            s.reload();
            cx.notify();
        });
    });
}

/// 폴더를 골라 이 묶음에 넣고 새 세션 시작
fn open_folder_into_group(ws: &mut Workspace, label: String, window: &mut Window, cx: &mut Context<Workspace>) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(format!("'{label}' 묶음에 넣을 폴더 선택").into()) });
    let nw = ws.new_window(cx);
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = rx.await else { return };
        let Some(dir) = paths.into_iter().next() else { return };
        let path = dir.to_string_lossy().to_string();
        let folder = ssm_core::sessions::encode_path_to_folder(&path);
        let _ = this.update_in(cx, |this, window, cx| {
            this.shared.update(cx, |s, cx| {
                let _ = s.paths.set_project_label(&folder, &label);
                s.reload();
                cx.notify();
            });
            this.start_new(&path, &folder, None, None, nw, window, cx);
        });
    })
    .detach();
}

fn delete_group(ws: &WeakEntity<Workspace>, label: &str, folders: &[String], window: &mut Window, cx: &mut App) {
    let folders = folders.to_vec();
    let Some(n) = read_shared(ws, cx, |s| s.data.sessions.iter().filter(|x| folders.contains(&x.project_folder)).count()) else { return };
    let Some(shared) = ws.upgrade().map(|w| w.read(cx).shared.clone()) else { return };
    let ids: Vec<String> = shared.read(cx).data.sessions.iter().filter(|x| folders.contains(&x.project_folder)).map(|x| x.session_id.clone()).collect();
    let open = shared.read(cx).open_session_ids();
    let tail = if ids.iter().any(|i| open.contains(i)) { "\n열려 있는 탭도 함께 닫힙니다." } else { "" };
    dialogs::confirm(window, cx, "그룹 세션 전체 삭제", &format!("\"{label}\" 그룹의 세션 {n}개를 모두 삭제할까요?\n(되돌릴 수 없습니다){tail}"), "삭제", true, move |_, cx| {
        let folders = folders.clone();
        crate::workspace::after_closing_sessions(&shared, ids.clone(), cx, move |s| {
            for f in &folders {
                let _ = s.paths.delete_project_sessions(f, None);
            }
        });
    });
}

fn delete_project(ws: &WeakEntity<Workspace>, folder: &str, path: &str, window: &mut Window, cx: &mut App) {
    let Some(n) = read_shared(ws, cx, |s| s.data.sessions.iter().filter(|x| x.project_folder == folder).count()) else { return };
    let Some(shared) = ws.upgrade().map(|w| w.read(cx).shared.clone()) else { return };
    let folder = folder.to_string();
    let ids: Vec<String> = shared.read(cx).data.sessions.iter().filter(|x| x.project_folder == folder).map(|x| x.session_id.clone()).collect();
    let open = shared.read(cx).open_session_ids();
    let tail = if ids.iter().any(|i| open.contains(i)) { "\n열려 있는 탭도 함께 닫힙니다." } else { "" };
    dialogs::confirm(window, cx, "프로젝트 세션 전체 삭제", &format!("{path}\n\n이 프로젝트의 세션 {n}개를 모두 삭제할까요?\n(되돌릴 수 없습니다){tail}"), "삭제", true, move |_, cx| {
        let folder = folder.clone();
        crate::workspace::after_closing_sessions(&shared, ids.clone(), cx, move |s| {
            let _ = s.paths.delete_project_sessions(&folder, None);
        });
    });
}

/// 폴더를 골라 새 Claude 세션
pub fn open_folder(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Claude를 열 폴더 선택".into()) });
    let nw = ws.new_window(cx);
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = rx.await else { return };
        let Some(dir) = paths.into_iter().next() else { return };
        let path = dir.to_string_lossy().to_string();
        let _ = this.update_in(cx, |this, window, cx| {
            let (spec, _) = {
                let s = this.shared.read(cx);
                (s.claude_spec(None, &path, None, None), ())
            };
            let name = util::last_segment(&path);
            this.open(spec, if name.is_empty() { "Claude".into() } else { name }, nw, window, cx);
        });
    })
    .detach();
}

// ───────── 다른 세션 고르기 (분할용) ─────────

pub fn session_picker(shared: Entity<Shared>, window: &mut Window, cx: &mut App, on_pick: impl Fn(String, &mut Window, &mut App) + 'static) {
    let on_pick: Rc<dyn Fn(String, &mut Window, &mut App)> = Rc::new(on_pick);
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("검색"));
    input.update(cx, |s, cx| s.focus(window, cx));
    window
        .subscribe(&input, cx, |_, ev: &InputEvent, window, _| {
            if let InputEvent::Change = ev {
                window.refresh();
            }
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, cx| {
        let q = input.read(cx).value().to_lowercase();
        let s = shared.read(cx);
        let pal = s.pal;
        let mut list = v_flex().gap_0p5();
        for x in s.data.sessions.iter().filter(|x| matches(s, x, &q)).take(200) {
            let sid = x.session_id.clone();
            let on_pick = on_pick.clone();
            list = list.child(
                v_flex()
                    .id(SharedString::from(format!("pick-{sid}")))
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|st| st.bg(pal.raised))
                    .child(div().text_sm().truncate().child(util::take_chars(&util::session_title(x), 70)))
                    .child(div().text_xs().text_color(pal.dim).child(format!("{} · {}", util::last_segment(&x.project_path), util::time_ago(&x.modified))))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        on_pick(sid.clone(), window, cx);
                    }),
            );
        }
        dialog
            .w(px(560.0))
            .centered()
            .entrance(DialogEntrance::FadeSlide)
            .title("분할할 세션 선택")
            .child(v_flex().gap_2().child(Input::new(&input)).child(div().id("pick-list").max_h(px(420.0)).overflow_y_scroll().child(list)))
            .footer(DialogFooter::new().child(Button::new("cancel").label("취소").on_click(|_, window, cx| window.close_dialog(cx))))
    });
}
