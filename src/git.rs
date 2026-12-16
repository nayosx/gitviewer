use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::db::TerminalPreset;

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
            ResetMode::Soft => "Suave (--soft)",
            ResetMode::Mixed => "Pendientes (--mixed)",
            ResetMode::Hard => "Completo (--hard)",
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
    pub is_head: bool,
    pub is_merge: bool,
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

#[derive(Clone, Debug, Default)]
pub struct BranchCatalog {
    pub local: Vec<LocalBranchInfo>,
    pub remote: Vec<RemoteBranchInfo>,
    pub remotes: Vec<String>,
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
fn run_git_network(repo_path: &str, args: &[&str], timeout_secs: u64) -> Result<String, (String, bool)> {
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
                        "Tiempo de espera agotado al conectar con el remoto. Es posible que Git requiera autenticación interactiva.".to_string(),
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
    let mut sorted: Vec<&str> = remotes.iter().map(String::as_str).filter(|r| !r.is_empty()).collect();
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
        format!(
            "git push -u {r} {new_q} && git push {r} --delete {old_q}"
        )
    } else {
        let src_ref = shell_quote_arg(&format!("refs/remotes/{}/{}", remote.trim(), old_branch.trim()));
        let dst_ref = shell_quote_arg(&format!("refs/heads/{}", new_branch.trim()));
        format!("git push {r} {src_ref}:{dst_ref} && git push {r} --delete {old_q}")
    }
}

/// Validates that a single folder is a Git repository and returns `(normalized_path, folder_name)`.
pub fn validate_single_repo(dir_str: &str) -> Result<(String, String), String> {
    let norm = crate::db::normalize_path(dir_str);
    if norm.is_empty() {
        return Err("Ruta vacía.".to_string());
    }
    let dir = Path::new(&norm);
    if !dir.is_dir() {
        return Err("La ruta seleccionada no es una carpeta válida.".to_string());
    }
    if !dir.join(".git").exists() {
        return Err("La carpeta seleccionada no contiene un repositorio Git (.git).".to_string());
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
        &["-c", "core.quotepath=false", "status", "--porcelain", "-uall", "-z"],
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

pub fn validate_branch_name(repo_path: &str, raw_name: &str) -> Result<String, String> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err("El nombre de la rama no puede estar vacío.".to_string());
    }
    if name.starts_with('-') {
        return Err("El nombre de la rama no puede empezar con '-'.".to_string());
    }
    run_git(repo_path, &["check-ref-format", "--branch", name])
        .map_err(|_| format!("Nombre de rama inválido: '{name}'. Evita espacios, '..', '~', '^', ':' o '\\'."))?;
    Ok(name.to_string())
}

pub fn list_branch_catalog(repo_path: &str) -> Result<BranchCatalog, String> {
    let remotes: Vec<String> = run_git(repo_path, &["remote"])
        .ok()
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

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

    Ok(BranchCatalog {
        local,
        remote,
        remotes,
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

pub fn fetch_remote_prune(repo_path: &str, remote: Option<&str>) -> Result<String, RemoteActionError> {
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
    Ok("Referencias remotas actualizadas (fetch --prune).".to_string())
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
        Ok(_) => Ok(format!("Rama '{branch}' eliminada en local y en '{r}/{rb}'.")),
        Err((msg, is_auth)) => Err(RemoteActionError {
            message: format!("La rama local '{branch}' se eliminó, pero falló al eliminar en remoto '{r}/{rb}': {msg}"),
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
    let valid_new = validate_branch_name(repo_path, new_name).map_err(|message| RemoteActionError {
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
            message: format!("Rama local renombrada a '{valid_new}', pero falló al subirla a '{r}': {msg}"),
            fallback_command,
            is_auth_or_timeout: is_auth,
        });
    }
    if let Err((msg, is_auth)) = run_git_network(repo_path, &["push", r, "--delete", rold], 30) {
        return Err(RemoteActionError {
            message: format!("Se subió '{r}/{valid_new}', pero falló al eliminar la antigua '{r}/{rold}': {msg}"),
            fallback_command: build_remote_delete_command(r, rold),
            is_auth_or_timeout: is_auth,
        });
    }
    Ok(format!("Rama renombrada a '{valid_new}' en local y en '{r}'."))
}

pub fn rename_remote_branch_only(
    repo_path: &str,
    remote: &str,
    old_branch: &str,
    new_branch: &str,
) -> Result<String, RemoteActionError> {
    let r = remote.trim();
    let old_b = old_branch.trim();
    let valid_new = validate_branch_name(repo_path, new_branch).map_err(|message| RemoteActionError {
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
            message: format!("Se creó '{r}/{valid_new}', pero falló al eliminar '{r}/{old_b}': {msg}"),
            fallback_command: build_remote_delete_command(r, old_b),
            is_auth_or_timeout: is_auth,
        });
    }
    let _ = run_git_network(repo_path, &["fetch", "--prune", r], 20);
    Ok(format!("Rama remota renombrada: '{r}/{old_b}' → '{r}/{valid_new}'."))
}

pub fn discard_file_changes(
    repo_path: &str,
    file_path: &str,
    is_untracked: bool,
    stash_first: bool,
) -> Result<String, String> {
    let rel = Path::new(file_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
    {
        return Err("Ruta de archivo no permitida.".to_string());
    }

    if stash_first {
        let label = format!("Respaldo antes de descartar {file_path}");
        let out = run_git(repo_path, &["stash", "push", "-u", "-m", &label, "--", file_path])?;
        if out.contains("No local changes to save") {
            return Ok(format!("No había cambios por descartar en {file_path}."));
        }
        return Ok(format!(
            "Cambios de {file_path} guardados en Respaldos (Stash) y limpiados del árbol."
        ));
    }

    if is_untracked {
        let full = Path::new(repo_path).join(rel);
        if full.is_file() {
            fs::remove_file(&full)
                .map_err(|e| format!("No se pudo eliminar '{file_path}': {e}"))?;
        } else if full.exists() {
            return Err(format!("'{file_path}' no es un archivo regular."));
        }
        return Ok(format!("Archivo sin seguimiento eliminado: {file_path}"));
    }

    run_git(repo_path, &["restore", "--worktree", "--", file_path])?;
    Ok(format!("Cambios descartados: {file_path}"))
}

pub fn create_manual_stash(
    repo_path: &str,
    message: &str,
    include_untracked: bool,
) -> Result<String, String> {
    let status_out = run_git(
        repo_path,
        &["-c", "core.quotepath=false", "status", "--porcelain", "-uall", "-z"],
    )?;
    if parse_porcelain_z(&status_out).is_empty() {
        return Err("No hay cambios locales para guardar en Stash.".to_string());
    }

    let trimmed = message.trim();
    let label = if trimmed.is_empty() {
        "Respaldo manual desde GitViewerRust"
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
        return Err("No hay cambios para guardar con las opciones seleccionadas.".to_string());
    }
    Ok(format!("Respaldo guardado en Stash: {label}"))
}

fn parse_commit_log_output(raw: &str, skip: usize, limit: usize) -> (Vec<LogCommit>, bool) {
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
        let is_head =
            (skip == 0 && idx == 0) || refs.iter().any(|r| r == "HEAD" || r.starts_with("HEAD -> "));
        let is_merge = parents_raw.split_whitespace().count() > 1;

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

        let (additions, deletions) = stats_by_path
            .get(&path)
            .copied()
            .unwrap_or((None, None));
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

    let remote_out =
        run_git(repo_path, &["branch", "-r", "--contains", full_hash]).unwrap_or_default();
    let on_remote_branches: Vec<String> = remote_out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("->"))
        .map(str::to_string)
        .collect();

    Ok(CommitDetails {
        files,
        diff_raw,
        on_remote_branches,
    })
}

fn stash_working_tree(repo_path: &str, label: &str) -> Result<bool, String> {
    let status_out = run_git(
        repo_path,
        &["-c", "core.quotepath=false", "status", "--porcelain", "-uall", "-z"],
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
        return Err(format!(
            "No se pudo revertir {short_hash} automáticamente (se abortó para mantener el repo limpio): {err}"
        ));
    }

    if stashed {
        Ok(format!(
            "Commit {short_hash} revertido. Tus cambios previos quedaron guardados en Respaldos (Stash)."
        ))
    } else {
        Ok(format!("Commit {short_hash} revertido con un nuevo commit."))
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
            format!("Respaldo {stash_ref} aplicado y quitado de la lista.")
        } else {
            format!("Respaldo {stash_ref} aplicado.")
        }),
        Err(err) => Err(format!(
            "No se pudo aplicar {stash_ref} (el respaldo sigue guardado en la lista): {err}"
        )),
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
                "code" => Some("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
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

pub fn open_in_editor(
    command: &str,
    args_template: &str,
    target_path: &str,
) -> Result<(), String> {
    let resolved = resolve_command_path(command)
        .ok_or_else(|| format!("No se encontró el editor '{command}' en el sistema."))?;
    let args = parse_editor_args(args_template, target_path);

    #[cfg(windows)]
    {
        let low = resolved.to_ascii_lowercase();
        if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/C").arg(&resolved).args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()
                .map_err(|e| format!("No se pudo abrir el editor: {e}"))?;
        } else {
            let mut cmd = Command::new(&resolved);
            cmd.args(&args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()
                .map_err(|e| format!("No se pudo abrir el editor: {e}"))?;
        }
    }

    #[cfg(not(windows))]
    {
        Command::new(&resolved)
            .args(&args)
            .spawn()
            .map_err(|e| format!("No se pudo abrir el editor: {e}"))?;
    }

    Ok(())
}

pub fn select_folder_dialog() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("Selecciona un repositorio Git")
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn select_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title("Selecciona el ejecutable del editor");
    #[cfg(windows)]
    let dialog = dialog.add_filter("Ejecutables", &["exe", "cmd", "bat"]);
    dialog
        .pick_file()
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn select_terminal_executable_dialog() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_title("Selecciona el ejecutable de la terminal");
    #[cfg(windows)]
    let dialog = dialog.add_filter("Ejecutables", &["exe", "cmd", "bat"]);
    dialog
        .pick_file()
        .map(|p| p.to_string_lossy().into_owned())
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
        cmd.spawn()
            .map_err(|e| format!("No se pudo abrir la terminal '{program}': {e}"))?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = needs_new_console;
        Command::new(program)
            .args(args)
            .current_dir(target_path)
            .spawn()
            .map_err(|e| format!("No se pudo abrir la terminal '{program}': {e}"))?;
        Ok(())
    }
}

pub fn check_terminal_available(
    preset: TerminalPreset,
    custom_command: &str,
) -> Result<String, String> {
    match preset {
        TerminalPreset::None => Err("La terminal externa está oculta.".to_string()),
        TerminalPreset::Custom => {
            let cmd = custom_command.trim();
            if cmd.is_empty() {
                return Err("Ingresa un comando o ejecutable.".to_string());
            }
            resolve_command_path(cmd)
                .ok_or_else(|| format!("No se encontró '{cmd}' en PATH o disco."))
        }
        TerminalPreset::Kitty => {
            if let Some(p) = resolve_command_path("kitty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("kitty") {
                return Ok(app);
            }
            Err("No se encontró 'kitty' en el sistema.".to_string())
        }
        TerminalPreset::Alacritty => {
            if let Some(p) = resolve_command_path("alacritty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("Alacritty") {
                return Ok(app);
            }
            Err("No se encontró 'alacritty' en el sistema.".to_string())
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => resolve_command_path("wt.exe")
            .or_else(resolve_powershell_path)
            .or_else(|| resolve_command_path("cmd.exe"))
            .ok_or_else(|| "No se encontró ninguna terminal compatible en Windows.".to_string()),
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => resolve_command_path("wt.exe")
            .ok_or_else(|| "No se encontró Windows Terminal ('wt.exe') en el sistema.".to_string()),
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => resolve_powershell_path()
            .ok_or_else(|| "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').".to_string()),
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => resolve_command_path("cmd.exe")
            .ok_or_else(|| "No se encontró 'cmd.exe' en el sistema.".to_string()),
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => resolve_git_bash_path()
            .ok_or_else(|| "No se encontró 'git-bash.exe' en el sistema.".to_string()),
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            if resolve_command_path("open").is_some() {
                Ok("Terminal.app".to_string())
            } else {
                Err("No se encontró el comando 'open' en macOS.".to_string())
            }
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => resolve_macos_app("iTerm")
            .ok_or_else(|| "No se encontró iTerm2 en /Applications o ~/Applications.".to_string()),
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
            Err("No se encontró ninguna terminal compatible en el sistema.".to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => resolve_command_path("gnome-terminal")
            .ok_or_else(|| "No se encontró 'gnome-terminal' en el sistema.".to_string()),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => resolve_command_path("konsole")
            .ok_or_else(|| "No se encontró 'konsole' en el sistema.".to_string()),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => resolve_command_path("xfce4-terminal")
            .ok_or_else(|| "No se encontró 'xfce4-terminal' en el sistema.".to_string()),
        _ => Err(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'."
                .to_string(),
        ),
    }
}

pub fn open_in_terminal(
    preset: TerminalPreset,
    custom_command: &str,
    custom_args: &str,
    target_path: &str,
) -> Result<(), String> {
    if !Path::new(target_path).is_dir() {
        return Err(format!(
            "La carpeta del proyecto no existe o no es accesible: {target_path}"
        ));
    }

    match preset {
        TerminalPreset::None => Err("La terminal externa está desactivada en Configuración.".to_string()),
        TerminalPreset::Custom => {
            let resolved = resolve_command_path(custom_command).ok_or_else(|| {
                format!("No se encontró la terminal '{custom_command}' en el sistema.")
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
            Err("No se encontró 'kitty' en el sistema.".to_string())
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
            Err("No se encontró 'alacritty' en el sistema.".to_string())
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
            let cmd = resolve_command_path("cmd.exe")
                .ok_or_else(|| "No se encontró ninguna terminal compatible en Windows.".to_string())?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => {
            let wt = resolve_command_path("wt.exe").ok_or_else(|| {
                "No se encontró Windows Terminal ('wt.exe') en el sistema.".to_string()
            })?;
            let args = vec!["-d".to_string(), target_path.to_string()];
            spawn_terminal_command(&wt, &args, target_path, false)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => {
            let ps = resolve_powershell_path().ok_or_else(|| {
                "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').".to_string()
            })?;
            spawn_terminal_command(&ps, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => {
            let cmd = resolve_command_path("cmd.exe")
                .ok_or_else(|| "No se encontró 'cmd.exe' en el sistema.".to_string())?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => {
            let bash = resolve_git_bash_path()
                .ok_or_else(|| "No se encontró 'git-bash.exe' en el sistema.".to_string())?;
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
                return Err("No se encontró iTerm2 en /Applications o ~/Applications.".to_string());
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
            Err("No se encontró ninguna terminal compatible en el sistema.".to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => {
            let resolved = resolve_command_path("gnome-terminal")
                .ok_or_else(|| "No se encontró 'gnome-terminal' en el sistema.".to_string())?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => {
            let resolved = resolve_command_path("konsole")
                .ok_or_else(|| "No se encontró 'konsole' en el sistema.".to_string())?;
            let args = vec!["--workdir".to_string(), target_path.to_string()];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => {
            let resolved = resolve_command_path("xfce4-terminal")
                .ok_or_else(|| "No se encontró 'xfce4-terminal' en el sistema.".to_string())?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        _ => Err(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'."
                .to_string(),
        ),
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
                format!("'git --version' salió con código {:?}.", output.status.code())
            } else {
                stderr
            })
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Err("No se encontró el comando 'git' en el PATH del sistema.".to_string())
        }
        Err(e) => Err(format!("No se pudo ejecutar 'git': {e}")),
    }
}

pub fn show_missing_git_dialog(details: &str) {
    let description = format!(
        "GitViewerRust requiere tener Git instalado y disponible en el PATH del sistema para poder abrir y gestionar repositorios.\n\n\
        Instálalo desde: https://git-scm.com/downloads\n\
        (Si ya lo instalaste, reinicia tu equipo o sesión para actualizar el PATH).\n\n\
        Detalle: {details}"
    );

    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Git no encontrado — GitViewerRust")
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
        let res = open_in_terminal(
            TerminalPreset::Auto,
            "",
            "",
            &missing.to_string_lossy(),
        );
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
        assert_eq!(shell_quote_arg("rama con espacios"), "\"rama con espacios\"");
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
        assert!(is_unmerged_delete_error("error: the branch 'feat' is not fully merged."));
        assert!(is_unmerged_delete_error("If you are sure you want to delete it, run 'git branch -D feat'."));
        assert!(!is_unmerged_delete_error("branch 'feat' not found"));
    }
}
