//! 개발용 조종 통로 (`--dev-control=<포트>` 일 때만).
//! 127.0.0.1 에서 한 줄짜리 명령을 받아 앱 안으로 진짜 마우스·키 이벤트를 넣는다.
//! OS 마우스·키보드·포커스는 건드리지 않음 → 사용자가 PC 를 쓰는 중에도 테스트 가능.
//!
//! 명령 (좌표는 창 안 논리 픽셀):
//!   move X Y | click X Y [횟수] | rclick X Y | down X Y | up X Y
//!   drag X1 Y1 X2 Y2 [단계]       끌기 (눌러서 옮기고 놓기)
//!   scroll X Y DY                 휠 (DY 줄, 위로 +)
//!   key ctrl-c / enter / shift-enter ...
//!   type 글자                     그냥 친 글자 (IME 확정과 같은 길)
//!   ime 조합중글자                 한글 조합 중 상태로
//!   info                          창 크기·배율

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, Sender};

pub struct Cmd {
    pub line: String,
    pub reply: Sender<String>,
}

pub fn port_from_args() -> Option<u16> {
    std::env::args().find_map(|a| a.strip_prefix("--dev-control=").and_then(|p| p.parse().ok()))
}

pub fn start(port: u16) -> Receiver<Cmd> {
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    std::thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else { return };
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut w = match stream.try_clone() {
                    Ok(w) => w,
                    Err(_) => return,
                };
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    let (rtx, rrx) = std::sync::mpsc::channel();
                    if tx.send(Cmd { line, reply: rtx }).is_err() {
                        return;
                    }
                    let ans = rrx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| "timeout".into());
                    if writeln!(w, "{ans}").is_err() {
                        return;
                    }
                }
            });
        }
    });
    rx
}

use gpui_kit::*;

use crate::terminal_view::TerminalView;
use crate::workspace::Workspace;

/// 명령 하나 실행 (메인 창에서)
/// "w<N> 명령" 이면 (N 번째 창, 그 창 Workspace, 나머지 명령)
pub fn target_window(ws: &WeakEntity<Workspace>, line: &str, cx: &App) -> Option<(AnyWindowHandle, WeakEntity<Workspace>, String)> {
    let (n, rest) = line.strip_prefix('w')?.split_once(' ')?;
    let n: usize = n.parse().ok()?;
    let w = ws.upgrade()?;
    let (h, wk) = w.read(cx).shared.read(cx).windows.get(n).cloned()?;
    Some((h, wk, rest.to_string()))
}

/// 모든 창의 탭·pane 실제 상태 (테스트가 읽음)
fn live_state(ws: &WeakEntity<Workspace>, cx: &App) -> String {
    use serde_json::json;
    let Some(w) = ws.upgrade() else { return "없음".into() };
    let shared = w.read(cx).shared.read(cx);
    let windows: Vec<serde_json::Value> = shared
        .windows
        .iter()
        .filter_map(|(_, wk)| wk.upgrade())
        .map(|e| {
            let w = e.read(cx);
            let tabs: Vec<serde_json::Value> = w
                .tabs
                .iter()
                .map(|t| {
                    let panes: Vec<serde_json::Value> = t
                        .panes
                        .iter()
                        .map(|p| {
                            let v = p.view.read(cx);
                            json!({ "id": p.id, "sid": p.launch.session_id, "title": p.title, "waiting": p.waiting, "queued": shared.is_waiting(&p.id), "idle": v.is_idle(), "exited": p.exited, "pid": v.term.pid(), "claude": p.launch.is_claude() })
                        })
                        .collect();
                    json!({ "focused": t.focused, "zoomed": t.zoomed, "broadcast": t.broadcast, "ratios": t.ratios, "panes": panes })
                })
                .collect();
            json!({ "is_main": w.is_main, "active": w.active, "bounds": w.bounds.map(|b| b.0), "tabs": tabs })
        })
        .collect();
    json!({ "bin": format!("{:?}", shared.bin.phase), "version": shared.bin.version, "bin_msg": shared.bin.message, "waiting": shared.waiting_count(), "exe": shared.exe.path, "windows": windows }).to_string()
}

pub fn run(ws: &WeakEntity<Workspace>, line: &str, window: &mut Window, cx: &mut App) -> String {
    // "w<N> 명령" = N 번째 창에서 실행, "wins" = 창 목록
    if line.trim() == "wins" {
        let Some(w) = ws.upgrade() else { return "없음".into() };
        let list = w.read(cx).shared.read(cx).windows.clone();
        let me = window.window_handle();
        let mut out = vec![];
        for (i, (h, wk)) in list.iter().enumerate() {
            let Some(e) = wk.upgrade() else { continue };
            let tabs = e.read(cx).tabs.len();
            let b = if *h == me { Some(window.bounds()) } else { h.update(cx, |_, w, _| w.bounds()).ok() };
            out.push(format!("w{i} tabs={tabs} bounds={b:?}"));
        }
        return out.join(" | ");
    }
    // 화면 밖 창은 OS 가 그리기 신호를 안 줘서, 명령마다 직접 한 프레임 그림 (클릭 판정·캡처가 최신 화면 기준이 되게)
    window.refresh();
    window.draw(cx).clear(cx);
    let mut it = line.split_whitespace();
    let cmd = it.next().unwrap_or("");
    let rest: String = line.splitn(2, ' ').nth(1).unwrap_or("").to_string();
    let nums: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    let at = |i: usize| point(px(*nums.get(i).unwrap_or(&0.0)), px(*nums.get(i + 1).unwrap_or(&0.0)));
    let m = Modifiers::default();
    let focused_view = |cx: &App| -> Option<Entity<TerminalView>> {
        let ws = ws.upgrade()?;
        let w = ws.read(cx);
        w.tabs.get(w.active).and_then(|t| t.panes.get(t.focused)).map(|p| p.view.clone())
    };
    match cmd {
        "move" => {
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at(0), pressed_button: None, modifiers: m }), cx);
        }
        "drag-move" => {
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at(0), pressed_button: Some(MouseButton::Left), modifiers: m }), cx);
        }
        "down" | "rdown" => {
            let button = if cmd == "rdown" { MouseButton::Right } else { MouseButton::Left };
            let clicks = nums.get(2).copied().unwrap_or(1.0) as usize;
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: at(0), modifiers: m, click_count: clicks, first_mouse: false }), cx);
        }
        "up" | "rup" => {
            let button = if cmd == "rup" { MouseButton::Right } else { MouseButton::Left };
            let clicks = nums.get(2).copied().unwrap_or(1.0) as usize;
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: at(0), modifiers: m, click_count: clicks }), cx);
        }
        "click" | "rclick" => {
            let button = if cmd == "rclick" { MouseButton::Right } else { MouseButton::Left };
            let n = nums.get(2).copied().unwrap_or(1.0).max(1.0) as usize;
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at(0), pressed_button: None, modifiers: m }), cx);
            for k in 1..=n {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: at(0), modifiers: m, click_count: k, first_mouse: false }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: at(0), modifiers: m, click_count: k }), cx);
            }
        }
        "scroll" => {
            let dy = nums.get(2).copied().unwrap_or(-3.0);
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: at(0), delta: ScrollDelta::Lines(point(0.0, dy)), modifiers: m, touch_phase: TouchPhase::Moved, ..Default::default() }), cx);
        }
        // parse 가 &'static 을 요구해서 (개발용이라 누수 무시)
        "key" => match Keystroke::parse(Box::leak(rest.trim().to_string().into_boxed_str())).map_err(|e| e.to_string()) {
            Ok(k) => {
                window.dispatch_keystroke(k, cx);
            }
            Err(e) => return format!("키 해석 실패: {e}"),
        },
        "type" => {
            let Some(v) = focused_view(cx) else { return "터미널 없음".into() };
            v.update(cx, |v, cx| v.replace_text_in_range(None, &rest, window, cx));
        }
        "ime" => {
            let Some(v) = focused_view(cx) else { return "터미널 없음".into() };
            v.update(cx, |v, cx| v.replace_and_mark_text_in_range(None, &rest, None, window, cx));
        }
        "screen" => {
            let Some(v) = focused_view(cx) else { return "터미널 없음".into() };
            return v.read(cx).term.screen_text().replace('\n', " ⏎ ");
        }
        "selection" => {
            let Some(v) = focused_view(cx) else { return "터미널 없음".into() };
            return v.read(cx).term.selection_text().unwrap_or_default().replace('\n', " ⏎ ");
        }
        "tabs" => {
            let Some(ws) = ws.upgrade() else { return "없음".into() };
            let w = ws.read(cx);
            let s: Vec<String> = w.tabs.iter().enumerate().map(|(i, t)| format!("{}{}[{}]", if i == w.active { "*" } else { "" }, t.title(), t.panes.len())).collect();
            return s.join(" | ");
        }
        "settings" => {
            let Some(ws) = ws.upgrade() else { return "없음".into() };
            let shared = ws.read(cx).shared.clone();
            crate::settings::open_at(shared, crate::settings::Section::from_name(rest.trim()), window, cx);
        }
        // 프로젝트 구성 창 (cfg <폴더>)
        "cfg" => {
            let Some(ws) = ws.upgrade() else { return "없음".into() };
            let shared = ws.read(cx).shared.clone();
            crate::claude_config_view::open_for_project(shared, std::path::PathBuf::from(rest.trim()), window, cx);
        }
        // 테마만 잠깐 바꿈 (config.json 저장 안 함)
        "theme-temp" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let shared = w.read(cx).shared.clone();
            shared.update(cx, |s, cx| {
                s.theme = ssm_term::theme_by_id(Some(rest.trim()));
                s.pal = crate::theme::Pal::new(s.theme);
                crate::theme::apply(s.theme, &s.prefs.ui_font, &s.prefs.term_font, s.prefs.ui_size, cx);
                s.sync_claude_theme();
                cx.notify();
            });
            return format!("theme {}", shared.read(cx).theme.id);
        }
        // 프로그램이 정한 제목 쓰기 설정: osc-titles on|off
        "osc-titles" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let shared = w.read(cx).shared.clone();
            shared.update(cx, |s, cx| {
                s.prefs.osc_titles = rest.trim() == "on";
                cx.notify();
            });
        }
        // 새 claude 세션 (폴더 경로)
        "new" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let path = rest.trim().to_string();
            let folder = ssm_core::encode_path_to_folder(&path);
            w.update(cx, |w, cx| w.start_new(&path, &folder, None, None, false, window, cx));
        }
        // 업데이트 창 모양 확인용 (가짜 버전, 설치는 누르지 말 것)
        "fake-update" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let shared = w.read(cx).shared.clone();
            shared.update(cx, |s, cx| {
                s.update.available = Some(ssm_core::update::Release { version: "9.9.9".into(), notes: String::new(), url: "https://invalid.example/none.exe".into(), signature: String::new() });
                s.push_cmd(crate::shared::WsCmd::AskUpdate);
                cx.notify();
            });
        }
        // 뱃지 그림 저장: badge-png <수> <dpi> <경로>
        "badge-png" => {
            #[cfg(feature = "devshot")]
            {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let (n, dpi, path) = (parts.first().and_then(|v| v.parse().ok()).unwrap_or(1), parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(96), parts.get(2).copied().unwrap_or("badge.png"));
                let (s, px) = crate::badge_pixels(n, dpi);
                let mut img = image::RgbaImage::new(s as u32, s as u32);
                for (i, p) in px.iter().enumerate() {
                    let a = p[3] as f32 / 255.0;
                    let un = |c: u8| if a > 0.0 { (c as f32 / a).min(255.0) as u8 } else { 0 };
                    img.put_pixel((i % s) as u32, (i / s) as u32, image::Rgba([un(p[2]), un(p[1]), un(p[0]), p[3]]));
                }
                return match img.save(path) {
                    Ok(()) => format!("saved {s}px"),
                    Err(e) => e.to_string(),
                };
            }
        }
        "hooks" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let s = w.read(cx).shared.read(cx);
            let panes: Vec<String> = w.read(cx).tabs.iter().flat_map(|t| t.panes.iter().map(|p| format!("{}={:?}", p.id, p.launch.session_id))).collect();
            return format!("port={} panes={:?} sid={:?} status={:?}", s.bg.hook_port, panes, s.pane_sid, s.pane_status.iter().map(|(k, v)| (k.clone(), v.state)).collect::<Vec<_>>());
        }
        "open-ids" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let s = w.read(cx).shared.read(cx);
            return format!("open={:?} pending={}", s.open_session_ids(), s.pending_sessions().len());
        }
        // 새 cmd 탭에서 명령 실행
        "shell" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let spec = crate::shared::LaunchSpec { program: "cmd.exe".into(), args: vec!["/k".into(), rest.trim().into()], cwd: None, env: vec![], env_remove: ssm_core::inherited_env_to_remove(), account: None, session_id: None };
            w.update(cx, |w, cx| w.open_tab(spec, "cmd".into(), window, cx));
        }
        "close-dialog" => {
            use gpui_kit::component::WindowExt;
            window.close_dialog(cx);
        }
        "shot" => {
            #[cfg(feature = "devshot")]
            {
                let path = rest.trim();
                window.refresh();
                window.draw(cx).clear(cx);
                return match window.render_to_image() {
                    Ok(img) => match img.save(path) {
                        Ok(()) => format!("saved {}x{}", img.width(), img.height()),
                        Err(e) => format!("저장 실패: {e}"),
                    },
                    Err(e) => format!("캡처 실패: {e}"),
                };
            }
            #[cfg(not(feature = "devshot"))]
            return "devshot 기능 없이 빌드됨".into();
        }
        #[cfg(feature = "devshot")]
        "quads" => {
            window.refresh();
            window.draw(cx).clear(cx);
            let q = window.painted_quads();
            let first: Vec<String> = q.iter().take(3).map(|q| format!("{:?}", q.bounds)).collect();
            return format!("quads={} {}", q.len(), first.join(" "));
        }
        // ── 복원·순서대로 열기 테스트용 ──
        // 모든 창의 실제 상태 (JSON 한 줄)
        "state" => return live_state(ws, cx),
        // 메인 창을 닫을 때와 같이: 배치 저장 후 앱 끝
        "quit" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let shared = w.read(cx).shared.clone();
            shared.update(cx, |s, cx| s.save_layout_if_changed(cx));
            cx.quit();
            return "ok".into();
        }
        "claude-check" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let shared = w.read(cx).shared.clone();
            shared.update(cx, |s, cx| {
                s.bin.phase = crate::shared::BinPhase::Checking;
                s.bg.check_claude_bin();
                cx.notify();
            });
        }
        "resume" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let sid = rest.trim().to_string();
            w.update(cx, |w, cx| w.resume(&sid, None, None, false, window, cx));
        }
        "move-tab" | "merge-tab" | "split" | "close-pane" | "close-tab" | "detach" | "activate" | "focus-pane" | "zoom" | "divider" | "broadcast" | "pane-to-tab" | "send-main" | "split-resume" | "pane-type" | "pane-screen" => {
            let Some(w) = ws.upgrade() else { return "없음".into() };
            let n = |i: usize| nums.get(i).map(|v| *v as usize).unwrap_or(0);
            let args: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
            return w.update(cx, |w, cx| {
                let tabs = w.tabs.len();
                let pane_ok = |w: &Workspace, ti: usize, pi: usize| w.tabs.get(ti).is_some_and(|t| pi < t.panes.len());
                if !matches!(cmd, "move-tab" | "merge-tab") && n(0) >= tabs {
                    return format!("탭 번호 범위 밖: {} (탭 {tabs}개)", n(0));
                }
                match cmd {
                    "move-tab" => w.move_tab(n(0), n(1)),
                    "merge-tab" => w.merge_tab(n(0), n(1), window, cx),
                    "split" => w.split(n(0), None, window, cx),
                    "split-resume" => {
                        let spec = args.get(1).and_then(|sid| w.shared.read(cx).resume_spec(sid, None, None));
                        match spec {
                            Some(spec) => w.split(n(0), Some(spec), window, cx),
                            None => return "세션 없음".into(),
                        }
                    }
                    "close-pane" if pane_ok(w, n(0), n(1)) => w.close_pane(n(0), n(1), window, cx),
                    "close-tab" => w.close_tab(n(0), window, cx),
                    "detach" => w.detach_tab(n(0), window, cx),
                    "send-main" => w.send_tab_to_main(n(0), window, cx),
                    "activate" => {
                        w.active = n(0);
                        w.focus_active(window, cx);
                    }
                    "focus-pane" if pane_ok(w, n(0), n(1)) => {
                        w.active = n(0);
                        w.tabs[n(0)].focused = n(1);
                        w.focus_active(window, cx);
                    }
                    "zoom" if pane_ok(w, n(0), n(1)) => w.toggle_zoom(n(0), n(1), cx),
                    "divider" => w.set_ratio(n(0), n(1), nums.get(2).copied().unwrap_or(0.5)),
                    "broadcast" => w.toggle_broadcast(n(0), cx),
                    "pane-to-tab" if pane_ok(w, n(0), n(1)) => w.pane_to_new_tab(n(0), n(1), window, cx),
                    // pane 에 글자 보내기 (\r = 엔터)
                    "pane-type" if pane_ok(w, n(0), n(1)) => {
                        let text = args.iter().skip(2).cloned().collect::<Vec<_>>().join(" ").replace("\\r", "\r");
                        w.tabs[n(0)].panes[n(1)].view.read(cx).term.write(text.as_bytes());
                    }
                    "pane-screen" if pane_ok(w, n(0), n(1)) => return w.tabs[n(0)].panes[n(1)].view.read(cx).term.screen_text().replace('\n', " ⏎ "),
                    _ => return "pane 번호 범위 밖".into(),
                }
                cx.notify();
                "ok".to_string()
            });
        }
        "info" => {
            let b = window.bounds();
            let v = window.viewport_size();
            return format!("size={}x{} viewport={}x{} scale={}", f32::from(b.size.width), f32::from(b.size.height), f32::from(v.width), f32::from(v.height), window.scale_factor());
        }
        _ => return format!("모르는 명령: {cmd}"),
    }
    window.refresh();
    "ok".into()
}
