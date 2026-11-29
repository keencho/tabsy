//! PTY(ConPTY) 실행 + 읽기 스레드 + Windows Job Object.
//!
//! - 읽기 스레드가 바이트를 받아 (verbose 면 로그 파일에도 그대로) `Term` 에 먹이고, `notify` 로 UI 에 알린다.
//! - 자식은 Job Object(KILL_ON_JOB_CLOSE) 에 넣어, 닫을 때 트리 전체를 즉시 끝내고
//!   앱이 강제 종료돼도(핸들이 닫히며) 자식이 고아로 남지 않게 한다.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// 화면을 다시 그려 달라는 신호 (아무 스레드에서나 불림)
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// 실행할 프로그램과 환경
#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    /// 상속받은 환경에서 지울 변수 (예: CLAUDE_CODE_*)
    pub env_remove: Vec<String>,
    /// verbose 로그: 출력 원시 바이트를 이 파일에 그대로 덧붙임
    pub log_path: Option<PathBuf>,
    pub rows: u16,
    pub cols: u16,
}

/// UI 쪽으로 넘기는 일
pub enum PtyNotice {
    Title(String),
    ResetTitle,
    Clipboard(String),
    Bell,
    /// (색 번호, 응답 만드는 함수) — Term 잠금이 필요해 pump 에서 처리
    ColorRequest(usize, Arc<dyn Fn(alacritty_terminal::vte::ansi::Rgb) -> String + Sync + Send>),
    Exited,
}

pub(crate) type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// Term 이 내는 이벤트. 응답(PtyWrite 등)은 바로 PTY 에 써서 화면이 안 그려져도 동작하게.
#[derive(Clone)]
pub struct Listener {
    writer: Writer,
    size: Arc<Mutex<WindowSize>>,
    tx: Sender<PtyNotice>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let write = |s: &str| {
            if let Ok(mut w) = self.writer.lock() {
                let _ = w.write_all(s.as_bytes());
                let _ = w.flush();
            }
        };
        match event {
            Event::PtyWrite(s) => write(&s),
            Event::TextAreaSizeRequest(f) => {
                let ws = *self.size.lock().unwrap();
                write(&f(ws));
            }
            Event::Title(t) => {
                let _ = self.tx.send(PtyNotice::Title(t));
            }
            Event::ResetTitle => {
                let _ = self.tx.send(PtyNotice::ResetTitle);
            }
            Event::ClipboardStore(_, s) => {
                let _ = self.tx.send(PtyNotice::Clipboard(s));
            }
            Event::ColorRequest(i, f) => {
                let _ = self.tx.send(PtyNotice::ColorRequest(i, f));
            }
            Event::Bell => {
                let _ = self.tx.send(PtyNotice::Bell);
            }
            _ => {}
        }
    }
}

pub(crate) struct Pty {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub processor: Arc<Mutex<Processor<StdSyncHandler>>>,
    pub writer: Writer,
    pub size: Arc<Mutex<WindowSize>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    pub exited: Arc<AtomicBool>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
    pub last_output: Arc<Mutex<Instant>>,
}

impl Pty {
    pub fn spawn(opts: &SpawnOptions, tx: Sender<PtyNotice>, notify: Notify) -> Result<Self, String> {
        let rows = opts.rows.max(2);
        let cols = opts.cols.max(10);
        let pair = native_pty_system()
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| format!("PTY 열기 실패: {e}"))?;

        let mut cmd = CommandBuilder::new(&opts.program);
        for a in &opts.args {
            cmd.arg(a);
        }
        if let Some(cwd) = &opts.cwd {
            cmd.cwd(cwd);
        }
        for k in &opts.env_remove {
            cmd.env_remove(k);
        }
        // 부모(예: 다른 도구 안에서 띄운 경우)에서 새어 들어온 값이 터미널 색·동작을 막지 않게
        for k in ["NO_COLOR", "FORCE_COLOR", "CLAUDE_PID", "GIT_TERMINAL_PROMPT"] {
            cmd.env_remove(k);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }

        let child = pair.slave.spawn_command(cmd).map_err(|e| format!("실행 실패: {}: {e}", opts.program))?;
        drop(pair.slave);
        #[cfg(windows)]
        let job = child.process_id().and_then(job_for);

        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer: Writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(|e| e.to_string())?));
        let size = Arc::new(Mutex::new(WindowSize { num_lines: rows, num_cols: cols, cell_width: 8, cell_height: 16 }));
        let listener = Listener { writer: writer.clone(), size: size.clone(), tx: tx.clone() };
        // 스크롤백 50000줄, 더블클릭 단어 구분자는 / . : 를 빼서 경로(src/a.ts:12)를 통째로 고름 (옛 앱 v1.0.x)
        let config = Config { scrolling_history: 50000, semantic_escape_chars: " ()[]{}',\"`\t".into(), ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &TermSize::new(cols as usize, rows as usize), listener)));
        let processor = Arc::new(Mutex::new(Processor::<StdSyncHandler>::new()));
        let exited = Arc::new(AtomicBool::new(false));
        let last_output = Arc::new(Mutex::new(Instant::now()));

        let mut log = opts.log_path.as_ref().and_then(|p| {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
        });

        {
            let term = term.clone();
            let processor = processor.clone();
            let exited = exited.clone();
            let last_output = last_output.clone();
            std::thread::Builder::new()
                .name("pty-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let bytes = &buf[..n];
                                if let Some(f) = log.as_mut() {
                                    let _ = f.write_all(bytes);
                                }
                                {
                                    let mut t = term.lock();
                                    processor.lock().unwrap().advance(&mut *t, bytes);
                                }
                                *last_output.lock().unwrap() = Instant::now();
                                notify();
                            }
                        }
                    }
                    exited.store(true, Ordering::SeqCst);
                    let _ = tx.send(PtyNotice::Exited);
                    notify();
                })
                .map_err(|e| e.to_string())?;
        }

        Ok(Self {
            term,
            processor,
            writer,
            size,
            master: pair.master,
            child,
            exited,
            #[cfg(windows)]
            job,
            last_output,
        })
    }

    pub fn write(&self, bytes: &[u8]) {
        if self.exited.load(Ordering::SeqCst) || bytes.is_empty() {
            return;
        }
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    pub fn resize(&self, rows: u16, cols: u16, cell_w: u16, cell_h: u16) {
        *self.size.lock().unwrap() = WindowSize { num_lines: rows, num_cols: cols, cell_width: cell_w, cell_height: cell_h };
        let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }

    /// 동기화 출력(BSU)이 끝 신호 없이 멈췄으면 시간 지나 풀어 줌
    pub fn flush_sync_timeout(&self) {
        let mut p = self.processor.lock().unwrap();
        if let Some(deadline) = p.sync_timeout().sync_timeout() {
            if Instant::now() >= deadline {
                let mut t = self.term.lock();
                p.stop_sync(&mut *t);
            }
        }
    }

    /// 프로세스 트리 전체를 끝낸다. 기다리지 않음 (~즉시).
    pub fn kill(&mut self) {
        // Job 핸들을 닫으면 KILL_ON_JOB_CLOSE 로 트리 전체가 끝남
        #[cfg(windows)]
        drop(self.job.take());
        let _ = self.child.kill();
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.process_id()
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.kill();
    }
}

/// 자식 프로세스를 넣을 Job (닫히면 트리 전체 종료)
#[cfg(windows)]
fn job_for(pid: u32) -> Option<win32job::Job> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&info).ok()?;
    // SAFETY: 방금 띄운 자식의 pid 로 핸들을 열고, 넘긴 뒤 바로 닫는다.
    unsafe {
        let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return None;
        }
        let ok = job.assign_process(h as isize).is_ok();
        CloseHandle(h);
        ok.then_some(job)
    }
}
