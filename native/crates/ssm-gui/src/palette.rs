//! 커맨드 팔레트 (Ctrl+Shift+P): 세션 찾아 열기 + 앱 명령. Ctrl+K 는 Claude Code 입력의 '줄 끝까지 지우기'라 쓰지 않음.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::shared::Shared;
use crate::util;
use crate::workspace::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cmd {
    OpenFolder,
    ReopenClosed,
    Settings,
    ToggleStatus,
    ToggleSidebar,
    CheckUpdate,
    Reload,
}

#[derive(Clone)]
enum Kind {
    Session(String),
    Cmd(Cmd),
}

#[derive(Clone)]
struct Item {
    title: String,
    sub: String,
    kind: Kind,
}

pub struct PaletteView {
    input: Entity<InputState>,
    sel: usize,
    ws: WeakEntity<Workspace>,
    shared: Entity<Shared>,
    _sub: Subscription,
}

const COMMANDS: &[(Cmd, &str, &str)] = &[
    (Cmd::OpenFolder, "새 세션: 폴더 열기…", "폴더를 골라 Claude 시작"),
    (Cmd::ReopenClosed, "닫은 탭 다시 열기", "Ctrl+Shift+T"),
    (Cmd::Settings, "설정 열기", "Ctrl+,"),
    (Cmd::ToggleStatus, "상태 바 켜기/끄기", "Ctrl+Shift+B"),
    (Cmd::ToggleSidebar, "사이드바 접기/펴기", ""),
    (Cmd::CheckUpdate, "업데이트 확인", ""),
    (Cmd::Reload, "세션 목록 새로고침", ""),
];

impl PaletteView {
    fn items(&self, cx: &App) -> Vec<Item> {
        let q = self.input.read(cx).value().trim().to_lowercase();
        let has = |t: &str| q.is_empty() || t.to_lowercase().contains(&q);
        let mut out: Vec<Item> = COMMANDS
            .iter()
            .filter(|(_, t, _)| has(t))
            .map(|(c, t, s)| {
                // 바꿀 수 있는 단축키는 지금 걸린 키로
                let key = match c {
                    Cmd::ReopenClosed => Some("reopen"),
                    Cmd::Settings => Some("settings"),
                    Cmd::ToggleStatus => Some("statusbar"),
                    Cmd::ToggleSidebar => Some("sidebar"),
                    _ => None,
                };
                let sub = key.map(|k| crate::keymap::key_for(&self.shared.read(cx).prefs.keymap, k)).unwrap_or_else(|| s.to_string());
                Item { title: t.to_string(), sub, kind: Kind::Cmd(*c) }
            })
            .collect();
        let s = self.shared.read(cx);
        let show_oneshot = s.cfg.show_oneshot();
        let sessions = s
            .data
            .sessions
            .iter()
            .filter(|x| show_oneshot || !x.is_oneshot)
            .filter(|x| {
                let title = util::session_title(x);
                has(&title) || has(&x.project_path) || x.labels.iter().any(|l| has(l)) || s.project_label(&x.project_folder).is_some_and(|l| has(l))
            })
            .take(60)
            .map(|x| {
                let project = s.project_label(&x.project_folder).cloned().unwrap_or_else(|| util::last_segment(&x.project_path));
                Item { title: util::take_chars(&util::session_title(x), 70), sub: format!("{project} · {}", util::time_ago(&x.modified)), kind: Kind::Session(x.session_id.clone()) }
            });
        // 검색어가 있으면 세션 먼저, 없으면 명령 먼저
        if q.is_empty() {
            out.extend(sessions);
        } else {
            let mut v: Vec<Item> = sessions.collect();
            v.extend(out);
            out = v;
        }
        out
    }

    fn run(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        let ws = self.ws.clone();
        let _ = ws.update(cx, |w, cx| match item.kind {
            Kind::Session(sid) => {
                let nw = w.new_window(cx);
                w.resume(&sid, None, None, nw, window, cx);
            }
            Kind::Cmd(Cmd::OpenFolder) => crate::sidebar::open_folder(w, window, cx),
            Kind::Cmd(Cmd::ReopenClosed) => w.reopen_closed(window, cx),
            Kind::Cmd(Cmd::Settings) => crate::settings::open(w.shared.clone(), window, cx),
            Kind::Cmd(Cmd::ToggleStatus) => w.shared.update(cx, |s, cx| {
                s.prefs.statusbar_visible = !s.prefs.statusbar_visible;
                cx.notify();
            }),
            Kind::Cmd(Cmd::ToggleSidebar) => w.shared.update(cx, |s, cx| {
                s.prefs.sidebar_hidden = !s.prefs.sidebar_hidden;
                cx.notify();
            }),
            Kind::Cmd(Cmd::CheckUpdate) => w.shared.update(cx, |s, cx| {
                s.update.checking = true;
                s.update.message = None;
                s.bg.check_update(crate::bg::UpdateKind::Manual);
                cx.notify();
            }),
            Kind::Cmd(Cmd::Reload) => w.shared.update(cx, |s, cx| {
                s.reload();
                cx.notify();
            }),
        });
    }
}

impl Render for PaletteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.items(cx);
        if self.sel >= items.len() {
            self.sel = items.len().saturating_sub(1);
        }
        let t = cx.theme();
        let (fg, dim, hl) = (t.foreground, t.muted_foreground, t.accent);
        let mut list = v_flex().id("palette-list").max_h(px(420.0)).overflow_y_scroll().gap_px();
        if items.is_empty() {
            list = list.child(div().px_3().py_4().text_sm().text_color(dim).child("결과 없음"));
        }
        for (i, it) in items.iter().enumerate() {
            let icon = match it.kind {
                Kind::Session(_) => IconName::SquareTerminal,
                Kind::Cmd(_) => IconName::ChevronRight,
            };
            let item = it.clone();
            list = list.child(
                h_flex()
                    .id(("pal", i))
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == self.sel, |e| e.bg(hl))
                    .hover(move |s| s.bg(hl))
                    .child(Icon::new(icon).small().text_color(dim))
                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(it.title.clone()))
                    .child(div().flex_none().text_xs().text_color(dim).child(it.sub.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(item.clone(), window, cx))),
            );
        }
        let n = items.len();
        v_flex()
            .gap_2()
            // ↑↓ 고르기, Enter 실행 (입력칸보다 먼저 받음)
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| match ev.keystroke.key.as_str() {
                "down" if n > 0 => {
                    this.sel = (this.sel + 1) % n;
                    cx.stop_propagation();
                    cx.notify();
                }
                "up" if n > 0 => {
                    this.sel = (this.sel + n - 1) % n;
                    cx.stop_propagation();
                    cx.notify();
                }
                "enter" => {
                    cx.stop_propagation();
                    if let Some(it) = this.items(cx).get(this.sel).cloned() {
                        this.run(it, window, cx);
                    }
                }
                _ => {}
            }))
            .child(Input::new(&self.input).prefix(Icon::new(IconName::Search).small().text_color(dim)))
            .child(list)
    }
}

pub fn open(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let shared = ws.shared.clone();
    let wsw = cx.entity().downgrade();
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("세션 · 명령 찾기"));
    let view = cx.new(|cx| {
        let sub = cx.subscribe(&input, |this: &mut PaletteView, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.sel = 0;
                cx.notify();
            }
        });
        PaletteView { input: input.clone(), sel: 0, ws: wsw, shared, _sub: sub }
    });
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.w(px(620.0)).margin_top(px(80.0)).close_button(false).entrance(gpui_kit::component::dialog::DialogEntrance::FadeSlide).child(view.clone())
    });
    // 창이 열리며 포커스를 가져가므로, 열린 다음에 입력칸으로
    window.defer(cx, move |window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
}
