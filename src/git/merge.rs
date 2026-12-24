use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::git::executor::{CancelToken, GitCommandSpec, GitExecutor, GitOpKind, lock_repo_write};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeStrategy {
    #[default]
    Automatic,
    FastForwardOnly,
    MergeCommit,
    Squash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeAnalysisKind {
    AlreadyMerged,
    FastForward,
    Clean,
    Conflicts,
    Unrelated,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeBlocker {
    DirtyWorktree,
    OperationInProgress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomaticMergeMode {
    FastForward,
    NoFastForward,
    FastForwardOnly,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeExpected {
    FastForward,
    MergeCommit,
    Squash,
    AlreadyMerged,
    NotPossible,
    Unknown,
}

pub fn expected_merge_result(
    kind: MergeAnalysisKind,
    strategy: MergeStrategy,
    automatic: AutomaticMergeMode,
) -> MergeExpected {
    use MergeAnalysisKind as K;
    use MergeStrategy as S;
    match (kind, strategy) {
        (K::AlreadyMerged, _) => MergeExpected::AlreadyMerged,
        (K::Unrelated, _) => MergeExpected::NotPossible,
        (K::Unknown, _) => MergeExpected::Unknown,
        (_, S::Automatic) if automatic == AutomaticMergeMode::Unknown => MergeExpected::Unknown,
        (K::FastForward, S::Automatic) if automatic == AutomaticMergeMode::NoFastForward => {
            MergeExpected::MergeCommit
        }
        (K::FastForward, S::Automatic | S::FastForwardOnly) => MergeExpected::FastForward,
        (K::Clean | K::Conflicts, S::Automatic)
            if automatic == AutomaticMergeMode::FastForwardOnly =>
        {
            MergeExpected::NotPossible
        }
        (K::Clean | K::Conflicts, S::FastForwardOnly) => MergeExpected::NotPossible,
        (_, S::Squash) => MergeExpected::Squash,
        _ => MergeExpected::MergeCommit,
    }
}

#[derive(Clone, Debug)]
pub struct MergeAnalysis {
    pub source_ref: String,
    pub source_oid: String,
    pub target_ref: String,
    pub target_oid: String,
    pub active_ref: String,
    pub kind: MergeAnalysisKind,
    pub blocker: Option<MergeBlocker>,
    pub automatic_mode: AutomaticMergeMode,
    pub incoming_commits: Option<u64>,
    pub comparison: Option<MergeComparisonStats>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeComparisonStats {
    pub files: u64,
    pub additions: u64,
    pub deletions: u64,
    pub binary_files: u64,
}

#[derive(Clone, Debug)]
pub struct MergeComparisonFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
}

fn parse_merge_numstat(output: &str) -> Option<MergeComparisonStats> {
    let mut stats = MergeComparisonStats {
        files: 0,
        additions: 0,
        deletions: 0,
        binary_files: 0,
    };
    let mut entries = output.split('\0');
    while let Some(entry) = entries.next() {
        if entry.is_empty() {
            continue;
        }
        let mut fields = entry.splitn(3, '\t');
        let added = fields.next()?;
        let removed = fields.next()?;
        let path = fields.next()?;
        if path.is_empty() && (entries.next()?.is_empty() || entries.next()?.is_empty()) {
            return None;
        }
        stats.files = stats.files.checked_add(1)?;
        if added == "-" && removed == "-" {
            stats.binary_files = stats.binary_files.checked_add(1)?;
        } else {
            stats.additions = stats.additions.checked_add(added.parse().ok()?)?;
            stats.deletions = stats.deletions.checked_add(removed.parse().ok()?)?;
        }
    }
    Some(stats)
}

pub fn get_merge_comparison_files(
    repo: &str,
    target_oid: &str,
    source_oid: &str,
    cancel: &CancelToken,
) -> Result<Vec<MergeComparisonFile>, String> {
    let range = format!("{target_oid}...{source_oid}");
    let read = |format: &str| {
        let mut spec = GitCommandSpec::new(GitOpKind::Read)
            .in_repo(repo)
            .args([
                "-c",
                "core.quotepath=false",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "-C",
                format,
                "-z",
                &range,
                "--",
            ])
            .timeout(std::time::Duration::from_secs(30));
        spec.max_output_bytes = Some(8 * 1024 * 1024);
        GitExecutor
            .run_cancellable(&spec, Some(cancel))
            .map(|out| out.stdout)
            .map_err(|err| err.to_string())
    };
    let names = read("--name-status")?;
    let stats = super::parsers::parse_numstat_z(&read("--numstat")?);
    let mut entries = names.split('\0').filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(status) = entries.next() {
        let first = entries
            .next()
            .ok_or_else(|| "Incomplete Git name-status output".to_owned())?;
        let renamed = status.starts_with('R') || status.starts_with('C');
        let (old_path, path) = if renamed {
            (
                Some(first.to_owned()),
                entries
                    .next()
                    .ok_or_else(|| "Incomplete Git rename output".to_owned())?,
            )
        } else {
            (None, first)
        };
        let stat = stats
            .get(path)
            .ok_or_else(|| format!("Missing Git statistics for {path}"))?;
        files.push(MergeComparisonFile {
            path: path.to_owned(),
            old_path,
            status: status.chars().next().unwrap_or('M').to_string(),
            additions: stat.additions.unwrap_or(0),
            deletions: stat.deletions.unwrap_or(0),
            is_binary: stat.is_binary,
        });
    }
    Ok(files)
}

pub fn get_merge_comparison_file(
    repo: &str,
    target_oid: &str,
    source_oid: &str,
    file: &MergeComparisonFile,
    cancel: &CancelToken,
) -> Result<String, String> {
    let range = format!("{target_oid}...{source_oid}");
    let path = format!(":(literal){}", file.path);
    let old = file.old_path.as_ref().map(|old| format!(":(literal){old}"));
    let mut args = vec![
        "-c",
        "core.quotepath=false",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "-M",
        "-C",
        &range,
        "--",
        &path,
    ];
    if let Some(old) = &old {
        args.push(old);
    }
    let mut spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo)
        .args(args)
        .timeout(std::time::Duration::from_secs(30));
    spec.max_output_bytes = Some(8 * 1024 * 1024);
    GitExecutor
        .run_cancellable(&spec, Some(cancel))
        .map(|out| out.stdout)
        .map_err(|err| err.to_string())
}

fn operation_in_progress(git_dir: &Path) -> bool {
    [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_LOG",
    ]
    .iter()
    .any(|entry| git_dir.join(entry).exists())
}

fn merge_tree_kind(result: Result<crate::git::executor::GitOutput, String>) -> MergeAnalysisKind {
    let Ok(output) = result else {
        return MergeAnalysisKind::Unknown;
    };
    let tree = output.stdout.lines().next().unwrap_or_default();
    if !matches!(tree.len(), 40 | 64) || !tree.bytes().all(|b| b.is_ascii_hexdigit()) {
        return MergeAnalysisKind::Unknown;
    }
    match output.exit_code {
        Some(0) => MergeAnalysisKind::Clean,
        Some(1) => MergeAnalysisKind::Conflicts,
        _ => MergeAnalysisKind::Unknown,
    }
}

#[cfg(test)]
pub fn get_merge_comparison(
    repo: &str,
    target_oid: &str,
    source_oid: &str,
    cancel: &CancelToken,
) -> Result<String, String> {
    let range = format!("{target_oid}...{source_oid}");
    let mut spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo)
        .args([
            "-c",
            "core.quotepath=false",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            &range,
            "--",
        ])
        .timeout(std::time::Duration::from_secs(30));
    spec.max_output_bytes = Some(8 * 1024 * 1024);
    GitExecutor
        .run_cancellable(&spec, Some(cancel))
        .map(|output| output.stdout)
        .map_err(|error| error.to_string())
}

/// A preview may write unreachable tree objects, but never updates refs, index or worktree.
#[cfg(test)]
pub fn analyze_merge(repo: &str, source: &str) -> Result<MergeAnalysis, String> {
    analyze_merge_cancellable(repo, source, None)
}

pub fn analyze_merge_cancellable(
    repo: &str,
    source: &str,
    cancel: Option<&CancelToken>,
) -> Result<MergeAnalysis, String> {
    analyze_merge_impl(repo, source, None, cancel, true)
}

pub fn analyze_merge_hover_cancellable(
    repo: &str,
    source: &str,
    target: &str,
    cancel: &CancelToken,
) -> Result<MergeAnalysis, String> {
    analyze_merge_impl(repo, source, Some(target), Some(cancel), false)
}

pub fn analyze_merge_target_cancellable(
    repo: &str,
    source: &str,
    target: &str,
    cancel: &CancelToken,
) -> Result<MergeAnalysis, String> {
    analyze_merge_impl(repo, source, Some(target), Some(cancel), true)
}

fn analyze_merge_impl(
    repo: &str,
    source: &str,
    requested_target: Option<&str>,
    cancel: Option<&CancelToken>,
    include_statistics: bool,
) -> Result<MergeAnalysis, String> {
    if source.is_empty() || source.starts_with('-') {
        return Err(t("Referencia origen inválida.", "Invalid source reference.").into());
    }
    let read = |args: &[&str]| {
        GitExecutor
            .run_cancellable(
                &GitCommandSpec::new(GitOpKind::Read)
                    .in_repo(repo)
                    .args(args.iter().copied())
                    .timeout(std::time::Duration::from_secs(30)),
                cancel,
            )
            .map(|o| o.stdout)
            .map_err(|e| e.to_string())
    };
    let active_ref = read(&["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    let active_ref = active_ref.trim().to_owned();
    let target_ref = requested_target.unwrap_or(&active_ref).to_owned();
    let target_spec = if requested_target.is_some() {
        format!("refs/heads/{target_ref}^{{commit}}")
    } else {
        "HEAD^{commit}".to_owned()
    };
    let target_oid = read(&["rev-parse", "--verify", "--end-of-options", &target_spec])?
        .trim()
        .to_owned();
    let source_oid = read(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{source}^{{commit}}"),
    ])?
    .trim()
    .to_owned();
    let git_dir = read(&["rev-parse", "--absolute-git-dir"])?;
    let blocker = if operation_in_progress(Path::new(git_dir.trim())) {
        Some(MergeBlocker::OperationInProgress)
    } else if !read(&[
        "status",
        "--porcelain",
        "--ignore-submodules=none",
        "-uall",
        "-z",
    ])?
    .is_empty()
    {
        Some(MergeBlocker::DirtyWorktree)
    } else {
        None
    };
    let run = |args: &[&str]| {
        GitExecutor
            .run_cancellable(
                &GitCommandSpec::new(GitOpKind::Read)
                    .in_repo(repo)
                    .args(args.iter().copied())
                    .accepted_exit_codes(vec![0, 1])
                    .timeout(std::time::Duration::from_secs(30)),
                cancel,
            )
            .map_err(|e| e.to_string())
    };
    let branch_options = run(&[
        "config",
        "--get",
        &format!("branch.{target_ref}.mergeoptions"),
    ]);
    let automatic_mode = match branch_options {
        Ok(options)
            if options.exit_code == Some(1)
                || (options.exit_code == Some(0) && options.stdout.trim().is_empty()) =>
        {
            match run(&["config", "--get", "merge.ff"]) {
                Ok(value) if value.exit_code == Some(1) => AutomaticMergeMode::FastForward,
                Ok(value) => match value.stdout.trim().to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" | "1" => AutomaticMergeMode::FastForward,
                    "false" | "no" | "off" | "0" => AutomaticMergeMode::NoFastForward,
                    "only" => AutomaticMergeMode::FastForwardOnly,
                    _ => AutomaticMergeMode::Unknown,
                },
                Err(_) => AutomaticMergeMode::Unknown,
            }
        }
        _ => AutomaticMergeMode::Unknown,
    };
    let already = run(&["merge-base", "--is-ancestor", &source_oid, &target_oid])?;
    let kind = if already.exit_code == Some(0) {
        MergeAnalysisKind::AlreadyMerged
    } else if run(&["merge-base", "--is-ancestor", &target_oid, &source_oid])?.exit_code == Some(0)
    {
        MergeAnalysisKind::FastForward
    } else {
        let base = run(&["merge-base", &target_oid, &source_oid])?;
        if base.exit_code == Some(1)
            && base.stdout.trim().is_empty()
            && base.stderr.trim().is_empty()
        {
            MergeAnalysisKind::Unrelated
        } else if base.exit_code != Some(0) {
            MergeAnalysisKind::Unknown
        } else {
            // Older Git versions do not support --write-tree. Treat failure as unknown.
            merge_tree_kind(run(&[
                "merge-tree",
                "--write-tree",
                &target_oid,
                &source_oid,
            ]))
        }
    };
    let range = format!("{target_oid}..{source_oid}");
    let comparison_range = format!("{target_oid}...{source_oid}");
    let incoming_commits = if include_statistics {
        read(&["rev-list", "--count", &range])
            .ok()
            .and_then(|count| count.trim().parse().ok())
    } else {
        None
    };
    let comparison = if include_statistics {
        read(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            "-C",
            "--numstat",
            "-z",
            &comparison_range,
            "--",
        ])
        .ok()
        .and_then(|output| parse_merge_numstat(&output))
    } else {
        None
    };
    Ok(MergeAnalysis {
        source_ref: source.to_owned(),
        source_oid,
        target_ref,
        target_oid,
        active_ref,
        kind,
        blocker,
        automatic_mode,
        incoming_commits,
        comparison,
    })
}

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
            squash_pending: false,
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
        squash_pending: git_dir.join("SQUASH_MSG").exists()
            && files.iter().any(WorkingFile::is_staged),
    }
}

#[cfg(test)]
pub fn merge_branch(
    repo_path: &str,
    source_ref: &str,
    no_ff: bool,
) -> Result<MergeOutcome, String> {
    let analysis = analyze_merge(repo_path, source_ref)?;
    merge_analyzed(
        repo_path,
        &analysis,
        if no_ff {
            MergeStrategy::MergeCommit
        } else {
            MergeStrategy::Automatic
        },
    )
}

pub fn merge_analyzed(
    repo_path: &str,
    analysis: &MergeAnalysis,
    strategy: MergeStrategy,
) -> Result<MergeOutcome, String> {
    let source_ref = analysis.source_ref.as_str();
    let source = source_ref.trim();
    if source.is_empty() || source.starts_with('-') {
        return Err(t(
            "Nombre de rama origen inválido para merge.",
            "Invalid source branch name for merge.",
        )
        .to_string());
    }

    let _guard = lock_repo_write(repo_path);
    // Recheck immediately before invoking Git. The UI's working-tree snapshot
    // can be stale, and another Git client does not participate in our lock.
    let git_dir = resolve_git_dir(repo_path).ok_or_else(|| {
        t(
            "No se pudo identificar el directorio Git.",
            "Could not identify the Git directory.",
        )
        .to_string()
    })?;
    if operation_in_progress(&git_dir) {
        return Err(t(
            "Hay otra operación Git en curso; finalízala o abórtala antes de fusionar.",
            "Another Git operation is in progress; finish or abort it before merging.",
        )
        .to_string());
    }
    run_git(repo_path, &["symbolic-ref", "--quiet", "HEAD"]).map_err(|_| {
        t(
            "No se puede fusionar con HEAD desacoplado.",
            "Cannot merge with a detached HEAD.",
        )
        .to_string()
    })?;
    let current_branch = run_git(repo_path, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    let target_oid = run_git(repo_path, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let source_oid = run_git(
        repo_path,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{source}^{{commit}}"),
        ],
    )?;
    if current_branch.trim() != analysis.target_ref
        || target_oid.trim() != analysis.target_oid
        || source_oid.trim() != analysis.source_oid
    {
        return Err(t(
            "Las referencias cambiaron; vuelve a analizar el merge.",
            "References changed; analyze the merge again.",
        )
        .to_string());
    }
    let status = run_git(
        repo_path,
        &[
            "status",
            "--porcelain",
            "--ignore-submodules=none",
            "-uall",
            "-z",
        ],
    )?;
    if !status.is_empty() {
        return Err(t(
            "Hay cambios locales pendientes; confírmalos o guárdalos antes de fusionar.",
            "There are local changes; commit or stash them before merging.",
        )
        .to_string());
    }
    let mut args = vec!["merge"];
    match strategy {
        MergeStrategy::Automatic => (),
        MergeStrategy::FastForwardOnly => args.push("--ff-only"),
        MergeStrategy::MergeCommit => args.push("--no-ff"),
        MergeStrategy::Squash => args.push("--squash"),
    }
    args.push("--no-edit");
    args.push(&analysis.source_oid);

    let spec = GitCommandSpec::new(GitOpKind::Write)
        .in_repo(repo_path)
        .args(args);

    match GitExecutor.run(&spec) {
        Ok(output) => {
            let stdout = output.stdout.trim().to_string();
            let message = if strategy == MergeStrategy::Squash
                && analysis.kind != MergeAnalysisKind::AlreadyMerged
            {
                t(
                    "Squash preparado. Revisa los cambios y crea un commit para finalizar.",
                    "Squash prepared. Review the staged changes and create a commit to finish.",
                )
                .to_string()
            } else if !stdout.is_empty() {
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

            if !state.conflicted_files.is_empty() {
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

#[cfg(test)]
mod preview_tests {
    use super::{MergeAnalysisKind, merge_tree_kind, parse_merge_numstat};
    use crate::git::executor::GitOutput;

    #[test]
    fn unsupported_or_invalid_merge_tree_output_is_unknown() {
        assert_eq!(
            merge_tree_kind(Err("unsupported option".into())),
            MergeAnalysisKind::Unknown
        );
        let output = GitOutput {
            exit_code: Some(1),
            stdout: "usage: git merge-tree".into(),
            stderr: String::new(),
        };
        assert_eq!(merge_tree_kind(Ok(output)), MergeAnalysisKind::Unknown);
        let output = GitOutput {
            exit_code: Some(1),
            stdout: format!("{}\nconflict", "a".repeat(40)),
            stderr: String::new(),
        };
        assert_eq!(merge_tree_kind(Ok(output)), MergeAnalysisKind::Conflicts);
    }

    #[test]
    fn comparison_stats_count_binary_and_paths_with_tabs() {
        let stats = parse_merge_numstat("12\t3\tsrc/a\tname.rs\0-\t-\timage.bin\0").unwrap();
        assert_eq!(
            (
                stats.files,
                stats.additions,
                stats.deletions,
                stats.binary_files
            ),
            (2, 12, 3, 1)
        );
        assert!(parse_merge_numstat("garbage\0").is_none());
        assert_eq!(parse_merge_numstat("").unwrap().files, 0);
    }
}
