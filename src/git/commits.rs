use std::collections::HashMap;

use crate::git::executor::{GitCommandSpec, GitExecutor, GitOpKind, lock_repo_write};
use crate::git::merge::get_repo_merge_state;
use crate::git::models::{
    CherryPickOutcome, CommitDetails, CommitFileChange, GraphBranchScope, LogCommit,
    MergeOperationKind, ResetMode,
};
use crate::git::parsers::{parse_commit_log_output_with_head, parse_porcelain_z};
use crate::git::runner::run_git;
use crate::git::stash::stash_working_tree;
use crate::git::status_diff::has_head_checked;
use crate::i18n::{self, t};

pub fn get_last_commit_message(repo_path: &str) -> Result<String, String> {
    if !has_head_checked(repo_path)? {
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
    let _guard = lock_repo_write(repo_path);
    if amend && !has_head_checked(repo_path)? {
        return Err("No existe un commit previo para enmendar.".to_string());
    }

    let args: &[&str] = if amend {
        &["commit", "--amend", "-F", "-"]
    } else {
        &["commit", "-F", "-"]
    };
    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(args.iter().copied())
        .stdin_bytes(trimmed.as_bytes().to_vec());

    let output = GitExecutor.run(&spec).map_err(|e| e.to_string())?;
    let summary = output
        .stdout
        .trim()
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Commit creado")
        .to_string();
    Ok(summary)
}

/// Resolves HEAD hash in a single Git call.
/// Returns `Ok(None)` for unborn repositories (0 commits), `Err` for corrupt repos.
pub(crate) fn resolve_head_hash_checked(repo_path: &str) -> Result<Option<String>, String> {
    match crate::git::runner::run_git_c_locale(repo_path, &["rev-parse", "--verify", "HEAD"]) {
        Ok(out) => {
            let h = out.trim();
            Ok((!h.is_empty()).then(|| h.to_string()))
        }
        Err(err) => {
            let low = err.to_ascii_lowercase();
            let looks_unborn = low.contains("needed a single revision")
                || low.contains("unknown revision")
                || low.contains("not a valid object name");
            if looks_unborn
                && crate::git::runner::run_git_c_locale(
                    repo_path,
                    &["rev-parse", "--is-inside-work-tree"],
                )
                .is_ok()
            {
                Ok(None)
            } else {
                Err(err)
            }
        }
    }
}

pub fn get_commit_log(
    repo_path: &str,
    skip: usize,
    limit: usize,
) -> Result<(Vec<LogCommit>, bool), String> {
    let Some(head_hash) = resolve_head_hash_checked(repo_path)? else {
        return Ok((Vec::new(), false));
    };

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

    Ok(parse_commit_log_output_with_head(
        &out,
        skip,
        limit,
        Some(&head_hash),
        true,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GraphRefSnapshot {
    pub(crate) head_hash: String,
    pub(crate) fingerprint: u64,
}

pub(crate) struct GraphPageFetch {
    pub(crate) commits: Vec<LogCommit>,
    pub(crate) has_more: bool,
    pub(crate) snapshot: Option<GraphRefSnapshot>,
    pub(crate) invalidated_reset: bool,
}

fn fnv1a_update(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
}

/// Computes a deterministic snapshot of HEAD and scope-relevant refs in a single `show-ref --head`.
/// Returns `Ok(None)` for unborn repos (0 commits) and `Err` for invalid/corrupt repos.
pub(crate) fn compute_graph_refs_snapshot(
    repo_path: &str,
    scope: GraphBranchScope,
) -> Result<Option<GraphRefSnapshot>, String> {
    use crate::git::executor::GitError;

    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .c_locale(true)
        .args(["show-ref", "--head"]);

    let stdout = match GitExecutor.run(&spec) {
        Ok(out) => out.stdout,
        Err(GitError::Execution {
            exit_code: Some(1), ..
        }) => {
            if crate::git::runner::run_git_c_locale(
                repo_path,
                &["rev-parse", "--is-inside-work-tree"],
            )
            .is_ok()
            {
                return Ok(None);
            }
            return Err("No es un repositorio Git válido.".to_string());
        }
        Err(err) => return Err(err.to_string()),
    };

    let mut head_hash: Option<String> = None;
    let mut relevant: Vec<(&str, &str)> = Vec::new();
    for line in stdout.lines() {
        let Some((hash, refname)) = line.split_once(' ') else {
            continue;
        };
        let hash = hash.trim();
        let refname = refname.trim();
        if hash.is_empty() || refname.is_empty() {
            continue;
        }
        if refname == "HEAD" {
            head_hash = Some(hash.to_string());
        }
        let include = match scope {
            GraphBranchScope::CurrentOnly => refname == "HEAD",
            GraphBranchScope::LocalOnly => {
                refname == "HEAD"
                    || refname.starts_with("refs/heads/")
                    || refname.starts_with("refs/tags/")
            }
            GraphBranchScope::All => true,
        };
        if include {
            relevant.push((refname, hash));
        }
    }

    let Some(head_hash) = head_hash else {
        if crate::git::runner::run_git_c_locale(repo_path, &["rev-parse", "--is-inside-work-tree"])
            .is_ok()
        {
            return Ok(None);
        }
        return Err("No se pudo resolver HEAD en el repositorio.".to_string());
    };

    relevant.sort_unstable();
    let mut fingerprint = 0xcbf2_9ce4_8422_2325u64;
    for (refname, hash) in relevant {
        fnv1a_update(&mut fingerprint, refname.as_bytes());
        fnv1a_update(&mut fingerprint, b"\0");
        fnv1a_update(&mut fingerprint, hash.as_bytes());
        fnv1a_update(&mut fingerprint, b"\n");
    }

    Ok(Some(GraphRefSnapshot {
        head_hash,
        fingerprint,
    }))
}

#[cfg(test)]
pub fn get_commit_graph_log(
    repo_path: &str,
    scope: GraphBranchScope,
    limit: usize,
) -> Result<(Vec<LogCommit>, bool), String> {
    let page = get_commit_graph_log_page(repo_path, scope, 0, limit, None)?;
    Ok((page.commits, page.has_more))
}

/// Loads a page of graph commits guarded by a `show-ref --head` snapshot.
/// When `skip > 0` and refs changed since `expected_snapshot`, transparently reloads from
/// `skip = 0` with `limit = skip + limit` and sets `invalidated_reset = true` so callers never
/// append shifted commits (zero duplicates or omissions).
pub(crate) fn get_commit_graph_log_page(
    repo_path: &str,
    scope: GraphBranchScope,
    skip: usize,
    limit: usize,
    expected_snapshot: Option<&GraphRefSnapshot>,
) -> Result<GraphPageFetch, String> {
    let Some(snapshot) = compute_graph_refs_snapshot(repo_path, scope)? else {
        return Ok(GraphPageFetch {
            commits: Vec::new(),
            has_more: false,
            snapshot: None,
            invalidated_reset: skip > 0,
        });
    };

    let invalidated_reset = skip > 0 && expected_snapshot != Some(&snapshot);
    let effective_skip = if invalidated_reset { 0 } else { skip };
    let effective_limit = if invalidated_reset {
        skip.saturating_add(limit).clamp(1, 1000)
    } else {
        limit.clamp(1, 1000)
    };

    let limit_arg = format!("{}", effective_limit + 1);
    let skip_arg = format!("--skip={effective_skip}");
    let mut args: Vec<&str> = vec!["log", "--topo-order", "--decorate=full"];
    match scope {
        GraphBranchScope::All => args.push("--all"),
        GraphBranchScope::LocalOnly => {
            args.push("--branches");
            args.push("--tags");
        }
        GraphBranchScope::CurrentOnly => {}
    }
    if effective_skip > 0 {
        args.push(&skip_arg);
    }
    args.extend([
        "-n",
        &limit_arg,
        "--date=format:%Y-%m-%d %H:%M",
        "--format=%H%x1f%h%x1f%s%x1f%b%x1f%an%x1f%ae%x1f%ar%x1f%ad%x1f%D%x1f%P%x1e",
    ]);

    let out = run_git(repo_path, &args)?;
    let (commits, has_more) = parse_commit_log_output_with_head(
        &out,
        effective_skip,
        effective_limit,
        Some(&snapshot.head_hash),
        false,
    );
    Ok(GraphPageFetch {
        commits,
        has_more,
        snapshot: Some(snapshot),
        invalidated_reset,
    })
}

/// Loads commit metadata (`diff-tree --name-status`, `diff-tree --numstat`, and
/// `branch -r --contains`) in parallel without fetching the full diff body.
pub fn get_commit_metadata(repo_path: &str, full_hash: &str) -> Result<CommitDetails, String> {
    let (ns_res, num_res, rem_res) = std::thread::scope(|scope| {
        let ns_h = scope.spawn(|| {
            run_git(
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
            )
        });
        let num_h = scope.spawn(|| {
            run_git(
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
        });
        let rem_res = try_remote_branches_containing_commit(repo_path, full_hash);
        let ns_res = ns_h
            .join()
            .unwrap_or_else(|_| Err("diff-tree name-status panicked".to_string()));
        let num_res = num_h
            .join()
            .unwrap_or_else(|_| Err("diff-tree numstat panicked".to_string()));
        (ns_res, num_res, rem_res)
    });

    let name_status_out = ns_res?;
    let numstat_out = num_res?;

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

    let (on_remote_branches, remote_check_error) = match rem_res {
        Ok(list) => (list, None),
        Err(e) => (Vec::new(), Some(e)),
    };

    Ok(CommitDetails {
        files,
        diff_raw: String::new(),
        on_remote_branches,
        remote_check_error,
    })
}

/// Fetches the raw unified diff body for a single commit (deferred until preview is expanded).
pub fn get_commit_diff_raw(repo_path: &str, full_hash: &str) -> Result<String, String> {
    run_git(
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
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn get_commit_details(repo_path: &str, full_hash: &str) -> Result<CommitDetails, String> {
    let mut details = get_commit_metadata(repo_path, full_hash)?;
    details.diff_raw = get_commit_diff_raw(repo_path, full_hash)?;
    Ok(details)
}

pub fn try_remote_branches_containing_commit(
    repo_path: &str,
    full_hash: &str,
) -> Result<Vec<String>, String> {
    let remote_out = run_git(repo_path, &["branch", "-r", "--contains", full_hash])?;
    Ok(remote_out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("->"))
        .map(str::to_string)
        .collect())
}

pub fn remote_branches_containing_commit(repo_path: &str, full_hash: &str) -> Vec<String> {
    try_remote_branches_containing_commit(repo_path, full_hash).unwrap_or_default()
}

pub fn rollback_to_commit(
    repo_path: &str,
    target_hash: &str,
    short_hash: &str,
    mode: ResetMode,
    stash_first: bool,
) -> Result<String, String> {
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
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
        return match run_git(repo_path, &["revert", "--abort"]) {
            Ok(_) => Err(if i18n::is_es() {
                format!(
                    "No se pudo revertir {short_hash} automáticamente (se abortó para mantener el repo limpio): {err}"
                )
            } else {
                format!(
                    "Could not revert {short_hash} automatically (aborted to keep the repo clean): {err}"
                )
            }),
            Err(abort_err) => Err(if i18n::is_es() {
                format!(
                    "No se pudo revertir {short_hash} automáticamente y además falló 'git revert --abort' ({abort_err}): {err}"
                )
            } else {
                format!(
                    "Could not revert {short_hash} automatically and 'git revert --abort' also failed ({abort_err}): {err}"
                )
            }),
        };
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
    let _guard = lock_repo_write(repo_path);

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
