// 콘솔 창은 띄우지 않음 (터미널은 앱 안에서만)
#![windows_subsystem = "windows"]

mod bg;
mod devctl;
mod dialogs;
mod hook;
mod palette;
mod prefs;
mod settings;
mod shared;
mod sidebar;
mod terminal_view;
mod theme;
mod util;
mod workspace;

use std::borrow::Cow;

use gpui_kit::*;
use shared::{LaunchSpec, Shared};
use ssm_core::{Account, Paths};
use workspace::Workspace;

/// 계정 표시 이름: 별명 > 이메일 @ 앞 > 이름 (옛 앱 accountDisplay)
pub fn acct_label(a: &Account) -> String {
    if let Some(al) = a.alias.as_deref().filter(|s| !s.trim().is_empty()) {
        return al.to_string();
    }
    if let Some(e) = a.email.as_deref().filter(|s| !s.is_empty()) {
        return e.split('@').next().unwrap_or(e).to_string();
    }
    a.name.clone()
}

macro_rules! font {
    ($f:literal) => {
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/", $f)) as &[u8])
    };
}

pub fn offscreen() -> bool {
    std::env::args().any(|a| a == "--dev-offscreen")
}

/// 창 옵션 (메인 1280×800, 다른 창 1100×720)
pub fn window_options(main: bool, cx: &mut App) -> WindowOptions {
    let off = offscreen();
    let win_size = if main { size(px(1280.0), px(800.0)) } else { size(px(1100.0), px(720.0)) };
    let bounds = if off { Bounds::new(point(px(-6000.0), px(-6000.0)), win_size) } else { Bounds::centered(None, win_size, cx) };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Tabsy".into()), ..Default::default() }),
        focus: !off,
        // 확인용: 숨긴 채 만들고, 아래에서 화면 밖·맨 뒤로 옮긴 뒤에만 보이게
        show: !off,
        window_min_size: Some(if main { size(px(900.0), px(600.0)) } else { size(px(640.0), px(400.0)) }),
        ..Default::default()
    }
}

fn main() {
    // Claude Code hook 으로 불린 경우: 앱에 알리고 바로 끝 (창·GPUI 없이)
    if let Some(ev) = hook::hook_arg() {
        hook::run(&ev);
        return;
    }
    let paths = match Paths::detect() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        let _ = cx.text_system().add_fonts(vec![
            font!("Pretendard-Regular.otf"),
            font!("Pretendard-SemiBold.otf"),
            font!("D2Coding-Regular.ttf"),
            font!("NanumGothicCoding-Regular.ttf"),
            font!("CascadiaCode-Regular.ttf"),
            font!("CascadiaCode-Bold.ttf"),
            font!("JetBrainsMono-Regular.ttf"),
            font!("JetBrainsMono-Bold.ttf"),
            font!("FiraCode-Regular.ttf"),
            font!("FiraCode-Bold.ttf"),
            font!("GeistMono-Regular.ttf"),
            font!("GeistMono-Bold.ttf"),
            font!("IBMPlexMono-Regular.ttf"),
            font!("IBMPlexMono-Bold.ttf"),
        ]);
        let shared = cx.new(|cx| Shared::new(paths.clone(), cx));
        {
            let s = shared.read(cx);
            let (theme, ui, mono, size) = (s.theme, s.prefs.ui_font.clone(), s.prefs.term_font.clone(), s.prefs.ui_size);
            theme::apply(theme, &ui, &mono, size, cx);
            // Claude Code 테마도 앱 테마(라이트·다크)에 맞춤
            shared.read(cx).sync_claude_theme();
        }

        let mut opts = window_options(true, cx);
        // 지난번 창 위치·크기 (지금 연결된 화면 안에 걸칠 때만)
        if !offscreen() {
            let p = &shared.read(cx).prefs;
            if let Some([x, y, w, h]) = p.window {
                let b = Bounds::new(point(px(x), px(y)), size(px(w.max(900.0)), px(h.max(600.0))));
                let probe = Bounds::new(b.origin, size(px(200.0), px(60.0)));
                let visible = cx.displays().iter().any(|d| d.bounds().intersects(&probe));
                if visible {
                    opts.window_bounds = Some(if p.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) });
                }
            }
        }
        let sh = shared.clone();
        let (handle, ws) = gpui_kit::open_window(opts, cx, move |window, cx| cx.new(|cx| Workspace::new(sh, true, vec![], window, cx))).expect("창 열기 실패");
        place_offscreen(handle, -6000, cx);
        // 지난번 열려 있던 세션 다시 열기 (확인용 숨긴 창은 안 함)
        if !offscreen() {
            let _ = handle.update(cx, |_, window, cx| {
                let list = shared.update(cx, |s, _| s.take_restore());
                ws.update(cx, |w, cx| {
                    for (spec, title) in list {
                        w.open_tab(spec, title, window, cx);
                    }
                });
            });
        }
        let _ = handle.update(cx, |_, window, cx| dev_args(&ws, window, cx));
    });
}

/// 개발·확인용 실행 옵션: --dev-shell=<명령> (cmd 탭), --dev-resume=<세션 id>, --dev-settings=<섹션>
fn dev_args(ws: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    for a in std::env::args() {
        if let Some(cmd) = a.strip_prefix("--dev-shell=") {
            if cmd.starts_with("claude") {
                ws.read(cx).shared.read(cx).sync_claude_theme();
            }
            let spec = LaunchSpec { program: "cmd.exe".into(), args: vec!["/k".into(), cmd.into()], cwd: None, env: vec![], env_remove: ssm_core::inherited_env_to_remove(), account: None, session_id: None };
            ws.update(cx, |w, cx| w.open_tab(spec, "cmd".into(), window, cx));
        }
        if let Some(sid) = a.strip_prefix("--dev-resume=") {
            ws.update(cx, |w, cx| w.resume(sid, None, None, false, window, cx));
        }
        if let Some(sec) = a.strip_prefix("--dev-settings=") {
            let shared = ws.read(cx).shared.clone();
            settings::open_at(shared, settings::Section::from_name(sec), window, cx);
        }
    }
}

/// 확인용 실행이면 새 창을 화면 밖(x 위치)에 정상 크기로 둠.
/// 창 핸들만 먼저 꺼내고, 위치·크기 바꾸기는 창 작업 밖에서 (안에서 하면 크기 변경 알림이 버려짐)
pub fn place_offscreen(handle: AnyWindowHandle, x: i32, cx: &mut App) {
    if !offscreen() {
        return;
    }
    if let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| raw_hwnd(window)) {
        // 앱이 시작 처리 중일 땐 크기 알림이 버려져서, 끝난 뒤에 (비동기)
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            hide_offscreen(hwnd, x);
        })
        .detach();
    }
}

/// 확인용 창: 작업 표시줄에서 숨기고, 활성화 안 되게, 화면 밖 맨 뒤에 두고 나서 보이게 (사용자 화면에 안 나타남)
pub fn raw_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = HasWindowHandle::window_handle(window).ok()?;
    match h.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

/// 창이 뒤에 있을 때 작업 표시줄 단추를 깜빡여 알림 (앞으로 오면 멈춤)
#[cfg(windows)]
pub fn flash_window(window: &Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if offscreen() {
        return;
    }
    let Some(hwnd) = raw_hwnd(window) else { return };
    let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: hwnd as _, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
    // SAFETY: 이 앱이 만든 창의 핸들, 구조체 크기를 맞춰 넘김
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
pub fn flash_window(_window: &Window) {}

/// 창 아이콘을 화면 배율에 맞는 크기로 다시 넣음.
/// GPUI 는 32px 하나만 불러와서 작업 표시줄(100% 배율에서 24px)이 줄여 그리며 흐려짐 → .ico 의 크기별 그림을 직접 고름
#[cfg(windows)]
pub fn set_window_icons(window: &Window) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let Some(hwnd) = raw_hwnd(window) else { return };
    // SAFETY: 이 앱이 만든 창과 exe 의 아이콘 리소스 1번만 씀
    unsafe {
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        let dpi = GetDpiForWindow(hwnd).max(96);
        let module = GetModuleHandleW(std::ptr::null());
        let load = |px: u32| LoadImageW(module, 1 as _, IMAGE_ICON, px as i32, px as i32, 0);
        // 작은 아이콘: 제목 표시줄 (16px × 배율), 큰 아이콘: 작업 표시줄 (24px × 배율)
        let small = load((16 * dpi + 48) / 96);
        let big = load((24 * dpi + 48) / 96);
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big as isize);
        }
    }
}

#[cfg(not(windows))]
pub fn set_window_icons(_window: &Window) {}

#[cfg(windows)]
fn hide_offscreen(hwnd: isize, x: i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: 이 앱이 만든 창의 핸들로 스타일·위치만 바꿈
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize);
        SetWindowPos(hwnd, HWND_BOTTOM, x, -6000, 1296, 839, SWP_NOACTIVATE);
        SetWindowPos(hwnd, HWND_BOTTOM, x, -6000, 1296, 839, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

#[cfg(not(windows))]
fn hide_offscreen(_hwnd: isize, _x: i32) {}
