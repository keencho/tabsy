//! Anthropic OAuth 사용량(`/api/oauth/usage`, 비공개 엔드포인트) 조회·캐시, 90초 회차 한 번 분량.

use crate::accounts::{Account, DEFAULT_ACCOUNT_NAME};
use crate::paths::{read_json, write_json_compact, Paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// 사용량 API 주소.
pub const OAUTH_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// 한도 하나 (`{utilization, resets_at}`). 읽을 땐 `resetsAt` 도 허용.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OauthQuota {
    pub utilization: f64,
    #[serde(alias = "resetsAt")]
    pub resets_at: Option<String>,
}

/// 특정 모델 주간 한도 (Claude 5 이후 `limits[]` 의 `weekly_scoped`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopedQuota {
    pub label: Option<String>,
    pub utilization: f64,
    pub resets_at: Option<String>,
}

/// 계정 하나의 사용량. 바깥 키는 camelCase 로 쓰고, 읽을 땐 snake_case 도 허용.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OauthUsage {
    #[serde(alias = "five_hour")]
    pub five_hour: OauthQuota,
    #[serde(alias = "seven_day")]
    pub seven_day: OauthQuota,
    #[serde(alias = "seven_day_sonnet", default)]
    pub seven_day_sonnet: Option<OauthQuota>,
    #[serde(alias = "seven_day_scoped", default)]
    pub seven_day_scoped: Option<ScopedQuota>,
}

/// API 원본 응답 (모든 필드 선택적).
#[derive(Deserialize)]
struct ApiOauthUsage {
    five_hour: Option<OauthQuota>,
    seven_day: Option<OauthQuota>,
    seven_day_sonnet: Option<OauthQuota>,
    #[serde(default)]
    limits: Vec<ApiLimit>,
}

#[derive(Deserialize)]
struct ApiLimit {
    kind: Option<String>,
    percent: Option<f64>,
    resets_at: Option<String>,
    scope: Option<ApiLimitScope>,
}

#[derive(Deserialize)]
struct ApiLimitScope {
    model: Option<ApiLimitScopeModel>,
}

#[derive(Deserialize)]
struct ApiLimitScopeModel {
    display_name: Option<String>,
}

impl ApiOauthUsage {
    fn limit(&self, kind: &str) -> Option<&ApiLimit> {
        self.limits.iter().find(|l| l.kind.as_deref() == Some(kind))
    }

    fn into_usage(self) -> Result<OauthUsage, String> {
        let from_limit = |l: &ApiLimit| OauthQuota {
            utilization: l.percent.unwrap_or(0.0),
            resets_at: l.resets_at.clone(),
        };
        let five_hour = self
            .five_hour
            .clone()
            .or_else(|| self.limit("session").map(from_limit))
            .ok_or("응답에 5시간(session) 한도 없음 — API 스키마 변경 가능")?;
        let seven_day = self
            .seven_day
            .clone()
            .or_else(|| self.limit("weekly_all").map(from_limit))
            .ok_or("응답에 주간(weekly_all) 한도 없음 — API 스키마 변경 가능")?;
        let seven_day_scoped = self.limit("weekly_scoped").map(|l| ScopedQuota {
            label: l
                .scope
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .and_then(|m| m.display_name.clone()),
            utilization: l.percent.unwrap_or(0.0),
            resets_at: l.resets_at.clone(),
        });
        Ok(OauthUsage {
            five_hour,
            seven_day,
            seven_day_sonnet: self.seven_day_sonnet,
            seven_day_scoped,
        })
    }
}

/// API 응답 본문을 `OauthUsage` 로 해석한다 (five_hour/seven_day 없으면 limits[] 폴백).
pub fn parse_oauth_usage_response(body: &str) -> Result<OauthUsage, String> {
    let raw: ApiOauthUsage =
        serde_json::from_str(body).map_err(|e| format!("JSON 파싱 실패: {}", e))?;
    raw.into_usage()
}

/// 계정별 사용량 (UI 표시용, 계정 정보 + 사용량 또는 에러).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountOauthUsage {
    pub account_name: String,
    pub alias: Option<String>,
    pub email: Option<String>,
    pub subscription: Option<String>,
    pub org_name: Option<String>,
    pub logged_in: bool,
    pub usage: Option<OauthUsage>,
    pub error: Option<String>,
}

impl AccountOauthUsage {
    /// 계정 정보와 결과로 만든다.
    pub fn new(acc: &Account, usage: Option<OauthUsage>, error: Option<String>) -> Self {
        AccountOauthUsage {
            account_name: acc.name.clone(),
            alias: acc.alias.clone(),
            email: acc.email.clone(),
            subscription: acc.subscription.clone(),
            org_name: acc.org_name.clone(),
            logged_in: acc.logged_in,
            usage,
            error,
        }
    }
}

/// `oauth_round` 한 번의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct OauthRound {
    /// auth status 로 갱신해 저장한 계정 목록 (저장 실패 시 None — 원본도 이때 알림 안 함)
    pub refreshed_accounts: Option<Vec<Account>>,
    /// 회차에 실제로 쓴 계정 목록 (저장 후 다시 읽은 것)
    pub accounts: Vec<Account>,
    /// 계정별 결과 (accounts 순서)
    pub per_account: Vec<AccountOauthUsage>,
    /// 성공한 계정만 담은 캐시 (디스크 multi 캐시에 그대로 저장됨)
    pub cache_multi: HashMap<String, OauthUsage>,
    /// default 계정 결과 (성공했을 때만; 디스크 단일 캐시에 저장됨)
    pub default_usage: Option<OauthUsage>,
}

/// 계정 루트의 `.credentials.json` 에서 `claudeAiOauth.accessToken` 을 읽는다.
pub fn read_oauth_token_for_root(claude_root: &Path) -> Result<String, String> {
    let p = claude_root.join(".credentials.json");
    if !p.exists() {
        return Err(format!("{} 없음 — Claude Code 로그인 필요", p.display()));
    }
    let content = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    json.get("claudeAiOauth")
        .and_then(|v| v.get("accessToken"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "accessToken 필드 없음 — credentials.json 구조 변경 가능".into())
}

/// 토큰으로 사용량 API 를 부른다 (6초 타임아웃, blocking).
pub fn fetch_oauth_usage_with_token(token: &str) -> Result<OauthUsage, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .get(OAUTH_USAGE_URL)
        .header("Authorization", &format!("Bearer {}", token))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("Content-Type", "application/json")
        .call()
        .map_err(|e| format!("요청 실패: {}", e))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(format!("API {}: {}", status, body));
    }
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("JSON 파싱 실패: {}", e))?;
    parse_oauth_usage_response(&body)
}

impl Paths {
    /// 계정 하나의 사용량을 가져온다 (토큰 읽기 + HTTP).
    pub fn fetch_oauth_usage_for_account(&self, account: &Account) -> Result<OauthUsage, String> {
        let token = read_oauth_token_for_root(&self.account_claude_root(account))?;
        fetch_oauth_usage_with_token(&token)
    }

    /// 모든 계정의 사용량을 (병렬로) 가져온다. 캐시는 건드리지 않는다.
    pub fn get_oauth_usages_per_account(&self) -> Vec<AccountOauthUsage> {
        self.fetch_all(&self.load_accounts())
    }

    fn fetch_all(&self, accounts: &[Account]) -> Vec<AccountOauthUsage> {
        let results: Vec<Result<OauthUsage, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = accounts
                .iter()
                .map(|a| s.spawn(move || self.fetch_oauth_usage_for_account(a)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("panic".into())))
                .collect()
        });
        accounts
            .iter()
            .zip(results)
            .map(|(acc, r)| match r {
                Ok(u) => AccountOauthUsage::new(acc, Some(u), None),
                Err(e) => AccountOauthUsage::new(acc, None, Some(e)),
            })
            .collect()
    }

    // --- 디스크 캐시 ---

    /// 기본 계정 캐시 `oauth-usage-cache.json` 을 읽는다.
    pub fn load_oauth_cache(&self) -> Option<OauthUsage> {
        read_json(&self.oauth_cache_file())
    }

    /// 기본 계정 캐시를 compact 로 쓴다.
    pub fn save_oauth_cache(&self, data: &OauthUsage) -> Result<(), String> {
        write_json_compact(&self.oauth_cache_file(), data)
    }

    /// 계정별 캐시 `oauth-usage-cache-multi.json` 을 읽는다.
    pub fn load_oauth_cache_multi(&self) -> HashMap<String, OauthUsage> {
        read_json(&self.oauth_cache_multi_file()).unwrap_or_default()
    }

    /// 계정별 캐시를 compact 로 쓴다.
    pub fn save_oauth_cache_multi(&self, data: &HashMap<String, OauthUsage>) -> Result<(), String> {
        write_json_compact(&self.oauth_cache_multi_file(), data)
    }

    /// 시작 시 디스크 캐시 복원: (기본 계정 캐시, 계정별 캐시).
    pub fn restore_oauth_caches(&self) -> (Option<OauthUsage>, HashMap<String, OauthUsage>) {
        (self.load_oauth_cache(), self.load_oauth_cache_multi())
    }

    /// 계정별 캐시를 현재 계정 목록 순서의 `AccountOauthUsage` 로 펼친다 (error 는 None).
    pub fn cached_usages_per_account(
        &self,
        cache: &HashMap<String, OauthUsage>,
    ) -> Vec<AccountOauthUsage> {
        self.load_accounts()
            .iter()
            .map(|acc| AccountOauthUsage::new(acc, cache.get(&acc.name).cloned(), None))
            .collect()
    }

    /// 원본 90초 회차 한 번: 모든 계정 `claude auth status` → accounts.json 저장,
    /// 계정별 사용량 조회, multi 캐시 저장(항상), default 성공 시 단일 캐시 저장.
    /// 블로킹이므로 백그라운드 스레드에서 부른다.
    pub fn oauth_round(&self) -> OauthRound {
        let mut list = self.load_accounts();
        self.refresh_accounts_auth(&mut list);
        let refreshed_accounts = self.save_accounts(&list).ok().map(|_| list);

        let accounts = self.load_accounts();
        let mut per_account = self.fetch_all(&accounts);
        // 실패한 계정(요청 제한 등)은 마지막으로 받은 값을 유지 (빈 값으로 덮어써 사라지지 않게)
        let (_, prev) = self.restore_oauth_caches();
        let mut cache_multi: HashMap<String, OauthUsage> = HashMap::new();
        for a in &mut per_account {
            match &a.usage {
                Some(u) => {
                    cache_multi.insert(a.account_name.clone(), u.clone());
                }
                None => {
                    if let Some(old) = prev.get(&a.account_name) {
                        a.usage = Some(old.clone());
                        cache_multi.insert(a.account_name.clone(), old.clone());
                    }
                }
            }
        }
        let default_usage = per_account
            .iter()
            .find(|a| a.account_name == DEFAULT_ACCOUNT_NAME)
            .and_then(|a| a.usage.clone());
        let _ = self.save_oauth_cache_multi(&cache_multi);
        if let Some(d) = &default_usage {
            let _ = self.save_oauth_cache(d);
        }
        OauthRound {
            refreshed_accounts,
            accounts,
            per_account,
            cache_multi,
            default_usage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    // 2026-07-06 실제 응답 (Claude 5): seven_day_sonnet 은 null, 모델별 주간은 limits 로.
    #[test]
    fn oauth_usage_parses_claude5_schema() {
        let json = r#"{
            "five_hour": {"utilization": 10.0, "resets_at": "2026-07-06T04:10:00.165913+00:00", "limit_dollars": null},
            "seven_day": {"utilization": 55.0, "resets_at": "2026-07-09T02:00:00.165937+00:00"},
            "seven_day_sonnet": null,
            "seven_day_opus": null,
            "limits": [
                {"kind": "session", "group": "session", "percent": 10, "severity": "normal", "resets_at": "2026-07-06T04:10:00.165913+00:00", "scope": null, "is_active": false},
                {"kind": "weekly_all", "group": "weekly", "percent": 55, "severity": "normal", "resets_at": "2026-07-09T02:00:00.165937+00:00", "scope": null, "is_active": false},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 69, "severity": "normal", "resets_at": "2026-07-09T02:00:00.166177+00:00", "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}, "is_active": true}
            ],
            "extra_usage": {"is_enabled": false},
            "spend": {"percent": 0}
        }"#;
        let usage = serde_json::from_str::<ApiOauthUsage>(json)
            .unwrap()
            .into_usage()
            .unwrap();
        assert_eq!(usage.five_hour.utilization, 10.0);
        assert_eq!(usage.seven_day.utilization, 55.0);
        assert!(usage.seven_day_sonnet.is_none());
        let scoped = usage.seven_day_scoped.expect("weekly_scoped 파싱돼야 함");
        assert_eq!(scoped.label.as_deref(), Some("Fable"));
        assert_eq!(scoped.utilization, 69.0);
        assert!(scoped.resets_at.is_some());
    }

    // Claude 5 이전: seven_day_sonnet 있음, limits 없음.
    #[test]
    fn oauth_usage_parses_legacy_schema() {
        let json = r#"{
            "five_hour": {"utilization": 0.0, "resets_at": null},
            "seven_day": {"utilization": 53.0, "resets_at": "2026-07-02T01:59:59+00:00"},
            "seven_day_sonnet": {"utilization": 7.0, "resets_at": "2026-07-02T01:59:59+00:00"}
        }"#;
        let usage = serde_json::from_str::<ApiOauthUsage>(json)
            .unwrap()
            .into_usage()
            .unwrap();
        assert_eq!(usage.seven_day.utilization, 53.0);
        assert_eq!(usage.seven_day_sonnet.unwrap().utilization, 7.0);
        assert!(usage.seven_day_scoped.is_none());
    }

    // 옛 디스크 캐시(camelCase, 새 필드 없음)도 읽혀야 한다.
    #[test]
    fn oauth_usage_cache_roundtrip_and_legacy_cache() {
        let legacy_cache = r#"{"fiveHour":{"utilization":0.0,"resets_at":null},"sevenDay":{"utilization":53.0,"resets_at":"2026-07-02T01:59:59+00:00"},"sevenDaySonnet":{"utilization":7.0,"resets_at":"2026-07-02T01:59:59+00:00"}}"#;
        let parsed = serde_json::from_str::<OauthUsage>(legacy_cache).unwrap();
        assert_eq!(parsed.seven_day.utilization, 53.0);

        let modern = OauthUsage {
            five_hour: OauthQuota {
                utilization: 10.0,
                resets_at: None,
            },
            seven_day: OauthQuota {
                utilization: 55.0,
                resets_at: None,
            },
            seven_day_sonnet: None,
            seven_day_scoped: Some(ScopedQuota {
                label: Some("Fable".into()),
                utilization: 69.0,
                resets_at: None,
            }),
        };
        let roundtrip: OauthUsage =
            serde_json::from_str(&serde_json::to_string(&modern).unwrap()).unwrap();
        assert_eq!(
            roundtrip.seven_day_scoped.unwrap().label.as_deref(),
            Some("Fable")
        );
    }

    #[test]
    fn limits_fallback_and_missing() {
        let u = parse_oauth_usage_response(
            r#"{"limits":[{"kind":"session","percent":12.5,"resets_at":"x"},{"kind":"weekly_all","percent":40}]}"#,
        )
        .unwrap();
        assert_eq!(
            u.five_hour,
            OauthQuota {
                utilization: 12.5,
                resets_at: Some("x".into())
            }
        );
        assert_eq!(u.seven_day.utilization, 40.0);
        assert!(parse_oauth_usage_response(r#"{"limits":[]}"#)
            .unwrap_err()
            .contains("session"));
        assert!(parse_oauth_usage_response("nope")
            .unwrap_err()
            .starts_with("JSON 파싱 실패"));
    }

    #[test]
    fn serialization_shape_and_disk_cache() {
        let u = OauthUsage {
            five_hour: OauthQuota {
                utilization: 1.0,
                resets_at: Some("r".into()),
            },
            seven_day: OauthQuota {
                utilization: 2.0,
                resets_at: None,
            },
            seven_day_sonnet: None,
            seven_day_scoped: Some(ScopedQuota {
                label: None,
                utilization: 3.0,
                resets_at: None,
            }),
        };
        let v = serde_json::to_value(&u).unwrap();
        assert_eq!(v["fiveHour"]["resets_at"], "r");
        assert!(v["sevenDaySonnet"].is_null());
        assert_eq!(v["sevenDayScoped"]["utilization"], 3.0);
        // snake_case + resetsAt 별칭 읽기
        let snake: OauthUsage = serde_json::from_str(
            r#"{"five_hour":{"utilization":1.0,"resetsAt":"r"},"seven_day":{"utilization":2.0,"resets_at":null},"seven_day_scoped":{"label":null,"utilization":3.0,"resets_at":null}}"#,
        )
        .unwrap();
        assert_eq!(snake, u);

        let t = TempHome::new();
        let p = t.paths();
        assert_eq!(p.restore_oauth_caches(), (None, HashMap::new()));
        p.save_oauth_cache(&u).unwrap();
        let mut m = HashMap::new();
        m.insert("default".to_string(), u.clone());
        p.save_oauth_cache_multi(&m).unwrap();
        let raw = fs::read_to_string(p.oauth_cache_file()).unwrap();
        assert!(!raw.contains('\n'), "compact 여야 함");
        assert_eq!(p.restore_oauth_caches(), (Some(u.clone()), m.clone()));
        let per = p.cached_usages_per_account(&m);
        assert_eq!(per.len(), 1);
        assert_eq!(per[0].usage.as_ref(), Some(&u));
    }

    #[test]
    fn token_read_errors() {
        let t = TempHome::new();
        let root = t.dir.join(".claude");
        assert!(read_oauth_token_for_root(&root)
            .unwrap_err()
            .contains("로그인 필요"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".credentials.json"), r#"{"claudeAiOauth":{}}"#).unwrap();
        assert!(read_oauth_token_for_root(&root)
            .unwrap_err()
            .contains("accessToken"));
        fs::write(
            root.join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"tok"}}"#,
        )
        .unwrap();
        assert_eq!(read_oauth_token_for_root(&root).unwrap(), "tok");
    }
}
