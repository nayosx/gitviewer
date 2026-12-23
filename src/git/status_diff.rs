use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::git::executor::{CancelToken, GitCommandSpec, GitError, GitExecutor, GitOpKind};
use crate::git::models::{UntrackedFile, WorkingDiff};
use crate::git::parsers::{detect_diff_needs, parse_porcelain_z};
use crate::git::paths::{
    PathSecurityError, canonicalize_repo_root, resolve_existing_repo_file_with_root,
    validate_relative_path,
};
use crate::git::runner::{run_git_c_locale, run_git_literal_pathspecs};
use crate::i18n::t;

const MAX_UNTRACKED_BYTES: u64 = 512 * 1024;
const MAX_AUTO_UNTRACKED_FILES: usize = 60;

pub fn validate_single_repo(dir_str: &str) -> Result<(String, String), String> {
    let norm = crate::persistence::normalize_path(dir_str);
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

fn read_untracked_file(canon_repo: &Path, rel_path: &str) -> Option<UntrackedFile> {
    let full_path = match resolve_existing_repo_file_with_root(canon_repo, rel_path) {
        Ok(p) => p,
        Err(PathSecurityError::NotFound) | Err(PathSecurityError::NotAFile) => return None,
        Err(err) => {
            return Some(UntrackedFile {
                path: rel_path.to_string(),
                content: String::new(),
                too_large: false,
                is_binary: false,
                skipped_limit: false,
                read_error: Some(err.to_string()),
            });
        }
    };
    let meta = match fs::metadata(&full_path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            return Some(UntrackedFile {
                path: rel_path.to_string(),
                content: String::new(),
                too_large: false,
                is_binary: false,
                skipped_limit: false,
                read_error: Some(e.to_string()),
            });
        }
    };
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
            read_error: None,
        });
    }
    let bytes = match fs::read(&full_path) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            return Some(UntrackedFile {
                path: rel_path.to_string(),
                content: String::new(),
                too_large: false,
                is_binary: false,
                skipped_limit: false,
                read_error: Some(e.to_string()),
            });
        }
    };
    if bytes.contains(&0) {
        return Some(UntrackedFile {
            path: rel_path.to_string(),
            content: String::new(),
            too_large: false,
            is_binary: true,
            skipped_limit: false,
            read_error: None,
        });
    }
    Some(UntrackedFile {
        path: rel_path.to_string(),
        content: String::from_utf8_lossy(&bytes).into_owned(),
        too_large: false,
        is_binary: false,
        skipped_limit: false,
        read_error: None,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn get_working_diff(repo_path: &str, ignore_whitespace: bool) -> Result<WorkingDiff, String> {
    get_working_diff_with_cancel(repo_path, ignore_whitespace, None).map_err(|e| e.to_string())
}

pub fn get_working_diff_with_cancel(
    repo_path: &str,
    ignore_whitespace: bool,
    cancel: Option<&CancelToken>,
) -> Result<WorkingDiff, GitError> {
    let status_spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .args([
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ]);
    let status_out = GitExecutor.run_cancellable(&status_spec, cancel)?.stdout;
    let files = parse_porcelain_z(&status_out);
    let (has_unstaged_tracked, has_staged) = detect_diff_needs(&files);

    let (unstaged_diff, staged_diff) = match (has_unstaged_tracked, has_staged) {
        (true, true) => {
            let unstaged_args: &[&str] = if ignore_whitespace {
                &["-c", "core.quotepath=false", "diff", "-w"]
            } else {
                &["-c", "core.quotepath=false", "diff"]
            };
            let cached_args: &[&str] = if ignore_whitespace {
                &["-c", "core.quotepath=false", "diff", "--cached", "-w"]
            } else {
                &["-c", "core.quotepath=false", "diff", "--cached"]
            };
            let (u_res, s_res) = std::thread::scope(|scope| {
                let u_handle = scope.spawn(|| {
                    let spec = GitCommandSpec::new(GitOpKind::Read)
                        .in_repo(repo_path)
                        .args(unstaged_args.iter().copied());
                    GitExecutor.run_cancellable(&spec, cancel)
                });
                let s_spec = GitCommandSpec::new(GitOpKind::Read)
                    .in_repo(repo_path)
                    .args(cached_args.iter().copied());
                let s_res = GitExecutor.run_cancellable(&s_spec, cancel);
                let u_res = u_handle.join().unwrap_or_else(|_| {
                    Err(GitError::Execution {
                        exit_code: None,
                        message: "diff worker thread panicked".to_string(),
                    })
                });
                (u_res, s_res)
            });
            (u_res?.stdout, s_res?.stdout)
        }
        (true, false) => {
            let diff_args: &[&str] = if ignore_whitespace {
                &["-c", "core.quotepath=false", "diff", "-w"]
            } else {
                &["-c", "core.quotepath=false", "diff"]
            };
            let spec = GitCommandSpec::new(GitOpKind::Read)
                .in_repo(repo_path)
                .args(diff_args.iter().copied());
            (
                GitExecutor.run_cancellable(&spec, cancel)?.stdout,
                String::new(),
            )
        }
        (false, true) => {
            let cached_args: &[&str] = if ignore_whitespace {
                &["-c", "core.quotepath=false", "diff", "--cached", "-w"]
            } else {
                &["-c", "core.quotepath=false", "diff", "--cached"]
            };
            let spec = GitCommandSpec::new(GitOpKind::Read)
                .in_repo(repo_path)
                .args(cached_args.iter().copied());
            (
                String::new(),
                GitExecutor.run_cancellable(&spec, cancel)?.stdout,
            )
        }
        (false, false) => (String::new(), String::new()),
    };

    let mut untracked_files = Vec::new();
    let mut untracked_read_count = 0usize;
    let canon_repo = canonicalize_repo_root(repo_path).ok();

    for f in &files {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }
        if f.index_status == '?' && f.worktree_status == '?' {
            if untracked_read_count < MAX_AUTO_UNTRACKED_FILES {
                let Some(ref root) = canon_repo else {
                    untracked_files.push(UntrackedFile {
                        path: f.path.clone(),
                        content: String::new(),
                        too_large: false,
                        is_binary: false,
                        skipped_limit: false,
                        read_error: Some(
                            t(
                                "No se pudo resolver la carpeta del repositorio.",
                                "Failed to resolve repository directory.",
                            )
                            .to_string(),
                        ),
                    });
                    continue;
                };
                if let Some(uf) = read_untracked_file(root, &f.path) {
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
                    read_error: None,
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

/// Fetches the diff for a single file using literal pathspecs so wildcards or magic strings
/// in filenames cannot expand to other paths.
#[cfg_attr(not(test), allow(dead_code))]
pub fn get_file_diff(
    repo_path: &str,
    file_path: &str,
    staged: bool,
    ignore_whitespace: bool,
) -> Result<String, String> {
    validate_relative_path(file_path).map_err(|e| e.to_string())?;
    let mut args = vec!["-c", "core.quotepath=false", "diff"];
    if staged {
        args.push("--cached");
    }
    if ignore_whitespace {
        args.push("-w");
    }
    args.push("--");
    args.push(file_path);
    run_git_literal_pathspecs(repo_path, &args)
}

pub(super) fn has_head_checked(repo_path: &str) -> Result<bool, String> {
    match run_git_c_locale(repo_path, &["rev-parse", "--verify", "HEAD"]) {
        Ok(_) => Ok(true),
        Err(err) => {
            let low = err.to_ascii_lowercase();
            let looks_unborn = low.contains("needed a single revision")
                || low.contains("unknown revision")
                || low.contains("not a valid object name");
            if looks_unborn
                && run_git_c_locale(repo_path, &["rev-parse", "--is-inside-work-tree"]).is_ok()
            {
                Ok(false)
            } else {
                Err(err)
            }
        }
    }
}
