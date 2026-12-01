//! Claude Code 실행 파일 지키기: 점검 · 복구 · 찌꺼기 정리 · 업데이트를 한 곳에서 한 번만.
//!
//! 왜: claude 는 실행될 때마다 스스로 업데이트를 시도한다. Tabsy 가 세션 여러 개를 거의 동시에 띄우면
//! 각 claude 가 동시에 `~/.local/bin/claude.exe` 를 바꿔 끼우려다 부딪혀서
//! `claude.exe.new.*`/`claude.exe.old.*` 만 남고 `claude.exe` 가 없어지는 일이 생긴다.
//! 그래서 Tabsy 가 띄우는 claude 는 자동 업데이트를 끄고([`NO_AUTO_UPDATE_ENV`]),
//! 업데이트는 여기서 Windows 이름 있는 뮤텍스를 잡고 `claude update` 를 한 번만 돌린다.
//!
//! 안전 규칙
//! - `claude update` 는 절대 죽이지 않는다 (바꿔 끼우는 도중 끊기면 exe 가 사라질 수 있음). 오래 걸리면 기다리기만 그만둔다.
//! - 복구는 `~/.local/share/claude/versions/<버전>` 원본을 옆 임시 파일로 다 복사한 뒤 이름만 바꿔 끼운다.
//! - 찌꺼기는 10분 넘게 안 바뀐 것만, 지우기에 실패하면(실행 중) 건너뛴다. 다른 claude 가 막 받는 중인 파일을 건드리지 않게.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use crate::launch::{inherited_env_to_remove, ClaudeExe};

/// Tabsy 가 띄우는 claude 에 넣는 환경 변수: 백그라운드 자동 업데이트 끄기 (수동 `claude update` 는 됨)
pub const NO_AUTO_UPDATE_ENV: (&str, &str) = ("DISABLE_AUTOUPDATER", "1");
/// 이보다 작은 claude.exe 는 깨진 것으로 봄 (진짜는 수백 MB)
pub const MIN_EXE_BYTES: u64 = 1_000_000;
/// 이 시간 안에 바뀐 찌꺼기는 다른 claude 가 쓰는 중일 수 있어 남김
pub const LEFTOVER_MIN_AGE: Duration = Duration::from_secs(10 * 60);
/// 여러 Tabsy(설치판·개발판)가 같이 떠 있어도 한 번에 하나만
pub const MUTEX_NAME: &str = "Local\\tabsy-claude-bin";

/// 실행 파일 이름 (`claude.exe` / `claude`)
pub fn exe_name() -> &'static str {
    if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    }
}

/// 네이티브 설치 폴더
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinDirs {
    /// `~/.local/bin` (claude.exe 가 있는 곳)
    pub bin_dir: PathBuf,
    /// `~/.local/share/claude/versions` (버전별 원본)
    pub versions_dir: PathBuf,
}

impl BinDirs {
    pub fn for_home(home: &Path) -> Self {
        Self { bin_dir: home.join(".local").join("bin"), versions_dir: home.join(".local").join("share").join("claude").join("versions") }
    }

    pub fn exe(&self) -> PathBuf {
        self.bin_dir.join(exe_name())
    }

    /// 네이티브 설치인지 (버전 원본 폴더가 있음)
    pub fn is_native_install(&self) -> bool {
        self.versions_dir.is_dir()
    }
}

/// "2.1.333" → [2, 1, 333]. 숫자와 점만, 두 마디 이상
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    parts.iter().map(|p| p.parse().ok()).collect()
}

/// `claude --version` 출력("2.1.333 (Claude Code)")에서 버전
pub fn version_from_output(out: &str) -> Option<String> {
    out.split_whitespace().find(|w| parse_version(w).is_some()).map(str::to_string)
}

/// versions 폴더에서 가장 높은 버전의 원본 (크기가 너무 작은 것은 뺌)
pub fn latest_version(dir: &Path, min_bytes: u64) -> Option<(String, PathBuf)> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let v = parse_version(&name)?;
            let m = e.metadata().ok()?;
            (m.is_file() && m.len() >= min_bytes).then(|| (v, name, e.path()))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, name, path)| (name, path))
}

/// 업데이트가 남기는 파일인지 (`claude.exe.new.*`, `claude.exe.old.*`, 우리 임시 파일)
pub fn is_leftover(name: &str) -> bool {
    let exe = exe_name();
    [".new.", ".old.", ".tabsy-tmp"].iter().any(|s| name.starts_with(&format!("{exe}{s}")))
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanReport {
    pub removed: Vec<String>,
    /// 최근에 바뀌어서 남김 (다른 claude 가 쓰는 중일 수 있음)
    pub kept_recent: Vec<String>,
    /// 지우기 실패 (실행 중 등)
    pub in_use: Vec<String>,
}

/// 찌꺼기 정리. `min_age` 보다 오래된 것만 지우고, 지우기에 실패하면 건너뜀
pub fn cleanup(bin_dir: &Path, now: SystemTime, min_age: Duration) -> CleanReport {
    let mut r = CleanReport::default();
    let Ok(rd) = fs::read_dir(bin_dir) else { return r };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if !is_leftover(&name) || !e.metadata().map(|m| m.is_file()).unwrap_or(false) {
            continue;
        }
        let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).unwrap_or(Duration::ZERO);
        if age < min_age {
            r.kept_recent.push(name);
            continue;
        }
        match fs::remove_file(e.path()) {
            Ok(()) => r.removed.push(name),
            Err(_) => r.in_use.push(name),
        }
    }
    r
}

/// claude 실행 파일 상태
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Ok(String),
    Missing,
    TooSmall(u64),
    /// 실행 자체가 안 됨 (깨진 파일 등)
    Broken(String),
    /// 응답이 너무 늦음 (파일은 있으니 고치지 않음)
    Timeout,
    /// 실행은 됐는데 버전을 못 읽음
    BadOutput(String),
}

impl Health {
    pub fn version(&self) -> Option<&str> {
        match self {
            Health::Ok(v) => Some(v),
            _ => None,
        }
    }

    /// 원본으로 바꿔 끼워야 하는 상태 (돌아가는 exe 를 시간 초과만으로 바꾸지는 않음)
    pub fn needs_repair(&self) -> bool {
        matches!(self, Health::Missing | Health::TooSmall(_) | Health::Broken(_))
    }

    pub fn describe(&self) -> String {
        match self {
            Health::Ok(v) => format!("정상 ({v})"),
            Health::Missing => "claude.exe 가 없습니다".into(),
            Health::TooSmall(n) => format!("claude.exe 가 깨졌습니다 ({n} 바이트)"),
            Health::Broken(e) => format!("claude 를 실행할 수 없습니다: {e}"),
            Health::Timeout => "claude --version 응답이 없습니다".into(),
            Health::BadOutput(s) => format!("claude --version 결과를 읽지 못했습니다: {}", s.trim()),
        }
    }
}

/// 창 없이, 입력 없이, 상속된 claude 변수는 빼고
fn quiet_command(program: &str, args: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    for k in inherited_env_to_remove() {
        cmd.env_remove(k);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::launch::CREATE_NO_WINDOW);
    }
    cmd
}

/// 출력은 다른 스레드에서 읽음 (파이프가 차서 멈추지 않게)
fn spawn_reader(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut r) = r {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            s = String::from_utf8_lossy(&buf).to_string();
        }
        s
    })
}

/// `program args.. --version` 으로 점검. `exe_file` 이 있으면 그 파일이 있는지·크기부터 봄
pub fn check(exe_file: Option<&Path>, program: &str, prefix: &[String], timeout: Duration) -> Health {
    check_with(exe_file, program, prefix, timeout, MIN_EXE_BYTES)
}

/// [`check`] 에 깨진 것으로 볼 최소 크기를 따로 줌
pub fn check_with(exe_file: Option<&Path>, program: &str, prefix: &[String], timeout: Duration, min_bytes: u64) -> Health {
    if let Some(f) = exe_file {
        match fs::metadata(f) {
            Err(_) => return Health::Missing,
            Ok(m) if m.len() < min_bytes && f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) => return Health::TooSmall(m.len()),
            Ok(_) => {}
        }
    }
    let mut args = prefix.to_vec();
    args.push("--version".into());
    let mut cmd = quiet_command(program, &args);
    cmd.env(NO_AUTO_UPDATE_ENV.0, NO_AUTO_UPDATE_ENV.1);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Health::Broken(e.to_string()),
    };
    let out = spawn_reader(child.stdout.take());
    let err = spawn_reader(child.stderr.take());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
                return match version_from_output(&out) {
                    Some(v) if status.success() => Health::Ok(v),
                    _ => Health::BadOutput(if out.trim().is_empty() { err } else { out }),
                };
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(30)),
            Ok(None) => {
                // --version 은 아무것도 바꾸지 않으니 끝내도 안전
                let _ = child.kill();
                let _ = child.wait();
                return Health::Timeout;
            }
            Err(e) => return Health::Broken(e.to_string()),
        }
    }
}

/// versions 원본으로 claude.exe 를 바꿔 끼움. 성공하면 넣은 버전.
/// 순서: 원본 → 옆 임시 파일로 복사(크기 확인) → 지금 claude.exe 는 `.old.tabsy-<시각>` 으로 비켜 둠 → 임시 파일 이름을 claude.exe 로.
/// 마지막 단계가 실패하면 비켜 둔 것을 되돌림. (실행 중인 exe 도 이름 바꾸기는 됨)
pub fn repair(dirs: &BinDirs, min_bytes: u64) -> Result<String, String> {
    let (ver, src) = latest_version(&dirs.versions_dir, min_bytes).ok_or_else(|| format!("{} 에 쓸 수 있는 버전이 없습니다", dirs.versions_dir.display()))?;
    fs::create_dir_all(&dirs.bin_dir).map_err(|e| format!("{} 만들기 실패: {e}", dirs.bin_dir.display()))?;
    let tmp = dirs.bin_dir.join(format!("{}.tabsy-tmp", exe_name()));
    let _ = fs::remove_file(&tmp);
    let copied = fs::copy(&src, &tmp).map_err(|e| format!("원본 복사 실패: {e}"))?;
    let want = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
    if copied != want || fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0) != want {
        let _ = fs::remove_file(&tmp);
        return Err(format!("복사한 크기가 다릅니다 ({copied} / {want})"));
    }
    let exe = dirs.exe();
    let mut moved = None;
    if fs::symlink_metadata(&exe).is_ok() {
        let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let old = dirs.bin_dir.join(format!("{}.old.tabsy-{ms}", exe_name()));
        if let Err(e) = fs::rename(&exe, &old) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("기존 claude.exe 를 비켜 두지 못했습니다: {e}"));
        }
        moved = Some(old);
    }
    match fs::rename(&tmp, &exe) {
        Ok(()) => Ok(ver),
        Err(e) => {
            if let Some(old) = moved {
                let _ = fs::rename(&old, &exe);
            }
            let _ = fs::remove_file(&tmp);
            Err(format!("새 claude.exe 를 넣지 못했습니다: {e}"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRun {
    pub success: bool,
    pub output: String,
    /// 기다리기를 그만둠 (프로세스는 죽이지 않고 그대로 둠)
    pub gave_up_waiting: bool,
}

/// `claude update` 실행. 끝날 때까지 기다리되 `soft_timeout` 이 지나면 기다리기만 그만둠 (죽이지 않음)
pub fn run_update(program: &str, prefix: &[String], soft_timeout: Duration) -> UpdateRun {
    let mut args = prefix.to_vec();
    args.push("update".into());
    let mut child = match quiet_command(program, &args).spawn() {
        Ok(c) => c,
        Err(e) => return UpdateRun { success: false, output: format!("claude update 실행 실패: {e}"), gave_up_waiting: false },
    };
    let out = spawn_reader(child.stdout.take());
    let err = spawn_reader(child.stderr.take());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default());
                return UpdateRun { success: status.success(), output: text.trim().to_string(), gave_up_waiting: false };
            }
            Ok(None) if start.elapsed() < soft_timeout => std::thread::sleep(Duration::from_millis(100)),
            // Child 를 버려도 프로세스는 계속 돈다 (Rust 는 drop 할 때 죽이지 않음)
            Ok(None) => return UpdateRun { success: false, output: "claude update 가 오래 걸려 기다리기를 그만뒀습니다 (계속 진행 중)".into(), gave_up_waiting: true },
            Err(e) => return UpdateRun { success: false, output: e.to_string(), gave_up_waiting: false },
        }
    }
}

/// 프로세스 사이 잠금 (Windows 이름 있는 뮤텍스). 잡은 스레드에서 놓아야 함
pub struct BinLock {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

// SAFETY: 뮤텍스 핸들은 어느 스레드에서 들고 있어도 되지만, ReleaseMutex 는 잡은 스레드에서 불러야 한다.
// 이 모듈은 잡고 놓기를 같은 함수(같은 스레드) 안에서만 한다.
unsafe impl Send for BinLock {}

impl BinLock {
    /// `timeout` 안에 못 잡으면 None
    pub fn acquire(name: &str, timeout: Duration) -> Option<BinLock> {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
            use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let h = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            if h.is_null() {
                return None;
            }
            let ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
            match WaitForSingleObject(h, ms) {
                // 앞 주인이 놓지 않고 죽었어도(abandoned) 이제 우리 것
                r if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED => Some(BinLock { handle: h }),
                _ => {
                    CloseHandle(h);
                    None
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (name, timeout);
            Some(BinLock {})
        }
    }
}

impl Drop for BinLock {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::ReleaseMutex;
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

/// 점검·업데이트 설정
#[derive(Debug, Clone)]
pub struct MaintainConfig {
    pub dirs: BinDirs,
    /// PATH 에서 찾은 claude (npm 설치 등 네이티브가 아니면 이걸로 점검·업데이트만)
    pub found: ClaudeExe,
    pub run_update: bool,
    pub min_bytes: u64,
    pub leftover_age: Duration,
    pub version_timeout: Duration,
    pub update_soft_timeout: Duration,
    pub mutex_name: String,
    pub mutex_wait: Duration,
}

impl MaintainConfig {
    pub fn new(home: &Path, found: ClaudeExe, run_update: bool) -> Self {
        Self {
            dirs: BinDirs::for_home(home),
            found,
            run_update,
            min_bytes: MIN_EXE_BYTES,
            leftover_age: LEFTOVER_MIN_AGE,
            version_timeout: Duration::from_secs(20),
            update_soft_timeout: Duration::from_secs(180),
            mutex_name: MUTEX_NAME.into(),
            mutex_wait: Duration::from_secs(300),
        }
    }
}

/// 진행 단계 (화면 표시용)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// 다른 Tabsy 가 하는 중이라 기다림
    WaitingLock,
    Checking,
    Updating,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintainReport {
    /// 마지막 점검에서 읽은 버전
    pub version: Option<String>,
    pub version_before: Option<String>,
    pub cleaned: CleanReport,
    /// 바꿔 끼운 버전들
    pub repaired: Vec<String>,
    pub update: Option<UpdateRun>,
    /// 결국 claude 를 쓸 수 없으면 이유
    pub broken: Option<String>,
    /// 잠금을 못 잡아 아무것도 못 함
    pub lock_timeout: bool,
    pub notes: Vec<String>,
}

/// 같은 파일 경로인지 (Windows 는 대소문자·구분자 무시)
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('/', "\\");
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    norm(a) == norm(b)
}

/// 시작할 때·주기적으로: 정리 → 점검(필요하면 복구) → 업데이트 → 점검(필요하면 복구)
pub fn maintain(cfg: &MaintainConfig, mut stage: impl FnMut(Stage)) -> MaintainReport {
    let mut r = MaintainReport::default();
    stage(Stage::WaitingLock);
    let Some(_lock) = BinLock::acquire(&cfg.mutex_name, cfg.mutex_wait) else {
        r.lock_timeout = true;
        r.notes.push("다른 Tabsy 가 Claude Code 를 점검하는 중이라 이번에는 건너뜁니다".into());
        return r;
    };
    stage(Stage::Checking);
    // 세션이 실제로 쓰는 claude 기준: PATH 에서 찾은 게 네이티브 exe 이거나, 못 찾았는데 네이티브 설치가 있으면(exe 만 사라짐) 네이티브.
    // npm 등 다른 claude 를 쓰고 있으면 그걸 점검·업데이트 (네이티브 쪽만 업데이트하면 쓰는 claude 는 영영 안 바뀜)
    let native = match &cfg.found.path {
        Some(p) => same_path(p, &cfg.dirs.exe()),
        None => cfg.dirs.is_native_install(),
    };
    let native_exe = cfg.dirs.exe();
    let (program, prefix, exe_file) = if native {
        (native_exe.to_string_lossy().to_string(), vec![], Some(native_exe.as_path()))
    } else {
        let (p, a) = cfg.found.command_prefix();
        (p, a, cfg.found.path.as_deref())
    };
    if native {
        r.cleaned = cleanup(&cfg.dirs.bin_dir, SystemTime::now(), cfg.leftover_age);
    }
    let fix = |r: &mut MaintainReport, h: Health| -> Health {
        if !(native && h.needs_repair()) {
            return h;
        }
        r.notes.push(h.describe());
        match repair(&cfg.dirs, cfg.min_bytes) {
            Ok(v) => {
                r.repaired.push(v);
                check_with(exe_file, &program, &prefix, cfg.version_timeout, cfg.min_bytes)
            }
            Err(e) => {
                r.notes.push(format!("복구 실패: {e}"));
                h
            }
        }
    };
    let before = check_with(exe_file, &program, &prefix, cfg.version_timeout, cfg.min_bytes);
    r.version_before = before.version().map(str::to_string);
    let before = fix(&mut r, before);
    let mut last = before.clone();
    if cfg.run_update && (before.version().is_some() || matches!(before, Health::Timeout)) {
        stage(Stage::Updating);
        r.update = Some(run_update(&program, &prefix, cfg.update_soft_timeout));
        if r.update.as_ref().is_some_and(|u| u.gave_up_waiting) {
            // 아직 바꿔 끼우는 중일 수 있어서 점검·복구는 하지 않음 (다음 점검 때)
            r.version = before.version().map(str::to_string);
            return r;
        }
        stage(Stage::Checking);
        let after = check_with(exe_file, &program, &prefix, cfg.version_timeout, cfg.min_bytes);
        last = fix(&mut r, after);
    }
    r.version = last.version().map(str::to_string);
    if r.version.is_none() && !matches!(last, Health::Timeout) {
        r.broken = Some(last.describe());
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::ClaudeKind;
    use crate::paths::test_util::TempHome;

    fn write(p: &Path, bytes: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; bytes]).unwrap();
    }

    fn age(p: &Path, secs: u64) {
        let f = fs::File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(parse_version("2.1.333"), Some(vec![2, 1, 333]));
        assert_eq!(parse_version("2.1"), Some(vec![2, 1]));
        for bad in ["", "2", "2.1.x", "2..1", "v2.1.3", "2.1.3-beta", "2.1.3.tmp", " 2.1"] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(parse_version("2.1.10") > parse_version("2.1.9"));
        assert_eq!(version_from_output("2.1.333 (Claude Code)\n"), Some("2.1.333".into()));
        assert_eq!(version_from_output("Claude Code 2.1.40"), Some("2.1.40".into()));
        assert_eq!(version_from_output("error"), None);
    }

    #[test]
    fn latest_version_picks_highest_real_file() {
        let t = TempHome::new();
        let d = t.dir.join("versions");
        write(&d.join("2.1.9"), 100);
        write(&d.join("2.1.10"), 100);
        write(&d.join("2.1.99"), 5); // 너무 작음
        write(&d.join("2.2.0.tmp"), 100); // 이름이 버전이 아님
        fs::create_dir_all(d.join("3.0.0")).unwrap(); // 폴더
        let (v, p) = latest_version(&d, 50).unwrap();
        assert_eq!(v, "2.1.10");
        assert_eq!(p, d.join("2.1.10"));
        assert_eq!(latest_version(&t.dir.join("없음"), 1), None);
    }

    #[test]
    fn leftover_names() {
        let exe = exe_name();
        assert!(is_leftover(&format!("{exe}.new.2216.1796122000245.5dc0717e")));
        assert!(is_leftover(&format!("{exe}.old.1796122000143.31968")));
        assert!(is_leftover(&format!("{exe}.old.tabsy-123")));
        assert!(is_leftover(&format!("{exe}.tabsy-tmp")));
        assert!(!is_leftover(exe));
        assert!(!is_leftover("other.exe.old.1"));
        assert!(!is_leftover(&format!("x{exe}.old.1")));
    }

    #[test]
    fn cleanup_removes_only_old_leftovers() {
        let t = TempHome::new();
        let b = t.dir.join("bin");
        let exe = exe_name();
        let old1 = b.join(format!("{exe}.old.1.2"));
        let new1 = b.join(format!("{exe}.new.3.4.5"));
        let fresh = b.join(format!("{exe}.new.9.9.9"));
        for p in [&old1, &new1, &fresh] {
            write(p, 10);
        }
        write(&b.join(exe), 10);
        write(&b.join("other.txt"), 10);
        age(&old1, 3600);
        age(&new1, 3600);
        let r = cleanup(&b, SystemTime::now(), LEFTOVER_MIN_AGE);
        assert_eq!(r.removed.len(), 2);
        assert_eq!(r.kept_recent, vec![format!("{exe}.new.9.9.9")]);
        assert!(r.in_use.is_empty());
        assert_eq!(names(&b), vec![exe.to_string(), format!("{exe}.new.9.9.9"), "other.txt".to_string()]);
        // 폴더가 없어도 조용히
        assert_eq!(cleanup(&t.dir.join("없음"), SystemTime::now(), Duration::ZERO), CleanReport::default());
    }

    /// 실행 중인 exe 는 못 지움 → 건너뜀 (Windows)
    #[cfg(windows)]
    #[test]
    fn cleanup_skips_running_exe() {
        let t = TempHome::new();
        let b = t.dir.join("bin");
        fs::create_dir_all(&b).unwrap();
        let running = b.join(format!("{}.old.777.1", exe_name()));
        fs::copy(r"C:\Windows\System32\PING.EXE", &running).unwrap();
        age(&running, 3600);
        let mut child = Command::new(&running).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let r = cleanup(&b, SystemTime::now(), Duration::ZERO);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(r.in_use, vec![format!("{}.old.777.1", exe_name())]);
        assert!(running.exists());
        // 끝난 뒤에는 지워짐
        std::thread::sleep(Duration::from_millis(300));
        let r = cleanup(&b, SystemTime::now(), Duration::ZERO);
        assert_eq!(r.removed.len(), 1);
    }

    fn dirs(t: &TempHome) -> BinDirs {
        BinDirs::for_home(&t.dir)
    }

    #[test]
    fn repair_when_missing() {
        let t = TempHome::new();
        let d = dirs(&t);
        fs::create_dir_all(&d.versions_dir).unwrap();
        fs::write(d.versions_dir.join("2.1.332"), b"old-version-bytes").unwrap();
        fs::write(d.versions_dir.join("2.1.333"), b"new-version-bytes!").unwrap();
        assert_eq!(repair(&d, 1), Ok("2.1.333".into()));
        assert_eq!(fs::read(d.exe()).unwrap(), b"new-version-bytes!");
        assert_eq!(names(&d.bin_dir), vec![exe_name().to_string()]);
    }

    #[test]
    fn repair_replaces_broken_and_keeps_old_aside() {
        let t = TempHome::new();
        let d = dirs(&t);
        write(&d.exe(), 3);
        fs::create_dir_all(&d.versions_dir).unwrap();
        fs::write(d.versions_dir.join("2.1.333"), b"good").unwrap();
        assert_eq!(repair(&d, 1), Ok("2.1.333".into()));
        assert_eq!(fs::read(d.exe()).unwrap(), b"good");
        let n = names(&d.bin_dir);
        assert_eq!(n.len(), 2);
        assert!(n.iter().any(|x| x.starts_with(&format!("{}.old.tabsy-", exe_name()))));
        // 비켜 둔 파일도 찌꺼기로 정리됨
        assert!(n.iter().filter(|x| x.as_str() != exe_name()).all(|x| is_leftover(x)));
    }

    #[test]
    fn repair_without_versions_fails_and_changes_nothing() {
        let t = TempHome::new();
        let d = dirs(&t);
        write(&d.exe(), 3);
        assert!(repair(&d, 1).is_err());
        assert_eq!(fs::read(d.exe()).unwrap().len(), 3);
        assert_eq!(names(&d.bin_dir), vec![exe_name().to_string()]);
        // 원본이 너무 작으면 쓰지 않음
        fs::create_dir_all(&d.versions_dir).unwrap();
        fs::write(d.versions_dir.join("2.1.333"), b"x").unwrap();
        assert!(repair(&d, 100).is_err());
        assert_eq!(names(&d.bin_dir), vec![exe_name().to_string()]);
    }

    /// 실행 중인 claude.exe 도 이름을 바꿔 비켜 두고 새것을 넣을 수 있음 (Windows 업데이터와 같은 방식)
    #[cfg(windows)]
    #[test]
    fn repair_works_while_exe_is_running() {
        let t = TempHome::new();
        let d = dirs(&t);
        fs::create_dir_all(&d.bin_dir).unwrap();
        fs::copy(r"C:\Windows\System32\PING.EXE", d.exe()).unwrap();
        let mut child = Command::new(d.exe()).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        fs::create_dir_all(&d.versions_dir).unwrap();
        fs::write(d.versions_dir.join("2.1.400"), b"fresh").unwrap();
        let r = repair(&d, 1);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(r, Ok("2.1.400".into()));
        assert_eq!(fs::read(d.exe()).unwrap(), b"fresh");
    }

    /// 가짜 claude (.cmd): --version 이면 버전을 찍고, update 면 기록을 남김
    #[cfg(windows)]
    fn fake_cmd(dir: &Path, body: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let p = dir.join("claude.cmd");
        fs::write(&p, format!("@echo off\r\n{body}\r\n")).unwrap();
        p
    }

    #[cfg(windows)]
    #[test]
    fn check_reads_version_and_reports_problems() {
        let t = TempHome::new();
        let ok = fake_cmd(&t.dir.join("ok"), "echo 2.1.333 (Claude Code)");
        assert_eq!(check(Some(&ok), &ok.to_string_lossy(), &[], Duration::from_secs(10)), Health::Ok("2.1.333".into()));
        let bad = fake_cmd(&t.dir.join("bad"), "echo hello");
        assert!(matches!(check(None, &bad.to_string_lossy(), &[], Duration::from_secs(10)), Health::BadOutput(_)));
        let fail = fake_cmd(&t.dir.join("fail"), "echo 2.1.333\r\nexit /b 3");
        assert!(matches!(check(None, &fail.to_string_lossy(), &[], Duration::from_secs(10)), Health::BadOutput(_)));
        let slow = fake_cmd(&t.dir.join("slow"), "ping -n 6 127.0.0.1 >nul\r\necho 2.1.1");
        let s = Instant::now();
        assert_eq!(check(None, &slow.to_string_lossy(), &[], Duration::from_millis(500)), Health::Timeout);
        assert!(s.elapsed() < Duration::from_secs(4));
        assert_eq!(check(Some(&t.dir.join("없음.exe")), "x", &[], Duration::from_secs(1)), Health::Missing);
        let small = t.dir.join("small").join("claude.exe");
        write(&small, 10);
        assert_eq!(check(Some(&small), "x", &[], Duration::from_secs(1)), Health::TooSmall(10));
        assert!(matches!(check(None, &t.dir.join("없는프로그램.exe").to_string_lossy(), &[], Duration::from_secs(1)), Health::Broken(_)));
        // 자동 업데이트 끄기 변수가 넘어감
        let env = fake_cmd(&t.dir.join("env"), "echo %DISABLE_AUTOUPDATER%.0.0");
        assert_eq!(check(None, &env.to_string_lossy(), &[], Duration::from_secs(10)), Health::Ok("1.0.0".into()));
    }

    #[test]
    fn health_repair_rules() {
        assert!(Health::Missing.needs_repair());
        assert!(Health::TooSmall(1).needs_repair());
        assert!(Health::Broken("x".into()).needs_repair());
        assert!(!Health::Timeout.needs_repair());
        assert!(!Health::BadOutput("x".into()).needs_repair());
        assert!(!Health::Ok("1.0".into()).needs_repair());
    }

    #[cfg(windows)]
    #[test]
    fn run_update_waits_and_never_kills() {
        let t = TempHome::new();
        let log = t.dir.join("log.txt");
        let quick = fake_cmd(&t.dir.join("q"), &format!("echo %1>>\"{}\"\r\necho updated", log.display()));
        let r = run_update(&quick.to_string_lossy(), &[], Duration::from_secs(20));
        assert!(r.success && !r.gave_up_waiting, "{r:?}");
        assert!(r.output.contains("updated"));
        assert_eq!(fs::read_to_string(&log).unwrap().trim(), "update");
        // 오래 걸리면 기다리기만 그만두고, 프로세스는 끝까지 돌아 기록을 남김
        let done = t.dir.join("done.txt");
        let slow = fake_cmd(&t.dir.join("s"), &format!("ping -n 3 127.0.0.1 >nul\r\necho finished>\"{}\"", done.display()));
        let r = run_update(&slow.to_string_lossy(), &[], Duration::from_millis(300));
        assert!(r.gave_up_waiting && !r.success);
        assert!(!done.exists());
        let s = Instant::now();
        while !done.exists() && s.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(done.exists(), "update 프로세스가 죽지 않고 끝까지 돌아야 함");
        let fail = fake_cmd(&t.dir.join("f"), "exit /b 1");
        assert!(!run_update(&fail.to_string_lossy(), &[], Duration::from_secs(10)).success);
    }

    #[cfg(windows)]
    #[test]
    fn lock_is_exclusive_across_threads_and_released_on_drop() {
        let name = format!("Local\\tabsy-test-{}-{:?}", std::process::id(), Instant::now());
        let a = BinLock::acquire(&name, Duration::from_secs(1)).expect("첫 잠금");
        let n2 = name.clone();
        // 다른 스레드는 못 잡음
        let blocked = std::thread::spawn(move || BinLock::acquire(&n2, Duration::from_millis(200)).is_some()).join().unwrap();
        assert!(!blocked);
        drop(a);
        let n3 = name.clone();
        let ok = std::thread::spawn(move || BinLock::acquire(&n3, Duration::from_millis(500)).is_some()).join().unwrap();
        assert!(ok);
        // 주인이 놓지 않고 끝난 스레드(abandoned)여도 다음 사람이 잡음
        let n4 = name.clone();
        std::thread::spawn(move || std::mem::forget(BinLock::acquire(&n4, Duration::from_millis(500)).unwrap())).join().unwrap();
        assert!(BinLock::acquire(&name, Duration::from_millis(500)).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn lock_serializes_maintain_runs() {
        // 두 스레드가 동시에 잠금 안 작업을 해도 구간이 겹치지 않음
        let name = format!("Local\\tabsy-test-ser-{}", std::process::id());
        let spans = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let hs: Vec<_> = (0..4)
            .map(|_| {
                let (name, spans) = (name.clone(), spans.clone());
                std::thread::spawn(move || {
                    let _l = BinLock::acquire(&name, Duration::from_secs(10)).unwrap();
                    let s = Instant::now();
                    std::thread::sleep(Duration::from_millis(80));
                    spans.lock().unwrap().push((s, Instant::now()));
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let mut v = spans.lock().unwrap().clone();
        v.sort();
        for w in v.windows(2) {
            assert!(w[0].1 <= w[1].0, "잠금 구간이 겹침");
        }
    }

    fn native_cfg(t: &TempHome) -> MaintainConfig {
        let mut c = MaintainConfig::new(&t.dir, ClaudeExe { path: None, kind: ClaudeKind::Direct }, false);
        c.min_bytes = 1;
        c.mutex_name = format!("Local\\tabsy-test-m-{}-{}", std::process::id(), t.dir.display().to_string().len());
        c.mutex_wait = Duration::from_secs(5);
        c.version_timeout = Duration::from_secs(5);
        c
    }

    /// 네이티브 설치에서 claude.exe 가 사라졌으면: 원본으로 되살리고, 오래된 찌꺼기는 지움 (실행 점검은 진짜 exe 가 아니라 실패로 남음)
    #[test]
    fn maintain_native_missing_exe_is_restored_and_cleaned() {
        let t = TempHome::new();
        let c = native_cfg(&t);
        fs::create_dir_all(&c.dirs.versions_dir).unwrap();
        fs::write(c.dirs.versions_dir.join("2.1.333"), b"not-a-real-exe").unwrap();
        let leftover = c.dirs.bin_dir.join(format!("{}.new.1.2.3", exe_name()));
        write(&leftover, 5);
        age(&leftover, 7200);
        let mut stages = vec![];
        let r = maintain(&c, |s| stages.push(s));
        assert_eq!(stages, vec![Stage::WaitingLock, Stage::Checking]);
        assert_eq!(r.repaired, vec!["2.1.333".to_string()]);
        assert_eq!(r.cleaned.removed.len(), 1);
        assert!(c.dirs.exe().exists());
        assert!(!leftover.exists());
        // 가짜 내용이라 실행은 안 됨 → 쓸 수 없음으로 보고 (한 번만 되살림, 무한 반복 없음)
        assert!(r.broken.is_some());
        assert!(r.update.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn maintain_runs_update_once_for_non_native_install() {
        let t = TempHome::new();
        let log = t.dir.join("calls.txt");
        let fake = fake_cmd(&t.dir.join("npm"), &format!("echo %*>>\"{}\"\r\nif \"%1\"==\"--version\" echo 2.1.334 (Claude Code)", log.display()));
        let mut c = native_cfg(&t);
        c.found = ClaudeExe { path: Some(fake.clone()), kind: ClaudeKind::Direct };
        c.run_update = true;
        let mut stages = vec![];
        let r = maintain(&c, |s| stages.push(s));
        assert_eq!(stages, vec![Stage::WaitingLock, Stage::Checking, Stage::Updating, Stage::Checking]);
        assert_eq!(r.version.as_deref(), Some("2.1.334"));
        assert!(r.broken.is_none());
        assert!(r.repaired.is_empty());
        let calls: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(|l| l.trim().to_string()).collect();
        assert_eq!(calls, ["--version", "update", "--version"]);
        // 네이티브가 아니면 bin 폴더를 건드리지 않음
        assert!(!c.dirs.bin_dir.exists());
    }

    /// 네이티브 설치가 있어도 세션이 PATH 의 다른 claude(npm 등)를 쓰면: 그 claude 를 업데이트하고 네이티브 폴더는 건드리지 않음
    #[cfg(windows)]
    #[test]
    fn maintain_updates_the_claude_sessions_actually_use() {
        let t = TempHome::new();
        let log = t.dir.join("calls.txt");
        let npm = fake_cmd(&t.dir.join("npm"), &format!("echo %*>>\"{}\"\r\nif \"%1\"==\"--version\" echo 2.1.340 (Claude Code)", log.display()));
        let mut c = native_cfg(&t);
        fs::create_dir_all(&c.dirs.versions_dir).unwrap();
        fs::write(c.dirs.versions_dir.join("2.1.333"), b"native").unwrap();
        let leftover = c.dirs.bin_dir.join(format!("{}.old.1.2", exe_name()));
        write(&leftover, 5);
        age(&leftover, 7200);
        c.found = ClaudeExe { path: Some(npm), kind: ClaudeKind::Direct };
        c.run_update = true;
        let r = maintain(&c, |_| {});
        assert_eq!(r.version.as_deref(), Some("2.1.340"));
        let calls: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(|l| l.trim().to_string()).collect();
        assert_eq!(calls, ["--version", "update", "--version"]);
        assert!(r.repaired.is_empty() && leftover.exists() && !c.dirs.exe().exists(), "네이티브 폴더를 건드림");
        // 경로 비교는 대소문자·구분자 무시
        assert!(same_path(Path::new("C:/Users/A/.local/bin/claude.exe"), Path::new(r"c:\users\a\.LOCAL\bin\CLAUDE.EXE")));
        assert!(!same_path(Path::new(r"C:\a\claude.exe"), Path::new(r"C:\b\claude.exe")));
    }

    #[cfg(windows)]
    #[test]
    fn maintain_skips_update_when_unusable_and_reports() {
        let t = TempHome::new();
        let mut c = native_cfg(&t);
        c.found = ClaudeExe { path: Some(t.dir.join("없음.cmd")), kind: ClaudeKind::Direct };
        c.run_update = true;
        let r = maintain(&c, |_| {});
        assert!(r.update.is_none());
        assert!(r.broken.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn maintain_gives_up_when_lock_held() {
        let t = TempHome::new();
        let mut c = native_cfg(&t);
        c.mutex_wait = Duration::from_millis(200);
        let name = c.mutex_name.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let h = std::thread::spawn(move || {
            let _l = BinLock::acquire(&name, Duration::from_secs(1)).unwrap();
            tx.send(()).unwrap();
            let _ = done_rx.recv_timeout(Duration::from_secs(5));
        });
        rx.recv().unwrap();
        let r = maintain(&c, |_| {});
        done_tx.send(()).unwrap();
        h.join().unwrap();
        assert!(r.lock_timeout);
        assert!(r.update.is_none() && r.repaired.is_empty());
    }
}
