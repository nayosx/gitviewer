use std::collections::HashMap;

use crate::git::models::{
    BranchHeadState, DiffFileStat, GitMetaField, LogCommit, RemoteEntry, SemVerTag, TagInfo,
    WorkingFile, WorkingFileGitMeta,
};
use crate::i18n::t;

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
    let mut sorted: Vec<&str> = remotes
        .iter()
        .map(String::as_str)
        .filter(|r| !r.is_empty())
        .collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.len()));
    for r in sorted {
        if let Some(rest) = trimmed.strip_prefix(r).and_then(|s| s.strip_prefix('/'))
            && !rest.is_empty()
        {
            return Some((r.to_string(), rest.to_string()));
        }
    }
    trimmed
        .split_once('/')
        .filter(|(r, b)| !r.is_empty() && !b.is_empty())
        .map(|(r, b)| (r.to_string(), b.to_string()))
}

pub(super) fn parse_upstream_track(track: &str) -> (usize, usize, bool) {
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
        } else if let Some(rest) = p.strip_prefix("ahead ")
            && let Ok(n) = rest.trim().parse::<usize>()
        {
            ahead = n;
        } else if let Some(rest) = p.strip_prefix("behind ")
            && let Ok(n) = rest.trim().parse::<usize>()
        {
            behind = n;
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

pub fn build_pull_command(rebase: bool, remote: Option<&str>, branch: Option<&str>) -> String {
    let mut cmd = if rebase {
        "git pull --rebase".to_string()
    } else {
        "git pull".to_string()
    };
    if let (Some(r), Some(b)) = (
        remote.map(str::trim).filter(|s| !s.is_empty()),
        branch.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        cmd.push(' ');
        cmd.push_str(&shell_quote_arg(r));
        cmd.push(' ');
        cmd.push_str(&shell_quote_arg(b));
    }
    cmd
}

#[cfg(test)]
pub fn build_push_command(set_upstream_remote: Option<&str>, branch: Option<&str>) -> String {
    build_push_command_with_options(set_upstream_remote, branch, false)
}

pub fn build_push_command_with_options(
    set_upstream_remote: Option<&str>,
    branch: Option<&str>,
    follow_tags: bool,
) -> String {
    let tag_flag = if follow_tags { " --follow-tags" } else { "" };
    if let (Some(r), Some(b)) = (
        set_upstream_remote.map(str::trim).filter(|s| !s.is_empty()),
        branch.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        format!(
            "git push{tag_flag} -u {} {}",
            shell_quote_arg(r),
            shell_quote_arg(b)
        )
    } else {
        format!("git push{tag_flag}")
    }
}

pub fn build_push_tag_command(remote: &str, tag_name: &str) -> String {
    let ref_spec = format!("refs/tags/{}", tag_name.trim());
    format!(
        "git push {} {}",
        shell_quote_arg(remote.trim()),
        shell_quote_arg(&ref_spec)
    )
}

pub fn build_push_all_tags_command(remote: &str) -> String {
    format!("git push {} --tags", shell_quote_arg(remote.trim()))
}

pub fn build_remote_delete_tag_command(remote: &str, tag_name: &str) -> String {
    let ref_spec = format!(":refs/tags/{}", tag_name.trim());
    format!(
        "git push {} {}",
        shell_quote_arg(remote.trim()),
        shell_quote_arg(&ref_spec)
    )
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
        format!("git push -u {r} {new_q} && git push {r} --delete {old_q}")
    } else {
        let src_ref = shell_quote_arg(&format!(
            "refs/remotes/{}/{}",
            remote.trim(),
            old_branch.trim()
        ));
        let dst_ref = shell_quote_arg(&format!("refs/heads/{}", new_branch.trim()));
        format!("git push {r} {src_ref}:{dst_ref} && git push {r} --delete {old_q}")
    }
}

pub(super) fn parse_porcelain_z(raw: &str) -> Vec<WorkingFile> {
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
            git_meta: WorkingFileGitMeta::default(),
        });
    }

    files
}

pub(super) struct PorcelainV2Summary {
    pub(super) branch: String,
    pub(super) head_oid: Option<String>,
    pub(super) branch_state: BranchHeadState,
    pub(super) upstream: Option<String>,
    pub(super) ahead: usize,
    pub(super) behind: usize,
    pub(super) files: Vec<WorkingFile>,
}

fn is_valid_hex_oid(raw: &str) -> bool {
    (raw.len() == 40 || raw.len() == 64) && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_porcelain_mode(raw: &str) -> GitMetaField<u32> {
    if raw == "000000" {
        GitMetaField::Absent
    } else if raw.len() == 6 && raw.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        u32::from_str_radix(raw, 8).map_or(GitMetaField::Unknown, GitMetaField::Present)
    } else {
        GitMetaField::Unknown
    }
}

fn parse_porcelain_oid(raw: &str) -> GitMetaField<String> {
    if !is_valid_hex_oid(raw) {
        GitMetaField::Unknown
    } else if raw.bytes().all(|b| b == b'0') {
        GitMetaField::Absent
    } else {
        GitMetaField::Present(raw.to_string())
    }
}

/// Parses `git status --porcelain=v2 --branch -uall -z` output into branch sync metadata,
/// object/mode metadata, and `WorkingFile` entries matching porcelain v1 semantics
/// (`.` mapped to `' '`). Missing or unrecognized metadata is preserved explicitly as `Unknown`.
pub(super) fn parse_porcelain_v2_z(raw: &str) -> PorcelainV2Summary {
    let mut branch = String::new();
    let mut is_detached = false;
    let mut raw_head_oid = GitMetaField::Unknown;
    let mut upstream: Option<String> = None;
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut files = Vec::new();

    let map_xy = |ch: u8| -> char { if ch == b'.' { ' ' } else { ch as char } };
    let make_status = |x: char, y: char| -> String {
        let mut s = String::with_capacity(2);
        if x != ' ' {
            s.push(x);
        }
        if y != ' ' {
            s.push(y);
        }
        if s.is_empty() { "M".to_string() } else { s }
    };

    let mut entries = raw.split('\0');
    while let Some(entry) = entries.next() {
        if entry.is_empty() {
            continue;
        }
        if let Some(rest) = entry.strip_prefix("# branch.oid ") {
            let oid = rest.trim();
            if oid == "(initial)" {
                raw_head_oid = GitMetaField::Absent;
            } else if is_valid_hex_oid(oid) && !oid.bytes().all(|b| b == b'0') {
                raw_head_oid = GitMetaField::Present(oid.to_string());
            } else {
                raw_head_oid = GitMetaField::Unknown;
            }
            continue;
        }
        if let Some(rest) = entry.strip_prefix("# branch.head ") {
            let b = rest.trim();
            if b == "(detached)" {
                is_detached = true;
                branch = "HEAD".to_string();
            } else if !b.is_empty() {
                is_detached = false;
                branch = b.to_string();
            }
            continue;
        }
        if let Some(rest) = entry.strip_prefix("# branch.upstream ") {
            let up = rest.trim();
            if !up.is_empty() {
                upstream = Some(up.to_string());
            }
            continue;
        }
        if let Some(rest) = entry.strip_prefix("# branch.ab ") {
            for part in rest.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    ahead = n.parse::<usize>().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    behind = n.parse::<usize>().unwrap_or(0);
                }
            }
            continue;
        }
        if entry.starts_with("# ") {
            continue;
        }

        if entry.starts_with("1 ") {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            let mut parts = entry.splitn(9, ' ');
            let _tag = parts.next();
            let xy = parts.next().unwrap_or("..");
            let x = map_xy(xy.as_bytes().first().copied().unwrap_or(b'.'));
            let y = map_xy(xy.as_bytes().get(1).copied().unwrap_or(b'.'));
            let sub = parts.next().unwrap_or("");
            let m_h = parts.next().unwrap_or("");
            let m_i = parts.next().unwrap_or("");
            let m_w = parts.next().unwrap_or("");
            let h_h = parts.next().unwrap_or("");
            let h_i = parts.next().unwrap_or("");
            if let Some(path) = parts.next()
                && !path.is_empty()
            {
                let git_meta = WorkingFileGitMeta {
                    submodule_state: (!sub.is_empty()).then(|| sub.to_string()),
                    head_mode: parse_porcelain_mode(m_h),
                    index_mode: parse_porcelain_mode(m_i),
                    worktree_mode: parse_porcelain_mode(m_w),
                    head_oid: parse_porcelain_oid(h_h),
                    index_oid: parse_porcelain_oid(h_i),
                    rename_copy_score: None,
                };
                files.push(WorkingFile {
                    status: make_status(x, y),
                    path: path.to_string(),
                    old_path: None,
                    index_status: x,
                    worktree_status: y,
                    git_meta,
                });
            }
        } else if entry.starts_with("2 ") {
            // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>
            let mut parts = entry.splitn(10, ' ');
            let _tag = parts.next();
            let xy = parts.next().unwrap_or("..");
            let x = map_xy(xy.as_bytes().first().copied().unwrap_or(b'.'));
            let y = map_xy(xy.as_bytes().get(1).copied().unwrap_or(b'.'));
            let sub = parts.next().unwrap_or("");
            let m_h = parts.next().unwrap_or("");
            let m_i = parts.next().unwrap_or("");
            let m_w = parts.next().unwrap_or("");
            let h_h = parts.next().unwrap_or("");
            let h_i = parts.next().unwrap_or("");
            let x_score = parts.next().unwrap_or("");
            let path = parts.next().unwrap_or("");
            let orig_path = entries.next().filter(|s| !s.is_empty()).map(str::to_string);
            if !path.is_empty() {
                let git_meta = WorkingFileGitMeta {
                    submodule_state: (!sub.is_empty()).then(|| sub.to_string()),
                    head_mode: parse_porcelain_mode(m_h),
                    index_mode: parse_porcelain_mode(m_i),
                    worktree_mode: parse_porcelain_mode(m_w),
                    head_oid: parse_porcelain_oid(h_h),
                    index_oid: parse_porcelain_oid(h_i),
                    rename_copy_score: (!x_score.is_empty()).then(|| x_score.to_string()),
                };
                files.push(WorkingFile {
                    status: make_status(x, y),
                    path: path.to_string(),
                    old_path: orig_path,
                    index_status: x,
                    worktree_status: y,
                    git_meta,
                });
            }
        } else if entry.starts_with("u ") {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            let mut parts = entry.splitn(11, ' ');
            let _tag = parts.next();
            let xy = parts.next().unwrap_or("UU");
            let x = map_xy(xy.as_bytes().first().copied().unwrap_or(b'U'));
            let y = map_xy(xy.as_bytes().get(1).copied().unwrap_or(b'U'));
            let sub = parts.next().unwrap_or("");
            let _m1 = parts.next();
            let _m2 = parts.next();
            let _m3 = parts.next();
            let m_w = parts.next().unwrap_or("");
            let _h1 = parts.next();
            let _h2 = parts.next();
            let _h3 = parts.next();
            if let Some(path) = parts.next()
                && !path.is_empty()
            {
                let git_meta = WorkingFileGitMeta {
                    submodule_state: (!sub.is_empty()).then(|| sub.to_string()),
                    head_mode: GitMetaField::Unknown,
                    index_mode: GitMetaField::Unknown,
                    worktree_mode: parse_porcelain_mode(m_w),
                    head_oid: GitMetaField::Unknown,
                    index_oid: GitMetaField::Unknown,
                    rename_copy_score: None,
                };
                files.push(WorkingFile {
                    status: make_status(x, y),
                    path: path.to_string(),
                    old_path: None,
                    index_status: x,
                    worktree_status: y,
                    git_meta,
                });
            }
        } else if let Some(path) = entry.strip_prefix("? ")
            && !path.is_empty()
        {
            let git_meta = WorkingFileGitMeta {
                submodule_state: None,
                head_mode: GitMetaField::Absent,
                index_mode: GitMetaField::Absent,
                worktree_mode: GitMetaField::Unknown,
                head_oid: GitMetaField::Absent,
                index_oid: GitMetaField::Absent,
                rename_copy_score: None,
            };
            files.push(WorkingFile {
                status: "??".to_string(),
                path: path.to_string(),
                old_path: None,
                index_status: '?',
                worktree_status: '?',
                git_meta,
            });
        }
    }

    let (branch_state, head_oid) = if is_detached {
        match raw_head_oid {
            GitMetaField::Present(oid) => {
                (BranchHeadState::Detached { oid: oid.clone() }, Some(oid))
            }
            _ => (BranchHeadState::Unknown, None),
        }
    } else if !branch.is_empty() {
        match raw_head_oid {
            GitMetaField::Present(oid) => (
                BranchHeadState::Branch {
                    name: branch.clone(),
                    oid: oid.clone(),
                },
                Some(oid),
            ),
            GitMetaField::Absent => (
                BranchHeadState::Unborn {
                    name: branch.clone(),
                },
                None,
            ),
            GitMetaField::Unknown => (BranchHeadState::Unknown, None),
        }
    } else {
        (BranchHeadState::Unknown, None)
    };

    if branch.is_empty() {
        branch = "HEAD".to_string();
    }
    PorcelainV2Summary {
        branch,
        head_oid,
        branch_state,
        upstream,
        ahead,
        behind,
        files,
    }
}

/// Parses `git diff --numstat -z` output, supporting binary entries (`-\t-\t`) and renames.
pub(super) fn parse_numstat_z(raw: &str) -> HashMap<String, DiffFileStat> {
    let mut stats = HashMap::new();
    let mut entries = raw.split('\0');
    while let Some(entry) = entries.next() {
        if entry.is_empty() {
            continue;
        }
        let mut parts = entry.splitn(3, '\t');
        let Some(add_s) = parts.next() else {
            continue;
        };
        let Some(del_s) = parts.next() else {
            continue;
        };
        let Some(path_part) = parts.next() else {
            continue;
        };
        let is_binary = add_s == "-" && del_s == "-";
        let additions = (!is_binary).then(|| add_s.parse::<usize>().ok()).flatten();
        let deletions = (!is_binary).then(|| del_s.parse::<usize>().ok()).flatten();

        let path = if path_part.is_empty() {
            // Rename/copy format: `<adds>\t<dels>\t\0<old>\0<new>\0`
            let _old = entries.next();
            entries.next().unwrap_or("")
        } else {
            path_part
        };
        if !path.is_empty() {
            stats.insert(
                path.to_string(),
                DiffFileStat {
                    additions,
                    deletions,
                    is_binary,
                },
            );
        }
    }
    stats
}

pub(super) fn detect_diff_needs(files: &[WorkingFile]) -> (bool, bool) {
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

fn is_valid_semver_num(part: &str) -> Option<u64> {
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

fn is_valid_semver_ident_list(raw: &str, allow_leading_zero_numeric: bool) -> bool {
    if raw.is_empty() {
        return false;
    }
    raw.split('.').all(|seg| {
        if seg.is_empty() || !seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
        if !allow_leading_zero_numeric
            && seg.len() > 1
            && seg.starts_with('0')
            && seg.chars().all(|c| c.is_ascii_digit())
        {
            return false;
        }
        true
    })
}

/// Validates a semantic version tag (`v1.2.3`, `1.2.3-rc.1+2026`, `v1.16.13-release`).
pub fn parse_semver_tag(raw_name: &str) -> Result<SemVerTag, String> {
    let trimmed = raw_name.trim();
    let (has_v_prefix, rest) = if let Some(after_v) = trimmed.strip_prefix('v') {
        (true, after_v)
    } else {
        (false, trimmed)
    };
    let (without_build, build_part) = match rest.split_once('+') {
        Some((l, r)) => (l, Some(r)),
        None => (rest, None),
    };
    if let Some(build) = build_part
        && !is_valid_semver_ident_list(build, true)
    {
        return Err(t(
            "Metadatos de compilación (+build) inválidos en la versión.",
            "Invalid build metadata (+build) in version.",
        )
        .to_string());
    }
    let (core, pre_part) = match without_build.split_once('-') {
        Some((l, r)) => (l, Some(r)),
        None => (without_build, None),
    };
    if let Some(pre) = pre_part
        && !is_valid_semver_ident_list(pre, false)
    {
        return Err(t(
            "Sufijo de pre-lanzamiento (-prerelease) inválido en la versión.",
            "Invalid pre-release suffix (-prerelease) in version.",
        )
        .to_string());
    }
    let mut nums = core.split('.');
    let Some(maj_s) = nums.next() else {
        return Err(t("Versión vacía.", "Empty version.").to_string());
    };
    let Some(min_s) = nums.next() else {
        return Err(t(
            "Formato SemVer esperado: vMAJOR.MINOR.PATCH (ej. v1.2.3).",
            "Expected SemVer format: vMAJOR.MINOR.PATCH (e.g. v1.2.3).",
        )
        .to_string());
    };
    let Some(pat_s) = nums.next() else {
        return Err(t(
            "Formato SemVer esperado: vMAJOR.MINOR.PATCH (ej. v1.2.3).",
            "Expected SemVer format: vMAJOR.MINOR.PATCH (e.g. v1.2.3).",
        )
        .to_string());
    };
    if nums.next().is_some() {
        return Err(t(
            "La versión base solo debe tener 3 números: MAJOR.MINOR.PATCH.",
            "Base version must have exactly 3 numbers: MAJOR.MINOR.PATCH.",
        )
        .to_string());
    }
    let (Some(major), Some(minor), Some(patch)) = (
        is_valid_semver_num(maj_s),
        is_valid_semver_num(min_s),
        is_valid_semver_num(pat_s),
    ) else {
        return Err(t(
            "MAJOR, MINOR y PATCH deben ser enteros sin ceros a la izquierda (ej. v1.0.2).",
            "MAJOR, MINOR, and PATCH must be integers without leading zeros (e.g. v1.0.2).",
        )
        .to_string());
    };
    Ok(SemVerTag {
        major,
        minor,
        patch,
        has_v_prefix,
    })
}

pub fn suggest_next_semver_tags(tags: &[TagInfo]) -> (String, String, String) {
    let best = tags
        .iter()
        .filter_map(|tag| parse_semver_tag(&tag.name).ok())
        .max_by(|a, b| (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch)));

    match best {
        Some(v) => {
            let prefix = if v.has_v_prefix { "v" } else { "" };
            (
                format!("{prefix}{}.{}.{}", v.major, v.minor, v.patch + 1),
                format!("{prefix}{}.{}.0", v.major, v.minor + 1),
                format!("{prefix}{}.0.0", v.major + 1),
            )
        }
        None => (
            "v0.1.0".to_string(),
            "v0.2.0".to_string(),
            "v1.0.0".to_string(),
        ),
    }
}

pub fn parse_remote_v_output(raw: &str) -> Vec<RemoteEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, (String, String)> = HashMap::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name_part, rest)) = trimmed.split_once('\t') else {
            continue;
        };
        let name = name_part.trim();
        if name.is_empty() {
            continue;
        }
        let rest_trimmed = rest.trim();
        let (url, is_push) = if let Some(u) = rest_trimmed.strip_suffix("(push)") {
            (u.trim(), true)
        } else if let Some(u) = rest_trimmed.strip_suffix("(fetch)") {
            (u.trim(), false)
        } else {
            (rest_trimmed, false)
        };
        if !map.contains_key(name) {
            order.push(name.to_string());
            map.insert(name.to_string(), (String::new(), String::new()));
        }
        if let Some(entry) = map.get_mut(name) {
            if is_push {
                if entry.1.is_empty() {
                    entry.1 = url.to_string();
                }
            } else if entry.0.is_empty() {
                entry.0 = url.to_string();
            }
        }
    }

    let mut entries: Vec<RemoteEntry> = order
        .into_iter()
        .filter_map(|name| {
            let (fetch_url, push_url) = map.remove(&name)?;
            let effective_fetch = if fetch_url.is_empty() {
                push_url.clone()
            } else {
                fetch_url
            };
            let effective_push = if push_url.is_empty() {
                effective_fetch.clone()
            } else {
                push_url
            };
            Some(RemoteEntry {
                name,
                fetch_url: effective_fetch,
                push_url: effective_push,
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        let a_orig = a.name != "origin";
        let b_orig = b.name != "origin";
        a_orig.cmp(&b_orig).then_with(|| a.name.cmp(&b.name))
    });
    entries
}

#[cfg(test)]
pub(super) fn parse_commit_log_output(
    raw: &str,
    skip: usize,
    limit: usize,
) -> (Vec<LogCommit>, bool) {
    parse_commit_log_output_with_head(raw, skip, limit, None, true)
}

pub(super) fn parse_commit_log_output_with_head(
    raw: &str,
    skip: usize,
    limit: usize,
    head_hash: Option<&str>,
    fallback_first_is_head: bool,
) -> (Vec<LogCommit>, bool) {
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
        let parents: Vec<String> = parents_raw
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let is_head = (fallback_first_is_head && skip == 0 && idx == 0)
            || head_hash.is_some_and(|h| h == full_hash)
            || refs
                .iter()
                .any(|r| r == "HEAD" || r.starts_with("HEAD -> "));
        let is_merge = parents.len() > 1;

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
            parents,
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

pub(super) fn extract_source_label_from_merge_msg(msg: &str) -> Option<String> {
    let first_line = msg.lines().next()?.trim();
    if let Some(start) = first_line.find('\'') {
        let rest = &first_line[start + 1..];
        if let Some(end) = rest.find('\'') {
            let label = rest[..end].trim();
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
    }
    None
}
