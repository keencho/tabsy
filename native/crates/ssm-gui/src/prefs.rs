//! 새 앱 전용 설정 (`~/.simple-claude-manager/native.json`). 옛 config.json 은 건드리지 않음.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SidebarPos {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub sidebar_width: f32,
    pub sidebar_pos: SidebarPos,
    pub sidebar_hidden: bool,
    pub collapsed: BTreeSet<String>,
    /// 사이드바 프로젝트 순서 (노드 키). 없는 프로젝트는 뒤에 기본 순서로
    pub project_order: Vec<String>,
    /// 최상위 폴더 안 프로젝트 순서 {최상위 키: [자식 키]}
    pub child_order: BTreeMap<String, Vec<String>>,
    pub statusbar_visible: bool,
    /// 화면 글꼴 이름
    pub ui_font: String,
    /// 터미널 영문 글꼴
    pub term_font: String,
    /// 터미널 한글 글꼴 (대체 글꼴)
    pub ko_font: String,
    pub ui_size: f32,
    pub term_size: f32,
    pub line_height: f32,
    /// 터미널 자간 (칸 너비에 더하는 px)
    pub letter_spacing: f32,
    pub cursor_blink: bool,
    /// 프로그램이 정한 제목(OSC)을 탭 제목에 쓸지
    pub osc_titles: bool,
    /// 메인 창 위치·크기 [x, y, 너비, 높이] (최대화 상태면 되돌릴 때 크기)
    pub window: Option<[f32; 4]>,
    /// 세션을 기본적으로 새 창에서 열기
    pub open_new_window: bool,
    /// Claude Code 권한 모드 ("" = Claude 설정 따름). None = 아직 안 고름 (옛 '권한 무시' 값을 따름)
    pub permission_mode: Option<String>,
    /// 탭 상태 점 (끄면 뱃지·깜빡임도 꺼짐)
    pub notify_dots: bool,
    /// 작업 표시줄 뱃지 + 창 제목 숫자
    pub notify_badge: bool,
    /// 작업 표시줄 깜빡임
    pub notify_flash: bool,
    pub maximized: bool,
    /// 바꾼 단축키 (기능 id → "Alt+1"). 기본값은 keymap.rs
    pub keymap: BTreeMap<String, String>,
    /// Claude Code 를 ansi 테마로 (터미널 테마 색을 그대로 씀, 대신 diff 배경 없음). false 면 Claude 기본 dark/light
    pub claude_ansi: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            sidebar_width: 300.0,
            sidebar_pos: SidebarPos::Left,
            sidebar_hidden: false,
            collapsed: BTreeSet::new(),
            project_order: Vec::new(),
            child_order: BTreeMap::new(),
            statusbar_visible: true,
            ui_font: "Pretendard".into(),
            term_font: "Cascadia Code".into(),
            ko_font: "D2Coding".into(),
            ui_size: 14.0,
            term_size: 14.0,
            line_height: 1.2,
            letter_spacing: 0.0,
            cursor_blink: true,
            osc_titles: false,
            window: None,
            open_new_window: false,
            permission_mode: None,
            notify_dots: true,
            notify_badge: true,
            notify_flash: true,
            maximized: false,
            keymap: BTreeMap::new(),
            claude_ansi: false,
        }
    }
}

/// 앱에 묶어 둔 글꼴 (이름, 고정폭, 한글)
pub const BUNDLED_FONTS: &[(&str, bool, bool)] = &[
    ("Pretendard", false, true),
    ("D2Coding", true, true),
    ("NanumGothicCoding", true, true),
    ("Cascadia Code", true, false),
    ("JetBrains Mono", true, false),
    ("Fira Code", true, false),
    ("Geist Mono", true, false),
    ("IBM Plex Mono", true, false),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let p = Prefs { sidebar_width: 333.0, sidebar_pos: SidebarPos::Right, ..Default::default() };
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Prefs>(&s).unwrap(), p);
        assert_eq!(serde_json::from_str::<Prefs>("{}").unwrap(), Prefs::default());
        // egui 판이 남긴 모르는 키가 있어도 읽힘
        assert_eq!(serde_json::from_str::<Prefs>(r#"{"fonts":{},"zoom":1.0}"#).unwrap(), Prefs::default());
    }
}
