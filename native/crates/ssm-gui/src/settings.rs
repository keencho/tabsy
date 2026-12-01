//! 설정: 사용량 · 계정 · 테마 · 글꼴 · 외관 · 로그 · 데이터 (옛 앱 6 섹션 + 글꼴)

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable, Icon, Sizable, StyledExt, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::bg::Msg;
use crate::dialogs;
use crate::prefs::{SidebarPos, BUNDLED_FONTS};
use crate::shared::{LaunchSpec, Shared};
use crate::theme::{hsla, Pal};
use crate::util;
use crate::workspace::IconName;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Usage,
    Accounts,
    Theme,
    Fonts,
    Look,
    Session,
    Claude,
    Keys,
    Logs,
    Data,
}

const SECTIONS: &[(Section, &str, IconName)] = &[
    (Section::Usage, "사용량", IconName::ChartBar),
    (Section::Accounts, "계정", IconName::Users),
    (Section::Theme, "테마", IconName::Palette),
    (Section::Fonts, "글꼴", IconName::Type),
    (Section::Look, "외관", IconName::LayoutPanelLeft),
    (Section::Session, "세션", IconName::SquareTerminal),
    (Section::Claude, "Claude 구성", IconName::Settings),
    (Section::Keys, "단축키", IconName::Keyboard),
    (Section::Logs, "로그", IconName::FileText),
    (Section::Data, "데이터", IconName::Database),
];

impl Section {
    pub fn from_name(s: &str) -> Self {
        match s {
            "accounts" => Section::Accounts,
            "theme" => Section::Theme,
            "fonts" => Section::Fonts,
            "look" => Section::Look,
            "logs" => Section::Logs,
            "session" => Section::Session,
            "claude" => Section::Claude,
            "keys" => Section::Keys,
            "data" => Section::Data,
            _ => Section::Usage,
        }
    }
}

pub struct SettingsView {
    shared: Entity<Shared>,
    section: Section,
    font_query: Entity<InputState>,
    system_fonts: Vec<String>,
    /// 새 키를 받는 중인 기능 id
    recording: Option<&'static str>,
    /// 키를 못 바꾼 이유 (기능 id, 이유)
    key_msg: Option<(&'static str, String)>,
    _rec: Option<Subscription>,
    _subs: Vec<Subscription>,
    /// Claude 임시 파일 현황 (데이터 화면을 열 때 계산)
    temp: Option<ssm_core::TempUsage>,
    /// 계산·비우기 중
    temp_busy: bool,
    /// Claude 구성 (처음 열 때 만듦)
    cfg_view: Option<Entity<crate::claude_config_view::ClaudeConfigView>>,
}

/// 설정 열기
pub fn open(shared: Entity<Shared>, window: &mut Window, cx: &mut App) {
    open_at(shared, Section::Usage, window, cx);
}

pub fn open_at(shared: Entity<Shared>, section: Section, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(shared, section, window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        let h = (f32::from(window.bounds().size.height) - 120.0).clamp(420.0, 760.0);
        dialog.w(px(940.0)).margin_top(px(40.0)).entrance(gpui_kit::component::dialog::DialogEntrance::FadeSlide).child(div().h(px(h)).child(view.clone()))
    });
}

impl SettingsView {
    fn new(shared: Entity<Shared>, section: Section, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let font_query = cx.new(|cx| InputState::new(window, cx).placeholder("PC 글꼴 찾기"));
        let subs = vec![
            cx.observe(&shared, |_, _, cx| cx.notify()),
            cx.subscribe(&font_query, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let mut system_fonts = cx.text_system().all_font_names();
        system_fonts.sort_by(|a, b| util::ko_cmp(a, b));
        system_fonts.dedup();
        Self { shared, section, font_query, system_fonts, recording: None, key_msg: None, _rec: None, _subs: subs, temp: None, temp_busy: false, cfg_view: None }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.shared.read(cx).pal;
        let mut nav = v_flex().w(px(170.0)).flex_none().h_full().p_2().gap_0p5().bg(pal.bg).rounded_l_lg().child(h_flex().px_2().py_2().gap_1p5().items_baseline().child(div().text_lg().font_semibold().child("설정")).child(div().text_xs().text_color(pal.dim).child(format!("v{}", crate::shared::APP_VERSION))));
        for (s, name, icon) in SECTIONS {
            let active = self.section == *s;
            let s = *s;
            nav = nav.child(
                h_flex()
                    .id(*name)
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .bg(if active { pal.accent.opacity(0.18) } else { transparent_black() })
                    .text_color(if active { pal.fg } else { pal.dim })
                    .hover(|st| st.bg(pal.raised).text_color(pal.fg))
                    .child(Icon::new(icon.clone()).small())
                    .child(*name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = s;
                        cx.notify();
                    })),
            );
        }
        // 업데이트 확인 (옛 앱 v1.2.6: 설정 제목 옆 버튼)
        let (checking, msg, avail) = {
            let u = &self.shared.read(cx).update;
            (u.checking, u.message.clone(), u.available.as_ref().map(|r| r.version.clone()))
        };
        // Claude Code 실행 파일 점검·업데이트 (세션마다 하던 자동 업데이트를 앱이 한 번만)
        let (bin_busy, bin_ver, bin_msg) = {
            let b = &self.shared.read(cx).bin;
            (b.phase.label().is_some(), b.version.clone(), b.message.clone())
        };
        let sh_bin = self.shared.clone();
        let sh = self.shared.clone();
        nav = nav.child(div().flex_1()).child(
            v_flex()
                .px_2()
                .pb_2()
                .gap_1()
                .child(div().text_xs().text_color(pal.dim).child(match &bin_ver {
                    Some(v) => format!("Claude Code v{v}"),
                    None => "Claude Code".to_string(),
                }))
                .child(Button::new("check-claude").label(if bin_busy { "점검 중…" } else { "Claude Code 업데이트" }).small().disabled(bin_busy).on_click(move |_, _, cx| {
                    sh_bin.update(cx, |s, cx| {
                        // 끝날 때까지 새 세션은 기다림 (exe 를 바꿔 끼우는 도중에 띄우지 않게)
                        s.bin.phase = crate::shared::BinPhase::Checking;
                        s.bg.check_claude_bin();
                        cx.notify();
                    })
                }))
                .when_some(bin_msg.filter(|_| !bin_busy), |e, m| e.child(div().text_xs().text_color(pal.dim).whitespace_normal().child(m))),
        );
        nav = nav.child(
            v_flex()
                .px_2()
                .pb_1()
                .gap_1()
                .child(Button::new("check-update").label(if checking { "확인 중…" } else { "업데이트 확인" }).small().disabled(checking).on_click(move |_, _, cx| {
                    sh.update(cx, |s, cx| {
                        s.update.checking = true;
                        s.update.message = None;
                        s.bg.check_update(crate::bg::UpdateKind::Manual);
                        cx.notify();
                    })
                }))
                .when_some(avail, |e, v| e.child(div().text_xs().text_color(pal.accent).child(format!("v{v} 설치 가능"))))
                .when_some(msg, |e, m| e.child(div().text_xs().text_color(pal.dim).whitespace_normal().child(m))),
        );
        if self.section == Section::Data && self.temp.is_none() && !self.temp_busy {
            self.scan_temp(cx);
        }
        let body = match self.section {
            Section::Usage => self.usage(cx).into_any_element(),
            Section::Accounts => self.accounts(cx).into_any_element(),
            Section::Theme => self.themes(cx).into_any_element(),
            Section::Fonts => self.fonts(cx).into_any_element(),
            Section::Look => self.look(cx).into_any_element(),
            Section::Session => self.session(cx).into_any_element(),
            Section::Claude => {
                let shared = self.shared.clone();
                self.cfg_view.get_or_insert_with(|| cx.new(|cx| crate::claude_config_view::ClaudeConfigView::new(shared, None, cx))).clone().into_any_element()
            }
            Section::Keys => self.keys(cx).into_any_element(),
            Section::Logs => self.logs(cx).into_any_element(),
            Section::Data => self.data(cx).into_any_element(),
        };
        let title = SECTIONS.iter().find(|(s, _, _)| *s == self.section).map(|(_, n, _)| *n).unwrap_or("");
        h_flex()
            .size_full()
            .items_start()
            .child(nav)
            .child(v_flex().flex_1().h_full().min_w_0().child(div().px_5().pt_3().pb_2().text_lg().font_semibold().child(title)).child(div().id("settings-body").flex_1().overflow_y_scroll().px_5().pb_5().child(body)))
    }
}

/// 최상위 폴더 목록: 추가 · 해제
fn roots_card(shared: &Entity<Shared>, roots: &[String], mono: SharedString, pal: Pal) -> impl IntoElement {
    let add = {
        let shared = shared.clone();
        Button::new("root-add").label("추가").small().on_click(move |_, _, cx| {
            let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("최상위 폴더 선택".into()) });
            let shared = shared.clone();
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(p))) = rx.await {
                    if let Some(d) = p.into_iter().next() {
                        shared.update(cx, |s, cx| {
                            crate::sidebar::set_root(s, &d.to_string_lossy(), true);
                            cx.notify();
                        });
                    }
                }
            })
            .detach();
        })
    };
    let mut c = card(pal).child(heading("최상위 폴더", None, pal));
    for (i, r) in roots.iter().enumerate() {
        let (shared, r2) = (shared.clone(), r.clone());
        c = c.child(
            h_flex()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().text_xs().font_family(mono.clone()).child(r.clone()))
                .child(Button::new(SharedString::from(format!("root-del-{i}"))).label("해제").small().on_click(move |_, _, cx| {
                    shared.update(cx, |s, cx| {
                        crate::sidebar::set_root(s, &r2, false);
                        cx.notify();
                    })
                })),
        );
    }
    c.child(h_flex().child(add))
}

fn card(pal: Pal) -> Div {
    v_flex().p_4().gap_2().rounded_lg().bg(pal.raised).border_1().border_color(pal.border)
}

fn heading(text: &str, right: Option<&str>, pal: Pal) -> impl IntoElement {
    h_flex().child(div().flex_1().text_sm().font_semibold().child(text.to_string())).when_some(right.map(str::to_string), |e, r| e.child(div().text_xs().text_color(pal.dim).child(r)))
}

fn bar(pct: f64, pal: Pal, h: f32) -> impl IntoElement {
    div().w_full().h(px(h)).rounded_full().bg(pal.hover).child(div().h_full().rounded_full().bg(pal.pct(pct)).w(relative((pct / 100.0).clamp(0.0, 1.0) as f32)))
}

fn big_quota(label: &str, pct: f64, reset: Option<&str>, pal: Pal) -> impl IntoElement {
    let txt = [util::reset_countdown(reset), util::reset_clock(reset)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    v_flex()
        .gap_1()
        .child(h_flex().text_sm().child(div().flex_1().child(label.to_string())).child(div().font_semibold().child(format!("{pct:.0}%"))))
        .child(bar(pct, pal, 8.0))
        .child(div().text_xs().text_color(pal.dim).child(txt))
}

impl SettingsView {
    // ───────── 사용량 ─────────
    fn usage(&self, cx: &App) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let mut rate = card(pal).child(heading("Rate Limit", Some("Anthropic · /usage"), pal));
        match &s.usage.oauth {
            Some(o) => {
                rate = rate.child(big_quota("세션 (5시간)", o.five_hour.utilization, o.five_hour.resets_at.as_deref(), pal)).child(big_quota("주간 (전체)", o.seven_day.utilization, o.seven_day.resets_at.as_deref(), pal));
                if let Some(sc) = &o.seven_day_scoped {
                    rate = rate.child(big_quota(&format!("주간 {}", sc.label.clone().unwrap_or_else(|| "모델별".into())), sc.utilization, sc.resets_at.as_deref(), pal));
                }
                if let Some(sn) = &o.seven_day_sonnet {
                    rate = rate.child(big_quota("주간 Sonnet", sn.utilization, sn.resets_at.as_deref(), pal));
                }
            }
            None => rate = rate.child(div().text_sm().text_color(pal.dim).child("아직 불러오지 못했습니다")),
        }
        if s.usage.per_account.len() > 1 {
            for a in &s.usage.per_account {
                let name = s.account(&a.account_name).map(crate::acct_label).unwrap_or(a.account_name.clone());
                let txt = match &a.usage {
                    Some(u) => format!("5h {:.0}% · 주간 {:.0}%", u.five_hour.utilization, u.seven_day.utilization),
                    None => a.error.as_deref().map(util::short_usage_error).unwrap_or_else(|| "없음".into()),
                };
                rate = rate.child(h_flex().text_sm().gap_2().child(div().font_semibold().child(name)).child(div().text_color(pal.dim).child(txt)));
            }
        }
        let mut col = v_flex().gap_3().child(rate);
        let Some(r) = &s.usage.report else {
            return col.child(div().text_sm().text_color(pal.dim).child("로컬 사용량 계산 중…"));
        };
        let mut cards = h_flex().gap_3();
        for (name, t) in [("오늘", &r.today), ("이번 주", &r.week), ("전체", &r.all_time)] {
            cards = cards.child(
                card(pal)
                    .flex_1()
                    .child(div().text_xs().text_color(pal.dim).child(name))
                    .child(div().text_2xl().font_semibold().child(util::format_tokens(t.total())))
                    .child(div().text_xs().text_color(pal.dim).child(format!("{}개 메시지", util::with_commas(t.messages as u64)))),
            );
        }
        col = col.child(cards);
        let mut models = h_flex().gap_3();
        for (name, by) in [("오늘 모델별", &r.by_model_today), ("이번 주 모델별", &r.by_model_week)] {
            let mut seg: Vec<(String, u64)> = by.iter().map(|(k, v)| (k.clone(), v.total())).filter(|(_, v)| *v > 0).collect();
            seg.sort_by(|a, b| b.1.cmp(&a.1));
            let total: u64 = seg.iter().map(|x| x.1).sum();
            let mut c = card(pal).flex_1().child(heading(name, None, pal));
            if total == 0 {
                c = c.child(div().text_sm().text_color(pal.dim).child("데이터 없음"));
            } else {
                let mut stack = h_flex().w_full().h(px(10.0)).rounded_full().overflow_hidden();
                for (m, v) in &seg {
                    stack = stack.child(div().h_full().w(relative(*v as f32 / total as f32)).bg(crate::workspace::model_color(Some(m), pal)));
                }
                c = c.child(stack).child(div().text_xl().font_semibold().child(format!("{} tokens", util::format_tokens(total))));
                for (m, v) in seg {
                    c = c.child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(div().size(px(9.0)).rounded_sm().bg(crate::workspace::model_color(Some(&m), pal)))
                            .child(div().flex_1().child(m))
                            .child(div().text_color(pal.dim).child(format!("{:.1}%", v as f64 * 100.0 / total as f64))),
                    );
                }
            }
            models = models.child(c);
        }
        col.child(models)
    }

    // ───────── 계정 ─────────
    fn accounts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let shared = self.shared.clone();
        let mut col = v_flex().gap_3();
        col = col.child(
            h_flex()
                .gap_2()
                .child(Button::new("add-acc").icon(Icon::new(IconName::Plus)).label("계정 추가").small().on_click({
                    let shared = shared.clone();
                    move |_, window, cx| {
                        let shared = shared.clone();
                        dialogs::prompt(window, cx, "계정 추가", "새 계정 이름 (영문·숫자 권장)", "", move |name, window, cx| {
                            let r = shared.update(cx, |s, cx| {
                                let r = s.paths.add_account(name.trim(), None, None);
                                if let Ok(l) = &r {
                                    s.data.accounts = l.clone();
                                }
                                cx.notify();
                                r
                            });
                            match r {
                                Ok(_) => dialogs::alert(window, cx, &format!("'{}' 계정을 추가했습니다.\n\n1. 계정 카드의 '로그인'을 누릅니다\n2. 열린 창에서 /login 으로 로그인합니다\n3. 끝나면 '상태 새로고침'을 누릅니다", name.trim())),
                                Err(e) => dialogs::alert(window, cx, &e),
                            }
                        });
                    }
                }))
                .child(Button::new("refresh-all").icon(Icon::new(IconName::RefreshCw)).label("전체 새로고침").small().on_click({
                    let shared = shared.clone();
                    move |_, _, cx| {
                        shared.update(cx, |s, _| {
                            let paths = s.paths.clone();
                            s.bg.run(move || match paths.refresh_all_accounts() {
                                Ok(l) => Msg::Accounts(l),
                                Err(e) => Msg::Error(e),
                            });
                            s.bg.kick_oauth();
                        })
                    }
                })),
        );
        for a in s.data.accounts.clone() {
            let meta = if a.logged_in { [a.email.as_deref(), a.subscription.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ") } else { "로그인 안 됨".into() };
            let name = a.name.clone();
            let mut btns = h_flex().gap_1();
            if !a.logged_in && !a.is_default() {
                let (shared, name) = (shared.clone(), name.clone());
                btns = btns.child(Button::new(SharedString::from(format!("login-{name}"))).primary().label("로그인").small().on_click(move |_, window, cx| {
                    login(&shared, &name, cx);
                    dialogs::alert(window, cx, "새 창에서 /login 으로 로그인한 뒤, '상태 새로고침'을 눌러 주세요.");
                }));
            }
            {
                let (shared, name, cur) = (shared.clone(), name.clone(), a.alias.clone().unwrap_or_default());
                btns = btns.child(Button::new(SharedString::from(format!("alias-{name}"))).label("별명").small().on_click(move |_, window, cx| {
                    let (shared, name) = (shared.clone(), name.clone());
                    dialogs::prompt(window, cx, "별명", "비우면 삭제됩니다.", &cur, move |t, _, cx| {
                        shared.update(cx, |s, cx| {
                            let t = t.trim().to_string();
                            if let Ok(l) = s.paths.set_account_alias(&name, if t.is_empty() { None } else { Some(t) }) {
                                s.data.accounts = l;
                            }
                            cx.notify();
                        });
                    });
                }));
            }
            {
                let (shared, name) = (shared.clone(), name.clone());
                btns = btns.child(Button::new(SharedString::from(format!("refresh-{name}"))).label("상태 새로고침").small().on_click(move |_, _, cx| {
                    let name = name.clone();
                    shared.update(cx, |s, _| {
                        let paths = s.paths.clone();
                        s.bg.run(move || match paths.refresh_account_info(&name) {
                            Ok(l) => Msg::Accounts(l),
                            Err(e) => Msg::Error(e),
                        });
                    });
                }));
            }
            if !a.is_default() {
                let (shared, name) = (shared.clone(), name.clone());
                btns = btns.child(Button::new(SharedString::from(format!("del-{name}"))).danger().label("삭제").small().on_click(move |_, window, cx| {
                    let (shared, name) = (shared.clone(), name.clone());
                    dialogs::confirm(window, cx, "계정 삭제", &format!("'{name}' 계정을 목록에서 지울까요?\n자격증명 디렉토리는 디스크에 남습니다."), "삭제", true, move |_, cx| {
                        shared.update(cx, |s, cx| {
                            if let Ok(l) = s.paths.remove_account(&name) {
                                s.data.accounts = l;
                            }
                            s.reload();
                            cx.notify();
                        });
                    });
                }));
            }
            col = col.child(
                card(pal).child(
                    h_flex()
                        .gap_3()
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(div().text_sm().font_semibold().child(crate::acct_label(&a)))
                                        .when(a.is_default(), |e| e.child(div().text_xs().text_color(pal.accent).child("기본")))
                                        .when(a.alias.as_deref().is_some_and(|x| !x.is_empty()), |e| e.child(div().text_xs().text_color(pal.dim).child(a.name.clone()))),
                                )
                                .child(div().text_xs().text_color(if a.logged_in { pal.dim } else { pal.warn }).child(meta)),
                        )
                        .child(btns),
                ),
            );
        }
        // 라벨 → 계정
        let mut map: Vec<(String, String)> = s.data.label_map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        map.sort_by(|a, b| util::ko_cmp(&a.0, &b.0));
        let mut mc = card(pal).child(heading("라벨 → 계정 자동 매핑", None, pal)).child(div().text_xs().text_color(pal.dim).child("이 라벨이 붙은 세션은 지정한 계정으로 엽니다."));
        if map.is_empty() {
            mc = mc.child(div().text_sm().text_color(pal.dim).child("매핑이 없습니다"));
        }
        for (label, acc) in map {
            let disp = s.account(&acc).map(crate::acct_label).unwrap_or(acc.clone());
            let (shared, l2) = (shared.clone(), label.clone());
            mc = mc.child(
                h_flex().text_sm().gap_2().child(div().flex_1().child(format!("{label}  →  {disp} ({acc})"))).child(Button::new(SharedString::from(format!("unmap-{label}"))).label("삭제").xsmall().on_click(move |_, _, cx| {
                    shared.update(cx, |s, cx| {
                        if let Ok(m) = s.paths.set_label_account_mapping(&l2, None) {
                            s.data.label_map = m;
                        }
                        cx.notify();
                    });
                })),
            );
        }
        mc = mc.child(h_flex().child(Button::new("add-map").icon(Icon::new(IconName::Plus)).label("매핑 추가").small().on_click({
            let shared = shared.clone();
            move |_, window, cx| {
                let shared = shared.clone();
                dialogs::prompt(window, cx, "매핑 추가", "라벨 이름", "", move |label, window, cx| {
                    let label = label.trim().to_string();
                    if label.is_empty() {
                        return;
                    }
                    let list: Vec<_> = shared.read(cx).data.accounts.iter().filter(|a| !a.is_default()).cloned().collect();
                    if list.is_empty() {
                        dialogs::alert(window, cx, "기본 계정 외에 다른 계정이 없습니다. 먼저 계정을 추가하세요.");
                        return;
                    }
                    let shared = shared.clone();
                    dialogs::pick_account(window, cx, list, move |acc, _, cx| {
                        shared.update(cx, |s, cx| {
                            if let Ok(m) = s.paths.set_label_account_mapping(&label, Some(acc)) {
                                s.data.label_map = m;
                            }
                            cx.notify();
                        });
                    });
                });
            }
        })));
        col.child(mc)
    }

    // ───────── 테마 ─────────
    fn themes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let current = s.theme.id;
        let mut col = v_flex().gap_3();
        for (group, ids) in ssm_term::all_groups() {
            let mut grid = h_flex().flex_wrap().gap_2();
            for id in *ids {
                let Some((rank, t)) = ssm_term::all_themes().enumerate().find(|(_, t)| t.id == *id) else { continue };
                let selected = current == t.id;
                let tid = t.id;
                let shared = self.shared.clone();
                let mono = s.prefs.term_font.clone();
                grid = grid.child(
                    v_flex()
                        .id(tid)
                        .w(px(218.0))
                        .p_3()
                        .gap_1p5()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(hsla(t.term.bg))
                        .border_1()
                        .border_color(if selected { pal.accent } else { pal.border })
                        .when(selected, |e| e.border_2())
                        .hover(move |st| st.border_color(pal.accent.opacity(0.7)))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().text_xs().text_color(hsla(t.ui.fg_dim)).child(format!("#{}", rank + 1)))
                                .child(div().flex_1().text_sm().font_semibold().text_color(hsla(t.term.fg)).child(t.name))
                                .when(selected, |e| e.child(Icon::new(IconName::Check).small().text_color(pal.accent))),
                        )
                        .child(div().font_family(mono.clone()).text_xs().text_color(hsla(t.term.ansi[2])).child("$ claude --resume"))
                        .child(div().font_family(mono).text_xs().text_color(hsla(t.term.fg)).child("user > hello"))
                        .child(h_flex().gap_1p5().children([1usize, 2, 3, 4, 5, 6].map(|i| div().size(px(9.0)).rounded_full().bg(hsla(t.term.ansi[i])))))
                        .child(div().text_xs().truncate().text_color(hsla(t.ui.fg_dim)).child(t.blurb))
                        .on_click(move |_, _, cx| {
                            if !selected {
                                shared.update(cx, |s, cx| {
                                    s.set_theme(tid, cx);
                                    cx.notify();
                                });
                                cx.refresh_windows();
                            }
                        }),
                );
            }
            col = col.child(div().text_xs().text_color(pal.dim).child(*group)).child(grid);
        }
        col
    }

    // ───────── 글꼴 ─────────
    fn fonts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let p = s.prefs.clone();
        let q = self.font_query.read(cx).value().to_lowercase();
        let preview = card(pal)
            .child(div().text_xs().text_color(pal.dim).child("미리보기"))
            .child(div().font_family(p.ui_font.clone()).text_size(px(p.ui_size + 2.0)).child("가나다라 Session Manager 0123"))
            .child(
                v_flex()
                    .p_3()
                    .rounded_md()
                    .bg(pal.term_bg)
                    .font_family(p.term_font.clone())
                    .text_size(px(p.term_size + 1.0))
                    .child(div().text_color(hsla(s.theme.term.fg)).child("가나다 ABC 0Oo1lI {}[] =>"))
                    .child(div().text_color(hsla(s.theme.term.ansi[2])).child("$ claude --resume  ✻ Thinking…")),
            );
        let slot = |title: &str, hint: &str, current: &str, which: u8, mono_only: bool, korean_only: bool, cx: &mut Context<Self>| {
            let mut list = v_flex().gap_px();
            let mut add = |name: &str, tag: &str, list: v_flex_t::VFlex, _cx: &mut Context<Self>| -> v_flex_t::VFlex {
                let active = name == current;
                let n2 = name.to_string();
                let shared = self.shared.clone();
                list.child(
                    h_flex()
                        .id(SharedString::from(format!("f{which}-{name}")))
                        .px_2()
                        .py_1()
                        .gap_2()
                        .rounded_md()
                        .cursor_pointer()
                        .text_sm()
                        .bg(if active { pal.accent.opacity(0.18) } else { transparent_black() })
                        .hover(|st| st.bg(pal.hover))
                        .child(div().flex_1().font_family(n2.clone()).child(n2.clone()))
                        .child(div().text_xs().text_color(pal.dim).child(tag.to_string()))
                        .on_click(move |_, _, cx| {
                            shared.update(cx, |s, cx| {
                                match which {
                                    0 => s.prefs.ui_font = n2.clone(),
                                    1 => s.prefs.term_font = n2.clone(),
                                    _ => s.prefs.ko_font = n2.clone(),
                                }
                                crate::theme::apply(s.theme, &s.prefs.ui_font, &s.prefs.term_font, s.prefs.ui_size, cx);
                                cx.notify();
                            });
                            cx.refresh_windows();
                        }),
                )
            };
            let _ = &mut add;
            for (name, mono, ko) in BUNDLED_FONTS {
                if (mono_only && !mono) || (korean_only && !ko) || (!q.is_empty() && !name.to_lowercase().contains(&q)) {
                    continue;
                }
                list = add(name, "앱에 포함", list, cx);
            }
            let mut shown = 0;
            for name in &self.system_fonts {
                if BUNDLED_FONTS.iter().any(|(b, _, _)| b == name) || (!q.is_empty() && !name.to_lowercase().contains(&q)) {
                    continue;
                }
                if shown >= 60 {
                    break;
                }
                shown += 1;
                list = add(name, "설치됨", list, cx);
            }
            card(pal)
                .flex_1()
                .min_w_0()
                .child(div().text_sm().font_semibold().child(title.to_string()))
                .child(div().text_xs().text_color(pal.dim).whitespace_normal().child(hint.to_string()))
                .child(div().text_xs().text_color(pal.accent).truncate().child(format!("지금: {current}")))
                .child(div().id(SharedString::from(format!("fl{which}"))).h(px(220.0)).overflow_y_scroll().child(list))
        };
        let ui = slot("화면 글꼴", "사이드바 · 설정", &p.ui_font, 0, false, false, cx);
        let term = slot("터미널 글꼴", "고정폭 권장", &p.term_font, 1, false, false, cx);
        let ko = slot("터미널 한글 글꼴", "한글이 2칸에 맞는 고정폭 권장", &p.ko_font, 2, false, false, cx);
        let shared = self.shared.clone();
        let stepper = |label: &str, val: String, which: u8| {
            let (s1, s2) = (shared.clone(), shared.clone());
            h_flex()
                .gap_2()
                .text_sm()
                .child(div().w(px(120.0)).child(label.to_string()))
                .child(Button::new(SharedString::from(format!("dec{which}"))).icon(Icon::new(IconName::Minus)).xsmall().on_click(move |_, _, cx| step(&s1, which, -1.0, cx)))
                .child(div().w(px(60.0)).text_center().child(val))
                .child(Button::new(SharedString::from(format!("inc{which}"))).icon(Icon::new(IconName::Plus)).xsmall().on_click(move |_, _, cx| step(&s2, which, 1.0, cx)))
        };
        v_flex()
            .gap_3()
            .child(preview)
            .child(div().w(px(260.0)).child(Input::new(&self.font_query).prefix(Icon::new(IconName::Search).small()).cleanable(true)))
            .child(h_flex().gap_3().items_start().child(ui).child(term).child(ko))
            .child(
                card(pal)
                    .child(stepper("화면 글자 크기", format!("{:.1}pt", p.ui_size), 0))
                    .child(stepper("터미널 글자 크기", format!("{:.0}pt", p.term_size), 1))
                    .child(stepper("터미널 줄 간격", format!("{:.2}", p.line_height), 2))
                    .child(stepper("터미널 자간", format!("{:+.1}px", p.letter_spacing), 3))
                    .child(h_flex().child(Button::new("font-reset").label("기본값으로").small().on_click(move |_, window, cx| {
                        let shared = shared.clone();
                        dialogs::confirm(window, cx, "글꼴 기본값", "글꼴과 글자 크기·줄 간격·자간을 기본값으로 되돌릴까요?", "되돌리기", false, move |_, cx| {
                        shared.update(cx, |s, cx| {
                            let d = crate::prefs::Prefs::default();
                            s.prefs.ui_font = d.ui_font;
                            s.prefs.term_font = d.term_font;
                            s.prefs.ko_font = d.ko_font;
                            s.prefs.ui_size = d.ui_size;
                            s.prefs.term_size = d.term_size;
                            s.size_rev += 1;
                            s.prefs.line_height = d.line_height;
                            s.prefs.letter_spacing = d.letter_spacing;
                            crate::theme::apply(s.theme, &s.prefs.ui_font, &s.prefs.term_font, s.prefs.ui_size, cx);
                            cx.notify();
                        });
                        cx.refresh_windows();
                        });
                    }))),
            )
    }

    // ───────── 외관 ─────────
    fn look(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let p = s.prefs.clone();
        let shared = self.shared.clone();
        let pos_btn = |label: &'static str, pos: SidebarPos| {
            let shared = shared.clone();
            let b = Button::new(label).label(label).small().on_click(move |_, _, cx| {
                shared.update(cx, |s, cx| {
                    s.prefs.sidebar_pos = pos;
                    cx.notify();
                })
            });
            if p.sidebar_pos == pos {
                b.primary()
            } else {
                b
            }
        };
        let sw = |id: &'static str, label: &'static str, on: bool, f: fn(&mut crate::prefs::Prefs, bool)| {
            let shared = shared.clone();
            Switch::new(id).checked(on).label(label).on_click(move |v: &bool, _, cx| {
                let v = *v;
                shared.update(cx, |s, cx| {
                    f(&mut s.prefs, v);
                    cx.notify();
                })
            })
        };
        let cur_mode = s.permission_mode();
        let mut mode_row = h_flex().gap_1p5().flex_wrap();
        let mut mode_desc = String::new();
        for (val, name, desc) in crate::shared::PERMISSION_MODES {
            let shared = shared.clone();
            let on = cur_mode == *val;
            if on {
                mode_desc = desc.to_string();
            }
            let b = Button::new(SharedString::from(format!("pm-{val}"))).label(*name).small().on_click(move |_, _, cx| {
                shared.update(cx, |s, cx| {
                    s.set_permission_mode(val);
                    cx.notify();
                })
            });
            mode_row = mode_row.child(if on { b.primary() } else { b });
        }
        let launch = card(pal)
            .child(heading("Claude 실행", None, pal))
            .child(div().text_sm().child("권한 모드"))
            .child(mode_row)
            .child(div().text_xs().text_color(pal.dim).child(format!("{mode_desc} · 새로 여는 세션부터 적용. 세션 우클릭 → '권한 모드로 재개'로 하나만 다르게 열 수도 있습니다.")))
            .child(sw("newwin", "세션을 기본적으로 새 창에서 열기", p.open_new_window, |p, v| p.open_new_window = v))
            .child(sw("ansi", "Claude Code 색을 터미널 테마에 맞추기 (ansi 테마)", p.claude_ansi, |p, v| p.claude_ansi = v))
            .child(div().text_xs().text_color(pal.dim).whitespace_normal().child("켜면 Claude Code 가 터미널 테마의 16색만 씁니다. 끄면 Claude 기본 색(dark/light)이라 diff 의 초록·빨강 배경이 보입니다. 새로 여는 세션부터 적용."));
        v_flex()
            .gap_3()
            .child(launch)
            .child(card(pal).child(heading("사이드바 위치", None, pal)).child(h_flex().gap_2().child(pos_btn("왼쪽", SidebarPos::Left)).child(pos_btn("오른쪽", SidebarPos::Right))))
            .child(roots_card(&shared, &s.data.roots, s.prefs.term_font.clone().into(), pal))
            .child(
                card(pal)
                    .child(sw("sb", "터미널 상태 바", p.statusbar_visible, |p, v| p.statusbar_visible = v))
                    .child(sw("blink", "커서 깜빡임", p.cursor_blink, |p, v| p.cursor_blink = v))
                    .child(sw("osc", "프로그램이 정한 제목을 탭 제목으로 쓰기", p.osc_titles, |p, v| p.osc_titles = v)),
            )
    }

    // ───────── 세션 ─────────
    fn session(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let (restore, oneshot) = (s.cfg.restore_sessions(), s.cfg.show_oneshot());
        let (s1, s2) = (self.shared.clone(), self.shared.clone());
        let p = s.prefs.clone();
        let nsw = |id: &'static str, label: &'static str, on: bool, disabled: bool, f: fn(&mut crate::prefs::Prefs, bool)| {
            let shared = self.shared.clone();
            Switch::new(id).checked(on && !disabled).disabled(disabled).label(label).on_click(move |v: &bool, _, cx| {
                let v = *v;
                shared.update(cx, |s, cx| {
                    f(&mut s.prefs, v);
                    cx.notify();
                })
            })
        };
        let notify = card(pal)
            .child(heading("알림", None, pal))
            .child(nsw("n-dots", "탭 상태 점 (작업 중 파랑 · 권한 요청 주황 · 완료 초록)", p.notify_dots, false, |p, v| p.notify_dots = v))
            .child(nsw("n-badge", "작업 표시줄 뱃지와 창 제목 숫자", p.notify_badge, !p.notify_dots, |p, v| p.notify_badge = v))
            .child(nsw("n-flash", "창이 뒤에 있을 때 작업 표시줄 깜빡임", p.notify_flash, !p.notify_dots, |p, v| p.notify_flash = v))
            .child({
                let shared = self.shared.clone();
                let n = { let (a, b) = s.attention(); a + b };
                h_flex().child(Button::new("clear-attention").label(format!("알림 표시 모두 지우기 ({n})")).small().disabled(n == 0).on_click(move |_, _, cx| {
                    shared.update(cx, |s, cx| {
                        s.clear_attention();
                        cx.notify();
                    })
                }))
            })
            .child(div().text_xs().text_color(pal.dim).child("점을 끄면 뱃지와 깜빡임도 같이 꺼집니다. Tabsy 가 연 세션에만 나옵니다."));
        v_flex()
            .gap_3()
            .child(notify)
            .child(
                card(pal)
                    .child(Switch::new("restore").checked(restore).label("시작할 때 마지막에 열려 있던 세션 다시 열기").on_click(move |v: &bool, _, cx| {
                        let v = *v;
                        s1.update(cx, |s, cx| {
                            let _ = s.paths.set_restore_sessions(v);
                            s.cfg = s.paths.load_config();
                            cx.notify();
                        })
                    }))
                    .child(div().text_xs().text_color(pal.dim).whitespace_normal().child("앱 종료, 비정상 종료, Windows 업데이트 재부팅 후에도 창·탭 순서·분할 그대로 복원하고, 왼쪽 탭부터 하나씩 차례로 엽니다. 직접 닫은 탭, 따로 띄운 창에서 닫은 세션, claude 를 직접 끝낸(/exit) 세션은 제외됩니다. 메시지를 한 번도 보내지 않은 새 세션은 복원되지 않습니다.")),
            )
            .child(
                card(pal)
                    .child(Switch::new("oneshot").checked(oneshot).label("일회성 세션 표시 (claude -p / SDK)").on_click(move |v: &bool, _, cx| {
                        let v = *v;
                        s2.update(cx, |s, cx| {
                            let _ = s.paths.set_show_oneshot(v);
                            s.cfg = s.paths.load_config();
                            cx.notify();
                        })
                    }))
                    .child(div().text_xs().text_color(pal.dim).child("claude -p 나 SDK 로 스크립트가 만든 세션입니다. 보통은 숨겨 둡니다.")),
            )
    }

    // ───────── 단축키 ─────────
    fn start_record(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.key_msg = None;
        if self.recording == Some(id) {
            self.recording = None;
            self._rec = None;
            cx.notify();
            return;
        }
        self.recording = Some(id);
        // 다른 단축키·대화상자(Esc 닫기)보다 먼저 가로챔
        let this = cx.entity().downgrade();
        self._rec = Some(cx.intercept_keystrokes(move |ev, _window, cx| {
            let ks = ev.keystroke.clone();
            let mut taken = false;
            let _ = this.update(cx, |v, cx| taken = v.on_record(&ks, cx));
            if taken {
                cx.stop_propagation();
            }
        }));
        cx.notify();
    }

    /// 받는 중이면 true (그 키는 다른 데로 안 넘김)
    fn on_record(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.recording else { return false };
        if ks.key == "escape" && !ks.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return true;
        }
        let Some(combo) = crate::keymap::combo_of(ks) else { return true };
        let res = self.shared.update(cx, |s, cx| {
            let r = crate::keymap::set_key(&mut s.prefs.keymap, id, &combo);
            cx.notify();
            r
        });
        self.key_msg = res.err().map(|e| (id, e));
        self.recording = None;
        cx.notify();
        true
    }

    fn keys(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let custom = s.prefs.keymap.clone();
        let mono = s.prefs.term_font.clone();
        let any_custom = !custom.is_empty();
        let chips = |combo: &str| {
            let mut row = h_flex().gap_1().flex_wrap().justify_end();
            for (i, alt) in crate::keymap::alternatives(combo).into_iter().enumerate() {
            if i > 0 {
                row = row.child(div().px_0p5().text_xs().text_color(pal.dim).child("/"));
            }
            for k in crate::keymap::parts(alt) {
                row = row.child(
                    div()
                        .px_1p5()
                        .min_w(px(22.0))
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .border_1()
                        .border_b_2()
                        .border_color(pal.border)
                        .bg(pal.bg)
                        .text_xs()
                        .font_family(mono.clone())
                        .text_color(pal.fg)
                        .child(k),
                );
            }
            }
            row
        };
        let mut cols = h_flex().gap_8().items_start();
        for g in crate::keymap::GROUPS {
            let mut list = v_flex().gap_0p5();
            for a in crate::keymap::ACTIONS.iter().filter(|a| a.group == *g) {
                let id = a.id;
                let rec = self.recording == Some(id);
                let changed = crate::keymap::is_custom(&custom, id);
                let combo = crate::keymap::key_for(&custom, id);
                let mut row = h_flex().min_h(px(34.0)).gap_2().text_sm().child(div().flex_1().min_w(px(72.0)).text_color(if changed { pal.fg } else { pal.dim }).child(a.label));
                if a.editable {
                    if changed && !rec {
                        row = row.child(Button::new(SharedString::from(format!("kr-{id}"))).icon(Icon::new(IconName::RotateCcw)).ghost().xsmall().tooltip("원래대로").on_click(cx.listener(move |this, _, _, cx| {
                            this.key_msg = None;
                            this.shared.update(cx, |s, cx| {
                                crate::keymap::reset_key(&mut s.prefs.keymap, id);
                                cx.notify();
                            });
                        })));
                    }
                    row = row.child(
                        h_flex()
                            .id(SharedString::from(format!("k-{id}")))
                            .h(px(30.0))
                            .min_w(px(120.0))
                            .px_1p5()
                            .justify_end()
                            .rounded_md()
                            .border_1()
                            .cursor_pointer()
                            .border_color(if rec { pal.accent } else { transparent_black() })
                            .bg(if rec { pal.accent.opacity(0.15) } else { transparent_black() })
                            .hover(|st| st.border_color(pal.border).bg(pal.hover))
                            .child(if rec { div().px_1().text_xs().text_color(pal.accent).child("키를 누르세요").into_any_element() } else { chips(&combo).into_any_element() })
                            .on_click(cx.listener(move |this, _, _, cx| this.start_record(id, cx))),
                    );
                } else {
                    row = row.child(h_flex().gap_1p5().px_1p5().child(Icon::new(IconName::Lock).xsmall().text_color(pal.dim)).child(chips(&combo)));
                }
                let mut item = v_flex().child(row);
                if let Some((mid, msg)) = &self.key_msg {
                    if *mid == id {
                        item = item.child(div().pb_1().text_xs().text_right().text_color(pal.danger).whitespace_normal().child(msg.clone()));
                    }
                }
                list = list.child(item);
            }
            cols = cols.child(v_flex().flex_1().min_w_0().gap_1().child(div().text_xs().font_semibold().text_color(pal.dim).pb_1().child(g.to_string())).child(list));
        }
        let shared = self.shared.clone();
        let top = h_flex()
            .gap_3()
            .child(div().flex_1().text_sm().text_color(pal.dim).whitespace_normal().child("바꿀 키를 누른 뒤 새 키를 누르세요. Esc 로 취소합니다. Ctrl 이나 Alt 를 섞어야 하고, 잠긴 키는 바꿀 수 없습니다."))
            .child(Button::new("keys-reset").icon(Icon::new(IconName::RotateCcw)).label("모두 원래대로").small().disabled(!any_custom).on_click(move |_, window, cx| {
                let shared = shared.clone();
                dialogs::confirm(window, cx, "단축키", "단축키를 전부 처음대로 되돌릴까요?", "되돌리기", false, move |_, cx| {
                    shared.update(cx, |s, cx| {
                        s.prefs.keymap.clear();
                        cx.notify();
                    })
                });
            }));
        v_flex().gap_4().child(top).child(card(pal).p_5().child(cols))
    }

    // ───────── 로그 ─────────
    fn logs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let dir = s.paths.resolve_log_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        let verbose = s.cfg.verbose();
        let shared = self.shared.clone();
        let (s1, s2, s3, s4) = (shared.clone(), shared.clone(), shared.clone(), shared.clone());
        let d1 = dir.clone();
        v_flex()
            .gap_3()
            .child(
                card(pal)
                    .child(heading("로그 폴더", None, pal))
                    .child(div().text_xs().font_family(s.prefs.term_font.clone()).child(dir.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("log-open").label("폴더 열기").small().on_click(move |_, _, _| {
                                let _ = std::fs::create_dir_all(&d1);
                                let _ = ssm_core::open_path_in_os(std::path::Path::new(&d1));
                            }))
                            .child(Button::new("log-change").label("경로 변경").small().on_click(move |_, _, cx| {
                                let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("로그 폴더 선택".into()) });
                                let s1 = s1.clone();
                                cx.spawn(async move |cx| {
                                    if let Ok(Ok(Some(p))) = rx.await {
                                        if let Some(d) = p.into_iter().next() {
                                            let _ = s1.update(cx, |s, cx| {
                                                let _ = s.paths.set_log_dir(Some(d.to_string_lossy().to_string()));
                                                s.cfg = s.paths.load_config();
                                                cx.notify();
                                            });
                                        }
                                    }
                                })
                                .detach();
                            }))
                            .child(Button::new("log-default").label("기본값").small().on_click(move |_, _, cx| {
                                s2.update(cx, |s, cx| {
                                    let _ = s.paths.set_log_dir(None);
                                    s.cfg = s.paths.load_config();
                                    cx.notify();
                                })
                            }))
                            .child(Button::new("log-clear").danger().label("전체 삭제").small().on_click(move |_, window, cx| {
                                let s3 = s3.clone();
                                dialogs::confirm(window, cx, "로그 전체 삭제", "로그 파일(*.log)을 모두 삭제할까요?", "삭제", true, move |window, cx| {
                                    let r = s3.read(cx).paths.clear_logs();
                                    match r {
                                        Ok(n) => dialogs::alert(window, cx, &format!("{n}개 로그 파일을 삭제했습니다.")),
                                        Err(e) => dialogs::alert(window, cx, &e),
                                    }
                                });
                            })),
                    ),
            )
            .child(
                card(pal)
                    .child(Switch::new("verbose").checked(verbose).label("Verbose: 터미널 출력을 로그 파일로 남기기").on_click(move |v: &bool, _, cx| {
                        let v = *v;
                        s4.update(cx, |s, cx| {
                            let _ = s.paths.set_claude_verbose(v);
                            s.cfg = s.paths.load_config();
                            cx.notify();
                        })
                    }))
                    .child(div().text_xs().text_color(pal.dim).child("새로 여는 탭부터 적용됩니다.")),
            )
    }

    /// 임시 파일 현황 다시 계산 (백그라운드)
    fn scan_temp(&mut self, cx: &mut Context<Self>) {
        self.temp_busy = true;
        let paths = self.shared.read(cx).paths.clone();
        let task = cx.background_executor().spawn(async move { paths.temp_usage() });
        cx.spawn(async move |this, cx| {
            let u = task.await;
            let _ = this.update(cx, |this, cx| {
                this.temp = Some(u);
                this.temp_busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// 끝난 세션 임시 파일 비우기 (백그라운드), 끝나면 결과 알림
    fn clean_temp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.temp_busy = true;
        cx.notify();
        let paths = self.shared.read(cx).paths.clone();
        let task = cx.background_executor().spawn(async move { paths.clean_temp() });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let mut msg = format!("세션 {}개, {}를 비웠습니다.", r.removed_count, fmt_bytes(r.freed_bytes));
            if r.failed_count > 0 {
                msg.push_str(&format!("
다른 프로그램이 쓰고 있어 {}개는 일부 남았습니다.", r.failed_count));
            }
            let _ = this.update(cx, |this, cx| this.scan_temp(cx));
            let _ = handle.update(cx, |_, window, cx| dialogs::alert(window, cx, &msg));
        })
        .detach();
    }

    fn temp_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let dir = ssm_core::claude_temp_dir();
        let d1 = dir.clone();
        let summary = match (&self.temp, self.temp_busy) {
            (_, true) => "계산 중…".to_string(),
            (Some(u), _) => format!("전체 {} · 비울 수 있는 것 {} (세션 {}개)", fmt_bytes(u.total_bytes), fmt_bytes(u.removable_bytes), u.removable_count),
            (None, _) => String::new(),
        };
        let can_clean = !self.temp_busy && self.temp.as_ref().is_some_and(|u| u.removable_count > 0);
        let n = self.temp.as_ref().map_or(0, |u| u.removable_count);
        card(pal)
            .child(heading("Claude 임시 파일", None, pal))
            .child(div().text_xs().font_family(s.prefs.term_font.clone()).child(dir.to_string_lossy().to_string()))
            .child(div().text_sm().child(summary))
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("temp-open").label("폴더 열기").small().on_click(move |_, _, _| {
                        let _ = ssm_core::open_path_in_os(&d1);
                    }))
                    .child(Button::new("temp-rescan").label("다시 계산").small().disabled(self.temp_busy).on_click(cx.listener(|this, _, _, cx| this.scan_temp(cx))))
                    .child(Button::new("temp-clean").danger().label("끝난 세션 비우기").small().disabled(!can_clean).on_click(cx.listener(move |_, _, window, cx| {
                        let view = cx.entity();
                        dialogs::confirm(window, cx, "임시 파일 비우기", &format!("끝난 세션 {n}개의 임시 파일을 지울까요?"), "비우기", true, move |window, cx| {
                            view.update(cx, |this, cx| this.clean_temp(window, cx));
                        });
                    }))),
            )
    }

    // ───────── 데이터 ─────────
    fn data(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let claude_dir = s.paths.claude_dir();
        let shared = self.shared.clone();
        let (s1, s2) = (shared.clone(), shared.clone());
        let cd = claude_dir.clone();
        let temp = self.temp_card(cx);
        let s = self.shared.read(cx);
        v_flex()
            .gap_3()
            .child(
                card(pal)
                    .child(heading("Claude 디렉토리", None, pal))
                    .child(div().text_xs().font_family(s.prefs.term_font.clone()).child(claude_dir.to_string_lossy().to_string()))
                    .child(h_flex().child(Button::new("cd-open").label("폴더 열기").small().on_click(move |_, _, _| {
                        let _ = ssm_core::open_path_in_os(&cd);
                    }))),
            )
            .child(
                card(pal)
                    .child(heading("메타데이터", None, pal))
                    .child(div().text_xs().text_color(pal.dim).child("세션 라벨 · 프로젝트 라벨 · 세션 제목을 파일 하나로 내보내거나 불러옵니다."))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("export").label("내보내기").small().on_click(move |_, window, cx| {
                                let home = dirs_home();
                                let rx = cx.prompt_for_new_path(&home, Some("claude-session-metadata.json"));
                                let s1 = s1.clone();
                                let handle = window.window_handle();
                                cx.spawn(async move |cx| {
                                    if let Ok(Ok(Some(p))) = rx.await {
                                        let r = s1.read_with(cx, |s, _| s.paths.export_metadata_to(&p));
                                        let msg = match r {
                                            Ok(()) => format!("내보냈습니다.\n{}", p.display()),
                                            Err(e) => e,
                                        };
                                        let _ = handle.update(cx, |_, window, cx| dialogs::alert(window, cx, &msg));
                                    }
                                })
                                .detach();
                            }))
                            .child(Button::new("import").label("가져오기").small().on_click(move |_, window, cx| {
                                let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("메타데이터 파일 선택".into()) });
                                let s2 = s2.clone();
                                let handle = window.window_handle();
                                cx.spawn(async move |cx| {
                                    let Ok(Ok(Some(p))) = rx.await else { return };
                                    let Some(p) = p.into_iter().next() else { return };
                                    let _ = handle.update(cx, move |_, window, cx| {
                                        let s2 = s2.clone();
                                        dialogs::confirm(window, cx, "메타데이터 가져오기", "지금 라벨·제목을 파일 내용으로 덮어씁니다. 계속할까요?", "덮어쓰기", true, move |window, cx| {
                                            let r = s2.update(cx, |s, cx| {
                                                let r = s.paths.import_metadata_from(&p);
                                                s.reload();
                                                cx.notify();
                                                r
                                            });
                                            match r {
                                                Ok(()) => dialogs::alert(window, cx, "가져왔습니다."),
                                                Err(e) => dialogs::alert(window, cx, &e),
                                            }
                                        });
                                    });
                                })
                                .detach();
                            })),
                    ),
            )
            .child(temp)
    }
}

/// 바이트를 KB·MB·GB 로
fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

mod v_flex_t {
    pub type VFlex = gpui_kit::Div;
}

fn step(shared: &Entity<Shared>, which: u8, d: f32, cx: &mut App) {
    shared.update(cx, |s, cx| {
        match which {
            0 => s.prefs.ui_size = (s.prefs.ui_size + d * 0.5).clamp(11.0, 18.0),
            1 => {
                s.prefs.term_size = (s.prefs.term_size + d).clamp(8.0, 28.0);
                s.size_rev += 1;
            }
            2 => s.prefs.line_height = ((s.prefs.line_height + d * 0.02) * 100.0).round() / 100.0,
            _ => s.prefs.letter_spacing = ((s.prefs.letter_spacing + d * 0.5) * 2.0).round() / 2.0,
        }
        s.prefs.line_height = s.prefs.line_height.clamp(1.0, 1.6);
        s.prefs.letter_spacing = s.prefs.letter_spacing.clamp(-1.0, 4.0);
        crate::theme::apply(s.theme, &s.prefs.ui_font, &s.prefs.term_font, s.prefs.ui_size, cx);
        cx.notify();
    });
    cx.refresh_windows();
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// 계정 로그인 창 (새 창에 `claude`, 사용자가 /login)
fn login(shared: &Entity<Shared>, account: &str, cx: &mut App) {
    let s = shared.read(cx);
    let Some(acc) = s.account(account).cloned() else { return };
    let cmd = s.paths.build_claude_command(&s.exe, None, None, false, &acc);
    let spec = LaunchSpec { program: cmd.program, args: cmd.args, cwd: None, env: cmd.env, env_remove: cmd.env_remove, account: Some(acc.name.clone()), session_id: None };
    crate::workspace::open_in_new_window(shared.clone(), spec, format!("로그인: {}", acc.name), cx);
}
