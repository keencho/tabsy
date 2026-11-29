//! 다이얼로그: 입력(prompt) / 확인(위험 표시) / 계정 선택. Enter·Esc 처리 포함.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{v_flex, ActiveTheme, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssm_core::Account;

type OnText = Rc<dyn Fn(String, &mut Window, &mut App)>;
type OnOk = Rc<dyn Fn(&mut Window, &mut App)>;

/// 글자 입력 받기 (기본값 전체 선택 상태로 열림)
pub fn prompt(window: &mut Window, cx: &mut App, title: &str, message: &str, default: &str, on_ok: impl Fn(String, &mut Window, &mut App) + 'static) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(default.to_string()));
    let on_ok: OnText = Rc::new(on_ok);
    // Enter = 확인
    {
        let on_ok = on_ok.clone();
        let input2 = input.clone();
        window
            .subscribe(&input, cx, move |_, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    let v = input2.read(cx).value().to_string();
                    window.close_dialog(cx);
                    on_ok(v, window, cx);
                }
            })
            .detach();
    }
    let input_f = input.clone();
    let (title, message) = (title.to_string(), message.to_string());
    window.open_dialog(cx, move |dialog, _, cx| {
        let (on_ok, input2) = (on_ok.clone(), input.clone());
        dialog
            .w(px(440.0))
            .centered()
            .entrance(DialogEntrance::FadeSlide)
            .title(title.clone())
            .child(
                v_flex()
                    .gap_3()
                    .when(!message.is_empty(), |e| e.child(div().text_sm().text_color(cx.theme().muted_foreground).child(message.clone())))
                    .child(Input::new(&input)),
            )
            .footer(
                DialogFooter::new()
                    .child(Button::new("cancel").label("취소").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ok").primary().label("확인").on_click(move |_, window, cx| {
                        let v = input2.read(cx).value().to_string();
                        window.close_dialog(cx);
                        on_ok(v, window, cx);
                    })),
            )
    });
    // 창이 열리며 포커스를 가져가므로, 열린 다음에 입력칸으로 (기본값 전체 선택)
    window.defer(cx, move |window, cx| {
        input_f.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        })
    });
}

/// 확인 받기. danger 면 빨간 버튼.
pub fn confirm(window: &mut Window, cx: &mut App, title: &str, message: &str, ok_label: &str, danger: bool, on_ok: impl Fn(&mut Window, &mut App) + 'static) {
    confirm_or_cancel(window, cx, title, message, ok_label, danger, on_ok, |_, _| {});
}

/// 확인 / 취소 각각 동작 (예: 계정 고정의 "취소 = 고정 해제")
#[allow(clippy::too_many_arguments)]
pub fn confirm_or_cancel(
    window: &mut Window,
    cx: &mut App,
    title: &str,
    message: &str,
    ok_label: &str,
    danger: bool,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_ok: OnOk = Rc::new(on_ok);
    let on_cancel: OnOk = Rc::new(on_cancel);
    let (title, message, ok_label) = (title.to_string(), message.to_string(), ok_label.to_string());
    window.open_dialog(cx, move |dialog, _, cx| {
        // Enter = 확인, Esc = 취소 (먼저 닫고 실행: 실행 중 새 다이얼로그를 열어도 그게 닫히지 않게)
        let (k_ok, k_cancel) = (on_ok.clone(), on_cancel.clone());
        let (on_ok, on_cancel) = (on_ok.clone(), on_cancel.clone());
        let ok = Button::new("ok").label(ok_label.clone()).on_click(move |_, window, cx| {
            window.close_dialog(cx);
            on_ok(window, cx);
        });
        let ok = if danger { ok.danger() } else { ok.primary() };
        dialog
            .w(px(420.0))
            .centered()
            .entrance(DialogEntrance::FadeSlide)
            .title(title.clone())
            .on_ok(move |_, window, cx| {
                window.close_dialog(cx);
                k_ok(window, cx);
                false
            })
            .on_cancel(move |_, window, cx| {
                window.close_dialog(cx);
                k_cancel(window, cx);
                false
            })
            .child(div().text_sm().text_color(cx.theme().foreground).whitespace_normal().child(message.clone()))
            .footer(
                DialogFooter::new()
                    .child(Button::new("cancel").label("취소").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        on_cancel(window, cx);
                    }))
                    .child(ok),
            )
    });
}

/// 알림 한 줄
pub fn alert(window: &mut Window, cx: &mut App, message: &str) {
    let message = message.to_string();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .w(px(400.0))
            .centered()
            .entrance(DialogEntrance::FadeSlide)
            .on_ok(|_, _, _| true)
            .child(div().text_sm().whitespace_normal().child(message.clone()))
            .footer(DialogFooter::new().child(Button::new("ok").primary().label("확인").on_click(|_, window, cx| window.close_dialog(cx))))
    });
}

/// 계정 고르기
pub fn pick_account(window: &mut Window, cx: &mut App, accounts: Vec<Account>, on_pick: impl Fn(String, &mut Window, &mut App) + 'static) {
    let on_pick: OnText = Rc::new(on_pick);
    window.open_dialog(cx, move |dialog, _, cx| {
        let t = cx.theme();
        let (fg, dim, bg, hover, accent) = (t.foreground, t.muted_foreground, t.muted, t.accent, t.primary);
        let mut list = v_flex().gap_1p5();
        for (i, a) in accounts.iter().enumerate() {
            let meta = if a.logged_in {
                [a.email.as_deref(), a.subscription.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
            } else {
                "로그인 안 됨".to_string()
            };
            let name = a.name.clone();
            let on_pick = on_pick.clone();
            list = list.child(
                v_flex()
                    .id(("acct", i))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(bg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        gpui_kit::component::h_flex()
                            .gap_2()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(fg).child(crate::acct_label(a)))
                            .when(a.is_default(), |e| e.child(div().text_xs().text_color(accent).child("기본"))),
                    )
                    .child(div().text_xs().text_color(dim).child(meta))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        on_pick(name.clone(), window, cx);
                    }),
            );
        }
        dialog
            .w(px(400.0))
            .centered()
            .entrance(DialogEntrance::FadeSlide)
            .title("계정 선택")
            .child(list)
            .footer(DialogFooter::new().child(Button::new("cancel").label("취소").on_click(|_, window, cx| window.close_dialog(cx))))
    });
}
