//! Claude Code hooks → 앱. Claude Code 가 hook 마다 `tabsy.exe --hook=<이벤트>` 를 아주 짧게 실행하고,
//! 이 프로세스는 stdin(JSON)을 앱의 로컬 포트로 넘기고 바로 끝난다. 화면에는 아무것도 안 띄우고, stdout 에도 안 씀
//! (UserPromptSubmit 등은 stdout 을 대화에 넣으므로).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 앱이 듣는 포트 / 이 pane 의 id (claude 를 띄울 때 환경 변수로 줌)
pub const ENV_PORT: &str = "TABSY_HOOK_PORT";
pub const ENV_PANE: &str = "TABSY_PANE";

/// 우리가 받는 hook 이벤트
pub const EVENTS: &[&str] = &["SessionStart", "UserPromptSubmit", "PreToolUse", "Notification", "PermissionRequest", "Stop", "SessionEnd"];

/// 도구를 쓸 때마다 오는 신호는 claude 를 기다리게 하지 않게 뒤에서 실행 (async)
const ASYNC_EVENTS: &[&str] = &["PreToolUse"];

/// `--hook=<이벤트>` 이면 Some
pub fn hook_arg() -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix("--hook=").map(str::to_string))
}

/// hook 프로세스 본체: stdin → 앱. 실패해도 조용히 끝냄 (claude 를 방해하지 않게)
pub fn run(event: &str) {
    let (Ok(port), Ok(pane)) = (std::env::var(ENV_PORT), std::env::var(ENV_PANE)) else { return };
    let Ok(port) = port.parse::<u16>() else { return };
    let mut input = String::new();
    let _ = std::io::stdin().take(4 * 1024 * 1024).read_to_string(&mut input);
    let data: serde_json::Value = serde_json::from_str(input.trim_start_matches('\u{feff}')).unwrap_or(serde_json::Value::Null);
    let line = serde_json::json!({ "pane": pane, "event": event, "data": data }).to_string();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    if let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
        let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
        let _ = s.write_all(line.as_bytes());
        let _ = s.write_all(b"\n");
    }
}

/// claude 에 `--settings` 로 붙일 설정 파일 내용 (hooks + 테마).
/// 테마를 여기 넣는 이유: Claude Code 는 `~/.claude/settings.json` 의 테마를 `~/.claude.json` 보다 먼저 쓰고,
/// `--settings` 는 그보다도 먼저라 사용자 파일을 안 고쳐도 된다
pub fn settings_json(exe: &Path, theme: &str) -> String {
    // bash·cmd 둘 다에서 되게 슬래시 경로 + 따옴표
    let exe = exe.to_string_lossy().replace('\\', "/");
    let mut hooks = serde_json::Map::new();
    for ev in EVENTS {
        let mut h = serde_json::json!({ "type": "command", "command": format!("\"{exe}\" --hook={ev}"), "timeout": 5 });
        if ASYNC_EVENTS.contains(ev) {
            h["async"] = serde_json::Value::Bool(true);
        }
        hooks.insert(ev.to_string(), serde_json::json!([{ "hooks": [h] }]));
    }
    serde_json::to_string_pretty(&serde_json::json!({ "theme": theme, "hooks": hooks })).unwrap_or_default()
}

/// 설정 파일을 앱 폴더에 씀 (exe 경로·테마가 바뀌었을 때만. 떠 있는 claude 가 읽는 중일 수 있어서 같으면 안 건드림)
pub fn write_settings(app_dir: &Path, theme: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = app_dir.join(ssm_core::profile_file_name("tabsy-hooks.json"));
    let text = settings_json(&exe, theme);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&path, text).ok()?;
    }
    Some(path)
}

/// 앱에서 받은 hook 한 건
#[derive(Debug, Clone)]
pub struct HookMsg {
    pub pane: String,
    pub event: String,
    pub data: serde_json::Value,
}

/// 줄 하나 해석
pub fn parse_line(line: &str) -> Option<HookMsg> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    Some(HookMsg { pane: v.get("pane")?.as_str()?.to_string(), event: v.get("event")?.as_str()?.to_string(), data: v.get("data").cloned().unwrap_or_default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_has_all_events_and_quoted_exe() {
        let j = settings_json(Path::new(r"C:\Program Files\Tabsy\tabsy.exe"), "dark");
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["theme"], "dark");
        for ev in EVENTS {
            let cmd = v["hooks"][ev][0]["hooks"][0]["command"].as_str().unwrap();
            assert_eq!(cmd, format!("\"C:/Program Files/Tabsy/tabsy.exe\" --hook={ev}"));
        }
    }

    #[test]
    fn parse() {
        let m = parse_line(r#"{"pane":"p1","event":"Stop","data":{"session_id":"s"}}"#).unwrap();
        assert_eq!((m.pane.as_str(), m.event.as_str()), ("p1", "Stop"));
        assert_eq!(m.data["session_id"], "s");
        assert!(parse_line("nope").is_none());
    }
}
