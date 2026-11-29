//! 로컬 jsonl 토큰 사용량 집계 (오늘 / 로컬 7일 / 전체, 모델별, 세션별).
//!
//! `UsageAggregator` 는 파일별 (mtime, 길이) 와 파싱 결과를 기억해서 바뀐 파일만,
//! 그리고 뒤에 덧붙은 파일은 덧붙은 부분만 다시 읽는다. 결과는 매번 전부 읽는 것과 같다.

use crate::paths::{has_jsonl_ext, subdirs_of, Paths};
use crate::sessions::folder_matches;
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 토큰 합계.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub messages: u32,
}

impl UsageTotals {
    fn add(&mut self, u: &JsonlUsage) {
        self.input += u.input_tokens;
        self.output += u.output_tokens;
        self.cache_read += u.cache_read_input_tokens;
        self.cache_write += u.cache_creation_input_tokens;
        self.messages += 1;
    }

    /// 입력+출력+캐시 읽기+캐시 쓰기.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// 세션 하나의 사용량.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionUsage {
    pub session_id: String,
    /// 마지막으로 보인 모델 (sonnet/opus/haiku/fable)
    pub model: Option<String>,
    pub totals: UsageTotals,
    pub duration_min: u32,
    /// 로컬 시간대 RFC3339
    pub first_ts: Option<String>,
    pub last_ts: Option<String>,
}

/// 전체 사용량 보고서.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub today: UsageTotals,
    /// 오늘 0시부터 6일 전 0시 이후 (로컬 7일)
    pub week: UsageTotals,
    pub all_time: UsageTotals,
    pub by_model_today: HashMap<String, UsageTotals>,
    pub by_model_week: HashMap<String, UsageTotals>,
    pub active_session: Option<SessionUsage>,
}

#[derive(Deserialize)]
struct JsonlEntry {
    timestamp: Option<String>,
    message: Option<JsonlMessage>,
}

#[derive(Deserialize)]
struct JsonlMessage {
    model: Option<String>,
    usage: Option<JsonlUsage>,
}

#[derive(Deserialize, Default, Clone, Copy, Debug, PartialEq)]
struct JsonlUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
}

fn model_kind(s: &str) -> Option<&'static str> {
    let s = s.to_lowercase();
    if s.contains("sonnet") {
        Some("sonnet")
    } else if s.contains("opus") {
        Some("opus")
    } else if s.contains("haiku") {
        Some("haiku")
    } else if s.contains("fable") {
        Some("fable")
    } else {
        None
    }
}

/// 모델 id 를 계열 이름으로 (sonnet > opus > haiku > fable 순으로 검사).
pub fn normalize_model(m: &Option<String>) -> Option<String> {
    model_kind(m.as_deref()?).map(String::from)
}

/// jsonl 한 줄에서 뽑은 사용량 항목.
#[derive(Debug, Clone, Copy, PartialEq)]
struct UsageEntry {
    ts: Option<DateTime<FixedOffset>>,
    model: Option<&'static str>,
    usage: JsonlUsage,
}

fn parse_line(bytes: &[u8]) -> Option<UsageEntry> {
    let line = std::str::from_utf8(bytes).ok()?.trim();
    if line.is_empty() {
        return None;
    }
    let entry: JsonlEntry = serde_json::from_str(line).ok()?;
    let msg = entry.message?;
    let usage = msg.usage?;
    Some(UsageEntry {
        ts: entry
            .timestamp
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
        model: msg.model.as_deref().and_then(model_kind),
        usage,
    })
}

fn session_usage_from<'a>(
    session_id: &str,
    entries: impl Iterator<Item = &'a UsageEntry>,
) -> SessionUsage {
    let mut totals = UsageTotals::default();
    let mut first: Option<DateTime<FixedOffset>> = None;
    let mut last: Option<DateTime<FixedOffset>> = None;
    let mut model: Option<&'static str> = None;
    for e in entries {
        totals.add(&e.usage);
        if first.is_none() {
            first = e.ts;
        }
        if e.ts.is_some() {
            last = e.ts;
        }
        if e.model.is_some() {
            model = e.model;
        }
    }
    let duration_min = match (first, last) {
        (Some(a), Some(b)) => (b - a).num_minutes().max(0) as u32,
        _ => 0,
    };
    let local = |t: DateTime<FixedOffset>| t.with_timezone(&Local).to_rfc3339();
    SessionUsage {
        session_id: session_id.to_string(),
        model: model.map(String::from),
        totals,
        duration_min,
        first_ts: first.map(local),
        last_ts: last.map(local),
    }
}

/// 파일 하나의 캐시.
#[derive(Debug, Clone)]
struct FileUsage {
    mtime: Option<SystemTime>,
    len: u64,
    /// 끝이 `\n` 으로 끝난 줄들의 항목
    committed: Vec<UsageEntry>,
    /// `committed` 가 다 읽은 바이트 위치 (마지막 `\n` 다음)
    parsed_upto: u64,
    /// `parsed_upto` 바로 앞 최대 64바이트 (파일이 덮어써졌는지 확인용)
    tail_check: Vec<u8>,
    /// 끝에 `\n` 없이 남은 마지막 줄의 항목 (매번 다시 읽음)
    tail: Option<UsageEntry>,
}

impl FileUsage {
    fn entries(&self) -> impl Iterator<Item = &UsageEntry> {
        self.committed.iter().chain(self.tail.iter())
    }
}

const TAIL_CHECK: usize = 64;

/// 파일을 (가능하면 덧붙은 부분만) 읽어 캐시를 갱신한다. 열 수 없으면 None.
fn load_file(
    path: &Path,
    len: u64,
    mtime: Option<SystemTime>,
    old: Option<FileUsage>,
) -> Option<FileUsage> {
    if let Some(o) = &old {
        if o.len == len && o.mtime == mtime {
            return old;
        }
    }
    let mut f = fs::File::open(path).ok()?;
    // 덧붙기만 했는지 확인: 이전 끝부분이 그대로인지
    let mut base = old.filter(|o| {
        // 길이가 늘어난 경우만 덧붙이기로 본다 (같은 길이로 덮어쓰면 전체 다시 읽기)
        if len <= o.len || len < o.parsed_upto {
            return false;
        }
        let start = o.parsed_upto - o.tail_check.len() as u64;
        let mut buf = vec![0u8; o.tail_check.len()];
        f.seek(SeekFrom::Start(start)).is_ok()
            && f.read_exact(&mut buf).is_ok()
            && buf == o.tail_check
    });
    let offset = base.as_ref().map(|b| b.parsed_upto).unwrap_or(0);
    if f.seek(SeekFrom::Start(offset)).is_err() {
        return None;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return None;
    }
    let (mut committed, mut tail_check) = match base.take() {
        Some(b) => (b.committed, b.tail_check),
        None => (Vec::new(), Vec::new()),
    };
    let (complete, rest) = match buf.iter().rposition(|&b| b == b'\n') {
        Some(i) => buf.split_at(i + 1),
        None => buf.split_at(0),
    };
    committed.extend(complete.split(|&b| b == b'\n').filter_map(parse_line));
    if complete.len() >= TAIL_CHECK {
        tail_check = complete[complete.len() - TAIL_CHECK..].to_vec();
    } else {
        tail_check.extend_from_slice(complete);
        let drop = tail_check.len().saturating_sub(TAIL_CHECK);
        tail_check.drain(..drop);
    }
    Some(FileUsage {
        mtime,
        len,
        committed,
        parsed_upto: offset + complete.len() as u64,
        tail_check,
        tail: parse_line(rest),
    })
}

/// 목록의 jsonl 파일 정보.
struct Listed {
    path: PathBuf,
    session_id: String,
    folder: String,
    len: u64,
    mtime: Option<SystemTime>,
}

/// 모든 계정의 projects/*/*.jsonl 을 계정 순서대로 나열한다.
fn list_jsonl(paths: &Paths) -> Vec<Listed> {
    let mut out = Vec::new();
    for (_account, projects) in paths.all_projects_dirs() {
        let Some(dirs) = subdirs_of(&projects) else {
            continue;
        };
        for proj in dirs {
            let folder = proj
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let Ok(files) = fs::read_dir(&proj) else {
                continue;
            };
            for f in files.flatten() {
                let fp = f.path();
                if !has_jsonl_ext(&fp) {
                    continue;
                }
                let meta = match f.metadata() {
                    Ok(m) if m.file_type().is_symlink() => fs::metadata(&fp).ok(),
                    Ok(m) => Some(m),
                    Err(_) => None,
                };
                let Some(meta) = meta else { continue };
                if !meta.is_file() {
                    continue;
                }
                let Some(sid) = fp.file_stem().and_then(|s| s.to_str()).map(String::from) else {
                    continue;
                };
                out.push(Listed {
                    session_id: sid,
                    folder: folder.clone(),
                    len: meta.len(),
                    mtime: meta.modified().ok(),
                    path: fp,
                });
            }
        }
    }
    out
}

/// 오늘 0시(로컬)와 6일 전 0시.
fn day_bounds(now: DateTime<Local>) -> (DateTime<Local>, DateTime<Local>) {
    let midnight = now.date_naive().and_hms_opt(0, 0, 0).unwrap_or_default();
    let today_start = Local
        .from_local_datetime(&midnight)
        .earliest()
        .unwrap_or(now);
    (today_start, today_start - chrono::Duration::days(6))
}

/// 파일별 캐시를 들고 있는 사용량 집계기. 3초마다 `aggregate` 를 불러도 바뀐 파일만 읽는다.
#[derive(Debug, Default)]
pub struct UsageAggregator {
    files: HashMap<PathBuf, FileUsage>,
}

impl UsageAggregator {
    /// 빈 캐시로 만든다.
    pub fn new() -> Self {
        Self::default()
    }

    /// 캐시를 비운다.
    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// 캐시된 파일 수.
    pub fn cached_files(&self) -> usize {
        self.files.len()
    }

    /// 전체 집계. `active_session_id` 가 있으면 그 세션의 사용량도 채운다.
    pub fn aggregate(&mut self, paths: &Paths, active_session_id: Option<&str>) -> UsageReport {
        self.aggregate_at(paths, active_session_id, Local::now())
    }

    fn aggregate_at(
        &mut self,
        paths: &Paths,
        active_session_id: Option<&str>,
        now: DateTime<Local>,
    ) -> UsageReport {
        let listed = list_jsonl(paths);
        // 같은 파일이 두 계정에 걸쳐 두 번 나올 수 있다 (원본처럼 두 번 센다). 읽기는 한 번.
        let mut seen = HashSet::new();
        let jobs: Vec<(&Listed, Option<FileUsage>)> = listed
            .iter()
            .filter(|l| seen.insert(l.path.clone()))
            .map(|l| (l, self.files.remove(&l.path)))
            .collect();
        let updated: Vec<(PathBuf, Option<FileUsage>)> = jobs
            .into_par_iter()
            .map(|(l, old)| (l.path.clone(), load_file(&l.path, l.len, l.mtime, old)))
            .collect();
        self.files = updated
            .into_iter()
            .filter_map(|(p, f)| f.map(|f| (p, f)))
            .collect();

        let (today_start, week_start) = day_bounds(now);
        let mut today = UsageTotals::default();
        let mut week = UsageTotals::default();
        let mut all_time = UsageTotals::default();
        let mut by_model_today: HashMap<String, UsageTotals> = HashMap::new();
        let mut by_model_week: HashMap<String, UsageTotals> = HashMap::new();
        let mut active_session = None;
        for l in &listed {
            let Some(fu) = self.files.get(&l.path) else {
                continue;
            };
            for e in fu.entries() {
                all_time.add(&e.usage);
                if let Some(t) = e.ts {
                    if t >= week_start {
                        week.add(&e.usage);
                        if let Some(m) = e.model {
                            by_model_week
                                .entry(m.to_string())
                                .or_default()
                                .add(&e.usage);
                        }
                    }
                    if t >= today_start {
                        today.add(&e.usage);
                        if let Some(m) = e.model {
                            by_model_today
                                .entry(m.to_string())
                                .or_default()
                                .add(&e.usage);
                        }
                    }
                }
            }
            if Some(l.session_id.as_str()) == active_session_id {
                active_session = Some(session_usage_from(&l.session_id, fu.entries()));
            }
        }
        UsageReport {
            today,
            week,
            all_time,
            by_model_today,
            by_model_week,
            active_session,
        }
    }

    /// 세션 하나의 사용량 (그 파일만 갱신). 계정 순서로 처음 찾은 파일을 쓴다.
    pub fn session_usage(&mut self, paths: &Paths, session_id: &str) -> Option<SessionUsage> {
        let file = find_session_file(paths, session_id)?;
        let meta = fs::metadata(&file).ok()?;
        let old = self.files.remove(&file);
        let fu = load_file(&file, meta.len(), meta.modified().ok(), old)?;
        let su = session_usage_from(session_id, fu.entries());
        self.files.insert(file, fu);
        Some(su)
    }
}

fn find_session_file(paths: &Paths, session_id: &str) -> Option<PathBuf> {
    let name = format!("{}.jsonl", session_id);
    for (_account, projects) in paths.all_projects_dirs() {
        let Some(dirs) = subdirs_of(&projects) else {
            continue;
        };
        for p in dirs {
            let file = p.join(&name);
            if file.is_file() {
                return Some(file);
            }
        }
    }
    None
}

impl Paths {
    /// 캐시 없이 한 번 전체 집계 (원본 `aggregate_usage`). 주기적으로 부를 땐 `UsageAggregator` 를 쓴다.
    pub fn aggregate_usage(&self, active_session_id: Option<&str>) -> UsageReport {
        UsageAggregator::new().aggregate(self, active_session_id)
    }

    /// 세션 하나의 사용량 (파일 하나만 읽음). 없으면 None.
    pub fn get_session_usage(&self, session_id: &str) -> Option<SessionUsage> {
        let file = find_session_file(self, session_id)?;
        let fu = load_file(&file, 0, None, None)?;
        Some(session_usage_from(session_id, fu.entries()))
    }

    /// `since_ms`(유닉스 밀리초) 이후 수정된 jsonl 중 가장 최근 것의 세션 id.
    /// `project` 에 cwd 경로(또는 프로젝트 폴더명)를 주면 그 프로젝트 폴더 안에서만 찾는다.
    pub fn find_new_session_since(&self, since_ms: i64, project: Option<&str>) -> Option<String> {
        let threshold = std::time::UNIX_EPOCH
            .checked_add(std::time::Duration::from_millis(since_ms.max(0) as u64))?;
        let mut best: Option<(SystemTime, String)> = None;
        for l in list_jsonl(self) {
            if let Some(p) = project {
                if !folder_matches(&l.folder, p) {
                    continue;
                }
            }
            let Some(mtime) = l.mtime else { continue };
            if mtime < threshold {
                continue;
            }
            if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                best = Some((mtime, l.session_id));
            }
        }
        best.map(|(_, s)| s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;
    use std::io::Write;

    #[test]
    fn normalize_model_recognizes_fable() {
        assert_eq!(
            normalize_model(&Some("claude-fable-5".into())).as_deref(),
            Some("fable")
        );
        assert_eq!(
            normalize_model(&Some("claude-sonnet-5".into())).as_deref(),
            Some("sonnet")
        );
        assert_eq!(normalize_model(&Some("unknown-model".into())), None);
    }

    /// 원본 알고리즘 그대로 (파일 전체를 매번 읽음) — 비교 기준.
    fn reference(paths: &Paths, active: Option<&str>, now: DateTime<Local>) -> UsageReport {
        let (today_start, week_start) = day_bounds(now);
        let mut r = UsageReport {
            today: Default::default(),
            week: Default::default(),
            all_time: Default::default(),
            by_model_today: HashMap::new(),
            by_model_week: HashMap::new(),
            active_session: None,
        };
        for l in list_jsonl(paths) {
            let content = fs::read_to_string(&l.path).unwrap();
            let entries: Vec<UsageEntry> = content
                .lines()
                .filter_map(|x| parse_line(x.as_bytes()))
                .collect();
            for e in &entries {
                r.all_time.add(&e.usage);
                if let Some(t) = e.ts {
                    if t >= week_start {
                        r.week.add(&e.usage);
                        if let Some(m) = e.model {
                            r.by_model_week.entry(m.into()).or_default().add(&e.usage);
                        }
                    }
                    if t >= today_start {
                        r.today.add(&e.usage);
                        if let Some(m) = e.model {
                            r.by_model_today.entry(m.into()).or_default().add(&e.usage);
                        }
                    }
                }
            }
            if Some(l.session_id.as_str()) == active {
                r.active_session = Some(session_usage_from(&l.session_id, entries.iter()));
            }
        }
        r
    }

    fn line(ts: &str, model: &str, input: u64) -> String {
        format!(
            r#"{{"timestamp":"{ts}","message":{{"model":"{model}","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":{input},"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4}}}}}}"#
        )
    }

    #[test]
    fn aggregator_matches_reference_and_handles_appends() {
        let t = TempHome::new();
        let p = t.paths();
        let proj = p.default_projects_dir().join("Z--nope");
        fs::create_dir_all(&proj).unwrap();
        let now = Local::now();
        let today = now.to_rfc3339();
        let three_days = (now - chrono::Duration::days(3)).to_rfc3339();
        let old = (now - chrono::Duration::days(30)).to_rfc3339();

        let f1 = proj.join("a.jsonl");
        fs::write(
            &f1,
            format!(
                "{}\n{{broken\n{}\n{{\"type\":\"user\"}}\n\n{}\n",
                line(&old, "claude-opus-4", 10),
                line(&three_days, "claude-sonnet-5", 20),
                line(&today, "claude-fable-5", 30)
            ),
        )
        .unwrap();
        // 끝에 개행 없는 줄
        fs::write(proj.join("b.jsonl"), line(&today, "claude-haiku-4", 5)).unwrap();

        let mut agg = UsageAggregator::new();
        let r = agg.aggregate_at(&p, Some("a"), now);
        assert_eq!(r, reference(&p, Some("a"), now));
        assert_eq!(r.all_time.messages, 4);
        assert_eq!(r.week.messages, 3);
        assert_eq!(r.today.messages, 2);
        assert_eq!(r.by_model_today["fable"].input, 30);
        assert_eq!(r.by_model_week["sonnet"].input, 20);
        let a = r.active_session.unwrap();
        assert_eq!(a.model.as_deref(), Some("fable"));
        assert_eq!(a.totals.messages, 3);

        // 덧붙이기: 줄 일부만 먼저 쓰고, 나머지를 나중에
        let full = line(&today, "claude-opus-4", 100);
        let (h1, h2) = full.split_at(40);
        let mut fh = fs::OpenOptions::new().append(true).open(&f1).unwrap();
        fh.write_all(h1.as_bytes()).unwrap();
        drop(fh);
        let r = agg.aggregate_at(&p, Some("a"), now);
        assert_eq!(r, reference(&p, Some("a"), now));
        let mut fh = fs::OpenOptions::new().append(true).open(&f1).unwrap();
        fh.write_all(format!("{h2}\n").as_bytes()).unwrap();
        drop(fh);
        let r = agg.aggregate_at(&p, Some("a"), now);
        assert_eq!(r, reference(&p, Some("a"), now));
        assert_eq!(r.by_model_today["opus"].input, 100);

        // b 에 개행 + 새 줄 덧붙이기 (꼬리 줄이 committed 로 바뀜)
        let mut fh = fs::OpenOptions::new()
            .append(true)
            .open(proj.join("b.jsonl"))
            .unwrap();
        fh.write_all(format!("\n{}\n", line(&today, "claude-haiku-4", 6)).as_bytes())
            .unwrap();
        drop(fh);
        let r = agg.aggregate_at(&p, None, now);
        assert_eq!(r, reference(&p, None, now));
        assert_eq!(r.by_model_today["haiku"].input, 11);

        // 덮어쓰기 (더 짧게) → 전체 다시 읽기
        fs::write(&f1, format!("{}\n", line(&today, "claude-sonnet-5", 1))).unwrap();
        let r = agg.aggregate_at(&p, None, now);
        assert_eq!(r, reference(&p, None, now));

        // 같은 길이로 덮어쓰기 (꼬리는 같아도 전체 다시 읽어야 함)
        let a_line = format!("{}\n", line(&today, "claude-sonnet-5", 7));
        fs::write(&f1, &a_line).unwrap();
        let r = agg.aggregate_at(&p, None, now);
        assert_eq!(r, reference(&p, None, now));
        assert_eq!(r.by_model_today["sonnet"].input, 7);

        // 파일 삭제 → 캐시에서도 빠짐
        fs::remove_file(proj.join("b.jsonl")).unwrap();
        let r = agg.aggregate_at(&p, None, now);
        assert_eq!(r, reference(&p, None, now));
        assert_eq!(agg.cached_files(), 1);

        // 세션 사용량 / 새 세션 찾기
        let su = p.get_session_usage("a").unwrap();
        assert_eq!(su.totals.input, 7);
        assert_eq!(agg.session_usage(&p, "a"), Some(su));
        assert!(p.get_session_usage("zzz").is_none());
        assert_eq!(p.find_new_session_since(0, None).as_deref(), Some("a"));
        assert_eq!(
            p.find_new_session_since(0, Some("Z:\\nope")).as_deref(),
            Some("a")
        );
        assert_eq!(p.find_new_session_since(0, Some("Z:\\other")), None);
        assert_eq!(p.find_new_session_since(i64::MAX / 2, None), None);
    }
}
