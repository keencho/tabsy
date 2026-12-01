// 콘솔 창은 띄우지 않음 (터미널은 앱 안에서만)
#![windows_subsystem = "windows"]

mod bg;
mod claude_config_view;
mod devctl;
mod dialogs;
mod hook;
mod keymap;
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

/// 창 제목 (개발판은 표시)
pub const APP_TITLE: &str = if cfg!(debug_assertions) { "Tabsy (dev)" } else { "Tabsy" };

pub fn offscreen() -> bool {
    std::env::args().any(|a| a == "--dev-offscreen")
}

/// 개발판을 테스트용 홈(`TABSY_TEST_HOME`)으로 띄웠는지 (가짜 claude 로 앱 끝까지 돌리는 테스트)
pub fn test_home() -> bool {
    cfg!(debug_assertions) && std::env::var_os("TABSY_TEST_HOME").is_some_and(|h| !h.is_empty())
}

/// 열린 세션 기록·복원·Claude Code 점검을 할지. 확인용 숨긴 창은 사용자 기록을 건드리지 않음 (테스트 홈이면 함)
pub fn persist_enabled() -> bool {
    !offscreen() || test_home()
}

/// 창 옵션 (메인 1280×800, 다른 창 1100×720)
pub fn window_options(main: bool, cx: &mut App) -> WindowOptions {
    let off = offscreen();
    let win_size = if main { size(px(1280.0), px(800.0)) } else { size(px(1100.0), px(720.0)) };
    let bounds = if off { Bounds::new(point(px(-6000.0), px(-6000.0)), win_size) } else { Bounds::centered(None, win_size, cx) };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(APP_TITLE.into()), ..Default::default() }),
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
    // 직접 빌드한 exe(개발판)는 앱 전용 파일을 따로 씀 → 설치된 Tabsy 와 같이 띄워도 서로 안 건드림
    ssm_core::set_dev_profile(cfg!(debug_assertions));
    let paths = match Paths::detect() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        terminal_view::init(cx);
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
        // 지난번 창·탭·분할 그대로 다시 열기 (확인용 숨긴 창은 안 함).
        // 틀(탭·분할·보조 창)을 먼저 다 만들고 pane 은 대기로 둔 뒤, Claude Code 점검이 끝나면
        // 메인 창 왼쪽 탭부터 한 개씩 차례로 실행 (claude 여럿이 한꺼번에 뜨며 서로 부딪히지 않게)
        let layout = shared.update(cx, |s, _| s.take_restore());
        if let Some(layout) = layout {
            let mut windows = layout.windows.into_iter();
            if let Some(main_layout) = windows.next() {
                let _ = handle.update(cx, |_, window, cx| ws.update(cx, |w, cx| w.restore_tabs(&main_layout, window, cx)));
            }
            for wl in windows {
                workspace::open_restored_window(shared.clone(), wl, cx);
            }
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
    // SAFETY: 이 앱이 만든 창의 핸들, 구조체 크기를 맞춰 넘김
    unsafe {
        // 이미 앞에 있으면 걸지 않음 ("앞으로 올 때까지" 방식이라 걸면 다른 창에 갔다 와야 꺼짐)
        if GetForegroundWindow() as isize == hwnd {
            return;
        }
        // Windows UX 지침(작업 표시줄): 주의가 필요하면 단추를 3번 깜빡이고, 앱을 켤 때까지 강조된 채로 둔다.
        // 간격은 0 = 커서 깜빡임 속도(시스템 박자). 앞으로 오면 FLASHW_STOP 으로 바로 끔.
        // (예전: 0.25초 2번은 안 보이고, 0.4초 6번은 급하고, 시스템 횟수 7번은 너무 길었음)
        let count: u32 = 3;
        let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: hwnd as _, dwFlags: FLASHW_TRAY, uCount: count, dwTimeout: 0 };
        FlashWindowEx(&info);
    }
}

/// 깜빡임 끄기 (Tabsy 창 어느 것이든 앞으로 오면 모든 창에서)
#[cfg(windows)]
pub fn stop_flash(window: &Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let Some(hwnd) = raw_hwnd(window) else { return };
    let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: hwnd as _, dwFlags: FLASHW_STOP, uCount: 0, dwTimeout: 0 };
    // SAFETY: 이 앱이 만든 창의 핸들, 구조체 크기를 맞춰 넘김
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
pub fn stop_flash(_window: &Window) {}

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

/// 작업 표시줄 아이콘 오른쪽 아래 뱃지. Some((권한 요청인지, 수)) / None = 지움
#[cfg(windows)]
pub fn set_badge(window: &Window, badge: Option<(bool, usize)>) {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
    thread_local! {
        static TB: std::cell::RefCell<Option<ITaskbarList3>> = const { std::cell::RefCell::new(None) };
    }
    if offscreen() {
        return;
    }
    let Some(hwnd) = raw_hwnd(window) else { return };
    let hwnd = HWND(hwnd as *mut std::ffi::c_void);
    TB.with(|tb| {
        let mut tb = tb.borrow_mut();
        if tb.is_none() {
            // SAFETY: GPUI 가 메인 스레드에서 COM 을 초기화해 둠
            *tb = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok().filter(|t| unsafe { t.HrInit() }.is_ok());
        }
        let Some(tb) = tb.as_ref() else { return };
        match badge {
            None => unsafe {
                let _ = tb.SetOverlayIcon(hwnd, HICON::default(), w!(""));
            },
            Some((perm, n)) => {
                // SAFETY: 이 앱이 만든 창
                let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd.0 as _) };
                let Some(icon) = badge_icon(n, dpi) else { return };
                let icon = HICON(icon as *mut std::ffi::c_void);
                let desc: Vec<u16> = format!("{} {n}", if perm { "권한 요청" } else { "완료" }).encode_utf16().chain([0]).collect();
                unsafe {
                    let _ = tb.SetOverlayIcon(hwnd, icon, windows::core::PCWSTR(desc.as_ptr()));
                    let _ = DestroyIcon(icon);
                }
            }
        }
    });
}

#[cfg(not(windows))]
pub fn set_badge(_window: &Window, _badge: Option<(bool, usize)>) {}

/// 뱃지 아이콘: 16px(× 화면 배율) 칸의 오른쪽 아래에 지름 13px 빨간 원 + 흰 숫자(7px, 10 이상은 9+).
/// 칸을 꽉 채우면 앱 아이콘을 2/3 나 덮어서, 흔한 앱들처럼 작은 원을 구석에 붙임
#[cfg(windows)]
fn badge_icon(n: usize, dpi: u32) -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateIconFromResourceEx;
    let (s, px) = badge_pixels(n, dpi);
    icon_from_bgra(s, &px, CreateIconFromResourceEx)
}

/// 뱃지 그림 (한 변 길이, BGRA 미리 곱한 알파, 위에서부터)
pub fn badge_pixels(n: usize, dpi: u32) -> (usize, Vec<[u8; 4]>) {
    let k = dpi.max(96) as f32 / 96.0;
    let s = ((16.0 * k).round() as usize).max(16);
    // 4x7 숫자 글꼴 (한 줄 4비트, 왼쪽이 높은 비트)
    const FONT: [[u8; 7]; 11] = [
        [6, 9, 9, 9, 9, 9, 6], [4, 12, 4, 4, 4, 4, 14], [6, 9, 1, 2, 4, 8, 15], [14, 1, 1, 6, 1, 1, 14], [9, 9, 9, 15, 1, 1, 1],
        [15, 8, 8, 14, 1, 1, 14], [6, 8, 8, 14, 9, 9, 6], [15, 1, 2, 2, 4, 4, 4], [6, 9, 9, 6, 9, 9, 6], [6, 9, 9, 7, 1, 1, 6],
        [0, 0, 4, 14, 4, 0, 0],
    ];
    let mut px = vec![[0u8; 4]; s * s]; // BGRA(미리 곱한 알파), 위에서부터
    let d = 13.0 * k; // 원 지름 (16px 칸의 오른쪽 아래)
    let (cx, cy) = (s as f32 - d / 2.0, s as f32 - d / 2.0);
    let r_out = d / 2.0;
    let ring = k.max(1.0); // 짙은 테두리 두께
    let put = |px: &mut Vec<[u8; 4]>, x: usize, y: usize, rgb: (u8, u8, u8), a: f32| {
        if a <= 0.0 {
            return;
        }
        let a = a.min(1.0);
        let dst = px[y * s + x];
        let inv = 1.0 - a;
        px[y * s + x] = [
            (rgb.2 as f32 * a + dst[0] as f32 * inv) as u8,
            (rgb.1 as f32 * a + dst[1] as f32 * inv) as u8,
            (rgb.0 as f32 * a + dst[2] as f32 * inv) as u8,
            (255.0 * a + dst[3] as f32 * inv) as u8,
        ];
    };
    for y in 0..s {
        for x in 0..s {
            let dist = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            // 바깥 짙은 테두리 → 안쪽 빨강
            put(&mut px, x, y, (0x7F, 0x1D, 0x1D), r_out + 0.5 - dist);
            put(&mut px, x, y, (0xE5, 0x39, 0x35), r_out - ring + 0.5 - dist);
        }
    }
    let glyphs: Vec<usize> = if n > 9 { vec![9, 10] } else { vec![n.max(1)] };
    let gs = (k.round() as usize).max(1); // 글자 확대 배수
    let widths: Vec<usize> = glyphs.iter().map(|&g| if g == 10 { 3 } else { 4 }).collect();
    let total_w = widths.iter().sum::<usize>() * gs + (glyphs.len() - 1) * gs;
    let gh = 7 * gs;
    let x0 = (cx - total_w as f32 / 2.0).round().max(0.0) as usize;
    let y0 = (cy - gh as f32 / 2.0).round().max(0.0) as usize;
    let mut gx = x0;
    for (gi, &g) in glyphs.iter().enumerate() {
        for (row, bits) in FONT[g].iter().enumerate() {
            for col in 0..4 {
                if bits & (8 >> col) != 0 {
                    for dy in 0..gs {
                        for dx in 0..gs {
                            let (x, y) = (gx + col * gs + dx, y0 + row * gs + dy);
                            if x < s && y < s {
                                px[y * s + x] = [255, 255, 255, 255];
                            }
                        }
                    }
                }
            }
        }
        gx += (widths[gi] + 1) * gs;
    }
    (s, px)
}

#[cfg(windows)]
type CreateIconFn = unsafe extern "system" fn(*const u8, u32, windows_sys::core::BOOL, u32, i32, i32, u32) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON;

#[cfg(windows)]
fn icon_from_bgra(s: usize, px: &[[u8; 4]], create: CreateIconFn) -> Option<isize> {
    // 아이콘 리소스 형식: BITMAPINFOHEADER(높이 2배) + BGRA(아래에서부터) + AND 마스크(4바이트 정렬)
    let mask_row = s.div_ceil(32) * 4;
    let mut data = Vec::with_capacity(40 + s * s * 4 + s * mask_row);
    for v in [40u32, s as u32, (s * 2) as u32] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&32u16.to_le_bytes());
    data.extend_from_slice(&[0u8; 24]);
    for y in (0..s).rev() {
        for x in 0..s {
            data.extend_from_slice(&px[y * s + x]);
        }
    }
    data.extend(std::iter::repeat_n(0u8, s * mask_row));
    // SAFETY: 위에서 만든 올바른 형식의 버퍼와 길이를 넘김
    let h = unsafe { create(data.as_ptr(), data.len() as u32, 1, 0x0003_0000, s as i32, s as i32, 0) };
    (!h.is_null()).then_some(h as isize)
}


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
