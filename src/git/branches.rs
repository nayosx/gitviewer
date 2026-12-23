use crate::git::executor::{
    CancelToken, GitCommandSpec, GitError, GitExecutor, GitOpKind, lock_repo_write,
};
use crate::git::merge::get_repo_merge_state;
use crate::git::models::{
    BranchCatalog, BranchSyncStatus, LocalBranchInfo, PullOutcome, RemoteActionError,
    RemoteBranchInfo,
};
use crate::git::parsers::{
    build_fetch_prune_command, build_pull_command, build_push_command_with_options,
    build_remote_delete_command, build_remote_rename_command, parse_porcelain_z,
    parse_remote_v_output, parse_upstream_remote, parse_upstream_track,
};
use crate::git::remotes::list_remotes;
use crate::git::runner::{run_git, run_git_c_locale, run_git_network, run_git_network_with_kind};
use crate::git::stash::stash_working_tree;
use crate::i18n::{self, t};

pub fn get_current_branch(repo_path: &str) -> String {
    run_git(repo_path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string())
}

#[cfg_attr(not(test), allow(dead_code))]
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
    let _guard = lock_repo_write(repo_path);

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
    run_git(repo_path, &["check-ref-format", "--branch", name]).map_err(|_| {
        format!("Nombre de rama inválido: '{name}'. Evita espacios, '..', '~', '^', ':' o '\\'.")
    })?;
    Ok(name.to_string())
}

pub fn list_branch_catalog(repo_path: &str) -> Result<BranchCatalog, String> {
    let (refs_res, remotes_res) = std::thread::scope(|scope| {
        let remotes_h = scope.spawn(|| list_remotes(repo_path));
        let refs_res = run_git_c_locale(
            repo_path,
            &[
                "for-each-ref",
                "--sort=-creatordate",
                "--format=%(refname)%1f%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track)%1f%(symref)%1f%(objecttype)%1f%(*objectname:short)%1f%(objectname:short)%1f%(*objectname)%1f%(objectname)%1f%(committerdate:relative)%1f%(creatordate:relative)%1f%(*contents:subject)%1f%(contents:subject)%1e",
                "refs/heads/",
                "refs/remotes/",
                "refs/tags/",
            ],
        );
        let remote_entries = remotes_h.join().unwrap_or_default();
        (refs_res, remote_entries)
    });

    let all_raw = refs_res?;
    let remote_entries = remotes_res;
    let remotes: Vec<String> = remote_entries.iter().map(|r| r.name.clone()).collect();

    let mut local = Vec::new();
    let mut remote = Vec::new();
    let mut tags = Vec::new();

    for rec in all_raw.split('\x1e') {
        let line = rec.trim_matches(|c| c == '\r' || c == '\n');
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(15, '\x1f');
        let refname = parts.next().unwrap_or("").trim();
        let head = parts.next().unwrap_or("").trim();
        let short_name = parts.next().unwrap_or("").trim();
        let upstream_raw = parts.next().unwrap_or("").trim();
        let track_raw = parts.next().unwrap_or("").trim();
        let symref = parts.next().unwrap_or("").trim();
        let object_type = parts.next().unwrap_or("").trim();
        let deref_short = parts.next().unwrap_or("").trim();
        let obj_short = parts.next().unwrap_or("").trim();
        let deref_full = parts.next().unwrap_or("").trim();
        let obj_full = parts.next().unwrap_or("").trim();
        let committer_rel = parts.next().unwrap_or("").trim();
        let creator_rel = parts.next().unwrap_or("").trim();
        let deref_subject = parts.next().unwrap_or("").trim();
        let obj_subject = parts.next().unwrap_or("").trim();

        if refname.starts_with("refs/heads/") {
            if short_name.is_empty() {
                continue;
            }
            let (ahead, behind, upstream_gone) = parse_upstream_track(track_raw);
            local.push(LocalBranchInfo {
                name: short_name.to_string(),
                is_current: head == "*",
                upstream: (!upstream_raw.is_empty()).then(|| upstream_raw.to_string()),
                ahead,
                behind,
                upstream_gone,
                short_hash: obj_short.to_string(),
                subject: obj_subject.to_string(),
                date_relative: committer_rel.to_string(),
            });
        } else if refname.starts_with("refs/remotes/") {
            if !symref.is_empty() || short_name.is_empty() || short_name.ends_with("/HEAD") {
                continue;
            }
            let Some((remote_name, branch_name)) = parse_upstream_remote(short_name, &remotes)
            else {
                continue;
            };
            remote.push(RemoteBranchInfo {
                full_name: short_name.to_string(),
                remote: remote_name,
                branch: branch_name,
                short_hash: obj_short.to_string(),
                subject: obj_subject.to_string(),
                date_relative: committer_rel.to_string(),
            });
        } else if refname.starts_with("refs/tags/") {
            if short_name.is_empty() {
                continue;
            }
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
            tags.push(crate::git::models::TagInfo {
                name: short_name.to_string(),
                short_hash,
                full_hash,
                subject,
                date_relative: creator_rel.to_string(),
                is_annotated,
                annotation,
            });
        }
    }

    local.sort_by_key(|b| !b.is_current);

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
    let _guard = lock_repo_write(repo_path);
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

fn rename_local_branch_unlocked(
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

pub fn rename_local_branch(
    repo_path: &str,
    old_name: &str,
    new_name: &str,
) -> Result<String, String> {
    let _guard = lock_repo_write(repo_path);
    rename_local_branch_unlocked(repo_path, old_name, new_name)
}

fn delete_local_branch_unlocked(
    repo_path: &str,
    branch: &str,
    force: bool,
) -> Result<String, String> {
    let target = branch.trim();
    if target.is_empty() {
        return Err("Nombre de rama vacío.".to_string());
    }
    if get_current_branch(repo_path) == target {
        return Err("No puedes eliminar la rama activa. Cambia primero a otra rama.".to_string());
    }
    let flag = if force { "-D" } else { "-d" };
    run_git_c_locale(repo_path, &["branch", flag, target])?;
    Ok(format!("Rama local '{target}' eliminada."))
}

pub fn delete_local_branch(repo_path: &str, branch: &str, force: bool) -> Result<String, String> {
    let _guard = lock_repo_write(repo_path);
    delete_local_branch_unlocked(repo_path, branch, force)
}

pub fn fetch_remote_prune(
    repo_path: &str,
    remote: Option<&str>,
) -> Result<String, RemoteActionError> {
    let _guard = lock_repo_write(repo_path);
    let clean_remote = remote.map(str::trim).filter(|s| !s.is_empty());
    let fallback_command = build_fetch_prune_command(clean_remote);
    let args: Vec<&str> = match clean_remote {
        Some(r) => vec!["fetch", "--prune", r],
        None => vec!["fetch", "--all", "--prune"],
    };
    run_git_network_with_kind(repo_path, &args, 30, GitOpKind::NetworkRead).map_err(
        |(message, is_auth_or_timeout)| RemoteActionError {
            message,
            fallback_command,
            is_auth_or_timeout,
        },
    )?;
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

/// Loads local branch names and remote entries in parallel for fast repo open
/// (when `status --porcelain=v2 --branch` already provided current branch & ahead/behind).
pub fn load_repo_branches_and_remotes_fast(
    repo_path: &str,
    cancel: Option<&CancelToken>,
) -> Result<(Vec<String>, Vec<crate::git::models::RemoteEntry>), GitError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(GitError::Cancelled);
    }

    let (refs_res, remotes_res) = std::thread::scope(|scope| {
        let remotes_handle = scope.spawn(|| {
            let spec = GitCommandSpec::new(GitOpKind::Read)
                .in_repo(repo_path)
                .args(["remote", "-v"]);
            GitExecutor.run_cancellable(&spec, cancel)
        });
        let refs_spec = GitCommandSpec::new(GitOpKind::Read)
            .in_repo(repo_path)
            .args([
                "for-each-ref",
                "--sort=-committerdate",
                "--format=%(refname:short)",
                "refs/heads/",
            ]);
        let refs_res = GitExecutor.run_cancellable(&refs_spec, cancel);
        let remotes_res = remotes_handle.join().unwrap_or_else(|_| {
            Err(GitError::Execution {
                exit_code: None,
                message: "remote worker thread panicked".to_string(),
            })
        });
        (refs_res, remotes_res)
    });

    if matches!(refs_res, Err(GitError::Cancelled))
        || matches!(remotes_res, Err(GitError::Cancelled))
        || cancel.is_some_and(CancelToken::is_cancelled)
    {
        return Err(GitError::Cancelled);
    }

    let local_branches = refs_res
        .ok()
        .map(|out| {
            out.stdout
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let remote_entries = remotes_res
        .ok()
        .map(|out| parse_remote_v_output(&out.stdout))
        .unwrap_or_default();

    Ok((local_branches, remote_entries))
}

/// Loads active branch, local branches, and remote sync metadata using two parallel,
/// cancellable read-only Git commands (`for-each-ref` + `remote -v`).
#[cfg(test)]
pub fn load_repo_branch_summary(
    repo_path: &str,
    cancel: Option<&CancelToken>,
) -> Result<(String, Vec<String>, BranchSyncStatus), GitError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(GitError::Cancelled);
    }

    let (refs_res, remotes_res) = std::thread::scope(|scope| {
        let remotes_handle = scope.spawn(|| {
            let spec = GitCommandSpec::new(GitOpKind::Read)
                .in_repo(repo_path)
                .args(["remote", "-v"]);
            GitExecutor.run_cancellable(&spec, cancel)
        });
        let refs_spec = GitCommandSpec::new(GitOpKind::Read)
            .in_repo(repo_path)
            .c_locale(true)
            .args([
                "for-each-ref",
                "--sort=-committerdate",
                "--format=%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track)",
                "refs/heads/",
            ]);
        let refs_res = GitExecutor.run_cancellable(&refs_spec, cancel);
        let remotes_res = remotes_handle.join().unwrap_or_else(|_| {
            Err(GitError::Execution {
                exit_code: None,
                message: "remote worker thread panicked".to_string(),
            })
        });
        (refs_res, remotes_res)
    });

    if matches!(refs_res, Err(GitError::Cancelled))
        || matches!(remotes_res, Err(GitError::Cancelled))
        || cancel.is_some_and(CancelToken::is_cancelled)
    {
        return Err(GitError::Cancelled);
    }

    let mut local_branches = Vec::new();
    let mut current_branch: Option<String> = None;
    let mut upstream: Option<String> = None;
    let mut ahead = 0usize;
    let mut behind = 0usize;

    if let Ok(out) = refs_res {
        for line in out.stdout.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let mut parts = line.splitn(4, '\x1f');
            let head = parts.next().unwrap_or("").trim();
            let name = parts.next().unwrap_or("").trim().to_string();
            if name.is_empty() {
                continue;
            }
            let upstream_raw = parts.next().unwrap_or("").trim();
            let track_raw = parts.next().unwrap_or("").trim();
            if head == "*" {
                current_branch = Some(name.clone());
                if !upstream_raw.is_empty() {
                    upstream = Some(upstream_raw.to_string());
                    let (a, b, _) = parse_upstream_track(track_raw);
                    ahead = a;
                    behind = b;
                }
            }
            local_branches.push(name);
        }
    }

    let (display_branch, sync_branch) = if let Some(b) = current_branch {
        (b.clone(), b)
    } else {
        // Detached HEAD or unborn repository (0 commits): resolve symbolic-ref once.
        let sym_spec = GitCommandSpec::new(GitOpKind::Read)
            .in_repo(repo_path)
            .args(["symbolic-ref", "--short", "HEAD"]);
        match GitExecutor.run_cancellable(&sym_spec, cancel) {
            Ok(out) => {
                let name = out.stdout.trim().to_string();
                if name.is_empty() {
                    ("HEAD".to_string(), String::new())
                } else {
                    (name.clone(), name)
                }
            }
            Err(GitError::Cancelled) => return Err(GitError::Cancelled),
            Err(_) => ("HEAD".to_string(), String::new()),
        }
    };

    let remote_entries = remotes_res
        .ok()
        .map(|out| parse_remote_v_output(&out.stdout))
        .unwrap_or_default();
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

    Ok((
        display_branch,
        local_branches,
        BranchSyncStatus {
            branch: sync_branch,
            upstream,
            default_remote,
            default_remote_url,
            ahead,
            behind,
        },
    ))
}

#[cfg_attr(not(test), allow(dead_code))]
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
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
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

pub fn delete_remote_branch(
    repo_path: &str,
    remote: &str,
    branch: &str,
) -> Result<String, RemoteActionError> {
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
    delete_local_branch_unlocked(repo_path, branch, force).map_err(|message| {
        RemoteActionError {
            message,
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        }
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
    let _guard = lock_repo_write(repo_path);
    let valid_new =
        validate_branch_name(repo_path, new_name).map_err(|message| RemoteActionError {
            message,
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        })?;
    rename_local_branch_unlocked(repo_path, old_name, &valid_new).map_err(|message| {
        RemoteActionError {
            message,
            fallback_command: String::new(),
            is_auth_or_timeout: false,
        }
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
    let _guard = lock_repo_write(repo_path);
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
