use std::collections::HashMap;
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(test, feature = "perf-metrics"))]
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use crate::i18n::t;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const DEFAULT_MAX_STDOUT_BYTES: usize = 32 * 1024 * 1024;
pub const DEFAULT_MAX_STDERR_BYTES: usize = 256 * 1024;
#[cfg(test)]
pub const DEFAULT_MAX_STREAM_LINE_BYTES: usize = 64 * 1024;
const MAX_REPO_LOCK_CACHE_ENTRIES: usize = 256;
const PIPE_JOIN_GRACE_MS: u64 = 150;

#[cfg(any(test, feature = "perf-metrics"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GitMetricsSnapshot {
    pub spawns: u64,
    pub active: usize,
    pub max_concurrent: usize,
    pub total_exec_ns: u64,
}

#[cfg(any(test, feature = "perf-metrics"))]
static GIT_SPAWNS: AtomicU64 = AtomicU64::new(0);
#[cfg(any(test, feature = "perf-metrics"))]
static GIT_ACTIVE: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(test, feature = "perf-metrics"))]
static GIT_MAX_CONCURRENT: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(test, feature = "perf-metrics"))]
static GIT_EXEC_NS: AtomicU64 = AtomicU64::new(0);

#[cfg(any(test, feature = "perf-metrics"))]
pub(crate) fn reset_git_metrics() {
    GIT_SPAWNS.store(0, Ordering::Relaxed);
    GIT_MAX_CONCURRENT.store(GIT_ACTIVE.load(Ordering::Relaxed), Ordering::Relaxed);
    GIT_EXEC_NS.store(0, Ordering::Relaxed);
}

#[cfg(any(test, feature = "perf-metrics"))]
pub(crate) fn snapshot_git_metrics() -> GitMetricsSnapshot {
    GitMetricsSnapshot {
        spawns: GIT_SPAWNS.load(Ordering::Relaxed),
        active: GIT_ACTIVE.load(Ordering::Relaxed),
        max_concurrent: GIT_MAX_CONCURRENT.load(Ordering::Relaxed),
        total_exec_ns: GIT_EXEC_NS.load(Ordering::Relaxed),
    }
}

#[cfg(any(test, feature = "perf-metrics"))]
struct GitMetricGuard {
    started: Instant,
}

#[cfg(any(test, feature = "perf-metrics"))]
impl GitMetricGuard {
    fn enter() -> Self {
        GIT_SPAWNS.fetch_add(1, Ordering::Relaxed);
        let active = GIT_ACTIVE.fetch_add(1, Ordering::Relaxed) + 1;
        let mut prev = GIT_MAX_CONCURRENT.load(Ordering::Relaxed);
        while active > prev {
            match GIT_MAX_CONCURRENT.compare_exchange_weak(
                prev,
                active,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => prev = actual,
            }
        }
        Self {
            started: Instant::now(),
        }
    }
}

#[cfg(any(test, feature = "perf-metrics"))]
impl Drop for GitMetricGuard {
    fn drop(&mut self) {
        GIT_ACTIVE.fetch_sub(1, Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        GIT_EXEC_NS.fetch_add(elapsed, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    GitNotAvailable(String),
    InvalidRepository(String),
    Timeout {
        command: String,
        timeout_secs: u64,
        message: String,
    },
    Cancelled,
    Authentication(String),
    PermissionDenied(String),
    Conflict(String),
    Execution {
        exit_code: Option<i32>,
        message: String,
    },
    OutputLimitExceeded {
        limit_bytes: usize,
    },
}

impl GitError {
    pub fn is_auth_or_timeout(&self) -> bool {
        matches!(self, GitError::Authentication(_) | GitError::Timeout { .. })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_cancelled(&self) -> bool {
        matches!(self, GitError::Cancelled)
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GitError::GitNotAvailable(msg) => write!(f, "{msg}"),
            GitError::InvalidRepository(msg) => write!(f, "{msg}"),
            GitError::Timeout { message, .. } => write!(f, "{message}"),
            GitError::Cancelled => write!(
                f,
                "{}",
                t("Operación Git cancelada.", "Git operation cancelled.")
            ),
            GitError::Authentication(msg) => write!(f, "{msg}"),
            GitError::PermissionDenied(msg) => write!(f, "{msg}"),
            GitError::Conflict(msg) => write!(f, "{msg}"),
            GitError::Execution { message, .. } => write!(f, "{message}"),
            GitError::OutputLimitExceeded { limit_bytes } => {
                let mb = (*limit_bytes as f64) / (1024.0 * 1024.0);
                write!(
                    f,
                    "{} ({mb:.1} MB).",
                    t(
                        "La salida de Git superó el límite de seguridad",
                        "Git output exceeded the safety limit",
                    )
                )
            }
        }
    }
}

impl std::error::Error for GitError {}

/// Cooperative cancellation token for read-only Git operations.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitOpKind {
    Read,
    Write,
    NetworkRead,
    NetworkWrite,
}

impl GitOpKind {
    pub fn is_read(self) -> bool {
        matches!(self, GitOpKind::Read | GitOpKind::NetworkRead)
    }
}

#[derive(Clone, Debug)]
pub struct GitCommandSpec {
    pub repo_path: Option<PathBuf>,
    pub args: Vec<String>,
    pub op_kind: GitOpKind,
    pub stdin_data: Option<Vec<u8>>,
    pub timeout: Option<Duration>,
    pub max_output_bytes: Option<usize>,
    pub c_locale: bool,
    pub no_optional_locks: bool,
    pub literal_pathspecs: bool,
    pub accepted_exit_codes: Vec<i32>,
}

impl GitCommandSpec {
    pub fn new(op_kind: GitOpKind) -> Self {
        Self {
            repo_path: None,
            args: Vec::new(),
            op_kind,
            stdin_data: None,
            timeout: match op_kind {
                GitOpKind::NetworkRead | GitOpKind::NetworkWrite => Some(Duration::from_secs(45)),
                GitOpKind::Read | GitOpKind::Write => None,
            },
            max_output_bytes: Some(DEFAULT_MAX_STDOUT_BYTES),
            c_locale: false,
            no_optional_locks: op_kind.is_read(),
            literal_pathspecs: false,
            accepted_exit_codes: vec![0],
        }
    }

    pub fn in_repo(mut self, repo_path: impl Into<PathBuf>) -> Self {
        self.repo_path = Some(repo_path.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.args = args.into_iter().map(|s| s.as_ref().to_string()).collect();
        self
    }

    pub fn c_locale(mut self, enabled: bool) -> Self {
        self.c_locale = enabled;
        self
    }

    pub fn literal_pathspecs(mut self, enabled: bool) -> Self {
        self.literal_pathspecs = enabled;
        self
    }

    pub fn stdin_bytes(mut self, data: Vec<u8>) -> Self {
        self.stdin_data = Some(data);
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn accepted_exit_codes(mut self, codes: Vec<i32>) -> Self {
        self.accepted_exit_codes = codes;
        self
    }
}

#[derive(Clone, Debug)]
pub struct GitOutput {
    #[allow(dead_code)]
    pub exit_code: Option<i32>,
    pub stdout: String,
    #[allow(dead_code)]
    pub stderr: String,
}

use crate::platform::apply_macos_path;

/// Redacts embedded credentials from URLs (`scheme://user:pass@host`, `scheme://token@host`)
/// and common auth headers/prefixes (`Bearer`, `Basic`, `x-access-token:`, `oauth2:`).
pub fn redact_credentials(input: &str) -> String {
    let mut out = redact_url_userinfo(input);
    for prefix in ["Bearer ", "bearer ", "Basic ", "basic "] {
        out = redact_token_after_prefix(&out, prefix);
    }
    for prefix in ["x-access-token:", "oauth2:"] {
        out = redact_token_after_prefix(&out, prefix);
    }
    out
}

fn redact_url_userinfo(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let after_scheme_start = scheme_pos + 3;
        result.push_str(&rest[..after_scheme_start]);
        let after = &rest[after_scheme_start..];

        // Find end of URL authority (before /, ?, #, whitespace, quotes, or ')')
        let authority_end = after
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\'' | '"' | ')' | '>' | ';')
            })
            .unwrap_or(after.len());
        let authority = &after[..authority_end];
        if let Some(at_pos) = authority.rfind('@') {
            let userinfo = &authority[..at_pos];
            let host = &authority[at_pos..];
            if let Some(colon_pos) = userinfo.find(':') {
                result.push_str(&userinfo[..colon_pos + 1]);
                result.push_str("***");
            } else {
                result.push_str("***");
            }
            result.push_str(host);
        } else {
            result.push_str(authority);
        }
        rest = &after[authority_end..];
    }
    result.push_str(rest);
    result
}

fn redact_token_after_prefix(input: &str, prefix: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(prefix) {
        let after_prefix = pos + prefix.len();
        result.push_str(&rest[..after_prefix]);
        let tail = &rest[after_prefix..];
        let tok_end = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '\'' | '"' | '@' | '/' | ';' | ',' | ')')
            })
            .unwrap_or(tail.len());
        if tok_end > 0 {
            result.push_str("***");
        }
        rest = &tail[tok_end..];
    }
    result.push_str(rest);
    result
}

fn read_pipe_bounded<R: Read>(mut reader: R, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < limit {
                    let remaining = limit - buf.len();
                    if n <= remaining {
                        buf.extend_from_slice(&chunk[..n]);
                    } else {
                        buf.extend_from_slice(&chunk[..remaining]);
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok((buf, truncated))
}

fn read_pipe_in_thread<R: Read + Send + 'static>(
    reader: Option<R>,
    limit: usize,
) -> mpsc::Receiver<io::Result<(Vec<u8>, bool)>> {
    let (tx, rx) = mpsc::channel();
    if let Some(r) = reader {
        std::thread::spawn(move || {
            let _ = tx.send(read_pipe_bounded(r, limit));
        });
    } else {
        let _ = tx.send(Ok((Vec::new(), false)));
    }
    rx
}

#[derive(Debug)]
enum PipeReadError {
    Io(io::Error),
    TimedOut,
    Disconnected,
}

fn recv_pipe_grace(
    rx: mpsc::Receiver<io::Result<(Vec<u8>, bool)>>,
    grace: Duration,
) -> Result<(Vec<u8>, bool), PipeReadError> {
    match rx.recv_timeout(grace) {
        Ok(Ok((bytes, truncated))) => Ok((bytes, truncated)),
        Ok(Err(e)) => Err(PipeReadError::Io(e)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(PipeReadError::TimedOut),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(PipeReadError::Disconnected),
    }
}

fn wait_child_bounded(child: &mut Child, max_wait: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + max_wait;
    let mut poll_us = 250u64;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_micros(poll_us));
                poll_us = (poll_us * 2).min(10_000);
            }
            Err(_) => return None,
        }
    }
}

fn kill_and_reap(child: &mut Child) {
    #[cfg(unix)]
    {
        // Best-effort process group kill so descendant processes holding pipes cannot hang.
        let pgid = format!("-{}", child.id());
        let _ = Command::new("/bin/kill")
            .args(["-KILL", &pgid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = wait_child_bounded(child, Duration::from_millis(500));
}

fn wait_child_with_cancel_timeout(
    child: &mut Child,
    cancel: Option<&CancelToken>,
    deadline: Option<Instant>,
    cmd_name: &str,
    timeout_secs: u64,
) -> Result<std::process::ExitStatus, GitError> {
    let mut poll_us = 250u64;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st),
            Ok(None) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    kill_and_reap(child);
                    return Err(GitError::Cancelled);
                }
                if let Some(dl) = deadline
                    && Instant::now() >= dl
                {
                    kill_and_reap(child);
                    return Err(GitError::Timeout {
                        command: cmd_name.to_string(),
                        timeout_secs,
                        message: t(
                            "Tiempo de espera agotado esperando finalización del proceso Git.",
                            "Timed out waiting for Git process to exit.",
                        )
                        .to_string(),
                    });
                }
                std::thread::sleep(Duration::from_micros(poll_us));
                poll_us = match poll_us {
                    250 => 500,
                    500 => 1_000,
                    1_000 => 2_000,
                    2_000 => 5_000,
                    _ => 20_000,
                };
            }
            Err(e) => {
                kill_and_reap(child);
                return Err(GitError::Execution {
                    exit_code: None,
                    message: format!(
                        "{}: {e}",
                        t(
                            "Error esperando proceso git",
                            "Error waiting for git process"
                        )
                    ),
                });
            }
        }
    }
}

enum StreamMsg {
    Line { bytes: Vec<u8>, truncated: bool },
    Eof,
    Err(io::Error),
}

fn read_stream_line_exact<R: BufRead>(
    reader: &mut R,
    max_line_bytes: usize,
) -> io::Result<Option<(Vec<u8>, bool)>> {
    let mut line_buf = Vec::new();
    let mut total_read = 0usize;
    let mut truncated = false;
    let mut hit_newline = false;
    let mut hit_eof = false;

    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            hit_eof = true;
            break;
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let consume = nl_pos + 1;
            let remaining = max_line_bytes.saturating_sub(line_buf.len());
            if consume <= remaining {
                line_buf.extend_from_slice(&available[..consume]);
            } else {
                line_buf.extend_from_slice(&available[..remaining]);
                truncated = true;
            }
            reader.consume(consume);
            total_read += consume;
            hit_newline = true;
            break;
        }
        let consume = available.len();
        let remaining = max_line_bytes.saturating_sub(line_buf.len());
        if consume <= remaining {
            line_buf.extend_from_slice(available);
        } else {
            line_buf.extend_from_slice(&available[..remaining]);
            truncated = true;
        }
        reader.consume(consume);
        total_read += consume;
    }

    if hit_eof && total_read == 0 {
        return Ok(None);
    }
    let _ = hit_newline;
    Ok(Some((line_buf, truncated)))
}

fn classify_failure(exit_code: Option<i32>, stdout: &str, stderr: &str) -> GitError {
    let raw_msg = if !stderr.trim().is_empty() {
        stderr.trim().to_string()
    } else if !stdout.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        format!(
            "{} ({exit_code:?})",
            t("git salió con código", "git exited with code")
        )
    };
    let safe_msg = redact_credentials(&raw_msg);
    let low = safe_msg.to_ascii_lowercase();

    if low.contains("not a git repository") {
        return GitError::InvalidRepository(safe_msg);
    }
    if [
        "authentication",
        "could not read username",
        "terminal prompts disabled",
        "publickey",
        "401",
        "403",
        "credential",
        "login",
        "unable to access",
    ]
    .iter()
    .any(|p| low.contains(p))
    {
        return GitError::Authentication(safe_msg);
    }
    if low.contains("permission denied") || low.contains("access is denied") {
        return GitError::PermissionDenied(safe_msg);
    }
    if low.contains("conflict") || low.contains("merge conflict") {
        return GitError::Conflict(safe_msg);
    }
    GitError::Execution {
        exit_code,
        message: safe_msg,
    }
}

fn build_command(spec: &GitCommandSpec) -> Command {
    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    if spec.literal_pathspecs {
        cmd.arg("--literal-pathspecs");
    }
    cmd.args(&spec.args);
    if let Some(dir) = &spec.repo_path {
        cmd.current_dir(dir);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GCM_INTERACTIVE", "never");
    if spec.c_locale {
        cmd.env("LC_ALL", "C");
    }
    if spec.no_optional_locks {
        cmd.env("GIT_OPTIONAL_LOCKS", "0");
    }
    if spec.stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GitExecutor;

impl GitExecutor {
    pub fn run(&self, spec: &GitCommandSpec) -> Result<GitOutput, GitError> {
        self.run_cancellable(spec, None)
    }

    pub fn run_cancellable(
        &self,
        spec: &GitCommandSpec,
        cancel: Option<&CancelToken>,
    ) -> Result<GitOutput, GitError> {
        let allow_cancel = spec.op_kind.is_read();
        if allow_cancel && cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }

        let mut cmd = build_command(spec);
        #[cfg(any(test, feature = "perf-metrics"))]
        let _metric_guard = GitMetricGuard::enter();
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                GitError::GitNotAvailable(
                    t(
                        "No se encontró el comando 'git' en el PATH del sistema.",
                        "The 'git' command was not found in the system PATH.",
                    )
                    .to_string(),
                )
            } else {
                GitError::GitNotAvailable(format!(
                    "{}: {e}",
                    t("No se pudo ejecutar 'git'", "Could not run 'git'")
                ))
            }
        })?;

        let stdin_writer = if let Some(data) = spec.stdin_data.clone() {
            if let Some(mut stdin) = child.stdin.take() {
                if data.len() > 8192 {
                    Some(std::thread::spawn(move || stdin.write_all(&data)))
                } else {
                    if let Err(e) = stdin.write_all(&data) {
                        // Broken pipe is common when git fails early; still collect stderr.
                        let _ = e;
                    }
                    drop(stdin);
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let max_stdout = spec.max_output_bytes.unwrap_or(usize::MAX);
        let deadline = if allow_cancel {
            spec.timeout.map(|d| Instant::now() + d)
        } else if matches!(spec.op_kind, GitOpKind::NetworkWrite) {
            spec.timeout.map(|d| Instant::now() + d)
        } else {
            None
        };

        let active_cancel = allow_cancel && cancel.is_some();
        let (status, stdout_bytes, stdout_truncated, stderr_bytes) = if deadline.is_none()
            && !active_cancel
        {
            // Fast path for non-timed, non-cancelled commands: drain stderr on 1 helper thread,
            // read stdout directly on the calling thread, and wait() with zero polling sleep.
            let stderr_handle = child.stderr.take().map(|err_pipe| {
                std::thread::spawn(move || read_pipe_bounded(err_pipe, DEFAULT_MAX_STDERR_BYTES))
            });
            let (stdout_bytes, stdout_truncated) = match child.stdout.take() {
                Some(out_pipe) => read_pipe_bounded(out_pipe, max_stdout).map_err(|e| {
                    kill_and_reap(&mut child);
                    GitError::Execution {
                        exit_code: None,
                        message: format!(
                            "{}: {e}",
                            t(
                                "Error leyendo la salida estándar de git",
                                "Error reading git stdout",
                            )
                        ),
                    }
                })?,
                None => (Vec::new(), false),
            };
            if let Some(h) = stdin_writer {
                let _ = h.join();
            }
            let status = child.wait().map_err(|e| GitError::Execution {
                exit_code: None,
                message: format!(
                    "{}: {e}",
                    t(
                        "Error esperando proceso git",
                        "Error waiting for git process"
                    )
                ),
            })?;
            let stderr_bytes = match stderr_handle {
                Some(h) => match h.join() {
                    Ok(Ok((b, _))) => b,
                    Ok(Err(e)) => {
                        return Err(GitError::Execution {
                            exit_code: status.code(),
                            message: format!(
                                "{}: {e}",
                                t("Error leyendo stderr de git", "Error reading git stderr",)
                            ),
                        });
                    }
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };
            (status, stdout_bytes, stdout_truncated, stderr_bytes)
        } else {
            let stdout_rx = read_pipe_in_thread(child.stdout.take(), max_stdout);
            let stderr_rx = read_pipe_in_thread(child.stderr.take(), DEFAULT_MAX_STDERR_BYTES);

            let mut poll_us = 250u64;
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        if active_cancel && cancel.is_some_and(CancelToken::is_cancelled) {
                            kill_and_reap(&mut child);
                            let _ = recv_pipe_grace(
                                stdout_rx,
                                Duration::from_millis(PIPE_JOIN_GRACE_MS),
                            );
                            let _ = recv_pipe_grace(
                                stderr_rx,
                                Duration::from_millis(PIPE_JOIN_GRACE_MS),
                            );
                            if let Some(h) = stdin_writer {
                                let _ = h.join();
                            }
                            return Err(GitError::Cancelled);
                        }
                        if let Some(dl) = deadline
                            && Instant::now() >= dl
                        {
                            kill_and_reap(&mut child);
                            let _ = recv_pipe_grace(
                                stdout_rx,
                                Duration::from_millis(PIPE_JOIN_GRACE_MS),
                            );
                            let _ = recv_pipe_grace(
                                stderr_rx,
                                Duration::from_millis(PIPE_JOIN_GRACE_MS),
                            );
                            if let Some(h) = stdin_writer {
                                let _ = h.join();
                            }
                            let secs = spec.timeout.map(|d| d.as_secs()).unwrap_or(0);
                            let cmd_name = spec.args.first().cloned().unwrap_or_default();
                            return Err(GitError::Timeout {
                                    command: cmd_name,
                                    timeout_secs: secs,
                                    message: t(
                                        "Tiempo de espera agotado al ejecutar la operación Git. Es posible que requiera autenticación interactiva.",
                                        "Timed out running the Git operation. Interactive authentication may be required.",
                                    )
                                    .to_string(),
                                });
                        }
                        std::thread::sleep(Duration::from_micros(poll_us));
                        poll_us = match poll_us {
                            250 => 500,
                            500 => 1_000,
                            1_000 => 2_000,
                            2_000 => 5_000,
                            _ => 20_000,
                        };
                    }
                    Err(e) => {
                        kill_and_reap(&mut child);
                        let _ =
                            recv_pipe_grace(stdout_rx, Duration::from_millis(PIPE_JOIN_GRACE_MS));
                        let _ =
                            recv_pipe_grace(stderr_rx, Duration::from_millis(PIPE_JOIN_GRACE_MS));
                        if let Some(h) = stdin_writer {
                            let _ = h.join();
                        }
                        return Err(GitError::Execution {
                            exit_code: None,
                            message: format!(
                                "{}: {e}",
                                t(
                                    "Error esperando proceso git",
                                    "Error waiting for git process"
                                )
                            ),
                        });
                    }
                }
            };

            if let Some(h) = stdin_writer {
                let _ = h.join();
            }
            let (stdout_bytes, stdout_truncated) = match recv_pipe_grace(
                stdout_rx,
                Duration::from_secs(2),
            ) {
                Ok(v) => v,
                Err(PipeReadError::Io(e)) => {
                    return Err(GitError::Execution {
                        exit_code: status.code(),
                        message: format!(
                            "{}: {e}",
                            t(
                                "Error leyendo la salida estándar de git",
                                "Error reading git stdout",
                            )
                        ),
                    });
                }
                Err(PipeReadError::TimedOut) => {
                    return Err(GitError::Execution {
                            exit_code: status.code(),
                            message: t(
                                "Tiempo agotado drenando stdout de git (posible proceso hijo reteniendo el pipe).",
                                "Timed out draining git stdout (a descendant process may still hold the pipe).",
                            )
                            .to_string(),
                        });
                }
                Err(PipeReadError::Disconnected) => (Vec::new(), false),
            };
            let stderr_bytes = match recv_pipe_grace(stderr_rx, Duration::from_secs(2)) {
                Ok((b, _)) => b,
                Err(_) => Vec::new(),
            };
            (status, stdout_bytes, stdout_truncated, stderr_bytes)
        };

        if stdout_truncated && spec.max_output_bytes.is_some() {
            return Err(GitError::OutputLimitExceeded {
                limit_bytes: max_stdout,
            });
        }

        let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        let code = status.code();

        if code.is_some_and(|c| spec.accepted_exit_codes.contains(&c)) {
            Ok(GitOutput {
                exit_code: code,
                stdout,
                stderr,
            })
        } else {
            Err(classify_failure(code, &stdout, &stderr))
        }
    }

    /// Streams `stdout` line-by-line while draining `stderr` concurrently on a background thread
    /// to prevent pipe-buffer deadlocks (used by `git grep` and streaming diff search).
    /// Enforces a per-line byte cap (`max_line_bytes`), optional timeout, and `CancelToken`
    /// even when `stdout` produces zero bytes or a child lingers after closing `stdout`.
    #[cfg(test)]
    pub fn run_streaming_lines(
        &self,
        spec: &GitCommandSpec,
        cancel: Option<&CancelToken>,
        max_line_bytes: usize,
        mut on_line: impl FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<Option<i32>, GitError> {
        self.run_streaming_lines_with_truncation(spec, cancel, max_line_bytes, |bytes, _| {
            on_line(bytes)
        })
    }

    /// Same as `run_streaming_lines`, additionally reporting whether each line exceeded
    /// `max_line_bytes` while strictly preserving byte 0 of the immediately following line.
    pub fn run_streaming_lines_with_truncation(
        &self,
        spec: &GitCommandSpec,
        cancel: Option<&CancelToken>,
        max_line_bytes: usize,
        mut on_line: impl FnMut(&[u8], bool) -> ControlFlow<()>,
    ) -> Result<Option<i32>, GitError> {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }

        let mut cmd = build_command(spec);
        #[cfg(any(test, feature = "perf-metrics"))]
        let _metric_guard = GitMetricGuard::enter();
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                GitError::GitNotAvailable(
                    t(
                        "No se encontró el comando 'git' en el PATH del sistema.",
                        "The 'git' command was not found in the system PATH.",
                    )
                    .to_string(),
                )
            } else {
                GitError::GitNotAvailable(format!(
                    "{}: {e}",
                    t("No se pudo ejecutar 'git'", "Could not run 'git'")
                ))
            }
        })?;

        let stderr_rx = read_pipe_in_thread(child.stderr.take(), DEFAULT_MAX_STDERR_BYTES);
        let stdout = child.stdout.take();
        let deadline = spec.timeout.map(|d| Instant::now() + d);
        let timeout_secs = spec.timeout.map(|d| d.as_secs()).unwrap_or(0);
        let cmd_name = spec.args.first().cloned().unwrap_or_default();
        let mut stopped_early = false;
        let mut cancelled = false;
        let mut timed_out = false;
        let mut read_err: Option<io::Error> = None;

        if let Some(out) = stdout {
            let (tx, rx) = mpsc::sync_channel::<StreamMsg>(128);
            std::thread::spawn(move || {
                let mut reader = io::BufReader::new(out);
                loop {
                    match read_stream_line_exact(&mut reader, max_line_bytes) {
                        Ok(Some((bytes, truncated))) => {
                            if tx.send(StreamMsg::Line { bytes, truncated }).is_err() {
                                break;
                            }
                        }
                        Ok(None) => {
                            let _ = tx.send(StreamMsg::Eof);
                            break;
                        }
                        Err(e) => {
                            let _ = tx.send(StreamMsg::Err(e));
                            break;
                        }
                    }
                }
            });

            let mut poll_ms = 1u64;
            loop {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    cancelled = true;
                    break;
                }
                if let Some(dl) = deadline
                    && Instant::now() >= dl
                {
                    timed_out = true;
                    break;
                }
                let wait_step = if let Some(dl) = deadline {
                    dl.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(poll_ms))
                } else {
                    Duration::from_millis(poll_ms)
                };
                match rx.recv_timeout(wait_step) {
                    Ok(StreamMsg::Line { bytes, truncated }) => {
                        poll_ms = 1;
                        if on_line(&bytes, truncated).is_break() {
                            stopped_early = true;
                            break;
                        }
                    }
                    Ok(StreamMsg::Eof) => break,
                    Ok(StreamMsg::Err(e)) => {
                        read_err = Some(e);
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        poll_ms = (poll_ms * 2).min(20);
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            drop(rx);
        }

        if cancelled || timed_out || stopped_early {
            kill_and_reap(&mut child);
            let _ = recv_pipe_grace(stderr_rx, Duration::from_millis(PIPE_JOIN_GRACE_MS));
            if cancelled {
                return Err(GitError::Cancelled);
            }
            if timed_out {
                return Err(GitError::Timeout {
                    command: cmd_name,
                    timeout_secs,
                    message: t(
                        "Tiempo de espera agotado al ejecutar comando Git en streaming.",
                        "Timed out while running streaming Git command.",
                    )
                    .to_string(),
                });
            }
            return Ok(None);
        }

        if let Some(e) = read_err {
            kill_and_reap(&mut child);
            let _ = recv_pipe_grace(stderr_rx, Duration::from_millis(PIPE_JOIN_GRACE_MS));
            return Err(GitError::Execution {
                exit_code: None,
                message: format!(
                    "{}: {e}",
                    t(
                        "Error leyendo la salida en streaming de Git",
                        "Error reading streaming Git output",
                    )
                ),
            });
        }

        let status =
            wait_child_with_cancel_timeout(&mut child, cancel, deadline, &cmd_name, timeout_secs)?;
        let stderr_bytes = match recv_pipe_grace(stderr_rx, Duration::from_secs(2)) {
            Ok((b, _)) => b,
            Err(_) => Vec::new(),
        };
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        let code = status.code();

        if code.is_some_and(|c| spec.accepted_exit_codes.contains(&c)) {
            Ok(code)
        } else {
            Err(classify_failure(code, "", &stderr))
        }
    }
}

/// RAII guard serializing mutating Git operations for a repository and all its linked worktrees.
/// Uses `Mutex<bool> + Condvar` so it is 100% safe Rust with zero `unsafe` blocks.
pub struct RepoWriteGuard {
    slot: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl Drop for RepoWriteGuard {
    fn drop(&mut self) {
        let (lock, cv) = &*self.slot;
        let mut busy = lock.lock().unwrap_or_else(|e| e.into_inner());
        *busy = false;
        cv.notify_one();
    }
}

struct RepoLockState {
    common_dir_cache: HashMap<String, PathBuf>,
    locks: HashMap<PathBuf, Arc<(Mutex<bool>, std::sync::Condvar)>>,
}

impl RepoLockState {
    fn new() -> Self {
        Self {
            common_dir_cache: HashMap::new(),
            locks: HashMap::new(),
        }
    }
}

static REPO_LOCK_STATE: OnceLock<Mutex<RepoLockState>> = OnceLock::new();

fn lock_state() -> &'static Mutex<RepoLockState> {
    REPO_LOCK_STATE.get_or_init(|| Mutex::new(RepoLockState::new()))
}

fn resolve_canonical_common_dir(repo_path: &str) -> PathBuf {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .args(["rev-parse", "--git-common-dir"])
        .c_locale(true)
        .timeout(Duration::from_secs(5));
    if let Ok(out) = GitExecutor.run(&spec) {
        let trimmed = out.stdout.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            let joined = if p.is_absolute() {
                p.to_path_buf()
            } else {
                Path::new(repo_path).join(p)
            };
            return std::fs::canonicalize(&joined).unwrap_or(joined);
        }
    }
    std::fs::canonicalize(repo_path).unwrap_or_else(|_| PathBuf::from(repo_path))
}

/// Acquires an exclusive per-`git-common-dir` write lock for `repo_path`.
/// Uses a bounded cache (max 256 entries) so memory cannot grow indefinitely.
pub fn lock_repo_write(repo_path: &str) -> RepoWriteGuard {
    let cached = {
        let st = lock_state().lock().unwrap_or_else(|e| e.into_inner());
        st.common_dir_cache.get(repo_path).cloned()
    };

    let common_dir = cached.unwrap_or_else(|| {
        let resolved = resolve_canonical_common_dir(repo_path);
        let mut st = lock_state().lock().unwrap_or_else(|e| e.into_inner());
        if st.common_dir_cache.len() >= MAX_REPO_LOCK_CACHE_ENTRIES {
            st.common_dir_cache.clear();
        }
        st.common_dir_cache
            .insert(repo_path.to_string(), resolved.clone());
        resolved
    });

    let slot = {
        let mut st = lock_state().lock().unwrap_or_else(|e| e.into_inner());
        if st.locks.len() >= MAX_REPO_LOCK_CACHE_ENTRIES {
            st.locks.retain(|_, m| Arc::strong_count(m) > 1);
        }
        st.locks
            .entry(common_dir)
            .or_insert_with(|| Arc::new((Mutex::new(false), std::sync::Condvar::new())))
            .clone()
    };

    let (lock, cv) = &*slot;
    let mut busy = lock.lock().unwrap_or_else(|e| e.into_inner());
    while *busy {
        busy = cv.wait(busy).unwrap_or_else(|e| e.into_inner());
    }
    *busy = true;
    drop(busy);
    RepoWriteGuard { slot }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_credentials_in_urls_and_headers() {
        assert_eq!(
            redact_credentials(
                "fatal: unable to access 'https://user:s3cr3t@github.com/org/repo.git/'"
            ),
            "fatal: unable to access 'https://user:***@github.com/org/repo.git/'"
        );
        assert_eq!(
            redact_credentials("https://ghp_abcdef123456@github.com/org/repo.git"),
            "https://***@github.com/org/repo.git"
        );
        assert_eq!(
            redact_credentials("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9"),
            "Authorization: Bearer ***"
        );
        assert_eq!(
            redact_credentials("git@github.com:org/repo.git"),
            "git@github.com:org/repo.git"
        );
        assert_eq!(
            redact_credentials("https://github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_slow_read_command_without_hanging() {
        let spec = GitCommandSpec::new(GitOpKind::Read)
            .args(["-c", "alias.slow=!sleep 5", "slow"])
            .timeout(Duration::from_millis(150));
        let start = Instant::now();
        let err = GitExecutor.run(&spec).expect_err("expected timeout");
        assert!(matches!(err, GitError::Timeout { .. }), "got {err:?}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn cancel_token_terminates_streaming_command() {
        let cancel = CancelToken::new();
        let cancel_bg = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            cancel_bg.cancel();
        });

        let spec = GitCommandSpec::new(GitOpKind::Read)
            .args(["-c", "alias.slow=!sleep 5", "slow"])
            .timeout(Duration::from_secs(5));
        let start = Instant::now();
        let err = GitExecutor
            .run_cancellable(&spec, Some(&cancel))
            .expect_err("expected cancellation");
        assert!(err.is_cancelled(), "got {err:?}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn output_limit_exceeded_is_reported() {
        let mut spec = GitCommandSpec::new(GitOpKind::Read).args(["--version"]);
        spec.max_output_bytes = Some(4);
        let err = GitExecutor.run(&spec).expect_err("expected limit error");
        assert!(
            matches!(err, GitError::OutputLimitExceeded { limit_bytes: 4 }),
            "got {err:?}"
        );
    }
}
