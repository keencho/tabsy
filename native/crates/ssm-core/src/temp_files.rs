//! Claude Code 임시 파일 (`%TEMP%\claude`) 크기 보기와 끝난 세션 것 비우기.
//!
//! Claude Code 는 세션마다 `%TEMP%\claude\<프로젝트>\<세션 id>\` (scratchpad·tasks·images) 를 만들고
//! 스스로 거의 지우지 않는다. 폴더 이름 규칙은 버전마다 바뀌어 왔으므로 해석하지 않고,
//! "세션 id 모양 폴더 + 지금 실행 중이 아님 + 최근에 안 바뀜" 만 보고 지운다.
//! 대화 기록은 `~/.claude/projects` 에 따로 있어서 여기를 지워도 이어서 열기에는 영향이 없다.

use crate::paths::Paths;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 이 시간 안에 바뀐 파일이 있는 세션 폴더는 지우지 않는다 (실행 기록에 없는 세션 대비).
pub const RECENT_GUARD: Duration = Duration::from_secs(60 * 60);

/// 임시 파일 현황
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TempUsage {
    /// `%TEMP%\claude` 전체 크기
    pub total_bytes: u64,
    /// 비울 수 있는 세션 폴더 합계
    pub removable_bytes: u64,
    pub removable_count: usize,
    /// 실행 중이거나 최근에 바뀌어서 남겨 두는 세션 수
    pub kept_count: usize,
}

/// 비운 결과
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanResult {
    pub removed_count: usize,
    pub freed_bytes: u64,
    /// 다른 프로그램이 잡고 있어서 일부라도 못 지운 폴더 수
    pub failed_count: usize,
}

/// `%TEMP%\claude`
pub fn claude_temp_dir() -> PathBuf {
    std::env::temp_dir().join("claude")
}

/// 세션 id(UUID) 모양인지
fn is_session_id(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// 폴더 전체 크기와 가장 최근 수정 시각
fn dir_stat(dir: &Path) -> (u64, Option<SystemTime>) {
    let mut size = 0u64;
    let mut newest: Option<SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if let Ok(m) = md.modified() {
                newest = Some(newest.map_or(m, |n| n.max(m)));
            }
            if md.is_dir() {
                stack.push(e.path());
            } else {
                size += md.len();
            }
        }
    }
    (size, newest)
}

/// 세션 폴더 하나: (경로, 세션 id)
fn session_dirs(base: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(projects) = fs::read_dir(base) else { return out };
    for p in projects.flatten() {
        if !p.path().is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(p.path()) else { continue };
        for s in rd.flatten() {
            let name = s.file_name().to_string_lossy().to_string();
            if is_session_id(&name) && s.path().is_dir() {
                out.push((s.path(), name));
            }
        }
    }
    out
}

/// 남겨야 하는지 (실행 중이거나 최근에 바뀜)
fn keep(id: &str, newest: Option<SystemTime>, running: &HashSet<String>, now: SystemTime) -> bool {
    running.contains(id) || newest.is_some_and(|t| now.duration_since(t).unwrap_or_default() < RECENT_GUARD)
}

/// `base` 아래 현황. `running` = 지금 실행 중인 세션 id
pub fn scan_temp(base: &Path, running: &HashSet<String>, now: SystemTime) -> TempUsage {
    let mut u = TempUsage { total_bytes: dir_stat(base).0, ..Default::default() };
    for (dir, id) in session_dirs(base) {
        let (size, newest) = dir_stat(&dir);
        if keep(&id, newest, running, now) {
            u.kept_count += 1;
        } else {
            u.removable_bytes += size;
            u.removable_count += 1;
        }
    }
    u
}

/// `base` 아래 끝난 세션 폴더를 지운다. 비게 된 프로젝트 폴더도 지운다.
pub fn clean_temp(base: &Path, running: &HashSet<String>, now: SystemTime) -> CleanResult {
    let mut r = CleanResult::default();
    for (dir, id) in session_dirs(base) {
        let (size, newest) = dir_stat(&dir);
        if keep(&id, newest, running, now) {
            continue;
        }
        let _ = fs::remove_dir_all(&dir);
        if dir.exists() {
            r.failed_count += 1;
            r.freed_bytes += size.saturating_sub(dir_stat(&dir).0);
        } else {
            r.removed_count += 1;
            r.freed_bytes += size;
        }
        if let Some(parent) = dir.parent() {
            if fs::read_dir(parent).map(|mut d| d.next().is_none()).unwrap_or(false) {
                let _ = fs::remove_dir(parent);
            }
        }
    }
    r
}

/// 프로세스가 살아 있는지. 확인 못 하면 살아 있다고 본다 (지우지 않는 쪽).
#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // 없는 pid 면 ERROR_INVALID_PARAMETER, 권한 문제면 살아 있는 것
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        !ok || code == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn pid_alive(_pid: u32) -> bool {
    true
}

/// `<계정 루트>/sessions/*.json` 에서 실행 중인 세션 id
fn running_in(root: &Path, alive: &dyn Fn(u32) -> bool, out: &mut HashSet<String>) {
    let Ok(rd) = fs::read_dir(root.join("sessions")) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let (Some(id), Some(pid)) = (v["sessionId"].as_str(), v["pid"].as_u64()) else { continue };
        if alive(pid as u32) {
            out.insert(id.to_string());
        }
    }
}

impl Paths {
    /// 모든 계정에서 지금 실행 중인 세션 id
    pub fn running_session_ids(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut roots: Vec<PathBuf> = self.load_accounts().iter().map(|a| self.account_claude_root(a)).collect();
        roots.sort();
        roots.dedup();
        for r in roots {
            running_in(&r, &pid_alive, &mut out);
        }
        out
    }

    /// 임시 파일 현황 (느림: 백그라운드에서)
    pub fn temp_usage(&self) -> TempUsage {
        scan_temp(&claude_temp_dir(), &self.running_session_ids(), SystemTime::now())
    }

    /// 끝난 세션 임시 파일 비우기 (느림: 백그라운드에서)
    pub fn clean_temp(&self) -> CleanResult {
        clean_temp(&claude_temp_dir(), &self.running_session_ids(), SystemTime::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    const A: &str = "11111111-2222-3333-4444-555555555555";
    const B: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    const C: &str = "99999999-8888-7777-6666-555555555555";

    fn put(dir: &Path, rel: &str, bytes: usize) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn session_id_shape() {
        assert!(is_session_id(A));
        assert!(!is_session_id("80ab4aee1413391b"));
        assert!(!is_session_id("bash-edit-diff"));
        assert!(!is_session_id("11111111-2222-3333-4444-55555555555g"));
    }

    #[test]
    fn keeps_running_and_recent_removes_rest() {
        let h = TempHome::new();
        let base = h.dir.join("claude");
        put(&base, &format!("proj1/{A}/scratchpad/x.bin"), 100);
        put(&base, &format!("proj1/{B}/scratchpad/y.bin"), 50);
        put(&base, &format!("D--old/{C}/tasks/z.out"), 30);
        put(&base, "bash-edit-diff/keep.txt", 7);
        let running: HashSet<String> = [B.to_string()].into();

        // 지금 기준이면 전부 "최근" 이라 하나도 안 지움
        let now = SystemTime::now();
        assert_eq!(scan_temp(&base, &running, now).removable_count, 0);

        // 2시간 뒤 기준: A·C 지움, B(실행 중)·세션 아닌 폴더는 남김
        let later = now + Duration::from_secs(2 * 60 * 60);
        let u = scan_temp(&base, &running, later);
        assert_eq!((u.removable_count, u.removable_bytes, u.kept_count, u.total_bytes), (2, 130, 1, 187));
        let r = clean_temp(&base, &running, later);
        assert_eq!((r.removed_count, r.freed_bytes, r.failed_count), (2, 130, 0));
        assert!(!base.join("proj1").join(A).exists());
        assert!(base.join("proj1").join(B).exists());
        assert!(!base.join("D--old").exists(), "빈 프로젝트 폴더도 지움");
        assert!(base.join("bash-edit-diff/keep.txt").exists());
    }

    #[test]
    fn reads_running_ids_from_sessions_json() {
        let h = TempHome::new();
        let s = h.dir.join("sessions");
        fs::create_dir_all(&s).unwrap();
        fs::write(s.join("1.json"), format!(r#"{{"pid":1,"sessionId":"{A}"}}"#)).unwrap();
        fs::write(s.join("2.json"), format!(r#"{{"pid":2,"sessionId":"{B}"}}"#)).unwrap();
        fs::write(s.join("3.json"), "깨진 파일").unwrap();
        let mut out = HashSet::new();
        running_in(&h.dir, &|pid| pid == 1, &mut out);
        assert_eq!(out, [A.to_string()].into());
    }
}
