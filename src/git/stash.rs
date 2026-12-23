use crate::git::executor::lock_repo_write;
use crate::git::models::StashEntry;
use crate::git::parsers::parse_porcelain_z;
use crate::git::runner::{run_git, run_git_c_locale};
use crate::i18n::{self, t};

pub fn create_manual_stash(
    repo_path: &str,
    message: &str,
    include_untracked: bool,
) -> Result<String, String> {
    let _guard = lock_repo_write(repo_path);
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
    let out = run_git_c_locale(repo_path, &args)?;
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

pub(super) fn stash_working_tree(repo_path: &str, label: &str) -> Result<bool, String> {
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

    let out = run_git_c_locale(repo_path, &["stash", "push", "-u", "-m", label])?;
    Ok(!out.contains("No local changes to save"))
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

        let files_out = match run_git(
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
        ) {
            Ok(out) => out,
            Err(_) => run_git(
                repo_path,
                &[
                    "-c",
                    "core.quotepath=false",
                    "stash",
                    "show",
                    "--name-only",
                    &reference,
                ],
            )?,
        };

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
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
    run_git(repo_path, &["stash", "drop", stash_ref]).map(|_| ())
}
