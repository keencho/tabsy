//! claude 실행 파일 찾기, 실행 명령 만들기, OS 로 경로 열기.

use crate::accounts::Account;
use crate::paths::Paths;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// Windows `CREATE_NO_WINDOW` 프로세스 생성 플래그.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// claude 실행 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeKind {
    /// 실행 파일(.exe 또는 유닉스 바이너리/스크립트)을 바로 실행.
    Direct,
    /// `.cmd`/`.bat` shim → `cmd.exe /c` 로 감싸야 함.
    CmdShim,
}

/// 찾은 claude 실행 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeExe {
    /// 찾은 전체 경로. PATH 에서 못 찾았으면 None (이름 `claude` 로 실행 시도).
    pub path: Option<PathBuf>,
    pub kind: ClaudeKind,
}

impl ClaudeExe {
    /// (program, 앞에 붙일 인자). claude 자체 인자는 이 뒤에 붙인다.
    ///
    /// - Direct: (`경로` 또는 `claude`, [])
    /// - CmdShim: (`cmd.exe`, [`/c`, `경로`]) — 경로에 공백이 있으면 cmd 인용 규칙 문제를 피하려고 `claude`
    pub fn command_prefix(&self) -> (String, Vec<String>) {
        match self.kind {
            ClaudeKind::Direct => (
                self.path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| "claude".into()),
                vec![],
            ),
            ClaudeKind::CmdShim => {
                let target = self
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .filter(|s| !s.contains(' '))
                    .unwrap_or_else(|| "claude".into());
                ("cmd.exe".into(), vec!["/c".into(), target])
            }
        }
    }
}

/// PATH(Windows 는 PATHEXT 순서)에서 claude 를 찾는다.
/// 못 찾으면 Windows 는 `cmd.exe /c claude`(원본 동작), 그 외는 `claude` 직접 실행으로 둔다.
pub fn find_claude() -> ClaudeExe {
    find_claude_in(
        std::env::var_os("PATH"),
        std::env::var("PATHEXT").ok(),
        cfg!(windows),
    )
}

/// `find_claude` 의 내부 구현 (테스트용으로 PATH/PATHEXT 주입).
pub fn find_claude_in(
    path_var: Option<OsString>,
    pathext: Option<String>,
    windows: bool,
) -> ClaudeExe {
    let dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if windows {
        let exts: Vec<String> = pathext
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        for dir in &dirs {
            for ext in &exts {
                let kind = match ext.as_str() {
                    ".exe" | ".com" => ClaudeKind::Direct,
                    ".cmd" | ".bat" => ClaudeKind::CmdShim,
                    _ => continue,
                };
                let cand = dir.join(format!("claude{}", ext));
                if cand.is_file() {
                    return ClaudeExe {
                        path: Some(cand),
                        kind,
                    };
                }
            }
        }
        ClaudeExe {
            path: None,
            kind: ClaudeKind::CmdShim,
        }
    } else {
        for dir in &dirs {
            let cand = dir.join("claude");
            if cand.is_file() {
                return ClaudeExe {
                    path: Some(cand),
                    kind: ClaudeKind::Direct,
                };
            }
        }
        ClaudeExe {
            path: None,
            kind: ClaudeKind::Direct,
        }
    }
}

/// 현재 프로세스 환경에서 자식에게 넘기면 안 되는 변수 이름들
/// (부모가 Claude Code 일 때 상속되는 `CLAUDE_CODE_*`, `CLAUDECODE`).
pub fn inherited_env_to_remove() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| is_inherited_claude_var(k))
        .collect()
}

fn is_inherited_claude_var(k: &str) -> bool {
    let u = k.to_ascii_uppercase();
    u == "CLAUDECODE" || u.starts_with("CLAUDE_CODE_")
}

/// claude 실행 명령 (PTY 에 그대로 넘기면 됨). cwd 는 앱이 정한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCommand {
    pub program: String,
    pub args: Vec<String>,
    /// 설정할 환경 변수 (`TERM`, 필요하면 `CLAUDE_CONFIG_DIR`).
    pub env: Vec<(String, String)>,
    /// 상속 환경에서 지워야 할 변수 이름.
    pub env_remove: Vec<String>,
}

impl ClaudeCommand {
    /// `std::process::Command` 로 바꾼다 (PTY 없이 실행할 때).
    pub fn to_std_command(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.program);
        c.args(&self.args);
        for k in &self.env_remove {
            c.env_remove(k);
        }
        for (k, v) in &self.env {
            c.env(k, v);
        }
        c
    }
}

/// claude 자체 인자 (원본 open_session 순서: `--resume sid`, `--model m`, `--dangerously-skip-permissions`).
pub fn claude_args(
    session_id: Option<&str>,
    model: Option<&str>,
    skip_permissions: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = session_id {
        args.push("--resume".to_string());
        args.push(sid.to_string());
    }
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    if skip_permissions {
        args.push("--dangerously-skip-permissions".to_string());
    }
    args
}

impl Paths {
    /// claude 실행 명령을 만든다. default 가 아닌 계정이면 config 폴더를 만들고
    /// `CLAUDE_CONFIG_DIR` 를 넣는다. 로그인용이면 `(None, None, false)`.
    pub fn build_claude_command(
        &self,
        claude: &ClaudeExe,
        session_id: Option<&str>,
        model: Option<&str>,
        skip_permissions: bool,
        account: &Account,
    ) -> ClaudeCommand {
        let (program, mut args) = claude.command_prefix();
        args.extend(claude_args(session_id, model, skip_permissions));
        let mut env = vec![("TERM".to_string(), "xterm-256color".to_string())];
        // 세션마다 스스로 업데이트하다 claude.exe 바꿔 끼우기가 부딪히지 않게 (업데이트는 앱이 한 번만)
        env.push((crate::claude_bin::NO_AUTO_UPDATE_ENV.0.to_string(), crate::claude_bin::NO_AUTO_UPDATE_ENV.1.to_string()));
        if let Some(dir) = self.account_config_dir(account) {
            let _ = fs::create_dir_all(&dir);
            env.push((
                "CLAUDE_CONFIG_DIR".to_string(),
                dir.to_string_lossy().to_string(),
            ));
        }
        ClaudeCommand {
            program,
            args,
            env,
            env_remove: inherited_env_to_remove(),
        }
    }
}

impl Paths {
    /// 계정의 Claude Code 전역 설정 파일 (`CLAUDE_CONFIG_DIR/.claude.json`, 기본 계정은 `~/.claude.json`).
    pub fn claude_global_config(&self, account: &Account) -> PathBuf {
        match self.account_config_dir(account) {
            Some(dir) => dir.join(".claude.json"),
            None => self.home.join(".claude.json"),
        }
    }

    /// Claude Code 테마를 `want` 로 맞춘다 (앱 테마가 라이트면 light-ansi, 다크면 dark-ansi).
    /// 테마는 settings 가 아니라 이 파일에만 있어서 실행 직전·앱 테마를 바꿀 때 고친다.
    /// (`auto` 는 Windows 에서 터미널 배경을 제대로 못 읽어 라이트에서도 다크로 그려져서 쓰지 않음)
    /// 파일이 없거나 이미 같으면 아무것도 안 함. 그 줄만 바꿔서 나머지 내용·순서는 그대로. 바꿨으면 Some(이전 테마).
    pub fn ensure_claude_theme(&self, account: &Account, want: &str) -> Option<String> {
        let path = self.claude_global_config(account);
        let text = fs::read_to_string(&path).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let old = v.get("theme").and_then(|t| t.as_str()).unwrap_or("").to_string();
        if old == want {
            return None;
        }
        let needle = format!("\"theme\": {}", serde_json::to_string(&old).ok()?);
        let new_text = if !old.is_empty() && text.matches(&needle).count() == 1 {
            text.replacen(&needle, &format!("\"theme\": {}", serde_json::to_string(want).ok()?), 1)
        } else {
            let mut v = v;
            v["theme"] = serde_json::Value::String(want.into());
            serde_json::to_string_pretty(&v).ok()?
        };
        // 다른 프로그램이 읽는 중에 반쯤 쓴 파일을 보지 않게: 옆에 쓰고 바꿔치기
        let tmp = path.with_extension("json.tabsy-tmp");
        fs::write(&tmp, new_text).ok()?;
        fs::rename(&tmp, &path).ok()?;
        Some(old)
    }
}

/// 파일/폴더를 OS 기본 프로그램(탐색기 등)으로 연다.
pub fn open_path_in_os(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    #[test]
    fn ensure_claude_theme_changes_only_theme_line() {
        let t = TempHome::new();
        let paths = Paths::new(&t.dir);
        let acc = Account::default_account();
        let file = t.dir.join(".claude.json");
        let before = "{\n  \"numStartups\": 3,\n  \"theme\": \"dark-ansi\",\n  \"zeta\": {\"theme\": \"x\"}\n}";
        fs::write(&file, before).unwrap();
        assert_eq!(paths.ensure_claude_theme(&acc, "light-ansi").as_deref(), Some("dark-ansi"));
        let after = fs::read_to_string(&file).unwrap();
        assert_eq!(after, before.replace("\"theme\": \"dark-ansi\"", "\"theme\": \"light-ansi\""));
        // 두 번째는 그대로
        assert_eq!(paths.ensure_claude_theme(&acc, "light-ansi"), None);
        // 파일 없으면 아무것도 안 함
        fs::remove_file(&file).unwrap();
        assert_eq!(paths.ensure_claude_theme(&acc, "dark-ansi"), None);
        assert!(!file.exists());
    }

    #[test]
    fn find_claude_prefers_pathext_order() {
        let t = TempHome::new();
        let a = t.dir.join("a");
        let b = t.dir.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("claude"), b"").unwrap(); // 확장자 없는 sh 스크립트 (Windows 에선 무시)
        fs::write(a.join("claude.cmd"), b"").unwrap();
        fs::write(b.join("claude.exe"), b"").unwrap();
        let path = std::env::join_paths([&a, &b]).unwrap();

        let e = find_claude_in(Some(path.clone()), Some(".COM;.EXE;.BAT;.CMD".into()), true);
        assert_eq!(e.kind, ClaudeKind::CmdShim);
        assert_eq!(e.path.as_deref(), Some(a.join("claude.cmd").as_path()));

        let path_b_first = std::env::join_paths([&b, &a]).unwrap();
        let e = find_claude_in(Some(path_b_first), None, true);
        assert_eq!(e.kind, ClaudeKind::Direct);
        assert_eq!(e.command_prefix().1.len(), 0);

        let e = find_claude_in(None, None, true);
        assert_eq!(
            e.command_prefix(),
            ("cmd.exe".into(), vec!["/c".into(), "claude".into()])
        );

        let e = find_claude_in(Some(path), None, false);
        assert_eq!(e.path.as_deref(), Some(a.join("claude").as_path()));
    }

    #[test]
    fn build_command_order_and_env() {
        let t = TempHome::new();
        let p = t.paths();
        let exe = ClaudeExe {
            path: None,
            kind: ClaudeKind::CmdShim,
        };
        let c = p.build_claude_command(
            &exe,
            Some("sid"),
            Some("opus"),
            true,
            &Account::default_account(),
        );
        assert_eq!(c.program, "cmd.exe");
        assert_eq!(
            c.args,
            vec![
                "/c",
                "claude",
                "--resume",
                "sid",
                "--model",
                "opus",
                "--dangerously-skip-permissions"
            ]
        );
        assert!(c.env.iter().all(|(k, _)| k != "CLAUDE_CONFIG_DIR"));
        assert!(c.env.contains(&("TERM".into(), "xterm-256color".into())));

        let work = Account::named("work");
        let c = p.build_claude_command(&exe, None, Some("  "), false, &work);
        assert_eq!(c.args, vec!["/c", "claude"]);
        let dir = t.dir.join(".claude-accounts").join("work");
        assert!(dir.is_dir());
        assert!(c.env.contains(&(
            "CLAUDE_CONFIG_DIR".into(),
            dir.to_string_lossy().to_string()
        )));
    }

    #[test]
    fn every_session_command_disables_auto_update() {
        let t = TempHome::new();
        let p = t.paths();
        let exe = ClaudeExe { path: None, kind: ClaudeKind::Direct };
        for acc in [Account::default_account(), Account::named("work")] {
            let c = p.build_claude_command(&exe, Some("s"), None, false, &acc);
            assert!(c.env.contains(&("DISABLE_AUTOUPDATER".into(), "1".into())), "{:?}", c.env);
            // 실제로 띄우는 Command 에도
            let std = c.to_std_command();
            assert!(std.get_envs().any(|(k, v)| k == "DISABLE_AUTOUPDATER" && v.is_some_and(|v| v == "1")));
        }
        // claude update 까지 막는 변수는 쓰지 않음
        let c = p.build_claude_command(&exe, None, None, false, &Account::default_account());
        assert!(c.env.iter().all(|(k, _)| k != "DISABLE_UPDATES"));
    }

    #[test]
    fn inherited_var_names() {
        assert!(is_inherited_claude_var("CLAUDECODE"));
        assert!(is_inherited_claude_var("CLAUDE_CODE_ENTRYPOINT"));
        assert!(!is_inherited_claude_var("CLAUDE_CONFIG_DIR"));
    }
}
