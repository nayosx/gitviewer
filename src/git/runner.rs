use std::time::Duration;

use crate::git::executor::{GitCommandSpec, GitExecutor, GitOpKind};

pub fn run_git(repo_path: &str, args: &[&str]) -> Result<String, String> {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .args(args.iter().copied());
    GitExecutor
        .run(&spec)
        .map(|out| out.stdout)
        .map_err(|e| e.to_string())
}

pub(super) fn run_git_c_locale(repo_path: &str, args: &[&str]) -> Result<String, String> {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .args(args.iter().copied())
        .c_locale(true);
    GitExecutor
        .run(&spec)
        .map(|out| out.stdout)
        .map_err(|e| e.to_string())
}

/// Runs a network git command non-interactively with `GIT_TERMINAL_PROMPT=0` and a timeout.
/// Returns `Err((message, is_auth_or_timeout))` on failure.
pub(super) fn run_git_network_with_kind(
    repo_path: &str,
    args: &[&str],
    timeout_secs: u64,
    op_kind: GitOpKind,
) -> Result<String, (String, bool)> {
    let spec = GitCommandSpec::new(op_kind)
        .in_repo(repo_path)
        .args(args.iter().copied())
        .c_locale(true)
        .timeout(Duration::from_secs(timeout_secs));
    GitExecutor.run(&spec).map(|out| out.stdout).map_err(|err| {
        let is_auth = err.is_auth_or_timeout();
        (err.to_string(), is_auth)
    })
}

pub(super) fn run_git_network(
    repo_path: &str,
    args: &[&str],
    timeout_secs: u64,
) -> Result<String, (String, bool)> {
    run_git_network_with_kind(repo_path, args, timeout_secs, GitOpKind::NetworkWrite)
}

pub(super) fn run_git_literal_pathspecs(repo_path: &str, args: &[&str]) -> Result<String, String> {
    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(args.iter().copied())
        .literal_pathspecs(true);
    GitExecutor
        .run(&spec)
        .map(|out| out.stdout)
        .map_err(|e| e.to_string())
}

pub(super) fn run_git_literal_pathspecs_c_locale(
    repo_path: &str,
    args: &[&str],
) -> Result<String, String> {
    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(args.iter().copied())
        .literal_pathspecs(true)
        .c_locale(true);
    GitExecutor
        .run(&spec)
        .map(|out| out.stdout)
        .map_err(|e| e.to_string())
}

pub fn check_git_installed() -> Result<String, String> {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .args(["--version"])
        .timeout(Duration::from_secs(5));
    match GitExecutor.run(&spec) {
        Ok(output) => {
            let ver = output.stdout.trim().to_string();
            Ok(if ver.is_empty() {
                "git".to_string()
            } else {
                ver
            })
        }
        Err(err) => Err(err.to_string()),
    }
}
