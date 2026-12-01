//! 계정 (CLAUDE_CONFIG_DIR 기반 다중 계정), 라벨/세션 → 계정 매핑, `claude auth status`.

use crate::launch::{find_claude, inherited_env_to_remove};
use crate::paths::{read_json, write_json_pretty, Paths};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// 기본 계정 이름 (`~/.claude` 사용).
pub const DEFAULT_ACCOUNT_NAME: &str = "default";

/// `accounts.json` 의 항목.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    /// None = 기본 규칙 (default 는 `~/.claude`, 그 외 `~/.claude-accounts/{name}`)
    #[serde(default)]
    pub config_dir: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    /// `claude auth status` 로 갱신되는 캐시
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub subscription: Option<String>,
    #[serde(default)]
    pub org_name: Option<String>,
    #[serde(default)]
    pub logged_in: bool,
}

impl Account {
    /// 기본 계정 값.
    pub fn default_account() -> Self {
        Self::named(DEFAULT_ACCOUNT_NAME)
    }

    /// 이름만 있는 빈 계정.
    pub fn named(name: &str) -> Self {
        Account {
            name: name.to_string(),
            config_dir: None,
            alias: None,
            email: None,
            subscription: None,
            org_name: None,
            logged_in: false,
        }
    }

    /// 기본 계정인지.
    pub fn is_default(&self) -> bool {
        self.name == DEFAULT_ACCOUNT_NAME
    }

    /// 표시 이름 (별명이 비어 있지 않으면 별명, 아니면 이름).
    pub fn display_name(&self) -> &str {
        self.alias
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.name)
    }

    fn apply_auth(&mut self, info: AccountAuthInfo) {
        self.logged_in = info.logged_in;
        self.email = info.email;
        self.subscription = info.subscription;
        self.org_name = info.org_name;
    }
}

/// `claude auth status` 결과.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountAuthInfo {
    pub logged_in: bool,
    pub email: Option<String>,
    pub subscription: Option<String>,
    pub org_name: Option<String>,
}

/// accounts.json 원문을 해석한다. 깨졌으면 [default], default 없으면 맨 앞에 끼운다.
pub fn parse_accounts(content: Option<&str>) -> Vec<Account> {
    let mut list: Vec<Account> = content
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| vec![Account::default_account()]);
    if !list.iter().any(|a| a.name == DEFAULT_ACCOUNT_NAME) {
        list.insert(0, Account::default_account());
    }
    list
}

/// 계정 결정 (순수 함수): 세션 고정 > 라벨 매핑(라벨 순서대로) > default.
/// 결정된 이름이 등록된 계정이 아니면 건너뛴다.
pub fn resolve_account_name_with(
    session_id: Option<&str>,
    labels: &[String],
    accounts: &[Account],
    session_map: &HashMap<String, String>,
    label_map: &HashMap<String, String>,
) -> String {
    let known: HashSet<&str> = accounts.iter().map(|a| a.name.as_str()).collect();
    if let Some(sid) = session_id {
        if let Some(name) = session_map.get(sid) {
            if known.contains(name.as_str()) {
                return name.clone();
            }
        }
    }
    for l in labels {
        if let Some(name) = label_map.get(l) {
            if known.contains(name.as_str()) {
                return name.clone();
            }
        }
    }
    DEFAULT_ACCOUNT_NAME.to_string()
}

/// `claude auth status` 명령 (창 없이, 자동 업데이트 끔: 계정마다 병렬로 돌아서 업데이트가 부딪히지 않게)
pub fn auth_status_command(exe: &crate::launch::ClaudeExe, config_dir: Option<&Path>) -> std::process::Command {
    let (program, mut args) = exe.command_prefix();
    args.push("auth".into());
    args.push("status".into());
    let mut cmd = std::process::Command::new(program);
    cmd.args(&args);
    for k in inherited_env_to_remove() {
        cmd.env_remove(k);
    }
    cmd.env(crate::claude_bin::NO_AUTO_UPDATE_ENV.0, crate::claude_bin::NO_AUTO_UPDATE_ENV.1);
    if let Some(dir) = config_dir {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::launch::CREATE_NO_WINDOW);
    }
    cmd
}

/// `claude auth status` 를 창 없이 실행한다. `config_dir` 가 있으면 `CLAUDE_CONFIG_DIR` 로 넘긴다.
/// 출력이 JSON 이 아니면(로그인 안 됨 등) `logged_in=false`.
pub fn run_claude_auth_status(config_dir: Option<&Path>) -> Result<AccountAuthInfo, String> {
    let output = auth_status_command(&find_claude(), config_dir)
        .output()
        .map_err(|e| format!("claude auth status 실행 실패: {}", e))?;
    Ok(parse_auth_status(&String::from_utf8_lossy(&output.stdout)))
}

/// `claude auth status` 표준 출력 해석.
pub fn parse_auth_status(stdout: &str) -> AccountAuthInfo {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout) else {
        return AccountAuthInfo {
            logged_in: false,
            email: None,
            subscription: None,
            org_name: None,
        };
    };
    AccountAuthInfo {
        logged_in: v.get("loggedIn").and_then(|x| x.as_bool()).unwrap_or(false),
        email: v.get("email").and_then(|x| x.as_str()).map(String::from),
        subscription: v
            .get("subscriptionType")
            .and_then(|x| x.as_str())
            .map(String::from),
        org_name: v.get("orgName").and_then(|x| x.as_str()).map(String::from),
    }
}

impl Paths {
    /// `accounts.json` 을 읽는다. 없거나 깨지면 [default], default 없으면 앞에 끼운다.
    pub fn load_accounts(&self) -> Vec<Account> {
        let p = self.accounts_file();
        if !p.exists() {
            return vec![Account::default_account()];
        }
        parse_accounts(fs::read_to_string(&p).ok().as_deref())
    }

    /// `accounts.json` 을 pretty 로 쓴다.
    pub fn save_accounts(&self, list: &[Account]) -> Result<(), String> {
        write_json_pretty(&self.accounts_file(), list)
    }

    /// 계정의 CLAUDE_CONFIG_DIR. default 는 None, 그 외는 config_dir 또는 `~/.claude-accounts/{name}`.
    pub fn account_config_dir(&self, account: &Account) -> Option<PathBuf> {
        if account.is_default() {
            return None;
        }
        if let Some(s) = account.config_dir.as_ref().filter(|s| !s.trim().is_empty()) {
            return Some(PathBuf::from(s));
        }
        Some(self.accounts_root_dir().join(&account.name))
    }

    /// 계정 루트 (projects/, .credentials.json 이 있는 곳). default = `~/.claude`.
    pub fn account_claude_root(&self, account: &Account) -> PathBuf {
        self.account_config_dir(account)
            .unwrap_or_else(|| self.claude_dir())
    }

    /// 계정의 projects 폴더.
    pub fn account_projects_dir(&self, account: &Account) -> PathBuf {
        self.account_claude_root(account).join("projects")
    }

    /// 모든 계정의 (이름, projects 폴더). accounts.json 순서 (보통 default 먼저).
    pub fn all_projects_dirs(&self) -> Vec<(String, PathBuf)> {
        self.load_accounts()
            .into_iter()
            .map(|a| {
                let p = self.account_projects_dir(&a);
                (a.name, p)
            })
            .collect()
    }

    /// 이름으로 계정의 projects 폴더를 찾는다.
    pub fn projects_dir_for_account_name(&self, name: &str) -> Option<PathBuf> {
        self.load_accounts()
            .iter()
            .find(|a| a.name == name)
            .map(|a| self.account_projects_dir(a))
    }

    /// 계정을 추가하고 (config 폴더 생성) 새 목록을 돌려준다.
    pub fn add_account(
        &self,
        name: &str,
        alias: Option<String>,
        config_dir: Option<String>,
    ) -> Result<Vec<Account>, String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("계정 이름이 비어있음".into());
        }
        if name == DEFAULT_ACCOUNT_NAME {
            return Err("기본 계정 이름은 예약됨".into());
        }
        let mut list = self.load_accounts();
        if list.iter().any(|a| a.name == name) {
            return Err(format!("이미 존재하는 계정: {}", name));
        }
        let mut new = Account::named(&name);
        new.config_dir = config_dir.filter(|s| !s.trim().is_empty());
        new.alias = alias.filter(|s| !s.trim().is_empty());
        if let Some(dir) = self.account_config_dir(&new) {
            let _ = fs::create_dir_all(&dir);
        }
        list.push(new);
        self.save_accounts(&list)?;
        Ok(list)
    }

    /// 계정을 지운다 (폴더는 남김). 이 계정을 가리키는 매핑도 지운다.
    pub fn remove_account(&self, name: &str) -> Result<Vec<Account>, String> {
        if name == DEFAULT_ACCOUNT_NAME {
            return Err("기본 계정은 삭제 불가".into());
        }
        let mut list = self.load_accounts();
        list.retain(|a| a.name != name);
        self.save_accounts(&list)?;
        let mut lmap = self.load_label_account_map();
        lmap.retain(|_, v| v != name);
        let _ = self.save_label_account_map(&lmap);
        let mut smap = self.load_session_account_map();
        smap.retain(|_, v| v != name);
        let _ = self.save_session_account_map(&smap);
        Ok(list)
    }

    /// 계정 별명을 바꾼다 (None/빈 문자열 = 지움).
    pub fn set_account_alias(
        &self,
        name: &str,
        alias: Option<String>,
    ) -> Result<Vec<Account>, String> {
        let mut list = self.load_accounts();
        let Some(acc) = list.iter_mut().find(|a| a.name == name) else {
            return Err(format!("계정 없음: {}", name));
        };
        acc.alias = alias.filter(|s| !s.trim().is_empty());
        self.save_accounts(&list)?;
        Ok(list)
    }

    // --- 매핑 ---

    /// `label-account-map.json` `{label: account}`.
    pub fn load_label_account_map(&self) -> HashMap<String, String> {
        read_json(&self.label_account_map_file()).unwrap_or_default()
    }

    /// `label-account-map.json` 을 pretty 로 쓴다.
    pub fn save_label_account_map(&self, m: &HashMap<String, String>) -> Result<(), String> {
        write_json_pretty(&self.label_account_map_file(), m)
    }

    /// 라벨 → 계정 매핑을 바꾼다 (None/빈 문자열 = 삭제).
    pub fn set_label_account_mapping(
        &self,
        label: &str,
        account: Option<String>,
    ) -> Result<HashMap<String, String>, String> {
        let mut m = self.load_label_account_map();
        match account.filter(|s| !s.trim().is_empty()) {
            Some(a) => {
                m.insert(label.to_string(), a);
            }
            None => {
                m.remove(label);
            }
        }
        self.save_label_account_map(&m)?;
        Ok(m)
    }

    /// `session-account-map.json` `{sid: account}`.
    pub fn load_session_account_map(&self) -> HashMap<String, String> {
        read_json(&self.session_account_map_file()).unwrap_or_default()
    }

    /// `session-account-map.json` 을 pretty 로 쓴다.
    pub fn save_session_account_map(&self, m: &HashMap<String, String>) -> Result<(), String> {
        write_json_pretty(&self.session_account_map_file(), m)
    }

    /// 세션 → 계정 고정을 바꾼다 (None/빈 문자열 = 고정 해제).
    pub fn set_session_account_mapping(
        &self,
        session_id: &str,
        account: Option<String>,
    ) -> Result<HashMap<String, String>, String> {
        let mut m = self.load_session_account_map();
        match account.filter(|s| !s.trim().is_empty()) {
            Some(a) => {
                m.insert(session_id.to_string(), a);
            }
            None => {
                m.remove(session_id);
            }
        }
        self.save_session_account_map(&m)?;
        Ok(m)
    }

    /// 계정 결정: 세션 고정 > 라벨 매핑(순서대로) > default. 매핑 파일은 디스크에서 읽는다.
    pub fn resolve_account_name(
        &self,
        session_id: Option<&str>,
        labels: &[String],
        accounts: &[Account],
    ) -> String {
        resolve_account_name_with(
            session_id,
            labels,
            accounts,
            &self.load_session_account_map(),
            &self.load_label_account_map(),
        )
    }

    /// 실행할 계정 결정 (원본 open_session 규칙): 명시한 계정이 등록돼 있으면 그것,
    /// 아니면 세션 라벨로 `resolve_account_name`. 못 찾으면 default.
    pub fn resolve_launch_account(
        &self,
        session_id: Option<&str>,
        explicit: Option<&str>,
    ) -> Account {
        let accounts = self.load_accounts();
        let name = match explicit.filter(|s| !s.trim().is_empty()) {
            Some(a) if accounts.iter().any(|x| x.name == a) => a.to_string(),
            _ => {
                let labels = session_id
                    .map(|s| self.labels_for_session(s))
                    .unwrap_or_default();
                self.resolve_account_name(session_id, &labels, &accounts)
            }
        };
        accounts
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(Account::default_account)
    }

    // --- auth status ---

    /// 계정 목록 각각에 `claude auth status` 를 (병렬로) 돌려 정보를 갱신한다. 실패한 계정은 그대로.
    /// 파일에는 쓰지 않는다.
    pub fn refresh_accounts_auth(&self, list: &mut [Account]) {
        let dirs: Vec<Option<PathBuf>> = list.iter().map(|a| self.account_config_dir(a)).collect();
        let infos: Vec<Result<AccountAuthInfo, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = dirs
                .iter()
                .map(|d| s.spawn(move || run_claude_auth_status(d.as_deref())))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("panic".into())))
                .collect()
        });
        for (acc, info) in list.iter_mut().zip(infos) {
            if let Ok(info) = info {
                acc.apply_auth(info);
            }
        }
    }

    /// 계정 하나의 정보를 갱신하고 저장한다.
    pub fn refresh_account_info(&self, name: &str) -> Result<Vec<Account>, String> {
        let mut list = self.load_accounts();
        let dir = list
            .iter()
            .find(|a| a.name == name)
            .and_then(|a| self.account_config_dir(a));
        let info = run_claude_auth_status(dir.as_deref())?;
        if let Some(acc) = list.iter_mut().find(|a| a.name == name) {
            acc.apply_auth(info);
        }
        self.save_accounts(&list)?;
        Ok(list)
    }

    /// 모든 계정의 정보를 갱신하고 저장한다.
    pub fn refresh_all_accounts(&self) -> Result<Vec<Account>, String> {
        let mut list = self.load_accounts();
        self.refresh_accounts_auth(&mut list);
        self.save_accounts(&list)?;
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    #[test]
    fn auth_status_runs_without_auto_update() {
        let exe = crate::launch::ClaudeExe { path: None, kind: crate::launch::ClaudeKind::Direct };
        let cmd = auth_status_command(&exe, Some(Path::new("C:\\acc")));
        let envs: Vec<(String, Option<String>)> = cmd.get_envs().map(|(k, v)| (k.to_string_lossy().to_string(), v.map(|v| v.to_string_lossy().to_string()))).collect();
        assert!(envs.contains(&("DISABLE_AUTOUPDATER".into(), Some("1".into()))), "{envs:?}");
        assert!(envs.contains(&("CLAUDE_CONFIG_DIR".into(), Some("C:\\acc".into()))));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["auth", "status"]);
    }

    #[test]
    fn accounts_default_correction() {
        assert_eq!(parse_accounts(None), vec![Account::default_account()]);
        assert_eq!(
            parse_accounts(Some("not json")),
            vec![Account::default_account()]
        );
        let l = parse_accounts(Some(r#"[{"name":"work","alias":"회사"}]"#));
        assert_eq!(l.len(), 2);
        assert!(l[0].is_default());
        assert_eq!(l[1].display_name(), "회사");
        let l = parse_accounts(Some(
            r#"[{"name":"work"},{"name":"default","logged_in":true}]"#,
        ));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].name, "work");

        let t = TempHome::new();
        let p = t.paths();
        assert_eq!(p.load_accounts(), vec![Account::default_account()]);
    }

    #[test]
    fn account_dirs_and_crud() {
        let t = TempHome::new();
        let p = t.paths();
        let d = Account::default_account();
        assert_eq!(p.account_config_dir(&d), None);
        assert_eq!(p.account_claude_root(&d), t.dir.join(".claude"));
        let list = p.add_account(" work ", Some("".into()), None).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].alias, None);
        let work_dir = t.dir.join(".claude-accounts").join("work");
        assert!(work_dir.is_dir());
        assert_eq!(p.account_projects_dir(&list[1]), work_dir.join("projects"));
        assert!(p.add_account("work", None, None).is_err());
        assert!(p.add_account("default", None, None).is_err());
        assert!(p.add_account("  ", None, None).is_err());

        p.set_label_account_mapping("회사", Some("work".into()))
            .unwrap();
        p.set_session_account_mapping("s1", Some("work".into()))
            .unwrap();
        let accounts = p.load_accounts();
        assert_eq!(p.resolve_account_name(Some("s1"), &[], &accounts), "work");
        assert_eq!(
            p.resolve_account_name(Some("s2"), &["x".into(), "회사".into()], &accounts),
            "work"
        );
        assert_eq!(p.resolve_account_name(None, &[], &accounts), "default");
        assert_eq!(p.resolve_launch_account(Some("s1"), None).name, "work");
        assert_eq!(
            p.resolve_launch_account(Some("s1"), Some("nope")).name,
            "work"
        );
        assert_eq!(
            p.resolve_launch_account(Some("s1"), Some("default")).name,
            "default"
        );

        p.set_account_alias("work", Some("W".into())).unwrap();
        assert_eq!(p.load_accounts()[1].alias.as_deref(), Some("W"));
        assert!(p.set_account_alias("zzz", None).is_err());

        let list = p.remove_account("work").unwrap();
        assert_eq!(list.len(), 1);
        assert!(p.load_label_account_map().is_empty());
        assert!(p.load_session_account_map().is_empty());
        assert!(work_dir.is_dir(), "폴더는 남긴다");
        assert!(p.remove_account("default").is_err());
    }

    #[test]
    fn resolve_unknown_account_falls_back() {
        let accounts = vec![Account::default_account()];
        let mut smap = HashMap::new();
        smap.insert("s".to_string(), "gone".to_string());
        assert_eq!(
            resolve_account_name_with(Some("s"), &[], &accounts, &smap, &HashMap::new()),
            "default"
        );
    }

    #[test]
    fn auth_status_parse() {
        let i = parse_auth_status(
            r#"{"loggedIn":true,"email":"a@b.c","subscriptionType":"max","orgName":"O"}"#,
        );
        assert!(i.logged_in);
        assert_eq!(i.subscription.as_deref(), Some("max"));
        let i = parse_auth_status("Not logged in · Please run /login");
        assert!(!i.logged_in && i.email.is_none());
    }
}
