//! 마지막에 열려 있던 세션 (`~/.simple-claude-manager/open-sessions.json`, 옛 앱 v1.2.0 과 같은 형식).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths::{read_json, write_json_pretty, Paths};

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
        write_json_pretty(&self.open_sessions_file()?, &list)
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

    #[test]
    fn old_file_without_optional_keys() {
        let j = r#"[{"terminal_id":"t","session_id":"s","cwd":"C:\\x","args":[]}]"#;
        let v: Vec<OpenSessionEntry> = serde_json::from_str(j).unwrap();
        assert_eq!(v[0].session_id, "s");
        assert!(v[0].started_at.is_empty());
    }
}
