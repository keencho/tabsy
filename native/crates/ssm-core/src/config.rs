//! `config.json` (옛 앱과 공유), `native.json` (새 앱 전용), 로그 폴더.

use crate::paths::{read_json, write_json_pretty, Paths};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// `~/.simple-claude-manager/config.json` 내용. 옛 앱과 같은 스키마 (None 은 null 로 씀).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub terminal_theme: Option<String>,
    #[serde(default)]
    pub log_dir: Option<String>,
    #[serde(default)]
    pub claude_verbose: Option<bool>,
    #[serde(default)]
    pub skip_permissions: Option<bool>,
    /// claude -p / SDK 로 생긴 일회성 세션 표시 (기본 false)
    #[serde(default)]
    pub show_oneshot: Option<bool>,
    /// 시작할 때 마지막에 열려 있던 세션 다시 열기 (기본 true)
    #[serde(default)]
    pub restore_sessions: Option<bool>,
    /// 이 앱이 모르는 키 (옛 앱·다른 버전이 쓴 것). 저장할 때 그대로 둠.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl AppConfig {
    /// verbose 로그 여부 (기본 false).
    pub fn verbose(&self) -> bool {
        self.claude_verbose.unwrap_or(false)
    }
    /// 권한 무시 여부 (기본 true).
    pub fn skip_permissions(&self) -> bool {
        self.skip_permissions.unwrap_or(true)
    }
    /// 일회성 세션 표시 (기본 false).
    pub fn show_oneshot(&self) -> bool {
        self.show_oneshot.unwrap_or(false)
    }
    /// 세션 복원 (기본 true).
    pub fn restore_sessions(&self) -> bool {
        self.restore_sessions.unwrap_or(true)
    }
}

impl Paths {
    /// `config.json` 경로 (앱 폴더 마이그레이션/생성 포함).
    pub fn config_file(&self) -> Result<PathBuf, String> {
        Ok(self.app_dir()?.join("config.json"))
    }

    /// `config.json` 을 읽는다. 없거나 깨졌으면 기본값.
    pub fn load_config(&self) -> AppConfig {
        let Ok(p) = self.config_file() else {
            return AppConfig::default();
        };
        read_json(&p).unwrap_or_default()
    }

    /// `config.json` 을 pretty 로 쓴다.
    pub fn save_config(&self, cfg: &AppConfig) -> Result<(), String> {
        write_json_pretty(&self.config_file()?, cfg)
    }

    /// 터미널 테마 이름을 저장한다.
    pub fn set_terminal_theme(&self, name: &str) -> Result<(), String> {
        let mut cfg = self.load_config();
        cfg.terminal_theme = Some(name.to_string());
        self.save_config(&cfg)
    }

    /// verbose 로그 설정을 저장한다.
    pub fn set_claude_verbose(&self, value: bool) -> Result<(), String> {
        let mut cfg = self.load_config();
        cfg.claude_verbose = Some(value);
        self.save_config(&cfg)
    }

    /// 권한 무시 설정을 저장한다.
    pub fn set_skip_permissions(&self, value: bool) -> Result<(), String> {
        let mut cfg = self.load_config();
        cfg.skip_permissions = Some(value);
        self.save_config(&cfg)
    }

    /// 일회성 세션 표시 설정을 저장한다.
    pub fn set_show_oneshot(&self, value: bool) -> Result<(), String> {
        let mut cfg = self.load_config();
        cfg.show_oneshot = Some(value);
        self.save_config(&cfg)
    }

    /// 세션 복원 설정을 저장한다.
    pub fn set_restore_sessions(&self, value: bool) -> Result<(), String> {
        let mut cfg = self.load_config();
        cfg.restore_sessions = Some(value);
        self.save_config(&cfg)
    }

    // --- 로그 폴더 ---

    /// 기본 로그 폴더 `~/.simple-claude-manager/logs`.
    pub fn default_log_dir(&self) -> Result<PathBuf, String> {
        Ok(self.app_dir()?.join("logs"))
    }

    /// 실제 로그 폴더 (설정값이 비어 있지 않으면 그것, 아니면 기본).
    pub fn resolve_log_dir(&self) -> Result<PathBuf, String> {
        let cfg = self.load_config();
        if let Some(custom) = cfg.log_dir.filter(|s| !s.trim().is_empty()) {
            return Ok(PathBuf::from(custom));
        }
        self.default_log_dir()
    }

    /// 로그 폴더를 바꾼다 (`None`/빈 문자열 = 기본값으로). 바뀐 실제 경로를 돌려준다.
    pub fn set_log_dir(&self, path: Option<String>) -> Result<String, String> {
        let mut cfg = self.load_config();
        cfg.log_dir = path.filter(|s| !s.trim().is_empty());
        self.save_config(&cfg)?;
        Ok(self.resolve_log_dir()?.to_string_lossy().to_string())
    }

    /// 로그 폴더의 `*.log` 를 모두 지우고 지운 개수를 돌려준다.
    pub fn clear_logs(&self) -> Result<u32, String> {
        let dir = self.resolve_log_dir()?;
        if !dir.exists() {
            return Ok(0);
        }
        let mut count = 0u32;
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_file()
                && path.extension().map(|e| e == "log").unwrap_or(false)
                && fs::remove_file(&path).is_ok()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// 새 verbose 로그 파일 경로 `claude-{%Y%m%d-%H%M%S}-{terminal_id 앞 8자}.log` (폴더는 만든다).
    pub fn new_log_file_path(&self, terminal_id: &str) -> Result<PathBuf, String> {
        let dir = self.resolve_log_dir()?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let short: String = terminal_id.chars().take(8).collect();
        Ok(dir.join(format!("claude-{}-{}.log", ts, short)))
    }

    // --- native.json ---

    /// `~/.simple-claude-manager/native.json` 경로.
    pub fn native_file(&self) -> Result<PathBuf, String> {
        let dir = self.app_dir()?;
        let path = dir.join(crate::paths::profile_file_name("native.json"));
        // 개발판 첫 실행: 운영판 화면 설정을 복사해서 같은 모양으로 시작
        if !path.exists() && path.file_name() != Some(std::ffi::OsStr::new("native.json")) {
            let _ = fs::copy(dir.join("native.json"), &path);
        }
        Ok(path)
    }

    /// `native.json` 을 `T` 로 읽는다. 없거나 깨졌으면 `T::default()`.
    /// (`T` 에 `#[serde(default)]` 를 붙이면 모르는/빠진 키에 강해진다.)
    pub fn load_native<T: DeserializeOwned + Default>(&self) -> T {
        self.native_file()
            .ok()
            .and_then(|p| read_json(&p))
            .unwrap_or_default()
    }

    /// `native.json` 을 pretty 로 쓴다.
    pub fn save_native<T: Serialize>(&self, value: &T) -> Result<(), String> {
        write_json_pretty(&self.native_file()?, value)
    }

    /// `native.json` 전체를 JSON 객체로 읽는다 (없거나 객체가 아니면 빈 객체).
    pub fn load_native_value(&self) -> serde_json::Map<String, serde_json::Value> {
        match self.load_native::<serde_json::Value>() {
            serde_json::Value::Object(m) => m,
            _ => serde_json::Map::new(),
        }
    }

    /// `native.json` 의 최상위 키 하나를 읽는다.
    pub fn native_get(&self, key: &str) -> Option<serde_json::Value> {
        self.load_native_value().remove(key)
    }

    /// `native.json` 의 최상위 키 하나를 쓴다 (`Value::Null` 이면 키 삭제). 다른 키는 보존.
    pub fn native_set(&self, key: &str, value: serde_json::Value) -> Result<(), String> {
        let mut m = self.load_native_value();
        if value.is_null() {
            m.remove(key);
        } else {
            m.insert(key.to_string(), value);
        }
        self.save_native(&m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    #[test]
    fn config_roundtrip_writes_nulls_and_migrates() {
        let t = TempHome::new();
        let p = t.paths();
        // 옛 폴더만 있으면 rename
        fs::create_dir_all(t.dir.join(".keencho-claude")).unwrap();
        fs::write(
            t.dir.join(".keencho-claude").join("config.json"),
            r#"{"terminal_theme":"dracula"}"#,
        )
        .unwrap();
        let cfg = p.load_config();
        assert_eq!(cfg.terminal_theme.as_deref(), Some("dracula"));
        assert!(!t.dir.join(".keencho-claude").exists());
        assert!(cfg.skip_permissions());
        p.set_claude_verbose(true).unwrap();
        let raw = fs::read_to_string(p.config_file().unwrap()).unwrap();
        assert!(raw.contains("\"log_dir\": null"), "{raw}");
        assert!(raw.contains('\n'));
        assert!(p.load_config().verbose());
    }

    #[test]
    fn config_keeps_unknown_keys_and_new_defaults() {
        let t = TempHome::new();
        let paths = t.paths();
        let file = paths.config_file().unwrap();
        fs::write(&file, r#"{"terminal_theme":"x","future_key":{"a":1},"skip_permissions":false}"#).unwrap();
        let cfg = paths.load_config();
        assert!(cfg.restore_sessions());
        assert!(!cfg.show_oneshot());
        paths.set_show_oneshot(true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["future_key"]["a"], 1);
        assert_eq!(v["show_oneshot"], true);
        assert_eq!(v["terminal_theme"], "x");
    }

    #[test]
    fn native_get_set_keeps_other_keys() {
        let t = TempHome::new();
        let p = t.paths();
        assert!(p.native_get("a").is_none());
        p.native_set("a", serde_json::json!(1)).unwrap();
        p.native_set("b", serde_json::json!({"x": true})).unwrap();
        assert_eq!(p.native_get("a"), Some(serde_json::json!(1)));
        p.native_set("a", serde_json::Value::Null).unwrap();
        assert!(p.native_get("a").is_none());
        assert_eq!(p.native_get("b"), Some(serde_json::json!({"x": true})));

        #[derive(Default, Serialize, Deserialize, PartialEq, Debug)]
        #[serde(default)]
        struct N {
            b: serde_json::Value,
            font_size: f32,
        }
        let n: N = p.load_native();
        assert_eq!(n.font_size, 0.0);
        assert_eq!(n.b, serde_json::json!({"x": true}));
    }

    #[test]
    fn log_dir_set_and_clear() {
        let t = TempHome::new();
        let p = t.paths();
        let def = p.resolve_log_dir().unwrap();
        assert!(def.ends_with("logs"));
        let custom = t.dir.join("mylogs");
        let got = p
            .set_log_dir(Some(custom.to_string_lossy().to_string()))
            .unwrap();
        assert_eq!(PathBuf::from(got), custom);
        let f = p.new_log_file_path("0123456789abcdef").unwrap();
        assert!(f
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("-01234567.log"));
        fs::write(&f, b"x").unwrap();
        fs::write(custom.join("keep.txt"), b"x").unwrap();
        assert_eq!(p.clear_logs().unwrap(), 1);
        assert!(custom.join("keep.txt").exists());
        p.set_log_dir(Some("  ".into())).unwrap();
        assert_eq!(p.resolve_log_dir().unwrap(), def);
    }
}
