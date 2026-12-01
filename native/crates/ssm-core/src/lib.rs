//! 데이터 파일·세션 스캔·계정·사용량 (UI 없음).
//!
//! 거의 모든 기능은 [`Paths`] 의 메서드다. 앱은 시작할 때 `Paths::detect()` 로 하나 만들어 들고 다닌다.
//! 모든 함수는 동기(블로킹)이며, 느린 것(스캔, 사용량 집계, `oauth_round`, auth status)은
//! 앱이 백그라운드 스레드에서 부른다.

pub mod accounts;
pub mod claude_bin;
pub mod claude_config;
pub mod config;
pub mod labels;
pub mod launch;
pub mod oauth;
pub mod open_sessions;
pub mod paths;
pub mod sessions;
pub mod temp_files;
pub mod update;
pub mod usage;

pub use accounts::{
    parse_accounts, parse_auth_status, resolve_account_name_with, run_claude_auth_status, Account,
    AccountAuthInfo, DEFAULT_ACCOUNT_NAME,
};
pub use claude_config::{CfgItem, CfgKind};
pub use config::AppConfig;
pub use labels::{nearest_root, norm_path, Labels, MetadataExport, MetadataPaths, PinnedProject};
pub use launch::{
    claude_args, find_claude, find_claude_in, inherited_env_to_remove, open_path_in_os,
    ClaudeCommand, ClaudeExe, ClaudeKind, CREATE_NO_WINDOW,
};
pub use oauth::{
    fetch_oauth_usage_with_token, parse_oauth_usage_response, read_oauth_token_for_root,
    AccountOauthUsage, OauthQuota, OauthRound, OauthUsage, ScopedQuota, OAUTH_USAGE_URL,
};
pub use open_sessions::{split_session_args, OpenLayout, OpenSessionEntry, TabLayout, WindowLayout};
pub use paths::{profile_file_name, set_dev_profile, Paths, APP_DIR_NAME, LEGACY_APP_DIR_NAME};
pub use sessions::{
    decode_folder_to_path, encode_path_to_folder, extract_first_prompt_from_jsonl,
    sort_sessions_by_modified, ProjectInfo, SessionInfo,
};
pub use temp_files::{claude_temp_dir, CleanResult, TempUsage};
pub use usage::{normalize_model, SessionUsage, UsageAggregator, UsageReport, UsageTotals};
