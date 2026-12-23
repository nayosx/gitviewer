use crate::git::executor::lock_repo_write;
use crate::git::models::RemoteActionError;
#[cfg(test)]
use crate::git::models::TagInfo;
use crate::git::parsers::{
    build_push_all_tags_command, build_push_tag_command, build_remote_delete_tag_command,
    parse_semver_tag,
};
#[cfg(test)]
use crate::git::runner::run_git_c_locale;
use crate::git::runner::{run_git, run_git_network};
use crate::i18n::{self, t};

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

#[cfg(test)]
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
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
    run_git(repo_path, &["tag", "-d", name])?;
    Ok(if i18n::is_es() {
        format!("Tag local '{name}' eliminado.")
    } else {
        format!("Local tag '{name}' deleted.")
    })
}

pub fn push_tag(
    repo_path: &str,
    remote: &str,
    tag_name: &str,
) -> Result<String, RemoteActionError> {
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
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
    let _guard = lock_repo_write(repo_path);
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
