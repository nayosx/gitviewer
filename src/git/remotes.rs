use crate::git::executor::lock_repo_write;
use crate::git::models::RemoteEntry;
use crate::git::parsers::parse_remote_v_output;
use crate::git::runner::run_git;
use crate::i18n::{self, t};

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
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);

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
    let _guard = lock_repo_write(repo_path);
    run_git(repo_path, &["remote", "remove", &name])?;
    Ok(if i18n::is_es() {
        format!("Remoto '{name}' eliminado.")
    } else {
        format!("Remote '{name}' removed.")
    })
}
