use std::fs;
use std::io::ErrorKind;

use crate::git::executor::{GitCommandSpec, GitExecutor, GitOpKind, lock_repo_write};
use crate::git::paths::{resolve_repo_path_for_delete, validate_relative_path};
use crate::git::runner::{run_git_literal_pathspecs, run_git_literal_pathspecs_c_locale};
use crate::git::status_diff::has_head_checked;
use crate::i18n;

pub(super) fn stage_file_unlocked(repo_path: &str, file_path: &str) -> Result<(), String> {
    validate_relative_path(file_path).map_err(|e| e.to_string())?;
    run_git_literal_pathspecs(repo_path, &["add", "--", file_path]).map(|_| ())
}

pub fn stage_file(repo_path: &str, file_path: &str) -> Result<(), String> {
    let _guard = lock_repo_write(repo_path);
    stage_file_unlocked(repo_path, file_path)
}

pub fn stage_files(repo_path: &str, file_paths: &[String]) -> Result<(), String> {
    if file_paths.is_empty() {
        return Ok(());
    }
    let mut payload = Vec::new();
    for path in file_paths {
        validate_relative_path(path).map_err(|e| e.to_string())?;
        payload.extend_from_slice(path.as_bytes());
        payload.push(0);
    }

    let _guard = lock_repo_write(repo_path);
    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(["add", "--pathspec-from-file=-", "--pathspec-file-nul"])
        .literal_pathspecs(true)
        .stdin_bytes(payload);
    GitExecutor
        .run(&spec)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn stage_all(repo_path: &str) -> Result<(), String> {
    let _guard = lock_repo_write(repo_path);
    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(["add", "-A"]);
    GitExecutor
        .run(&spec)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn unstage_file(
    repo_path: &str,
    file_path: &str,
    old_path: Option<&str>,
) -> Result<(), String> {
    validate_relative_path(file_path).map_err(|e| e.to_string())?;
    if let Some(old) = old_path {
        if !old.is_empty() {
            validate_relative_path(old).map_err(|e| e.to_string())?;
        }
    }
    let _guard = lock_repo_write(repo_path);
    if has_head_checked(repo_path)? {
        let mut args = vec!["restore", "--staged", "--", file_path];
        if let Some(old) = old_path {
            if !old.is_empty() && old != file_path {
                args.push(old);
            }
        }
        run_git_literal_pathspecs(repo_path, &args).map(|_| ())
    } else {
        run_git_literal_pathspecs(repo_path, &["rm", "--cached", "--", file_path]).map(|_| ())
    }
}

pub fn unstage_all(repo_path: &str) -> Result<(), String> {
    let _guard = lock_repo_write(repo_path);
    if has_head_checked(repo_path)? {
        let spec = GitCommandSpec::new(GitOpKind::Write)
            .in_repo(repo_path)
            .args(["reset"]);
        GitExecutor
            .run(&spec)
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        let spec = GitCommandSpec::new(GitOpKind::Write)
            .in_repo(repo_path)
            .args(["rm", "-r", "--cached", "--", "."]);
        GitExecutor
            .run(&spec)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub fn discard_file_changes(
    repo_path: &str,
    file_path: &str,
    is_untracked: bool,
    stash_first: bool,
) -> Result<String, String> {
    validate_relative_path(file_path).map_err(|e| e.to_string())?;
    let _guard = lock_repo_write(repo_path);

    if stash_first {
        let label = if i18n::is_es() {
            format!("Respaldo antes de descartar {file_path}")
        } else {
            format!("Backup before discarding {file_path}")
        };
        let out = run_git_literal_pathspecs_c_locale(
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
        let full = resolve_repo_path_for_delete(repo_path, file_path).map_err(|e| e.to_string())?;
        match fs::symlink_metadata(&full) {
            Ok(meta) => {
                if meta.file_type().is_file() || meta.file_type().is_symlink() {
                    fs::remove_file(&full).map_err(|e| {
                        if i18n::is_es() {
                            format!("No se pudo eliminar '{file_path}': {e}")
                        } else {
                            format!("Could not delete '{file_path}': {e}")
                        }
                    })?;
                } else {
                    return Err(if i18n::is_es() {
                        format!("'{file_path}' no es un archivo regular.")
                    } else {
                        format!("'{file_path}' is not a regular file.")
                    });
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(if i18n::is_es() {
                    format!("No se pudo acceder a '{file_path}': {e}")
                } else {
                    format!("Could not access '{file_path}': {e}")
                });
            }
        }
        return Ok(if i18n::is_es() {
            format!("Archivo sin seguimiento eliminado: {file_path}")
        } else {
            format!("Untracked file deleted: {file_path}")
        });
    }

    run_git_literal_pathspecs(repo_path, &["restore", "--worktree", "--", file_path])?;
    Ok(if i18n::is_es() {
        format!("Cambios descartados: {file_path}")
    } else {
        format!("Changes discarded: {file_path}")
    })
}
