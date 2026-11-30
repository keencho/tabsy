//! Claude 구성 보기 (훅 · 플러그인 · 스킬 · MCP · 기타). 보기 전용.
//! 설정 → "Claude 구성" 은 전역만, 사이드바 프로젝트 우클릭 → "이 프로젝트 구성" 은 전역 + 레포.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, Sizable, StyledExt, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssm_core::{CfgItem, CfgKind};

use crate::shared::Shared;

const TABS: &[(CfgKind, &str)] = &[(CfgKind::Hook, "훅"), (CfgKind::Plugin, "플러그인"), (CfgKind::Skill, "스킬"), (CfgKind::Mcp, "MCP"), (CfgKind::Other, "기타")];

pub struct ClaudeConfigView {
    shared: Entity<Shared>,
    /// None = 전역만
    project: Option<PathBuf>,
    tab: CfgKind,
    items: Option<Vec<CfgItem>>,
    loading: bool,
    _sub: Subscription,
}

impl ClaudeConfigView {
    pub fn new(shared: Entity<Shared>, project: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&shared, |_, _, cx| cx.notify());
        let mut v = Self { shared, project, tab: CfgKind::Hook, items: None, loading: false, _sub: sub };
        v.load(cx);
        v
    }

    /// 파일을 다시 읽음 (백그라운드)
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let paths = self.shared.read(cx).paths.clone();
        let project = self.project.clone();
        let task = cx.background_executor().spawn(async move { ssm_core::claude_config::collect(&paths.home, &paths.claude_dir(), project.as_deref()) });
        cx.spawn(async move |this, cx| {
            let items = task.await;
            let _ = this.update(cx, |this, cx| {
                this.items = Some(items);
                this.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ClaudeConfigView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.shared.read(cx);
        let pal = s.pal;
        let mono = s.prefs.term_font.clone();
        let items = self.items.clone().unwrap_or_default();
        let count = |k: CfgKind| items.iter().filter(|i| i.kind == k).count();

        let mut tabs = h_flex().gap_1();
        for (k, name) in TABS {
            let (k, active) = (*k, self.tab == *k);
            tabs = tabs.child(
                h_flex()
                    .id(*name)
                    .px_2p5()
                    .py_1()
                    .gap_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .bg(if active { pal.accent.opacity(0.18) } else { transparent_black() })
                    .text_color(if active { pal.fg } else { pal.dim })
                    .hover(|st| st.bg(pal.raised).text_color(pal.fg))
                    .child(*name)
                    .child(div().text_xs().text_color(pal.dim).child(count(k).to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = k;
                        cx.notify();
                    })),
            );
        }
        let top = h_flex()
            .gap_2()
            .child(tabs)
            .child(div().flex_1())
            .child(Button::new("cfg-reload").label(if self.loading { "읽는 중…" } else { "다시 읽기" }).small().ghost().on_click(cx.listener(|this, _, _, cx| this.load(cx))));

        let mut list = v_flex().gap_1();
        let shown: Vec<&CfgItem> = items.iter().filter(|i| i.kind == self.tab).collect();
        if shown.is_empty() && !self.loading {
            list = list.child(div().py_6().text_sm().text_color(pal.dim).child("없음"));
        }
        for (n, it) in shown.into_iter().enumerate() {
            let path = it.path.clone();
            let detail_mono = matches!(it.kind, CfgKind::Hook | CfgKind::Mcp);
            list = list.child(
                v_flex()
                    .id(("cfg", n))
                    .px_3()
                    .py_2()
                    .gap_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.raised)
                    .when(it.off, |e| e.opacity(0.5))
                    .when(path.is_some(), |e| e.cursor_pointer().hover(|st| st.border_color(pal.accent.opacity(0.6))))
                    .on_click(move |_, _, _| {
                        if let Some(p) = &path {
                            let _ = ssm_core::open_path_in_os(p);
                        }
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_sm().font_semibold().min_w_0().truncate().child(it.name.clone()))
                            .child(div().flex_1())
                            .when(it.off, |e| e.child(div().text_xs().text_color(pal.dim).child("꺼짐")))
                            .child(div().flex_none().px_1p5().rounded_sm().bg(pal.hover).text_xs().text_color(pal.dim).child(it.source.clone())),
                    )
                    .when(!it.detail.is_empty(), |e| {
                        e.child(div().text_xs().text_color(pal.dim).whitespace_normal().when(detail_mono, |d| d.font_family(mono.clone())).child(it.detail.clone()))
                    }),
            );
        }
        v_flex().gap_3().child(top).child(list)
    }
}

/// 사이드바 프로젝트 우클릭 → 이 프로젝트 구성
pub fn open_for_project(shared: Entity<Shared>, project: PathBuf, window: &mut Window, cx: &mut App) {
    let title = format!("구성 · {}", crate::util::last_segment(&project.to_string_lossy()));
    let view = cx.new(|cx| ClaudeConfigView::new(shared, Some(project), cx));
    window.open_dialog(cx, move |dialog, window, _| {
        let h = (f32::from(window.bounds().size.height) - 160.0).clamp(380.0, 720.0);
        dialog.w(px(860.0)).margin_top(px(40.0)).title(title.clone()).child(div().id("cfg-body").h(px(h)).overflow_y_scroll().child(view.clone()))
    });
}
