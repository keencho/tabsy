//! 세션 스캔·프로젝트 목록·삭제, 폴더명 ↔ 경로 변환.

use crate::labels::Labels;
use crate::paths::{has_jsonl_ext, jsonl_files_in, read_json, subdirs_of, Paths};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

// --- sessions-index.json ---

#[derive(Debug, Deserialize)]
struct IndexEntry {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "firstPrompt", default)]
    first_prompt: Option<String>,
    summary: Option<String>,
    #[serde(rename = "messageCount", default)]
    message_count: u32,
    created: Option<String>,
    modified: Option<String>,
    #[serde(rename = "gitBranch", default)]
    git_branch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SessionsIndex {
    #[serde(default)]
    entries: Vec<IndexEntry>,
    #[serde(rename = "originalPath", default)]
    original_path: Option<String>,
}

/// 세션 목록 항목 (원본과 같은 필드).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub first_prompt: String,
    pub summary: String,
    pub message_count: u32,
    pub created: String,
    pub modified: String,
    pub git_branch: String,
    pub project_path: String,
    pub project_folder: String,
    pub labels: Vec<String>,
    pub custom_title: String,
    #[serde(default)]
    pub account_name: String,
    /// Claude Code 가 붙인 자동 제목 (jsonl 의 마지막 ai-title)
    #[serde(default)]
    pub ai_title: String,
    /// claude -p / SDK 로 생긴 일회성 세션
    #[serde(default)]
    pub is_oneshot: bool,
}

/// 프로젝트 목록 항목. 여러 계정에 같은 폴더가 있으면 합친다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub folder_name: String,
    pub project_path: String,
    pub session_count: u32,
    #[serde(default)]
    pub account_names: Vec<String>,
}

/// jsonl 끝 256KiB 에서 마지막 `"type":"ai-title"` 레코드의 aiTitle (옛 앱 extract_ai_title)
pub fn extract_ai_title(path: &Path) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    const TAIL: u64 = 256 * 1024;
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > TAIL {
        f.seek(SeekFrom::Start(len - TAIL)).ok()?;
    }
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut f, &mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines().rev().filter(|l| l.contains("\"type\":\"ai-title\"")).find_map(|l| {
        let v: serde_json::Value = serde_json::from_str(l).ok()?;
        let t = v.get("aiTitle")?.as_str()?.trim().to_string();
        (!t.is_empty()).then_some(t)
    })
}

/// 앞 30줄에서 처음 나오는 entrypoint 가 sdk- 로 시작하면 일회성 (옛 앱 is_oneshot_session)
pub fn is_oneshot_session(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else { return false };
    for line in BufReader::new(file).lines().take(30) {
        let Ok(line) = line else { return false };
        if let Some(i) = line.find("\"entrypoint\":\"") {
            return line[i + 14..].starts_with("sdk-");
        }
    }
    false
}

/// 파일별 (수정 시각, ai_title, 일회성) 캐시: 10초마다 다시 훑어도 바뀐 파일만 읽음
fn jsonl_meta(path: &Path) -> (String, bool) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::SystemTime;
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, (SystemTime, u64, String, bool)>>> = OnceLock::new();
    let meta = fs::metadata(path).ok();
    let key = meta.as_ref().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((t, l)) = key {
        if let Some((ct, cl, title, one)) = cache.lock().unwrap().get(path) {
            if *ct == t && *cl == l {
                return (title.clone(), *one);
            }
        }
    }
    let title = extract_ai_title(path).unwrap_or_default();
    let one = is_oneshot_session(path);
    if let Some((t, l)) = key {
        cache.lock().unwrap().insert(path.to_path_buf(), (t, l, title.clone(), one));
    }
    (title, one)
}

/// jsonl 앞 30줄에서 첫 user 프롬프트(200자)를 찾는다.
/// 깨진 줄·형식이 다른 줄은 그 줄만 건너뛴다.
pub fn extract_first_prompt_from_jsonl(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(16384, file);
    let mut buf = Vec::new();
    for _ in 0..30 {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(p) = first_prompt_from_line(&line) {
            return Some(p);
        }
    }
    None
}

fn first_prompt_from_line(line: &str) -> Option<String> {
    if !line.contains("\"type\":\"user\"") && !line.contains("\"type\": \"user\"") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("user") {
        return None;
    }
    let msg = v.get("message")?;
    if msg.get("role").and_then(|r| r.as_str()) != Some("user") {
        return None;
    }
    match msg.get("content")? {
        serde_json::Value::String(s) => Some(s.chars().take(200).collect()),
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter(|item| item.get("type").and_then(|t| t.as_str()) == Some("text"))
            .find_map(|item| item.get("text").and_then(|t| t.as_str()))
            .map(|text| text.chars().take(200).collect()),
        _ => None,
    }
}

fn estimate_message_count(path: &Path) -> u32 {
    fs::metadata(path)
        .map(|m| std::cmp::max(1, (m.len() / 2048) as u32))
        .unwrap_or(1)
}

fn file_time_to_rfc3339(path: &Path, use_modified: bool) -> String {
    fs::metadata(path)
        .ok()
        .and_then(|m| {
            if use_modified {
                m.modified().ok()
            } else {
                m.created().ok()
            }
        })
        .map(|t| {
            let dt: chrono::DateTime<chrono::Utc> = t.into();
            dt.to_rfc3339()
        })
        .unwrap_or_default()
}

/// Claude 프로젝트 폴더명 → 실제 경로. `--` → `:\`, `-` 는 `\` 또는 `-` 중
/// 실제 존재하는 경로를 백트래킹으로 찾는다 (없으면 모두 `\`).
pub fn decode_folder_to_path(folder: &str) -> String {
    let mut result = String::new();
    let mut chars = folder.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '-' {
            if chars.peek() == Some(&'-') {
                chars.next();
                result.push(':');
                result.push('\\');
            } else {
                result.push('\x00');
            }
        } else {
            result.push(ch);
        }
    }
    resolve_ambiguous_path(&result)
}

fn resolve_ambiguous_path(template: &str) -> String {
    let parts: Vec<&str> = template.split('\x00').collect();
    if parts.len() <= 1 {
        return template.replace('\x00', "-");
    }
    fn find_best(parts: &[&str], idx: usize, current: String) -> Option<String> {
        if idx >= parts.len() {
            return if Path::new(&current).exists() {
                Some(current)
            } else {
                None
            };
        }
        if idx == 0 {
            return find_best(parts, 1, parts[0].to_string());
        }
        let with_sep = format!("{}\\{}", current, parts[idx]);
        if let Some(r) = find_best(parts, idx + 1, with_sep) {
            return Some(r);
        }
        let with_hyphen = format!("{}-{}", current, parts[idx]);
        find_best(parts, idx + 1, with_hyphen)
    }
    if let Some(resolved) = find_best(&parts, 0, String::new()) {
        return resolved;
    }
    parts.join("\\")
}

/// 경로 → Claude 프로젝트 폴더명 (Claude Code 규칙: 영숫자 외 문자는 모두 `-`).
pub fn encode_path_to_folder(path: &str) -> String {
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// 폴더 이름이 주어진 cwd(또는 폴더명)에 해당하는지. 대소문자 무시.
pub(crate) fn folder_matches(folder: &str, cwd_or_folder: &str) -> bool {
    if folder == cwd_or_folder {
        return true;
    }
    let enc = encode_path_to_folder(cwd_or_folder.trim_end_matches(['\\', '/']));
    if folder.eq_ignore_ascii_case(&enc) {
        return true;
    }
    // 아주 긴 경로는 Claude 가 잘라서 뒤에 해시를 붙인다 → 앞 200자로 비교
    enc.len() > 200
        && folder.len() >= 200
        && folder.is_char_boundary(200)
        && folder[..200].eq_ignore_ascii_case(&enc[..200])
}

fn read_index(project_dir: &Path) -> Option<SessionsIndex> {
    let index_path = project_dir.join("sessions-index.json");
    if index_path.exists() {
        read_json(&index_path)
    } else {
        None
    }
}

fn scan_project(
    project_dir: &Path,
    folder_name: &str,
    account_name: &str,
    labels: &Labels,
    titles: &HashMap<String, String>,
) -> Vec<SessionInfo> {
    let index = read_index(project_dir);
    let project_path = index
        .as_ref()
        .and_then(|i| i.original_path.clone())
        .unwrap_or_else(|| decode_folder_to_path(folder_name));
    let indexed: HashMap<&str, &IndexEntry> = index
        .as_ref()
        .map(|idx| {
            idx.entries
                .iter()
                .map(|e| (e.session_id.as_str(), e))
                .collect()
        })
        .unwrap_or_default();
    jsonl_files_in(project_dir)
        .into_iter()
        .map(|file_path| {
            let session_id = file_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let labels_vec = labels.labels.get(&session_id).cloned().unwrap_or_default();
            let custom_title = titles.get(&session_id).cloned().unwrap_or_default();
            let (ai_title, is_oneshot) = jsonl_meta(&file_path);
            if let Some(idx) = indexed.get(session_id.as_str()) {
                SessionInfo {
                    first_prompt: idx.first_prompt.clone().unwrap_or_default(),
                    summary: idx.summary.clone().unwrap_or_default(),
                    message_count: idx.message_count,
                    created: idx.created.clone().unwrap_or_default(),
                    modified: idx.modified.clone().unwrap_or_default(),
                    git_branch: idx.git_branch.clone().unwrap_or_default(),
                    session_id,
                    project_path: project_path.clone(),
                    project_folder: folder_name.to_string(),
                    labels: labels_vec,
                    custom_title,
                    account_name: account_name.to_string(),
                    ai_title,
                    is_oneshot,
                }
            } else {
                SessionInfo {
                    first_prompt: extract_first_prompt_from_jsonl(&file_path).unwrap_or_default(),
                    summary: String::new(),
                    message_count: estimate_message_count(&file_path),
                    created: file_time_to_rfc3339(&file_path, false),
                    modified: file_time_to_rfc3339(&file_path, true),
                    git_branch: String::new(),
                    session_id,
                    project_path: project_path.clone(),
                    project_folder: folder_name.to_string(),
                    labels: labels_vec,
                    custom_title,
                    account_name: account_name.to_string(),
                    ai_title,
                    is_oneshot,
                }
            }
        })
        .collect()
}

/// 정렬 키: 파싱된 시각(밀리초)이 있는 것이 먼저(최신 순), 그다음 문자열.
fn modified_key(s: &str) -> (Option<i64>, &str) {
    (
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.timestamp_millis()),
        s,
    )
}

/// 세션을 modified 내림차순으로 정렬한다 (시각으로 비교, 파싱 실패는 문자열 비교로 뒤쪽).
pub fn sort_sessions_by_modified(sessions: &mut [SessionInfo]) {
    sessions.par_sort_by(|a, b| modified_key(&b.modified).cmp(&modified_key(&a.modified)));
}

fn folder_name_of(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

fn cleanup_empty_project(project_dir: &Path) {
    let has_sessions = fs::read_dir(project_dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                let p = e.path();
                !p.is_dir() && has_jsonl_ext(&p)
            })
        })
        .unwrap_or(false);
    if !has_sessions {
        let _ = fs::remove_dir_all(project_dir);
    }
}

impl Paths {
    /// 모든 계정의 모든 세션을 스캔한다 (modified 최신 순).
    pub fn scan_all_sessions(&self) -> Result<Vec<SessionInfo>, String> {
        let labels = self.load_labels();
        let titles = self.load_session_titles();
        let mut all: Vec<SessionInfo> = Vec::new();
        for (account_name, projects_dir) in self.all_projects_dirs() {
            if !projects_dir.exists() {
                continue;
            }
            let Some(project_dirs) = subdirs_of(&projects_dir) else {
                continue;
            };
            let mut scanned: Vec<SessionInfo> = project_dirs
                .par_iter()
                .flat_map(|dir| {
                    scan_project(dir, &folder_name_of(dir), &account_name, &labels, &titles)
                })
                .collect();
            all.append(&mut scanned);
        }
        sort_sessions_by_modified(&mut all);
        Ok(all)
    }

    /// 프로젝트 목록 (계정 간 같은 폴더는 합침, project_path 오름차순).
    pub fn get_projects(&self) -> Result<Vec<ProjectInfo>, String> {
        let mut by_folder: HashMap<String, ProjectInfo> = HashMap::new();
        for (account_name, projects_dir) in self.all_projects_dirs() {
            if !projects_dir.exists() {
                continue;
            }
            let Some(project_dirs) = subdirs_of(&projects_dir) else {
                continue;
            };
            let scanned: Vec<ProjectInfo> = project_dirs
                .par_iter()
                .map(|path| {
                    let folder_name = folder_name_of(path);
                    let session_count = jsonl_files_in(path).len() as u32;
                    let project_path = read_index(path)
                        .and_then(|i| i.original_path)
                        .unwrap_or_else(|| decode_folder_to_path(&folder_name));
                    ProjectInfo {
                        folder_name,
                        project_path,
                        session_count,
                        account_names: vec![account_name.clone()],
                    }
                })
                .collect();
            for p in scanned {
                by_folder
                    .entry(p.folder_name.clone())
                    .and_modify(|existing| {
                        existing.session_count += p.session_count;
                        if !existing.account_names.contains(&account_name) {
                            existing.account_names.push(account_name.clone());
                        }
                    })
                    .or_insert(p);
            }
        }
        let mut projects: Vec<ProjectInfo> = by_folder.into_values().collect();
        projects.sort_by(|a, b| a.project_path.cmp(&b.project_path));
        Ok(projects)
    }

    fn projects_dir_or_default(&self, account_name: Option<&str>) -> Result<PathBuf, String> {
        match account_name {
            Some(n) => self
                .projects_dir_for_account_name(n)
                .ok_or_else(|| "계정 dir 없음".to_string()),
            None => Ok(self.default_projects_dir()),
        }
    }

    /// 세션 하나를 지운다: jsonl, sid 폴더, sessions-index entries, 라벨·제목·계정 고정,
    /// 그리고 세션이 남지 않은 프로젝트 폴더. `account_name` 이 None 이면 기본 계정.
    pub fn delete_session(
        &self,
        session_id: &str,
        project_folder: &str,
        account_name: Option<&str>,
    ) -> Result<(), String> {
        let project_dir = self
            .projects_dir_or_default(account_name)?
            .join(project_folder);
        let jsonl_path = project_dir.join(format!("{}.jsonl", session_id));
        if jsonl_path.exists() {
            fs::remove_file(&jsonl_path).map_err(|e| e.to_string())?;
        }
        let data_dir = project_dir.join(session_id);
        if data_dir.is_dir() {
            fs::remove_dir_all(&data_dir).map_err(|e| e.to_string())?;
        }
        let index_path = project_dir.join("sessions-index.json");
        if index_path.exists() {
            if let Some(mut index) = read_json::<serde_json::Value>(&index_path) {
                if let Some(entries) = index.get_mut("entries").and_then(|e| e.as_array_mut()) {
                    entries.retain(|e| {
                        e.get("sessionId").and_then(|s| s.as_str()) != Some(session_id)
                    });
                }
                let _ = fs::write(
                    &index_path,
                    serde_json::to_string_pretty(&index).unwrap_or_default(),
                );
            }
        }
        let mut labels = self.load_labels();
        labels.labels.remove(session_id);
        let _ = self.save_labels(&labels);
        let mut titles = self.load_session_titles();
        titles.remove(session_id);
        let _ = self.save_session_titles(&titles);
        let mut smap = self.load_session_account_map();
        smap.remove(session_id);
        let _ = self.save_session_account_map(&smap);
        cleanup_empty_project(&project_dir);
        Ok(())
    }

    /// 프로젝트 폴더의 세션을 모두 지우고 지운 개수를 돌려준다.
    /// `account_name` 이 None 이면 모든 계정의 같은 폴더를 지운다.
    pub fn delete_project_sessions(
        &self,
        project_folder: &str,
        account_name: Option<&str>,
    ) -> Result<u32, String> {
        let target_dirs: Vec<PathBuf> = match account_name {
            Some(n) => self
                .projects_dir_for_account_name(n)
                .into_iter()
                .map(|d| d.join(project_folder))
                .collect(),
            None => self
                .all_projects_dirs()
                .into_iter()
                .map(|(_, d)| d.join(project_folder))
                .collect(),
        };
        let mut deleted = 0u32;
        let mut labels = self.load_labels();
        let mut titles = self.load_session_titles();
        let mut smap = self.load_session_account_map();
        for project_dir in target_dirs {
            if !project_dir.exists() {
                continue;
            }
            let entries: Vec<_> = match fs::read_dir(&project_dir) {
                Ok(r) => r.flatten().collect(),
                Err(_) => continue,
            };
            for entry in &entries {
                let path = entry.path();
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                if let Some(sid) = name.strip_suffix(".jsonl") {
                    labels.labels.remove(sid);
                    titles.remove(sid);
                    smap.remove(sid);
                    let data_dir = project_dir.join(sid);
                    if data_dir.is_dir() {
                        let _ = fs::remove_dir_all(&data_dir);
                    }
                    let _ = fs::remove_file(&path);
                    deleted += 1;
                }
            }
            let _ = fs::remove_file(project_dir.join("sessions-index.json"));
            cleanup_empty_project(&project_dir);
        }
        let _ = self.save_labels(&labels);
        let _ = self.save_session_titles(&titles);
        let _ = self.save_session_account_map(&smap);
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    #[test]
    fn decode_folder_basic() {
        // 존재하지 않는 경로 → 모두 `\`
        assert_eq!(
            decode_folder_to_path("Z--nope-ssm-xyz"),
            "Z:\\nope\\ssm\\xyz"
        );
        // `-` 가 없으면 그대로
        assert_eq!(decode_folder_to_path("Z--abc"), "Z:\\abc");
    }

    #[cfg(windows)]
    #[test]
    fn decode_folder_backtracks_to_existing_hyphen() {
        let t = TempHome::new();
        let real = t.dir.join("my-proj").join("sub");
        fs::create_dir_all(&real).unwrap();
        let s = real.to_string_lossy().to_string();
        let folder = s.replacen(":\\", "--", 1).replace('\\', "-");
        assert_eq!(
            decode_folder_to_path(&folder).to_lowercase(),
            s.to_lowercase()
        );
    }

    #[test]
    fn encode_and_match_folder() {
        assert_eq!(encode_path_to_folder("C:\\work\\my.app"), "C--work-my-app");
        assert!(folder_matches("C--work-my-app", "c:\\work\\my.app\\"));
        assert!(folder_matches("C--work-my-app", "C--work-my-app"));
        assert!(!folder_matches("C--work-other", "C:\\work\\my.app"));
    }

    #[test]
    fn first_prompt_skips_broken_lines() {
        let t = TempHome::new();
        let f = t.dir.join("s.jsonl");
        let lines = [
            r#"{"type":"summary","summary":"x"}"#,
            r#"{"type":"user", broken json"#,
            r#"{"type":"user","noMessage":true}"#,
            r#"{"type":"user","message":{"role":"user"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"image"},{"type":"text","text":"안녕 세상"}]}}"#,
        ];
        let mut bytes = lines.join("\n").into_bytes();
        bytes.splice(0..0, b"\xff\xfe garbage\n".iter().copied());
        fs::write(&f, bytes).unwrap();
        assert_eq!(
            extract_first_prompt_from_jsonl(&f).as_deref(),
            Some("안녕 세상")
        );

        let long = "가".repeat(300);
        fs::write(
            &f,
            format!(r#"{{"type": "user","message":{{"role":"user","content":"{long}"}}}}"#),
        )
        .unwrap();
        assert_eq!(
            extract_first_prompt_from_jsonl(&f).unwrap().chars().count(),
            200
        );

        let mut many = String::new();
        for _ in 0..30 {
            many.push_str("{}\n");
        }
        many.push_str(r#"{"type":"user","message":{"role":"user","content":"late"}}"#);
        fs::write(&f, many).unwrap();
        assert_eq!(extract_first_prompt_from_jsonl(&f), None);
    }

    #[test]
    fn ai_title_and_oneshot() {
        let t = TempHome::new();
        let f = t.dir.join("a.jsonl");
        fs::write(&f, concat!(
            "{\"type\":\"user\",\"entrypoint\":\"sdk-cli\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}
",
            "{\"type\":\"ai-title\",\"aiTitle\":\"첫 제목\",\"sessionId\":\"a\"}
",
            "{\"type\":\"ai-title\",\"aiTitle\":\" 두 번째 \",\"sessionId\":\"a\"}
",
        )).unwrap();
        assert_eq!(extract_ai_title(&f).as_deref(), Some("두 번째"));
        assert!(is_oneshot_session(&f));
        fs::write(&f, "{\"type\":\"user\",\"entrypoint\":\"cli\"}
").unwrap();
        assert!(!is_oneshot_session(&f));
        assert_eq!(extract_ai_title(&f), None);
    }

    #[test]
    fn sort_uses_parsed_time() {
        let mk = |m: &str| SessionInfo {
            session_id: m.into(),
            first_prompt: String::new(),
            summary: String::new(),
            message_count: 0,
            created: String::new(),
            modified: m.into(),
            git_branch: String::new(),
            project_path: String::new(),
            project_folder: String::new(),
            labels: vec![],
            custom_title: String::new(),
            account_name: String::new(),
            ai_title: String::new(),
            is_oneshot: false,
        };
        let mut v = vec![
            mk(""),
            mk("2026-01-01T10:00:00.000Z"),
            mk("2026-01-01T11:30:00+02:00"), // = 09:30Z, 문자열로는 더 큼
            mk("garbage"),
            mk("2026-01-02T00:00:00+00:00"),
        ];
        sort_sessions_by_modified(&mut v);
        let order: Vec<&str> = v.iter().map(|s| s.modified.as_str()).collect();
        assert_eq!(
            order,
            vec![
                "2026-01-02T00:00:00+00:00",
                "2026-01-01T10:00:00.000Z",
                "2026-01-01T11:30:00+02:00",
                "garbage",
                ""
            ]
        );
    }

    #[test]
    fn scan_and_delete() {
        let t = TempHome::new();
        let p = t.paths();
        let proj = p.default_projects_dir().join("Z--nope-proj");
        fs::create_dir_all(proj.join("s2")).unwrap();
        fs::write(
            proj.join("s1.jsonl"),
            r#"{"type":"user","message":{"role":"user","content":"hi"}}"#,
        )
        .unwrap();
        fs::write(proj.join("s2.jsonl"), "").unwrap();
        fs::write(
            proj.join("sessions-index.json"),
            r#"{"originalPath":"Z:\\nope\\proj","entries":[{"sessionId":"s2","firstPrompt":"idx","messageCount":7,"modified":"2020-01-01T00:00:00Z"},{"sessionId":"gone"}]}"#,
        )
        .unwrap();
        // 두 번째 계정
        p.add_account("work", None, None).unwrap();
        let wproj = t.dir.join(".claude-accounts/work/projects/Z--nope-proj");
        fs::create_dir_all(&wproj).unwrap();
        fs::write(wproj.join("w1.jsonl"), "").unwrap();

        p.set_labels("s2", vec!["L".into()]).unwrap();
        p.set_session_title("s2", "T").unwrap();
        p.set_session_account_mapping("s2", Some("work".into()))
            .unwrap();

        let all = p.scan_all_sessions().unwrap();
        assert_eq!(all.len(), 3);
        let s1 = all.iter().find(|s| s.session_id == "s1").unwrap();
        assert_eq!(s1.first_prompt, "hi");
        assert_eq!(s1.project_path, "Z:\\nope\\proj");
        assert_eq!(s1.account_name, "default");
        let s2 = all.iter().find(|s| s.session_id == "s2").unwrap();
        assert_eq!((s2.first_prompt.as_str(), s2.message_count), ("idx", 7));
        assert_eq!(s2.labels, vec!["L"]);
        assert_eq!(s2.custom_title, "T");
        assert_eq!(all.last().unwrap().session_id, "s2", "2020년이 가장 오래됨");
        assert_eq!(
            all.iter()
                .find(|s| s.session_id == "w1")
                .unwrap()
                .account_name,
            "work"
        );

        let projects = p.get_projects().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].session_count, 3);
        assert_eq!(projects[0].account_names, vec!["default", "work"]);

        p.delete_session("s2", "Z--nope-proj", None).unwrap();
        assert!(!proj.join("s2").exists());
        let idx: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(proj.join("sessions-index.json")).unwrap())
                .unwrap();
        assert_eq!(idx["entries"].as_array().unwrap().len(), 1);
        assert!(p.load_labels().labels.is_empty());
        assert!(p.load_session_titles().is_empty());
        assert!(p.load_session_account_map().is_empty());
        assert!(proj.exists());

        assert_eq!(p.delete_project_sessions("Z--nope-proj", None).unwrap(), 2);
        assert!(!proj.exists());
        assert!(!wproj.exists());
        assert!(p.scan_all_sessions().unwrap().is_empty());
    }
}
