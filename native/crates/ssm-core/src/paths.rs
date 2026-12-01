//! 경로 루트(`Paths`)와 JSON 파일 읽기/쓰기 도우미.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

/// 앱 설정 폴더 이름 (`~/.simple-claude-manager`).
pub const APP_DIR_NAME: &str = ".simple-claude-manager";
/// 옛 앱 설정 폴더 이름. 새 폴더가 없으면 rename 으로 옮긴다.
pub const LEGACY_APP_DIR_NAME: &str = ".keencho-claude";

/// 개발판(직접 빌드한 exe)이면 앱 전용 파일 이름에 `-dev` 를 붙여 운영판과 따로 씀
static DEV_PROFILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 개발판 여부 설정 (앱 시작할 때 한 번)
pub fn set_dev_profile(on: bool) {
    DEV_PROFILE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 개발판이면 `name-dev.ext`, 아니면 그대로
pub fn profile_file_name(name: &str) -> String {
    if !DEV_PROFILE.load(std::sync::atomic::Ordering::Relaxed) {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}-dev.{ext}"),
        None => format!("{name}-dev"),
    }
}

/// 모든 파일 경로의 기준이 되는 홈 디렉터리.
///
/// 테스트에서는 임시 폴더를 넣어 실제 홈을 건드리지 않는다.
/// 앱에서는 `Paths::detect()` 로 만든 값을 하나 들고 다니면 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// 홈 디렉터리 (`~`).
    pub home: PathBuf,
}

impl Paths {
    /// 주어진 폴더를 홈으로 쓰는 `Paths` 를 만든다.
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    /// 실제 사용자 홈(`dirs::home_dir`)으로 `Paths` 를 만든다.
    /// 개발판(디버그 빌드)만: `TABSY_TEST_HOME` 이 있으면 그 폴더를 홈으로 (실제 앱 끝까지 돌리는 테스트용)
    pub fn detect() -> Result<Self, String> {
        if cfg!(debug_assertions) {
            if let Some(h) = std::env::var_os("TABSY_TEST_HOME").filter(|h| !h.is_empty()) {
                return Ok(Self::new(PathBuf::from(h)));
            }
        }
        dirs::home_dir()
            .map(Self::new)
            .ok_or_else(|| "Cannot find home directory".to_string())
    }

    /// `~/.claude` (기본 계정 루트이자 앱 메타데이터 파일 위치).
    pub fn claude_dir(&self) -> PathBuf {
        self.home.join(".claude")
    }

    /// `~/.claude/projects` (기본 계정의 projects 폴더).
    pub fn default_projects_dir(&self) -> PathBuf {
        self.claude_dir().join("projects")
    }

    /// `~/.claude-accounts` (추가 계정 기본 폴더의 부모).
    pub fn accounts_root_dir(&self) -> PathBuf {
        self.home.join(".claude-accounts")
    }

    /// 앱 설정 폴더. 없고 옛 폴더가 있으면 rename 마이그레이션 후, 없으면 만든다.
    pub fn app_dir(&self) -> Result<PathBuf, String> {
        let new_dir = self.home.join(APP_DIR_NAME);
        let old_dir = self.home.join(LEGACY_APP_DIR_NAME);
        if !new_dir.exists() && old_dir.exists() {
            let _ = fs::rename(&old_dir, &new_dir);
        }
        if !new_dir.exists() {
            fs::create_dir_all(&new_dir).map_err(|e| e.to_string())?;
        }
        Ok(new_dir)
    }

    /// `~/.claude/session-labels.json`
    pub fn session_labels_file(&self) -> PathBuf {
        self.claude_dir().join("session-labels.json")
    }
    /// `~/.claude/project-labels.json`
    pub fn project_labels_file(&self) -> PathBuf {
        self.claude_dir().join("project-labels.json")
    }
    /// `~/.claude/session-titles.json`
    pub fn session_titles_file(&self) -> PathBuf {
        self.claude_dir().join("session-titles.json")
    }
    /// `~/.claude/favorite-sessions.json`
    pub fn favorites_file(&self) -> PathBuf {
        self.claude_dir().join("favorite-sessions.json")
    }
    /// `~/.claude/pinned-projects.json`
    pub fn pinned_projects_file(&self) -> PathBuf {
        self.claude_dir().join("pinned-projects.json")
    }
    /// `~/.claude/project-roots.json`
    pub fn project_roots_file(&self) -> PathBuf {
        self.claude_dir().join("project-roots.json")
    }
    /// `~/.claude/accounts.json`
    pub fn accounts_file(&self) -> PathBuf {
        self.claude_dir().join("accounts.json")
    }
    /// `~/.claude/label-account-map.json`
    pub fn label_account_map_file(&self) -> PathBuf {
        self.claude_dir().join("label-account-map.json")
    }
    /// `~/.claude/session-account-map.json`
    pub fn session_account_map_file(&self) -> PathBuf {
        self.claude_dir().join("session-account-map.json")
    }
    /// `~/.claude/oauth-usage-cache.json` (기본 계정, compact)
    pub fn oauth_cache_file(&self) -> PathBuf {
        self.claude_dir().join("oauth-usage-cache.json")
    }
    /// `~/.claude/oauth-usage-cache-multi.json` (계정별, compact)
    pub fn oauth_cache_multi_file(&self) -> PathBuf {
        self.claude_dir().join("oauth-usage-cache-multi.json")
    }
}

/// JSON 파일을 읽어 역직렬화한다. 없거나 깨졌으면 `None`.
pub(crate) fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

fn ensure_parent(p: &Path) {
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
}

/// pretty JSON 으로 쓴다 (부모 폴더가 없으면 만든다).
pub(crate) fn write_json_pretty<T: Serialize + ?Sized>(p: &Path, v: &T) -> Result<(), String> {
    ensure_parent(p);
    let json = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    fs::write(p, json).map_err(|e| e.to_string())
}

/// pretty JSON 을 옆 임시 파일에 다 쓴 뒤 이름을 바꿔 끼운다.
/// 쓰는 도중 앱이 꺼져도 원래 파일은 온전하게 남는다 (반쯤 쓴 파일을 읽을 일이 없음).
pub(crate) fn write_json_atomic<T: Serialize + ?Sized>(p: &Path, v: &T) -> Result<(), String> {
    ensure_parent(p);
    let json = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// compact JSON 으로 쓴다 (부모 폴더가 없으면 만든다).
pub(crate) fn write_json_compact<T: Serialize + ?Sized>(p: &Path, v: &T) -> Result<(), String> {
    ensure_parent(p);
    let json = serde_json::to_string(v).map_err(|e| e.to_string())?;
    fs::write(p, json).map_err(|e| e.to_string())
}

/// 확장자가 `.jsonl` 인지.
pub(crate) fn has_jsonl_ext(p: &Path) -> bool {
    p.extension().map(|ext| ext == "jsonl").unwrap_or(false)
}

/// 폴더 안의 `.jsonl` 파일(폴더 제외) 목록.
pub(crate) fn jsonl_files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !p.is_dir() && has_jsonl_ext(p))
        .collect()
}

/// 폴더 안의 하위 폴더 목록.
pub(crate) fn subdirs_of(dir: &Path) -> Option<Vec<PathBuf>> {
    let r = fs::read_dir(dir).ok()?;
    Some(
        r.flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect(),
    )
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::Paths;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// 테스트용 임시 홈. drop 시 지운다.
    pub struct TempHome {
        pub dir: PathBuf,
    }

    impl TempHome {
        pub fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!(
                "ssm-core-test-{}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst),
                nanos
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self { dir }
        }
        pub fn paths(&self) -> Paths {
            Paths::new(&self.dir)
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
