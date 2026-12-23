use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::git::executor::{GitCommandSpec, GitExecutor, GitOpKind, lock_repo_write};
use crate::git::models::{
    ConflictResolveError, DeleteModifyResolution, MergeOperationKind, MergeOutcome, RepoMergeState,
    WorkingFile,
};
use crate::git::parsers::{extract_source_label_from_merge_msg, parse_porcelain_z};
use crate::git::paths::{
    FileFingerprint, atomic_write_file, fingerprint_bytes, fingerprint_file,
    resolve_existing_repo_file, resolve_repo_path_for_write, validate_relative_path,
};
use crate::git::runner::{run_git, run_git_literal_pathspecs, run_git_literal_pathspecs_c_locale};
use crate::git::staging::stage_file_unlocked;
use crate::i18n::{self, t};

fn resolve_git_dir(repo_path: &str) -> Option<std::path::PathBuf> {
    let dot_git = Path::new(repo_path).join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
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

    let _guard = lock_repo_write(repo_path);
    let mut args = vec!["merge"];
    if no_ff {
        args.push("--no-ff");
    }
    args.push(source);

    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(args);

    match GitExecutor.run(&spec) {
        Ok(output) => {
            let stdout = output.stdout.trim().to_string();
            let message = if !stdout.is_empty() {
                stdout
            } else if i18n::is_es() {
                format!("Merge de '{source}' completado.")
            } else {
                format!("Merged '{source}' cleanly.")
            };
            Ok(MergeOutcome::Merged { message })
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

            if state.operation == Some(MergeOperationKind::Merge)
                || !state.conflicted_files.is_empty()
            {
                let conflict_count = state.conflicted_files.len();
                let message = if i18n::is_es() {
                    format!("Merge de '{source}' con {conflict_count} archivo(s) en conflicto.")
                } else {
                    format!("Merge of '{source}' has {conflict_count} conflicted file(s).")
                };
                return Ok(MergeOutcome::Conflicts { message });
            }

            Err(err.to_string())
        }
    }
}

pub fn resolve_file_write_and_stage_checked(
    repo_path: &str,
    rel_path: &str,
    content: &str,
    stage_after_write: bool,
    expected_fingerprint: Option<&FileFingerprint>,
) -> Result<Option<FileFingerprint>, ConflictResolveError> {
    let _guard = lock_repo_write(repo_path);
    let full_path = resolve_repo_path_for_write(repo_path, rel_path)
        .map_err(|e| ConflictResolveError::InvalidPath(e.to_string()))?;

    if let Some(expected) = expected_fingerprint {
        match fingerprint_file(&full_path) {
            Ok(current) if &current != expected => {
                return Err(ConflictResolveError::ExternalModification {
                    current_fingerprint: current,
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(ConflictResolveError::ExternalModification {
                    current_fingerprint: fingerprint_bytes(&[], 0, None),
                });
            }
            Err(e) => {
                return Err(ConflictResolveError::WriteFailed(format!(
                    "{}: {e}",
                    t(
                        "No se pudo verificar el estado actual del archivo",
                        "Could not verify the current state of the file",
                    )
                )));
            }
        }
    }

    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            ConflictResolveError::WriteFailed(format!(
                "{}: {e}",
                t(
                    "No se pudo crear el directorio destino",
                    "Could not create target directory"
                )
            ))
        })?;
    }

    atomic_write_file(&full_path, content.as_bytes()).map_err(|e| {
        ConflictResolveError::WriteFailed(format!(
            "{}: {e}",
            t(
                "No se pudo escribir el archivo resuelto",
                "Could not write resolved file"
            )
        ))
    })?;

    let new_fingerprint = fingerprint_file(&full_path).ok();

    if stage_after_write {
        stage_file_unlocked(repo_path, rel_path).map_err(|stage_error| {
            ConflictResolveError::StageFailedAfterWrite {
                stage_error,
                new_fingerprint: new_fingerprint.clone(),
            }
        })?;
    }
    Ok(new_fingerprint)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn resolve_file_write_and_stage(
    repo_path: &str,
    rel_path: &str,
    content: &str,
    stage_after_write: bool,
) -> Result<(), String> {
    resolve_file_write_and_stage_checked(repo_path, rel_path, content, stage_after_write, None)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn resolve_delete_modify_conflict(
    repo_path: &str,
    rel_path: &str,
    resolution: DeleteModifyResolution,
) -> Result<(), String> {
    validate_relative_path(rel_path).map_err(|e| e.to_string())?;
    let _guard = lock_repo_write(repo_path);

    match resolution {
        DeleteModifyResolution::KeepOurs => {
            if let Err(err) = run_git_literal_pathspecs_c_locale(
                repo_path,
                &["checkout", "--ours", "--", rel_path],
            ) {
                let low = err.to_ascii_lowercase();
                let missing_our_stage =
                    low.contains("does not have our version") || low.contains("did not match");
                let exists_safely = resolve_existing_repo_file(repo_path, rel_path).is_ok();
                if !(missing_our_stage && exists_safely) {
                    return Err(err);
                }
            }
            stage_file_unlocked(repo_path, rel_path)?;
        }
        DeleteModifyResolution::KeepTheirs => {
            run_git_literal_pathspecs(repo_path, &["checkout", "--theirs", "--", rel_path])?;
            stage_file_unlocked(repo_path, rel_path)?;
        }
        DeleteModifyResolution::DeleteFile => {
            run_git_literal_pathspecs(repo_path, &["rm", "-f", "--", rel_path])?;
        }
    }
    Ok(())
}

pub fn continue_merge_operation(
    repo_path: &str,
    op: MergeOperationKind,
    commit_message: Option<&str>,
) -> Result<String, String> {
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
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
