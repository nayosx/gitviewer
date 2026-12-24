use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::features::review::model::{
    BranchRef, ContentFingerprint, GitObjectFormat, ReviewChangeKind, ReviewContext,
    ReviewContextKey, ReviewDomainError, ReviewScope, ReviewSession, ReviewTargetScope,
    WorktreeContentIdentity,
};
use crate::git::executor::{CancelToken, GitCommandSpec, GitError, GitExecutor, GitOpKind};
use crate::git::models::{BranchHeadState, GitMetaField, WorkingFile, WorkingSummary};
use crate::git::paths::{canonicalize_repo_root, validate_relative_path};
use crate::persistence::normalize_path;
use crate::platform::apply_macos_path;

pub(crate) const MAX_AUTO_HASH_BYTES: u64 = 256 * 1024 * 1024;
const HASH_BATCH_MAX_PATHS: usize = 64;
const HASH_BATCH_MAX_STDIN_BYTES: usize = 16 * 1024;
const HASH_CMD_TIMEOUT: Duration = Duration::from_secs(30);
const IDENTITY_CACHE_MAX_ENTRIES: usize = 64;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoIdentity {
    pub(crate) worktree_root: String,
    pub(crate) git_dir: String,
    pub(crate) repo_common_dir: String,
    pub(crate) repo_instance_id: String,
    pub(crate) object_format: GitObjectFormat,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RepoIdentityCache {
    entries: HashMap<String, RepoIdentity>,
}

impl RepoIdentityCache {
    pub(crate) fn get_or_resolve(
        &mut self,
        repo_path: &str,
        cancel: Option<&CancelToken>,
    ) -> Result<RepoIdentity, GitError> {
        let key = normalize_path(repo_path);
        if let Some(cached) = self.entries.get(&key) {
            let live_id =
                compute_repo_instance_id(Path::new(&cached.repo_common_dir), cached.object_format);
            if live_id.as_deref() == Some(cached.repo_instance_id.as_str()) {
                return Ok(cached.clone());
            }
            self.entries.remove(&key);
        }

        let resolved = resolve_repo_identity(&key, cancel)?;
        if self.entries.len() >= IDENTITY_CACHE_MAX_ENTRIES {
            self.entries.clear();
        }
        self.entries.insert(key, resolved.clone());
        Ok(resolved)
    }
}

fn dir_birth_token(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let created = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(format!("{}:{}:{created}", meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        Some(format!("{created}:{}", meta.len()))
    }
}

fn compute_repo_instance_id(common_dir: &Path, object_format: GitObjectFormat) -> Option<String> {
    let common_tok = dir_birth_token(common_dir)?;
    let objects_tok = dir_birth_token(&common_dir.join("objects"))?;
    let fmt = match object_format {
        GitObjectFormat::Sha1 => "sha1",
        GitObjectFormat::Sha256 => "sha256",
    };
    Some(format!("{fmt}:{common_tok}:{objects_tok}"))
}

fn resolve_abs_git_path(base: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    fs::canonicalize(&joined).unwrap_or(joined)
}

/// Resolves canonical repository/worktree identity and Git object format in a single
/// read-only `git rev-parse` invocation.
pub(crate) fn resolve_repo_identity(
    repo_path: &str,
    cancel: Option<&CancelToken>,
) -> Result<RepoIdentity, GitError> {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .c_locale(true)
        .timeout(Duration::from_secs(5))
        .args([
            "rev-parse",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
            "--show-object-format",
        ]);
    let out = GitExecutor.run_cancellable(&spec, cancel)?.stdout;
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    if lines.len() < 4 {
        return Err(GitError::InvalidRepository(
            "Incomplete output from git rev-parse identity query".to_string(),
        ));
    }

    let base = canonicalize_repo_root(repo_path)
        .map_err(|e| GitError::InvalidRepository(e.to_string()))?;
    let worktree_root_pb = resolve_abs_git_path(&base, lines[0]);
    let git_dir_pb = resolve_abs_git_path(&base, lines[1]);
    let common_dir_pb = resolve_abs_git_path(&base, lines[2]);
    let object_format = match lines[3] {
        "sha1" => GitObjectFormat::Sha1,
        "sha256" => GitObjectFormat::Sha256,
        other => {
            return Err(GitError::InvalidRepository(format!(
                "Unsupported Git object format: {other}"
            )));
        }
    };
    let repo_instance_id =
        compute_repo_instance_id(&common_dir_pb, object_format).ok_or_else(|| {
            GitError::InvalidRepository(
                "Could not inspect repository metadata directory for identity".to_string(),
            )
        })?;

    Ok(RepoIdentity {
        worktree_root: normalize_path(&worktree_root_pb.to_string_lossy()),
        git_dir: normalize_path(&git_dir_pb.to_string_lossy()),
        repo_common_dir: normalize_path(&common_dir_pb.to_string_lossy()),
        repo_instance_id,
        object_format,
    })
}

pub(crate) fn build_review_context(
    identity: &RepoIdentity,
    summary: &WorkingSummary,
) -> Result<ReviewContext, ReviewDomainError> {
    let (branch, head_oid) = match &summary.branch_state {
        BranchHeadState::Branch { name, oid } => {
            if !identity.object_format.is_valid_oid(oid) {
                return Err(ReviewDomainError::IncompleteMetadata);
            }
            (BranchRef::Branch(name.clone()), Some(oid.clone()))
        }
        BranchHeadState::Detached { oid } => {
            if !identity.object_format.is_valid_oid(oid) {
                return Err(ReviewDomainError::IncompleteMetadata);
            }
            (
                BranchRef::Detached {
                    head_oid: oid.clone(),
                },
                Some(oid.clone()),
            )
        }
        BranchHeadState::Unborn { name } => (BranchRef::Unborn(name.clone()), None),
        BranchHeadState::Unknown => return Err(ReviewDomainError::IncompleteMetadata),
    };

    ReviewContext::new(
        identity.repo_instance_id.clone(),
        identity.worktree_root.clone(),
        identity.repo_common_dir.clone(),
        identity.object_format,
        branch,
        head_oid,
        ReviewScope::WorkingTree,
    )
}

#[derive(Clone, Debug)]
pub(crate) struct ViewedDiffSnapshot {
    pub(crate) repo_instance_id: String,
    pub(crate) context_key: ReviewContextKey,
    pub(crate) file_path: String,
    pub(crate) diff_generation: u64,
    pub(crate) session_epoch: u64,
    pub(crate) target_scope: ReviewTargetScope,
    pub(crate) diff_complete: bool,
    pub(crate) has_hidden_differences: bool,
    pub(crate) fingerprint: ContentFingerprint,
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewVerificationRequest {
    pub(crate) request_id: u64,
    pub(crate) snapshot: ViewedDiffSnapshot,
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewVerificationOutcome {
    pub(crate) request_id: u64,
    pub(crate) repo_instance_id: String,
    pub(crate) context_key: ReviewContextKey,
    pub(crate) file_path: String,
    pub(crate) diff_generation: u64,
    pub(crate) session_epoch: u64,
    pub(crate) verified_fingerprint: ContentFingerprint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotValidationError {
    IncompleteDiffView,
    HiddenDifferencesPresent,
    PartialScopeCannotCertifyGlobal,
    StaleRequest,
    RepoMismatch,
    ContextMismatch,
    StaleDiffGeneration,
    StaleSessionEpoch,
    UncertifiableFingerprint,
    ContentChangedSinceView,
}

pub(crate) fn can_certify_global_review(
    snapshot: &ViewedDiffSnapshot,
) -> Result<(), SnapshotValidationError> {
    if !snapshot.diff_complete {
        return Err(SnapshotValidationError::IncompleteDiffView);
    }
    if snapshot.has_hidden_differences {
        return Err(SnapshotValidationError::HiddenDifferencesPresent);
    }
    if snapshot.target_scope != ReviewTargetScope::CombinedWorkingTree
        || snapshot.fingerprint.target_scope != ReviewTargetScope::CombinedWorkingTree
    {
        return Err(SnapshotValidationError::PartialScopeCannotCertifyGlobal);
    }
    if !snapshot.fingerprint.is_certifiable() {
        return Err(SnapshotValidationError::UncertifiableFingerprint);
    }
    Ok(())
}

/// Pure contract verifying that an asynchronous fingerprint outcome still corresponds to the
/// exact repository, branch/worktree context, diff generation, session epoch, request ID, and
/// content snapshot actually viewed by the developer.
pub(crate) fn validate_verification_outcome(
    session: &ReviewSession,
    current_diff_generation: u64,
    active_request: &ReviewVerificationRequest,
    outcome: &ReviewVerificationOutcome,
) -> Result<(), SnapshotValidationError> {
    let viewed = &active_request.snapshot;
    if outcome.request_id != active_request.request_id {
        return Err(SnapshotValidationError::StaleRequest);
    }
    if viewed.repo_instance_id != session.context().key().repo_instance_id()
        || outcome.repo_instance_id != session.context().key().repo_instance_id()
    {
        return Err(SnapshotValidationError::RepoMismatch);
    }
    if &viewed.context_key != session.context().key()
        || &outcome.context_key != session.context().key()
        || viewed.file_path != outcome.file_path
    {
        return Err(SnapshotValidationError::ContextMismatch);
    }
    if viewed.diff_generation != current_diff_generation
        || outcome.diff_generation != current_diff_generation
    {
        return Err(SnapshotValidationError::StaleDiffGeneration);
    }
    if viewed.session_epoch != session.session_epoch()
        || outcome.session_epoch != session.session_epoch()
    {
        return Err(SnapshotValidationError::StaleSessionEpoch);
    }
    can_certify_global_review(viewed)?;
    if !outcome.verified_fingerprint.is_certifiable() {
        return Err(SnapshotValidationError::UncertifiableFingerprint);
    }
    if !viewed
        .fingerprint
        .matches_reviewed(&outcome.verified_fingerprint)
    {
        return Err(SnapshotValidationError::ContentChangedSinceView);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FingerprintResolutionMode {
    Tier0Preferred,
    VerifyRawWorktree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FingerprintBatchOptions {
    pub(crate) target_scope: ReviewTargetScope,
    pub(crate) resolution_mode: FingerprintResolutionMode,
    pub(crate) max_auto_hash_bytes: u64,
}

impl Default for FingerprintBatchOptions {
    fn default() -> Self {
        Self {
            target_scope: ReviewTargetScope::CombinedWorkingTree,
            resolution_mode: FingerprintResolutionMode::Tier0Preferred,
            max_auto_hash_bytes: MAX_AUTO_HASH_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStatSnapshot {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl FileStatSnapshot {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: {
                use std::os::unix::fs::MetadataExt;
                meta.dev()
            },
            #[cfg(unix)]
            ino: {
                use std::os::unix::fs::MetadataExt;
                meta.ino()
            },
            #[cfg(unix)]
            ctime: {
                use std::os::unix::fs::MetadataExt;
                meta.ctime()
            },
            #[cfg(unix)]
            ctime_nsec: {
                use std::os::unix::fs::MetadataExt;
                meta.ctime_nsec()
            },
        }
    }
}

enum WorktreeEntryKind {
    RegularFile {
        full_path: PathBuf,
        stat: FileStatSnapshot,
    },
    Symlink {
        full_path: PathBuf,
    },
    Directory {
        full_path: PathBuf,
    },
    Missing,
    Disallowed,
}

/// Inspects `rel_path` strictly inside `canon_repo` without following a final symlink.
/// Rejects path traversal, `.git/`, and escaping ancestor symlinks.
fn inspect_contained_worktree_entry(canon_repo: &Path, rel_path: &str) -> WorktreeEntryKind {
    let Ok(rel) = validate_relative_path(rel_path) else {
        return WorktreeEntryKind::Disallowed;
    };
    let comps: Vec<std::ffi::OsString> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();
    let Some((last, parents)) = comps.split_last() else {
        return WorktreeEntryKind::Disallowed;
    };

    let mut current = canon_repo.to_path_buf();
    for seg in parents {
        let next = current.join(seg);
        let Ok(meta) = fs::symlink_metadata(&next) else {
            return WorktreeEntryKind::Missing;
        };
        if meta.file_type().is_symlink() {
            let Ok(canon_next) = fs::canonicalize(&next) else {
                return WorktreeEntryKind::Disallowed;
            };
            if !canon_next.starts_with(canon_repo) {
                return WorktreeEntryKind::Disallowed;
            }
            current = canon_next;
        } else {
            current = next;
        }
    }

    let target = current.join(last);
    let meta = match fs::symlink_metadata(&target) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return WorktreeEntryKind::Missing,
        Err(_) => return WorktreeEntryKind::Disallowed,
    };
    if !target.starts_with(canon_repo) {
        return WorktreeEntryKind::Disallowed;
    }
    if meta.file_type().is_symlink() {
        WorktreeEntryKind::Symlink { full_path: target }
    } else if meta.is_file() {
        WorktreeEntryKind::RegularFile {
            full_path: target,
            stat: FileStatSnapshot::from_metadata(&meta),
        }
    } else if meta.is_dir() {
        WorktreeEntryKind::Directory { full_path: target }
    } else {
        WorktreeEntryKind::Disallowed
    }
}

fn classify_change_kind(file: &WorkingFile) -> ReviewChangeKind {
    if file.is_conflicted() {
        return ReviewChangeKind::Conflicted;
    }
    let x = file.index_status;
    let y = file.worktree_status;
    if x == '?' && y == '?' {
        return ReviewChangeKind::Untracked;
    }
    if x == 'T' || y == 'T' {
        return ReviewChangeKind::TypeChanged;
    }
    if x == 'R' || y == 'R' {
        return ReviewChangeKind::Renamed;
    }
    if x == 'C' || y == 'C' {
        return ReviewChangeKind::Copied;
    }
    if x == 'D' && y == ' ' || y == 'D' && (x == ' ' || x == 'M' || x == 'D') {
        return ReviewChangeKind::Deleted;
    }
    if x == 'A' && (y == ' ' || y == 'M' || y == 'T') {
        return ReviewChangeKind::Added;
    }
    ReviewChangeKind::Modified
}

fn meta_oid_to_option(
    field: &GitMetaField<String>,
    format: GitObjectFormat,
) -> Result<Option<String>, ()> {
    match field {
        GitMetaField::Present(oid) if format.is_valid_oid(oid) => Ok(Some(oid.clone())),
        GitMetaField::Absent => Ok(None),
        _ => Err(()),
    }
}

fn meta_mode_to_option(field: &GitMetaField<u32>) -> Result<Option<u32>, ()> {
    match field {
        GitMetaField::Present(m) => Ok(Some(*m)),
        GitMetaField::Absent => Ok(None),
        GitMetaField::Unknown => Err(()),
    }
}

fn unverifiable_fp(
    file: &WorkingFile,
    scope: ReviewTargetScope,
    change_kind: ReviewChangeKind,
) -> ContentFingerprint {
    ContentFingerprint {
        head_blob_oid: None,
        index_blob_oid: None,
        worktree_content: WorktreeContentIdentity::Unverifiable,
        head_mode: None,
        index_mode: None,
        worktree_mode: None,
        change_kind,
        original_path: file.old_path.clone(),
        target_scope: scope,
    }
}

fn is_submodule_file(file: &WorkingFile) -> bool {
    let sub_flag = file
        .git_meta
        .submodule_state
        .as_deref()
        .is_some_and(|s| s.starts_with('S'));
    let mode_flag = matches!(file.git_meta.head_mode, GitMetaField::Present(0o160000))
        || matches!(file.git_meta.index_mode, GitMetaField::Present(0o160000))
        || matches!(file.git_meta.worktree_mode, GitMetaField::Present(0o160000));
    sub_flag || mode_flag
}

fn is_submodule_clean(file: &WorkingFile) -> bool {
    match file.git_meta.submodule_state.as_deref() {
        Some(state) if state.len() >= 4 => {
            let b = state.as_bytes();
            b[0] == b'S' && b[2] == b'.' && b[3] == b'.'
        }
        _ => false,
    }
}

fn resolve_worktree_mode_from_fs(full_path: &Path) -> Option<u32> {
    let meta = fs::symlink_metadata(full_path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(0o120000);
    }
    if meta.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let exec = (meta.permissions().mode() & 0o111) != 0;
            return Some(if exec { 0o100755 } else { 0o100644 });
        }
        #[cfg(not(unix))]
        {
            return Some(0o100644);
        }
    }
    None
}

fn can_use_stdin_paths_batch(rel_path: &str) -> bool {
    !rel_path
        .bytes()
        .any(|b| matches!(b, b'\n' | b'\r' | b'"' | b'\\'))
}

fn hash_bytes_no_filters_stdin(
    repo_path: &str,
    bytes: &[u8],
    format: GitObjectFormat,
    cancel: Option<&CancelToken>,
) -> Result<String, GitError> {
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .c_locale(true)
        .timeout(HASH_CMD_TIMEOUT)
        .stdin_bytes(bytes.to_vec())
        .args(["hash-object", "--no-filters", "--stdin"]);
    let out = GitExecutor.run_cancellable(&spec, cancel)?.stdout;
    let oid = out.trim();
    if format.is_valid_oid(oid) {
        Ok(oid.to_string())
    } else {
        Err(GitError::Execution {
            exit_code: Some(0),
            message: format!("Invalid OID returned by git hash-object: {oid}"),
        })
    }
}

enum StreamHashOutcome {
    Oid(String),
    TooLarge,
}

/// Streams a single regular file into `git hash-object --no-filters --stdin` using a fixed
/// 64 KB buffer while enforcing `max_bytes` **during** reading (not only before starting) and
/// cooperative `CancelToken` cancellation.
fn hash_file_streaming_bounded(
    repo_path: &str,
    full_path: &Path,
    max_bytes: u64,
    format: GitObjectFormat,
    cancel: Option<&CancelToken>,
) -> Result<StreamHashOutcome, GitError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(GitError::Cancelled);
    }
    let mut file = File::open(full_path).map_err(|e| GitError::Execution {
        exit_code: None,
        message: format!("Could not open file for hashing: {e}"),
    })?;

    let mut cmd = Command::new("git");
    apply_macos_path(&mut cmd);
    cmd.args(["hash-object", "--no-filters", "--stdin"])
        .current_dir(repo_path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| GitError::GitNotAvailable(e.to_string()))?;
    let mut stdin = child.stdin.take();
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut total_read = 0u64;
    let deadline = Instant::now() + HASH_CMD_TIMEOUT;
    let mut exceeded = false;
    let mut cancelled = false;
    let mut timed_out = false;
    let mut write_failed = false;

    loop {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            cancelled = true;
            break;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total_read = total_read.saturating_add(n as u64);
                if total_read > max_bytes {
                    exceeded = true;
                    break;
                }
                if let Some(ref mut sin) = stdin
                    && sin.write_all(&buf[..n]).is_err()
                {
                    write_failed = true;
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                write_failed = true;
                break;
            }
        }
    }
    drop(stdin);

    if cancelled || timed_out || exceeded || write_failed {
        let _ = child.kill();
        let _ = child.wait();
        if cancelled {
            return Err(GitError::Cancelled);
        }
        if timed_out {
            return Err(GitError::Timeout {
                command: "hash-object".to_string(),
                timeout_secs: HASH_CMD_TIMEOUT.as_secs(),
                message: "Timed out streaming file to git hash-object".to_string(),
            });
        }
        if exceeded {
            return Ok(StreamHashOutcome::TooLarge);
        }
        return Err(GitError::Execution {
            exit_code: None,
            message: "Failed streaming file to git hash-object".to_string(),
        });
    }

    let output = child.wait_with_output().map_err(|e| GitError::Execution {
        exit_code: None,
        message: format!("Failed waiting for git hash-object: {e}"),
    })?;
    if !output.status.success() {
        return Err(GitError::Execution {
            exit_code: output.status.code(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let oid = stdout.trim();
    if format.is_valid_oid(oid) {
        Ok(StreamHashOutcome::Oid(oid.to_string()))
    } else {
        Err(GitError::Execution {
            exit_code: Some(0),
            message: format!("Invalid OID returned by git hash-object: {oid}"),
        })
    }
}

#[cfg(unix)]
fn symlink_target_bytes(path: &Path) -> io::Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Ok(fs::read_link(path)?.as_os_str().as_bytes().to_vec())
}

#[cfg(not(unix))]
fn symlink_target_bytes(path: &Path) -> io::Result<Vec<u8>> {
    Ok(fs::read_link(path)?
        .to_string_lossy()
        .into_owned()
        .into_bytes())
}

fn hash_paths_stdin_batch(
    repo_path: &str,
    rel_paths: &[&str],
    format: GitObjectFormat,
    cancel: Option<&CancelToken>,
) -> Result<Vec<String>, GitError> {
    let mut stdin_buf = String::with_capacity(rel_paths.iter().map(|p| p.len() + 1).sum::<usize>());
    for p in rel_paths {
        stdin_buf.push_str(p);
        stdin_buf.push('\n');
    }
    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(repo_path)
        .c_locale(true)
        .timeout(HASH_CMD_TIMEOUT)
        .stdin_bytes(stdin_buf.into_bytes())
        .args(["hash-object", "--no-filters", "--stdin-paths"]);
    let out = GitExecutor.run_cancellable(&spec, cancel)?.stdout;
    let oids: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if oids.len() != rel_paths.len() || !oids.iter().all(|o| format.is_valid_oid(o)) {
        return Err(GitError::Execution {
            exit_code: Some(0),
            message: format!(
                "git hash-object batch mismatch: expected {} valid OIDs, got {}",
                rel_paths.len(),
                oids.len()
            ),
        });
    }
    Ok(oids)
}

struct PendingRegularHash<'a> {
    rel_path: &'a str,
    full_path: PathBuf,
    before_stat: FileStatSnapshot,
    base_fp: ContentFingerprint,
}

/// Computes `ContentFingerprint` values strictly on demand for `target_paths`.
/// Never invokes `-w` and always passes `--no-filters` so external Git clean filters are never
/// executed by fingerprinting.
pub(crate) fn compute_file_fingerprints(
    identity: &RepoIdentity,
    summary: &WorkingSummary,
    target_paths: &[&str],
    opts: FingerprintBatchOptions,
    cancel: Option<&CancelToken>,
) -> Result<HashMap<String, ContentFingerprint>, GitError> {
    compute_file_fingerprints_inner(identity, summary, target_paths, opts, cancel, || {})
}

#[cfg(test)]
pub(crate) fn compute_file_fingerprints_with_hook(
    identity: &RepoIdentity,
    summary: &WorkingSummary,
    target_paths: &[&str],
    opts: FingerprintBatchOptions,
    cancel: Option<&CancelToken>,
    after_hash_before_restat: impl FnOnce(),
) -> Result<HashMap<String, ContentFingerprint>, GitError> {
    compute_file_fingerprints_inner(
        identity,
        summary,
        target_paths,
        opts,
        cancel,
        after_hash_before_restat,
    )
}

fn compute_file_fingerprints_inner(
    identity: &RepoIdentity,
    summary: &WorkingSummary,
    target_paths: &[&str],
    opts: FingerprintBatchOptions,
    cancel: Option<&CancelToken>,
    after_hash_before_restat: impl FnOnce(),
) -> Result<HashMap<String, ContentFingerprint>, GitError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(GitError::Cancelled);
    }

    let mut result = HashMap::with_capacity(target_paths.len());
    if target_paths.is_empty() {
        return Ok(result);
    }

    let file_map: HashMap<&str, &WorkingFile> =
        summary.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let canon_repo = PathBuf::from(&identity.worktree_root);
    let mut seen = HashSet::with_capacity(target_paths.len());
    let mut batch_pending: Vec<PendingRegularHash<'_>> = Vec::new();
    let mut stream_pending: Vec<PendingRegularHash<'_>> = Vec::new();

    for &rel_path in target_paths {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }
        if !seen.insert(rel_path) {
            continue;
        }
        let Some(&file) = file_map.get(rel_path) else {
            continue;
        };
        if validate_relative_path(rel_path).is_err() {
            result.insert(
                rel_path.to_string(),
                unverifiable_fp(file, opts.target_scope, ReviewChangeKind::Unverifiable),
            );
            continue;
        }

        let change_kind = classify_change_kind(file);
        if file.is_conflicted() {
            result.insert(
                rel_path.to_string(),
                unverifiable_fp(file, opts.target_scope, ReviewChangeKind::Conflicted),
            );
            continue;
        }

        let (Ok(head_blob_oid), Ok(index_blob_oid), Ok(head_mode), Ok(index_mode)) = (
            meta_oid_to_option(&file.git_meta.head_oid, identity.object_format),
            meta_oid_to_option(&file.git_meta.index_oid, identity.object_format),
            meta_mode_to_option(&file.git_meta.head_mode),
            meta_mode_to_option(&file.git_meta.index_mode),
        ) else {
            result.insert(
                rel_path.to_string(),
                unverifiable_fp(file, opts.target_scope, ReviewChangeKind::Unverifiable),
            );
            continue;
        };

        let is_untracked = file.index_status == '?' && file.worktree_status == '?';
        let worktree_mode_meta = match &file.git_meta.worktree_mode {
            GitMetaField::Present(m) => Some(*m),
            GitMetaField::Absent => None,
            GitMetaField::Unknown if is_untracked => None,
            GitMetaField::Unknown => {
                result.insert(
                    rel_path.to_string(),
                    unverifiable_fp(file, opts.target_scope, ReviewChangeKind::Unverifiable),
                );
                continue;
            }
        };

        let base_fp = ContentFingerprint {
            head_blob_oid,
            index_blob_oid: index_blob_oid.clone(),
            worktree_content: WorktreeContentIdentity::Unverifiable,
            head_mode,
            index_mode,
            worktree_mode: worktree_mode_meta,
            change_kind,
            original_path: file.old_path.clone(),
            target_scope: opts.target_scope,
        };

        // Submodules: never hash directory as regular file.
        if is_submodule_file(file) {
            let mut fp = base_fp;
            if is_submodule_clean(file)
                && let WorktreeEntryKind::Directory { full_path } =
                    inspect_contained_worktree_entry(&canon_repo, rel_path)
            {
                let spec = GitCommandSpec::new(GitOpKind::Read)
                    .in_repo(&full_path)
                    .c_locale(true)
                    .timeout(Duration::from_secs(5))
                    .args(["rev-parse", "--verify", "HEAD"]);
                if let Ok(out) = GitExecutor.run_cancellable(&spec, cancel) {
                    let oid = out.stdout.trim();
                    if identity.object_format.is_valid_oid(oid) {
                        fp.worktree_content =
                            WorktreeContentIdentity::SubmoduleCommitOid(oid.to_string());
                    }
                }
            }
            result.insert(rel_path.to_string(), fp);
            continue;
        }

        // Deleted in working tree (Tier 0: 0 extra Git spawns).
        let deleted_in_worktree = matches!(file.git_meta.worktree_mode, GitMetaField::Absent)
            || file.worktree_status == 'D'
            || (file.index_status == 'D' && file.worktree_status == ' ');
        if deleted_in_worktree {
            let mut fp = base_fp;
            fp.worktree_mode = None;
            fp.worktree_content = WorktreeContentIdentity::Absent;
            result.insert(rel_path.to_string(), fp);
            continue;
        }

        // Staged-only under Tier0Preferred: reuse Git index OID (0 extra spawns, 0 disk I/O).
        if file.worktree_status == ' '
            && file.is_staged()
            && opts.resolution_mode == FingerprintResolutionMode::Tier0Preferred
        {
            let mut fp = base_fp;
            fp.worktree_content = match index_blob_oid {
                Some(oid) => WorktreeContentIdentity::GitIndexOid(oid),
                None => WorktreeContentIdentity::Unverifiable,
            };
            result.insert(rel_path.to_string(), fp);
            continue;
        }

        // Tier 1: inspect contained working-tree entry without escaping repo.
        match inspect_contained_worktree_entry(&canon_repo, rel_path) {
            WorktreeEntryKind::Symlink { full_path } => {
                let mut fp = base_fp;
                fp.worktree_mode = Some(0o120000);
                if let Ok(target_bytes) = symlink_target_bytes(&full_path)
                    && (target_bytes.len() as u64) <= opts.max_auto_hash_bytes
                {
                    match hash_bytes_no_filters_stdin(
                        &identity.worktree_root,
                        &target_bytes,
                        identity.object_format,
                        cancel,
                    ) {
                        Ok(oid) => {
                            fp.worktree_content = WorktreeContentIdentity::SymlinkTargetOid(oid);
                        }
                        Err(GitError::Cancelled) => return Err(GitError::Cancelled),
                        Err(_) => {
                            fp.worktree_content = WorktreeContentIdentity::Unverifiable;
                        }
                    }
                }
                result.insert(rel_path.to_string(), fp);
            }
            WorktreeEntryKind::RegularFile { full_path, stat } => {
                let mut fp = base_fp;
                if is_untracked {
                    fp.worktree_mode = resolve_worktree_mode_from_fs(&full_path);
                }
                if stat.len > opts.max_auto_hash_bytes {
                    fp.worktree_content = WorktreeContentIdentity::Unverifiable;
                    result.insert(rel_path.to_string(), fp);
                    continue;
                }
                let pending = PendingRegularHash {
                    rel_path,
                    full_path,
                    before_stat: stat,
                    base_fp: fp,
                };
                if can_use_stdin_paths_batch(rel_path) {
                    batch_pending.push(pending);
                } else {
                    stream_pending.push(pending);
                }
            }
            WorktreeEntryKind::Missing
            | WorktreeEntryKind::Directory { .. }
            | WorktreeEntryKind::Disallowed => {
                result.insert(rel_path.to_string(), base_fp);
            }
        }
    }

    // Process batched normal paths with `git hash-object --no-filters --stdin-paths`.
    let mut hook_opt = Some(after_hash_before_restat);
    let mut start = 0usize;
    while start < batch_pending.len() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }
        let mut end = start;
        let mut stdin_bytes = 0usize;
        while end < batch_pending.len() && (end - start) < HASH_BATCH_MAX_PATHS {
            let next_bytes = batch_pending[end].rel_path.len() + 1;
            if end > start && stdin_bytes + next_bytes > HASH_BATCH_MAX_STDIN_BYTES {
                break;
            }
            stdin_bytes += next_bytes;
            end += 1;
        }
        let chunk = &batch_pending[start..end];
        let paths: Vec<&str> = chunk.iter().map(|p| p.rel_path).collect();

        let oids_res = hash_paths_stdin_batch(
            &identity.worktree_root,
            &paths,
            identity.object_format,
            cancel,
        );
        if let Some(hook) = hook_opt.take() {
            hook();
        }
        match oids_res {
            Ok(oids) => {
                for (item, oid) in chunk.iter().zip(oids) {
                    let mut fp = item.base_fp.clone();
                    let still_same = fs::symlink_metadata(&item.full_path)
                        .ok()
                        .filter(|m| m.is_file() && !m.file_type().is_symlink())
                        .is_some_and(|m| {
                            let after = FileStatSnapshot::from_metadata(&m);
                            after == item.before_stat && after.len <= opts.max_auto_hash_bytes
                        });
                    if still_same {
                        fp.worktree_content = WorktreeContentIdentity::RawBlobOid(oid);
                    }
                    result.insert(item.rel_path.to_string(), fp);
                }
            }
            Err(GitError::Cancelled) => return Err(GitError::Cancelled),
            Err(_) => {
                // Safe per-file fallback if a batch fails (e.g., one file removed mid-batch).
                for item in chunk {
                    if cancel.is_some_and(CancelToken::is_cancelled) {
                        return Err(GitError::Cancelled);
                    }
                    let mut fp = item.base_fp.clone();
                    if let Ok(StreamHashOutcome::Oid(oid)) = hash_file_streaming_bounded(
                        &identity.worktree_root,
                        &item.full_path,
                        opts.max_auto_hash_bytes,
                        identity.object_format,
                        cancel,
                    ) {
                        let still_same = fs::symlink_metadata(&item.full_path)
                            .ok()
                            .filter(|m| m.is_file() && !m.file_type().is_symlink())
                            .is_some_and(|m| {
                                let after = FileStatSnapshot::from_metadata(&m);
                                after == item.before_stat && after.len <= opts.max_auto_hash_bytes
                            });
                        if still_same {
                            fp.worktree_content = WorktreeContentIdentity::RawBlobOid(oid);
                        }
                    }
                    result.insert(item.rel_path.to_string(), fp);
                }
            }
        }
        start = end;
    }

    // Process special paths (newline / quote / backslash) via bounded streaming stdin.
    for item in stream_pending {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::Cancelled);
        }
        let mut fp = item.base_fp;
        let outcome = hash_file_streaming_bounded(
            &identity.worktree_root,
            &item.full_path,
            opts.max_auto_hash_bytes,
            identity.object_format,
            cancel,
        );
        if let Some(hook) = hook_opt.take() {
            hook();
        }
        match outcome {
            Ok(StreamHashOutcome::Oid(oid)) => {
                let still_same = fs::symlink_metadata(&item.full_path)
                    .ok()
                    .filter(|m| m.is_file() && !m.file_type().is_symlink())
                    .is_some_and(|m| {
                        let after = FileStatSnapshot::from_metadata(&m);
                        after == item.before_stat && after.len <= opts.max_auto_hash_bytes
                    });
                if still_same {
                    fp.worktree_content = WorktreeContentIdentity::RawBlobOid(oid);
                }
            }
            Ok(StreamHashOutcome::TooLarge) => {
                fp.worktree_content = WorktreeContentIdentity::Unverifiable;
            }
            Err(GitError::Cancelled) => return Err(GitError::Cancelled),
            Err(_) => {
                fp.worktree_content = WorktreeContentIdentity::Unverifiable;
            }
        }
        result.insert(item.rel_path.to_string(), fp);
    }

    Ok(result)
}
