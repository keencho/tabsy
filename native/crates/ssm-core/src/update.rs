//! 자동 업데이트: 옛 Tauri 앱과 같은 방식(GitHub Releases 의 latest.json + minisign 서명 + NSIS 설치 파일).
//! 그래서 옛 앱(v1.x)도 기존 업데이트로 새 앱 설치 파일을 받고, 새 앱도 같은 곳에서 다음 버전을 받는다.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;

/// 옛 앱 tauri.conf.json 의 updater.endpoints 와 같은 주소
pub const LATEST_JSON_URL: &str = "https://github.com/keencho/simple-claude-code-session-manager/releases/latest/download/latest.json";
/// 옛 앱 tauri.conf.json 의 updater.pubkey (minisign 공개키 파일 내용을 base64 로 감싼 것)
pub const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNCQzlBRDFGOENGNzhBMjYKUldRbWl2ZU1INjNKT3o3QitsN0xwWTcvdGFwU2U5ZnE5Y2JQTGVNcGVucFpLNTV4YnMrNlpyZk0K";
/// latest.json 의 platforms 키
pub const PLATFORM: &str = "windows-x86_64";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    /// .sig 파일 내용을 base64 로 감싼 것 (Tauri 형식)
    pub signature: String,
}

#[derive(Deserialize)]
struct LatestJson {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    platforms: std::collections::HashMap<String, PlatformEntry>,
}

#[derive(Deserialize)]
struct PlatformEntry {
    signature: String,
    url: String,
}

/// latest.json 해석 (이 플랫폼 항목이 없으면 None)
pub fn parse_latest_json(text: &str) -> Result<Option<Release>, String> {
    let j: LatestJson = serde_json::from_str(text).map_err(|e| format!("latest.json 형식 오류: {e}"))?;
    Ok(j.platforms.get(PLATFORM).map(|p| Release {
        version: j.version.trim_start_matches('v').to_string(),
        notes: j.notes.unwrap_or_default(),
        url: p.url.clone(),
        signature: p.signature.clone(),
    }))
}

/// "1.2.10" > "1.2.9" 같은 숫자 비교 (앞의 v, 뒤의 -beta 같은 꼬리는 무시)
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim_start_matches('v').split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(timeout))).http_status_as_error(false).build().into()
}

/// 새 버전이 있으면 Some
pub fn check_for_update(current: &str) -> Result<Option<Release>, String> {
    let mut resp = agent(10).get(LATEST_JSON_URL).header("User-Agent", "Tabsy-updater").call().map_err(|e| format!("업데이트 확인 실패: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("업데이트 확인 실패: HTTP {}", resp.status()));
    }
    let text = resp.body_mut().read_to_string().map_err(|e| format!("업데이트 확인 실패: {e}"))?;
    Ok(parse_latest_json(&text)?.filter(|r| is_newer(&r.version, current)))
}

/// 서명 확인 (Tauri 형식: 공개키·서명 모두 minisign 파일 내용을 base64 로 감쌈)
pub fn verify_signature(data: &[u8], signature_b64: &str, pubkey_b64: &str) -> Result<(), String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let pk_text = String::from_utf8(b64.decode(pubkey_b64.trim()).map_err(|e| format!("공개키 해석 실패: {e}"))?).map_err(|e| e.to_string())?;
    let pk = minisign_verify::PublicKey::decode(&pk_text).map_err(|e| format!("공개키 해석 실패: {e}"))?;
    let sig_text = String::from_utf8(b64.decode(signature_b64.trim()).map_err(|e| format!("서명 해석 실패: {e}"))?).map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(&sig_text).map_err(|e| format!("서명 해석 실패: {e}"))?;
    pk.verify(data, &sig, true).or_else(|_| pk.verify(data, &sig, false)).map_err(|_| "서명이 맞지 않음 (받은 파일이 손상됐거나 위조됨)".to_string())
}

/// 설치 파일을 받아 서명을 확인하고 임시 폴더에 저장. 진행률은 (받은 바이트, 전체 바이트).
pub fn download(release: &Release, mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf, String> {
    let mut resp = agent(600).get(&release.url).header("User-Agent", "Tabsy-updater").call().map_err(|e| format!("받기 실패: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("받기 실패: HTTP {}", resp.status()));
    }
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let mut reader = resp.body_mut().with_config().limit(1024 * 1024 * 1024).reader();
    let mut data = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("받기 실패: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress(data.len() as u64, total);
    }
    verify_signature(&data, &release.signature, UPDATE_PUBKEY)?;
    let name = release.url.rsplit('/').next().filter(|s| s.ends_with(".exe")).unwrap_or("Tabsy-setup.exe");
    let dir = std::env::temp_dir().join("tabsy-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    std::fs::write(&path, &data).map_err(|e| format!("저장 실패: {e}"))?;
    Ok(path)
}

/// 설치 파일을 진행 창만 보이게 실행 (끝나면 설치 파일이 앱을 다시 띄움). 호출한 뒤 앱은 바로 끝내야 함
/// (설치 파일이 실행 중인 앱을 기다렸다가 바꿔 끼움).
/// NSIS 인자 (cargo-packager·Tauri 공통 템플릿): /P = 진행 창만, /R = 설치 뒤 다시 실행
pub fn launch_installer(installer: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new(installer);
    cmd.args(["/P", "/R"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(DETACHED_PROCESS);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("설치 파일 실행 실패: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("2.0.0", "1.2.9"));
        assert!(is_newer("1.2.10", "1.2.9"));
        assert!(is_newer("v2.0.1", "2.0.0"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("1.9.9", "2.0.0"));
        assert!(!is_newer("2.0.0-beta", "2.0.0"));
    }

    #[test]
    fn parse_tauri_latest_json() {
        let j = r#"{"version":"v1.2.9","notes":"고침","pub_date":"2026-11-20T00:00:00Z",
            "platforms":{"windows-x86_64":{"signature":"c2ln","url":"https://x/Setup.exe"}}}"#;
        let r = parse_latest_json(j).unwrap().unwrap();
        assert_eq!(r.version, "1.2.9");
        assert_eq!(r.url, "https://x/Setup.exe");
        assert!(parse_latest_json(r#"{"version":"1","platforms":{}}"#).unwrap().is_none());
    }

    #[test]
    fn bad_signature_rejected() {
        assert!(verify_signature(b"x", "bm9wZQ==", UPDATE_PUBKEY).is_err());
    }

    /// 실제 배포본으로 서명 확인 (네트워크 필요: cargo test -- --ignored)
    #[test]
    #[ignore]
    fn real_release_signature() {
        let r = check_for_update("0.0.0").unwrap().expect("배포본 있음");
        let p = download(&r, |_, _| {}).unwrap();
        assert!(p.exists());
    }
}
