use std::collections::HashMap;

pub(crate) const REVIEW_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GitObjectFormat {
    Sha1,
    Sha256,
}

impl GitObjectFormat {
    pub(crate) fn oid_hex_len(self) -> usize {
        match self {
            GitObjectFormat::Sha1 => 40,
            GitObjectFormat::Sha256 => 64,
        }
    }

    pub(crate) fn is_valid_oid(self, oid: &str) -> bool {
        oid.len() == self.oid_hex_len() && oid.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewScope {
    WorkingTree,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BranchRef {
    Branch(String),
    Detached { head_oid: String },
    Unborn(String),
}

impl BranchRef {
    pub(crate) fn branch_key(&self) -> String {
        match self {
            BranchRef::Branch(name) => format!("branch:{name}"),
            BranchRef::Detached { head_oid } => format!("detached:{head_oid}"),
            BranchRef::Unborn(name) => format!("unborn:{name}"),
        }
    }

    pub(crate) fn from_branch_key(branch_key: &str) -> Result<Self, ReviewDomainError> {
        if let Some(name) = branch_key.strip_prefix("branch:") {
            if name.trim().is_empty() {
                return Err(ReviewDomainError::InvalidBranchKey);
            }
            Ok(BranchRef::Branch(name.to_string()))
        } else if let Some(oid) = branch_key.strip_prefix("detached:") {
            if oid.trim().is_empty() {
                return Err(ReviewDomainError::InvalidBranchKey);
            }
            Ok(BranchRef::Detached {
                head_oid: oid.to_string(),
            })
        } else if let Some(name) = branch_key.strip_prefix("unborn:") {
            if name.trim().is_empty() {
                return Err(ReviewDomainError::InvalidBranchKey);
            }
            Ok(BranchRef::Unborn(name.to_string()))
        } else {
            Err(ReviewDomainError::InvalidBranchKey)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ReviewContextKey {
    repo_instance_id: String,
    worktree_root: String,
    branch_key: String,
}

impl ReviewContextKey {
    pub(crate) fn new(
        repo_instance_id: String,
        worktree_root: String,
        branch: &BranchRef,
    ) -> Result<Self, ReviewDomainError> {
        if repo_instance_id.trim().is_empty() {
            return Err(ReviewDomainError::EmptyRepoInstanceId);
        }
        if worktree_root.trim().is_empty() {
            return Err(ReviewDomainError::EmptyWorktreeRoot);
        }
        Ok(Self {
            repo_instance_id,
            worktree_root,
            branch_key: branch.branch_key(),
        })
    }

    pub(crate) fn repo_instance_id(&self) -> &str {
        &self.repo_instance_id
    }

    pub(crate) fn worktree_root(&self) -> &str {
        &self.worktree_root
    }

    pub(crate) fn branch_key(&self) -> &str {
        &self.branch_key
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewContext {
    key: ReviewContextKey,
    repo_common_dir: String,
    object_format: GitObjectFormat,
    branch: BranchRef,
    head_oid: Option<String>,
    scope: ReviewScope,
}

impl ReviewContext {
    pub(crate) fn new(
        repo_instance_id: String,
        worktree_root: String,
        repo_common_dir: String,
        object_format: GitObjectFormat,
        branch: BranchRef,
        head_oid: Option<String>,
        scope: ReviewScope,
    ) -> Result<Self, ReviewDomainError> {
        if repo_common_dir.trim().is_empty() {
            return Err(ReviewDomainError::EmptyRepoCommonDir);
        }
        match &branch {
            BranchRef::Branch(name) | BranchRef::Unborn(name) if name.trim().is_empty() => {
                return Err(ReviewDomainError::EmptyBranchIdentifier);
            }
            BranchRef::Detached { head_oid: det_oid } if det_oid.trim().is_empty() => {
                return Err(ReviewDomainError::EmptyBranchIdentifier);
            }
            BranchRef::Unborn(_) if head_oid.is_some() => {
                return Err(ReviewDomainError::InconsistentHeadOid);
            }
            BranchRef::Detached { head_oid: det_oid }
                if head_oid.as_deref() != Some(det_oid.as_str()) =>
            {
                return Err(ReviewDomainError::InconsistentHeadOid);
            }
            _ => {}
        }
        let key = ReviewContextKey::new(repo_instance_id, worktree_root, &branch)?;
        Ok(Self {
            key,
            repo_common_dir,
            object_format,
            branch,
            head_oid,
            scope,
        })
    }

    pub(crate) fn key(&self) -> &ReviewContextKey {
        &self.key
    }

    pub(crate) fn repo_common_dir(&self) -> &str {
        &self.repo_common_dir
    }

    pub(crate) fn object_format(&self) -> GitObjectFormat {
        self.object_format
    }

    pub(crate) fn branch(&self) -> &BranchRef {
        &self.branch
    }

    pub(crate) fn head_oid(&self) -> Option<&str> {
        self.head_oid.as_deref()
    }

    pub(crate) fn scope(&self) -> ReviewScope {
        self.scope
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReviewTargetScope {
    CombinedWorkingTree,
    StagedOnly,
    UnstagedOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReviewChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    TypeChanged,
    Conflicted,
    Unverifiable,
}

impl ReviewChangeKind {
    pub(crate) fn is_certifiable(self) -> bool {
        !matches!(self, Self::Conflicted | Self::Unverifiable)
    }

    fn is_compatible_for_stage_toggle(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::Untracked, Self::Added) | (Self::Added, Self::Untracked)
            )
    }
}

/// Typed representation of the working-tree content so distinct representations
/// (e.g. Git index/normalized OID vs raw `--no-filters` bytes) can never be equated
/// implicitly as `Reviewed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorktreeContentIdentity {
    Absent,
    GitIndexOid(String),
    RawBlobOid(String),
    SymlinkTargetOid(String),
    SubmoduleCommitOid(String),
    Unverifiable,
}

/// Effective identity of a reviewed file change.
/// Includes HEAD, index, and typed working-tree identity/modes plus change kind,
/// original path, and scope so independent index mutations (e.g. `git add -p`),
/// clean filters, or `core.autocrlf` mismatches never produce false `Reviewed` states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContentFingerprint {
    pub(crate) head_blob_oid: Option<String>,
    pub(crate) index_blob_oid: Option<String>,
    pub(crate) worktree_content: WorktreeContentIdentity,
    pub(crate) head_mode: Option<u32>,
    pub(crate) index_mode: Option<u32>,
    pub(crate) worktree_mode: Option<u32>,
    pub(crate) change_kind: ReviewChangeKind,
    pub(crate) original_path: Option<String>,
    pub(crate) target_scope: ReviewTargetScope,
}

impl ContentFingerprint {
    pub(crate) fn is_certifiable(&self) -> bool {
        if !self.change_kind.is_certifiable()
            || matches!(self.worktree_content, WorktreeContentIdentity::Unverifiable)
        {
            return false;
        }
        if matches!(
            self.change_kind,
            ReviewChangeKind::Renamed | ReviewChangeKind::Copied
        ) && self.original_path.as_deref().is_none_or(str::is_empty)
        {
            return false;
        }
        true
    }

    /// Returns `true` when the index does not diverge independently from both HEAD and worktree.
    pub(crate) fn is_unsplit(&self) -> bool {
        let index_matches_head =
            self.index_blob_oid == self.head_blob_oid && self.index_mode == self.head_mode;
        let index_matches_worktree = match &self.worktree_content {
            WorktreeContentIdentity::Absent => {
                self.index_blob_oid.is_none()
                    && self.index_mode.is_none()
                    && self.worktree_mode.is_none()
            }
            WorktreeContentIdentity::GitIndexOid(oid)
            | WorktreeContentIdentity::RawBlobOid(oid)
            | WorktreeContentIdentity::SymlinkTargetOid(oid)
            | WorktreeContentIdentity::SubmoduleCommitOid(oid) => {
                self.index_blob_oid.as_deref() == Some(oid.as_str())
                    && self.index_mode == self.worktree_mode
            }
            WorktreeContentIdentity::Unverifiable => false,
        };
        index_matches_head || index_matches_worktree
    }

    /// Conservative equivalence check for preserving `Reviewed`:
    /// - Both fingerprints must be certifiable and share the exact same `target_scope`,
    ///   `original_path`, `head_blob_oid`, `head_mode`, `worktree_mode`, and typed
    ///   `worktree_content` (`GitIndexOid` is never equated with `RawBlobOid`).
    /// - If index OID/mode matches exactly, `change_kind` must also match.
    /// - Pure stage/unstage toggles preserve `Reviewed` only when both states are unsplit,
    ///   `target_scope == CombinedWorkingTree`, and `change_kind` is compatible
    ///   (`Modified`, `Deleted`, or `Untracked <-> Added`).
    /// - Any uncertainty, filter transformation, or split-index transition resolves to `false`.
    pub(crate) fn matches_reviewed(&self, current: &Self) -> bool {
        if !self.is_certifiable() || !current.is_certifiable() {
            return false;
        }
        if self.target_scope != current.target_scope || self.original_path != current.original_path
        {
            return false;
        }
        if self.head_blob_oid != current.head_blob_oid || self.head_mode != current.head_mode {
            return false;
        }
        if self.worktree_mode != current.worktree_mode
            || self.worktree_content != current.worktree_content
        {
            return false;
        }
        if self.index_blob_oid == current.index_blob_oid && self.index_mode == current.index_mode {
            return self.change_kind == current.change_kind;
        }
        self.target_scope == ReviewTargetScope::CombinedWorkingTree
            && self.is_unsplit()
            && current.is_unsplit()
            && self
                .change_kind
                .is_compatible_for_stage_toggle(current.change_kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReviewFileStatus {
    Pending,
    Reviewed,
    Outdated,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewedFileEntry {
    pub(crate) file_path: String,
    pub(crate) fingerprint: ContentFingerprint,
    pub(crate) reviewed_at: i64,
    pub(crate) last_verified_at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewProgress {
    pub(crate) total: usize,
    pub(crate) reviewed: usize,
    pub(crate) outdated: usize,
    pub(crate) pending: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReconcileSummary {
    pub(crate) pruned_paths: Vec<String>,
    pub(crate) progress: ReviewProgress,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewDomainError {
    EmptyRepoInstanceId,
    EmptyWorktreeRoot,
    EmptyRepoCommonDir,
    EmptyBranchIdentifier,
    InconsistentHeadOid,
    IncompleteMetadata,
    InvalidBranchKey,
    InvalidFilePath,
    UncertifiableFingerprint,
    UnsupportedSchemaVersion { found: u32, supported: u32 },
    StaleEpoch { expected: u64, received: u64 },
    ViewedSnapshotMismatch,
}

pub(crate) fn is_valid_review_rel_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') || path.contains('\\') || path.starts_with('/') {
        return false;
    }
    let mut segments = 0usize;
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.eq_ignore_ascii_case(".git") {
            return false;
        }
        segments += 1;
    }
    segments > 0
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewSession {
    schema_version: u32,
    context: ReviewContext,
    session_epoch: u64,
    entries: HashMap<String, ReviewedFileEntry>,
    updated_at: i64,
}

impl ReviewSession {
    pub(crate) fn new(context: ReviewContext, now: i64) -> Self {
        Self {
            schema_version: REVIEW_SCHEMA_VERSION,
            context,
            session_epoch: 1,
            entries: HashMap::new(),
            updated_at: now,
        }
    }

    pub(crate) fn from_persisted(
        schema_version: u32,
        context: ReviewContext,
        session_epoch: u64,
        entries: HashMap<String, ReviewedFileEntry>,
        updated_at: i64,
    ) -> Result<Self, ReviewDomainError> {
        if schema_version != REVIEW_SCHEMA_VERSION {
            return Err(ReviewDomainError::UnsupportedSchemaVersion {
                found: schema_version,
                supported: REVIEW_SCHEMA_VERSION,
            });
        }
        if session_epoch < 1 {
            return Err(ReviewDomainError::StaleEpoch {
                expected: 1,
                received: session_epoch,
            });
        }
        for (key, entry) in &entries {
            if key != &entry.file_path || !is_valid_review_rel_path(&entry.file_path) {
                return Err(ReviewDomainError::InvalidFilePath);
            }
            if let Some(orig) = entry.fingerprint.original_path.as_deref()
                && !is_valid_review_rel_path(orig)
            {
                return Err(ReviewDomainError::InvalidFilePath);
            }
            if !entry.fingerprint.is_certifiable() {
                return Err(ReviewDomainError::UncertifiableFingerprint);
            }
        }
        Ok(Self {
            schema_version,
            context,
            session_epoch,
            entries,
            updated_at,
        })
    }

    pub(crate) fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub(crate) fn context(&self) -> &ReviewContext {
        &self.context
    }

    pub(crate) fn session_epoch(&self) -> u64 {
        self.session_epoch
    }

    pub(crate) fn updated_at(&self) -> i64 {
        self.updated_at
    }

    pub(crate) fn entry(&self, file_path: &str) -> Option<&ReviewedFileEntry> {
        self.entries.get(file_path)
    }

    pub(crate) fn entries(&self) -> &HashMap<String, ReviewedFileEntry> {
        &self.entries
    }

    /// Marks a file as reviewed only when:
    /// - `expected_epoch` matches the current `session_epoch` (rejects pre-reset tasks),
    /// - `file_path` is a valid normalized relative path,
    /// - both `viewed_fingerprint` and `verified_fingerprint` are certifiable, and
    /// - `verified_fingerprint` matches `viewed_fingerprint` (prevents marking unseen external edits).
    pub(crate) fn mark_reviewed(
        &mut self,
        file_path: &str,
        viewed_fingerprint: &ContentFingerprint,
        verified_fingerprint: ContentFingerprint,
        expected_epoch: u64,
        now: i64,
    ) -> Result<(), ReviewDomainError> {
        if expected_epoch != self.session_epoch {
            return Err(ReviewDomainError::StaleEpoch {
                expected: self.session_epoch,
                received: expected_epoch,
            });
        }
        if !is_valid_review_rel_path(file_path) {
            return Err(ReviewDomainError::InvalidFilePath);
        }
        if !viewed_fingerprint.is_certifiable() || !verified_fingerprint.is_certifiable() {
            return Err(ReviewDomainError::UncertifiableFingerprint);
        }
        if !viewed_fingerprint.matches_reviewed(&verified_fingerprint) {
            return Err(ReviewDomainError::ViewedSnapshotMismatch);
        }
        self.entries.insert(
            file_path.to_string(),
            ReviewedFileEntry {
                file_path: file_path.to_string(),
                fingerprint: verified_fingerprint,
                reviewed_at: now,
                last_verified_at: now,
            },
        );
        self.updated_at = now;
        Ok(())
    }

    pub(crate) fn unmark_file(&mut self, file_path: &str, now: i64) -> bool {
        if self.entries.remove(file_path).is_some() {
            self.updated_at = now;
            true
        } else {
            false
        }
    }

    pub(crate) fn reset(&mut self, now: i64) {
        self.entries.clear();
        self.session_epoch = self.session_epoch.saturating_add(1);
        self.updated_at = now;
    }

    pub(crate) fn status_for(
        &self,
        file_path: &str,
        current: Option<&ContentFingerprint>,
    ) -> ReviewFileStatus {
        let Some(entry) = self.entries.get(file_path) else {
            return ReviewFileStatus::Pending;
        };
        let Some(curr_fp) = current else {
            return ReviewFileStatus::Outdated;
        };
        if entry.fingerprint.matches_reviewed(curr_fp) {
            ReviewFileStatus::Reviewed
        } else {
            ReviewFileStatus::Outdated
        }
    }

    /// Reconciles stored review entries against the live working tree:
    /// - Updates `head_oid` only for named branches (preserving Detached/Unborn invariants).
    /// - Prunes files that no longer appear in `current_files`.
    /// - Updates `last_verified_at` for entries that remain `Reviewed`.
    pub(crate) fn reconcile_working_tree(
        &mut self,
        new_head_oid: Option<String>,
        current_files: &HashMap<String, Option<ContentFingerprint>>,
        now: i64,
    ) -> ReconcileSummary {
        if matches!(self.context.branch, BranchRef::Branch(_)) {
            self.context.head_oid = new_head_oid;
        }

        let mut pruned_paths = Vec::new();
        self.entries.retain(|path, _| {
            let keep = current_files.contains_key(path);
            if !keep {
                pruned_paths.push(path.clone());
            }
            keep
        });
        pruned_paths.sort();

        if !pruned_paths.is_empty() {
            self.updated_at = now;
        }

        let mut reviewed = 0usize;
        let mut outdated = 0usize;
        let mut pending = 0usize;
        for (path, fp_opt) in current_files {
            match self.status_for(path, fp_opt.as_ref()) {
                ReviewFileStatus::Reviewed => {
                    reviewed += 1;
                    if let Some(entry) = self.entries.get_mut(path) {
                        entry.last_verified_at = now;
                    }
                }
                ReviewFileStatus::Outdated => outdated += 1,
                ReviewFileStatus::Pending => pending += 1,
            }
        }

        ReconcileSummary {
            pruned_paths,
            progress: ReviewProgress {
                total: current_files.len(),
                reviewed,
                outdated,
                pending,
            },
        }
    }

    pub(crate) fn compute_progress(
        &self,
        ordered_paths: &[&str],
        current_fingerprints: &HashMap<String, Option<ContentFingerprint>>,
    ) -> ReviewProgress {
        let mut reviewed = 0usize;
        let mut outdated = 0usize;
        let mut pending = 0usize;
        for &path in ordered_paths {
            let current = current_fingerprints.get(path).and_then(Option::as_ref);
            match self.status_for(path, current) {
                ReviewFileStatus::Reviewed => reviewed += 1,
                ReviewFileStatus::Outdated => outdated += 1,
                ReviewFileStatus::Pending => pending += 1,
            }
        }
        ReviewProgress {
            total: ordered_paths.len(),
            reviewed,
            outdated,
            pending,
        }
    }

    /// Returns the next file needing attention (`Pending` or `Outdated`), wrapping around
    /// `ordered_paths` after `after_path`. Returns `None` when every file is `Reviewed`.
    pub(crate) fn next_pending_path<'a>(
        &self,
        ordered_paths: &[&'a str],
        current_fingerprints: &HashMap<String, Option<ContentFingerprint>>,
        after_path: Option<&str>,
    ) -> Option<&'a str> {
        if ordered_paths.is_empty() {
            return None;
        }
        let start = after_path
            .and_then(|p| ordered_paths.iter().position(|&cand| cand == p))
            .map_or(0, |idx| (idx + 1) % ordered_paths.len());

        for offset in 0..ordered_paths.len() {
            let idx = (start + offset) % ordered_paths.len();
            let path = ordered_paths[idx];
            let current = current_fingerprints.get(path).and_then(Option::as_ref);
            if self.status_for(path, current) != ReviewFileStatus::Reviewed {
                return Some(path);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_context(
        repo_instance_id: &str,
        worktree: &str,
        branch: BranchRef,
        head: Option<&str>,
    ) -> ReviewContext {
        ReviewContext::new(
            repo_instance_id.to_string(),
            worktree.to_string(),
            "/repo/.git".to_string(),
            GitObjectFormat::Sha1,
            branch,
            head.map(str::to_string),
            ReviewScope::WorkingTree,
        )
        .expect("valid context")
    }

    fn fp_modified_raw(
        head: &str,
        index: &str,
        worktree: &str,
        mode: u32,
        scope: ReviewTargetScope,
    ) -> ContentFingerprint {
        ContentFingerprint {
            head_blob_oid: Some(head.to_string()),
            index_blob_oid: Some(index.to_string()),
            worktree_content: WorktreeContentIdentity::RawBlobOid(worktree.to_string()),
            head_mode: Some(mode),
            index_mode: Some(mode),
            worktree_mode: Some(mode),
            change_kind: ReviewChangeKind::Modified,
            original_path: None,
            target_scope: scope,
        }
    }

    #[test]
    fn context_validation_and_isolation_across_repos_worktrees_and_branches() {
        let c_main = sample_context(
            "repo-1",
            "/work/wt-a",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        assert_eq!(c_main.repo_common_dir(), "/repo/.git");
        assert_eq!(c_main.object_format(), GitObjectFormat::Sha1);
        assert_eq!(c_main.scope(), ReviewScope::WorkingTree);
        assert_eq!(c_main.head_oid(), Some("h1"));
        assert_eq!(c_main.branch(), &BranchRef::Branch("main".to_string()));
        assert_eq!(c_main.key().repo_instance_id(), "repo-1");
        assert_eq!(c_main.key().worktree_root(), "/work/wt-a");
        assert_eq!(c_main.key().branch_key(), "branch:main");

        let c_recreated = sample_context(
            "repo-2",
            "/work/wt-a",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        let c_wt_b = sample_context(
            "repo-1",
            "/work/wt-b",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        let c_feat = sample_context(
            "repo-1",
            "/work/wt-a",
            BranchRef::Branch("feat".to_string()),
            Some("h1"),
        );
        let c_det_1 = sample_context(
            "repo-1",
            "/work/wt-a",
            BranchRef::Detached {
                head_oid: "aaa".to_string(),
            },
            Some("aaa"),
        );
        let c_det_2 = sample_context(
            "repo-1",
            "/work/wt-a",
            BranchRef::Detached {
                head_oid: "bbb".to_string(),
            },
            Some("bbb"),
        );
        let c_unborn = sample_context(
            "repo-1",
            "/work/wt-a",
            BranchRef::Unborn("main".to_string()),
            None,
        );

        assert_ne!(c_main.key(), c_recreated.key());
        assert_ne!(c_main.key(), c_wt_b.key());
        assert_ne!(c_main.key(), c_feat.key());
        assert_ne!(c_det_1.key(), c_det_2.key());
        assert_eq!(c_unborn.key().branch_key(), "unborn:main");

        assert_eq!(
            ReviewContext::new(
                " ".to_string(),
                "/work/wt-a".to_string(),
                "/repo/.git".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Branch("main".to_string()),
                Some("h1".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::EmptyRepoInstanceId)
        );
        assert_eq!(
            ReviewContext::new(
                "repo-1".to_string(),
                " ".to_string(),
                "/repo/.git".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Branch("main".to_string()),
                Some("h1".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::EmptyWorktreeRoot)
        );
        assert_eq!(
            ReviewContext::new(
                "repo-1".to_string(),
                "/work/wt-a".to_string(),
                "".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Branch("main".to_string()),
                Some("h1".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::EmptyRepoCommonDir)
        );
        assert_eq!(
            ReviewContext::new(
                "repo-1".to_string(),
                "/work/wt-a".to_string(),
                "/repo/.git".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Branch("".to_string()),
                Some("h1".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::EmptyBranchIdentifier)
        );
        assert_eq!(
            ReviewContext::new(
                "repo-1".to_string(),
                "/work/wt-a".to_string(),
                "/repo/.git".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Unborn("main".to_string()),
                Some("h1".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::InconsistentHeadOid)
        );
        assert_eq!(
            ReviewContext::new(
                "repo-1".to_string(),
                "/work/wt-a".to_string(),
                "/repo/.git".to_string(),
                GitObjectFormat::Sha1,
                BranchRef::Detached {
                    head_oid: "aaa".to_string()
                },
                Some("bbb".to_string()),
                ReviewScope::WorkingTree,
            ),
            Err(ReviewDomainError::InconsistentHeadOid)
        );
    }

    #[test]
    fn validates_relative_review_paths() {
        assert!(is_valid_review_rel_path("src/main.rs"));
        assert!(is_valid_review_rel_path(".gitignore"));
        assert!(is_valid_review_rel_path("dir con espacio/café.txt"));
        assert!(!is_valid_review_rel_path(""));
        assert!(!is_valid_review_rel_path("/etc/passwd"));
        assert!(!is_valid_review_rel_path("../secret.rs"));
        assert!(!is_valid_review_rel_path("src/../main.rs"));
        assert!(!is_valid_review_rel_path("src/./main.rs"));
        assert!(!is_valid_review_rel_path("src\\main.rs"));
        assert!(!is_valid_review_rel_path(".git/config"));
        assert!(!is_valid_review_rel_path("a\0b.rs"));
    }

    #[test]
    fn state_transitions_and_epoch_and_viewed_snapshot_guards() {
        let ctx = sample_context(
            "repo-1",
            "/wt",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        let mut session = ReviewSession::new(ctx, 100);
        assert_eq!(session.schema_version(), REVIEW_SCHEMA_VERSION);
        assert_eq!(session.context().key().branch_key(), "branch:main");
        assert_eq!(session.session_epoch(), 1);
        assert_eq!(session.updated_at(), 100);

        let v1 = fp_modified_raw(
            "h0",
            "h0",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let v2 = fp_modified_raw(
            "h0",
            "h0",
            "w2",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );

        assert_eq!(
            session.mark_reviewed("src/a.rs", &v1, v2.clone(), 1, 101),
            Err(ReviewDomainError::ViewedSnapshotMismatch)
        );
        assert_eq!(
            session.status_for("src/a.rs", Some(&v2)),
            ReviewFileStatus::Pending
        );

        session
            .mark_reviewed("src/a.rs", &v1, v1.clone(), 1, 102)
            .expect("mark ok");
        assert_eq!(
            session.status_for("src/a.rs", Some(&v1)),
            ReviewFileStatus::Reviewed
        );
        assert_eq!(session.entry("src/a.rs").unwrap().reviewed_at, 102);

        assert_eq!(
            session.status_for("src/a.rs", Some(&v2)),
            ReviewFileStatus::Outdated
        );
        assert_eq!(
            session.status_for("src/a.rs", None),
            ReviewFileStatus::Outdated
        );

        session
            .mark_reviewed("src/a.rs", &v2, v2.clone(), 1, 103)
            .expect("re-mark ok");
        assert_eq!(
            session.status_for("src/a.rs", Some(&v2)),
            ReviewFileStatus::Reviewed
        );

        assert!(session.unmark_file("src/a.rs", 104));
        assert!(!session.unmark_file("src/a.rs", 105));
        assert_eq!(
            session.status_for("src/a.rs", Some(&v2)),
            ReviewFileStatus::Pending
        );

        session
            .mark_reviewed("src/a.rs", &v2, v2.clone(), 1, 106)
            .expect("mark before reset");
        session.reset(107);
        assert_eq!(session.session_epoch(), 2);
        assert_eq!(session.updated_at(), 107);
        assert_eq!(
            session.status_for("src/a.rs", Some(&v2)),
            ReviewFileStatus::Pending
        );
        assert_eq!(
            session.mark_reviewed("src/a.rs", &v2, v2.clone(), 1, 108),
            Err(ReviewDomainError::StaleEpoch {
                expected: 2,
                received: 1
            })
        );
    }

    #[test]
    fn distinguishes_representations_and_rejects_partial_or_filtered_mismatches() {
        let unstaged = fp_modified_raw(
            "h0",
            "h0",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let staged_raw = fp_modified_raw(
            "h0",
            "w1",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let staged_tier0 = ContentFingerprint {
            worktree_content: WorktreeContentIdentity::GitIndexOid("w1".to_string()),
            ..staged_raw.clone()
        };

        // Same representation + unsplit + CombinedWorkingTree preserves Reviewed.
        assert!(unstaged.matches_reviewed(&staged_raw));
        assert!(staged_raw.matches_reviewed(&unstaged));

        // Different representations (RawBlobOid vs GitIndexOid) NEVER equate implicitly.
        assert!(!unstaged.matches_reviewed(&staged_tier0));
        assert!(!staged_raw.matches_reviewed(&staged_tier0));

        // Filter/CRLF transformation where index OID != raw worktree OID -> Outdated!
        let staged_filtered = fp_modified_raw(
            "h0",
            "w1_normalized",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        assert!(!unstaged.matches_reviewed(&staged_filtered));
        assert!(!staged_raw.matches_reviewed(&staged_filtered));

        // Untracked -> Added with identical RawBlobOid and mode preserves Reviewed.
        let untracked = ContentFingerprint {
            head_blob_oid: None,
            index_blob_oid: None,
            worktree_content: WorktreeContentIdentity::RawBlobOid("w1".to_string()),
            head_mode: None,
            index_mode: None,
            worktree_mode: Some(0o100644),
            change_kind: ReviewChangeKind::Untracked,
            original_path: None,
            target_scope: ReviewTargetScope::CombinedWorkingTree,
        };
        let added = ContentFingerprint {
            head_blob_oid: None,
            index_blob_oid: Some("w1".to_string()),
            worktree_content: WorktreeContentIdentity::RawBlobOid("w1".to_string()),
            head_mode: None,
            index_mode: Some(0o100644),
            worktree_mode: Some(0o100644),
            change_kind: ReviewChangeKind::Added,
            original_path: None,
            target_scope: ReviewTargetScope::CombinedWorkingTree,
        };
        assert!(untracked.matches_reviewed(&added));
        assert!(added.matches_reviewed(&untracked));

        // Independent index change without changing HEAD or worktree -> Outdated!
        let partial_1 = fp_modified_raw(
            "h0",
            "p1",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let partial_2 = fp_modified_raw(
            "h0",
            "p2",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        assert!(!unstaged.matches_reviewed(&partial_1));
        assert!(!partial_1.matches_reviewed(&partial_2));
        assert!(!partial_1.matches_reviewed(&staged_raw));

        // Mode change with identical OIDs -> Outdated!
        let exec_mode = fp_modified_raw(
            "h0",
            "w1",
            "w1",
            0o100755,
            ReviewTargetScope::CombinedWorkingTree,
        );
        assert!(!staged_raw.matches_reviewed(&exec_mode));

        // Scope change -> Outdated!
        let staged_only =
            fp_modified_raw("h0", "w1", "w1", 0o100644, ReviewTargetScope::StagedOnly);
        let unstaged_only =
            fp_modified_raw("h0", "h0", "w1", 0o100644, ReviewTargetScope::UnstagedOnly);
        assert!(!staged_raw.matches_reviewed(&staged_only));
        assert!(!unstaged.matches_reviewed(&unstaged_only));
        assert!(!staged_only.matches_reviewed(&unstaged_only));

        // Deleted file preserves Reviewed across stage/unstage when unsplit.
        let del_unstaged = ContentFingerprint {
            head_blob_oid: Some("h0".to_string()),
            index_blob_oid: Some("h0".to_string()),
            worktree_content: WorktreeContentIdentity::Absent,
            head_mode: Some(0o100644),
            index_mode: Some(0o100644),
            worktree_mode: None,
            change_kind: ReviewChangeKind::Deleted,
            original_path: None,
            target_scope: ReviewTargetScope::CombinedWorkingTree,
        };
        let del_staged = ContentFingerprint {
            index_blob_oid: None,
            index_mode: None,
            ..del_unstaged.clone()
        };
        assert!(del_unstaged.matches_reviewed(&del_staged));
        assert!(del_staged.matches_reviewed(&del_unstaged));

        // Rename / Copy / TypeChanged / missing original_path -> Outdated or uncertifiable.
        let mut renamed_missing_orig = staged_raw.clone();
        renamed_missing_orig.change_kind = ReviewChangeKind::Renamed;
        assert!(!renamed_missing_orig.is_certifiable());

        let mut renamed = staged_raw.clone();
        renamed.change_kind = ReviewChangeKind::Renamed;
        renamed.original_path = Some("old.rs".to_string());
        assert!(!staged_raw.matches_reviewed(&renamed));

        let mut copied = renamed.clone();
        copied.change_kind = ReviewChangeKind::Copied;
        assert!(!renamed.matches_reviewed(&copied));

        let mut type_changed = staged_raw.clone();
        type_changed.change_kind = ReviewChangeKind::TypeChanged;
        assert!(!staged_raw.matches_reviewed(&type_changed));

        // Conflicted / Unverifiable are rejected and never match Reviewed.
        let mut conflict = staged_raw.clone();
        conflict.change_kind = ReviewChangeKind::Conflicted;
        assert!(!staged_raw.matches_reviewed(&conflict));

        let mut unverifiable = staged_raw.clone();
        unverifiable.worktree_content = WorktreeContentIdentity::Unverifiable;
        assert!(!unverifiable.is_certifiable());

        let ctx = sample_context(
            "repo-1",
            "/wt",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        let mut session = ReviewSession::new(ctx, 1);
        assert_eq!(
            session.mark_reviewed("conflict.rs", &conflict, conflict.clone(), 1, 2),
            Err(ReviewDomainError::UncertifiableFingerprint)
        );
        assert_eq!(
            session.mark_reviewed("huge.bin", &unverifiable, unverifiable.clone(), 1, 3),
            Err(ReviewDomainError::UncertifiableFingerprint)
        );
    }

    #[test]
    fn partial_commit_reconciliation_progress_and_next_pending() {
        let ctx = sample_context(
            "repo-1",
            "/wt",
            BranchRef::Branch("main".to_string()),
            Some("c1"),
        );
        let mut session = ReviewSession::new(ctx, 10);

        let a_fp = fp_modified_raw(
            "h1",
            "h1",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let b_fp = fp_modified_raw(
            "h2",
            "h2",
            "w2",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let c_fp_old = fp_modified_raw(
            "h3",
            "h3",
            "w3",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let c_fp_new = fp_modified_raw(
            "h3_new",
            "h3_new",
            "w3",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let d_fp = fp_modified_raw(
            "h4",
            "h4",
            "w4",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );

        session
            .mark_reviewed("a.rs", &a_fp, a_fp.clone(), 1, 11)
            .unwrap();
        session
            .mark_reviewed("b.rs", &b_fp, b_fp.clone(), 1, 12)
            .unwrap();
        session
            .mark_reviewed("c.rs", &c_fp_old, c_fp_old.clone(), 1, 13)
            .unwrap();

        let mut live = HashMap::new();
        live.insert("b.rs".to_string(), Some(b_fp.clone()));
        live.insert("c.rs".to_string(), Some(c_fp_new));
        live.insert("d.rs".to_string(), Some(d_fp));

        let summary = session.reconcile_working_tree(Some("c2".to_string()), &live, 20);
        assert_eq!(session.context().head_oid(), Some("c2"));
        assert_eq!(summary.pruned_paths, vec!["a.rs".to_string()]);
        assert_eq!(
            summary.progress,
            ReviewProgress {
                total: 3,
                reviewed: 1,
                outdated: 1,
                pending: 1,
            }
        );
        assert_eq!(session.entry("b.rs").unwrap().last_verified_at, 20);

        let ordered = ["b.rs", "c.rs", "d.rs"];
        assert_eq!(session.compute_progress(&ordered, &live), summary.progress);
        assert_eq!(
            session.next_pending_path(&ordered, &live, None),
            Some("c.rs")
        );
        assert_eq!(
            session.next_pending_path(&ordered, &live, Some("c.rs")),
            Some("d.rs")
        );
        assert_eq!(
            session.next_pending_path(&ordered, &live, Some("d.rs")),
            Some("c.rs")
        );

        let c_curr = live.get("c.rs").unwrap().clone().unwrap();
        let d_curr = live.get("d.rs").unwrap().clone().unwrap();
        session
            .mark_reviewed("c.rs", &c_curr, c_curr.clone(), 1, 21)
            .unwrap();
        session
            .mark_reviewed("d.rs", &d_curr, d_curr.clone(), 1, 22)
            .unwrap();
        assert_eq!(session.next_pending_path(&ordered, &live, None), None);
        assert_eq!(
            session.compute_progress(&ordered, &live),
            ReviewProgress {
                total: 3,
                reviewed: 3,
                outdated: 0,
                pending: 0,
            }
        );
    }

    #[test]
    fn branch_key_roundtrip_and_from_persisted_validation() {
        for branch in [
            BranchRef::Branch("main".to_string()),
            BranchRef::Branch("feat/review-4.1".to_string()),
            BranchRef::Detached {
                head_oid: "0123456789abcdef0123456789abcdef01234567".to_string(),
            },
            BranchRef::Unborn("main".to_string()),
        ] {
            let key = branch.branch_key();
            assert_eq!(BranchRef::from_branch_key(&key), Ok(branch));
        }

        for bad in ["", "branch:", "branch:  ", "detached:", "unborn:", "tag:v1"] {
            assert_eq!(
                BranchRef::from_branch_key(bad),
                Err(ReviewDomainError::InvalidBranchKey),
                "expected InvalidBranchKey for {bad:?}"
            );
        }

        let ctx = sample_context(
            "repo-1",
            "/wt",
            BranchRef::Branch("main".to_string()),
            Some("h1"),
        );
        let fp = fp_modified_raw(
            "h0",
            "h0",
            "w1",
            0o100644,
            ReviewTargetScope::CombinedWorkingTree,
        );
        let mut entries = HashMap::new();
        entries.insert(
            "src/lib.rs".to_string(),
            ReviewedFileEntry {
                file_path: "src/lib.rs".to_string(),
                fingerprint: fp.clone(),
                reviewed_at: 10,
                last_verified_at: 20,
            },
        );
        let hydrated =
            ReviewSession::from_persisted(REVIEW_SCHEMA_VERSION, ctx.clone(), 3, entries, 30)
                .expect("valid persisted session");
        assert_eq!(hydrated.session_epoch(), 3);
        assert_eq!(hydrated.updated_at(), 30);
        assert_eq!(hydrated.entries().len(), 1);
        assert_eq!(hydrated.entry("src/lib.rs").unwrap().last_verified_at, 20);

        assert_eq!(
            ReviewSession::from_persisted(99, ctx.clone(), 1, HashMap::new(), 0).unwrap_err(),
            ReviewDomainError::UnsupportedSchemaVersion {
                found: 99,
                supported: REVIEW_SCHEMA_VERSION,
            }
        );
        assert_eq!(
            ReviewSession::from_persisted(REVIEW_SCHEMA_VERSION, ctx.clone(), 0, HashMap::new(), 0)
                .unwrap_err(),
            ReviewDomainError::StaleEpoch {
                expected: 1,
                received: 0,
            }
        );

        let mut mismatch_key = HashMap::new();
        mismatch_key.insert(
            "other.rs".to_string(),
            ReviewedFileEntry {
                file_path: "src/lib.rs".to_string(),
                fingerprint: fp,
                reviewed_at: 1,
                last_verified_at: 1,
            },
        );
        assert_eq!(
            ReviewSession::from_persisted(REVIEW_SCHEMA_VERSION, ctx.clone(), 1, mismatch_key, 1)
                .unwrap_err(),
            ReviewDomainError::InvalidFilePath
        );

        let mut unverifiable = HashMap::new();
        unverifiable.insert(
            "src/big.bin".to_string(),
            ReviewedFileEntry {
                file_path: "src/big.bin".to_string(),
                fingerprint: ContentFingerprint {
                    head_blob_oid: None,
                    index_blob_oid: None,
                    worktree_content: WorktreeContentIdentity::Unverifiable,
                    head_mode: None,
                    index_mode: None,
                    worktree_mode: None,
                    change_kind: ReviewChangeKind::Untracked,
                    original_path: None,
                    target_scope: ReviewTargetScope::CombinedWorkingTree,
                },
                reviewed_at: 1,
                last_verified_at: 1,
            },
        );
        assert_eq!(
            ReviewSession::from_persisted(REVIEW_SCHEMA_VERSION, ctx, 1, unverifiable, 1)
                .unwrap_err(),
            ReviewDomainError::UncertifiableFingerprint
        );
    }
}
