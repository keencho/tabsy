//! 마지막에 열려 있던 세션 (`~/.simple-claude-manager/open-sessions.json`, 옛 앱 v1.2.0 과 같은 형식).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths::{read_json, write_json_atomic, Paths};

/// `open-layout.json` 형식 버전
pub const LAYOUT_VERSION: u32 = 1;

/// 마지막에 열려 있던 창·탭·분할 배치 (`~/.simple-claude-manager/open-layout.json`).
/// `open-sessions.json` 은 옛 앱 호환용으로 계속 쓰고(탭 순서로 정렬), 복원은 이 파일을 먼저 본다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenLayout {
    pub version: u32,
    /// 메인 창이 맨 앞, 나머지는 만든 순서
    pub windows: Vec<WindowLayout>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowLayout {
    pub is_main: bool,
    /// [x, y, 너비, 높이] (논리 픽셀). 메인 창은 native.json 의 창 위치를 쓰므로 비어 있어도 됨
    #[serde(default)]
    pub bounds: Option<[f32; 4]>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub active_tab: usize,
    pub tabs: Vec<TabLayout>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabLayout {
    /// 왼쪽 → 오른쪽
    pub panes: Vec<OpenSessionEntry>,
    /// 왼쪽 → 오른쪽 너비 비율 (합 1)
    #[serde(default)]
    pub ratios: Vec<f32>,
    #[serde(default)]
    pub focused: usize,
    #[serde(default)]
    pub zoomed: Option<usize>,
    #[serde(default)]
    pub broadcast: bool,
}

impl OpenLayout {
    /// 옛 형식(세션 목록)만 있을 때: 메인 창 하나에 세션마다 탭 하나, 마지막 탭이 활성 (예전 동작과 같음)
    pub fn from_entries(entries: Vec<OpenSessionEntry>) -> Self {
        let tabs: Vec<TabLayout> = entries.into_iter().map(|e| TabLayout { panes: vec![e], ratios: vec![1.0], focused: 0, zoomed: None, broadcast: false }).collect();
        let active_tab = tabs.len().saturating_sub(1);
        Self { version: LAYOUT_VERSION, windows: vec![WindowLayout { is_main: true, bounds: None, maximized: false, active_tab, tabs }] }
    }

    /// 탭 순서대로 펼친 세션 목록 (창 → 탭 → 왼쪽 pane 부터). 복원 실행 순서이자 open-sessions.json 내용
    pub fn entries(&self) -> Vec<&OpenSessionEntry> {
        self.windows.iter().flat_map(|w| w.tabs.iter().flat_map(|t| t.panes.iter())).collect()
    }

    /// 복원 전에 정리: 세션 id 가 없거나 `keep` 이 false 인 pane(대화 파일이 없는 등)은 빼고,
    /// 빈 탭·빈 보조 창은 없애고, 비율·포커스·확대·활성 탭 번호를 남은 것에 맞춘다.
    /// 메인 창은 탭이 없어도 남긴다 (다른 창이 있는데 메인이 없으면 맨 앞 창을 메인으로).
    /// 같은 세션이 여러 번 있어도 그대로 둔다 ("같은 세션으로 분할"을 쓴 그대로 복원).
    pub fn sanitize(mut self, mut keep: impl FnMut(&OpenSessionEntry) -> bool) -> Self {
        for w in &mut self.windows {
            let old_active = w.active_tab;
            let mut new_active = None;
            let mut tabs = Vec::new();
            for (ti, mut t) in std::mem::take(&mut w.tabs).into_iter().enumerate() {
                let n = t.panes.len();
                let ratios_ok = t.ratios.len() == n && t.ratios.iter().all(|r| r.is_finite() && *r > 0.0);
                let old_focused = t.focused;
                let old_zoomed = t.zoomed;
                let mut panes = Vec::new();
                let mut ratios = Vec::new();
                let (mut focused, mut zoomed) = (None, None);
                for (pi, e) in std::mem::take(&mut t.panes).into_iter().enumerate() {
                    if e.session_id.is_empty() || !keep(&e) {
                        continue;
                    }
                    if pi == old_focused {
                        focused = Some(panes.len());
                    }
                    if Some(pi) == old_zoomed {
                        zoomed = Some(panes.len());
                    }
                    ratios.push(if ratios_ok { t.ratios[pi] } else { 1.0 });
                    panes.push(e);
                }
                if panes.is_empty() {
                    continue;
                }
                let sum: f32 = ratios.iter().sum();
                t.ratios = ratios.iter().map(|r| r / sum).collect();
                t.focused = focused.unwrap_or(0).min(panes.len() - 1);
                t.zoomed = zoomed.filter(|_| panes.len() > 1);
                t.panes = panes;
                if ti == old_active {
                    new_active = Some(tabs.len());
                }
                tabs.push(t);
            }
            // 활성 탭이 빠졌으면 그 자리 근처(앞 탭)로
            w.active_tab = new_active.unwrap_or_else(|| tabs.len().saturating_sub(1).min(old_active)).min(tabs.len().saturating_sub(1));
            w.tabs = tabs;
        }
        if !self.windows.iter().any(|w| w.is_main) {
            if let Some(w) = self.windows.first_mut() {
                w.is_main = true;
            }
        }
        // 메인은 하나만, 맨 앞으로
        let mut main_seen = false;
        for w in &mut self.windows {
            if w.is_main && main_seen {
                w.is_main = false;
            }
            main_seen |= w.is_main;
        }
        self.windows.sort_by_key(|w| !w.is_main);
        self.windows.retain(|w| w.is_main || !w.tabs.is_empty());
        self.version = LAYOUT_VERSION;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenSessionEntry {
    pub terminal_id: String,
    pub session_id: String,
    pub cwd: String,
    /// --resume / --session-id 를 뺀 claude 인자
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub account_name: String,
    #[serde(default)]
    pub started_at: String,
}

/// 인자에서 --resume X / --session-id X 를 떼어 (세션 id, 나머지)
pub fn split_session_args(args: &[String]) -> (Option<String>, Vec<String>) {
    let mut id = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--resume" || a == "--session-id" {
            if let Some(v) = it.next() {
                id = Some(v.clone());
            }
        } else {
            rest.push(a.clone());
        }
    }
    (id, rest)
}

impl Paths {
    pub fn open_sessions_file(&self) -> Result<PathBuf, String> {
        Ok(self.app_dir()?.join(crate::paths::profile_file_name("open-sessions.json")))
    }

    pub fn load_open_sessions(&self) -> Vec<OpenSessionEntry> {
        self.open_sessions_file().ok().and_then(|p| read_json(&p)).unwrap_or_default()
    }

    pub fn save_open_sessions(&self, list: &[OpenSessionEntry]) -> Result<(), String> {
        write_json_atomic(&self.open_sessions_file()?, &list)
    }

    pub fn open_layout_file(&self) -> Result<PathBuf, String> {
        Ok(self.app_dir()?.join(crate::paths::profile_file_name("open-layout.json")))
    }

    /// 배치 파일. 없거나 깨졌거나 모르는 버전이면 None (그때는 open-sessions.json 으로)
    pub fn load_open_layout(&self) -> Option<OpenLayout> {
        let l: OpenLayout = self.open_layout_file().ok().and_then(|p| read_json(&p))?;
        (l.version == LAYOUT_VERSION).then_some(l)
    }

    /// 배치와 (탭 순서로 정렬한) 세션 목록을 같이 저장
    pub fn save_open_layout(&self, layout: &OpenLayout) -> Result<(), String> {
        write_json_atomic(&self.open_layout_file()?, layout)?;
        let list: Vec<&OpenSessionEntry> = layout.entries();
        write_json_atomic(&self.open_sessions_file()?, &list)
    }

    /// 지난번 배치: 배치 파일이 있으면 그것, 없으면 옛 세션 목록을 탭 하나씩으로.
    /// 단, 옛 목록이 배치 파일보다 새로 쓰였으면(옛 앱을 잠깐 썼다든지) 옛 목록을 따른다.
    pub fn load_last_layout(&self) -> OpenLayout {
        let modified = |r: Result<PathBuf, String>| r.ok().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
        let layout = self.load_open_layout();
        let legacy_newer = match (modified(self.open_layout_file()), modified(self.open_sessions_file())) {
            (Some(l), Some(s)) => s > l + std::time::Duration::from_secs(2),
            _ => false,
        };
        match layout {
            Some(l) if !legacy_newer => l,
            _ => OpenLayout::from_entries(self.load_open_sessions()),
        }
    }

    /// 세션 jsonl 위치 (모든 계정의 projects 폴더에서 찾음)
    pub fn find_session_jsonl(&self, session_id: &str) -> Option<(PathBuf, String)> {
        let name = format!("{session_id}.jsonl");
        for (account, dir) in self.all_projects_dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path().join(&name);
                if p.is_file() {
                    return Some((p, account));
                }
            }
        }
        None
    }

    pub fn session_jsonl_exists(&self, session_id: &str) -> bool {
        self.find_session_jsonl(session_id).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_args() {
        let a: Vec<String> = ["--resume", "abc", "--model", "opus"].map(String::from).to_vec();
        assert_eq!(split_session_args(&a), (Some("abc".into()), vec!["--model".into(), "opus".into()]));
        let b: Vec<String> = ["--session-id", "x"].map(String::from).to_vec();
        assert_eq!(split_session_args(&b), (Some("x".into()), vec![]));
    }

    fn e(sid: &str) -> OpenSessionEntry {
        OpenSessionEntry { terminal_id: format!("t-{sid}"), session_id: sid.into(), cwd: "C:\\p".into(), args: vec![], env: HashMap::new(), title: sid.into(), account_name: String::new(), started_at: String::new() }
    }

    fn tab(sids: &[&str], ratios: &[f32], focused: usize) -> TabLayout {
        TabLayout { panes: sids.iter().map(|s| e(s)).collect(), ratios: ratios.to_vec(), focused, zoomed: None, broadcast: false }
    }

    fn sids(l: &OpenLayout) -> Vec<Vec<Vec<String>>> {
        l.windows.iter().map(|w| w.tabs.iter().map(|t| t.panes.iter().map(|p| p.session_id.clone()).collect()).collect()).collect()
    }

    fn sample() -> OpenLayout {
        OpenLayout {
            version: LAYOUT_VERSION,
            windows: vec![
                WindowLayout { is_main: true, bounds: None, maximized: true, active_tab: 1, tabs: vec![tab(&["a"], &[1.0], 0), tab(&["b", "c", "d"], &[0.2, 0.3, 0.5], 2), tab(&["e"], &[1.0], 0)] },
                WindowLayout { is_main: false, bounds: Some([10.0, 20.0, 800.0, 600.0]), maximized: false, active_tab: 0, tabs: vec![tab(&["f"], &[1.0], 0), tab(&["g"], &[1.0], 0)] },
            ],
        }
    }

    #[test]
    fn layout_entries_in_tab_order() {
        let l = sample();
        let order: Vec<&str> = l.entries().iter().map(|e| e.session_id.as_str()).collect();
        assert_eq!(order, ["a", "b", "c", "d", "e", "f", "g"]);
    }

    #[test]
    fn sanitize_keeps_everything_when_all_valid() {
        let l = sample().sanitize(|_| true);
        assert_eq!(l, sample());
    }

    #[test]
    fn sanitize_drops_missing_pane_and_rescales_ratios() {
        // 가운데 c 가 빠지면 b:d = 0.2:0.5 → 합 1 로, 포커스(d)는 새 번호 1 로
        let l = sample().sanitize(|e| e.session_id != "c");
        let t = &l.windows[0].tabs[1];
        assert_eq!(sids(&l)[0][1], ["b", "d"]);
        assert!((t.ratios[0] - 0.2 / 0.7).abs() < 1e-5 && (t.ratios[1] - 0.5 / 0.7).abs() < 1e-5);
        assert_eq!(t.focused, 1);
    }

    #[test]
    fn sanitize_focus_on_dropped_pane_goes_to_first() {
        let l = sample().sanitize(|e| e.session_id != "d");
        assert_eq!(l.windows[0].tabs[1].focused, 0);
    }

    #[test]
    fn sanitize_drops_empty_tab_and_moves_active() {
        // 활성 탭(1) 전체가 빠짐 → 탭 [a, e], 활성은 앞 탭 근처
        let l = sample().sanitize(|e| !["b", "c", "d"].contains(&e.session_id.as_str()));
        assert_eq!(sids(&l)[0], vec![vec!["a".to_string()], vec!["e".to_string()]]);
        assert_eq!(l.windows[0].active_tab, 1);
        // 활성 탭 뒤 탭이 빠지면 활성 번호는 그대로 같은 탭
        let l = sample().sanitize(|e| e.session_id != "a");
        assert_eq!(sids(&l)[0][l.windows[0].active_tab], ["b", "c", "d"]);
    }

    #[test]
    fn sanitize_removes_empty_secondary_window_keeps_main() {
        let l = sample().sanitize(|e| !["f", "g"].contains(&e.session_id.as_str()));
        assert_eq!(l.windows.len(), 1);
        let l = sample().sanitize(|e| ["f"].contains(&e.session_id.as_str()));
        assert_eq!(l.windows.len(), 2);
        assert!(l.windows[0].is_main && l.windows[0].tabs.is_empty());
        assert_eq!(l.windows[0].active_tab, 0);
    }

    #[test]
    fn sanitize_keeps_same_session_split_and_drops_non_session_panes() {
        // 같은 세션으로 분할한 탭은 그대로
        let mut l = sample();
        l.windows[0].tabs[1].panes[2].session_id = "b".into();
        let l = l.sanitize(|_| true);
        assert_eq!(sids(&l)[0][1], ["b", "c", "b"]);
        // 세션 id 가 없는 pane(cmd 셸 등)은 뺌, 비율은 남은 것끼리
        let mut l = sample();
        l.windows[0].tabs[1].panes[0].session_id = String::new();
        let l = l.sanitize(|_| true);
        assert_eq!(sids(&l)[0][1], ["c", "d"]);
        let r = &l.windows[0].tabs[1].ratios;
        assert!((r[0] - 0.375).abs() < 1e-5 && (r[1] - 0.625).abs() < 1e-5, "{r:?}");
    }

    #[test]
    fn sanitize_fixes_bad_numbers() {
        let mut l = sample();
        l.windows[0].active_tab = 99;
        l.windows[0].tabs[1].ratios = vec![f32::NAN, 0.0];
        l.windows[0].tabs[1].focused = 7;
        l.windows[0].tabs[1].zoomed = Some(9);
        let l = l.sanitize(|_| true);
        let w = &l.windows[0];
        assert_eq!(w.active_tab, 2);
        let t = &w.tabs[1];
        assert_eq!(t.ratios.len(), 3);
        assert!(t.ratios.iter().all(|r| (r - 1.0 / 3.0).abs() < 1e-5));
        assert_eq!(t.focused, 0);
        assert_eq!(t.zoomed, None);
    }

    #[test]
    fn sanitize_zoom_follows_pane_and_clears_when_single() {
        let mut l = sample();
        l.windows[0].tabs[1].zoomed = Some(2);
        let z = l.clone().sanitize(|e| e.session_id != "b");
        assert_eq!(z.windows[0].tabs[1].zoomed, Some(1));
        let z = l.sanitize(|e| e.session_id != "b" && e.session_id != "c");
        assert_eq!(z.windows[0].tabs[1].panes.len(), 1);
        assert_eq!(z.windows[0].tabs[1].zoomed, None);
    }

    #[test]
    fn sanitize_promotes_main_when_missing() {
        let mut l = sample();
        l.windows[0].is_main = false;
        l.windows.swap(0, 1);
        let l = l.sanitize(|_| true);
        assert!(l.windows[0].is_main);
        assert_eq!(l.windows.iter().filter(|w| w.is_main).count(), 1);
        // 메인이 둘이면 앞의 것만
        let mut l = sample();
        l.windows[1].is_main = true;
        let l = l.sanitize(|_| true);
        assert_eq!(l.windows.iter().filter(|w| w.is_main).count(), 1);
        assert_eq!(sids(&l)[0][0], ["a"]);
    }

    #[test]
    fn from_entries_one_tab_each_last_active() {
        let l = OpenLayout::from_entries(vec![e("x"), e("y")]);
        assert_eq!(sids(&l), vec![vec![vec!["x".to_string()], vec!["y".to_string()]]]);
        assert_eq!(l.windows[0].active_tab, 1);
        assert_eq!(OpenLayout::from_entries(vec![]).windows[0].active_tab, 0);
    }

    #[test]
    fn layout_save_load_roundtrip_and_legacy_file() {
        let t = crate::paths::test_util::TempHome::new();
        let p = t.paths();
        assert_eq!(p.load_open_layout(), None);
        let l = sample();
        p.save_open_layout(&l).unwrap();
        assert_eq!(p.load_open_layout(), Some(l.clone()));
        assert_eq!(p.load_last_layout(), l);
        // 옛 목록도 탭 순서로 같이 씀
        let legacy: Vec<String> = p.load_open_sessions().into_iter().map(|e| e.session_id).collect();
        assert_eq!(legacy, ["a", "b", "c", "d", "e", "f", "g"]);
        // 임시 파일이 남지 않음
        let leftovers: Vec<_> = std::fs::read_dir(p.app_dir().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".tmp")).collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn broken_or_unknown_layout_falls_back_to_legacy_list() {
        let t = crate::paths::test_util::TempHome::new();
        let p = t.paths();
        p.save_open_sessions(&[e("x"), e("y")]).unwrap();
        std::fs::write(p.open_layout_file().unwrap(), "{ 깨진").unwrap();
        assert_eq!(p.load_last_layout(), OpenLayout::from_entries(vec![e("x"), e("y")]));
        let mut l = sample();
        l.version = 99;
        std::fs::write(p.open_layout_file().unwrap(), serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(p.load_open_layout(), None);
    }

    #[test]
    fn legacy_list_written_later_wins() {
        let t = crate::paths::test_util::TempHome::new();
        let p = t.paths();
        p.save_open_layout(&sample()).unwrap();
        // 배치 파일을 옛날로 돌려 둠 → 옛 목록이 더 새것
        let f = std::fs::File::options().write(true).open(p.open_layout_file().unwrap()).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        drop(f);
        let l = p.load_last_layout();
        assert_eq!(l.windows.len(), 1);
        assert_eq!(l.windows[0].tabs.len(), 7);
    }

    #[test]
    fn old_file_without_optional_keys() {
        let j = r#"[{"terminal_id":"t","session_id":"s","cwd":"C:\\x","args":[]}]"#;
        let v: Vec<OpenSessionEntry> = serde_json::from_str(j).unwrap();
        assert_eq!(v[0].session_id, "s");
        assert!(v[0].started_at.is_empty());
    }
}
