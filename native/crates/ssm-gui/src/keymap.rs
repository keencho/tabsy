//! 단축키 지도. 기본값 + 사용자가 바꾼 것(`native.json` 의 `keymap`).
//! 바꿀 수 있는 것만 바꾸고, 다른 기능·터미널·시스템 키와 겹치면 거부한다.

use std::collections::BTreeMap;

use gpui_kit::Keystroke;

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    /// 기본 키 ("Ctrl+Shift+T" 모양)
    pub def: &'static str,
    /// false 면 바꿀 수 없음 (표에 보여 주기만)
    pub editable: bool,
}

const fn a(id: &'static str, label: &'static str, group: &'static str, def: &'static str, editable: bool) -> Action {
    Action { id, label, group, def, editable }
}

pub const GROUPS: &[&str] = &["창·탭", "터미널"];

pub const ACTIONS: &[Action] = &[
    a("sidebar", "사이드바 접기·펴기", "창·탭", "Ctrl+Shift+E", true),
    a("palette", "커맨드 팔레트", "창·탭", "Ctrl+Shift+P", true),
    a("settings", "설정", "창·탭", "Ctrl+,", true),
    a("statusbar", "상태 바 켜기·끄기", "창·탭", "Ctrl+Shift+B", true),
    a("reopen", "닫은 탭 다시 열기", "창·탭", "Ctrl+Shift+T", true),
    a("closePane", "pane 닫기", "창·탭", "Ctrl+Shift+W", true),
    a("split", "같은 세션으로 분할", "창·탭", "Ctrl+Shift+5", true),
    a("splitOther", "다른 세션으로 분할", "창·탭", "Ctrl+Shift+Alt+5", true),
    a("zoom", "전체화면(줌)", "창·탭", "Ctrl+Shift+Enter", true),
    a("broadcast", "브로드캐스트 입력", "창·탭", "Ctrl+Alt+B", true),
    a("nextTab", "다음 탭", "창·탭", "Ctrl+Tab", false),
    a("prevTab", "이전 탭", "창·탭", "Ctrl+Shift+Tab", false),
    a("paneNext", "pane 이동", "창·탭", "Alt+← | Alt+→", false),
    a("paneResize", "구분선 옮기기", "창·탭", "Alt+Shift+← | Alt+Shift+→", false),
    a("find", "터미널 검색", "터미널", "Ctrl+F", false),
    a("copy", "복사 (선택 있을 때)", "터미널", "Ctrl+C", false),
    a("copy2", "복사", "터미널", "Ctrl+Shift+C | Ctrl+Insert", false),
    a("paste", "붙여넣기", "터미널", "Ctrl+V | Ctrl+Shift+V | Shift+Insert", false),
    a("newline", "줄바꿈", "터미널", "Shift+Enter | Ctrl+Enter", false),
    a("scroll", "스크롤", "터미널", "Shift+PageUp | Shift+PageDown", false),
    a("fontSize", "글자 크기", "터미널", "Ctrl+= | Ctrl+- | Ctrl+0", false),
];

/// 터미널·시스템이 쓰는 키 — 단축키로 못 씀
const RESERVED: &[(&str, &str)] = &[
    ("Ctrl+Shift+C", "복사"),
    ("Ctrl+Shift+V", "붙여넣기"),
    ("Ctrl+Insert", "복사"),
    ("Shift+Insert", "붙여넣기"),
    ("Ctrl+Enter", "줄바꿈"),
    ("Ctrl+=", "글자 크기"),
    ("Ctrl+-", "글자 크기"),
    ("Ctrl+0", "글자 크기"),
    ("Ctrl+Shift+=", "글자 크기"),
    ("Ctrl+Shift+-", "글자 크기"),
    ("Ctrl+Shift+0", "글자 크기"),
    ("Alt+F4", "창 닫기"),
    ("Alt+Enter", "Claude Code 줄바꿈"),
    ("Alt+←", "pane 이동"),
    ("Alt+→", "pane 이동"),
    ("Alt+Shift+←", "구분선 옮기기"),
    ("Alt+Shift+→", "구분선 옮기기"),
    ("Ctrl+Shift+Tab", "이전 탭"),
];

/// Shift 를 누르면 나오는 기호 → 원래 키 (US 배열)
fn unshift(c: char) -> char {
    const FROM: &str = "~!@#$%^&*()_+{}|:\"<>?";
    const TO: &str = "`1234567890-=[]\\;',./";
    FROM.chars().position(|x| x == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c)
}

fn key_name(key: &str) -> Option<String> {
    Some(match key {
        "shift" | "control" | "alt" | "platform" | "function" | "capslock" => return None,
        "enter" => "Enter".into(),
        "escape" => "Esc".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        k if k.chars().count() == 1 => {
            let c = k.chars().next().unwrap();
            unshift(c).to_uppercase().to_string()
        }
        k => {
            let mut c = k.chars();
            let first = c.next()?;
            first.to_uppercase().chain(c).collect()
        }
    })
}

/// 누른 키 → "Ctrl+Shift+T" 모양. 수정키만 눌렀으면 None
pub fn combo_of(k: &Keystroke) -> Option<String> {
    let key = key_name(&k.key)?;
    let m = k.modifiers;
    let mut s = String::new();
    if m.control {
        s.push_str("Ctrl+");
    }
    if m.shift {
        s.push_str("Shift+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    s.push_str(&key);
    Some(s)
}

/// 표시용으로 "Ctrl+Shift+=" → ["Ctrl", "Shift", "="]. 여러 키("A | B")는 alternatives 로 먼저 나눔
pub fn alternatives(combo: &str) -> Vec<&str> {
    combo.split(" | ").collect()
}

pub fn parts(combo: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = combo;
    while let Some(i) = rest.find('+') {
        if i == 0 {
            // 키 자체가 '+'
            break;
        }
        out.push(rest[..i].to_string());
        rest = &rest[i + 1..];
    }
    out.push(rest.to_string());
    out
}

fn action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// 지금 그 기능에 걸린 키
pub fn key_for(custom: &BTreeMap<String, String>, id: &str) -> String {
    match action(id) {
        Some(a) if a.editable => custom.get(id).cloned().unwrap_or_else(|| a.def.to_string()),
        Some(a) => a.def.to_string(),
        None => String::new(),
    }
}

/// 누른 키가 바꿀 수 있는 기능 중 어느 것인지
pub fn action_for(custom: &BTreeMap<String, String>, combo: &str) -> Option<&'static str> {
    ACTIONS.iter().filter(|a| a.editable).find(|a| key_for(custom, a.id) == combo).map(|a| a.id)
}

pub fn is_custom(custom: &BTreeMap<String, String>, id: &str) -> bool {
    custom.contains_key(id)
}

/// 바꾸기. 안 되면 이유를 돌려줌
pub fn set_key(custom: &mut BTreeMap<String, String>, id: &str, combo: &str) -> Result<(), String> {
    let Some(a) = action(id).filter(|a| a.editable) else { return Err("바꿀 수 없는 키입니다".into()) };
    let ctrl = combo.starts_with("Ctrl+");
    let alt = combo.contains("Alt+");
    if !ctrl && !alt {
        return Err("Ctrl 이나 Alt 를 같이 눌러 주세요. 그냥 누르는 키는 터미널 입력에 씁니다".into());
    }
    if ctrl && !alt && !combo.starts_with("Ctrl+Shift+") {
        let key = &combo["Ctrl+".len()..];
        if key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(format!("{combo} 는 터미널 제어 키(Claude Code 단축키)라 쓸 수 없습니다. Shift 나 Alt 를 같이 눌러 주세요"));
        }
    }
    if let Some((_, what)) = RESERVED.iter().find(|(k, _)| *k == combo) {
        return Err(format!("{combo} 는 {what}에 쓰는 키라 쓸 수 없습니다"));
    }
    if let Some(o) = ACTIONS.iter().find(|o| o.id != id && key_for(custom, o.id) == combo) {
        return Err(format!("이미 '{}' 에 쓰고 있습니다", o.label));
    }
    if combo == a.def {
        custom.remove(id);
    } else {
        custom.insert(id.to_string(), combo.to_string());
    }
    Ok(())
}

pub fn reset_key(custom: &mut BTreeMap<String, String>, id: &str) {
    custom.remove(id);
    // 원래 키를 다른 기능이 가져갔으면 그쪽도 원래대로
    if let Some(a) = action(id) {
        custom.retain(|_, v| v != a.def);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn combo_names() {
        assert_eq!(combo_of(&ks("alt-1")).as_deref(), Some("Alt+1"));
        assert_eq!(combo_of(&ks("ctrl-shift-t")).as_deref(), Some("Ctrl+Shift+T"));
        assert_eq!(combo_of(&ks("ctrl-shift-%")).as_deref(), Some("Ctrl+Shift+5"));
        assert_eq!(combo_of(&ks("ctrl-shift-alt-5")).as_deref(), Some("Ctrl+Shift+Alt+5"));
        assert_eq!(combo_of(&ks("ctrl-,")).as_deref(), Some("Ctrl+,"));
        assert_eq!(combo_of(&ks("shift-insert")).as_deref(), Some("Shift+Insert"));
        assert_eq!(combo_of(&ks("ctrl-shift-enter")).as_deref(), Some("Ctrl+Shift+Enter"));
    }

    #[test]
    fn set_and_lookup() {
        let mut c = BTreeMap::new();
        assert_eq!(action_for(&c, "Ctrl+Shift+E"), Some("sidebar"));
        set_key(&mut c, "sidebar", "Alt+1").unwrap();
        assert_eq!(action_for(&c, "Alt+1"), Some("sidebar"));
        assert_eq!(action_for(&c, "Ctrl+Shift+E"), None);
        assert!(set_key(&mut c, "palette", "Alt+1").is_err());
        assert!(set_key(&mut c, "palette", "Ctrl+K").is_err());
        assert!(set_key(&mut c, "palette", "K").is_err());
        assert!(set_key(&mut c, "palette", "Shift+Insert").is_err());
        assert!(set_key(&mut c, "nextTab", "Alt+2").is_err());
        // 기본값으로 되돌리면 저장 안 함
        set_key(&mut c, "sidebar", "Ctrl+Shift+E").unwrap();
        assert!(c.is_empty());
    }

    #[test]
    fn reset_frees_default() {
        let mut c = BTreeMap::new();
        set_key(&mut c, "sidebar", "Alt+1").unwrap();
        set_key(&mut c, "palette", "Ctrl+Shift+E").unwrap();
        reset_key(&mut c, "sidebar");
        assert!(c.is_empty());
    }

    #[test]
    fn parts_split() {
        assert_eq!(parts("Ctrl+Shift+="), vec!["Ctrl", "Shift", "="]);
        assert_eq!(parts("Alt+1"), vec!["Alt", "1"]);
        assert_eq!(alternatives("Ctrl+V | Shift+Insert"), vec!["Ctrl+V", "Shift+Insert"]);
        assert_eq!(parts("Ctrl+-"), vec!["Ctrl", "-"]);
    }
}
