use rusqlite::{Connection, OptionalExtension, params};

pub(crate) const REVIEW_SCHEMA_VERSION_KEY: &str = "review_schema_version";
pub(crate) const REVIEW_SCHEMA_VERSION_STR: &str = "1";

const REVIEW_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS review_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repo_instance_id TEXT NOT NULL,
    worktree_root TEXT NOT NULL,
    repo_common_dir TEXT NOT NULL,
    branch_key TEXT NOT NULL,
    head_oid TEXT,
    object_format TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'working_tree',
    schema_version INTEGER NOT NULL DEFAULT 1,
    session_epoch INTEGER NOT NULL DEFAULT 1,
    mutation_version INTEGER NOT NULL DEFAULT 1,
    updated_at INTEGER NOT NULL,
    UNIQUE(repo_instance_id, worktree_root, branch_key)
);
CREATE TABLE IF NOT EXISTS review_files (
    session_id INTEGER NOT NULL,
    file_path TEXT NOT NULL,
    head_blob_oid TEXT,
    index_blob_oid TEXT,
    worktree_content_kind TEXT NOT NULL,
    worktree_content_oid TEXT,
    head_mode INTEGER,
    index_mode INTEGER,
    worktree_mode INTEGER,
    change_kind TEXT NOT NULL,
    original_path TEXT,
    target_scope TEXT NOT NULL,
    reviewed_at INTEGER NOT NULL,
    last_verified_at INTEGER NOT NULL,
    PRIMARY KEY(session_id, file_path),
    FOREIGN KEY(session_id) REFERENCES review_sessions(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_review_sessions_updated_at
    ON review_sessions(updated_at);
";

/// RAII guard for SQLite `BEGIN IMMEDIATE` transactions over `&Connection`.
/// Automatically rolls back on drop unless [`ImmediateTx::commit`] succeeds.
pub(super) struct ImmediateTx<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl<'a> ImmediateTx<'a> {
    pub(super) fn begin(conn: &'a Connection) -> rusqlite::Result<Self> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Self {
            conn,
            committed: false,
        })
    }

    pub(super) fn commit(mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch("COMMIT")?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for ImmediateTx<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

pub(super) fn read_review_schema_version_setting(
    conn: &Connection,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![REVIEW_SCHEMA_VERSION_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
}

pub(super) fn review_table_exists(conn: &Connection, table_name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        params![table_name],
        |_| Ok(()),
    )
    .optional()
    .map(|opt| opt.is_some())
}

/// Idempotently creates the review persistence schema without overwriting
/// incompatible future versions or touching existing `settings`, `projects`,
/// or `git_shortcuts` data.
pub(crate) fn init_review_schema(conn: &Connection) -> Result<(), String> {
    let tx = ImmediateTx::begin(conn)
        .map_err(|e| format!("Error iniciando transacción de esquema de revisión: {e}"))?;

    let existing_version = read_review_schema_version_setting(conn)
        .map_err(|e| format!("Error leyendo versión de esquema de revisión: {e}"))?;
    let has_sessions = review_table_exists(conn, "review_sessions")
        .map_err(|e| format!("Error verificando tabla review_sessions: {e}"))?;
    let has_files = review_table_exists(conn, "review_files")
        .map_err(|e| format!("Error verificando tabla review_files: {e}"))?;

    match existing_version.as_deref() {
        Some(v) if v != REVIEW_SCHEMA_VERSION_STR => {
            // Incompatible future/unknown schema version: leave existing data untouched.
            tx.commit()
                .map_err(|e| format!("Error cerrando verificación de esquema de revisión: {e}"))?;
            return Ok(());
        }
        None if has_sessions || has_files => {
            // Tables exist without a known version marker: do not overwrite unknown layout.
            tx.commit()
                .map_err(|e| format!("Error cerrando verificación de esquema de revisión: {e}"))?;
            return Ok(());
        }
        _ => {}
    }

    conn.execute_batch(REVIEW_SCHEMA_SQL)
        .map_err(|e| format!("Error inicializando esquema SQLite de revisión: {e}"))?;
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
        params![REVIEW_SCHEMA_VERSION_KEY, REVIEW_SCHEMA_VERSION_STR],
    )
    .map_err(|e| format!("Error registrando versión de esquema de revisión: {e}"))?;

    tx.commit()
        .map_err(|e| format!("Error confirmando esquema SQLite de revisión: {e}"))
}

#[cfg(test)]
mod store {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::Path;

    use rusqlite::{Connection, OptionalExtension, params};

    use crate::features::review::model::{
        BranchRef, ContentFingerprint, GitObjectFormat, REVIEW_SCHEMA_VERSION, ReviewChangeKind,
        ReviewContext, ReviewContextKey, ReviewScope, ReviewSession, ReviewTargetScope,
        ReviewedFileEntry, WorktreeContentIdentity, is_valid_review_rel_path,
    };
    use crate::persistence::reviews::{
        ImmediateTx, REVIEW_SCHEMA_VERSION_STR, init_review_schema,
        read_review_schema_version_setting, review_table_exists,
    };
    use crate::persistence::{Database, configure_connection};

    pub(crate) const MAX_REVIEW_SESSIONS: usize = 64;
    pub(crate) const MAX_REVIEW_FILES: usize = 10_000;
    pub(crate) const INACTIVE_SESSION_TTL_SECS: i64 = 30 * 24 * 60 * 60;
    pub(crate) const OTHER_INSTANCE_ACTIVE_GRACE_SECS: i64 = 60 * 60;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct ReviewStorageLimits {
        pub(crate) max_sessions: usize,
        pub(crate) max_files: usize,
        pub(crate) inactive_ttl_secs: i64,
        pub(crate) active_instance_grace_secs: i64,
    }

    impl Default for ReviewStorageLimits {
        fn default() -> Self {
            Self {
                max_sessions: MAX_REVIEW_SESSIONS,
                max_files: MAX_REVIEW_FILES,
                inactive_ttl_secs: INACTIVE_SESSION_TTL_SECS,
                active_instance_grace_secs: OTHER_INSTANCE_ACTIVE_GRACE_SECS,
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum StorageLimitKind {
        MaxSessions,
        MaxFiles,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct ReviewSessionVersion {
        pub(crate) session_id: i64,
        pub(crate) session_epoch: u64,
        pub(crate) mutation_version: i64,
    }

    #[derive(Clone, Debug)]
    pub(crate) struct PersistedReviewSession {
        pub(crate) session_id: i64,
        pub(crate) mutation_version: i64,
        pub(crate) session: ReviewSession,
    }

    impl PersistedReviewSession {
        pub(crate) fn version(&self) -> ReviewSessionVersion {
            ReviewSessionVersion {
                session_id: self.session_id,
                session_epoch: self.session.session_epoch(),
                mutation_version: self.mutation_version,
            }
        }
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct PruneReport {
        pub(crate) expired_sessions_deleted: usize,
        pub(crate) overflow_sessions_deleted: usize,
        pub(crate) file_cap_sessions_deleted: usize,
        pub(crate) remaining_sessions: usize,
        pub(crate) remaining_files: usize,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum ReviewPersistenceError {
        IncompatibleSchemaVersion {
            found: String,
            supported: u32,
        },
        StaleSessionVersion {
            session_id: i64,
            expected_epoch: u64,
            actual_epoch: u64,
            expected_mutation_version: i64,
            actual_mutation_version: i64,
        },
        SessionNotFound {
            session_id: i64,
        },
        StorageLimitReached {
            kind: StorageLimitKind,
            current: usize,
            limit: usize,
        },
        UncertifiableEntry {
            file_path: String,
        },
        InvalidInput(String),
        InvalidStoredData(String),
        Sqlite(String),
    }

    impl From<rusqlite::Error> for ReviewPersistenceError {
        fn from(err: rusqlite::Error) -> Self {
            Self::Sqlite(err.to_string())
        }
    }

    /// Dedicated SQLite WAL connection handle for review persistence.
    /// Designed to live on a background worker thread off the UI thread in Stage 4.1.4.
    pub(crate) struct ReviewStore {
        conn: Connection,
    }

    impl ReviewStore {
        pub(crate) fn open_path(path: &Path) -> Result<Self, ReviewPersistenceError> {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| {
                    ReviewPersistenceError::Sqlite(format!(
                        "No se pudo crear la carpeta de datos: {e}"
                    ))
                })?;
            }
            let conn = Connection::open(path)?;
            configure_connection(&conn, true).map_err(ReviewPersistenceError::Sqlite)?;
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )?;
            init_review_schema(&conn).map_err(ReviewPersistenceError::Sqlite)?;
            Ok(Self { conn })
        }

        pub(crate) fn get_or_create_review_session(
            &self,
            context: &ReviewContext,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<PersistedReviewSession, ReviewPersistenceError> {
            get_or_create_review_session_conn(&self.conn, context, now, limits)
        }

        pub(crate) fn load_review_session(
            &self,
            key: &ReviewContextKey,
        ) -> Result<Option<PersistedReviewSession>, ReviewPersistenceError> {
            load_review_session_conn(&self.conn, key)
        }

        pub(crate) fn upsert_reviewed_file(
            &self,
            expected: ReviewSessionVersion,
            entry: &ReviewedFileEntry,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            upsert_reviewed_files_batch_conn(
                &self.conn,
                expected,
                std::slice::from_ref(entry),
                now,
                limits,
            )
        }

        pub(crate) fn upsert_reviewed_files_batch(
            &self,
            expected: ReviewSessionVersion,
            entries: &[ReviewedFileEntry],
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            upsert_reviewed_files_batch_conn(&self.conn, expected, entries, now, limits)
        }

        pub(crate) fn delete_reviewed_file(
            &self,
            expected: ReviewSessionVersion,
            file_path: &str,
            now: i64,
        ) -> Result<(bool, ReviewSessionVersion), ReviewPersistenceError> {
            delete_reviewed_file_conn(&self.conn, expected, file_path, now)
        }

        pub(crate) fn reset_review_session(
            &self,
            expected: ReviewSessionVersion,
            now: i64,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            reset_review_session_conn(&self.conn, expected, now)
        }

        pub(crate) fn update_review_context_metadata(
            &self,
            expected: ReviewSessionVersion,
            new_head_oid: Option<&str>,
            new_repo_common_dir: Option<&str>,
            now: i64,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            update_review_context_metadata_conn(
                &self.conn,
                expected,
                new_head_oid,
                new_repo_common_dir,
                now,
            )
        }

        pub(crate) fn delete_review_session(
            &self,
            expected: ReviewSessionVersion,
        ) -> Result<(), ReviewPersistenceError> {
            delete_review_session_conn(&self.conn, expected)
        }

        pub(crate) fn prune_review_storage(
            &self,
            active_session_id: Option<i64>,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<PruneReport, ReviewPersistenceError> {
            prune_review_storage_conn(&self.conn, active_session_id, now, limits)
        }

        pub(crate) fn wal_checkpoint_truncate(&self) -> Result<(), ReviewPersistenceError> {
            self.conn
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        }
    }

    impl Database {
        pub(crate) fn get_or_create_review_session(
            &self,
            context: &ReviewContext,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<PersistedReviewSession, ReviewPersistenceError> {
            get_or_create_review_session_conn(&self.conn, context, now, limits)
        }

        pub(crate) fn load_review_session(
            &self,
            key: &ReviewContextKey,
        ) -> Result<Option<PersistedReviewSession>, ReviewPersistenceError> {
            load_review_session_conn(&self.conn, key)
        }

        pub(crate) fn upsert_reviewed_file(
            &self,
            expected: ReviewSessionVersion,
            entry: &ReviewedFileEntry,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            upsert_reviewed_files_batch_conn(
                &self.conn,
                expected,
                std::slice::from_ref(entry),
                now,
                limits,
            )
        }

        pub(crate) fn upsert_reviewed_files_batch(
            &self,
            expected: ReviewSessionVersion,
            entries: &[ReviewedFileEntry],
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            upsert_reviewed_files_batch_conn(&self.conn, expected, entries, now, limits)
        }

        pub(crate) fn delete_reviewed_file(
            &self,
            expected: ReviewSessionVersion,
            file_path: &str,
            now: i64,
        ) -> Result<(bool, ReviewSessionVersion), ReviewPersistenceError> {
            delete_reviewed_file_conn(&self.conn, expected, file_path, now)
        }

        pub(crate) fn reset_review_session(
            &self,
            expected: ReviewSessionVersion,
            now: i64,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            reset_review_session_conn(&self.conn, expected, now)
        }

        pub(crate) fn update_review_context_metadata(
            &self,
            expected: ReviewSessionVersion,
            new_head_oid: Option<&str>,
            new_repo_common_dir: Option<&str>,
            now: i64,
        ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
            update_review_context_metadata_conn(
                &self.conn,
                expected,
                new_head_oid,
                new_repo_common_dir,
                now,
            )
        }

        pub(crate) fn delete_review_session(
            &self,
            expected: ReviewSessionVersion,
        ) -> Result<(), ReviewPersistenceError> {
            delete_review_session_conn(&self.conn, expected)
        }

        pub(crate) fn prune_review_storage(
            &self,
            active_session_id: Option<i64>,
            now: i64,
            limits: ReviewStorageLimits,
        ) -> Result<PruneReport, ReviewPersistenceError> {
            prune_review_storage_conn(&self.conn, active_session_id, now, limits)
        }
    }

    fn validate_review_schema_version(conn: &Connection) -> Result<(), ReviewPersistenceError> {
        let ver = read_review_schema_version_setting(conn)?;
        match ver.as_deref() {
            Some(REVIEW_SCHEMA_VERSION_STR) => {
                if !review_table_exists(conn, "review_sessions")?
                    || !review_table_exists(conn, "review_files")?
                {
                    return Err(ReviewPersistenceError::InvalidStoredData(
                        "Faltan tablas de revisión para la versión de esquema registrada"
                            .to_string(),
                    ));
                }
                Ok(())
            }
            Some(other) => Err(ReviewPersistenceError::IncompatibleSchemaVersion {
                found: other.to_string(),
                supported: REVIEW_SCHEMA_VERSION,
            }),
            None => Err(ReviewPersistenceError::IncompatibleSchemaVersion {
                found: "missing".to_string(),
                supported: REVIEW_SCHEMA_VERSION,
            }),
        }
    }

    pub(crate) fn encode_object_format(fmt: GitObjectFormat) -> &'static str {
        match fmt {
            GitObjectFormat::Sha1 => "sha1",
            GitObjectFormat::Sha256 => "sha256",
        }
    }

    pub(crate) fn decode_object_format(s: &str) -> Result<GitObjectFormat, ReviewPersistenceError> {
        match s {
            "sha1" => Ok(GitObjectFormat::Sha1),
            "sha256" => Ok(GitObjectFormat::Sha256),
            other => Err(ReviewPersistenceError::InvalidStoredData(format!(
                "object_format desconocido: {other:?}"
            ))),
        }
    }

    pub(crate) fn encode_review_scope(scope: ReviewScope) -> &'static str {
        match scope {
            ReviewScope::WorkingTree => "working_tree",
        }
    }

    pub(crate) fn decode_review_scope(s: &str) -> Result<ReviewScope, ReviewPersistenceError> {
        match s {
            "working_tree" => Ok(ReviewScope::WorkingTree),
            other => Err(ReviewPersistenceError::InvalidStoredData(format!(
                "scope desconocido: {other:?}"
            ))),
        }
    }

    pub(crate) fn encode_target_scope(scope: ReviewTargetScope) -> &'static str {
        match scope {
            ReviewTargetScope::CombinedWorkingTree => "combined_working_tree",
            ReviewTargetScope::StagedOnly => "staged_only",
            ReviewTargetScope::UnstagedOnly => "unstaged_only",
        }
    }

    pub(crate) fn decode_target_scope(
        s: &str,
    ) -> Result<ReviewTargetScope, ReviewPersistenceError> {
        match s {
            "combined_working_tree" => Ok(ReviewTargetScope::CombinedWorkingTree),
            "staged_only" => Ok(ReviewTargetScope::StagedOnly),
            "unstaged_only" => Ok(ReviewTargetScope::UnstagedOnly),
            other => Err(ReviewPersistenceError::InvalidStoredData(format!(
                "target_scope desconocido: {other:?}"
            ))),
        }
    }

    pub(crate) fn encode_change_kind(kind: ReviewChangeKind) -> &'static str {
        match kind {
            ReviewChangeKind::Modified => "modified",
            ReviewChangeKind::Added => "added",
            ReviewChangeKind::Deleted => "deleted",
            ReviewChangeKind::Renamed => "renamed",
            ReviewChangeKind::Copied => "copied",
            ReviewChangeKind::Untracked => "untracked",
            ReviewChangeKind::TypeChanged => "type_changed",
            ReviewChangeKind::Conflicted => "conflicted",
            ReviewChangeKind::Unverifiable => "unverifiable",
        }
    }

    pub(crate) fn decode_change_kind(s: &str) -> Result<ReviewChangeKind, ReviewPersistenceError> {
        match s {
            "modified" => Ok(ReviewChangeKind::Modified),
            "added" => Ok(ReviewChangeKind::Added),
            "deleted" => Ok(ReviewChangeKind::Deleted),
            "renamed" => Ok(ReviewChangeKind::Renamed),
            "copied" => Ok(ReviewChangeKind::Copied),
            "untracked" => Ok(ReviewChangeKind::Untracked),
            "type_changed" => Ok(ReviewChangeKind::TypeChanged),
            "conflicted" => Ok(ReviewChangeKind::Conflicted),
            "unverifiable" => Ok(ReviewChangeKind::Unverifiable),
            other => Err(ReviewPersistenceError::InvalidStoredData(format!(
                "change_kind desconocido: {other:?}"
            ))),
        }
    }

    pub(crate) fn encode_worktree_content(
        content: &WorktreeContentIdentity,
    ) -> (&'static str, Option<&str>) {
        match content {
            WorktreeContentIdentity::Absent => ("absent", None),
            WorktreeContentIdentity::GitIndexOid(oid) => ("git_index_oid", Some(oid.as_str())),
            WorktreeContentIdentity::RawBlobOid(oid) => ("raw_blob_oid", Some(oid.as_str())),
            WorktreeContentIdentity::SymlinkTargetOid(oid) => {
                ("symlink_target_oid", Some(oid.as_str()))
            }
            WorktreeContentIdentity::SubmoduleCommitOid(oid) => {
                ("submodule_commit_oid", Some(oid.as_str()))
            }
            WorktreeContentIdentity::Unverifiable => ("unverifiable", None),
        }
    }

    pub(crate) fn decode_worktree_content(
        kind: &str,
        oid: Option<String>,
        object_format: GitObjectFormat,
    ) -> Result<WorktreeContentIdentity, ReviewPersistenceError> {
        let require_oid = |val: Option<String>| -> Result<String, ReviewPersistenceError> {
            let s = val.ok_or_else(|| {
                ReviewPersistenceError::InvalidStoredData(format!(
                    "worktree_content_kind {kind:?} requiere worktree_content_oid"
                ))
            })?;
            if !object_format.is_valid_oid(&s) {
                return Err(ReviewPersistenceError::InvalidStoredData(format!(
                    "worktree_content_oid inválido para {object_format:?}: {s:?}"
                )));
            }
            Ok(s)
        };
        let require_none = |val: Option<String>| -> Result<(), ReviewPersistenceError> {
            if val.is_some() {
                return Err(ReviewPersistenceError::InvalidStoredData(format!(
                    "worktree_content_kind {kind:?} no admite worktree_content_oid"
                )));
            }
            Ok(())
        };

        match kind {
            "absent" => {
                require_none(oid)?;
                Ok(WorktreeContentIdentity::Absent)
            }
            "git_index_oid" => Ok(WorktreeContentIdentity::GitIndexOid(require_oid(oid)?)),
            "raw_blob_oid" => Ok(WorktreeContentIdentity::RawBlobOid(require_oid(oid)?)),
            "symlink_target_oid" => {
                Ok(WorktreeContentIdentity::SymlinkTargetOid(require_oid(oid)?))
            }
            "submodule_commit_oid" => Ok(WorktreeContentIdentity::SubmoduleCommitOid(require_oid(
                oid,
            )?)),
            "unverifiable" => {
                require_none(oid)?;
                Ok(WorktreeContentIdentity::Unverifiable)
            }
            other => Err(ReviewPersistenceError::InvalidStoredData(format!(
                "worktree_content_kind desconocido: {other:?}"
            ))),
        }
    }

    fn validate_opt_oid(
        oid: Option<&str>,
        fmt: GitObjectFormat,
        label: &str,
        is_input: bool,
    ) -> Result<(), ReviewPersistenceError> {
        if let Some(s) = oid
            && !fmt.is_valid_oid(s)
        {
            let msg = format!("{label} inválido para {fmt:?}: {s:?}");
            return Err(if is_input {
                ReviewPersistenceError::InvalidInput(msg)
            } else {
                ReviewPersistenceError::InvalidStoredData(msg)
            });
        }
        Ok(())
    }

    fn validate_mode_i64(
        val: Option<i64>,
        label: &str,
    ) -> Result<Option<u32>, ReviewPersistenceError> {
        match val {
            None => Ok(None),
            Some(v) => u32::try_from(v).map(Some).map_err(|_| {
                ReviewPersistenceError::InvalidStoredData(format!(
                    "{label} fuera de rango u32: {v}"
                ))
            }),
        }
    }

    fn validate_context_for_write(context: &ReviewContext) -> Result<(), ReviewPersistenceError> {
        let fmt = context.object_format();
        validate_opt_oid(context.head_oid(), fmt, "head_oid", true)?;
        if let BranchRef::Detached { head_oid } = context.branch()
            && !fmt.is_valid_oid(head_oid)
        {
            return Err(ReviewPersistenceError::InvalidInput(format!(
                "detached head_oid inválido para {fmt:?}: {head_oid:?}"
            )));
        }
        Ok(())
    }

    fn validate_entry_for_write(
        entry: &ReviewedFileEntry,
        fmt: GitObjectFormat,
    ) -> Result<(), ReviewPersistenceError> {
        if !is_valid_review_rel_path(&entry.file_path) {
            return Err(ReviewPersistenceError::InvalidInput(format!(
                "file_path inválido: {:?}",
                entry.file_path
            )));
        }
        if let Some(orig) = entry.fingerprint.original_path.as_deref()
            && !is_valid_review_rel_path(orig)
        {
            return Err(ReviewPersistenceError::InvalidInput(format!(
                "original_path inválido: {orig:?}"
            )));
        }
        if !entry.fingerprint.is_certifiable() {
            return Err(ReviewPersistenceError::UncertifiableEntry {
                file_path: entry.file_path.clone(),
            });
        }
        validate_opt_oid(
            entry.fingerprint.head_blob_oid.as_deref(),
            fmt,
            "head_blob_oid",
            true,
        )?;
        validate_opt_oid(
            entry.fingerprint.index_blob_oid.as_deref(),
            fmt,
            "index_blob_oid",
            true,
        )?;
        let (wt_kind, wt_oid) = encode_worktree_content(&entry.fingerprint.worktree_content);
        if let Some(oid) = wt_oid
            && !fmt.is_valid_oid(oid)
        {
            return Err(ReviewPersistenceError::InvalidInput(format!(
                "worktree_content_oid ({wt_kind}) inválido para {fmt:?}: {oid:?}"
            )));
        }
        Ok(())
    }

    struct RawSessionRow {
        id: i64,
        repo_instance_id: String,
        worktree_root: String,
        repo_common_dir: String,
        branch_key: String,
        head_oid: Option<String>,
        object_format: String,
        scope: String,
        schema_version: i64,
        session_epoch: i64,
        mutation_version: i64,
        updated_at: i64,
    }

    fn read_session_header(
        conn: &Connection,
        key: &ReviewContextKey,
    ) -> Result<Option<RawSessionRow>, ReviewPersistenceError> {
        conn.query_row(
            "SELECT id, repo_instance_id, worktree_root, repo_common_dir, branch_key,
                    head_oid, object_format, scope, schema_version, session_epoch,
                    mutation_version, updated_at
             FROM review_sessions
             WHERE repo_instance_id = ?1 AND worktree_root = ?2 AND branch_key = ?3",
            params![
                key.repo_instance_id(),
                key.worktree_root(),
                key.branch_key()
            ],
            |row| {
                Ok(RawSessionRow {
                    id: row.get(0)?,
                    repo_instance_id: row.get(1)?,
                    worktree_root: row.get(2)?,
                    repo_common_dir: row.get(3)?,
                    branch_key: row.get(4)?,
                    head_oid: row.get(5)?,
                    object_format: row.get(6)?,
                    scope: row.get(7)?,
                    schema_version: row.get(8)?,
                    session_epoch: row.get(9)?,
                    mutation_version: row.get(10)?,
                    updated_at: row.get(11)?,
                })
            },
        )
        .optional()
        .map_err(ReviewPersistenceError::from)
    }

    fn load_session_from_row(
        conn: &Connection,
        row: RawSessionRow,
    ) -> Result<PersistedReviewSession, ReviewPersistenceError> {
        let schema_version = u32::try_from(row.schema_version).map_err(|_| {
            ReviewPersistenceError::InvalidStoredData(format!(
                "schema_version inválido: {}",
                row.schema_version
            ))
        })?;
        if schema_version != REVIEW_SCHEMA_VERSION {
            return Err(ReviewPersistenceError::IncompatibleSchemaVersion {
                found: schema_version.to_string(),
                supported: REVIEW_SCHEMA_VERSION,
            });
        }
        let session_epoch = u64::try_from(row.session_epoch)
            .ok()
            .filter(|&e| e >= 1)
            .ok_or_else(|| {
                ReviewPersistenceError::InvalidStoredData(format!(
                    "session_epoch inválido: {}",
                    row.session_epoch
                ))
            })?;
        if row.mutation_version < 1 {
            return Err(ReviewPersistenceError::InvalidStoredData(format!(
                "mutation_version inválido: {}",
                row.mutation_version
            )));
        }

        let object_format = decode_object_format(&row.object_format)?;
        let scope = decode_review_scope(&row.scope)?;
        let branch = BranchRef::from_branch_key(&row.branch_key).map_err(|e| {
            ReviewPersistenceError::InvalidStoredData(format!(
                "branch_key inválido ({:?}): {e:?}",
                row.branch_key
            ))
        })?;
        if let BranchRef::Detached { head_oid } = &branch {
            validate_opt_oid(
                Some(head_oid.as_str()),
                object_format,
                "detached head_oid",
                false,
            )?;
        }
        validate_opt_oid(row.head_oid.as_deref(), object_format, "head_oid", false)?;

        let context = ReviewContext::new(
            row.repo_instance_id,
            row.worktree_root,
            row.repo_common_dir,
            object_format,
            branch,
            row.head_oid,
            scope,
        )
        .map_err(|e| {
            ReviewPersistenceError::InvalidStoredData(format!("contexto inválido: {e:?}"))
        })?;

        let mut stmt = conn.prepare(
            "SELECT file_path, head_blob_oid, index_blob_oid, worktree_content_kind,
                    worktree_content_oid, head_mode, index_mode, worktree_mode,
                    change_kind, original_path, target_scope, reviewed_at, last_verified_at
             FROM review_files
             WHERE session_id = ?1",
        )?;
        let mut rows = stmt.query(params![row.id])?;
        let mut entries = HashMap::new();
        while let Some(r) = rows.next()? {
            let file_path: String = r.get(0)?;
            let head_blob_oid: Option<String> = r.get(1)?;
            let index_blob_oid: Option<String> = r.get(2)?;
            let wt_kind: String = r.get(3)?;
            let wt_oid: Option<String> = r.get(4)?;
            let head_mode_raw: Option<i64> = r.get(5)?;
            let index_mode_raw: Option<i64> = r.get(6)?;
            let worktree_mode_raw: Option<i64> = r.get(7)?;
            let change_kind_raw: String = r.get(8)?;
            let original_path: Option<String> = r.get(9)?;
            let target_scope_raw: String = r.get(10)?;
            let reviewed_at: i64 = r.get(11)?;
            let last_verified_at: i64 = r.get(12)?;

            validate_opt_oid(
                head_blob_oid.as_deref(),
                object_format,
                "head_blob_oid",
                false,
            )?;
            validate_opt_oid(
                index_blob_oid.as_deref(),
                object_format,
                "index_blob_oid",
                false,
            )?;
            let worktree_content = decode_worktree_content(&wt_kind, wt_oid, object_format)?;
            let head_mode = validate_mode_i64(head_mode_raw, "head_mode")?;
            let index_mode = validate_mode_i64(index_mode_raw, "index_mode")?;
            let worktree_mode = validate_mode_i64(worktree_mode_raw, "worktree_mode")?;
            let change_kind = decode_change_kind(&change_kind_raw)?;
            let target_scope = decode_target_scope(&target_scope_raw)?;

            let entry = ReviewedFileEntry {
                file_path: file_path.clone(),
                fingerprint: ContentFingerprint {
                    head_blob_oid,
                    index_blob_oid,
                    worktree_content,
                    head_mode,
                    index_mode,
                    worktree_mode,
                    change_kind,
                    original_path,
                    target_scope,
                },
                reviewed_at,
                last_verified_at,
            };
            entries.insert(file_path, entry);
        }

        let session = ReviewSession::from_persisted(
            schema_version,
            context,
            session_epoch,
            entries,
            row.updated_at,
        )
        .map_err(|e| {
            ReviewPersistenceError::InvalidStoredData(format!("sesión inválida: {e:?}"))
        })?;

        Ok(PersistedReviewSession {
            session_id: row.id,
            mutation_version: row.mutation_version,
            session,
        })
    }

    struct CheckedSessionMeta {
        branch_key: String,
        object_format: GitObjectFormat,
    }

    fn verify_expected_version(
        conn: &Connection,
        expected: ReviewSessionVersion,
    ) -> Result<CheckedSessionMeta, ReviewPersistenceError> {
        let row: Option<(i64, i64, String, String)> = conn
            .query_row(
                "SELECT session_epoch, mutation_version, branch_key, object_format
                 FROM review_sessions
                 WHERE id = ?1",
                params![expected.session_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((actual_epoch_i64, actual_mutation_version, branch_key, object_format_raw)) = row
        else {
            return Err(ReviewPersistenceError::SessionNotFound {
                session_id: expected.session_id,
            });
        };
        let actual_epoch = u64::try_from(actual_epoch_i64)
            .ok()
            .filter(|&e| e >= 1)
            .ok_or_else(|| {
                ReviewPersistenceError::InvalidStoredData(format!(
                    "session_epoch inválido: {actual_epoch_i64}"
                ))
            })?;
        if actual_epoch != expected.session_epoch
            || actual_mutation_version != expected.mutation_version
        {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version,
            });
        }
        let object_format = decode_object_format(&object_format_raw)?;
        Ok(CheckedSessionMeta {
            branch_key,
            object_format,
        })
    }

    fn count_sessions(conn: &Connection) -> Result<usize, ReviewPersistenceError> {
        let c: i64 = conn.query_row("SELECT COUNT(*) FROM review_sessions", [], |r| r.get(0))?;
        usize::try_from(c)
            .map_err(|_| ReviewPersistenceError::InvalidStoredData(format!("conteo inválido: {c}")))
    }

    fn count_files(conn: &Connection) -> Result<usize, ReviewPersistenceError> {
        let c: i64 = conn.query_row("SELECT COUNT(*) FROM review_files", [], |r| r.get(0))?;
        usize::try_from(c)
            .map_err(|_| ReviewPersistenceError::InvalidStoredData(format!("conteo inválido: {c}")))
    }

    fn prune_in_tx(
        conn: &Connection,
        active_session_id: Option<i64>,
        now: i64,
        limits: ReviewStorageLimits,
    ) -> Result<PruneReport, ReviewPersistenceError> {
        let ttl_cutoff = now.saturating_sub(limits.inactive_ttl_secs);
        let grace_cutoff = now.saturating_sub(limits.active_instance_grace_secs);

        // Step A: Delete expired inactive sessions (never delete active_session_id).
        let expired_sessions_deleted = conn.execute(
            "DELETE FROM review_sessions
             WHERE updated_at < ?1 AND (?2 IS NULL OR id != ?2)",
            params![ttl_cutoff, active_session_id],
        )?;

        let mut remaining_sessions = count_sessions(conn)?;
        let mut overflow_sessions_deleted = 0usize;

        // Step B: Enforce max_sessions by evicting oldest eligible non-grace sessions.
        if remaining_sessions > limits.max_sessions {
            let need = remaining_sessions - limits.max_sessions;
            let mut stmt = conn.prepare(
                "SELECT id FROM review_sessions
                 WHERE (?1 IS NULL OR id != ?1) AND updated_at < ?2
                 ORDER BY updated_at ASC, id ASC
                 LIMIT ?3",
            )?;
            let ids: Vec<i64> = stmt
                .query_map(params![active_session_id, grace_cutoff, need as i64], |r| {
                    r.get(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                overflow_sessions_deleted +=
                    conn.execute("DELETE FROM review_sessions WHERE id = ?1", params![id])?;
            }
            remaining_sessions = count_sessions(conn)?;
        }

        let mut remaining_files = count_files(conn)?;
        let mut file_cap_sessions_deleted = 0usize;

        // Step C: Enforce max_files by evicting oldest eligible non-grace sessions with files.
        if remaining_files > limits.max_files {
            let mut stmt = conn.prepare(
                "SELECT s.id, COUNT(f.file_path) AS file_cnt
                 FROM review_sessions s
                 INNER JOIN review_files f ON f.session_id = s.id
                 WHERE (?1 IS NULL OR s.id != ?1) AND s.updated_at < ?2
                 GROUP BY s.id
                 ORDER BY s.updated_at ASC, s.id ASC",
            )?;
            let candidates: Vec<(i64, usize)> = stmt
                .query_map(params![active_session_id, grace_cutoff], |r| {
                    let id: i64 = r.get(0)?;
                    let cnt: i64 = r.get(1)?;
                    Ok((id, usize::try_from(cnt).unwrap_or(0)))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, cnt) in candidates {
                if remaining_files <= limits.max_files {
                    break;
                }
                let deleted =
                    conn.execute("DELETE FROM review_sessions WHERE id = ?1", params![id])?;
                if deleted > 0 {
                    file_cap_sessions_deleted += deleted;
                    remaining_files = remaining_files.saturating_sub(cnt);
                }
            }
            remaining_sessions = count_sessions(conn)?;
            remaining_files = count_files(conn)?;
        }

        Ok(PruneReport {
            expired_sessions_deleted,
            overflow_sessions_deleted,
            file_cap_sessions_deleted,
            remaining_sessions,
            remaining_files,
        })
    }

    fn get_or_create_review_session_conn(
        conn: &Connection,
        context: &ReviewContext,
        now: i64,
        limits: ReviewStorageLimits,
    ) -> Result<PersistedReviewSession, ReviewPersistenceError> {
        validate_context_for_write(context)?;
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;

        if let Some(row) = read_session_header(conn, context.key())? {
            let loaded = load_session_from_row(conn, row)?;
            tx.commit()?;
            return Ok(loaded);
        }

        let mut session_count = count_sessions(conn)?;
        if session_count >= limits.max_sessions {
            // Try freeing inactive/expired sessions first; never touch protected sessions.
            let target_limits = ReviewStorageLimits {
                max_sessions: limits.max_sessions.saturating_sub(1),
                ..limits
            };
            let _ = prune_in_tx(conn, None, now, target_limits)?;
            session_count = count_sessions(conn)?;
            if session_count >= limits.max_sessions {
                return Err(ReviewPersistenceError::StorageLimitReached {
                    kind: StorageLimitKind::MaxSessions,
                    current: session_count.saturating_add(1),
                    limit: limits.max_sessions,
                });
            }
        }

        conn.execute(
            "INSERT INTO review_sessions (
                repo_instance_id, worktree_root, repo_common_dir, branch_key,
                head_oid, object_format, scope, schema_version,
                session_epoch, mutation_version, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, 1, ?9)",
            params![
                context.key().repo_instance_id(),
                context.key().worktree_root(),
                context.repo_common_dir(),
                context.key().branch_key(),
                context.head_oid(),
                encode_object_format(context.object_format()),
                encode_review_scope(context.scope()),
                i64::from(REVIEW_SCHEMA_VERSION),
                now,
            ],
        )?;
        let session_id = conn.last_insert_rowid();
        tx.commit()?;

        Ok(PersistedReviewSession {
            session_id,
            mutation_version: 1,
            session: ReviewSession::new(context.clone(), now),
        })
    }

    fn load_review_session_conn(
        conn: &Connection,
        key: &ReviewContextKey,
    ) -> Result<Option<PersistedReviewSession>, ReviewPersistenceError> {
        validate_review_schema_version(conn)?;
        let Some(row) = read_session_header(conn, key)? else {
            return Ok(None);
        };
        load_session_from_row(conn, row).map(Some)
    }

    fn count_net_new_files_in_session(
        conn: &Connection,
        session_id: i64,
        entries: &[ReviewedFileEntry],
    ) -> Result<usize, ReviewPersistenceError> {
        let mut unique_paths: HashSet<&str> = HashSet::with_capacity(entries.len());
        for entry in entries {
            unique_paths.insert(entry.file_path.as_str());
        }
        let mut stmt =
            conn.prepare("SELECT 1 FROM review_files WHERE session_id = ?1 AND file_path = ?2")?;
        let mut net_new = 0usize;
        for path in unique_paths {
            let exists = stmt
                .query_row(params![session_id, path], |_| Ok(()))
                .optional()?
                .is_some();
            if !exists {
                net_new += 1;
            }
        }
        Ok(net_new)
    }

    fn upsert_reviewed_files_batch_conn(
        conn: &Connection,
        expected: ReviewSessionVersion,
        entries: &[ReviewedFileEntry],
        now: i64,
        limits: ReviewStorageLimits,
    ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let meta = verify_expected_version(conn, expected)?;

        for entry in entries {
            validate_entry_for_write(entry, meta.object_format)?;
        }
        if entries.is_empty() {
            tx.commit()?;
            return Ok(expected);
        }

        let net_new = count_net_new_files_in_session(conn, expected.session_id, entries)?;
        if net_new > 0 {
            let mut total_files = count_files(conn)?;
            if total_files.saturating_add(net_new) > limits.max_files {
                let target_max_files = limits.max_files.saturating_sub(net_new);
                let target_limits = ReviewStorageLimits {
                    max_files: target_max_files,
                    ..limits
                };
                let _ = prune_in_tx(conn, Some(expected.session_id), now, target_limits)?;
                total_files = count_files(conn)?;
                if total_files.saturating_add(net_new) > limits.max_files {
                    return Err(ReviewPersistenceError::StorageLimitReached {
                        kind: StorageLimitKind::MaxFiles,
                        current: total_files.saturating_add(net_new),
                        limit: limits.max_files,
                    });
                }
            }
        }

        {
            let mut stmt = conn.prepare(
                "INSERT INTO review_files (
                    session_id, file_path, head_blob_oid, index_blob_oid,
                    worktree_content_kind, worktree_content_oid,
                    head_mode, index_mode, worktree_mode,
                    change_kind, original_path, target_scope,
                    reviewed_at, last_verified_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(session_id, file_path) DO UPDATE SET
                    head_blob_oid = excluded.head_blob_oid,
                    index_blob_oid = excluded.index_blob_oid,
                    worktree_content_kind = excluded.worktree_content_kind,
                    worktree_content_oid = excluded.worktree_content_oid,
                    head_mode = excluded.head_mode,
                    index_mode = excluded.index_mode,
                    worktree_mode = excluded.worktree_mode,
                    change_kind = excluded.change_kind,
                    original_path = excluded.original_path,
                    target_scope = excluded.target_scope,
                    reviewed_at = excluded.reviewed_at,
                    last_verified_at = excluded.last_verified_at",
            )?;
            for entry in entries {
                let fp = &entry.fingerprint;
                let (wt_kind, wt_oid) = encode_worktree_content(&fp.worktree_content);
                stmt.execute(params![
                    expected.session_id,
                    entry.file_path,
                    fp.head_blob_oid,
                    fp.index_blob_oid,
                    wt_kind,
                    wt_oid,
                    fp.head_mode.map(i64::from),
                    fp.index_mode.map(i64::from),
                    fp.worktree_mode.map(i64::from),
                    encode_change_kind(fp.change_kind),
                    fp.original_path,
                    encode_target_scope(fp.target_scope),
                    entry.reviewed_at,
                    entry.last_verified_at,
                ])?;
            }
        }

        let new_mutation_version = expected.mutation_version.checked_add(1).ok_or_else(|| {
            ReviewPersistenceError::InvalidStoredData("mutation_version overflow".to_string())
        })?;
        let changed = conn.execute(
            "UPDATE review_sessions
             SET mutation_version = ?1, updated_at = ?2
             WHERE id = ?3 AND session_epoch = ?4 AND mutation_version = ?5",
            params![
                new_mutation_version,
                now,
                expected.session_id,
                expected.session_epoch as i64,
                expected.mutation_version,
            ],
        )?;
        if changed != 1 {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch: expected.session_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version: expected.mutation_version,
            });
        }
        tx.commit()?;
        Ok(ReviewSessionVersion {
            session_id: expected.session_id,
            session_epoch: expected.session_epoch,
            mutation_version: new_mutation_version,
        })
    }

    fn delete_reviewed_file_conn(
        conn: &Connection,
        expected: ReviewSessionVersion,
        file_path: &str,
        now: i64,
    ) -> Result<(bool, ReviewSessionVersion), ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let _ = verify_expected_version(conn, expected)?;

        let deleted = conn.execute(
            "DELETE FROM review_files WHERE session_id = ?1 AND file_path = ?2",
            params![expected.session_id, file_path],
        )? > 0;

        let new_mutation_version = expected.mutation_version.checked_add(1).ok_or_else(|| {
            ReviewPersistenceError::InvalidStoredData("mutation_version overflow".to_string())
        })?;
        let changed = conn.execute(
            "UPDATE review_sessions
             SET mutation_version = ?1, updated_at = ?2
             WHERE id = ?3 AND session_epoch = ?4 AND mutation_version = ?5",
            params![
                new_mutation_version,
                now,
                expected.session_id,
                expected.session_epoch as i64,
                expected.mutation_version,
            ],
        )?;
        if changed != 1 {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch: expected.session_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version: expected.mutation_version,
            });
        }
        tx.commit()?;
        Ok((
            deleted,
            ReviewSessionVersion {
                session_id: expected.session_id,
                session_epoch: expected.session_epoch,
                mutation_version: new_mutation_version,
            },
        ))
    }

    fn reset_review_session_conn(
        conn: &Connection,
        expected: ReviewSessionVersion,
        now: i64,
    ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let _ = verify_expected_version(conn, expected)?;

        conn.execute(
            "DELETE FROM review_files WHERE session_id = ?1",
            params![expected.session_id],
        )?;
        let new_epoch = expected.session_epoch.checked_add(1).ok_or_else(|| {
            ReviewPersistenceError::InvalidStoredData("session_epoch overflow".to_string())
        })?;
        let new_mutation_version = expected.mutation_version.checked_add(1).ok_or_else(|| {
            ReviewPersistenceError::InvalidStoredData("mutation_version overflow".to_string())
        })?;
        let changed = conn.execute(
            "UPDATE review_sessions
             SET session_epoch = ?1, mutation_version = ?2, updated_at = ?3
             WHERE id = ?4 AND session_epoch = ?5 AND mutation_version = ?6",
            params![
                new_epoch as i64,
                new_mutation_version,
                now,
                expected.session_id,
                expected.session_epoch as i64,
                expected.mutation_version,
            ],
        )?;
        if changed != 1 {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch: expected.session_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version: expected.mutation_version,
            });
        }
        tx.commit()?;
        Ok(ReviewSessionVersion {
            session_id: expected.session_id,
            session_epoch: new_epoch,
            mutation_version: new_mutation_version,
        })
    }

    fn update_review_context_metadata_conn(
        conn: &Connection,
        expected: ReviewSessionVersion,
        new_head_oid: Option<&str>,
        new_repo_common_dir: Option<&str>,
        now: i64,
    ) -> Result<ReviewSessionVersion, ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let meta = verify_expected_version(conn, expected)?;

        validate_opt_oid(new_head_oid, meta.object_format, "head_oid", true)?;
        let branch = BranchRef::from_branch_key(&meta.branch_key).map_err(|e| {
            ReviewPersistenceError::InvalidStoredData(format!(
                "branch_key inválido ({:?}): {e:?}",
                meta.branch_key
            ))
        })?;
        match branch {
            BranchRef::Unborn(_) if new_head_oid.is_some() => {
                return Err(ReviewPersistenceError::InvalidInput(
                    "Unborn HEAD no admite head_oid".to_string(),
                ));
            }
            BranchRef::Detached { head_oid } if new_head_oid != Some(head_oid.as_str()) => {
                return Err(ReviewPersistenceError::InvalidInput(
                    "Detached HEAD no admite cambiar head_oid dentro de la misma sesión"
                        .to_string(),
                ));
            }
            _ => {}
        }
        if let Some(dir) = new_repo_common_dir
            && dir.trim().is_empty()
        {
            return Err(ReviewPersistenceError::InvalidInput(
                "repo_common_dir no puede estar vacío".to_string(),
            ));
        }

        let new_mutation_version = expected.mutation_version.checked_add(1).ok_or_else(|| {
            ReviewPersistenceError::InvalidStoredData("mutation_version overflow".to_string())
        })?;
        let changed = match new_repo_common_dir {
            Some(dir) => conn.execute(
                "UPDATE review_sessions
                 SET head_oid = ?1, repo_common_dir = ?2, mutation_version = ?3, updated_at = ?4
                 WHERE id = ?5 AND session_epoch = ?6 AND mutation_version = ?7",
                params![
                    new_head_oid,
                    dir,
                    new_mutation_version,
                    now,
                    expected.session_id,
                    expected.session_epoch as i64,
                    expected.mutation_version,
                ],
            )?,
            None => conn.execute(
                "UPDATE review_sessions
                 SET head_oid = ?1, mutation_version = ?2, updated_at = ?3
                 WHERE id = ?4 AND session_epoch = ?5 AND mutation_version = ?6",
                params![
                    new_head_oid,
                    new_mutation_version,
                    now,
                    expected.session_id,
                    expected.session_epoch as i64,
                    expected.mutation_version,
                ],
            )?,
        };
        if changed != 1 {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch: expected.session_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version: expected.mutation_version,
            });
        }
        tx.commit()?;
        Ok(ReviewSessionVersion {
            session_id: expected.session_id,
            session_epoch: expected.session_epoch,
            mutation_version: new_mutation_version,
        })
    }

    fn delete_review_session_conn(
        conn: &Connection,
        expected: ReviewSessionVersion,
    ) -> Result<(), ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let _ = verify_expected_version(conn, expected)?;

        let changed = conn.execute(
            "DELETE FROM review_sessions
             WHERE id = ?1 AND session_epoch = ?2 AND mutation_version = ?3",
            params![
                expected.session_id,
                expected.session_epoch as i64,
                expected.mutation_version,
            ],
        )?;
        if changed != 1 {
            return Err(ReviewPersistenceError::StaleSessionVersion {
                session_id: expected.session_id,
                expected_epoch: expected.session_epoch,
                actual_epoch: expected.session_epoch,
                expected_mutation_version: expected.mutation_version,
                actual_mutation_version: expected.mutation_version,
            });
        }
        tx.commit()?;
        Ok(())
    }

    fn prune_review_storage_conn(
        conn: &Connection,
        active_session_id: Option<i64>,
        now: i64,
        limits: ReviewStorageLimits,
    ) -> Result<PruneReport, ReviewPersistenceError> {
        let tx = ImmediateTx::begin(conn)?;
        validate_review_schema_version(conn)?;
        let report = prune_in_tx(conn, active_session_id, now, limits)?;
        tx.commit()?;
        Ok(report)
    }
}

#[cfg(test)]
pub(crate) use store::*;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rusqlite::{Connection, params};

    use super::*;
    use crate::features::review::model::{
        BranchRef, ContentFingerprint, GitObjectFormat, ReviewChangeKind, ReviewContext,
        ReviewScope, ReviewTargetScope, ReviewedFileEntry, WorktreeContentIdentity,
    };
    use crate::persistence::{Database, EditorPreset, ThemeMode};

    struct TempDbDir(PathBuf);

    impl TempDbDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(1);
            let dir = std::env::temp_dir().join(format!(
                "gitviewer_s4_db_{label}_{}_{nonce}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp db dir");
            Self(dir)
        }

        fn db_path(&self) -> PathBuf {
            self.0.join("git_diff_ui.sqlite")
        }
    }

    impl Drop for TempDbDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn oid1(ch: char) -> String {
        std::iter::repeat_n(ch, 40).collect()
    }

    fn oid256(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn make_ctx(
        repo_id: &str,
        worktree: &str,
        common_dir: &str,
        fmt: GitObjectFormat,
        branch: BranchRef,
        head_oid: Option<String>,
    ) -> ReviewContext {
        ReviewContext::new(
            repo_id.to_string(),
            worktree.to_string(),
            common_dir.to_string(),
            fmt,
            branch,
            head_oid,
            ReviewScope::WorkingTree,
        )
        .expect("valid context")
    }

    fn make_entry(
        path: &str,
        head_index: (Option<String>, Option<String>),
        worktree_content: WorktreeContentIdentity,
        change_kind: ReviewChangeKind,
        original_path: Option<String>,
        target_scope: ReviewTargetScope,
        timestamps: (i64, i64),
    ) -> ReviewedFileEntry {
        let (head_oid, index_oid) = head_index;
        let (reviewed_at, last_verified_at) = timestamps;
        ReviewedFileEntry {
            file_path: path.to_string(),
            fingerprint: ContentFingerprint {
                head_blob_oid: head_oid,
                index_blob_oid: index_oid,
                worktree_content,
                head_mode: Some(0o100644),
                index_mode: Some(0o100644),
                worktree_mode: Some(0o100644),
                change_kind,
                original_path,
                target_scope,
            },
            reviewed_at,
            last_verified_at,
        }
    }

    #[test]
    fn t00_review_store_is_send_for_off_main_thread_worker() {
        fn assert_send<T: Send>() {}
        assert_send::<ReviewStore>();
        assert_send::<PersistedReviewSession>();
        assert_send::<ReviewPersistenceError>();
    }

    // 1. Fresh DB init (in-memory + real WAL file)
    #[test]
    fn t01_fresh_db_initializes_schema_foreign_keys_and_wal() {
        let mem = Database::open_in_memory().expect("open_in_memory");
        let fk: i64 = mem
            .conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        assert_eq!(
            mem.get_setting(REVIEW_SCHEMA_VERSION_KEY).as_deref(),
            Some(REVIEW_SCHEMA_VERSION_STR)
        );
        assert!(review_table_exists(&mem.conn, "review_sessions").unwrap());
        assert!(review_table_exists(&mem.conn, "review_files").unwrap());

        let tmp = TempDbDir::new("t01_wal");
        let disk = Database::open_at_path(&tmp.db_path()).expect("open_at_path");
        let mode: String = disk
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        let fk_disk: i64 = disk
            .conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        assert_eq!(fk_disk, 1);
        assert_eq!(
            disk.get_setting(REVIEW_SCHEMA_VERSION_KEY).as_deref(),
            Some("1")
        );
    }

    // 2, 3 & 4. Upgrade over previous-version DB, repeated init idempotency, preserve existing tables
    #[test]
    fn t02_t03_t04_upgrade_idempotent_init_and_preserve_existing_data() {
        let tmp = TempDbDir::new("t02_upgrade");
        let db_path = tmp.db_path();
        {
            // Simulate legacy DB with only settings, projects, git_shortcuts (no review tables).
            let raw = Connection::open(&db_path).expect("raw open");
            raw.execute_batch(
                "
                CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE projects (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT UNIQUE NOT NULL,
                    name TEXT NOT NULL,
                    alias TEXT NOT NULL DEFAULT '',
                    tag TEXT NOT NULL DEFAULT '',
                    color TEXT NOT NULL DEFAULT '',
                    is_favorite INTEGER NOT NULL DEFAULT 0,
                    added_at INTEGER NOT NULL,
                    last_opened_at INTEGER
                );
                CREATE TABLE git_shortcuts (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    command TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                INSERT INTO settings (key, value) VALUES ('theme', 'light');
                INSERT INTO settings (key, value) VALUES ('editor_preset', 'zed');
                INSERT INTO projects (path, name, alias, tag, color, is_favorite, added_at)
                    VALUES ('/repos/demo', 'demo', 'Demo', 'Work', '#112233', 1, 1000);
                INSERT INTO git_shortcuts (title, description, command, created_at, updated_at)
                    VALUES ('Status', 'Short', 'git status -sb', 1000, 1000);
                ",
            )
            .unwrap();
        }

        let db = Database::open_at_path(&db_path).expect("upgrade open");
        assert_eq!(db.load_settings().theme, ThemeMode::Light);
        assert_eq!(db.load_settings().editor_preset, EditorPreset::Zed);
        assert_eq!(db.list_projects().len(), 1);
        assert_eq!(db.list_projects()[0].alias, "Demo");
        assert_eq!(db.list_git_shortcuts().len(), 1);
        assert_eq!(db.list_git_shortcuts()[0].title, "Status");
        assert_eq!(
            db.get_setting(REVIEW_SCHEMA_VERSION_KEY).as_deref(),
            Some("1")
        );

        let ctx = make_ctx(
            "repo-up",
            "/repos/demo",
            "/repos/demo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let session = db
            .get_or_create_review_session(&ctx, 100, ReviewStorageLimits::default())
            .expect("create session");
        let entry = make_entry(
            "src/lib.rs",
            (Some(oid1('2')), Some(oid1('2'))),
            WorktreeContentIdentity::RawBlobOid(oid1('3')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (101, 102),
        );
        db.upsert_reviewed_file(
            session.version(),
            &entry,
            103,
            ReviewStorageLimits::default(),
        )
        .expect("upsert");

        // Repeated idempotent schema initialization preserves everything.
        init_review_schema(&db.conn).expect("second init");
        init_review_schema(&db.conn).expect("third init");

        let reloaded = db
            .load_review_session(ctx.key())
            .expect("reload")
            .expect("present");
        assert_eq!(reloaded.session.entries().len(), 1);
        assert_eq!(db.list_projects().len(), 1);
        assert_eq!(db.list_git_shortcuts().len(), 1);
        assert_eq!(db.load_settings().theme, ThemeMode::Light);
    }

    // 5 & 6. Session creation + full restore without modifying last_verified_at
    #[test]
    fn t05_t06_create_and_restore_without_mutating_last_verified_at() {
        let db = Database::open_in_memory().expect("open");
        let ctx = make_ctx(
            "repo-a",
            "/wt/a",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('a')),
        );
        let s1 = db
            .get_or_create_review_session(&ctx, 1_000, ReviewStorageLimits::default())
            .expect("create");
        let s2 = db
            .get_or_create_review_session(&ctx, 2_000, ReviewStorageLimits::default())
            .expect("idempotent get");
        assert_eq!(s1.session_id, s2.session_id);
        assert_eq!(s1.mutation_version, s2.mutation_version);
        assert_eq!(s2.session.updated_at(), 1_000);

        let entry = make_entry(
            "src/app.rs",
            (Some(oid1('b')), Some(oid1('c'))),
            WorktreeContentIdentity::RawBlobOid(oid1('d')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (1_010, 1_020),
        );
        let v2 = db
            .upsert_reviewed_file(s1.version(), &entry, 1_050, ReviewStorageLimits::default())
            .expect("save");
        assert_eq!(v2.mutation_version, 2);

        let loaded = db
            .load_review_session(ctx.key())
            .expect("load")
            .expect("exists");
        assert_eq!(loaded.session_id, s1.session_id);
        assert_eq!(loaded.mutation_version, 2);
        assert_eq!(loaded.session.updated_at(), 1_050);
        let got = loaded.session.entry("src/app.rs").expect("entry");
        assert_eq!(got, &entry);
        assert_eq!(got.last_verified_at, 1_020);
    }

    // 7. Round-trip of ALL 6 WorktreeContentIdentity variants (Unverifiable rejected in DB)
    #[test]
    fn t07_roundtrip_all_worktree_content_identity_variants() {
        let db = Database::open_in_memory().expect("open");
        let ctx = make_ctx(
            "repo-v",
            "/wt",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let mut ver = db
            .get_or_create_review_session(&ctx, 100, ReviewStorageLimits::default())
            .unwrap()
            .version();

        let variants = [
            (
                "deleted.rs",
                WorktreeContentIdentity::Absent,
                ReviewChangeKind::Deleted,
                None,
            ),
            (
                "index.rs",
                WorktreeContentIdentity::GitIndexOid(oid1('2')),
                ReviewChangeKind::Modified,
                None,
            ),
            (
                "raw.rs",
                WorktreeContentIdentity::RawBlobOid(oid1('3')),
                ReviewChangeKind::Modified,
                None,
            ),
            (
                "link",
                WorktreeContentIdentity::SymlinkTargetOid(oid1('4')),
                ReviewChangeKind::TypeChanged,
                None,
            ),
            (
                "submod",
                WorktreeContentIdentity::SubmoduleCommitOid(oid1('5')),
                ReviewChangeKind::Renamed,
                Some("old_submod".to_string()),
            ),
        ];

        for (i, (path, content, kind, orig)) in variants.iter().enumerate() {
            let entry = make_entry(
                path,
                (Some(oid1('a')), Some(oid1('b'))),
                content.clone(),
                *kind,
                orig.clone(),
                ReviewTargetScope::CombinedWorkingTree,
                (100 + i as i64, 200 + i as i64),
            );
            ver = db
                .upsert_reviewed_file(ver, &entry, 300 + i as i64, ReviewStorageLimits::default())
                .expect("upsert variant");
        }

        // Unverifiable codec round-trips explicitly, and persistence refuses to store it as reviewed.
        let (ukind, uoid) = encode_worktree_content(&WorktreeContentIdentity::Unverifiable);
        assert_eq!(ukind, "unverifiable");
        assert_eq!(uoid, None);
        assert_eq!(
            decode_worktree_content(ukind, None, GitObjectFormat::Sha1).unwrap(),
            WorktreeContentIdentity::Unverifiable
        );
        let bad_entry = make_entry(
            "huge.bin",
            (None, None),
            WorktreeContentIdentity::Unverifiable,
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (400, 400),
        );
        assert_eq!(
            db.upsert_reviewed_file(ver, &bad_entry, 401, ReviewStorageLimits::default())
                .unwrap_err(),
            ReviewPersistenceError::UncertifiableEntry {
                file_path: "huge.bin".to_string()
            }
        );

        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(loaded.session.entries().len(), variants.len());
        for (path, expected_content, expected_kind, expected_orig) in variants {
            let got = loaded.session.entry(path).expect("variant present");
            assert_eq!(got.fingerprint.worktree_content, expected_content);
            assert_eq!(got.fingerprint.change_kind, expected_kind);
            assert_eq!(got.fingerprint.original_path, expected_orig);
        }
    }

    // 8. SHA-1 and SHA-256 round-trip
    #[test]
    fn t08_sha1_and_sha256_roundtrip_and_mismatch_rejection() {
        let db = Database::open_in_memory().expect("open");
        let ctx1 = make_ctx(
            "repo-1",
            "/wt1",
            "/wt1/.git",
            GitObjectFormat::Sha1,
            BranchRef::Detached {
                head_oid: oid1('1'),
            },
            Some(oid1('1')),
        );
        let ctx256 = make_ctx(
            "repo-256",
            "/wt256",
            "/wt256/.git",
            GitObjectFormat::Sha256,
            BranchRef::Detached {
                head_oid: oid256('2'),
            },
            Some(oid256('2')),
        );

        let s1 = db
            .get_or_create_review_session(&ctx1, 10, ReviewStorageLimits::default())
            .unwrap();
        let s256 = db
            .get_or_create_review_session(&ctx256, 10, ReviewStorageLimits::default())
            .unwrap();

        let e256 = make_entry(
            "main.rs",
            (Some(oid256('a')), Some(oid256('b'))),
            WorktreeContentIdentity::RawBlobOid(oid256('c')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::StagedOnly,
            (11, 12),
        );
        db.upsert_reviewed_file(s256.version(), &e256, 13, ReviewStorageLimits::default())
            .unwrap();

        // Wrong OID length rejected for SHA-1 session.
        let wrong_for_sha1 = make_entry(
            "main.rs",
            (Some(oid256('a')), None),
            WorktreeContentIdentity::RawBlobOid(oid1('d')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::UnstagedOnly,
            (11, 12),
        );
        assert!(matches!(
            db.upsert_reviewed_file(
                s1.version(),
                &wrong_for_sha1,
                14,
                ReviewStorageLimits::default()
            ),
            Err(ReviewPersistenceError::InvalidInput(_))
        ));

        let loaded = db.load_review_session(ctx256.key()).unwrap().unwrap();
        assert_eq!(
            loaded.session.context().object_format(),
            GitObjectFormat::Sha256
        );
        assert_eq!(loaded.session.entry("main.rs").unwrap(), &e256);
    }

    // 9, 10, 11 & 12. Isolation across branches, repos, worktrees, and replaced repo at same path
    #[test]
    fn t09_t10_t11_t12_context_isolation() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();

        let c_main = make_ctx(
            "repo-1",
            "/wt/main",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let c_feat = make_ctx(
            "repo-1",
            "/wt/main",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("feat".to_string()),
            Some(oid1('1')),
        );
        let c_unborn = make_ctx(
            "repo-1",
            "/wt/main",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Unborn("init".to_string()),
            None,
        );
        let c_wt2 = make_ctx(
            "repo-1",
            "/wt/linked",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let c_other_repo = make_ctx(
            "repo-2",
            "/wt/main",
            "/repo/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );

        let all = [&c_main, &c_feat, &c_unborn, &c_wt2, &c_other_repo];
        let mut ids = Vec::new();
        for (idx, ctx) in all.iter().enumerate() {
            let s = db
                .get_or_create_review_session(ctx, 100 + idx as i64, limits)
                .unwrap();
            let entry = make_entry(
                &format!("file_{idx}.rs"),
                (None, None),
                WorktreeContentIdentity::RawBlobOid(oid1(
                    char::from_digit(idx as u32 + 1, 16).unwrap(),
                )),
                ReviewChangeKind::Untracked,
                None,
                ReviewTargetScope::CombinedWorkingTree,
                (100, 100),
            );
            db.upsert_reviewed_file(s.version(), &entry, 200, limits)
                .unwrap();
            ids.push(s.session_id);
        }

        // All 5 session IDs must be distinct.
        let unique: std::collections::HashSet<i64> = ids.into_iter().collect();
        assert_eq!(unique.len(), 5);

        for (idx, ctx) in all.iter().enumerate() {
            let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
            assert_eq!(loaded.session.entries().len(), 1);
            assert!(loaded.session.entry(&format!("file_{idx}.rs")).is_some());
        }
    }

    // 13, 14 & 15. Individual update, individual delete, session reset + metadata update
    #[test]
    fn t13_t14_t15_update_delete_reset_and_metadata_update() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-u",
            "/wt",
            "/wt/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let s = db.get_or_create_review_session(&ctx, 10, limits).unwrap();
        let e1 = make_entry(
            "a.rs",
            (Some(oid1('1')), Some(oid1('1'))),
            WorktreeContentIdentity::RawBlobOid(oid1('2')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (10, 10),
        );
        let e2 = make_entry(
            "b.rs",
            (Some(oid1('3')), Some(oid1('3'))),
            WorktreeContentIdentity::RawBlobOid(oid1('4')),
            ReviewChangeKind::Modified,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (11, 11),
        );
        let v = db
            .upsert_reviewed_files_batch(s.version(), &[e1.clone(), e2.clone()], 12, limits)
            .unwrap();

        // Update only a.rs; b.rs remains untouched.
        let e1_updated = ReviewedFileEntry {
            last_verified_at: 99,
            ..e1
        };
        let v = db.upsert_reviewed_file(v, &e1_updated, 20, limits).unwrap();
        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(loaded.session.entry("a.rs").unwrap().last_verified_at, 99);
        assert_eq!(loaded.session.entry("b.rs").unwrap(), &e2);

        // Update context metadata (partial commit moved HEAD).
        let v = db
            .update_review_context_metadata(v, Some(&oid1('f')), Some("/new/.git"), 25)
            .unwrap();
        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(
            loaded.session.context().head_oid(),
            Some(oid1('f').as_str())
        );
        assert_eq!(loaded.session.context().repo_common_dir(), "/new/.git");

        // Delete individual file.
        let (deleted, v) = db.delete_reviewed_file(v, "b.rs", 30).unwrap();
        assert!(deleted);
        let (deleted_again, v) = db.delete_reviewed_file(v, "b.rs", 31).unwrap();
        assert!(!deleted_again);
        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert!(loaded.session.entry("b.rs").is_none());
        assert!(loaded.session.entry("a.rs").is_some());

        // Reset session clears files and bumps epoch + mutation_version.
        let v_after_reset = db.reset_review_session(v, 40).unwrap();
        assert_eq!(v_after_reset.session_epoch, v.session_epoch + 1);
        assert_eq!(v_after_reset.mutation_version, v.mutation_version + 1);
        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert!(loaded.session.entries().is_empty());
        assert_eq!(loaded.session.session_epoch(), 2);
    }

    // 16. Reject stale writes (Mark after Unmark, Mark after Reset, deleted/pruned session)
    #[test]
    fn t16_reject_stale_writes_and_prevent_resurrection() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-s",
            "/wt",
            "/wt/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let v1 = db
            .get_or_create_review_session(&ctx, 10, limits)
            .unwrap()
            .version();
        let entry = make_entry(
            "x.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('2')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (10, 10),
        );

        let v2 = db.upsert_reviewed_file(v1, &entry, 11, limits).unwrap();
        let (_, v3) = db.delete_reviewed_file(v2, "x.rs", 12).unwrap();

        // Stale Mark captured before Unmark is rejected.
        assert!(matches!(
            db.upsert_reviewed_file(v1, &entry, 13, limits),
            Err(ReviewPersistenceError::StaleSessionVersion { .. })
        ));
        assert!(
            db.load_review_session(ctx.key())
                .unwrap()
                .unwrap()
                .session
                .entries()
                .is_empty()
        );

        // Reset bumps epoch; prior Mark/Unmark/Reset/Update all rejected.
        let v4 = db.reset_review_session(v3, 14).unwrap();
        assert!(matches!(
            db.upsert_reviewed_file(v3, &entry, 15, limits),
            Err(ReviewPersistenceError::StaleSessionVersion { .. })
        ));
        assert!(matches!(
            db.delete_reviewed_file(v3, "x.rs", 15),
            Err(ReviewPersistenceError::StaleSessionVersion { .. })
        ));
        assert!(matches!(
            db.reset_review_session(v3, 15),
            Err(ReviewPersistenceError::StaleSessionVersion { .. })
        ));

        // Delete session; stale write must NOT resurrect it.
        db.delete_review_session(v4).unwrap();
        assert_eq!(
            db.upsert_reviewed_file(v4, &entry, 20, limits).unwrap_err(),
            ReviewPersistenceError::SessionNotFound {
                session_id: v4.session_id
            }
        );
        assert!(db.load_review_session(ctx.key()).unwrap().is_none());

        // Recreate session; old handle still rejected due to new session_id.
        let recreated = db.get_or_create_review_session(&ctx, 30, limits).unwrap();
        assert_ne!(recreated.session_id, v4.session_id);
        assert_eq!(
            db.upsert_reviewed_file(v4, &entry, 31, limits).unwrap_err(),
            ReviewPersistenceError::SessionNotFound {
                session_id: v4.session_id
            }
        );
    }

    // 17 & 18. Real WAL concurrency between two separate SQLite connections + close/reopen
    #[test]
    fn t17_t18_two_real_wal_connections_concurrency_and_reopen() {
        let tmp = TempDbDir::new("t17_wal_conc");
        let db_path = tmp.db_path();
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-conc",
            "/wt/conc",
            "/wt/conc/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );

        let store_a = ReviewStore::open_path(&db_path).expect("open store A");
        let store_b = ReviewStore::open_path(&db_path).expect("open store B");

        let s_a = store_a
            .get_or_create_review_session(&ctx, 100, limits)
            .unwrap();
        let s_b = store_b
            .load_review_session(ctx.key())
            .unwrap()
            .expect("visible on B");
        assert_eq!(s_a.version(), s_b.version());

        let e_a = make_entry(
            "from_a.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('a')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (101, 101),
        );
        let e_b = make_entry(
            "from_b.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('b')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (102, 102),
        );

        // Connection A wins optimistic update.
        let v_a = store_a
            .upsert_reviewed_file(s_a.version(), &e_a, 105, limits)
            .expect("A commits");
        // Connection B holding stale version gets conflict error instead of silently clobbering.
        assert!(matches!(
            store_b.upsert_reviewed_file(s_b.version(), &e_b, 106, limits),
            Err(ReviewPersistenceError::StaleSessionVersion {
                actual_mutation_version: 2,
                ..
            })
        ));
        // B reloads and then saves cleanly.
        let reloaded_b = store_b.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(reloaded_b.version(), v_a);
        let v_b = store_b
            .upsert_reviewed_file(reloaded_b.version(), &e_b, 107, limits)
            .expect("B commits after reload");

        // Concurrent threads operating on distinct sessions in the same WAL file.
        let barrier = Arc::new(Barrier::new(2));
        let path1 = db_path.clone();
        let path2 = db_path.clone();
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let h1 = thread::spawn(move || {
            let st = ReviewStore::open_path(&path1).unwrap();
            let c = make_ctx(
                "t1",
                "/wt/t1",
                "/wt/t1/.git",
                GitObjectFormat::Sha1,
                BranchRef::Branch("main".to_string()),
                Some(oid1('1')),
            );
            b1.wait();
            let mut v = st
                .get_or_create_review_session(&c, 200, limits)
                .unwrap()
                .version();
            for i in 0..10 {
                let e = make_entry(
                    &format!("f_{i}.rs"),
                    (None, None),
                    WorktreeContentIdentity::RawBlobOid(oid1('c')),
                    ReviewChangeKind::Untracked,
                    None,
                    ReviewTargetScope::CombinedWorkingTree,
                    (200 + i, 200 + i),
                );
                v = st.upsert_reviewed_file(v, &e, 200 + i, limits).unwrap();
            }
        });
        let h2 = thread::spawn(move || {
            let st = ReviewStore::open_path(&path2).unwrap();
            let c = make_ctx(
                "t2",
                "/wt/t2",
                "/wt/t2/.git",
                GitObjectFormat::Sha1,
                BranchRef::Branch("main".to_string()),
                Some(oid1('2')),
            );
            b2.wait();
            let mut v = st
                .get_or_create_review_session(&c, 200, limits)
                .unwrap()
                .version();
            for i in 0..10 {
                let e = make_entry(
                    &format!("g_{i}.rs"),
                    (None, None),
                    WorktreeContentIdentity::RawBlobOid(oid1('d')),
                    ReviewChangeKind::Untracked,
                    None,
                    ReviewTargetScope::CombinedWorkingTree,
                    (200 + i, 200 + i),
                );
                v = st.upsert_reviewed_file(v, &e, 200 + i, limits).unwrap();
            }
        });
        h1.join().unwrap();
        h2.join().unwrap();

        // Drop all connections and reopen from disk.
        drop(store_a);
        drop(store_b);
        let reopened = ReviewStore::open_path(&db_path).expect("reopen");
        let final_s = reopened.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(final_s.version(), v_b);
        assert_eq!(final_s.session.entries().len(), 2);
        assert!(final_s.session.entry("from_a.rs").is_some());
        assert!(final_s.session.entry("from_b.rs").is_some());

        // Exercise remaining ReviewStore methods on real WAL file.
        let v_meta = reopened
            .update_review_context_metadata(final_s.version(), Some(&oid1('e')), None, 300)
            .expect("update metadata via ReviewStore");
        let (removed, v_del) = reopened
            .delete_reviewed_file(v_meta, "from_a.rs", 301)
            .expect("delete file via ReviewStore");
        assert!(removed);
        reopened
            .delete_review_session(v_del)
            .expect("delete session via ReviewStore");
        assert!(reopened.load_review_session(ctx.key()).unwrap().is_none());
    }

    // 19. Cascade deletion via ON DELETE CASCADE
    #[test]
    fn t19_cascade_delete_removes_review_files() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-cas",
            "/wt",
            "/wt/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let s = db.get_or_create_review_session(&ctx, 10, limits).unwrap();
        let entry = make_entry(
            "lib.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('2')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (10, 10),
        );
        db.upsert_reviewed_file(s.version(), &entry, 11, limits)
            .unwrap();

        db.conn
            .execute(
                "DELETE FROM review_sessions WHERE id = ?1",
                params![s.session_id],
            )
            .unwrap();
        let remaining: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM review_files WHERE session_id = ?1",
                params![s.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining, 0);
    }

    // 20, 21 & 22. TTL pruning, session/file limits, and active session protection
    #[test]
    fn t20_t21_t22_ttl_limits_and_active_session_protection() {
        let db = Database::open_in_memory().expect("open");
        let now = 10_000_000i64;
        let ttl_old = now - INACTIVE_SESSION_TTL_SECS - 10;
        let past_grace = now - OTHER_INSTANCE_ACTIVE_GRACE_SECS - 10;
        let within_grace = now - 60;

        let default_limits = ReviewStorageLimits::default();

        // Active session is even older than TTL — must NEVER be deleted.
        let active_ctx = make_ctx(
            "active",
            "/wt/active",
            "/wt/active/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let active = db
            .get_or_create_review_session(&active_ctx, ttl_old, default_limits)
            .unwrap();

        let expired_ctx = make_ctx(
            "expired",
            "/wt/expired",
            "/wt/expired/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('2')),
        );
        let _expired = db
            .get_or_create_review_session(&expired_ctx, ttl_old, default_limits)
            .unwrap();

        let grace_ctx = make_ctx(
            "grace",
            "/wt/grace",
            "/wt/grace/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('3')),
        );
        let _grace = db
            .get_or_create_review_session(&grace_ctx, within_grace, default_limits)
            .unwrap();

        let old_ctx = make_ctx(
            "old",
            "/wt/old",
            "/wt/old/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('4')),
        );
        let old = db
            .get_or_create_review_session(&old_ctx, past_grace, default_limits)
            .unwrap();

        let report = db
            .prune_review_storage(
                Some(active.session_id),
                now,
                ReviewStorageLimits {
                    max_sessions: 2,
                    max_files: 100,
                    inactive_ttl_secs: INACTIVE_SESSION_TTL_SECS,
                    active_instance_grace_secs: OTHER_INSTANCE_ACTIVE_GRACE_SECS,
                },
            )
            .unwrap();
        assert_eq!(report.expired_sessions_deleted, 1);
        assert_eq!(report.overflow_sessions_deleted, 1);
        assert_eq!(report.remaining_sessions, 2);
        assert!(db.load_review_session(active_ctx.key()).unwrap().is_some());
        assert!(db.load_review_session(grace_ctx.key()).unwrap().is_some());
        assert!(db.load_review_session(expired_ctx.key()).unwrap().is_none());
        assert!(db.load_review_session(old_ctx.key()).unwrap().is_none());
        let _ = old;

        // File limit reached solely by active session -> explicit StorageLimitReached, no data loss.
        let tight_limits = ReviewStorageLimits {
            max_sessions: 2,
            max_files: 2,
            inactive_ttl_secs: INACTIVE_SESSION_TTL_SECS,
            active_instance_grace_secs: OTHER_INSTANCE_ACTIVE_GRACE_SECS,
        };
        let e1 = make_entry(
            "1.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('1')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (now, now),
        );
        let e2 = make_entry(
            "2.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('2')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (now, now),
        );
        let e3 = make_entry(
            "3.rs",
            (None, None),
            WorktreeContentIdentity::RawBlobOid(oid1('3')),
            ReviewChangeKind::Untracked,
            None,
            ReviewTargetScope::CombinedWorkingTree,
            (now, now),
        );
        let av = db
            .upsert_reviewed_files_batch(active.version(), &[e1.clone(), e2], now, tight_limits)
            .unwrap();
        // Updating existing file stays within cap.
        let av = db
            .upsert_reviewed_file(
                av,
                &ReviewedFileEntry {
                    last_verified_at: now + 1,
                    ..e1
                },
                now + 1,
                tight_limits,
            )
            .unwrap();
        // Adding a 3rd new file returns explicit StorageLimitReached without wiping existing rows.
        assert_eq!(
            db.upsert_reviewed_file(av, &e3, now + 2, tight_limits)
                .unwrap_err(),
            ReviewPersistenceError::StorageLimitReached {
                kind: StorageLimitKind::MaxFiles,
                current: 3,
                limit: 2,
            }
        );
        assert_eq!(
            db.load_review_session(active_ctx.key())
                .unwrap()
                .unwrap()
                .session
                .entries()
                .len(),
            2
        );
        // Session cap when grace session cannot be evicted -> StorageLimitReached.
        let extra_ctx = make_ctx(
            "extra",
            "/wt/extra",
            "/wt/extra/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('9')),
        );
        let active_fresh = db
            .update_review_context_metadata(av, Some(&oid1('1')), None, now)
            .unwrap();
        let _ = active_fresh;
        assert_eq!(
            db.get_or_create_review_session(&extra_ctx, now, tight_limits)
                .unwrap_err(),
            ReviewPersistenceError::StorageLimitReached {
                kind: StorageLimitKind::MaxSessions,
                current: 3,
                limit: 2,
            }
        );
    }

    // 23. Invalid stored data & incompatible future schema version
    #[test]
    fn t23_invalid_stored_data_and_incompatible_schema_version() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-bad",
            "/wt",
            "/wt/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("main".to_string()),
            Some(oid1('1')),
        );
        let s = db.get_or_create_review_session(&ctx, 10, limits).unwrap();

        // Inject corrupt worktree_content_kind directly via SQL.
        db.conn
            .execute(
                "INSERT INTO review_files (
                    session_id, file_path, worktree_content_kind, worktree_content_oid,
                    change_kind, target_scope, reviewed_at, last_verified_at
                 ) VALUES (?1, 'bad.rs', 'bogus_kind', NULL, 'modified', 'combined_working_tree', 1, 1)",
                params![s.session_id],
            )
            .unwrap();
        assert!(matches!(
            db.load_review_session(ctx.key()),
            Err(ReviewPersistenceError::InvalidStoredData(_))
        ));

        // Corrupt OID length on row.
        db.conn
            .execute(
                "UPDATE review_files SET worktree_content_kind = 'raw_blob_oid', worktree_content_oid = 'notanoid'
                 WHERE session_id = ?1",
                params![s.session_id],
            )
            .unwrap();
        assert!(matches!(
            db.load_review_session(ctx.key()),
            Err(ReviewPersistenceError::InvalidStoredData(_))
        ));

        // Corrupt path traversal on row.
        db.conn
            .execute(
                "UPDATE review_files SET file_path = '../escape.rs', worktree_content_oid = ?2
                 WHERE session_id = ?1",
                params![s.session_id, oid1('a')],
            )
            .unwrap();
        assert!(matches!(
            db.load_review_session(ctx.key()),
            Err(ReviewPersistenceError::InvalidStoredData(_))
        ));

        // Incompatible future schema version preserves settings/projects and never overwrites.
        let tmp = TempDbDir::new("t23_future");
        let db_path = tmp.db_path();
        {
            let d = Database::open_at_path(&db_path).unwrap();
            d.set_setting("theme", "light").unwrap();
            d.set_setting(REVIEW_SCHEMA_VERSION_KEY, "99").unwrap();
        }
        let reopened = Database::open_at_path(&db_path).expect("app still opens cleanly");
        assert_eq!(reopened.load_settings().theme, ThemeMode::Light);
        assert_eq!(
            reopened.get_setting(REVIEW_SCHEMA_VERSION_KEY).as_deref(),
            Some("99")
        );
        assert_eq!(
            reopened.load_review_session(ctx.key()).unwrap_err(),
            ReviewPersistenceError::IncompatibleSchemaVersion {
                found: "99".to_string(),
                supported: 1,
            }
        );
    }

    // 24. Unicode and special-character paths
    #[test]
    fn t24_unicode_and_special_character_paths_roundtrip() {
        let db = Database::open_in_memory().expect("open");
        let limits = ReviewStorageLimits::default();
        let ctx = make_ctx(
            "repo-uni",
            "/wt/proyecto café",
            "/wt/proyecto café/.git",
            GitObjectFormat::Sha1,
            BranchRef::Branch("feat/revisión-🚀".to_string()),
            Some(oid1('1')),
        );
        let s = db.get_or_create_review_session(&ctx, 10, limits).unwrap();
        let paths = [
            "dir con espacios/archivo 'uno'.rs",
            "docs/\"quoted\"/[brackets].md",
            "-leading-dash/archivo_café_日本語_🦀.txt",
        ];
        let mut entries = Vec::new();
        for (i, p) in paths.iter().enumerate() {
            entries.push(make_entry(
                p,
                (Some(oid1('1')), Some(oid1('2'))),
                WorktreeContentIdentity::RawBlobOid(oid1('3')),
                ReviewChangeKind::Renamed,
                Some(format!("origen/{i} 'antiguo'.txt")),
                ReviewTargetScope::CombinedWorkingTree,
                (10 + i as i64, 20 + i as i64),
            ));
        }
        db.upsert_reviewed_files_batch(s.version(), &entries, 30, limits)
            .unwrap();

        let loaded = db.load_review_session(ctx.key()).unwrap().unwrap();
        assert_eq!(loaded.session.entries().len(), paths.len());
        for expected in &entries {
            assert_eq!(loaded.session.entry(&expected.file_path), Some(expected));
        }
    }
}
