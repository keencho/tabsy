//! 테스트용 가짜 claude (Tabsy 를 끝까지 돌리는 테스트에서 진짜 claude 대신 씀).
//! `cargo build -p ssm-core --example fake_claude` → `target/debug/examples/fake_claude.exe`
//!
//! 하는 일 (모두 `TABSY_FAKE_LOG` 파일에 JSON 한 줄씩 기록):
//! - `--version`: 버전을 찍고 끝 (`TABSY_FAKE_VERSION`, 기본 2.1.333)
//! - `update`: `TABSY_FAKE_UPDATE_MS` 동안 걸리는 척. `TABSY_FAKE_UPDATE_BREAK=1` 이면
//!   바꿔 끼우다 실패한 것처럼 자기 claude.exe 를 `.old.*` 로 치워 claude.exe 를 없앰 (실제 사고 재현)
//! - `auth status`: 로그인 안 됨
//! - 그 밖(세션): 시작을 기록하고, `TABSY_FAKE_HOOK_MS` 뒤 Tabsy 에 SessionStart 를 보냄.
//!   입력 줄을 그대로 찍고, `title 글자` 는 터미널 제목을 바꾸고, `exit` 를 받으면 끝
use std::io::{BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn log(kind: &str, extra: serde_json::Value) {
    let Some(path) = env("TABSY_FAKE_LOG") else { return };
    let mut v = serde_json::json!({
        "t": now_ms() as u64,
        "pid": std::process::id(),
        "kind": kind,
        "args": std::env::args().skip(1).collect::<Vec<_>>(),
        "dau": env("DISABLE_AUTOUPDATER"),
        "pane": env("TABSY_PANE"),
        "cwd": std::env::current_dir().ok().map(|p| p.to_string_lossy().to_string()),
    });
    if let (Some(o), serde_json::Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    // 여러 프로세스가 같이 씀: 한 줄을 한 번에
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{v}\n").as_bytes());
    }
}

fn ms(k: &str, default: u64) -> Duration {
    Duration::from_millis(env(k).and_then(|v| v.parse().ok()).unwrap_or(default))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str).unwrap_or("");
    match first {
        "--version" => {
            log("version", serde_json::json!({}));
            println!("{} (Claude Code)", env("TABSY_FAKE_VERSION").unwrap_or_else(|| "2.1.333".into()));
        }
        "update" => {
            log("update-start", serde_json::json!({}));
            std::thread::sleep(ms("TABSY_FAKE_UPDATE_MS", 1500));
            if env("TABSY_FAKE_UPDATE_BREAK").as_deref() == Some("1") {
                // 업데이터가 claude.exe 를 비켜 둔 뒤 새것을 못 넣은 상태 (실제 사고)
                if let Ok(me) = std::env::current_exe() {
                    let old = me.with_file_name(format!("claude.exe.old.{}.{}", now_ms(), std::process::id()));
                    let r = std::fs::rename(&me, &old);
                    log("update-broke", serde_json::json!({ "ok": r.is_ok() }));
                }
            }
            log("update-end", serde_json::json!({}));
            println!("Successfully updated");
        }
        "auth" => println!("{{\"loggedIn\": false}}"),
        _ => session(&args),
    }
}

fn session(args: &[String]) {
    let sid = args.windows(2).find(|w| w[0] == "--resume" || w[0] == "--session-id").map(|w| w[1].clone()).unwrap_or_default();
    log("session-start", serde_json::json!({ "sid": sid }));
    println!("FAKE CLAUDE sid={sid} dau={}", env("DISABLE_AUTOUPDATER").unwrap_or_default());
    // Tabsy 의 hook 처럼 SessionStart 알림
    if let (Some(port), Some(pane)) = (env("TABSY_HOOK_PORT"), env("TABSY_PANE")) {
        let delay = ms("TABSY_FAKE_HOOK_MS", 800);
        let sid2 = sid.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let line = serde_json::json!({ "pane": pane, "event": "SessionStart", "data": { "session_id": sid2 } }).to_string();
            if let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap_or(0))) {
                let _ = s.write_all(format!("{line}\n").as_bytes());
                log("hook-sent", serde_json::json!({ "sid": sid2 }));
            }
        });
    }
    let stdin = std::io::stdin();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let line = line.trim().to_string();
        println!("echo: {line}");
        // `title 글자`: 진짜 claude 처럼 터미널 제목을 바꿈
        if let Some(t) = line.strip_prefix("title ") {
            print!("\x1b]0;{t}\x07");
            let _ = std::io::stdout().flush();
        }
        if line == "exit" {
            log("exit", serde_json::json!({ "sid": sid }));
            return;
        }
    }
}
