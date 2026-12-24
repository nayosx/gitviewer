use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::features::review::fingerprint::{
    FingerprintBatchOptions, FingerprintResolutionMode, RepoIdentityCache,
    ReviewVerificationOutcome, ReviewVerificationRequest, SnapshotValidationError,
    ViewedDiffSnapshot, build_review_context, compute_file_fingerprints,
    compute_file_fingerprints_with_hook, resolve_repo_identity, validate_verification_outcome,
};
use crate::features::review::model::{
    BranchRef, ContentFingerprint, GitObjectFormat, ReviewDomainError, ReviewFileStatus,
    ReviewSession, ReviewTargetScope, WorktreeContentIdentity,
};
use crate::git::executor::{CancelToken, GitError};
use crate::git::{self, BranchHeadState, GitMetaField};

struct TempRepo(PathBuf);

impl TempRepo {
    fn new(label: &str) -> (Self, String) {
        Self::new_with_args(label, &["init", "-b", "main"])
    }

    fn new_with_args(label: &str, init_args: &[&str]) -> (Self, String) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let dir = std::env::temp_dir().join(format!(
            "gitviewer_s4_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let s = dir.to_string_lossy().into_owned();
        git::run_git(&s, init_args).expect("git init");
        git::run_git(&s, &["config", "user.name", "Stage4 Bot"]).expect("user.name");
        git::run_git(&s, &["config", "user.email", "s4@example.com"]).expect("user.email");
        (Self(dir), s)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn commit_all(repo: &str, msg: &str) {
    git::run_git(repo, &["add", "-A"]).expect("git add");
    git::run_git(repo, &["commit", "-m", msg]).expect("git commit");
}

fn count_loose_objects(git_dir: &Path) -> usize {
    let objects_dir = git_dir.join("objects");
    let Ok(top) = fs::read_dir(&objects_dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in top.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if s.len() == 2
            && s.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(sub) = fs::read_dir(entry.path())
        {
            count += sub.count();
        }
    }
    count
}

fn raw_opts() -> FingerprintBatchOptions {
    FingerprintBatchOptions {
        resolution_mode: FingerprintResolutionMode::VerifyRawWorktree,
        ..Default::default()
    }
}

#[test]
fn s4_porcelain_v2_parses_all_metadata_with_zero_extra_spawns() {
    let (guard, repo) = TempRepo::new("meta_spawns");
    fs::write(guard.path().join("mod.rs"), "fn a() {}\n").unwrap();
    fs::write(guard.path().join("del.rs"), "fn d() {}\n").unwrap();
    fs::write(
        guard.path().join("old.rs"),
        "pub fn renamed() -> i32 { 7 }\n",
    )
    .unwrap();
    commit_all(&repo, "init");

    fs::write(guard.path().join("mod.rs"), "fn a() { let x = 1; }\n").unwrap();
    fs::remove_file(guard.path().join("del.rs")).unwrap();
    git::run_git(&repo, &["mv", "old.rs", "new.rs"]).unwrap();
    fs::write(guard.path().join("fresh.rs"), "pub fn fresh() {}\n").unwrap();

    // Exact spawn count (3) is verified deterministically in `stage4_fingerprint_benchmark_suite`
    // because `GIT_SPAWNS` is process-global across parallel test threads.
    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");

    assert!(matches!(
        &summary.branch_state,
        BranchHeadState::Branch { name, oid } if name == "main" && oid.len() == 40
    ));
    assert_eq!(summary.head_oid.as_deref().map(str::len), Some(40));

    let f_mod = summary.files.iter().find(|f| f.path == "mod.rs").unwrap();
    assert!(matches!(
        f_mod.git_meta.head_mode,
        GitMetaField::Present(0o100644)
    ));
    assert!(matches!(
        f_mod.git_meta.index_mode,
        GitMetaField::Present(0o100644)
    ));
    assert!(matches!(
        f_mod.git_meta.worktree_mode,
        GitMetaField::Present(0o100644)
    ));
    assert!(matches!(f_mod.git_meta.head_oid, GitMetaField::Present(ref o) if o.len() == 40));
    assert!(matches!(f_mod.git_meta.index_oid, GitMetaField::Present(ref o) if o.len() == 40));

    let f_del = summary.files.iter().find(|f| f.path == "del.rs").unwrap();
    assert!(matches!(f_del.git_meta.worktree_mode, GitMetaField::Absent));

    let f_ren = summary.files.iter().find(|f| f.path == "new.rs").unwrap();
    assert_eq!(f_ren.old_path.as_deref(), Some("old.rs"));
    assert!(
        f_ren
            .git_meta
            .rename_copy_score
            .as_deref()
            .is_some_and(|s| s.starts_with('R'))
    );

    let f_un = summary.files.iter().find(|f| f.path == "fresh.rs").unwrap();
    assert!(matches!(f_un.git_meta.head_oid, GitMetaField::Absent));
    assert!(matches!(f_un.git_meta.index_oid, GitMetaField::Absent));
    assert!(matches!(f_un.git_meta.head_mode, GitMetaField::Absent));
    assert!(matches!(f_un.git_meta.index_mode, GitMetaField::Absent));
    assert!(matches!(f_un.git_meta.worktree_mode, GitMetaField::Unknown));
}

#[test]
fn s4_stage_unstage_partial_staging_and_index_only_change() {
    let (guard, repo) = TempRepo::new("stage_partial");
    let base = "line 1\nline 2\nline 3\nline 4\nline 5\n";
    let staged_partial = "line 1 mod\nline 2\nline 3\nline 4\nline 5\n";
    let full_worktree = "line 1 mod\nline 2\nline 3\nline 4\nline 5 mod\n";
    fs::write(guard.path().join("a.txt"), base).unwrap();
    fs::write(guard.path().join("b.txt"), "b0\n").unwrap();
    commit_all(&repo, "init");

    let identity = resolve_repo_identity(&repo, None).expect("identity");

    // 1. Clean stage/unstage preserves Reviewed under VerifyRawWorktree.
    fs::write(guard.path().join("b.txt"), "b1\n").unwrap();
    let s1 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let ctx = build_review_context(&identity, &s1).unwrap();
    let mut session = ReviewSession::new(ctx, 1);

    let fp_u = compute_file_fingerprints(&identity, &s1, &["b.txt"], raw_opts(), None).unwrap();
    let b_u = fp_u.get("b.txt").unwrap().clone();
    session
        .mark_reviewed("b.txt", &b_u, b_u.clone(), 1, 2)
        .expect("mark unstaged");

    git::stage_file(&repo, "b.txt").unwrap();
    let s2 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp_s_raw = compute_file_fingerprints(&identity, &s2, &["b.txt"], raw_opts(), None).unwrap();
    assert_eq!(
        session.status_for("b.txt", fp_s_raw.get("b.txt")),
        ReviewFileStatus::Reviewed
    );

    // Tier0 GitIndexOid NEVER equates implicitly with RawBlobOid -> conservatively Outdated.
    let fp_s_t0 = compute_file_fingerprints(
        &identity,
        &s2,
        &["b.txt"],
        FingerprintBatchOptions::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        session.status_for("b.txt", fp_s_t0.get("b.txt")),
        ReviewFileStatus::Outdated
    );

    // Unstage back -> still Reviewed under VerifyRawWorktree.
    git::unstage_file(&repo, "b.txt", None).unwrap();
    let s3 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp_u2 = compute_file_fingerprints(&identity, &s3, &["b.txt"], raw_opts(), None).unwrap();
    assert_eq!(
        session.status_for("b.txt", fp_u2.get("b.txt")),
        ReviewFileStatus::Reviewed
    );

    // 2. Partial staging changes INDEX without changing HEAD or worktree -> Outdated!
    fs::write(guard.path().join("a.txt"), full_worktree).unwrap();
    let sa1 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fpa1 = compute_file_fingerprints(&identity, &sa1, &["a.txt"], raw_opts(), None).unwrap();
    let a1 = fpa1.get("a.txt").unwrap().clone();
    session
        .mark_reviewed("a.txt", &a1, a1.clone(), 1, 3)
        .expect("mark a.txt unstaged");

    // Populate index with `staged_partial` via hash-object -w (simulating `git add -p`).
    let tmp_partial = guard.path().join(".partial_tmp");
    fs::write(&tmp_partial, staged_partial).unwrap();
    let p_oid = git::run_git(&repo, &["hash-object", "-w", ".partial_tmp"])
        .unwrap()
        .trim()
        .to_string();
    fs::remove_file(&tmp_partial).unwrap();
    git::run_git(
        &repo,
        &[
            "update-index",
            "--cacheinfo",
            &format!("100644,{p_oid},a.txt"),
        ],
    )
    .unwrap();

    let sa2 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fpa2 = compute_file_fingerprints(&identity, &sa2, &["a.txt"], raw_opts(), None).unwrap();
    assert_eq!(
        session.status_for("a.txt", fpa2.get("a.txt")),
        ReviewFileStatus::Outdated,
        "index-only change (partial staging) must invalidate Reviewed"
    );
}

#[cfg(unix)]
#[test]
fn s4_file_mode_change_marks_outdated() {
    use std::os::unix::fs::PermissionsExt;

    let (guard, repo) = TempRepo::new("mode_change");
    let script = guard.path().join("run.sh");
    fs::write(&script, "#!/bin/sh\necho ok\n").unwrap();
    commit_all(&repo, "init");

    let identity = resolve_repo_identity(&repo, None).unwrap();
    fs::write(&script, "#!/bin/sh\necho changed\n").unwrap();
    let s1 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let ctx = build_review_context(&identity, &s1).unwrap();
    let mut session = ReviewSession::new(ctx, 1);
    let fp1 = compute_file_fingerprints(&identity, &s1, &["run.sh"], raw_opts(), None).unwrap();
    let f1 = fp1.get("run.sh").unwrap().clone();
    session
        .mark_reviewed("run.sh", &f1, f1.clone(), 1, 2)
        .unwrap();

    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let s2 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp2 = compute_file_fingerprints(&identity, &s2, &["run.sh"], raw_opts(), None).unwrap();
    assert_eq!(
        session.status_for("run.sh", fp2.get("run.sh")),
        ReviewFileStatus::Outdated
    );
}

#[test]
fn s4_crlf_vs_lf_and_autocrlf_handled_conservatively() {
    let (guard, repo) = TempRepo::new("crlf_autocrlf");
    fs::write(guard.path().join("eol.txt"), "hello\nworld\n").unwrap();
    commit_all(&repo, "init");

    let identity = resolve_repo_identity(&repo, None).unwrap();
    fs::write(guard.path().join("eol.txt"), "hello\nworld!\n").unwrap();
    let s1 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let ctx = build_review_context(&identity, &s1).unwrap();
    let mut session = ReviewSession::new(ctx, 1);

    let fp1 = compute_file_fingerprints(&identity, &s1, &["eol.txt"], raw_opts(), None).unwrap();
    let f1 = fp1.get("eol.txt").unwrap().clone();
    session
        .mark_reviewed("eol.txt", &f1, f1.clone(), 1, 2)
        .unwrap();

    // Change LF -> CRLF: raw OID changes -> Outdated.
    fs::write(guard.path().join("eol.txt"), "hello\r\nworld!\r\n").unwrap();
    let s2 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp2 = compute_file_fingerprints(&identity, &s2, &["eol.txt"], raw_opts(), None).unwrap();
    assert_eq!(
        session.status_for("eol.txt", fp2.get("eol.txt")),
        ReviewFileStatus::Outdated
    );

    // Enable core.autocrlf=true and stage CRLF file: Git normalizes index to LF,
    // so raw CRLF worktree OID != index LF OID -> conservatively unsplit() == false -> Outdated!
    git::run_git(&repo, &["config", "core.autocrlf", "true"]).unwrap();
    git::stage_file(&repo, "eol.txt").unwrap();
    let s3 = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp3 = compute_file_fingerprints(&identity, &s3, &["eol.txt"], raw_opts(), None).unwrap();
    let f3 = fp3.get("eol.txt").unwrap();
    assert!(!f3.is_unsplit(), "CRLF raw vs LF index must remain split");
    assert_eq!(
        session.status_for("eol.txt", Some(f3)),
        ReviewFileStatus::Outdated
    );
}

#[cfg(unix)]
#[test]
fn s4_external_clean_filter_is_never_executed_by_fingerprinting() {
    use std::os::unix::fs::PermissionsExt;

    let (guard, repo) = TempRepo::new("clean_filter");
    let marker = guard.path().join("filter_ran.marker");
    let filter_script = guard.path().join("spy_filter.sh");
    fs::write(
        &filter_script,
        format!("#!/bin/sh\necho ran >> \"{}\"\ncat\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&filter_script, fs::Permissions::from_mode(0o755)).unwrap();

    fs::write(
        guard.path().join(".gitattributes"),
        "*.filtered filter=spy\n",
    )
    .unwrap();
    fs::write(guard.path().join("doc.filtered"), "initial\n").unwrap();
    commit_all(&repo, "init");

    git::run_git(
        &repo,
        &[
            "config",
            "filter.spy.clean",
            &filter_script.to_string_lossy(),
        ],
    )
    .unwrap();
    let _ = fs::remove_file(&marker);

    fs::write(guard.path().join("doc.filtered"), "modified\n").unwrap();
    let identity = resolve_repo_identity(&repo, None).unwrap();
    let summary = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    // Note: Git's own `status --porcelain=v2` evaluates clean filters on modified files.
    // Clear the marker here to verify that fingerprinting itself executes ZERO clean filters.
    let _ = fs::remove_file(&marker);

    // Both Tier0Preferred and VerifyRawWorktree MUST pass --no-filters and never run spy_filter.sh!
    let _ = compute_file_fingerprints(
        &identity,
        &summary,
        &["doc.filtered"],
        FingerprintBatchOptions::default(),
        None,
    )
    .unwrap();
    let _ = compute_file_fingerprints(&identity, &summary, &["doc.filtered"], raw_opts(), None)
        .unwrap();
    assert!(
        !marker.exists(),
        "external clean filter MUST NOT execute during fingerprinting"
    );
}

#[test]
fn s4_special_paths_unicode_spaces_quotes_dashes_and_newlines() {
    let (guard, repo) = TempRepo::new("special_paths");
    let mut paths = vec![
        "dir con espacio/archivo.txt",
        "src/[id]/file[0].txt",
        "-leading-dash.txt",
        "café_日本語.txt",
    ];
    #[cfg(unix)]
    paths.extend(["quote \"x\".txt", "line1\nline2.txt"]);

    for rel in &paths {
        let p = guard.path().join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, format!("base {rel}\n")).unwrap();
    }
    commit_all(&repo, "init");

    for rel in &paths {
        fs::write(guard.path().join(rel), format!("changed {rel}\n")).unwrap();
    }

    let identity = resolve_repo_identity(&repo, None).unwrap();
    let summary = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fps = compute_file_fingerprints(&identity, &summary, &paths, raw_opts(), None).unwrap();
    for rel in &paths {
        let fp = fps.get(*rel).expect("fingerprint present for special path");
        assert!(
            matches!(fp.worktree_content, WorktreeContentIdentity::RawBlobOid(ref o) if o.len() == 40),
            "expected valid RawBlobOid for {rel:?}, got {:?}",
            fp.worktree_content
        );
    }
}

#[test]
fn s4_repo_worktree_recreated_unborn_detached_and_sha256_identity() {
    // 1. Unborn HEAD
    let (unborn_guard, unborn_repo) = TempRepo::new("unborn_id");
    fs::write(unborn_guard.path().join("first.rs"), "fn first() {}\n").unwrap();
    let unborn_id = resolve_repo_identity(&unborn_repo, None).unwrap();
    let unborn_sum = git::get_working_summary_with_cancel(&unborn_repo, false, None).unwrap();
    let unborn_ctx = build_review_context(&unborn_id, &unborn_sum).unwrap();
    assert_eq!(unborn_ctx.branch(), &BranchRef::Unborn("main".to_string()));
    assert_eq!(unborn_ctx.head_oid(), None);

    // 2. Linked worktree shares repo_common_dir + repo_instance_id, differs in worktree_root.
    commit_all(&unborn_repo, "initial");
    let wt_dir = std::env::temp_dir().join(format!(
        "gitviewer_s4_wt_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1)
    ));
    let _ = fs::remove_dir_all(&wt_dir);
    git::run_git(
        &unborn_repo,
        &[
            "worktree",
            "add",
            "-b",
            "wt-branch",
            &wt_dir.to_string_lossy(),
        ],
    )
    .unwrap();
    let main_id = resolve_repo_identity(&unborn_repo, None).unwrap();
    let wt_id = resolve_repo_identity(&wt_dir.to_string_lossy(), None).unwrap();
    assert_eq!(main_id.repo_common_dir, wt_id.repo_common_dir);
    assert_eq!(main_id.repo_instance_id, wt_id.repo_instance_id);
    assert_ne!(main_id.worktree_root, wt_id.worktree_root);
    let _ = git::run_git(
        &unborn_repo,
        &["worktree", "remove", "--force", &wt_dir.to_string_lossy()],
    );
    let _ = fs::remove_dir_all(&wt_dir);

    // 3. Detached HEAD
    let head_oid = git::run_git(&unborn_repo, &["rev-parse", "HEAD"])
        .unwrap()
        .trim()
        .to_string();
    git::run_git(&unborn_repo, &["switch", "--detach", &head_oid]).unwrap();
    let det_sum = git::get_working_summary_with_cancel(&unborn_repo, false, None).unwrap();
    let det_ctx = build_review_context(&main_id, &det_sum).unwrap();
    assert_eq!(
        det_ctx.branch(),
        &BranchRef::Detached {
            head_oid: head_oid.clone()
        }
    );

    // 4. SHA-256 repository support
    let (sha256_guard, sha256_repo) =
        TempRepo::new_with_args("sha256", &["init", "-b", "main", "--object-format=sha256"]);
    fs::write(sha256_guard.path().join("s.rs"), "fn s() {}\n").unwrap();
    commit_all(&sha256_repo, "sha256 init");
    let sha256_id = resolve_repo_identity(&sha256_repo, None).unwrap();
    assert_eq!(sha256_id.object_format, GitObjectFormat::Sha256);
    fs::write(sha256_guard.path().join("s.rs"), "fn s() { let x = 2; }\n").unwrap();
    let s256 = git::get_working_summary_with_cancel(&sha256_repo, false, None).unwrap();
    let fp256 = compute_file_fingerprints(&sha256_id, &s256, &["s.rs"], raw_opts(), None).unwrap();
    assert!(
        matches!(fp256.get("s.rs").unwrap().worktree_content, WorktreeContentIdentity::RawBlobOid(ref o) if o.len() == 64)
    );

    // 5. Deleting & recreating repo at the EXACT same path invalidates cached identity!
    let same_path = std::env::temp_dir().join(format!(
        "gitviewer_s4_recreated_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1)
    ));
    let _ = fs::remove_dir_all(&same_path);
    fs::create_dir_all(&same_path).unwrap();
    let sp = same_path.to_string_lossy().into_owned();
    git::run_git(&sp, &["init", "-b", "main"]).unwrap();
    let mut cache = RepoIdentityCache::default();
    let id1 = cache.get_or_resolve(&sp, None).unwrap();
    // Recreate repo inside same directory path
    fs::remove_dir_all(&same_path).unwrap();
    fs::create_dir_all(&same_path).unwrap();
    git::run_git(&sp, &["init", "-b", "main"]).unwrap();
    let id2 = cache.get_or_resolve(&sp, None).unwrap();
    assert_ne!(id1.repo_instance_id, id2.repo_instance_id);
    let _ = fs::remove_dir_all(&same_path);
}

#[cfg(unix)]
#[test]
fn s4_symlinks_submodules_and_binary_files() {
    use std::os::unix::fs::symlink;

    let (guard, repo) = TempRepo::new("special_kinds");
    let (sub_guard, sub_repo) = TempRepo::new("sub_src");
    fs::write(sub_guard.path().join("lib.rs"), "pub fn lib() {}\n").unwrap();
    commit_all(&sub_repo, "sub init");

    fs::write(guard.path().join("target.txt"), "inside target\n").unwrap();
    fs::write(guard.path().join("img.bin"), [0u8, 1, 2, 3]).unwrap();
    symlink("target.txt", guard.path().join("link_ok")).unwrap();
    commit_all(&repo, "init");

    git::run_git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &sub_repo,
            "sub",
        ],
    )
    .unwrap();
    commit_all(&repo, "add submodule");

    let identity = resolve_repo_identity(&repo, None).unwrap();

    // Update symlink target (never follows target!), mutate binary by 1 byte, and advance submodule.
    fs::remove_file(guard.path().join("link_ok")).unwrap();
    symlink("/etc/nonexistent_outside", guard.path().join("link_ok")).unwrap();
    fs::write(guard.path().join("img.bin"), [0u8, 1, 2, 4]).unwrap();
    fs::write(
        sub_guard.path().join("lib.rs"),
        "pub fn lib() { let v = 2; }\n",
    )
    .unwrap();
    commit_all(&sub_repo, "sub advance");
    git::run_git(&guard.path().join("sub").to_string_lossy(), &["pull", "-q"]).unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fps = compute_file_fingerprints(
        &identity,
        &summary,
        &["link_ok", "img.bin", "sub"],
        raw_opts(),
        None,
    )
    .unwrap();

    assert!(matches!(
        fps.get("link_ok").unwrap().worktree_content,
        WorktreeContentIdentity::SymlinkTargetOid(_)
    ));
    assert!(matches!(
        fps.get("img.bin").unwrap().worktree_content,
        WorktreeContentIdentity::RawBlobOid(_)
    ));
    assert!(matches!(
        fps.get("sub").unwrap().worktree_content,
        WorktreeContentIdentity::SubmoduleCommitOid(_)
    ));

    // Dirty submodule becomes Unverifiable.
    fs::write(guard.path().join("sub/lib.rs"), "dirty\n").unwrap();
    let s_dirty = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fp_dirty =
        compute_file_fingerprints(&identity, &s_dirty, &["sub"], raw_opts(), None).unwrap();
    assert!(!fp_dirty.get("sub").unwrap().is_certifiable());
}

#[test]
fn s4_concurrent_modification_cancellation_limits_and_incomplete_metadata() {
    let (guard, repo) = TempRepo::new("guards");
    let big = guard.path().join("big.txt");
    fs::write(&big, "0123456789".repeat(200)).unwrap();
    fs::write(guard.path().join("race.txt"), "before\n").unwrap();
    commit_all(&repo, "init");

    fs::write(guard.path().join("race.txt"), "v1\n").unwrap();
    fs::write(&big, "0123456789".repeat(250)).unwrap();
    let identity = resolve_repo_identity(&repo, None).unwrap();
    let summary = git::get_working_summary_with_cancel(&repo, false, None).unwrap();

    // 1. Concurrent modification detected deterministically between hash and restat.
    let race_path = guard.path().join("race.txt");
    let fps_race = compute_file_fingerprints_with_hook(
        &identity,
        &summary,
        &["race.txt"],
        raw_opts(),
        None,
        || {
            fs::write(&race_path, "mutated concurrently\n").unwrap();
        },
    )
    .unwrap();
    assert!(!fps_race.get("race.txt").unwrap().is_certifiable());

    // 2. Cancellation token returns GitError::Cancelled immediately.
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = compute_file_fingerprints(
        &identity,
        &summary,
        &["race.txt"],
        raw_opts(),
        Some(&cancel),
    )
    .expect_err("expected cancelled");
    assert_eq!(err, GitError::Cancelled);

    // 3. Pre-hash size cap returns Unverifiable (0 spawns verified in benchmark suite).
    let tiny_opts = FingerprintBatchOptions {
        max_auto_hash_bytes: 16,
        resolution_mode: FingerprintResolutionMode::VerifyRawWorktree,
        ..Default::default()
    };
    let fps_cap =
        compute_file_fingerprints(&identity, &summary, &["big.txt"], tiny_opts, None).unwrap();
    assert!(!fps_cap.get("big.txt").unwrap().is_certifiable());

    // 4. Incomplete BranchHeadState::Unknown fails with IncompleteMetadata.
    let mut broken_sum = summary.clone();
    broken_sum.branch_state = BranchHeadState::Unknown;
    assert_eq!(
        build_review_context(&identity, &broken_sum),
        Err(ReviewDomainError::IncompleteMetadata)
    );
}

#[test]
fn s4_snapshot_validation_and_zero_repo_modifications() {
    let (guard, repo) = TempRepo::new("zero_mods");
    fs::write(guard.path().join("doc.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
    commit_all(&repo, "init");

    fs::write(guard.path().join("doc.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
    let git_dir = guard.path().join(".git");
    let status_before =
        git::run_git(&repo, &["status", "--porcelain=v2", "--branch", "-z"]).unwrap();
    let head_before = git::run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
    let objects_before = count_loose_objects(&git_dir);
    let bytes_before = fs::read(guard.path().join("doc.rs")).unwrap();

    let identity = resolve_repo_identity(&repo, None).unwrap();
    let summary = git::get_working_summary_with_cancel(&repo, false, None).unwrap();
    let fps =
        compute_file_fingerprints(&identity, &summary, &["doc.rs"], raw_opts(), None).unwrap();
    let fp = fps.get("doc.rs").unwrap().clone();

    // Assert zero unintended repository modifications (no loose objects created!).
    assert_eq!(
        git::run_git(&repo, &["status", "--porcelain=v2", "--branch", "-z"]).unwrap(),
        status_before
    );
    assert_eq!(
        git::run_git(&repo, &["rev-parse", "HEAD"]).unwrap(),
        head_before
    );
    assert_eq!(count_loose_objects(&git_dir), objects_before);
    assert_eq!(fs::read(guard.path().join("doc.rs")).unwrap(), bytes_before);

    // Snapshot contract checks.
    let ctx = build_review_context(&identity, &summary).unwrap();
    let session = ReviewSession::new(ctx.clone(), 1);
    let viewed = ViewedDiffSnapshot {
        repo_instance_id: identity.repo_instance_id.clone(),
        context_key: ctx.key().clone(),
        file_path: "doc.rs".to_string(),
        diff_generation: 7,
        session_epoch: 1,
        target_scope: ReviewTargetScope::CombinedWorkingTree,
        diff_complete: true,
        has_hidden_differences: false,
        fingerprint: fp.clone(),
    };
    let req = ReviewVerificationRequest {
        request_id: 42,
        snapshot: viewed.clone(),
    };
    let outcome = ReviewVerificationOutcome {
        request_id: 42,
        repo_instance_id: identity.repo_instance_id.clone(),
        context_key: ctx.key().clone(),
        file_path: "doc.rs".to_string(),
        diff_generation: 7,
        session_epoch: 1,
        verified_fingerprint: fp.clone(),
    };
    assert!(validate_verification_outcome(&session, 7, &req, &outcome).is_ok());

    let mut stale_gen = outcome.clone();
    stale_gen.diff_generation = 6;
    assert_eq!(
        validate_verification_outcome(&session, 7, &req, &stale_gen),
        Err(SnapshotValidationError::StaleDiffGeneration)
    );

    let mut partial_req = req.clone();
    partial_req.snapshot.diff_complete = false;
    assert_eq!(
        validate_verification_outcome(&session, 7, &partial_req, &outcome),
        Err(SnapshotValidationError::IncompleteDiffView)
    );

    let mut hidden_req = req.clone();
    hidden_req.snapshot.has_hidden_differences = true;
    assert_eq!(
        validate_verification_outcome(&session, 7, &hidden_req, &outcome),
        Err(SnapshotValidationError::HiddenDifferencesPresent)
    );

    let mut staged_scope_req = req.clone();
    staged_scope_req.snapshot.target_scope = ReviewTargetScope::StagedOnly;
    assert_eq!(
        validate_verification_outcome(&session, 7, &staged_scope_req, &outcome),
        Err(SnapshotValidationError::PartialScopeCannotCertifyGlobal)
    );

    let mut changed_outcome = outcome.clone();
    changed_outcome.verified_fingerprint = ContentFingerprint {
        worktree_content: WorktreeContentIdentity::RawBlobOid("f".repeat(40)),
        ..fp
    };
    assert_eq!(
        validate_verification_outcome(&session, 7, &req, &changed_outcome),
        Err(SnapshotValidationError::ContentChangedSinceView)
    );
    let _ = HashMap::<String, ()>::new();
}

#[test]
fn s4_replaced_repo_at_same_path_is_isolated_in_sqlite_persistence() {
    use crate::persistence::Database;
    use crate::persistence::reviews::ReviewStorageLimits;

    let (repo_guard, repo_path) = TempRepo::new("replaced_sqlite");
    fs::write(repo_guard.path().join("a.rs"), "fn a() {}\n").unwrap();
    commit_all(&repo_path, "init 1");

    let db = Database::open_in_memory().expect("open_in_memory");
    let limits = ReviewStorageLimits::default();

    let id1 = resolve_repo_identity(&repo_path, None).expect("id1");
    let id1_reopen = resolve_repo_identity(&repo_path, None).expect("id1 reopen");
    assert_eq!(id1.repo_instance_id, id1_reopen.repo_instance_id);

    let sum1 = git::get_working_summary_with_cancel(&repo_path, false, None).expect("sum1");
    let ctx1 = build_review_context(&id1, &sum1).expect("ctx1");
    let persisted1 = db
        .get_or_create_review_session(&ctx1, 100, limits)
        .expect("session1");

    fs::write(repo_guard.path().join("a.rs"), "fn a() { 1 }\n").unwrap();
    let sum1_dirty = git::get_working_summary_with_cancel(&repo_path, false, None).unwrap();
    let fps1 = compute_file_fingerprints(&id1, &sum1_dirty, &["a.rs"], raw_opts(), None).unwrap();
    let entry1 = crate::features::review::model::ReviewedFileEntry {
        file_path: "a.rs".to_string(),
        fingerprint: fps1.get("a.rs").unwrap().clone(),
        reviewed_at: 101,
        last_verified_at: 101,
    };
    db.upsert_reviewed_file(persisted1.version(), &entry1, 102, limits)
        .expect("save entry1");

    // Delete and recreate a brand-new repository at the exact same path.
    fs::remove_dir_all(repo_guard.path()).expect("remove old repo");
    fs::create_dir_all(repo_guard.path()).expect("recreate dir");
    git::run_git(&repo_path, &["init", "-b", "main"]).expect("re-init");
    git::run_git(&repo_path, &["config", "user.name", "Stage4 Bot"]).unwrap();
    git::run_git(&repo_path, &["config", "user.email", "s4@example.com"]).unwrap();
    fs::write(repo_guard.path().join("a.rs"), "fn a() {}\n").unwrap();
    commit_all(&repo_path, "init 2");

    let id2 = resolve_repo_identity(&repo_path, None).expect("id2");
    assert_ne!(id1.repo_instance_id, id2.repo_instance_id);

    let sum2 = git::get_working_summary_with_cancel(&repo_path, false, None).unwrap();
    let ctx2 = build_review_context(&id2, &sum2).expect("ctx2");
    assert!(db.load_review_session(ctx2.key()).unwrap().is_none());

    let persisted1_again = db.load_review_session(ctx1.key()).unwrap().unwrap();
    assert_eq!(persisted1_again.session.entries().len(), 1);
}
