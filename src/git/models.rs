use crate::git::paths::FileFingerprint;
use crate::i18n::t;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BranchHeadState {
    Branch {
        name: String,
        oid: String,
    },
    Detached {
        oid: String,
    },
    Unborn {
        name: String,
    },
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GitMetaField<T> {
    Present(T),
    Absent,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkingFileGitMeta {
    pub submodule_state: Option<String>,
    pub head_mode: GitMetaField<u32>,
    pub index_mode: GitMetaField<u32>,
    pub worktree_mode: GitMetaField<u32>,
    pub head_oid: GitMetaField<String>,
    pub index_oid: GitMetaField<String>,
    pub rename_copy_score: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingFile {
    pub status: String,
    pub path: String,
    pub old_path: Option<String>,
    pub index_status: char,
    pub worktree_status: char,
    #[cfg_attr(not(test), allow(dead_code))]
    pub git_meta: WorkingFileGitMeta,
}

impl WorkingFile {
    pub fn is_staged(&self) -> bool {
        self.index_status != ' ' && self.index_status != '?' && self.index_status != '!'
    }

    pub fn is_unstaged(&self) -> bool {
        self.worktree_status != ' ' && self.worktree_status != '!'
    }

    pub fn staged_status_label(&self) -> String {
        self.index_status.to_string()
    }

    pub fn unstaged_status_label(&self) -> String {
        if self.index_status == '?' && self.worktree_status == '?' {
            "??".to_string()
        } else {
            self.worktree_status.to_string()
        }
    }

    pub fn is_conflicted(&self) -> bool {
        self.index_status == 'U'
            || self.worktree_status == 'U'
            || (self.index_status == 'A' && self.worktree_status == 'A')
            || (self.index_status == 'D' && self.worktree_status == 'D')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOperationKind {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl MergeOperationKind {
    pub fn label(self) -> &'static str {
        match self {
            MergeOperationKind::Merge => t("Merge en curso", "Merge in progress"),
            MergeOperationKind::Rebase => t("Rebase en curso", "Rebase in progress"),
            MergeOperationKind::CherryPick => t("Cherry-pick en curso", "Cherry-pick in progress"),
            MergeOperationKind::Revert => t("Revert en curso", "Revert in progress"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoMergeState {
    pub operation: Option<MergeOperationKind>,
    pub source_label: Option<String>,
    pub default_merge_msg: Option<String>,
    pub conflicted_files: Vec<WorkingFile>,
    pub squash_pending: bool,
}

impl RepoMergeState {
    pub fn is_active(&self) -> bool {
        self.operation.is_some() || !self.conflicted_files.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteModifyResolution {
    KeepOurs,
    KeepTheirs,
    DeleteFile,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchSyncStatus {
    pub branch: String,
    pub upstream: Option<String>,
    pub default_remote: Option<String>,
    pub default_remote_url: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

impl BranchSyncStatus {
    pub fn has_remote(&self) -> bool {
        self.upstream.is_some() || self.default_remote.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullOutcome {
    Pulled { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CherryPickOutcome {
    Applied { message: String },
    Conflicts { message: String },
}

#[derive(Clone, Debug)]
pub struct UntrackedFile {
    pub path: String,
    pub content: String,
    pub too_large: bool,
    pub is_binary: bool,
    pub skipped_limit: bool,
    pub read_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffFileStat {
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
    pub is_binary: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WorkingSummary {
    pub files: Vec<WorkingFile>,
    pub branch: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub head_oid: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub branch_state: BranchHeadState,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub unstaged_stats: std::collections::HashMap<String, DiffFileStat>,
    pub staged_stats: std::collections::HashMap<String, DiffFileStat>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct WorkingDiff {
    pub files: Vec<WorkingFile>,
    pub unstaged_diff: String,
    pub staged_diff: String,
    pub untracked_files: Vec<UntrackedFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ResetMode::Soft => t("Suave (--soft)", "Soft (--soft)"),
            ResetMode::Mixed => t("Pendientes (--mixed)", "Unstaged (--mixed)"),
            ResetMode::Hard => t("Completo (--hard)", "Hard (--hard)"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogCommit {
    pub full_hash: String,
    pub short_hash: String,
    pub subject: String,
    pub body: String,
    pub author_name: String,
    pub author_email: String,
    pub date_relative: String,
    pub date_iso: String,
    pub refs: Vec<String>,
    pub parents: Vec<String>,
    pub is_head: bool,
    pub is_merge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBranchScope {
    All,
    LocalOnly,
    CurrentOnly,
}

impl GraphBranchScope {
    pub fn label(self) -> &'static str {
        match self {
            GraphBranchScope::All => t("Todas las ramas", "All branches"),
            GraphBranchScope::LocalOnly => t("Solo locales", "Local only"),
            GraphBranchScope::CurrentOnly => t("Rama actual", "Current branch"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFileChange {
    pub status: String,
    pub path: String,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct CommitDetails {
    pub files: Vec<CommitFileChange>,
    pub diff_raw: String,
    pub on_remote_branches: Vec<String>,
    pub remote_check_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    pub reference: String,
    pub message: String,
    pub date_relative: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalBranchInfo {
    pub name: String,
    pub is_current: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub upstream_gone: bool,
    pub short_hash: String,
    pub subject: String,
    pub date_relative: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranchInfo {
    pub full_name: String,
    pub remote: String,
    pub branch: String,
    pub short_hash: String,
    pub subject: String,
    pub date_relative: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagInfo {
    pub name: String,
    pub short_hash: String,
    pub full_hash: String,
    pub subject: String,
    pub date_relative: String,
    pub is_annotated: bool,
    pub annotation: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}

impl RemoteEntry {
    pub fn protocol_badge(&self) -> &'static str {
        let u = self.fetch_url.trim();
        let low = u.to_ascii_lowercase();
        if low.starts_with("https://") {
            "HTTPS"
        } else if low.starts_with("http://") {
            "HTTP"
        } else if low.starts_with("ssh://")
            || (u.contains(':') && !u.contains("://") && u.contains('@'))
        {
            "SSH"
        } else if low.starts_with("git://") {
            "GIT"
        } else {
            "LOCAL"
        }
    }

    pub fn has_custom_push_url(&self) -> bool {
        let p = self.push_url.trim();
        !p.is_empty() && p != self.fetch_url.trim()
    }
}

#[derive(Clone, Debug, Default)]
pub struct BranchCatalog {
    pub local: Vec<LocalBranchInfo>,
    pub remote: Vec<RemoteBranchInfo>,
    pub remotes: Vec<String>,
    pub remote_entries: Vec<RemoteEntry>,
    pub tags: Vec<TagInfo>,
}

#[derive(Clone, Debug)]
pub struct RemoteActionError {
    pub message: String,
    pub fallback_command: String,
    pub is_auth_or_timeout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVerTag {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub has_v_prefix: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictResolveError {
    InvalidPath(String),
    ExternalModification {
        current_fingerprint: FileFingerprint,
    },
    WriteFailed(String),
    StageFailedAfterWrite {
        stage_error: String,
        new_fingerprint: Option<FileFingerprint>,
    },
}

impl std::fmt::Display for ConflictResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConflictResolveError::InvalidPath(msg) => write!(f, "{msg}"),
            ConflictResolveError::ExternalModification { .. } => write!(
                f,
                "{}",
                t(
                    "El archivo fue modificado externamente desde que se abrió. Pulsa 'Recargar' para ver los cambios del disco, o vuelve a pulsar 'Guardar' para sobrescribirlo con tus decisiones.",
                    "The file was modified externally after it was opened. Click 'Reload' to inspect disk changes, or click 'Save' again to overwrite with your choices.",
                )
            ),
            ConflictResolveError::WriteFailed(msg) => write!(f, "{msg}"),
            ConflictResolveError::StageFailedAfterWrite { stage_error, .. } => write!(
                f,
                "{}: {stage_error}",
                t(
                    "El archivo se guardó en disco correctamente, pero falló 'git add'. Tus ediciones siguen en memoria; puedes reintentar",
                    "The file was written to disk successfully, but 'git add' failed. Your edits remain in memory; you can retry",
                )
            ),
        }
    }
}
