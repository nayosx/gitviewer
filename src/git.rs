use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::db::TerminalPreset;
use crate::i18n::{self, t};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
const MAX_UNTRACKED_BYTES: u64 = 512 * 1024;
const MAX_AUTO_UNTRACKED_FILES: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingFile {
    pub status: String,
    pub path: String,
    pub old_path: Option<String>,
    pub index_status: char,
    pub worktree_status: char,
}

impl WorkingFile {
    pub fn is_staged(&self) -> bool {
        self.index_status != ' ' && self.index_status != '?' && self.index_status != '!'
    }

    pub fn is_unstaged(&self) -> bool {
        self.worktree_status != ' ' && self.worktree_status != '!'
    }

    pub fn staged_status_label(&self) -> String {
        self.index_status.to_string()
    }

    pub fn unstaged_status_label(&self) -> String {
        if self.index_status == '?' && self.worktree_status == '?' {
            "??".to_string()
        } else {
            self.worktree_status.to_string()
        }
    }

    pub fn is_conflicted(&self) -> bool {
        self.index_status == 'U'
            || self.worktree_status == 'U'
            || (self.index_status == 'A' && self.worktree_status == 'A')
            || (self.index_status == 'D' && self.worktree_status == 'D')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOperationKind {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl MergeOperationKind {
    pub fn label(self) -> &'static str {
        match self {
            MergeOperationKind::Merge => t("Merge en curso", "Merge in progress"),
            MergeOperationKind::Rebase => t("Rebase en curso", "Rebase in progress"),
            MergeOperationKind::CherryPick => t("Cherry-pick en curso", "Cherry-pick in progress"),
            MergeOperationKind::Revert => t("Revert en curso", "Revert in progress"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoMergeState {
    pub operation: Option<MergeOperationKind>,
    pub source_label: Option<String>,
    pub default_merge_msg: Option<String>,
    pub conflicted_files: Vec<WorkingFile>,
}

impl RepoMergeState {
    pub fn is_active(&self) -> bool {
        self.operation.is_some() || !self.conflicted_files.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteModifyResolution {
    KeepOurs,
    KeepTheirs,
    DeleteFile,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchSyncStatus {
    pub branch: String,
    pub upstream: Option<String>,
    pub default_remote: Option<String>,
    pub default_remote_url: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

impl BranchSyncStatus {
    pub fn has_remote(&self) -> bool {
        self.upstream.is_some() || self.default_remote.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullOutcome {
    Pulled { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CherryPickOutcome {
    Applied { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Debug)]
pub struct UntrackedFile {
    pub path: String,
    pub content: String,
    pub too_large: bool,
    pub is_binary: bool,
    pub skipped_limit: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WorkingDiff {
    pub files: Vec<WorkingFile>,
    pub unstaged_diff: String,
    pub staged_diff: String,
    pub untracked_files: Vec<UntrackedFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ResetMode::Soft => t("Suave (--soft)", "Soft (--soft)"),
            ResetMode::Mixed => t("Pendientes (--mixed)", "Unstaged (--mixed)"),
            ResetMode::Hard => t("Completo (--hard)", "Hard (--hard)"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogCommit {
    pub full_hash: String,
    pub short_hash: String,
    pub subject: String,
    pub body: String,
    pub author_name: String,
    pub author_email: String,
    pub date_relative: String,
    pub date_iso: String,
    pub refs: Vec<String>,
    pub parents: Vec<String>,
    pub is_head: bool,
    pub is_merge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBranchScope {
    All,
    LocalOnly,
    CurrentOnly,
}

impl GraphBranchScope {
    pub fn label(self) -> &'static str {
        match self {
            GraphBranchScope::All => t("Todas las ramas", "All branches"),
            GraphBranchScope::LocalOnly => t("Solo locales", "Local only"),
            GraphBranchScope::CurrentOnly => t("Rama actual", "Current branch"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFileChange {
    pub status: String,
    pub path: String,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct CommitDetails {
    pub files: Vec<CommitFileChange>,
    pub diff_raw: String,
    pub on_remote_branches: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    pub reference: String,
    pub message: String,
    pub date_relative: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalBranchInfo {
    pub name: String,
    pub is_current: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub upstream_gone: bool,
    pub short_hash: String,
    pub subject: String,
    pub date_relative: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranchInfo {
    pub full_name: String,
    pub remote: String,
    pub branch: String,
    pub short_hash: String,
    pub subject: String,
    pub date_relative: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagInfo {
    pub name: String,
    pub short_hash: String,
    pub full_hash: String,
    pub subject: String,
    pub date_relative: String,
    pub is_annotated: bool,
    pub annotation: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}

impl RemoteEntry {
    pub fn protocol_badge(&self) -> &'static str {
        let u = self.fetch_url.trim();
        let low = u.to_ascii_lowercase();
        if low.starts_with("https://") {
            "HTTPS"
        } else if low.starts_with("http://") {
            "HTTP"
        } else if low.starts_with("ssh://")
            || (u.contains(':') && !u.contains("://") && u.contains('@'))
        {
            "SSH"
        } else if low.starts_with("git://") {
            "GIT"
        } else {
            "LOCAL"
        }
    }

    pub fn has_custom_push_url(&self) -> bool {
        let p = self.push_url.trim();
        !p.is_empty() && p != self.fetch_url.trim()
    }
}

#[derive(Clone, Debug, Default)]
pub struct BranchCatalog {
    pub local: Vec<LocalBranchInfo>,
    pub remote: Vec<RemoteBranchInfo>,
    pub remotes: Vec<String>,
    pub remote_entries: Vec<RemoteEntry>,
    pub tags: Vec<TagInfo>,
}

#[derive(Clone, Debug)]
pub struct RemoteActionError {
    pub message: String,
    pub fallback_command: String,
    pub is_auth_or_timeout: bool,
}

#[cfg(target_os = "macos")]
fn apply_macos_path(cmd: &mut Command) {
    let cur = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    for extra in ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"] {
        if !cur.split(':').any(|p| p == extra) {
            parts.push(extra.to_string());
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local_bin = format!("{home}/.local/bin");
        if !cur.split(':').any(|p| p == local_bin) {
            parts.push(local_bin);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    if !parts.is_empty() {
        cmd.env("PATH", parts.join(":"));
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_macos_path(_cmd: &mut Command) {}

pub fn run_git(repo_path: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.args(args).current_dir(repo_path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|e| format!("No se pudo ejecutar git: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("git salió con código {:?}", output.status.code())
        } else {
            stderr
        })
    }
}

fn run_git_c_locale(repo_path: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.args(args).current_dir(repo_path).env("LC_ALL", "C");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|e| format!("No se pudo ejecutar git: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("git salió con código {:?}", output.status.code())
        } else {
            stderr
        })
    }
}

/// Runs a network git command non-interactively with `GIT_TERMINAL_PROMPT=0` and a timeout.
/// Returns `Err((message, is_auth_or_timeout))` on failure.
fn run_git_network(
    repo_path: &str,
    args: &[&str],
    timeout_secs: u64,
) -> Result<String, (String, bool)> {
    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.args(args)
        .current_dir(repo_path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| (format!("No se pudo ejecutar git: {e}"), false))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err((
                        t(
                            "Tiempo de espera agotado al conectar con el remoto. Es posible que Git requiera autenticación interactiva.",
                            "Timed out connecting to remote. Git may require interactive authentication.",
                        )
                        .to_string(),
                        true,
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err((format!("Error esperando proceso git: {e}"), false));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

    if status.success() {
        Ok(stdout)
    } else {
        let msg = if !stderr.is_empty() {
            stderr
        } else {
            let out_trim = stdout.trim().to_string();
            if out_trim.is_empty() {
                format!("git salió con código {:?}", status.code())
            } else {
                out_trim
            }
        };
        let low = msg.to_ascii_lowercase();
        let is_auth = [
            "authentication",
            "could not read username",
            "terminal prompts disabled",
            "permission denied",
            "publickey",
            "401",
            "403",
            "credential",
            "login",
            "unable to access",
        ]
        .iter()
        .any(|pat| low.contains(pat));
        Err((msg, is_auth))
    }
}

pub fn shell_quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '&' | '|' | ';' | '<' | '>' | '(' | ')' | '$' | '`'
                )
        })
    {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

pub fn parse_upstream_remote(upstream: &str, remotes: &[String]) -> Option<(String, String)> {
    let trimmed = upstream.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut sorted: Vec<&str> = remotes
        .iter()
        .map(String::as_str)
        .filter(|r| !r.is_empty())
        .collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.len()));
    for r in sorted {
        if let Some(rest) = trimmed.strip_prefix(r).and_then(|s| s.strip_prefix('/')) {
            if !rest.is_empty() {
                return Some((r.to_string(), rest.to_string()));
            }
        }
    }
    trimmed
        .split_once('/')
        .filter(|(r, b)| !r.is_empty() && !b.is_empty())
        .map(|(r, b)| (r.to_string(), b.to_string()))
}

fn parse_upstream_track(track: &str) -> (usize, usize, bool) {
    let inner = track.trim().trim_start_matches('[').trim_end_matches(']');
    if inner.is_empty() {
        return (0, 0, false);
    }
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut gone = false;
    for part in inner.split(',') {
        let p = part.trim();
        if p == "gone" {
            gone = true;
        } else if let Some(rest) = p.strip_prefix("ahead ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                ahead = n;
            }
        } else if let Some(rest) = p.strip_prefix("behind ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                behind = n;
            }
        }
    }
    (ahead, behind, gone)
}

pub fn is_unmerged_delete_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("not fully merged") || err.contains("git branch -D")
}

pub fn build_fetch_prune_command(remote: Option<&str>) -> String {
    match remote.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => format!("git fetch --prune {}", shell_quote_arg(r)),
        None => "git fetch --all --prune".to_string(),
    }
}

pub fn build_pull_command(rebase: bool, remote: Option<&str>, branch: Option<&str>) -> String {
    let mut cmd = if rebase {
        "git pull --rebase".to_string()
    } else {
        "git pull".to_string()
    };
    if let (Some(r), Some(b)) = (
        remote.map(str::trim).filter(|s| !s.is_empty()),
        branch.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        cmd.push(' ');
        cmd.push_str(&shell_quote_arg(r));
        cmd.push(' ');
        cmd.push_str(&shell_quote_arg(b));
    }
    cmd
}

#[cfg(test)]
pub fn build_push_command(set_upstream_remote: Option<&str>, branch: Option<&str>) -> String {
    build_push_command_with_options(set_upstream_remote, branch, false)
}

pub fn build_push_command_with_options(
    set_upstream_remote: Option<&str>,
    branch: Option<&str>,
    follow_tags: bool,
) -> String {
    let tag_flag = if follow_tags { " --follow-tags" } else { "" };
    if let (Some(r), Some(b)) = (
        set_upstream_remote.map(str::trim).filter(|s| !s.is_empty()),
        branch.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        format!(
            "git push{tag_flag} -u {} {}",
            shell_quote_arg(r),
            shell_quote_arg(b)
        )
    } else {
        format!("git push{tag_flag}")
    }
}

pub fn build_push_tag_command(remote: &str, tag_name: &str) -> String {
    let ref_spec = format!("refs/tags/{}", tag_name.trim());
    format!(
        "git push {} {}",
        shell_quote_arg(remote.trim()),
        shell_quote_arg(&ref_spec)
    )
}

pub fn build_push_all_tags_command(remote: &str) -> String {
    format!("git push {} --tags", shell_quote_arg(remote.trim()))
}

pub fn build_remote_delete_tag_command(remote: &str, tag_name: &str) -> String {
    let ref_spec = format!(":refs/tags/{}", tag_name.trim());
    format!(
        "git push {} {}",
        shell_quote_arg(remote.trim()),
        shell_quote_arg(&ref_spec)
    )
}

pub fn build_remote_delete_command(remote: &str, branch: &str) -> String {
    format!(
        "git push {} --delete {}",
        shell_quote_arg(remote.trim()),
        shell_quote_arg(branch.trim())
    )
}

pub fn build_remote_rename_command(
    remote: &str,
    old_branch: &str,
    new_branch: &str,
    from_local: bool,
) -> String {
    let r = shell_quote_arg(remote.trim());
    let old_q = shell_quote_arg(old_branch.trim());
    let new_q = shell_quote_arg(new_branch.trim());
    if from_local {
        format!("git push -u {r} {new_q} && git push {r} --delete {old_q}")
    } else {
        let src_ref = shell_quote_arg(&format!(
            "refs/remotes/{}/{}",
            remote.trim(),
            old_branch.trim()
        ));
        let dst_ref = shell_quote_arg(&format!("refs/heads/{}", new_branch.trim()));
        format!("git push {r} {src_ref}:{dst_ref} && git push {r} --delete {old_q}")
    }
}

/// Validates that a single folder is a Git repository and returns `(normalized_path, folder_name)`.
pub fn validate_single_repo(dir_str: &str) -> Result<(String, String), String> {
    let norm = crate::db::normalize_path(dir_str);
    if norm.is_empty() {
        return Err(t("Ruta vacía.", "Empty path.").to_string());
    }
    let dir = Path::new(&norm);
    if !dir.is_dir() {
        return Err(t(
            "La ruta seleccionada no es una carpeta válida.",
            "The selected path is not a valid folder.",
        )
        .to_string());
    }
    if !dir.join(".git").exists() {
        return Err(t(
            "La carpeta seleccionada no contiene un repositorio Git (.git).",
            "The selected folder does not contain a Git repository (.git).",
        )
        .to_string());
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| norm.clone());
    Ok((norm, name))
}

fn read_untracked_file(repo_path: &str, rel_path: &str) -> Option<UntrackedFile> {
    let full_path = Path::new(repo_path).join(rel_path);
    let meta = fs::metadata(&full_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_UNTRACKED_BYTES {
        return Some(UntrackedFile {
            path: rel_path.to_string(),
            content: String::new(),
            too_large: true,
            is_binary: false,
            skipped_limit: false,
        });
    }
    let bytes = fs::read(&full_path).ok()?;
    if bytes.contains(&0) {
        return Some(UntrackedFile {
            path: rel_path.to_string(),
            content: String::new(),
            too_large: false,
            is_binary: true,
            skipped_limit: false,
        });
    }
    Some(UntrackedFile {
        path: rel_path.to_string(),
        content: String::from_utf8_lossy(&bytes).into_owned(),
        too_large: false,
        is_binary: false,
        skipped_limit: false,
    })
}

fn parse_porcelain_z(raw: &str) -> Vec<WorkingFile> {
    let mut files = Vec::new();
    let mut entries = raw.split('\0');

    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let bytes = entry.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let path = entry[3..].to_string();
        let old_path = if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            entries.next().filter(|s| !s.is_empty()).map(str::to_string)
        } else {
            None
        };

        let trimmed = entry[..2].trim();
        let status = if trimmed.is_empty() {
            "M".to_string()
        } else {
            trimmed.to_string()
        };

        files.push(WorkingFile {
            status,
            path,
            old_path,
            index_status: x,
            worktree_status: y,
        });
    }

    files
}

fn detect_diff_needs(files: &[WorkingFile]) -> (bool, bool) {
    let mut has_unstaged_tracked = false;
    let mut has_staged = false;

    for f in files {
        if f.worktree_status != ' ' && f.worktree_status != '?' && f.worktree_status != '!' {
            has_unstaged_tracked = true;
        }
        if f.is_staged() {
            has_staged = true;
        }
        if has_unstaged_tracked && has_staged {
            break;
        }
    }

    (has_unstaged_tracked, has_staged)
}

pub fn get_working_diff(repo_path: &str, ignore_whitespace: bool) -> Result<WorkingDiff, String> {
    let status_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )?;
    let files = parse_porcelain_z(&status_out);
    let (has_unstaged_tracked, has_staged) = detect_diff_needs(&files);

    let unstaged_diff = if has_unstaged_tracked {
        let diff_args: &[&str] = if ignore_whitespace {
            &["-c", "core.quotepath=false", "diff", "-w"]
        } else {
            &["-c", "core.quotepath=false", "diff"]
        };
        run_git(repo_path, diff_args).unwrap_or_default()
    } else {
        String::new()
    };

    let staged_diff = if has_staged {
        let cached_args: &[&str] = if ignore_whitespace {
            &["-c", "core.quotepath=false", "diff", "--cached", "-w"]
        } else {
            &["-c", "core.quotepath=false", "diff", "--cached"]
        };
        run_git(repo_path, cached_args).unwrap_or_default()
    } else {
        String::new()
    };

    let mut untracked_files = Vec::new();
    let mut untracked_read_count = 0usize;

    for f in &files {
        if f.index_status == '?' && f.worktree_status == '?' {
            if untracked_read_count < MAX_AUTO_UNTRACKED_FILES {
                if let Some(uf) = read_untracked_file(repo_path, &f.path) {
                    untracked_files.push(uf);
                    untracked_read_count += 1;
                }
            } else {
                untracked_files.push(UntrackedFile {
                    path: f.path.clone(),
                    content: String::new(),
                    too_large: false,
                    is_binary: false,
                    skipped_limit: true,
                });
            }
        }
    }

    Ok(WorkingDiff {
        files,
        unstaged_diff,
        staged_diff,
        untracked_files,
    })
}

fn has_head(repo_path: &str) -> bool {
    run_git(repo_path, &["rev-parse", "--verify", "HEAD"]).is_ok()
}

pub fn stage_file(repo_path: &str, file_path: &str) -> Result<(), String> {
    run_git(repo_path, &["add", "--", file_path]).map(|_| ())
}

pub fn stage_files(repo_path: &str, file_paths: &[String]) -> Result<(), String> {
    if file_paths.is_empty() {
        return Ok(());
    }

    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.args(["add", "--pathspec-from-file=-", "--pathspec-file-nul"])
        .current_dir(repo_path)
        .stdin(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar git: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        for path in file_paths {
            let literal_pathspec = format!(":(literal){path}");
            stdin
                .write_all(literal_pathspec.as_bytes())
                .and_then(|_| stdin.write_all(&[0]))
                .map_err(|e| format!("No se pudieron enviar las rutas a git: {e}"))?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("No se pudo completar git add: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("git salió con código {:?}", output.status.code())
        } else {
            stderr
        })
    }
}

pub fn stage_all(repo_path: &str) -> Result<(), String> {
    run_git(repo_path, &["add", "-A"]).map(|_| ())
}

pub fn unstage_file(
    repo_path: &str,
    file_path: &str,
    old_path: Option<&str>,
) -> Result<(), String> {
    if has_head(repo_path) {
        let mut args = vec!["restore", "--staged", "--", file_path];
        if let Some(old) = old_path {
            if !old.is_empty() && old != file_path {
                args.push(old);
            }
        }
        run_git(repo_path, &args).map(|_| ())
    } else {
        run_git(repo_path, &["rm", "--cached", "--", file_path]).map(|_| ())
    }
}

pub fn unstage_all(repo_path: &str) -> Result<(), String> {
    if has_head(repo_path) {
        run_git(repo_path, &["reset"]).map(|_| ())
    } else {
        run_git(repo_path, &["rm", "-r", "--cached", "--", "."]).map(|_| ())
    }
}

pub fn get_last_commit_message(repo_path: &str) -> Result<String, String> {
    if !has_head(repo_path) {
        return Err("No existe un commit previo para enmendar.".to_string());
    }
    let msg = run_git(repo_path, &["log", "-1", "--format=%B"])?;
    Ok(msg.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn commit_staged(repo_path: &str, message: &str) -> Result<String, String> {
    commit_staged_with_options(repo_path, message, false)
}

pub fn commit_staged_with_options(
    repo_path: &str,
    message: &str,
    amend: bool,
) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Escribe un mensaje de commit antes de confirmar.".to_string());
    }
    if amend && !has_head(repo_path) {
        return Err("No existe un commit previo para enmendar.".to_string());
    }

    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    if amend {
        cmd.args(["commit", "--amend", "-F", "-"]);
    } else {
        cmd.args(["commit", "-F", "-"]);
    }
    cmd.current_dir(repo_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar git commit: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(trimmed.as_bytes())
            .map_err(|e| format!("Error enviando el mensaje de commit: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Error esperando git commit: {e}"))?;

    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let summary = stdout
            .lines()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Commit creado")
            .to_string();
        Ok(summary)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        Err(if msg.is_empty() {
            format!("git commit salió con código {:?}", output.status.code())
        } else {
            msg
        })
    }
}

pub fn get_current_branch(repo_path: &str) -> String {
    run_git(repo_path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string())
}

pub fn list_local_branches(repo_path: &str) -> Vec<String> {
    run_git(
        repo_path,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads/",
        ],
    )
    .ok()
    .map(|out| {
        out.lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

pub fn switch_branch(repo_path: &str, branch: &str, stash_first: bool) -> Result<String, String> {
    let target = branch.trim();
    if target.is_empty() {
        return Err("Nombre de rama vacío.".to_string());
    }

    let stashed = if stash_first {
        let label = format!("Respaldo antes de cambiar a {target}");
        stash_working_tree(repo_path, &label)?
    } else {
        false
    };

    run_git(repo_path, &["switch", target])?;

    if stashed {
        Ok(format!(
            "Cambiaste a la rama '{target}'. Tus cambios previos quedaron guardados en Respaldos (Stash)."
        ))
    } else {
        Ok(format!("Cambiaste a la rama '{target}'."))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVerTag {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub has_v_prefix: bool,
}

fn is_valid_semver_num(part: &str) -> Option<u64> {
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

fn is_valid_semver_ident_list(raw: &str, allow_leading_zero_numeric: bool) -> bool {
    if raw.is_empty() {
        return false;
    }
    raw.split('.').all(|seg| {
        if seg.is_empty() || !seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
        if !allow_leading_zero_numeric
            && seg.len() > 1
            && seg.starts_with('0')
            && seg.chars().all(|c| c.is_ascii_digit())
        {
            return false;
        }
        true
    })
}

/// Validates a semantic version tag (`v1.2.3`, `1.2.3-rc.1+2026`, `v1.16.13-release`).
pub fn parse_semver_tag(raw_name: &str) -> Result<SemVerTag, String> {
    let trimmed = raw_name.trim();
    let (has_v_prefix, rest) = if let Some(after_v) = trimmed.strip_prefix('v') {
        (true, after_v)
    } else {
        (false, trimmed)
    };
    let (without_build, build_part) = match rest.split_once('+') {
        Some((l, r)) => (l, Some(r)),
        None => (rest, None),
    };
    if let Some(build) = build_part {
        if !is_valid_semver_ident_list(build, true) {
            return Err(t(
                "Metadatos de compilación (+build) inválidos en la versión.",
                "Invalid build metadata (+build) in version.",
            )
            .to_string());
        }
    }
    let (core, pre_part) = match without_build.split_once('-') {
        Some((l, r)) => (l, Some(r)),
        None => (without_build, None),
    };
    if let Some(pre) = pre_part {
        if !is_valid_semver_ident_list(pre, false) {
            return Err(t(
                "Sufijo de pre-lanzamiento (-prerelease) inválido en la versión.",
                "Invalid pre-release suffix (-prerelease) in version.",
            )
            .to_string());
        }
    }
    let mut nums = core.split('.');
    let Some(maj_s) = nums.next() else {
        return Err(t("Versión vacía.", "Empty version.").to_string());
    };
    let Some(min_s) = nums.next() else {
        return Err(t(
            "Formato SemVer esperado: vMAJOR.MINOR.PATCH (ej. v1.2.3).",
            "Expected SemVer format: vMAJOR.MINOR.PATCH (e.g. v1.2.3).",
        )
        .to_string());
    };
    let Some(pat_s) = nums.next() else {
        return Err(t(
            "Formato SemVer esperado: vMAJOR.MINOR.PATCH (ej. v1.2.3).",
            "Expected SemVer format: vMAJOR.MINOR.PATCH (e.g. v1.2.3).",
        )
        .to_string());
    };
    if nums.next().is_some() {
        return Err(t(
            "La versión base solo debe tener 3 números: MAJOR.MINOR.PATCH.",
            "Base version must have exactly 3 numbers: MAJOR.MINOR.PATCH.",
        )
        .to_string());
    }
    let (Some(major), Some(minor), Some(patch)) = (
        is_valid_semver_num(maj_s),
        is_valid_semver_num(min_s),
        is_valid_semver_num(pat_s),
    ) else {
        return Err(t(
            "MAJOR, MINOR y PATCH deben ser enteros sin ceros a la izquierda (ej. v1.0.2).",
            "MAJOR, MINOR, and PATCH must be integers without leading zeros (e.g. v1.0.2).",
        )
        .to_string());
    };
    Ok(SemVerTag {
        major,
        minor,
        patch,
        has_v_prefix,
    })
}

pub fn suggest_next_semver_tags(tags: &[TagInfo]) -> (String, String, String) {
    let best = tags
        .iter()
        .filter_map(|tag| parse_semver_tag(&tag.name).ok())
        .max_by(|a, b| (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch)));

    match best {
        Some(v) => {
            let prefix = if v.has_v_prefix { "v" } else { "" };
            (
                format!("{prefix}{}.{}.{}", v.major, v.minor, v.patch + 1),
                format!("{prefix}{}.{}.0", v.major, v.minor + 1),
                format!("{prefix}{}.0.0", v.major + 1),
            )
        }
        None => (
            "v0.1.0".to_string(),
            "v0.2.0".to_string(),
            "v1.0.0".to_string(),
        ),
    }
}

pub fn validate_tag_name(
    repo_path: &str,
    raw_name: &str,
    require_semver: bool,
) -> Result<String, String> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(t(
            "El nombre del tag no puede estar vacío.",
            "Tag name cannot be empty.",
        )
        .to_string());
    }
    if name.starts_with('-') {
        return Err(t(
            "El nombre del tag no puede empezar con '-'.",
            "Tag name cannot start with '-'.",
        )
        .to_string());
    }
    let full_ref = format!("refs/tags/{name}");
    run_git(repo_path, &["check-ref-format", &full_ref]).map_err(|_| {
        if i18n::is_es() {
            format!("Nombre de tag inválido: '{name}'. Evita espacios, '..', '~', '^', ':' o '\\'.")
        } else {
            format!("Invalid tag name: '{name}'. Avoid spaces, '..', '~', '^', ':', or '\\'.")
        }
    })?;
    if require_semver {
        parse_semver_tag(name)?;
    }
    Ok(name.to_string())
}

pub fn list_tags(repo_path: &str) -> Result<Vec<TagInfo>, String> {
    let out = run_git_c_locale(
        repo_path,
        &[
            "for-each-ref",
            "--sort=-creatordate",
            "--format=%(refname:short)%1f%(objecttype)%1f%(*objectname:short)%1f%(objectname:short)%1f%(*objectname)%1f%(objectname)%1f%(creatordate:relative)%1f%(*contents:subject)%1f%(contents:subject)%1e",
            "refs/tags",
        ],
    )?;

    let mut tags = Vec::new();
    for rec in out.split('\x1e') {
        let line = rec.trim_matches(|c| c == '\r' || c == '\n');
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(9, '\x1f');
        let name = parts.next().unwrap_or("").trim().to_string();
        if name.is_empty() {
            continue;
        }
        let object_type = parts.next().unwrap_or("").trim();
        let deref_short = parts.next().unwrap_or("").trim();
        let obj_short = parts.next().unwrap_or("").trim();
        let deref_full = parts.next().unwrap_or("").trim();
        let obj_full = parts.next().unwrap_or("").trim();
        let date_relative = parts.next().unwrap_or("").trim().to_string();
        let deref_subject = parts.next().unwrap_or("").trim();
        let obj_subject = parts.next().unwrap_or("").trim();

        let is_annotated = object_type == "tag";
        let short_hash = if !deref_short.is_empty() {
            deref_short.to_string()
        } else {
            obj_short.to_string()
        };
        let full_hash = if !deref_full.is_empty() {
            deref_full.to_string()
        } else {
            obj_full.to_string()
        };
        let (subject, annotation) = if is_annotated {
            (deref_subject.to_string(), obj_subject.to_string())
        } else {
            (obj_subject.to_string(), String::new())
        };

        tags.push(TagInfo {
            name,
            short_hash,
            full_hash,
            subject,
            date_relative,
            is_annotated,
            annotation,
        });
    }
    Ok(tags)
}

pub fn create_tag(
    repo_path: &str,
    raw_name: &str,
    target_ref: Option<&str>,
    annotation_message: Option<&str>,
    require_semver: bool,
) -> Result<String, String> {
    let valid_name = validate_tag_name(repo_path, raw_name, require_semver)?;
    let msg = annotation_message.map(str::trim).filter(|s| !s.is_empty());
    let target = target_ref
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));

    let mut args: Vec<&str> = vec!["tag"];
    if let Some(m) = msg {
        args.push("-a");
        args.push(&valid_name);
        args.push("-m");
        args.push(m);
    } else {
        args.push(&valid_name);
    }
    if let Some(t_ref) = target {
        args.push(t_ref);
    }

    run_git(repo_path, &args)?;
    Ok(if i18n::is_es() {
        format!("Tag '{valid_name}' creado.")
    } else {
        format!("Tag '{valid_name}' created.")
    })
}

pub fn delete_local_tag(repo_path: &str, tag_name: &str) -> Result<String, String> {
    let name = tag_name.trim();
    if name.is_empty() || name.starts_with('-') {
        return Err(t("Nombre de tag inválido.", "Invalid tag name.").to_string());
    }
    run_git(repo_path, &["tag", "-d", name])?;
    Ok(if i18n::is_es() {
        format!("Tag local '{name}' eliminado.")
    } else {
        format!("Local tag '{name}' deleted.")
    })
}

pub fn validate_branch_name(repo_path: &str, raw_name: &str) -> Result<String, String> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err("El nombre de la rama no puede estar vacío.".to_string());
    }
    if name.starts_with('-') {
        return Err("El nombre de la rama no puede empezar con '-'.".to_string());
    }
    run_git(repo_path, &["check-ref-format", "--branch", name]).map_err(|_| {
        format!("Nombre de rama inválido: '{name}'. Evita espacios, '..', '~', '^', ':' o '\\'.")
    })?;
    Ok(name.to_string())
}

pub fn validate_remote_name(raw_name: &str) -> Result<String, String> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(t(
            "El nombre del remoto no puede estar vacío.",
            "Remote name cannot be empty.",
        )
        .to_string());
    }
    if name.starts_with('-') {
        return Err(t(
            "El nombre del remoto no puede empezar con '-'.",
            "Remote name cannot start with '-'.",
        )
        .to_string());
    }
    if name.chars().any(char::is_whitespace)
        || name.contains("..")
        || ['/', '\\', ':', '?', '*', '[', '~', '^']
            .iter()
            .any(|ch| name.contains(*ch))
    {
        return Err(t(
            "Nombre de remoto inválido. Usa solo letras, números, '-', '_' o '.'.",
            "Invalid remote name. Use only letters, numbers, '-', '_', or '.'.",
        )
        .to_string());
    }
    Ok(name.to_string())
}

pub fn validate_remote_url(raw_url: &str) -> Result<String, String> {
    let url = raw_url.trim();
    if url.is_empty() {
        return Err(t(
            "La URL del remoto no puede estar vacía.",
            "Remote URL cannot be empty.",
        )
        .to_string());
    }
    if url.starts_with('-') || url.chars().any(|c| c.is_control()) {
        return Err(t("URL de remoto inválida.", "Invalid remote URL.").to_string());
    }
    Ok(url.to_string())
}

pub fn parse_remote_v_output(raw: &str) -> Vec<RemoteEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, (String, String)> = HashMap::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name_part, rest)) = trimmed.split_once('\t') else {
            continue;
        };
        let name = name_part.trim();
        if name.is_empty() {
            continue;
        }
        let rest_trimmed = rest.trim();
        let (url, is_push) = if let Some(u) = rest_trimmed.strip_suffix("(push)") {
            (u.trim(), true)
        } else if let Some(u) = rest_trimmed.strip_suffix("(fetch)") {
            (u.trim(), false)
        } else {
            (rest_trimmed, false)
        };
        if !map.contains_key(name) {
            order.push(name.to_string());
            map.insert(name.to_string(), (String::new(), String::new()));
        }
        if let Some(entry) = map.get_mut(name) {
            if is_push {
                if entry.1.is_empty() {
                    entry.1 = url.to_string();
                }
            } else if entry.0.is_empty() {
                entry.0 = url.to_string();
            }
        }
    }

    let mut entries: Vec<RemoteEntry> = order
        .into_iter()
        .filter_map(|name| {
            let (fetch_url, push_url) = map.remove(&name)?;
            let effective_fetch = if fetch_url.is_empty() {
                push_url.clone()
            } else {
                fetch_url
            };
            let effective_push = if push_url.is_empty() {
                effective_fetch.clone()
            } else {
                push_url
            };
            Some(RemoteEntry {
                name,
                fetch_url: effective_fetch,
                push_url: effective_push,
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        let a_orig = a.name != "origin";
        let b_orig = b.name != "origin";
        a_orig.cmp(&b_orig).then_with(|| a.name.cmp(&b.name))
    });
    entries
}

pub fn list_remotes(repo_path: &str) -> Vec<RemoteEntry> {
    let mut entries = run_git(repo_path, &["remote", "-v"])
        .ok()
        .map(|out| parse_remote_v_output(&out))
        .unwrap_or_default();

    if let Ok(raw_names) = run_git(repo_path, &["remote"]) {
        for line in raw_names.lines() {
            let name = line.trim();
            if !name.is_empty() && !entries.iter().any(|e| e.name == name) {
                entries.push(RemoteEntry {
                    name: name.to_string(),
                    fetch_url: String::new(),
                    push_url: String::new(),
                });
            }
        }
    }

    entries.sort_by(|a, b| {
        let a_orig = a.name != "origin";
        let b_orig = b.name != "origin";
        a_orig.cmp(&b_orig).then_with(|| a.name.cmp(&b.name))
    });
    entries
}

pub fn add_remote(
    repo_path: &str,
    raw_name: &str,
    raw_fetch_url: &str,
    raw_push_url: Option<&str>,
) -> Result<String, String> {
    let name = validate_remote_name(raw_name)?;
    let fetch_url = validate_remote_url(raw_fetch_url)?;
    let push_url = match raw_push_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) if p != fetch_url => Some(validate_remote_url(p)?),
        _ => None,
    };
    run_git(repo_path, &["remote", "add", &name, &fetch_url])?;
    if let Some(p) = push_url {
        run_git(repo_path, &["remote", "set-url", "--push", &name, &p])?;
    }
    Ok(if i18n::is_es() {
        format!("Remoto '{name}' agregado.")
    } else {
        format!("Remote '{name}' added.")
    })
}

pub fn update_remote(
    repo_path: &str,
    old_name: &str,
    raw_new_name: &str,
    raw_fetch_url: &str,
    raw_push_url: Option<&str>,
) -> Result<String, String> {
    let old_valid = validate_remote_name(old_name)?;
    let new_valid = validate_remote_name(raw_new_name)?;
    let fetch_url = validate_remote_url(raw_fetch_url)?;
    let push_url = match raw_push_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) if p != fetch_url => Some(validate_remote_url(p)?),
        _ => None,
    };

    if new_valid != old_valid {
        run_git(repo_path, &["remote", "rename", &old_valid, &new_valid])?;
    }
    run_git(repo_path, &["remote", "set-url", &new_valid, &fetch_url])?;
    if let Some(p) = push_url {
        run_git(repo_path, &["remote", "set-url", "--push", &new_valid, &p])?;
    } else {
        let key = format!("remote.{new_valid}.pushurl");
        let _ = run_git(repo_path, &["config", "--unset-all", &key]);
    }
    Ok(if i18n::is_es() {
        format!("Remoto '{new_valid}' actualizado.")
    } else {
        format!("Remote '{new_valid}' updated.")
    })
}

pub fn remove_remote(repo_path: &str, raw_name: &str) -> Result<String, String> {
    let name = validate_remote_name(raw_name)?;
    run_git(repo_path, &["remote", "remove", &name])?;
    Ok(if i18n::is_es() {
        format!("Remoto '{name}' eliminado.")
    } else {
        format!("Remote '{name}' removed.")
    })
}

pub fn list_branch_catalog(repo_path: &str) -> Result<BranchCatalog, String> {
    let remote_entries = list_remotes(repo_path);
    let remotes: Vec<String> = remote_entries.iter().map(|r| r.name.clone()).collect();

    let local_raw = run_git_c_locale(
        repo_path,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track)%1f%(objectname:short)%1f%(committerdate:relative)%1f%(contents:subject)",
            "refs/heads/",
        ],
    )?;

    let mut local = Vec::new();
    for line in local_raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(7, '\x1f');
        let head = parts.next().unwrap_or("").trim();
        let name = parts.next().unwrap_or("").trim().to_string();
        if name.is_empty() {
            continue;
        }
        let upstream_raw = parts.next().unwrap_or("").trim();
        let track_raw = parts.next().unwrap_or("").trim();
        let short_hash = parts.next().unwrap_or("").trim().to_string();
        let date_relative = parts.next().unwrap_or("").trim().to_string();
        let subject = parts.next().unwrap_or("").trim().to_string();
        let (ahead, behind, upstream_gone) = parse_upstream_track(track_raw);

        local.push(LocalBranchInfo {
            name,
            is_current: head == "*",
            upstream: (!upstream_raw.is_empty()).then(|| upstream_raw.to_string()),
            ahead,
            behind,
            upstream_gone,
            short_hash,
            subject,
            date_relative,
        });
    }
    local.sort_by_key(|b| !b.is_current);

    let remote_raw = run_git_c_locale(
        repo_path,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(symref)%1f%(refname:short)%1f%(objectname:short)%1f%(committerdate:relative)%1f%(contents:subject)",
            "refs/remotes/",
        ],
    )
    .unwrap_or_default();

    let mut remote = Vec::new();
    for line in remote_raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(5, '\x1f');
        let symref = parts.next().unwrap_or("").trim();
        let full_name = parts.next().unwrap_or("").trim().to_string();
        if !symref.is_empty() || full_name.is_empty() || full_name.ends_with("/HEAD") {
            continue;
        }
        let Some((remote_name, branch_name)) = parse_upstream_remote(&full_name, &remotes) else {
            continue;
        };
        let short_hash = parts.next().unwrap_or("").trim().to_string();
        let date_relative = parts.next().unwrap_or("").trim().to_string();
        let subject = parts.next().unwrap_or("").trim().to_string();

        remote.push(RemoteBranchInfo {
            full_name,
            remote: remote_name,
            branch: branch_name,
            short_hash,
            subject,
            date_relative,
        });
    }

    let tags = list_tags(repo_path).unwrap_or_default();

    Ok(BranchCatalog {
        local,
        remote,
        remotes,
        remote_entries,
        tags,
    })
}

pub fn create_local_branch(
    repo_path: &str,
    name: &str,
    start_point: Option<&str>,
    switch_to: bool,
    track_remote: bool,
    stash_first: bool,
) -> Result<String, String> {
    let valid_name = validate_branch_name(repo_path, name)?;
    let base = start_point.map(str::trim).filter(|s| !s.is_empty());

    if switch_to {
        let stashed = if stash_first {
            let label = format!("Respaldo antes de crear rama {valid_name}");
            stash_working_tree(repo_path, &label)?
        } else {
            false
        };

        let mut args: Vec<&str> = vec!["switch"];
        if track_remote && base.is_some() {
            args.push("--track");
        }
        args.push("-c");
        args.push(&valid_name);
        if let Some(b) = base {
            args.push(b);
        }
        run_git(repo_path, &args)?;

        if stashed {
            Ok(format!(
                "Rama '{valid_name}' creada y activada. Tus cambios previos quedaron en Respaldos (Stash)."
            ))
        } else {
            Ok(format!("Rama '{valid_name}' creada y activada."))
        }
    } else {
        let mut args: Vec<&str> = vec!["branch"];
        if track_remote && base.is_some() {
            args.push("--track");
        }
        args.push(&valid_name);
        if let Some(b) = base {
            args.push(b);
        }
        run_git(repo_path, &args)?;
        Ok(format!("Rama local '{valid_name}' creada."))
    }
}

pub fn rename_local_branch(
    repo_path: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, String> {
    let old_clean = old_name.trim();
    if old_clean.is_empty() {
        return Err("Rama origen vacía.".to_string());
    }
    let valid_new = validate_branch_name(repo_path, new_name)?;
    if old_clean == valid_new {
        return Err("El nuevo nombre es igual al nombre actual.".to_string());
    }
    run_git(repo_path, &["branch", "-m", old_clean, &valid_new])?;
    Ok(format!("Rama renombrada: '{old_clean}' → '{valid_new}'."))
}

pub fn delete_local_branch(repo_path: &str, branch: &str, force: bool) -> Result<String, String> {
    let target = branch.trim();
    if target.is_empty() {
        return Err("Nombre de rama vacío.".to_string());
    }
    if get_current_branch(repo_path) == target {
        return Err("No puedes eliminar la rama activa. Cambia primero a otra rama.".to_string());
    }
    let flag = if force { "-D" } else { "-d" };
    run_git(repo_path, &["branch", flag, target])?;
    Ok(format!("Rama local '{target}' eliminada."))
}

pub fn fetch_remote_prune(
    repo_path: &str,
    remote: Option<&str>,
) -> Result<String, RemoteActionError> {
    let clean_remote = remote.map(str::trim).filter(|s| !s.is_empty());
    let fallback_command = build_fetch_prune_command(clean_remote);
    let args: Vec<&str> = match clean_remote {
        Some(r) => vec!["fetch", "--prune", r],
        None => vec!["fetch", "--all", "--prune"],
    };
    run_git_network(repo_path, &args, 30).map_err(|(message, is_auth_or_timeout)| {
        RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        }
    })?;
    Ok(if let Some(r) = clean_remote {
        if i18n::is_es() {
            format!("Referencias actualizadas desde '{r}' (git fetch --prune).")
        } else {
            format!("Fetched remote references from '{r}' (git fetch --prune).")
        }
    } else {
        t(
            "Referencias remotas actualizadas (git fetch --all --prune).",
            "Remote references updated (git fetch --all --prune).",
        )
        .to_string()
    })
}

pub fn get_branch_sync_status(repo_path: &str) -> BranchSyncStatus {
    let branch = run_git(repo_path, &["symbolic-ref", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let upstream = if branch.is_empty() {
        None
    } else {
        run_git(
            repo_path,
            &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
        )
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    };

    let (ahead, behind) = if upstream.is_some() {
        run_git(
            repo_path,
            &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
        )
        .ok()
        .and_then(|out| {
            let mut parts = out.split_whitespace();
            let a = parts.next()?.parse::<usize>().ok()?;
            let b = parts.next()?.parse::<usize>().ok()?;
            Some((a, b))
        })
        .unwrap_or((0, 0))
    } else {
        (0, 0)
    };

    let remote_entries = list_remotes(repo_path);
    let remotes: Vec<String> = remote_entries.iter().map(|r| r.name.clone()).collect();

    let default_remote = if remotes.iter().any(|r| r == "origin") {
        Some("origin".to_string())
    } else {
        remotes.first().cloned()
    };

    let active_remote_name = upstream
        .as_deref()
        .and_then(|up| parse_upstream_remote(up, &remotes).map(|(r, _)| r))
        .or_else(|| default_remote.clone());

    let default_remote_url = active_remote_name.as_deref().and_then(|rname| {
        remote_entries
            .iter()
            .find(|e| e.name == rname)
            .map(|e| e.fetch_url.clone())
            .filter(|u| !u.is_empty())
    });

    BranchSyncStatus {
        branch,
        upstream,
        default_remote,
        default_remote_url,
        ahead,
        behind,
    }
}

pub fn pull_current_branch(
    repo_path: &str,
    rebase: bool,
    remote_if_no_upstream: Option<&str>,
    branch_if_no_upstream: Option<&str>,
) -> Result<PullOutcome, RemoteActionError> {
    let clean_r = remote_if_no_upstream
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    let clean_b = branch_if_no_upstream
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));

    let fallback_command = build_pull_command(rebase, clean_r, clean_b);
    let mut args: Vec<&str> = vec!["pull"];
    if rebase {
        args.push("--rebase");
    }
    if let (Some(r), Some(b)) = (clean_r, clean_b) {
        args.push(r);
        args.push(b);
    }

    match run_git_network(repo_path, &args, 45) {
        Ok(stdout) => {
            let low = stdout.to_ascii_lowercase();
            let message =
                if low.contains("already up to date") || low.contains("already up-to-date") {
                    t(
                        "Ya estás actualizado con el remoto.",
                        "Already up to date with remote.",
                    )
                    .to_string()
                } else {
                    t(
                        "Cambios descargados del remoto (pull).",
                        "Pulled changes from remote.",
                    )
                    .to_string()
                };
            Ok(PullOutcome::Pulled { message })
        }
        Err((message, is_auth_or_timeout)) => {
            let status_out = run_git(
                repo_path,
                &[
                    "-c",
                    "core.quotepath=false",
                    "status",
                    "--porcelain",
                    "-uall",
                    "-z",
                ],
            )
            .unwrap_or_default();
            let files = parse_porcelain_z(&status_out);
            let merge_state = get_repo_merge_state(repo_path, &files);
            if merge_state.operation.is_some() || !merge_state.conflicted_files.is_empty() {
                let n = merge_state.conflicted_files.len();
                let conflict_msg = if i18n::is_es() {
                    format!("Pull completado con {n} archivo(s) en conflicto.")
                } else {
                    format!("Pull resulted in {n} conflicted file(s).")
                };
                return Ok(PullOutcome::Conflicts {
                    message: conflict_msg,
                });
            }
            Err(RemoteActionError {
                message,
                fallback_command,
                is_auth_or_timeout,
            })
        }
    }
}

#[cfg(test)]
pub fn push_current_branch(
    repo_path: &str,
    set_upstream_remote: Option<&str>,
    branch: Option<&str>,
) -> Result<String, RemoteActionError> {
    push_current_branch_with_options(repo_path, set_upstream_remote, branch, false)
}

pub fn push_current_branch_with_options(
    repo_path: &str,
    set_upstream_remote: Option<&str>,
    branch: Option<&str>,
    follow_tags: bool,
) -> Result<String, RemoteActionError> {
    let clean_r = set_upstream_remote
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    let clean_b = branch
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));

    let fallback_command = build_push_command_with_options(clean_r, clean_b, follow_tags);
    let setting_upstream = clean_r.is_some() && clean_b.is_some();
    let mut args: Vec<&str> = vec!["push"];
    if follow_tags {
        args.push("--follow-tags");
    }
    if let (Some(r), Some(b)) = (clean_r, clean_b) {
        args.push("-u");
        args.push(r);
        args.push(b);
    }

    run_git_network(repo_path, &args, 45).map_err(|(message, is_auth_or_timeout)| {
        RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        }
    })?;

    Ok(if setting_upstream {
        t(
            "Rama publicada y cambios subidos al remoto (push -u).",
            "Branch published and pushed to remote (push -u).",
        )
        .to_string()
    } else if follow_tags {
        t(
            "Cambios y tags anotados subidos al remoto (push --follow-tags).",
            "Changes and annotated tags pushed to remote (push --follow-tags).",
        )
        .to_string()
    } else {
        t(
            "Cambios subidos al remoto (push).",
            "Changes pushed to remote.",
        )
        .to_string()
    })
}

pub fn push_tag(
    repo_path: &str,
    remote: &str,
    tag_name: &str,
) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    let tag = tag_name.trim();
    if r.is_empty() || r.starts_with('-') || tag.is_empty() || tag.starts_with('-') {
        return Err(RemoteActionError {
            message: t("Remoto o tag inválido.", "Invalid remote or tag.").to_string(),
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        });
    }
    let ref_spec = format!("refs/tags/{tag}");
    let fallback_command = build_push_tag_command(r, tag);
    run_git_network(repo_path, &["push", r, &ref_spec], 45).map_err(
        |(message, is_auth_or_timeout)| RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        },
    )?;
    Ok(if i18n::is_es() {
        format!("Tag '{tag}' subido a '{r}'.")
    } else {
        format!("Tag '{tag}' pushed to '{r}'.")
    })
}

pub fn push_all_tags(repo_path: &str, remote: &str) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    if r.is_empty() || r.starts_with('-') {
        return Err(RemoteActionError {
            message: t("Remoto inválido.", "Invalid remote.").to_string(),
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        });
    }
    let fallback_command = build_push_all_tags_command(r);
    run_git_network(repo_path, &["push", r, "--tags"], 45).map_err(
        |(message, is_auth_or_timeout)| RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        },
    )?;
    Ok(if i18n::is_es() {
        format!("Todos los tags subidos a '{r}'.")
    } else {
        format!("All tags pushed to '{r}'.")
    })
}

pub fn delete_remote_tag(
    repo_path: &str,
    remote: &str,
    tag_name: &str,
) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    let tag = tag_name.trim();
    if r.is_empty() || r.starts_with('-') || tag.is_empty() || tag.starts_with('-') {
        return Err(RemoteActionError {
            message: t("Remoto o tag inválido.", "Invalid remote or tag.").to_string(),
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        });
    }
    let ref_spec = format!(":refs/tags/{tag}");
    let fallback_command = build_remote_delete_tag_command(r, tag);
    run_git_network(repo_path, &["push", r, &ref_spec], 30).map_err(
        |(message, is_auth_or_timeout)| RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        },
    )?;
    Ok(if i18n::is_es() {
        format!("Tag '{tag}' eliminado de '{r}'.")
    } else {
        format!("Tag '{tag}' deleted from '{r}'.")
    })
}

pub fn delete_remote_branch(
    repo_path: &str,
    remote: &str,
    branch: &str,
) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    let b = branch.trim();
    let fallback_command = build_remote_delete_command(r, b);
    run_git_network(repo_path, &["push", r, "--delete", b], 30).map_err(
        |(message, is_auth_or_timeout)| RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        },
    )?;
    Ok(format!("Rama remota '{r}/{b}' eliminada."))
}

pub fn delete_local_and_remote_branch(
    repo_path: &str,
    branch: &str,
    force: bool,
    remote: &str,
    remote_branch: &str,
) -> Result<String, RemoteActionError> {
    delete_local_branch(repo_path, branch, force).map_err(|message| RemoteActionError {
        message,
        fallback_command: String::new(),
        is_auth_or_timeout: false,
    })?;

    let r = remote.trim();
    let rb = remote_branch.trim();
    let fallback_command = build_remote_delete_command(r, rb);
    match run_git_network(repo_path, &["push", r, "--delete", rb], 30) {
        Ok(_) => Ok(format!(
            "Rama '{branch}' eliminada en local y en '{r}/{rb}'."
        )),
        Err((msg, is_auth)) => Err(RemoteActionError {
            message: format!(
                "La rama local '{branch}' se eliminó, pero falló al eliminar en remoto '{r}/{rb}': {msg}"
            ),
            fallback_command,
            is_auth_or_timeout: is_auth,
        }),
    }
}

pub fn rename_branch_with_remote(
    repo_path: &str,
    old_name: &str,
    new_name: &str,
    remote: &str,
    remote_old_branch: &str,
) -> Result<String, RemoteActionError> {
    let valid_new =
        validate_branch_name(repo_path, new_name).map_err(|message| RemoteActionError {
            message,
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        })?;
    rename_local_branch(repo_path, old_name, &valid_new).map_err(|message| RemoteActionError {
        message,
        fallback_command: String::new(),
        is_auth_or_timeout: false,
    })?;

    let r = remote.trim();
    let rold = remote_old_branch.trim();
    let fallback_command = build_remote_rename_command(r, rold, &valid_new, true);
    if let Err((msg, is_auth)) = run_git_network(repo_path, &["push", "-u", r, &valid_new], 30) {
        return Err(RemoteActionError {
            message: format!(
                "Rama local renombrada a '{valid_new}', pero falló al subirla a '{r}': {msg}"
            ),
            fallback_command,
            is_auth_or_timeout: is_auth,
        });
    }
    if let Err((msg, is_auth)) = run_git_network(repo_path, &["push", r, "--delete", rold], 30) {
        return Err(RemoteActionError {
            message: format!(
                "Se subió '{r}/{valid_new}', pero falló al eliminar la antigua '{r}/{rold}': {msg}"
            ),
            fallback_command: build_remote_delete_command(r, rold),
            is_auth_or_timeout: is_auth,
        });
    }
    Ok(format!(
        "Rama renombrada a '{valid_new}' en local y en '{r}'."
    ))
}

pub fn rename_remote_branch_only(
    repo_path: &str,
    remote: &str,
    old_branch: &str,
    new_branch: &str,
) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    let old_b = old_branch.trim();
    let valid_new =
        validate_branch_name(repo_path, new_branch).map_err(|message| RemoteActionError {
            message,
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        })?;
    if old_b == valid_new {
        return Err(RemoteActionError {
            message: "El nuevo nombre es igual al nombre actual en el remoto.".to_string(),
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        });
    }

    let fallback_command = build_remote_rename_command(r, old_b, &valid_new, false);
    let refspec = format!("refs/remotes/{r}/{old_b}:refs/heads/{valid_new}");
    if let Err((msg, is_auth)) = run_git_network(repo_path, &["push", r, &refspec], 30) {
        return Err(RemoteActionError {
            message: format!("No se pudo crear '{r}/{valid_new}': {msg}"),
            fallback_command,
            is_auth_or_timeout: is_auth,
        });
    }
    if let Err((msg, is_auth)) = run_git_network(repo_path, &["push", r, "--delete", old_b], 30) {
        return Err(RemoteActionError {
            message: format!(
                "Se creó '{r}/{valid_new}', pero falló al eliminar '{r}/{old_b}': {msg}"
            ),
            fallback_command: build_remote_delete_command(r, old_b),
            is_auth_or_timeout: is_auth,
        });
    }
    let _ = run_git_network(repo_path, &["fetch", "--prune", r], 20);
    Ok(format!(
        "Rama remota renombrada: '{r}/{old_b}' → '{r}/{valid_new}'."
    ))
}

pub fn discard_file_changes(
    repo_path: &str,
    file_path: &str,
    is_untracked: bool,
    stash_first: bool,
) -> Result<String, String> {
    let rel = Path::new(file_path);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(t("Ruta de archivo no permitida.", "File path not allowed.").to_string());
    }

    if stash_first {
        let label = if i18n::is_es() {
            format!("Respaldo antes de descartar {file_path}")
        } else {
            format!("Backup before discarding {file_path}")
        };
        let out = run_git(
            repo_path,
            &["stash", "push", "-u", "-m", &label, "--", file_path],
        )?;
        if out.contains("No local changes to save") {
            return Ok(if i18n::is_es() {
                format!("No había cambios por descartar en {file_path}.")
            } else {
                format!("There were no changes to discard in {file_path}.")
            });
        }
        return Ok(if i18n::is_es() {
            format!("Cambios de {file_path} guardados en Respaldos (Stash) y limpiados del árbol.")
        } else {
            format!("Changes in {file_path} saved to Stash and cleaned from the working tree.")
        });
    }

    if is_untracked {
        let full = Path::new(repo_path).join(rel);
        if full.is_file() {
            fs::remove_file(&full).map_err(|e| {
                if i18n::is_es() {
                    format!("No se pudo eliminar '{file_path}': {e}")
                } else {
                    format!("Could not delete '{file_path}': {e}")
                }
            })?;
        } else if full.exists() {
            return Err(if i18n::is_es() {
                format!("'{file_path}' no es un archivo regular.")
            } else {
                format!("'{file_path}' is not a regular file.")
            });
        }
        return Ok(if i18n::is_es() {
            format!("Archivo sin seguimiento eliminado: {file_path}")
        } else {
            format!("Untracked file deleted: {file_path}")
        });
    }

    run_git(repo_path, &["restore", "--worktree", "--", file_path])?;
    Ok(if i18n::is_es() {
        format!("Cambios descartados: {file_path}")
    } else {
        format!("Changes discarded: {file_path}")
    })
}

pub fn create_manual_stash(
    repo_path: &str,
    message: &str,
    include_untracked: bool,
) -> Result<String, String> {
    let status_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )?;
    if parse_porcelain_z(&status_out).is_empty() {
        return Err(t(
            "No hay cambios locales para guardar en Stash.",
            "No local changes to save to Stash.",
        )
        .to_string());
    }

    let trimmed = message.trim();
    let label = if trimmed.is_empty() {
        t(
            "Respaldo manual desde GitViewerRust",
            "Manual backup from GitViewerRust",
        )
    } else {
        trimmed
    };

    let args: Vec<&str> = if include_untracked {
        vec!["stash", "push", "-u", "-m", label]
    } else {
        vec!["stash", "push", "-m", label]
    };
    let out = run_git(repo_path, &args)?;
    if out.contains("No local changes to save") {
        return Err(t(
            "No hay cambios para guardar con las opciones seleccionadas.",
            "There are no changes to save with the selected options.",
        )
        .to_string());
    }
    Ok(if i18n::is_es() {
        format!("Respaldo guardado en Stash: {label}")
    } else {
        format!("Backup saved to Stash: {label}")
    })
}

fn parse_commit_log_output(raw: &str, skip: usize, limit: usize) -> (Vec<LogCommit>, bool) {
    parse_commit_log_output_with_head(raw, skip, limit, None, true)
}

fn parse_commit_log_output_with_head(
    raw: &str,
    skip: usize,
    limit: usize,
    head_hash: Option<&str>,
    fallback_first_is_head: bool,
) -> (Vec<LogCommit>, bool) {
    let mut commits = Vec::new();
    for (idx, record) in raw.split('\x1e').enumerate() {
        let rec = record.trim_matches(|c| c == '\n' || c == '\r');
        if rec.is_empty() {
            continue;
        }
        let mut fields = rec.split('\x1f');
        let Some(full_hash) = fields.next().map(|s| s.trim().to_string()) else {
            continue;
        };
        if full_hash.is_empty() {
            continue;
        }
        let short_hash = fields.next().unwrap_or("").trim().to_string();
        let subject = fields.next().unwrap_or("").trim().to_string();
        let body = fields.next().unwrap_or("").trim().to_string();
        let author_name = fields.next().unwrap_or("").trim().to_string();
        let author_email = fields.next().unwrap_or("").trim().to_string();
        let date_relative = fields.next().unwrap_or("").trim().to_string();
        let date_iso = fields.next().unwrap_or("").trim().to_string();
        let refs_raw = fields.next().unwrap_or("").trim();
        let parents_raw = fields.next().unwrap_or("").trim();

        let refs: Vec<String> = refs_raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let parents: Vec<String> = parents_raw
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let is_head = (fallback_first_is_head && skip == 0 && idx == 0)
            || head_hash.is_some_and(|h| h == full_hash)
            || refs
                .iter()
                .any(|r| r == "HEAD" || r.starts_with("HEAD -> "));
        let is_merge = parents.len() > 1;

        commits.push(LogCommit {
            full_hash,
            short_hash,
            subject,
            body,
            author_name,
            author_email,
            date_relative,
            date_iso,
            refs,
            parents,
            is_head,
            is_merge,
        });
    }

    let limit = limit.max(1);
    let has_more = commits.len() > limit;
    if has_more {
        commits.truncate(limit);
    }
    (commits, has_more)
}

pub fn get_commit_log(
    repo_path: &str,
    skip: usize,
    limit: usize,
) -> Result<(Vec<LogCommit>, bool), String> {
    if !has_head(repo_path) {
        return Ok((Vec::new(), false));
    }

    let limit = limit.clamp(1, 200);
    let skip_arg = format!("--skip={skip}");
    let limit_arg = format!("{}", limit + 1);
    let out = run_git(
        repo_path,
        &[
            "log",
            &skip_arg,
            "-n",
            &limit_arg,
            "--date=format:%Y-%m-%d %H:%M",
            "--format=%H%x1f%h%x1f%s%x1f%b%x1f%an%x1f%ae%x1f%ar%x1f%ad%x1f%D%x1f%P%x1e",
        ],
    )?;

    Ok(parse_commit_log_output(&out, skip, limit))
}

pub fn get_commit_graph_log(
    repo_path: &str,
    scope: GraphBranchScope,
    limit: usize,
) -> Result<(Vec<LogCommit>, bool), String> {
    if !has_head(repo_path) {
        return Ok((Vec::new(), false));
    }

    let head_hash = run_git(repo_path, &["rev-parse", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let limit = limit.clamp(1, 1000);
    let limit_arg = format!("{}", limit + 1);
    let mut args: Vec<&str> = vec!["log", "--topo-order", "--decorate=full"];
    match scope {
        GraphBranchScope::All => args.push("--all"),
        GraphBranchScope::LocalOnly => {
            args.push("--branches");
            args.push("--tags");
        }
        GraphBranchScope::CurrentOnly => {}
    }
    args.extend([
        "-n",
        &limit_arg,
        "--date=format:%Y-%m-%d %H:%M",
        "--format=%H%x1f%h%x1f%s%x1f%b%x1f%an%x1f%ae%x1f%ar%x1f%ad%x1f%D%x1f%P%x1e",
    ]);

    let out = run_git(repo_path, &args)?;
    Ok(parse_commit_log_output_with_head(
        &out,
        0,
        limit,
        head_hash.as_deref(),
        false,
    ))
}

pub fn get_commit_details(repo_path: &str, full_hash: &str) -> Result<CommitDetails, String> {
    let name_status_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "diff-tree",
            "--no-commit-id",
            "--name-status",
            "-r",
            "--root",
            "--first-parent",
            "-m",
            full_hash,
        ],
    )?;

    let numstat_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "diff-tree",
            "--no-commit-id",
            "--numstat",
            "-r",
            "--root",
            "--first-parent",
            "-m",
            full_hash,
        ],
    )
    .unwrap_or_default();

    let mut stats_by_path: HashMap<String, (Option<usize>, Option<usize>)> = HashMap::new();
    for line in numstat_out.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(add_s) = parts.next() else {
            continue;
        };
        let Some(del_s) = parts.next() else {
            continue;
        };
        let Some(path_s) = parts.next() else {
            continue;
        };
        let adds = add_s.trim().parse::<usize>().ok();
        let dels = del_s.trim().parse::<usize>().ok();
        stats_by_path.insert(path_s.trim().to_string(), (adds, dels));
    }

    let mut files = Vec::new();
    for line in name_status_out.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let raw_status = cols[0].trim();
        let status = raw_status
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "M".to_string());
        let path = if (status == "R" || status == "C") && cols.len() >= 3 {
            cols[2].trim().to_string()
        } else {
            cols[1].trim().to_string()
        };

        let (additions, deletions) = stats_by_path.get(&path).copied().unwrap_or((None, None));
        files.push(CommitFileChange {
            status,
            path,
            additions,
            deletions,
        });
    }

    let diff_raw = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "show",
            "--format=",
            "--first-parent",
            "-m",
            full_hash,
        ],
    )
    .unwrap_or_default();

    let on_remote_branches = remote_branches_containing_commit(repo_path, full_hash);

    Ok(CommitDetails {
        files,
        diff_raw,
        on_remote_branches,
    })
}

pub fn remote_branches_containing_commit(repo_path: &str, full_hash: &str) -> Vec<String> {
    let remote_out =
        run_git(repo_path, &["branch", "-r", "--contains", full_hash]).unwrap_or_default();
    remote_out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("->"))
        .map(str::to_string)
        .collect()
}

fn stash_working_tree(repo_path: &str, label: &str) -> Result<bool, String> {
    let status_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )?;
    if parse_porcelain_z(&status_out).is_empty() {
        return Ok(false);
    }

    let out = run_git(repo_path, &["stash", "push", "-u", "-m", label])?;
    Ok(!out.contains("No local changes to save"))
}

pub fn rollback_to_commit(
    repo_path: &str,
    target_hash: &str,
    short_hash: &str,
    mode: ResetMode,
    stash_first: bool,
) -> Result<String, String> {
    let stashed = if stash_first {
        let label = format!("Respaldo antes de rollback -> {short_hash}");
        stash_working_tree(repo_path, &label)?
    } else {
        false
    };

    run_git(repo_path, &["reset", mode.flag(), target_hash])?;

    if stashed {
        Ok(format!(
            "Rollback ({}) a {short_hash}. Tus cambios previos quedaron guardados en Respaldos (Stash).",
            mode.label()
        ))
    } else {
        Ok(format!("Rollback ({}) a {short_hash}.", mode.label()))
    }
}

pub fn revert_commit(
    repo_path: &str,
    target_hash: &str,
    short_hash: &str,
    is_merge: bool,
    stash_first: bool,
) -> Result<String, String> {
    let stashed = if stash_first {
        let label = format!("Respaldo antes de revert -> {short_hash}");
        stash_working_tree(repo_path, &label)?
    } else {
        false
    };

    let res = if is_merge {
        run_git(repo_path, &["revert", "--no-edit", "-m", "1", target_hash])
    } else {
        run_git(repo_path, &["revert", "--no-edit", target_hash])
    };

    if let Err(err) = res {
        let _ = run_git(repo_path, &["revert", "--abort"]);
        return Err(if i18n::is_es() {
            format!(
                "No se pudo revertir {short_hash} automáticamente (se abortó para mantener el repo limpio): {err}"
            )
        } else {
            format!(
                "Could not revert {short_hash} automatically (aborted to keep the repo clean): {err}"
            )
        });
    }

    if stashed {
        Ok(if i18n::is_es() {
            format!(
                "Commit {short_hash} revertido. Tus cambios previos quedaron guardados en Respaldos (Stash)."
            )
        } else {
            format!("Commit {short_hash} reverted. Your previous changes were saved to Stash.")
        })
    } else {
        Ok(if i18n::is_es() {
            format!("Commit {short_hash} revertido con un nuevo commit.")
        } else {
            format!("Commit {short_hash} reverted with a new commit.")
        })
    }
}

pub fn cherry_pick_commit(
    repo_path: &str,
    target_hash: &str,
    short_hash: &str,
    is_merge: bool,
    stash_first: bool,
) -> Result<CherryPickOutcome, String> {
    let target = target_hash.trim();
    if target.is_empty() || target.starts_with('-') {
        return Err(t(
            "Hash de commit inválido para cherry-pick.",
            "Invalid commit hash for cherry-pick.",
        )
        .to_string());
    }

    let stashed = if stash_first {
        let label = format!("Respaldo antes de cherry-pick -> {short_hash}");
        stash_working_tree(repo_path, &label)?
    } else {
        false
    };

    let res = if is_merge {
        run_git(repo_path, &["cherry-pick", "-m", "1", target])
    } else {
        run_git(repo_path, &["cherry-pick", target])
    };

    match res {
        Ok(_) => {
            let message = if stashed {
                if i18n::is_es() {
                    format!(
                        "Cherry-pick de {short_hash} aplicado. Tus cambios previos quedaron en Respaldos (Stash)."
                    )
                } else {
                    format!(
                        "Cherry-picked {short_hash}. Your previous changes were saved to Stash."
                    )
                }
            } else if i18n::is_es() {
                format!("Cherry-pick de {short_hash} aplicado.")
            } else {
                format!("Cherry-picked commit {short_hash}.")
            };
            Ok(CherryPickOutcome::Applied { message })
        }
        Err(err) => {
            let status_out = run_git(
                repo_path,
                &[
                    "-c",
                    "core.quotepath=false",
                    "status",
                    "--porcelain",
                    "-uall",
                    "-z",
                ],
            )
            .unwrap_or_default();
            let files = parse_porcelain_z(&status_out);
            let state = get_repo_merge_state(repo_path, &files);
            if state.operation == Some(MergeOperationKind::CherryPick)
                || !state.conflicted_files.is_empty()
            {
                let n = state.conflicted_files.len();
                let message = if i18n::is_es() {
                    format!("Cherry-pick de {short_hash} con {n} archivo(s) en conflicto.")
                } else {
                    format!("Cherry-pick of {short_hash} has {n} conflicted file(s).")
                };
                return Ok(CherryPickOutcome::Conflicts { message });
            }
            Err(err)
        }
    }
}

pub fn list_stashes(repo_path: &str) -> Result<Vec<StashEntry>, String> {
    let out = run_git(
        repo_path,
        &["stash", "list", "-n", "30", "--format=%gd%x1f%gs%x1f%ar"],
    )?;

    let mut entries = Vec::new();
    for line in out.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split('\x1f');
        let Some(reference) = parts.next().map(|s| s.trim().to_string()) else {
            continue;
        };
        if reference.is_empty() {
            continue;
        }
        let message = parts.next().unwrap_or("").trim().to_string();
        let date_relative = parts.next().unwrap_or("").trim().to_string();

        let files_out = run_git(
            repo_path,
            &[
                "-c",
                "core.quotepath=false",
                "stash",
                "show",
                "--name-only",
                "--include-untracked",
                &reference,
            ],
        )
        .or_else(|_| {
            run_git(
                repo_path,
                &[
                    "-c",
                    "core.quotepath=false",
                    "stash",
                    "show",
                    "--name-only",
                    &reference,
                ],
            )
        })
        .unwrap_or_default();

        let files: Vec<String> = files_out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        entries.push(StashEntry {
            reference,
            message,
            date_relative,
            files,
        });
    }

    Ok(entries)
}

pub fn apply_stash(repo_path: &str, stash_ref: &str, drop_after: bool) -> Result<String, String> {
    let subcmd = if drop_after { "pop" } else { "apply" };
    match run_git(repo_path, &["stash", subcmd, stash_ref]) {
        Ok(_) => Ok(if drop_after {
            if i18n::is_es() {
                format!("Respaldo {stash_ref} aplicado y quitado de la lista.")
            } else {
                format!("Backup {stash_ref} applied and removed from the list.")
            }
        } else if i18n::is_es() {
            format!("Respaldo {stash_ref} aplicado.")
        } else {
            format!("Backup {stash_ref} applied.")
        }),
        Err(err) => Err(if i18n::is_es() {
            format!(
                "No se pudo aplicar {stash_ref} (el respaldo sigue guardado en la lista): {err}"
            )
        } else {
            format!("Could not apply {stash_ref} (the backup remains saved in the list): {err}")
        }),
    }
}

pub fn drop_stash(repo_path: &str, stash_ref: &str) -> Result<(), String> {
    run_git(repo_path, &["stash", "drop", stash_ref]).map(|_| ())
}

pub fn open_in_explorer(target_path: &str) {
    #[cfg(windows)]
    {
        let p = Path::new(target_path);
        if p.is_file() {
            let _ = Command::new("explorer")
                .arg(format!("/select,{target_path}"))
                .spawn();
        } else {
            let _ = Command::new("explorer").arg(target_path).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let p = Path::new(target_path);
        if p.is_file() {
            let _ = Command::new("open").arg("-R").arg(target_path).spawn();
        } else {
            let _ = Command::new("open").arg(target_path).spawn();
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let p = Path::new(target_path);
        let dir_to_open = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        let _ = Command::new("xdg-open").arg(dir_to_open).spawn();
    }
}

fn split_command_args(args_template: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;

    for ch in args_template.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                current.push(ch);
                has_token = true;
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has_token = true;
            }
            None if ch.is_whitespace() => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            None => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(current);
    }
    tokens
}

fn parse_editor_args(args_template: &str, target_path: &str) -> Vec<String> {
    let mut tokens = split_command_args(args_template);
    let mut replaced = false;
    for tok in &mut tokens {
        if tok.contains("{path}") {
            *tok = tok.replace("{path}", target_path);
            replaced = true;
        }
    }
    if !replaced {
        tokens.push(target_path.to_string());
    }
    tokens
}

fn parse_terminal_args(args_template: &str, target_path: &str) -> Vec<String> {
    let mut tokens = split_command_args(args_template);
    for tok in &mut tokens {
        if tok.contains("{path}") {
            *tok = tok.replace("{path}", target_path);
        }
    }
    tokens
}

fn resolve_command_path(command: &str) -> Option<String> {
    let trimmed = command.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).is_file() {
        return Some(trimmed.to_string());
    }

    #[cfg(windows)]
    {
        let mut cmd = Command::new("where.exe");
        cmd.arg(trimmed);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let candidates: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if let Some(exe) = candidates
            .iter()
            .find(|c| c.to_ascii_lowercase().ends_with(".exe"))
        {
            return Some((*exe).to_string());
        }
        if let Some(script) = candidates.iter().find(|c| {
            let low = c.to_ascii_lowercase();
            low.ends_with(".cmd") || low.ends_with(".bat")
        }) {
            return Some((*script).to_string());
        }
        candidates.first().map(|s| (*s).to_string())
    }

    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("which");
        apply_macos_path(&mut cmd);
        if let Ok(out) = cmd.arg(trimmed).output() {
            if out.status.success() {
                if let Some(found) = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                {
                    return Some(found.to_string());
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
                let candidate = Path::new(dir).join(trimmed);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
            if let Ok(home) = std::env::var("HOME") {
                let candidate = Path::new(&home).join(".local").join("bin").join(trimmed);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
            let bundle_cli = match trimmed {
                "code" => {
                    Some("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code")
                }
                "cursor" => Some("/Applications/Cursor.app/Contents/Resources/app/bin/cursor"),
                "subl" => Some("/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl"),
                "zed" => Some("/Applications/Zed.app/Contents/MacOS/cli"),
                _ => None,
            };
            if let Some(path) = bundle_cli {
                if Path::new(path).is_file() {
                    return Some(path.to_string());
                }
            }
        }

        None
    }
}

pub fn check_editor_available(command: &str) -> bool {
    resolve_command_path(command).is_some()
}

pub fn open_in_editor(command: &str, args_template: &str, target_path: &str) -> Result<(), String> {
    let resolved = resolve_command_path(command).ok_or_else(|| {
        if i18n::is_es() {
            format!("No se encontró el editor '{command}' en el sistema.")
        } else {
            format!("Editor '{command}' was not found on the system.")
        }
    })?;
    let args = parse_editor_args(args_template, target_path);

    #[cfg(windows)]
    {
        let low = resolved.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/C").arg(&resolved).args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn().map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo abrir el editor", "Could not open editor")
                )
            })?;
        } else {
            let mut cmd = Command::new(&resolved);
            cmd.args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn().map_err(|e| {
                format!(
                    "{}: {e}",
                    t("No se pudo abrir el editor", "Could not open editor")
                )
            })?;
        }
    }

    #[cfg(not(windows))]
    {
        Command::new(&resolved).args(&args).spawn().map_err(|e| {
            format!(
                "{}: {e}",
                t("No se pudo abrir el editor", "Could not open editor")
            )
        })?;
    }

    Ok(())
}

pub fn select_folder_dialog() -> Option<String> {
    rfd::FileDialog::new()
        .set_title(t(
            "Selecciona un repositorio Git",
            "Select a Git repository",
        ))
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn select_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title(t(
        "Selecciona el ejecutable del editor",
        "Select editor executable",
    ));
    #[cfg(windows)]
    let dialog = dialog.add_filter(t("Ejecutables", "Executables"), &["exe", "cmd", "bat"]);
    dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
}

pub fn select_terminal_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title(t(
        "Selecciona el ejecutable de la terminal",
        "Select terminal executable",
    ));
    #[cfg(windows)]
    let dialog = dialog.add_filter(t("Ejecutables", "Executables"), &["exe", "cmd", "bat"]);
    dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
}

pub fn select_export_shortcuts_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Exportar atajos de Git", "Export Git shortcuts"))
        .set_file_name("git-shortcuts.json")
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .save_file()
}

pub fn select_import_shortcuts_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Importar atajos de Git", "Import Git shortcuts"))
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .pick_file()
}

pub fn select_import_theme_path() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Importar tema JSON", "Import JSON theme"))
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .pick_file()
}

pub fn select_export_theme_path(suggested_file: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(t("Exportar plantilla de tema", "Export theme template"))
        .set_file_name(suggested_file)
        .add_filter(t("Archivo JSON", "JSON file"), &["json"])
        .save_file()
}

#[cfg(windows)]
fn resolve_powershell_path() -> Option<String> {
    resolve_command_path("pwsh.exe").or_else(|| resolve_command_path("powershell.exe"))
}

#[cfg(windows)]
fn resolve_git_bash_path() -> Option<String> {
    if let Some(p) = resolve_command_path("git-bash.exe") {
        return Some(p);
    }
    if let Some(git_exe) = resolve_command_path("git.exe") {
        if let Some(root) = Path::new(&git_exe).parent().and_then(|p| p.parent()) {
            let candidate = root.join("git-bash.exe");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(env_key) {
            let candidate = Path::new(&base).join("Git").join("git-bash.exe");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(local_app) = std::env::var("LocalAppData") {
        let candidate = Path::new(&local_app)
            .join("Programs")
            .join("Git")
            .join("git-bash.exe");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn resolve_macos_app(app_name: &str) -> Option<String> {
    let sys_app = format!("/Applications/{app_name}.app");
    if Path::new(&sys_app).exists() {
        return Some(sys_app);
    }
    if let Ok(home) = std::env::var("HOME") {
        let user_app = Path::new(&home)
            .join("Applications")
            .join(format!("{app_name}.app"));
        if user_app.exists() {
            return Some(user_app.to_string_lossy().into_owned());
        }
    }
    None
}

fn spawn_terminal_command(
    program: &str,
    args: &[String],
    target_path: &str,
    needs_new_console: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let low = program.to_ascii_lowercase();
        let mut cmd = if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut c = Command::new("cmd.exe");
            c.arg("/C").arg(program).args(args);
            c
        } else {
            let mut c = Command::new(program);
            c.args(args);
            c
        };
        cmd.current_dir(target_path);
        if needs_new_console {
            cmd.creation_flags(CREATE_NEW_CONSOLE);
        }
        cmd.spawn().map_err(|e| {
            if i18n::is_es() {
                format!("No se pudo abrir la terminal '{program}': {e}")
            } else {
                format!("Could not open terminal '{program}': {e}")
            }
        })?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = needs_new_console;
        Command::new(program)
            .args(args)
            .current_dir(target_path)
            .spawn()
            .map_err(|e| {
                if i18n::is_es() {
                    format!("No se pudo abrir la terminal '{program}': {e}")
                } else {
                    format!("Could not open terminal '{program}': {e}")
                }
            })?;
        Ok(())
    }
}

pub fn check_terminal_available(
    preset: TerminalPreset,
    custom_command: &str,
) -> Result<String, String> {
    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está oculta.",
            "External terminal is hidden.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            let cmd = custom_command.trim();
            if cmd.is_empty() {
                return Err(t(
                    "Ingresa un comando o ejecutable.",
                    "Enter a command or executable.",
                )
                .to_string());
            }
            resolve_command_path(cmd).ok_or_else(|| {
                if i18n::is_es() {
                    format!("No se encontró '{cmd}' en PATH o disco.")
                } else {
                    format!("'{cmd}' was not found in PATH or on disk.")
                }
            })
        }
        TerminalPreset::Kitty => {
            if let Some(p) = resolve_command_path("kitty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("kitty") {
                return Ok(app);
            }
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        TerminalPreset::Alacritty => {
            if let Some(p) = resolve_command_path("alacritty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("Alacritty") {
                return Ok(app);
            }
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => resolve_command_path("wt.exe")
            .or_else(resolve_powershell_path)
            .or_else(|| resolve_command_path("cmd.exe"))
            .ok_or_else(|| {
                t(
                    "No se encontró ninguna terminal compatible en Windows.",
                    "No compatible terminal was found on Windows.",
                )
                .to_string()
            }),
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => resolve_command_path("wt.exe").ok_or_else(|| {
            t(
                "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                "Windows Terminal ('wt.exe') was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => resolve_powershell_path().ok_or_else(|| {
            t(
                "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => resolve_command_path("cmd.exe").ok_or_else(|| {
            t(
                "No se encontró 'cmd.exe' en el sistema.",
                "'cmd.exe' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => resolve_git_bash_path().ok_or_else(|| {
            t(
                "No se encontró 'git-bash.exe' en el sistema.",
                "'git-bash.exe' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            if resolve_command_path("open").is_some() {
                Ok("Terminal.app".to_string())
            } else {
                Err(t(
                    "No se encontró el comando 'open' en macOS.",
                    "The 'open' command was not found on macOS.",
                )
                .to_string())
            }
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => resolve_macos_app("iTerm").ok_or_else(|| {
            t(
                "No se encontró iTerm2 en /Applications o ~/Applications.",
                "iTerm2 was not found in /Applications or ~/Applications.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() {
                    if let Some(resolved) = resolve_command_path(trimmed) {
                        return Ok(resolved);
                    }
                }
            }
            for candidate in [
                "x-terminal-emulator",
                "gnome-terminal",
                "konsole",
                "xfce4-terminal",
                "kitty",
                "alacritty",
                "wezterm",
                "ghostty",
                "xterm",
            ] {
                if let Some(resolved) = resolve_command_path(candidate) {
                    return Ok(resolved);
                }
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => resolve_command_path("gnome-terminal").ok_or_else(|| {
            t(
                "No se encontró 'gnome-terminal' en el sistema.",
                "'gnome-terminal' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => resolve_command_path("konsole").ok_or_else(|| {
            t(
                "No se encontró 'konsole' en el sistema.",
                "'konsole' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => resolve_command_path("xfce4-terminal").ok_or_else(|| {
            t(
                "No se encontró 'xfce4-terminal' en el sistema.",
                "'xfce4-terminal' was not found on the system.",
            )
            .to_string()
        }),
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}

pub fn open_in_terminal(
    preset: TerminalPreset,
    custom_command: &str,
    custom_args: &str,
    target_path: &str,
) -> Result<(), String> {
    if !Path::new(target_path).is_dir() {
        return Err(if i18n::is_es() {
            format!("La carpeta del proyecto no existe o no es accesible: {target_path}")
        } else {
            format!("The project folder does not exist or is not accessible: {target_path}")
        });
    }

    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está desactivada en Configuración.",
            "External terminal is disabled in Settings.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            let resolved = resolve_command_path(custom_command).ok_or_else(|| {
                if i18n::is_es() {
                    format!("No se encontró la terminal '{custom_command}' en el sistema.")
                } else {
                    format!("Terminal '{custom_command}' was not found on the system.")
                }
            })?;
            let args = parse_terminal_args(custom_args, target_path);
            spawn_terminal_command(&resolved, &args, target_path, true)
        }
        TerminalPreset::Kitty => {
            if let Some(resolved) = resolve_command_path("kitty") {
                let args = vec!["--directory".to_string(), target_path.to_string()];
                return spawn_terminal_command(&resolved, &args, target_path, false);
            }
            #[cfg(target_os = "macos")]
            if resolve_macos_app("kitty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "kitty".to_string(),
                    "--args".to_string(),
                    "--directory".to_string(),
                    target_path.to_string(),
                ];
                return spawn_terminal_command("open", &args, target_path, false);
            }
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        TerminalPreset::Alacritty => {
            if let Some(resolved) = resolve_command_path("alacritty") {
                let args = vec!["--working-directory".to_string(), target_path.to_string()];
                return spawn_terminal_command(&resolved, &args, target_path, false);
            }
            #[cfg(target_os = "macos")]
            if resolve_macos_app("Alacritty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "Alacritty".to_string(),
                    "--args".to_string(),
                    "--working-directory".to_string(),
                    target_path.to_string(),
                ];
                return spawn_terminal_command("open", &args, target_path, false);
            }
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => {
            if let Some(wt) = resolve_command_path("wt.exe") {
                let args = vec!["-d".to_string(), target_path.to_string()];
                return spawn_terminal_command(&wt, &args, target_path, false);
            }
            if let Some(ps) = resolve_powershell_path() {
                return spawn_terminal_command(&ps, &[], target_path, true);
            }
            let cmd = resolve_command_path("cmd.exe").ok_or_else(|| {
                t(
                    "No se encontró ninguna terminal compatible en Windows.",
                    "No compatible terminal was found on Windows.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => {
            let wt = resolve_command_path("wt.exe").ok_or_else(|| {
                t(
                    "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                    "Windows Terminal ('wt.exe') was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec!["-d".to_string(), target_path.to_string()];
            spawn_terminal_command(&wt, &args, target_path, false)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => {
            let ps = resolve_powershell_path().ok_or_else(|| {
                t(
                    "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                    "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&ps, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => {
            let cmd = resolve_command_path("cmd.exe").ok_or_else(|| {
                t(
                    "No se encontró 'cmd.exe' en el sistema.",
                    "'cmd.exe' was not found on the system.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => {
            let bash = resolve_git_bash_path().ok_or_else(|| {
                t(
                    "No se encontró 'git-bash.exe' en el sistema.",
                    "'git-bash.exe' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--cd={target_path}")];
            spawn_terminal_command(&bash, &args, target_path, false)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            let args = vec![
                "-a".to_string(),
                "Terminal".to_string(),
                target_path.to_string(),
            ];
            spawn_terminal_command("open", &args, target_path, false)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => {
            if resolve_macos_app("iTerm").is_none() {
                return Err(t(
                    "No se encontró iTerm2 en /Applications o ~/Applications.",
                    "iTerm2 was not found in /Applications or ~/Applications.",
                )
                .to_string());
            }
            let args = vec![
                "-a".to_string(),
                "iTerm".to_string(),
                target_path.to_string(),
            ];
            spawn_terminal_command("open", &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() {
                    if let Some(resolved) = resolve_command_path(trimmed) {
                        return spawn_terminal_command(&resolved, &[], target_path, false);
                    }
                }
            }
            let candidates: [(&str, Vec<String>); 9] = [
                ("x-terminal-emulator", Vec::new()),
                (
                    "gnome-terminal",
                    vec![format!("--working-directory={target_path}")],
                ),
                (
                    "konsole",
                    vec!["--workdir".to_string(), target_path.to_string()],
                ),
                (
                    "xfce4-terminal",
                    vec![format!("--working-directory={target_path}")],
                ),
                (
                    "kitty",
                    vec!["--directory".to_string(), target_path.to_string()],
                ),
                (
                    "alacritty",
                    vec!["--working-directory".to_string(), target_path.to_string()],
                ),
                (
                    "wezterm",
                    vec![
                        "start".to_string(),
                        "--cwd".to_string(),
                        target_path.to_string(),
                    ],
                ),
                (
                    "ghostty",
                    vec![format!("--working-directory={target_path}")],
                ),
                ("xterm", Vec::new()),
            ];
            for (bin, args) in candidates {
                if let Some(resolved) = resolve_command_path(bin) {
                    return spawn_terminal_command(&resolved, &args, target_path, false);
                }
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => {
            let resolved = resolve_command_path("gnome-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'gnome-terminal' en el sistema.",
                    "'gnome-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => {
            let resolved = resolve_command_path("konsole").ok_or_else(|| {
                t(
                    "No se encontró 'konsole' en el sistema.",
                    "'konsole' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec!["--workdir".to_string(), target_path.to_string()];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => {
            let resolved = resolve_command_path("xfce4-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'xfce4-terminal' en el sistema.",
                    "'xfce4-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalCommandLaunchMode {
    ReadyToConfirm,
    ClipboardFallback,
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn encode_powershell_encoded_command(script: &str) -> String {
    let utf16_le: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    encode_base64(&utf16_le)
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn build_powershell_confirm_script(command_text: &str) -> String {
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar, [N] para cancelar (o escribe otro comando)",
        "Press [Enter] to run, [N] to cancel (or type another command)",
    );
    let canceled = t(
        "Cancelado. Puedes recuperarlo con la flecha arriba o Ctrl+V.",
        "Canceled. You can recall it with the Up arrow or Ctrl+V.",
    );
    format!(
        "$__cmd = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{cmd_b64}'))\n\
         try {{ [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory($__cmd) }} catch {{}}\n\
         Write-Host ''\n\
         Write-Host '{header}' -ForegroundColor Cyan\n\
         Write-Host ('  ' + $__cmd) -ForegroundColor Yellow\n\
         Write-Host ''\n\
         $__ans = Read-Host '{prompt}'\n\
         if ($null -eq $__ans -or $__ans.Trim() -eq '') {{\n\
             Invoke-Expression $__cmd\n\
         }} elseif ($__ans.Trim() -match '^(n|no|c|cancel|cancelar)$') {{\n\
             Write-Host '{canceled}' -ForegroundColor DarkGray\n\
         }} else {{\n\
             Invoke-Expression $__ans\n\
         }}"
    )
}

#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
fn build_bash_confirm_script(command_text: &str) -> String {
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar o [N] para cancelar: ",
        "Press [Enter] to run or [N] to cancel: ",
    );
    let canceled = t("Cancelado.", "Canceled.");
    format!(
        "(\n\
         __cmd=$(printf '%s' '{cmd_b64}' | base64 -d 2>/dev/null || printf '%s' '{cmd_b64}' | base64 -D)\n\
         printf '\\n{header}\\n'\n\
         if [[ \"$__cmd\" != *$'\\n'* ]]; then\n\
             read -r -e -i \"$__cmd\" -p '$ ' __edited\n\
             if [[ -n \"${{__edited//[[:space:]]/}}\" ]]; then\n\
                 eval \"$__edited\"\n\
             fi\n\
         else\n\
             printf '  %s\\n\\n' \"$__cmd\"\n\
             read -r -p '{prompt}' __ans\n\
             __ans_low=$(printf '%s' \"$__ans\" | tr '[:upper:]' '[:lower:]')\n\
             case \"$__ans_low\" in\n\
                 n|no|c|cancel|cancelar) printf '{canceled}\\n' ;;\n\
                 *) eval \"$__cmd\" ;;\n\
             esac\n\
         fi\n\
         );\n\
         exec bash -i"
    )
}

#[cfg(target_os = "macos")]
fn create_macos_confirm_command_file(
    target_path: &str,
    command_text: &str,
) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let script_path = std::env::temp_dir().join(format!(
        "gitviewer_shortcut_{}_{}.command",
        std::process::id(),
        nanos
    ));
    let dir_b64 = encode_base64(target_path.as_bytes());
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar o [N] para cancelar: ",
        "Press [Enter] to run or [N] to cancel: ",
    );
    let canceled = t("Cancelado.", "Canceled.");
    let script = format!(
        "#!/bin/zsh\n\
         rm -f -- \"$0\"\n\
         __dir=$(printf '%s' '{dir_b64}' | base64 -D 2>/dev/null || printf '%s' '{dir_b64}' | base64 -d)\n\
         cd -- \"$__dir\" || exit 1\n\
         (\n\
         __cmd=$(printf '%s' '{cmd_b64}' | base64 -D 2>/dev/null || printf '%s' '{cmd_b64}' | base64 -d)\n\
         printf '\\n{header}\\n'\n\
         if [[ \"$__cmd\" != *$'\\n'* ]]; then\n\
             __edited=\"$__cmd\"\n\
             vared -p '%~ %# ' __edited\n\
             if [[ -n \"${{__edited//[[:space:]]/}}\" ]]; then\n\
                 eval \"$__edited\"\n\
             fi\n\
         else\n\
             printf '  %s\\n\\n' \"$__cmd\"\n\
             printf '{prompt}'\n\
             read -r __ans\n\
             case \"${{__ans:l}}\" in\n\
                 n|no|c|cancel|cancelar) printf '{canceled}\\n' ;;\n\
                 *) eval \"$__cmd\" ;;\n\
             esac\n\
         fi\n\
         )\n\
         exec \"${{SHELL:-/bin/zsh}}\" -i\n"
    );
    fs::write(&script_path, script).map_err(|e| {
        format!(
            "{}: {e}",
            t(
                "No se pudo preparar el script temporal de terminal",
                "Could not prepare temporary terminal script",
            )
        )
    })?;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o700)).map_err(|e| {
        format!(
            "{}: {e}",
            t(
                "No se pudo asignar permisos al script temporal",
                "Could not set permissions on temporary script",
            )
        )
    })?;
    Ok(script_path)
}

pub fn open_in_terminal_with_command(
    preset: TerminalPreset,
    custom_command: &str,
    custom_args: &str,
    target_path: &str,
    command_text: &str,
) -> Result<TerminalCommandLaunchMode, String> {
    if !Path::new(target_path).is_dir() {
        return Err(if i18n::is_es() {
            format!("La carpeta del proyecto no existe o no es accesible: {target_path}")
        } else {
            format!("The project folder does not exist or is not accessible: {target_path}")
        });
    }
    let trimmed_cmd = command_text.trim();
    if trimmed_cmd.is_empty() {
        return Err(t(
            "El comando del atajo está vacío.",
            "The shortcut command is empty.",
        )
        .to_string());
    }

    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está desactivada en Configuración.",
            "External terminal is disabled in Settings.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => {
            let ps_opt = resolve_powershell_path();
            if let (Some(wt), Some(ps)) = (resolve_command_path("wt.exe"), ps_opt.as_ref()) {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-d".to_string(),
                    target_path.to_string(),
                    "--".to_string(),
                    ps.clone(),
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&wt, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if let Some(ps) = ps_opt {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&ps, &args, target_path, true)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => {
            let wt = resolve_command_path("wt.exe").ok_or_else(|| {
                t(
                    "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                    "Windows Terminal ('wt.exe') was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-d".to_string(),
                    target_path.to_string(),
                    "--".to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&wt, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => {
            let ps = resolve_powershell_path().ok_or_else(|| {
                t(
                    "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                    "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
                )
                .to_string()
            })?;
            let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
            let args = vec![
                "-NoLogo".to_string(),
                "-NoExit".to_string(),
                "-EncodedCommand".to_string(),
                encoded,
            ];
            spawn_terminal_command(&ps, &args, target_path, true)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => {
            let bash = resolve_git_bash_path().ok_or_else(|| {
                t(
                    "No se encontró 'git-bash.exe' en el sistema.",
                    "'git-bash.exe' was not found on the system.",
                )
                .to_string()
            })?;
            let script = build_bash_confirm_script(trimmed_cmd);
            let args = vec![format!("--cd={target_path}"), "-c".to_string(), script];
            spawn_terminal_command(&bash, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => {
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Kitty => {
            let kitty = resolve_command_path("kitty").ok_or_else(|| {
                t(
                    "No se encontró 'kitty' en el sistema.",
                    "'kitty' was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "--directory".to_string(),
                    target_path.to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&kitty, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Alacritty => {
            let alacritty = resolve_command_path("alacritty").ok_or_else(|| {
                t(
                    "No se encontró 'alacritty' en el sistema.",
                    "'alacritty' was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&alacritty, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let args = vec![
                "-a".to_string(),
                "Terminal".to_string(),
                script_path.to_string_lossy().into_owned(),
            ];
            spawn_terminal_command("open", &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => {
            if resolve_macos_app("iTerm").is_none() {
                return Err(t(
                    "No se encontró iTerm2 en /Applications o ~/Applications.",
                    "iTerm2 was not found in /Applications or ~/Applications.",
                )
                .to_string());
            }
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let args = vec![
                "-a".to_string(),
                "iTerm".to_string(),
                script_path.to_string_lossy().into_owned(),
            ];
            spawn_terminal_command("open", &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Kitty => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let script_str = script_path.to_string_lossy().into_owned();
            if let Some(resolved) = resolve_command_path("kitty") {
                let args = vec![
                    "--directory".to_string(),
                    target_path.to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command(&resolved, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if resolve_macos_app("kitty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "kitty".to_string(),
                    "--args".to_string(),
                    "--directory".to_string(),
                    target_path.to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command("open", &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            let _ = fs::remove_file(&script_path);
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Alacritty => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let script_str = script_path.to_string_lossy().into_owned();
            if let Some(resolved) = resolve_command_path("alacritty") {
                let args = vec![
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command(&resolved, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if resolve_macos_app("Alacritty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "Alacritty".to_string(),
                    "--args".to_string(),
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command("open", &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            let _ = fs::remove_file(&script_path);
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() && resolve_command_path(trimmed).is_some() {
                    open_in_terminal(preset, custom_command, custom_args, target_path)?;
                    return Ok(TerminalCommandLaunchMode::ClipboardFallback);
                }
            }
            let bash_script = build_bash_confirm_script(trimmed_cmd);
            let candidates: [(&str, Vec<String>); 8] = [
                (
                    "gnome-terminal",
                    vec![
                        format!("--working-directory={target_path}"),
                        "--".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "konsole",
                    vec![
                        "--workdir".to_string(),
                        target_path.to_string(),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "xfce4-terminal",
                    vec![
                        format!("--working-directory={target_path}"),
                        "-x".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "kitty",
                    vec![
                        "--directory".to_string(),
                        target_path.to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "alacritty",
                    vec![
                        "--working-directory".to_string(),
                        target_path.to_string(),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "wezterm",
                    vec![
                        "start".to_string(),
                        "--cwd".to_string(),
                        target_path.to_string(),
                        "--".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "ghostty",
                    vec![
                        format!("--working-directory={target_path}"),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "xterm",
                    vec![
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script,
                    ],
                ),
            ];
            for (bin, args) in candidates {
                if let Some(resolved) = resolve_command_path(bin) {
                    spawn_terminal_command(&resolved, &args, target_path, false)?;
                    return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
                }
            }
            if let Some(resolved) = resolve_command_path("x-terminal-emulator") {
                spawn_terminal_command(&resolved, &[], target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ClipboardFallback);
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => {
            let resolved = resolve_command_path("gnome-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'gnome-terminal' en el sistema.",
                    "'gnome-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                format!("--working-directory={target_path}"),
                "--".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => {
            let resolved = resolve_command_path("konsole").ok_or_else(|| {
                t(
                    "No se encontró 'konsole' en el sistema.",
                    "'konsole' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--workdir".to_string(),
                target_path.to_string(),
                "-e".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => {
            let resolved = resolve_command_path("xfce4-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'xfce4-terminal' en el sistema.",
                    "'xfce4-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                format!("--working-directory={target_path}"),
                "-x".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Kitty => {
            let resolved = resolve_command_path("kitty").ok_or_else(|| {
                t(
                    "No se encontró 'kitty' en el sistema.",
                    "'kitty' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--directory".to_string(),
                target_path.to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Alacritty => {
            let resolved = resolve_command_path("alacritty").ok_or_else(|| {
                t(
                    "No se encontró 'alacritty' en el sistema.",
                    "'alacritty' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--working-directory".to_string(),
                target_path.to_string(),
                "-e".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}

pub fn check_git_installed() -> Result<String, String> {
    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.arg("--version");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(output) if output.status.success() => {
            let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Ok(if ver.is_empty() {
                "git".to_string()
            } else {
                ver
            })
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if stderr.is_empty() {
                if i18n::is_es() {
                    format!(
                        "'git --version' salió con código {:?}.",
                        output.status.code()
                    )
                } else {
                    format!(
                        "'git --version' exited with code {:?}.",
                        output.status.code()
                    )
                }
            } else {
                stderr
            })
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Err(t(
            "No se encontró el comando 'git' en el PATH del sistema.",
            "The 'git' command was not found in the system PATH.",
        )
        .to_string()),
        Err(e) => Err(format!(
            "{}: {e}",
            t("No se pudo ejecutar 'git'", "Could not run 'git'")
        )),
    }
}

fn resolve_git_dir(repo_path: &str) -> Option<std::path::PathBuf> {
    let raw = run_git(repo_path, &["rev-parse", "--git-dir"]).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        Some(p.to_path_buf())
    } else {
        Some(Path::new(repo_path).join(p))
    }
}

fn extract_source_label_from_merge_msg(msg: &str) -> Option<String> {
    let first_line = msg.lines().next()?.trim();
    if let Some(start) = first_line.find('\'') {
        let rest = &first_line[start + 1..];
        if let Some(end) = rest.find('\'') {
            let label = rest[..end].trim();
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
    }
    None
}

fn short_head_hash_from_file(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let first = raw.lines().next()?.trim();
    if first.len() >= 7 {
        Some(first[..7].to_string())
    } else if !first.is_empty() {
        Some(first.to_string())
    } else {
        None
    }
}

pub fn get_repo_merge_state(repo_path: &str, files: &[WorkingFile]) -> RepoMergeState {
    let conflicted_files: Vec<WorkingFile> = files
        .iter()
        .filter(|f| f.is_conflicted())
        .cloned()
        .collect();

    let Some(git_dir) = resolve_git_dir(repo_path) else {
        return RepoMergeState {
            operation: None,
            source_label: None,
            default_merge_msg: None,
            conflicted_files,
        };
    };

    let merge_head = git_dir.join("MERGE_HEAD");
    let rebase_merge = git_dir.join("rebase-merge");
    let rebase_apply = git_dir.join("rebase-apply");
    let cherry_head = git_dir.join("CHERRY_PICK_HEAD");
    let revert_head = git_dir.join("REVERT_HEAD");

    let operation = if merge_head.exists() {
        Some(MergeOperationKind::Merge)
    } else if rebase_merge.exists() || rebase_apply.exists() {
        Some(MergeOperationKind::Rebase)
    } else if cherry_head.exists() {
        Some(MergeOperationKind::CherryPick)
    } else if revert_head.exists() {
        Some(MergeOperationKind::Revert)
    } else {
        None
    };

    let merge_msg_path = git_dir.join("MERGE_MSG");
    let default_merge_msg = fs::read_to_string(&merge_msg_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let source_label = default_merge_msg
        .as_deref()
        .and_then(extract_source_label_from_merge_msg)
        .or_else(|| {
            if operation == Some(MergeOperationKind::Merge) {
                short_head_hash_from_file(&merge_head)
            } else if operation == Some(MergeOperationKind::CherryPick) {
                short_head_hash_from_file(&cherry_head)
            } else if operation == Some(MergeOperationKind::Revert) {
                short_head_hash_from_file(&revert_head)
            } else if operation == Some(MergeOperationKind::Rebase) {
                fs::read_to_string(rebase_merge.join("head-name"))
                    .ok()
                    .map(|s| s.trim().trim_start_matches("refs/heads/").to_string())
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        });

    RepoMergeState {
        operation,
        source_label,
        default_merge_msg,
        conflicted_files,
    }
}

pub fn merge_branch(
    repo_path: &str,
    source_ref: &str,
    no_ff: bool,
) -> Result<MergeOutcome, String> {
    let source = source_ref.trim();
    if source.is_empty() || source.starts_with('-') {
        return Err(t(
            "Nombre de rama origen inválido para merge.",
            "Invalid source branch name for merge.",
        )
        .to_string());
    }

    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.arg("merge");
    if no_ff {
        cmd.arg("--no-ff");
    }
    cmd.arg(source).current_dir(repo_path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().map_err(|e| {
        format!(
            "{}: {e}",
            t("No se pudo ejecutar git merge", "Could not run git merge")
        )
    })?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if output.status.success() {
        let message = if !stdout.is_empty() {
            stdout
        } else if i18n::is_es() {
            format!("Merge de '{source}' completado.")
        } else {
            format!("Merged '{source}' cleanly.")
        };
        return Ok(MergeOutcome::Merged { message });
    }

    let status_out = run_git(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )
    .unwrap_or_default();
    let files = parse_porcelain_z(&status_out);
    let state = get_repo_merge_state(repo_path, &files);

    if state.operation == Some(MergeOperationKind::Merge) || !state.conflicted_files.is_empty() {
        let conflict_count = state.conflicted_files.len();
        let message = if i18n::is_es() {
            format!("Merge de '{source}' con {conflict_count} archivo(s) en conflicto.")
        } else {
            format!("Merge of '{source}' has {conflict_count} conflicted file(s).")
        };
        return Ok(MergeOutcome::Conflicts { message });
    }

    Err(if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!(
            "{} ({:?})",
            t("Error al ejecutar git merge", "git merge failed"),
            output.status.code()
        )
    })
}

pub fn resolve_file_write_and_stage(
    repo_path: &str,
    rel_path: &str,
    content: &str,
    stage_after_write: bool,
) -> Result<(), String> {
    if !crate::merge_parser::is_safe_relative_path(rel_path) {
        return Err(t(
            "Ruta relativa inválida fuera del repositorio.",
            "Invalid relative path outside repository.",
        )
        .to_string());
    }

    let full_path = Path::new(repo_path).join(rel_path);
    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "{}: {e}",
                t(
                    "No se pudo crear el directorio destino",
                    "Could not create target directory"
                )
            )
        })?;
    }

    fs::write(&full_path, content.as_bytes()).map_err(|e| {
        format!(
            "{}: {e}",
            t(
                "No se pudo escribir el archivo resuelto",
                "Could not write resolved file"
            )
        )
    })?;

    if stage_after_write {
        run_git(repo_path, &["add", "--", rel_path])?;
    }
    Ok(())
}

pub fn resolve_delete_modify_conflict(
    repo_path: &str,
    rel_path: &str,
    resolution: DeleteModifyResolution,
) -> Result<(), String> {
    if !crate::merge_parser::is_safe_relative_path(rel_path) {
        return Err(t(
            "Ruta relativa inválida fuera del repositorio.",
            "Invalid relative path outside repository.",
        )
        .to_string());
    }

    match resolution {
        DeleteModifyResolution::KeepOurs => {
            if let Err(err) = run_git(repo_path, &["checkout", "--ours", "--", rel_path]) {
                if !Path::new(repo_path).join(rel_path).exists() {
                    return Err(err);
                }
            }
            run_git(repo_path, &["add", "--", rel_path])?;
        }
        DeleteModifyResolution::KeepTheirs => {
            run_git(repo_path, &["checkout", "--theirs", "--", rel_path])?;
            run_git(repo_path, &["add", "--", rel_path])?;
        }
        DeleteModifyResolution::DeleteFile => {
            run_git(repo_path, &["rm", "-f", "--", rel_path])?;
        }
    }
    Ok(())
}

pub fn continue_merge_operation(
    repo_path: &str,
    op: MergeOperationKind,
    commit_message: Option<&str>,
) -> Result<String, String> {
    match op {
        MergeOperationKind::Merge => {
            if let Some(msg) = commit_message.map(str::trim).filter(|s| !s.is_empty()) {
                run_git(repo_path, &["commit", "-m", msg])?;
            } else {
                run_git(repo_path, &["commit", "--no-edit"])?;
            }
            Ok(t(
                "Merge finalizado y confirmado.",
                "Merge committed and finalized.",
            )
            .to_string())
        }
        MergeOperationKind::Rebase => {
            run_git(
                repo_path,
                &["-c", "core.editor=true", "rebase", "--continue"],
            )?;
            Ok(t("Rebase continuado.", "Rebase continued.").to_string())
        }
        MergeOperationKind::CherryPick => {
            run_git(
                repo_path,
                &["-c", "core.editor=true", "cherry-pick", "--continue"],
            )?;
            Ok(t("Cherry-pick continuado.", "Cherry-pick continued.").to_string())
        }
        MergeOperationKind::Revert => {
            run_git(
                repo_path,
                &["-c", "core.editor=true", "revert", "--continue"],
            )?;
            Ok(t("Revert continuado.", "Revert continued.").to_string())
        }
    }
}

pub fn abort_merge_operation(repo_path: &str, op: MergeOperationKind) -> Result<String, String> {
    match op {
        MergeOperationKind::Merge => {
            run_git(repo_path, &["merge", "--abort"])?;
            Ok(t("Merge abortado.", "Merge aborted.").to_string())
        }
        MergeOperationKind::Rebase => {
            run_git(repo_path, &["rebase", "--abort"])?;
            Ok(t("Rebase abortado.", "Rebase aborted.").to_string())
        }
        MergeOperationKind::CherryPick => {
            run_git(repo_path, &["cherry-pick", "--abort"])?;
            Ok(t("Cherry-pick abortado.", "Cherry-pick aborted.").to_string())
        }
        MergeOperationKind::Revert => {
            run_git(repo_path, &["revert", "--abort"])?;
            Ok(t("Revert abortado.", "Revert aborted.").to_string())
        }
    }
}

pub fn show_missing_git_dialog(details: &str) {
    let description = if i18n::is_es() {
        format!(
            "GitViewerRust requiere tener Git instalado y disponible en el PATH del sistema para poder abrir y gestionar repositorios.\n\n\
            Instálalo desde: https://git-scm.com/downloads\n\
            (Si ya lo instalaste, reinicia tu equipo o sesión para actualizar el PATH).\n\n\
            Detalle: {details}"
        )
    } else {
        format!(
            "GitViewerRust requires Git to be installed and available in your system PATH to open and manage repositories.\n\n\
            Install it from: https://git-scm.com/downloads\n\
            (If you already installed it, restart your computer or session to refresh PATH).\n\n\
            Details: {details}"
        )
    };

    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(t(
            "Git no encontrado — GitViewerRust",
            "Git not found — GitViewerRust",
        ))
        .set_description(description)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_editor_args_with_quotes_and_placeholder() {
        let args = parse_editor_args("--reuse-window \"{path}\"", r"C:\My Projects\repo");
        assert_eq!(args, vec!["--reuse-window", r"C:\My Projects\repo"]);

        let appended = parse_editor_args("-n", r"C:\My Projects\repo");
        assert_eq!(appended, vec!["-n", r"C:\My Projects\repo"]);
    }

    #[test]
    fn parses_terminal_args_without_forcing_path() {
        assert!(parse_terminal_args("", r"C:\My Projects\repo").is_empty());
        assert_eq!(
            parse_terminal_args("-d \"{path}\"", r"C:\My Projects\repo"),
            vec!["-d", r"C:\My Projects\repo"]
        );
        assert_eq!(
            parse_terminal_args("--login", r"C:\My Projects\repo"),
            vec!["--login"]
        );
    }

    #[test]
    fn open_in_terminal_rejects_missing_directory() {
        let missing = std::env::temp_dir().join("git_diff_ui_nonexistent_terminal_dir_999999");
        let _ = fs::remove_dir_all(&missing);
        let res = open_in_terminal(TerminalPreset::Auto, "", "", &missing.to_string_lossy());
        assert!(res.is_err());
    }

    #[test]
    fn parses_porcelain_z_and_detects_diff_needs() {
        let raw = "M  src/a.rs\0 M src/b.rs\0MM src/c.rs\0?? nuevo archivo.txt\0R  new name.rs\0old name.rs\0";
        let files = parse_porcelain_z(raw);
        assert_eq!(files.len(), 5);
        assert!(files[0].is_staged() && !files[0].is_unstaged());
        assert!(!files[1].is_staged() && files[1].is_unstaged());
        assert!(files[2].is_staged() && files[2].is_unstaged());
        assert!(!files[3].is_staged() && files[3].is_unstaged());
        assert_eq!(files[3].path, "nuevo archivo.txt");
        assert_eq!(files[4].path, "new name.rs");
        assert_eq!(files[4].old_path.as_deref(), Some("old name.rs"));

        assert_eq!(detect_diff_needs(&files[..1]), (false, true));
        assert_eq!(detect_diff_needs(&files[1..2]), (true, false));
        assert_eq!(detect_diff_needs(&files[3..4]), (false, false));
        assert_eq!(detect_diff_needs(&files), (true, true));
    }

    #[test]
    fn stage_unstage_and_commit_lifecycle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_test_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("git config user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"])
            .expect("git config user.email");

        let file_a = dir.join("archivo con espacio.txt");
        fs::write(&file_a, "hola\n").expect("write file_a");

        // Stage & unstage on unborn HEAD
        stage_file(&repo, "archivo con espacio.txt").expect("stage on unborn");
        let wd = get_working_diff(&repo, false).expect("diff after stage");
        assert_eq!(wd.files.len(), 1);
        assert!(wd.files[0].is_staged());

        unstage_file(&repo, "archivo con espacio.txt", None).expect("unstage on unborn");
        let wd2 = get_working_diff(&repo, false).expect("diff after unstage");
        assert!(!wd2.files[0].is_staged());

        // Stage and commit
        stage_file(&repo, "archivo con espacio.txt").expect("stage again");
        let summary = commit_staged(&repo, "Initial commit\n\nCon cuerpo").expect("commit");
        assert!(!summary.is_empty());

        let wd3 = get_working_diff(&repo, false).expect("diff after commit");
        assert!(wd3.files.is_empty());

        // Modify, stage, unstage with existing HEAD
        fs::write(&file_a, "hola mundo\n").expect("modify file_a");
        stage_file(&repo, "archivo con espacio.txt").expect("stage modified");
        assert!(get_working_diff(&repo, false).unwrap().files[0].is_staged());

        unstage_file(&repo, "archivo con espacio.txt", None).expect("unstage with HEAD");
        let wd4 = get_working_diff(&repo, false).expect("diff after restore --staged");
        assert!(!wd4.files[0].is_staged());
        assert!(wd4.files[0].is_unstaged());

        let file_b = dir.join("special[1].txt");
        fs::write(&file_b, "otro archivo\n").expect("write file_b");
        stage_files(
            &repo,
            &[
                "archivo con espacio.txt".to_string(),
                "special[1].txt".to_string(),
            ],
        )
        .expect("stage selected files");
        let wd5 = get_working_diff(&repo, false).expect("diff after staging selection");
        assert_eq!(wd5.files.len(), 2);
        assert!(wd5.files.iter().all(WorkingFile::is_staged));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_git_installed_succeeds_in_dev_env() {
        let ver = check_git_installed().expect("git must be installed in dev environment");
        assert!(ver.to_ascii_lowercase().contains("git version"));
    }

    #[test]
    fn parses_commit_log_pagination_and_flags() {
        let raw = concat!(
            "aaaa1111\x1faaaa111\x1fMerge branch 'feat'\x1fBody line\x1fAlice\x1fa@x.com\x1fhace 5 min\x1f2026-12-14 10:00\x1fHEAD -> main, origin/main\x1fbbbb2222 cccc3333\x1e",
            "bbbb2222\x1fbbbb222\x1fSecond commit\x1f\x1fBob\x1fb@x.com\x1fhace 1 hora\x1f2026-12-14 09:00\x1f\x1fcccc3333\x1e"
        );
        let (list, has_more) = parse_commit_log_output(raw, 0, 1);
        assert!(has_more);
        assert_eq!(list.len(), 1);
        assert!(list[0].is_head);
        assert!(list[0].is_merge);
        assert_eq!(list[0].refs, vec!["HEAD -> main", "origin/main"]);

        let (list2, has_more2) = parse_commit_log_output(raw, 0, 5);
        assert!(!has_more2);
        assert_eq!(list2.len(), 2);
        assert!(!list2[1].is_head);
        assert!(!list2[1].is_merge);
    }

    #[test]
    fn log_details_rollback_stash_and_revert_lifecycle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(2);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_rollback_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        let file_a = dir.join("uno.txt");
        fs::write(&file_a, "v1\n").expect("write v1");
        stage_file(&repo, "uno.txt").expect("stage v1");
        commit_staged(&repo, "Commit 1").expect("commit 1");

        let file_b = dir.join("dos.txt");
        fs::write(&file_b, "v2\n").expect("write v2");
        stage_file(&repo, "dos.txt").expect("stage v2");
        commit_staged(&repo, "Commit 2").expect("commit 2");

        // Pagination check
        let (page1, has_more) = get_commit_log(&repo, 0, 1).expect("log page 1");
        assert!(has_more);
        assert_eq!(page1.len(), 1);
        assert_eq!(page1[0].subject, "Commit 2");

        let (page2, has_more2) = get_commit_log(&repo, 1, 1).expect("log page 2");
        assert!(!has_more2);
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].subject, "Commit 1");

        // Commit details
        let details = get_commit_details(&repo, &page1[0].full_hash).expect("details");
        assert_eq!(details.files.len(), 1);
        assert_eq!(details.files[0].path, "dos.txt");
        assert_eq!(details.files[0].additions, Some(1));
        assert!(!details.diff_raw.is_empty());

        // Dirty working tree -> rollback --hard with stash backup
        let local_tmp = dir.join("nota.txt");
        fs::write(&local_tmp, "pendiente\n").expect("write nota");
        let rb_msg = rollback_to_commit(
            &repo,
            &page2[0].full_hash,
            &page2[0].short_hash,
            ResetMode::Hard,
            true,
        )
        .expect("rollback");
        assert!(rb_msg.contains("Stash"));
        assert!(!file_b.exists());
        assert!(!local_tmp.exists());

        let stashes = list_stashes(&repo).expect("list_stashes");
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].files.iter().any(|f| f == "nota.txt"));

        // Apply and drop stash
        apply_stash(&repo, &stashes[0].reference, true).expect("pop stash");
        assert!(local_tmp.exists());
        assert!(list_stashes(&repo).expect("empty stashes").is_empty());

        // Revert Commit 1? Let's make a Commit 3 and revert it cleanly
        fs::write(&file_b, "v3\n").expect("write v3");
        stage_file(&repo, "dos.txt").expect("stage v3");
        commit_staged(&repo, "Commit 3").expect("commit 3");
        let (latest, _) = get_commit_log(&repo, 0, 1).expect("latest");
        revert_commit(
            &repo,
            &latest[0].full_hash,
            &latest[0].short_hash,
            false,
            true,
        )
        .expect("revert");
        assert!(!file_b.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage_all_amend_branches_manual_stash_and_discard_lifecycle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(3);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_extra_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init", "-b", "main"]).expect("git init");
        run_git(&repo, &["config", "core.autocrlf", "false"]).expect("autocrlf");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        let file_a = dir.join("a.txt");
        let file_b = dir.join("b.txt");
        fs::write(&file_a, "hola\n").expect("write a");
        fs::write(&file_b, "mundo\n").expect("write b");

        stage_all(&repo).expect("stage_all");
        commit_staged(&repo, "Primer commit").expect("commit 1");
        assert_eq!(
            get_last_commit_message(&repo).expect("last msg"),
            "Primer commit"
        );

        // Amend message without new staged changes
        commit_staged_with_options(&repo, "Primer commit enmendado", true).expect("amend");
        assert_eq!(
            get_last_commit_message(&repo).expect("amended msg"),
            "Primer commit enmendado"
        );

        // Create and switch branches
        run_git(&repo, &["branch", "feature/test"]).expect("create branch");
        let branches = list_local_branches(&repo);
        assert!(branches.contains(&"main".to_string()));
        assert!(branches.contains(&"feature/test".to_string()));
        switch_branch(&repo, "feature/test", false).expect("switch branch");
        assert_eq!(get_current_branch(&repo), "feature/test");

        // Manual stash
        fs::write(&file_a, "cambio temporal\n").expect("modify a");
        create_manual_stash(&repo, "Mi respaldo", true).expect("manual stash");
        let stashes = list_stashes(&repo).expect("list stashes");
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.contains("Mi respaldo"));
        apply_stash(&repo, &stashes[0].reference, true).expect("pop stash");

        // Discard tracked with stash backup
        let msg = discard_file_changes(&repo, "a.txt", false, true).expect("discard with stash");
        assert!(msg.contains("Stash"));
        assert_eq!(fs::read_to_string(&file_a).unwrap().trim(), "hola");

        // Discard tracked directly
        fs::write(&file_a, "otra vez\n").expect("modify a again");
        discard_file_changes(&repo, "a.txt", false, false).expect("discard direct");
        assert_eq!(fs::read_to_string(&file_a).unwrap().trim(), "hola");

        // Discard untracked directly & reject path traversal
        let untracked = dir.join("temp_untracked.txt");
        fs::write(&untracked, "borrar\n").expect("write untracked");
        discard_file_changes(&repo, "temp_untracked.txt", true, false).expect("discard untracked");
        assert!(!untracked.exists());
        assert!(discard_file_changes(&repo, "../fuera.txt", false, false).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn branch_helpers_and_command_builders() {
        assert_eq!(parse_upstream_track(""), (0, 0, false));
        assert_eq!(parse_upstream_track("[ahead 2]"), (2, 0, false));
        assert_eq!(parse_upstream_track("[behind 5]"), (0, 5, false));
        assert_eq!(parse_upstream_track("[ahead 3, behind 1]"), (3, 1, false));
        assert_eq!(parse_upstream_track("[gone]"), (0, 0, true));

        let remotes = vec!["origin".to_string(), "upstream/fork".to_string()];
        assert_eq!(
            parse_upstream_remote("origin/feature/login", &remotes),
            Some(("origin".to_string(), "feature/login".to_string()))
        );
        assert_eq!(
            parse_upstream_remote("upstream/fork/main", &remotes),
            Some(("upstream/fork".to_string(), "main".to_string()))
        );
        assert_eq!(parse_upstream_remote("invalid", &remotes), None);

        assert_eq!(shell_quote_arg("feature/login"), "feature/login");
        assert_eq!(
            shell_quote_arg("rama con espacios"),
            "\"rama con espacios\""
        );
        assert_eq!(
            build_fetch_prune_command(Some("origin")),
            "git fetch --prune origin"
        );
        assert_eq!(build_fetch_prune_command(None), "git fetch --all --prune");
        assert_eq!(
            build_remote_delete_command("origin", "feat/old"),
            "git push origin --delete feat/old"
        );
        assert_eq!(
            build_remote_rename_command("origin", "old", "new", true),
            "git push -u origin new && git push origin --delete old"
        );
        assert_eq!(
            build_remote_rename_command("origin", "old", "new", false),
            "git push origin refs/remotes/origin/old:refs/heads/new && git push origin --delete old"
        );
        assert!(is_unmerged_delete_error(
            "error: the branch 'feat' is not fully merged."
        ));
        assert!(is_unmerged_delete_error(
            "If you are sure you want to delete it, run 'git branch -D feat'."
        ));
        assert!(!is_unmerged_delete_error("branch 'feat' not found"));
    }

    #[test]
    fn base64_and_terminal_confirm_scripts_are_safe() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"git status"), "Z2l0IHN0YXR1cw==");

        let tricky_cmd = "git log --grep=\"árbol\" --format='%h %s' | head -n 5 && echo $PATH";
        let expected_b64 = encode_base64(tricky_cmd.as_bytes());

        let ps_script = build_powershell_confirm_script(tricky_cmd);
        assert!(ps_script.contains(&expected_b64));
        assert!(!ps_script.contains(tricky_cmd));
        assert!(ps_script.contains("Read-Host"));

        let ps_encoded = encode_powershell_encoded_command(ps_script.as_str());
        assert!(!ps_encoded.is_empty());
        assert!(
            ps_encoded
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
        );

        let bash_script = build_bash_confirm_script(tricky_cmd);
        assert!(bash_script.contains(&expected_b64));
        assert!(!bash_script.contains(tricky_cmd));
        assert!(bash_script.contains("read -r -e -i"));
        assert!(bash_script.contains("exec bash -i"));
    }

    #[test]
    fn detects_conflicted_porcelain_statuses() {
        let mk = |x: char, y: char| WorkingFile {
            status: format!("{x}{y}").trim().to_string(),
            path: "f.txt".to_string(),
            old_path: None,
            index_status: x,
            worktree_status: y,
        };
        assert!(mk('U', 'U').is_conflicted());
        assert!(mk('A', 'A').is_conflicted());
        assert!(mk('D', 'D').is_conflicted());
        assert!(mk('A', 'U').is_conflicted());
        assert!(mk('U', 'A').is_conflicted());
        assert!(mk('D', 'U').is_conflicted());
        assert!(mk('U', 'D').is_conflicted());

        assert!(!mk('M', ' ').is_conflicted());
        assert!(!mk(' ', 'M').is_conflicted());
        assert!(!mk('?', '?').is_conflicted());
        assert!(!mk('A', ' ').is_conflicted());
    }

    #[test]
    fn merge_conflict_resolve_continue_and_abort_lifecycle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(42);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_test_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp repo");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init", "-b", "main"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        let conflict_file = dir.join("shared.txt");
        fs::write(&conflict_file, "base line\n").expect("write base");
        run_git(&repo, &["add", "shared.txt"]).expect("add base");
        run_git(&repo, &["commit", "-m", "initial"]).expect("commit base");

        // Create branch with conflicting change
        run_git(&repo, &["checkout", "-b", "feat/incoming"]).expect("checkout feat");
        fs::write(&conflict_file, "from incoming\n").expect("write incoming");
        run_git(&repo, &["commit", "-am", "incoming change"]).expect("commit incoming");

        // Back to main with conflicting change
        run_git(&repo, &["checkout", "main"]).expect("checkout main");
        fs::write(&conflict_file, "from local\n").expect("write local");
        run_git(&repo, &["commit", "-am", "local change"]).expect("commit local");

        // 1. Merge triggers conflicts -> abort restores clean main
        let outcome = merge_branch(&repo, "feat/incoming", false).expect("merge conflict");
        assert!(matches!(outcome, MergeOutcome::Conflicts { .. }));

        let status_out = run_git(
            &repo,
            &[
                "-c",
                "core.quotepath=false",
                "status",
                "--porcelain",
                "-uall",
                "-z",
            ],
        )
        .expect("status");
        let files = parse_porcelain_z(&status_out);
        let state = get_repo_merge_state(&repo, &files);
        assert_eq!(state.operation, Some(MergeOperationKind::Merge));
        assert_eq!(state.conflicted_files.len(), 1);
        assert_eq!(state.conflicted_files[0].path, "shared.txt");

        abort_merge_operation(&repo, MergeOperationKind::Merge).expect("abort merge");
        let after_abort = get_repo_merge_state(&repo, &[]);
        assert_eq!(after_abort.operation, None);
        assert_eq!(
            fs::read_to_string(&conflict_file).unwrap().trim(),
            "from local"
        );

        // 2. Merge again -> parse markers -> resolve with BothCurrentFirst -> write & stage -> continue
        let outcome2 = merge_branch(&repo, "feat/incoming", false).expect("merge conflict 2");
        assert!(matches!(outcome2, MergeOutcome::Conflicts { .. }));

        let raw_conflict = fs::read_to_string(&conflict_file).expect("read conflicted");
        let mut parsed =
            crate::merge_parser::parse_conflict_text("shared.txt", &raw_conflict, 'U', 'U');
        assert_eq!(parsed.conflict_count(), 1);
        parsed.apply_all(crate::merge_parser::ConflictChoice::BothCurrentFirst);
        let resolved = parsed.render_resolved_text();

        resolve_file_write_and_stage(&repo, "shared.txt", &resolved, true)
            .expect("write and stage");
        continue_merge_operation(&repo, MergeOperationKind::Merge, Some("Resolve conflict"))
            .expect("continue merge");

        let after_finish = get_repo_merge_state(&repo, &[]);
        assert_eq!(after_finish.operation, None);
        assert!(after_finish.conflicted_files.is_empty());
        let final_text = fs::read_to_string(&conflict_file).unwrap();
        assert!(final_text.contains("from local"));
        assert!(final_text.contains("from incoming"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn push_pull_command_builders() {
        assert_eq!(build_pull_command(false, None, None), "git pull");
        assert_eq!(build_pull_command(true, None, None), "git pull --rebase");
        assert_eq!(
            build_pull_command(false, Some("origin"), Some("feat/new")),
            "git pull origin feat/new"
        );
        assert_eq!(
            build_pull_command(true, Some("origin"), Some("my branch")),
            "git pull --rebase origin \"my branch\""
        );
        assert_eq!(build_push_command(None, None), "git push");
        assert_eq!(
            build_push_command(Some("origin"), Some("feat/new")),
            "git push -u origin feat/new"
        );
    }

    #[test]
    fn push_pull_and_pull_conflict_lifecycle_with_local_bare_remote() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(99);
        let root = std::env::temp_dir().join(format!("git_diff_ui_push_pull_test_{nonce}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp root");

        let bare_dir = root.join("remote.git");
        let clone_a_dir = root.join("clone_a");
        let clone_b_dir = root.join("clone_b");
        let root_str = root.to_string_lossy().into_owned();
        let bare_str = bare_dir.to_string_lossy().into_owned();
        let clone_a = clone_a_dir.to_string_lossy().into_owned();
        let clone_b = clone_b_dir.to_string_lossy().into_owned();

        run_git(&root_str, &["init", "--bare", "-b", "main", "remote.git"]).expect("init bare");

        // Setup clone_a without upstream yet
        fs::create_dir_all(&clone_a_dir).expect("mkdir clone_a");
        run_git(&clone_a, &["init", "-b", "main"]).expect("init a");
        run_git(&clone_a, &["config", "user.name", "User A"]).expect("user.name a");
        run_git(&clone_a, &["config", "user.email", "a@example.com"]).expect("email a");
        run_git(&clone_a, &["config", "pull.rebase", "false"]).expect("pull.rebase a");
        run_git(&clone_a, &["remote", "add", "origin", &bare_str]).expect("add remote a");

        fs::write(clone_a_dir.join("notes.txt"), "v1\n").expect("write v1");
        run_git(&clone_a, &["add", "notes.txt"]).expect("add v1");
        run_git(&clone_a, &["commit", "-m", "initial commit"]).expect("commit v1");

        let sync0 = get_branch_sync_status(&clone_a);
        assert_eq!(sync0.branch, "main");
        assert_eq!(sync0.upstream, None);
        assert_eq!(sync0.default_remote.as_deref(), Some("origin"));

        // First push sets upstream
        push_current_branch(&clone_a, Some("origin"), Some("main")).expect("push -u");
        let sync1 = get_branch_sync_status(&clone_a);
        assert_eq!(sync1.upstream.as_deref(), Some("origin/main"));
        assert_eq!(sync1.ahead, 0);
        assert_eq!(sync1.behind, 0);

        // Clone into clone_b, commit & push
        run_git(&root_str, &["clone", "-b", "main", &bare_str, "clone_b"]).expect("clone_b");
        run_git(&clone_b, &["config", "user.name", "User B"]).expect("user.name b");
        run_git(&clone_b, &["config", "user.email", "b@example.com"]).expect("email b");
        fs::write(clone_b_dir.join("notes.txt"), "from clone_b\n").expect("write b");
        run_git(&clone_b, &["commit", "-am", "commit from b"]).expect("commit b");

        let sync_b = get_branch_sync_status(&clone_b);
        assert_eq!(sync_b.ahead, 1);
        push_current_branch(&clone_b, None, None).expect("push b");

        // Conflicting commit in clone_a -> pull triggers Conflicts outcome
        fs::write(clone_a_dir.join("notes.txt"), "from clone_a\n").expect("write a");
        run_git(&clone_a, &["commit", "-am", "commit from a"]).expect("commit a");

        let pull_res = pull_current_branch(&clone_a, false, None, None).expect("pull conflict");
        assert!(matches!(pull_res, PullOutcome::Conflicts { .. }));

        let status_out = run_git(
            &clone_a,
            &[
                "-c",
                "core.quotepath=false",
                "status",
                "--porcelain",
                "-uall",
                "-z",
            ],
        )
        .expect("status a");
        let files = parse_porcelain_z(&status_out);
        let merge_state = get_repo_merge_state(&clone_a, &files);
        assert_eq!(merge_state.operation, Some(MergeOperationKind::Merge));
        assert_eq!(merge_state.conflicted_files.len(), 1);
        assert_eq!(merge_state.conflicted_files[0].path, "notes.txt");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn graph_log_tracks_parents_refs_and_head_across_branches() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(77);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_graph_test_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp repo");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init", "-b", "main"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        fs::write(dir.join("app.txt"), "v1\n").expect("write v1");
        run_git(&repo, &["add", "app.txt"]).expect("add v1");
        run_git(&repo, &["commit", "-m", "initial"]).expect("commit 1");

        // Branch feat/ui and commit
        run_git(&repo, &["checkout", "-b", "feat/ui"]).expect("branch feat/ui");
        fs::write(dir.join("ui.txt"), "ui\n").expect("write ui");
        run_git(&repo, &["add", "ui.txt"]).expect("add ui");
        run_git(&repo, &["commit", "-m", "add ui"]).expect("commit ui");

        // Back to main, merge --no-ff
        run_git(&repo, &["checkout", "main"]).expect("checkout main");
        fs::write(dir.join("app.txt"), "v2\n").expect("write v2");
        run_git(&repo, &["commit", "-am", "main v2"]).expect("commit v2");
        run_git(
            &repo,
            &["merge", "--no-ff", "feat/ui", "-m", "Merge feat/ui"],
        )
        .expect("merge feat/ui");

        // Create another unmerged branch on top so HEAD is not row 0 when querying --all
        run_git(&repo, &["checkout", "-b", "feat/extra"]).expect("branch feat/extra");
        fs::write(dir.join("extra.txt"), "extra\n").expect("write extra");
        run_git(&repo, &["add", "extra.txt"]).expect("add extra");
        run_git(&repo, &["commit", "-m", "extra work"]).expect("commit extra");
        run_git(&repo, &["checkout", "main"]).expect("back to main");

        let (commits, has_more) =
            get_commit_graph_log(&repo, GraphBranchScope::All, 50).expect("graph log");
        assert!(!has_more);
        assert_eq!(commits.len(), 5);

        let merge_c = commits
            .iter()
            .find(|c| c.subject == "Merge feat/ui")
            .expect("merge commit");
        assert!(merge_c.is_merge);
        assert!(merge_c.is_head);
        assert_eq!(merge_c.parents.len(), 2);
        assert!(merge_c.refs.iter().any(|r| r.contains("refs/heads/main")));

        let head_count = commits.iter().filter(|c| c.is_head).count();
        assert_eq!(head_count, 1);

        let extra_c = commits
            .iter()
            .find(|c| c.subject == "extra work")
            .expect("extra commit");
        assert!(!extra_c.is_head);
        assert!(extra_c.refs.iter().any(|r| r == "refs/heads/feat/extra"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cherry_pick_clean_and_conflict_lifecycle() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(123);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_cherry_pick_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp repo");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init", "-b", "main"]).expect("git init");
        run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

        let shared = dir.join("shared.txt");
        fs::write(&shared, "base\n").expect("write base");
        run_git(&repo, &["add", "shared.txt"]).expect("add base");
        run_git(&repo, &["commit", "-m", "initial"]).expect("commit 1");

        // Create branch with clean commit + conflicting commit
        run_git(&repo, &["checkout", "-b", "feat/cp"]).expect("checkout feat/cp");
        let feature_only = dir.join("only_cp.txt");
        fs::write(&feature_only, "clean cp content\n").expect("write only_cp");
        run_git(&repo, &["add", "only_cp.txt"]).expect("add only_cp");
        run_git(&repo, &["commit", "-m", "clean cp commit"]).expect("commit clean cp");
        let clean_hash = run_git(&repo, &["rev-parse", "HEAD"])
            .expect("rev-parse clean")
            .trim()
            .to_string();

        fs::write(&shared, "from feat/cp\n").expect("write conflict cp");
        run_git(&repo, &["commit", "-am", "conflicting cp commit"]).expect("commit conflict cp");
        let conflict_hash = run_git(&repo, &["rev-parse", "HEAD"])
            .expect("rev-parse conflict")
            .trim()
            .to_string();

        // Switch to main and make conflicting edit
        run_git(&repo, &["checkout", "main"]).expect("checkout main");
        fs::write(&shared, "from main\n").expect("write main");
        run_git(&repo, &["commit", "-am", "main change"]).expect("commit main");

        // 1. Clean cherry-pick applies smoothly
        let out_clean = cherry_pick_commit(&repo, &clean_hash, &clean_hash[..7], false, false)
            .expect("clean cherry-pick");
        assert!(matches!(out_clean, CherryPickOutcome::Applied { .. }));
        assert_eq!(
            fs::read_to_string(&feature_only).unwrap().trim(),
            "clean cp content"
        );

        // 2. Conflicting cherry-pick transitions into CherryPick merge state -> abort restores main
        let out_conflict =
            cherry_pick_commit(&repo, &conflict_hash, &conflict_hash[..7], false, false)
                .expect("conflict cherry-pick");
        assert!(matches!(out_conflict, CherryPickOutcome::Conflicts { .. }));

        let status_out = run_git(
            &repo,
            &[
                "-c",
                "core.quotepath=false",
                "status",
                "--porcelain",
                "-uall",
                "-z",
            ],
        )
        .expect("status");
        let files = parse_porcelain_z(&status_out);
        let state = get_repo_merge_state(&repo, &files);
        assert_eq!(state.operation, Some(MergeOperationKind::CherryPick));
        assert_eq!(state.conflicted_files.len(), 1);
        assert_eq!(state.conflicted_files[0].path, "shared.txt");

        abort_merge_operation(&repo, MergeOperationKind::CherryPick).expect("abort cherry-pick");
        assert_eq!(fs::read_to_string(&shared).unwrap().trim(), "from main");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn semver_and_tag_lifecycle_with_remote_push_and_delete() {
        assert!(parse_semver_tag("v1.16.13-release").is_ok());
        assert!(parse_semver_tag("v1.2.3").is_ok());
        assert!(parse_semver_tag("1.2.3-rc.1+2026").is_ok());
        assert!(parse_semver_tag("v01.2.3").is_err());
        assert!(parse_semver_tag("v1.2").is_err());
        assert!(parse_semver_tag("latest").is_err());

        assert_eq!(
            build_push_command_with_options(None, None, true),
            "git push --follow-tags"
        );
        assert_eq!(
            build_push_tag_command("origin", "v1.0.0"),
            "git push origin refs/tags/v1.0.0"
        );
        assert_eq!(
            build_push_all_tags_command("origin"),
            "git push origin --tags"
        );
        assert_eq!(
            build_remote_delete_tag_command("origin", "v1.0.0"),
            "git push origin :refs/tags/v1.0.0"
        );

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(99);
        let root = std::env::temp_dir().join(format!("git_diff_ui_tags_{nonce}"));
        let _ = fs::remove_dir_all(&root);
        let bare = root.join("remote.git");
        let local = root.join("local");
        fs::create_dir_all(&bare).expect("create bare");
        fs::create_dir_all(&local).expect("create local");
        let bare_str = bare.to_string_lossy().into_owned();
        let local_str = local.to_string_lossy().into_owned();

        run_git(&bare_str, &["init", "--bare"]).expect("bare init");
        run_git(&local_str, &["init", "-b", "main"]).expect("local init");
        run_git(&local_str, &["config", "user.name", "Test User"]).expect("user.name");
        run_git(&local_str, &["config", "user.email", "test@example.com"]).expect("user.email");
        fs::write(local.join("README.md"), "hello\n").expect("write readme");
        run_git(&local_str, &["add", "README.md"]).expect("add readme");
        run_git(&local_str, &["commit", "-m", "initial"]).expect("commit");
        run_git(&local_str, &["remote", "add", "origin", &bare_str]).expect("add origin");
        push_current_branch(&local_str, Some("origin"), Some("main")).expect("push main");

        // Invalid tag name rejected
        assert!(validate_tag_name(&local_str, "bad tag", false).is_err());
        assert!(create_tag(&local_str, "not-semver", None, None, true).is_err());

        // Create annotated & lightweight tags
        create_tag(&local_str, "v1.0.0", None, Some("First release"), true).expect("create v1.0.0");
        create_tag(&local_str, "v1.1.0-beta.1", None, None, true).expect("create v1.1.0-beta.1");

        let tags = list_tags(&local_str).expect("list_tags");
        assert_eq!(tags.len(), 2);
        let v1 = tags.iter().find(|t| t.name == "v1.0.0").expect("v1.0.0");
        assert!(v1.is_annotated);
        assert_eq!(v1.annotation, "First release");
        assert_eq!(v1.subject, "initial");

        let (next_patch, next_minor, next_major) = suggest_next_semver_tags(&tags);
        assert_eq!(next_patch, "v1.1.1");
        assert_eq!(next_minor, "v1.2.0");
        assert_eq!(next_major, "v2.0.0");

        // Push single tag & verify on bare remote
        push_tag(&local_str, "origin", "v1.0.0").expect("push v1.0.0");
        let remote_refs = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref");
        assert!(remote_refs.contains("refs/tags/v1.0.0"));
        assert!(!remote_refs.contains("refs/tags/v1.1.0-beta.1"));

        // Push all tags
        push_all_tags(&local_str, "origin").expect("push all tags");
        let remote_refs_2 = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref 2");
        assert!(remote_refs_2.contains("refs/tags/v1.1.0-beta.1"));

        // Delete remote & local tag
        delete_remote_tag(&local_str, "origin", "v1.1.0-beta.1").expect("delete remote tag");
        let remote_refs_3 = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref 3");
        assert!(!remote_refs_3.contains("refs/tags/v1.1.0-beta.1"));
        delete_local_tag(&local_str, "v1.1.0-beta.1").expect("delete local tag");
        assert_eq!(list_tags(&local_str).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_origin_crud_and_protocol_detection() {
        let parsed = parse_remote_v_output(
            "upstream\tgit@github.com:org/repo.git (fetch)\n\
             upstream\tgit@github.com:org/repo.git (push)\n\
             origin\thttps://github.com/user/repo.git (fetch)\n\
             origin\tssh://git@github.com/user/repo.git (push)\n",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "origin");
        assert_eq!(parsed[0].protocol_badge(), "HTTPS");
        assert!(parsed[0].has_custom_push_url());
        assert_eq!(parsed[1].name, "upstream");
        assert_eq!(parsed[1].protocol_badge(), "SSH");
        assert!(!parsed[1].has_custom_push_url());

        assert!(validate_remote_name("origin").is_ok());
        assert!(validate_remote_name("bad name").is_err());
        assert!(validate_remote_name("-origin").is_err());
        assert!(validate_remote_url("https://gitlab.com/a/b.git").is_ok());
        assert!(validate_remote_url("").is_err());

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(77);
        let dir = std::env::temp_dir().join(format!("git_diff_ui_remotes_{nonce}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let repo = dir.to_string_lossy().into_owned();

        run_git(&repo, &["init", "-b", "main"]).expect("git init");
        assert!(list_remotes(&repo).is_empty());

        add_remote(
            &repo,
            "origin",
            "https://github.com/example/app.git",
            Some("git@github.com:example/app.git"),
        )
        .expect("add origin");

        let list1 = list_remotes(&repo);
        assert_eq!(list1.len(), 1);
        assert_eq!(list1[0].name, "origin");
        assert_eq!(list1[0].fetch_url, "https://github.com/example/app.git");
        assert_eq!(list1[0].push_url, "git@github.com:example/app.git");
        assert!(list1[0].has_custom_push_url());

        let sync = get_branch_sync_status(&repo);
        assert_eq!(sync.default_remote.as_deref(), Some("origin"));
        assert_eq!(
            sync.default_remote_url.as_deref(),
            Some("https://github.com/example/app.git")
        );

        // Update URL, clear custom push URL, and rename remote
        update_remote(
            &repo,
            "origin",
            "upstream",
            "git@gitlab.com:example/app.git",
            None,
        )
        .expect("update remote");

        let list2 = list_remotes(&repo);
        assert_eq!(list2.len(), 1);
        assert_eq!(list2[0].name, "upstream");
        assert_eq!(list2[0].fetch_url, "git@gitlab.com:example/app.git");
        assert!(!list2[0].has_custom_push_url());

        remove_remote(&repo, "upstream").expect("remove remote");
        assert!(list_remotes(&repo).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
