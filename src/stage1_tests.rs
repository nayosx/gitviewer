use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::features::changes::parser::{
    FileDiffKind, parse_side_by_side_diff, untracked_to_file_diffs,
};
use crate::features::conflicts::parser::{ConflictChoice, ParsedConflictFile};
use crate::features::search::engine::{
    self as search, FilePreviewContent, SearchOptions, SearchScope,
};
use crate::git::executor::{CancelToken, GitError};
use crate::git::{self, ConflictResolveError, ResetMode, UntrackedFile};
use crate::jobs::{ReadSlot, TaskCoordinator};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn make_temp_repo(label: &str) -> (PathBuf, String) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "git_diff_ui_s1_{label}_{}_{nonce}_{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp repo");
    let repo = dir.to_string_lossy().into_owned();
    git::run_git(&repo, &["init"]).expect("git init");
    git::run_git(&repo, &["config", "user.name", "Stage1 Tester"]).expect("user.name");
    git::run_git(&repo, &["config", "user.email", "s1@example.com"]).expect("user.email");
    (dir, repo)
}

fn commit_initial(dir: &Path, repo: &str, name: &str, body: &str) -> String {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(&p, body).expect("write");
    git::stage_file(repo, name).expect("stage");
    git::commit_staged(repo, "initial commit").expect("commit");
    git::run_git(repo, &["rev-parse", "HEAD"])
        .expect("rev-parse")
        .trim()
        .to_string()
}

#[test]
fn literal_pathspecs_isolate_special_filenames_across_operations() {
    let (dir, repo) = make_temp_repo("literal_paths");
    let mut names = vec![
        "dir con espacios/mi archivo.txt",
        "src/[id]/file[0].txt",
        "src/[id]/file0.txt",
        "-leading-dash.txt",
        "src/café_日本語_ñ.txt",
        "a/b/c/deep file.txt",
    ];
    #[cfg(not(windows))]
    names.extend([
        "glob*.txt",
        "glob_other.txt",
        "glob1.txt",
        ":colon.txt",
        "?(q).txt",
    ]);

    for name in &names {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(&p, format!("base {name}\n")).expect("write base");
    }
    git::run_git(&repo, &["add", "-A"]).expect("add all");
    git::commit_staged(&repo, "base").expect("commit base");

    // Modify every file
    for name in &names {
        fs::write(dir.join(name), format!("modified {name}\n")).expect("modify");
    }

    // 1. Stage bracket file only — sibling file0.txt MUST remain unstaged
    git::stage_file(&repo, "src/[id]/file[0].txt").expect("stage bracket");
    let wd = git::get_working_diff(&repo, false).expect("wd");
    let bracket_f = wd
        .files
        .iter()
        .find(|f| f.path == "src/[id]/file[0].txt")
        .unwrap();
    let sibling_f = wd
        .files
        .iter()
        .find(|f| f.path == "src/[id]/file0.txt")
        .unwrap();
    assert!(bracket_f.is_staged());
    assert!(!sibling_f.is_staged());

    // 2. Unstage bracket file — must cleanly unstage without affecting sibling
    git::unstage_file(&repo, "src/[id]/file[0].txt", None).expect("unstage bracket");
    let wd2 = git::get_working_diff(&repo, false).expect("wd2");
    let bracket_f2 = wd2
        .files
        .iter()
        .find(|f| f.path == "src/[id]/file[0].txt")
        .unwrap();
    assert!(!bracket_f2.is_staged());

    // 3. Stage & discard leading-dash, spaces, unicode, nested
    for target in [
        "-leading-dash.txt",
        "dir con espacios/mi archivo.txt",
        "src/café_日本語_ñ.txt",
        "a/b/c/deep file.txt",
    ] {
        let diff_out = git::get_file_diff(&repo, target, false, false).expect("get_file_diff");
        assert!(diff_out.contains("modified"), "expected diff for {target}");
        git::stage_file(&repo, target).expect("stage special");
        git::unstage_file(&repo, target, None).expect("unstage special");
    }

    // 4. Bulk stage_files with special names
    let batch = vec![
        "-leading-dash.txt".to_string(),
        "dir con espacios/mi archivo.txt".to_string(),
        "src/café_日本語_ñ.txt".to_string(),
    ];
    git::stage_files(&repo, &batch).expect("stage_files batch");
    let wd3 = git::get_working_diff(&repo, false).expect("wd3");
    for name in &batch {
        let f = wd3.files.iter().find(|f| f.path == *name).unwrap();
        assert!(f.is_staged(), "{name} should be staged");
    }

    // 5. Discard bracket file with stash_first=true must NOT stash sibling file0.txt
    git::discard_file_changes(&repo, "src/[id]/file[0].txt", false, true).expect("stash discard");
    assert!(
        fs::read_to_string(dir.join("src/[id]/file[0].txt"))
            .unwrap()
            .starts_with("base ")
    );
    assert!(
        fs::read_to_string(dir.join("src/[id]/file0.txt"))
            .unwrap()
            .starts_with("modified ")
    );

    // 6. On Unix/macOS: glob*.txt, :colon.txt, ?(q).txt must NOT touch glob_other.txt / glob1.txt
    #[cfg(not(windows))]
    {
        git::stage_file(&repo, "glob*.txt").expect("stage glob");
        let wd4 = git::get_working_diff(&repo, false).expect("wd4");
        assert!(
            wd4.files
                .iter()
                .find(|f| f.path == "glob*.txt")
                .unwrap()
                .is_staged()
        );
        assert!(
            !wd4.files
                .iter()
                .find(|f| f.path == "glob_other.txt")
                .unwrap()
                .is_staged()
        );
        assert!(
            !wd4.files
                .iter()
                .find(|f| f.path == "glob1.txt")
                .unwrap()
                .is_staged()
        );
        git::unstage_file(&repo, "glob*.txt", None).expect("unstage glob");

        git::discard_file_changes(&repo, "glob*.txt", false, false).expect("restore glob");
        assert!(
            fs::read_to_string(dir.join("glob*.txt"))
                .unwrap()
                .starts_with("base ")
        );
        assert!(
            fs::read_to_string(dir.join("glob_other.txt"))
                .unwrap()
                .starts_with("modified ")
        );
        assert!(
            fs::read_to_string(dir.join("glob1.txt"))
                .unwrap()
                .starts_with("modified ")
        );

        git::stage_file(&repo, ":colon.txt").expect("stage colon");
        git::stage_file(&repo, "?(q).txt").expect("stage question");
        git::unstage_file(&repo, ":colon.txt", None).expect("unstage colon");
        git::unstage_file(&repo, "?(q).txt", None).expect("unstage question");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn diff_errors_and_classifications_are_never_hidden() {
    // Non-git directory returns Err (never empty Ok)
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(2);
    let non_git = std::env::temp_dir().join(format!("git_diff_ui_nongit_{nonce}"));
    let _ = fs::remove_dir_all(&non_git);
    fs::create_dir_all(&non_git).expect("mkdir nongit");
    let non_git_s = non_git.to_string_lossy().into_owned();
    assert!(git::get_working_diff(&non_git_s, false).is_err());
    assert!(git::get_commit_details(&non_git_s, "HEAD").is_err());
    let _ = fs::remove_dir_all(&non_git);

    // Cancelled diff load returns GitError::Cancelled
    let (dir, repo) = make_temp_repo("diff_cancel");
    commit_initial(&dir, &repo, "a.txt", "hello\n");
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        git::get_working_diff_with_cancel(&repo, false, Some(&cancel)),
        Err(GitError::Cancelled)
    ));

    // Invalid commit hash returns Err (never empty diff)
    assert!(git::get_commit_details(&repo, "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef").is_err());

    // Binary diff classification
    let bin_raw = "diff --git a/img.png b/img.png\nindex 1111111..2222222 100644\nBinary files a/img.png and b/img.png differ\n";
    let parsed = parse_side_by_side_diff(bin_raw, &HashMap::new(), false);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].kind, FileDiffKind::Binary);

    // Untracked too_large and read_error classification
    let untracked = vec![
        UntrackedFile {
            path: "big.bin".into(),
            content: String::new(),
            too_large: true,
            is_binary: false,
            skipped_limit: false,
            read_error: None,
        },
        UntrackedFile {
            path: "unreadable.txt".into(),
            content: String::new(),
            too_large: false,
            is_binary: false,
            skipped_limit: false,
            read_error: Some("permission denied".into()),
        },
    ];
    let udiffs = untracked_to_file_diffs(&untracked);
    assert_eq!(udiffs[0].kind, FileDiffKind::TooLarge);
    assert_eq!(
        udiffs[1].kind,
        FileDiffKind::Error("permission denied".into())
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn search_cancellation_returns_cleanly() {
    let (dir, repo) = make_temp_repo("search_cancel");
    for i in 0..30 {
        fs::write(dir.join(format!("f_{i}.txt")), "needle_match\n".repeat(20)).expect("write");
    }
    git::run_git(&repo, &["add", "."]).expect("add");
    git::commit_staged(&repo, "seed").expect("commit");

    let cancel = CancelToken::new();
    cancel.cancel();
    let res = search::search_in_repo_cancellable(
        &repo,
        "needle_match",
        &SearchOptions {
            scope: SearchScope::WholeRepo,
            ..Default::default()
        },
        &HashMap::new(),
        Some(&cancel),
    );
    assert!(res.error.is_none());
    assert_eq!(res.total_matches, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conflict_resolution_detects_external_mod_and_separates_write_vs_stage() {
    let (dir, repo) = make_temp_repo("conflict_guard");
    commit_initial(
        &dir,
        &repo,
        "notes.txt",
        "line1\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feat\n",
    );

    let mut parsed = ParsedConflictFile::load_from_disk(&repo, "notes.txt", 'U', 'U');
    assert_eq!(parsed.conflict_count(), 1);
    assert!(parsed.disk_fingerprint.is_some());
    parsed.apply_all(ConflictChoice::Current);
    let resolved = parsed.render_resolved_text();
    assert_eq!(resolved, "line1\nours\n");

    // Simulate external modification after open
    fs::write(dir.join("notes.txt"), "external edit!\n").expect("external write");
    let ext_err = git::resolve_file_write_and_stage_checked(
        &repo,
        "notes.txt",
        &resolved,
        true,
        parsed.disk_fingerprint.as_ref(),
    )
    .expect_err("expected external mod error");
    let new_fp = match ext_err {
        ConflictResolveError::ExternalModification {
            current_fingerprint,
        } => current_fingerprint,
        other => panic!("expected ExternalModification, got {other:?}"),
    };
    // Disk content MUST still be the external edit
    assert_eq!(
        fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "external edit!\n"
    );

    // Simulate write-succeeds + stage-fails via temporary .git/index.lock
    let index_lock = dir.join(".git").join("index.lock");
    fs::write(&index_lock, b"locked").expect("create index.lock");
    let stage_err = git::resolve_file_write_and_stage_checked(
        &repo,
        "notes.txt",
        &resolved,
        true,
        Some(&new_fp),
    )
    .expect_err("expected stage failure");
    let after_write_fp = match stage_err {
        ConflictResolveError::StageFailedAfterWrite {
            new_fingerprint, ..
        } => new_fingerprint,
        other => panic!("expected StageFailedAfterWrite, got {other:?}"),
    };
    // File on disk WAS written atomically
    assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), resolved);

    // Removing index.lock allows clean retry without losing content
    fs::remove_file(&index_lock).expect("remove index.lock");
    git::resolve_file_write_and_stage_checked(
        &repo,
        "notes.txt",
        &resolved,
        true,
        after_write_fp.as_ref(),
    )
    .expect("retry succeeds");

    // Write failure when a parent component is a regular file
    fs::write(dir.join("blocker"), b"file").expect("blocker");
    let write_err =
        git::resolve_file_write_and_stage_checked(&repo, "blocker/child.txt", "data", false, None)
            .expect_err("expected write/path failure");
    assert!(
        matches!(
            write_err,
            ConflictResolveError::InvalidPath(_) | ConflictResolveError::WriteFailed(_)
        ),
        "got {write_err:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn symlinks_are_contained_and_broken_untracked_symlink_deletes_cleanly() {
    use std::os::unix::fs::symlink;

    let (dir, repo) = make_temp_repo("symlinks");
    let outside = std::env::temp_dir().join(format!(
        "git_diff_ui_s1_ext_{}_{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&outside).expect("mkdir outside");
    let secret = outside.join("secret.txt");
    fs::write(&secret, "SECRET").expect("write secret");
    let inside = dir.join("inside.txt");
    fs::write(&inside, "INSIDE").expect("write inside");

    symlink(&secret, dir.join("escape_link.txt")).expect("symlink escape");
    symlink(&inside, dir.join("internal_link.txt")).expect("symlink internal");
    symlink(outside.join("nonexistent.txt"), dir.join("broken_link.txt")).expect("symlink broken");

    // Preview blocks external symlink, allows internal symlink
    assert!(matches!(
        search::load_file_preview(&repo, "escape_link.txt").content,
        FilePreviewContent::Error(_)
    ));
    assert!(matches!(
        search::load_file_preview(&repo, "internal_link.txt").content,
        FilePreviewContent::Lines { .. }
    ));

    // Conflict loader blocks external symlink
    let ext_conflict = ParsedConflictFile::load_from_disk(&repo, "escape_link.txt", 'U', 'U');
    assert!(ext_conflict.read_error.is_some());

    // Conflict writer refuses to follow symlink
    let wr_err = git::resolve_file_write_and_stage_checked(
        &repo,
        "escape_link.txt",
        "overwrite",
        false,
        None,
    );
    assert!(wr_err.is_err());
    assert_eq!(fs::read_to_string(&secret).unwrap(), "SECRET");

    // Discarding broken untracked symlink removes symlink without error
    git::discard_file_changes(&repo, "broken_link.txt", true, false)
        .expect("delete broken symlink");
    assert!(fs::symlink_metadata(dir.join("broken_link.txt")).is_err());

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn unborn_repo_and_detached_head_work_cleanly() {
    // 1. Unborn repo (no commits)
    let (dir, repo) = make_temp_repo("unborn_detached");
    fs::write(dir.join("first.txt"), "hello unborn\n").expect("write");
    let wd = git::get_working_diff(&repo, false).expect("unborn working diff");
    assert_eq!(wd.files.len(), 1);
    git::stage_file(&repo, "first.txt").expect("stage unborn");
    git::unstage_file(&repo, "first.txt", None).expect("unstage unborn");
    let (log, more) = git::get_commit_log(&repo, 0, 20).expect("unborn log");
    assert!(log.is_empty());
    assert!(!more);
    let (graph, gmore) =
        git::get_commit_graph_log(&repo, git::GraphBranchScope::All, 50).expect("unborn graph");
    assert!(graph.is_empty());
    assert!(!gmore);

    // 2. Commit and enter detached HEAD
    let head_hash = commit_initial(&dir, &repo, "first.txt", "hello v1\n");
    git::run_git(&repo, &["checkout", "--detach", &head_hash]).expect("detach");
    assert_eq!(git::get_current_branch(&repo), "HEAD");
    let sync = git::get_branch_sync_status(&repo);
    assert!(sync.branch.is_empty());
    let (graph2, _) = git::get_commit_graph_log(&repo, git::GraphBranchScope::CurrentOnly, 50)
        .expect("detached graph");
    assert_eq!(graph2.len(), 1);
    assert!(graph2[0].is_head);

    // Verify no re-entrant self-deadlock on stash_first helpers
    fs::write(dir.join("first.txt"), "dirty for rollback\n").expect("write dirty");
    git::rollback_to_commit(&repo, &head_hash, &head_hash[..7], ResetMode::Mixed, true)
        .expect("rollback with stash_first");
    git::run_git(&repo, &["branch", "side"]).expect("branch side");
    git::switch_branch(&repo, "side", true).expect("switch with stash_first");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn preserves_crlf_lf_utf8_bom_and_rejects_non_utf8_files() {
    let (dir, repo) = make_temp_repo("encodings");

    // CRLF
    let crlf_raw = "top\r\n<<<<<<< HEAD\r\na\r\n=======\r\nb\r\n>>>>>>> feat\r\nend\r\n";
    fs::write(dir.join("crlf.txt"), crlf_raw).expect("write crlf");
    let mut p_crlf = ParsedConflictFile::load_from_disk(&repo, "crlf.txt", 'U', 'U');
    p_crlf.apply_all(ConflictChoice::Incoming);
    assert_eq!(p_crlf.render_resolved_text(), "top\r\nb\r\nend\r\n");

    // LF
    let lf_raw = "top\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> feat\nend\n";
    fs::write(dir.join("lf.txt"), lf_raw).expect("write lf");
    let mut p_lf = ParsedConflictFile::load_from_disk(&repo, "lf.txt", 'U', 'U');
    p_lf.apply_all(ConflictChoice::Current);
    assert_eq!(p_lf.render_resolved_text(), "top\na\nend\n");

    // UTF-8 BOM with conflict marker on line 1
    let bom_raw = "\u{FEFF}<<<<<<< HEAD\none\n=======\ntwo\n>>>>>>> feat\n";
    fs::write(dir.join("bom.txt"), bom_raw).expect("write bom");
    let mut p_bom = ParsedConflictFile::load_from_disk(&repo, "bom.txt", 'U', 'U');
    assert!(p_bom.has_utf8_bom);
    assert_eq!(p_bom.conflict_count(), 1);
    p_bom.apply_all(ConflictChoice::Incoming);
    assert_eq!(p_bom.render_resolved_text(), "\u{FEFF}two\n");

    // Non-UTF-8 (Latin-1 byte 0xE9 = 'é') must NOT decode lossily
    fs::write(
        dir.join("latin1.txt"),
        b"caf\xe9\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> f\n",
    )
    .expect("write latin1");
    let p_non_utf8 = ParsedConflictFile::load_from_disk(&repo, "latin1.txt", 'U', 'U');
    assert!(p_non_utf8.non_utf8);
    assert!(p_non_utf8.read_error.is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_writes_across_repo_and_linked_worktree_serialize_safely() {
    let (dir, repo) = make_temp_repo("worktree_lock");
    commit_initial(&dir, &repo, "base.txt", "v1\n");

    let wt_dir = std::env::temp_dir().join(format!(
        "git_diff_ui_s1_wt_{}_{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&wt_dir);
    let wt_s = wt_dir.to_string_lossy().into_owned();
    git::run_git(&repo, &["worktree", "add", "-b", "wt-branch", &wt_s]).expect("add worktree");

    let mut handles = Vec::new();
    for i in 0..6 {
        let target_repo = if i % 2 == 0 {
            repo.clone()
        } else {
            wt_s.clone()
        };
        handles.push(std::thread::spawn(move || {
            git::create_tag(&target_repo, &format!("v0.1.{i}"), None, None, true)
        }));
    }
    for h in handles {
        h.join().expect("thread join").expect("tag creation");
    }

    let tags = git::tags::list_tags(&repo).expect("list tags");
    assert_eq!(tags.len(), 6);

    let _ = git::run_git(&repo, &["worktree", "remove", "--force", &wt_s]);
    let _ = fs::remove_dir_all(&wt_dir);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cancel_all_reads_never_clears_active_write_actions() {
    let mut coord = TaskCoordinator::default();
    let (_rid, read_cancel) = coord.begin_read(ReadSlot::RepoLoad, 1);
    let wid = coord.begin_action(1, "push").expect("write action");
    coord.cancel_all_reads();
    assert!(read_cancel.is_cancelled());
    assert!(coord.is_project_busy(Some(1)));
    assert!(coord.complete_action(1, wid));
    assert!(!coord.is_project_busy(Some(1)));
}

#[test]
fn load_repo_branch_summary_matches_legacy_helpers_on_normal_unborn_detached_and_cancelled() {
    // 1. Unborn repository (0 commits)
    let (unborn_dir, unborn_repo) = make_temp_repo("summary_unborn");
    let (u_branch, u_local, u_sync) =
        git::load_repo_branch_summary(&unborn_repo, None).expect("unborn summary");
    // On an unborn repo (0 commits), symbolic-ref resolves the real initial branch name
    // (e.g. "main") while legacy `rev-parse --abbrev-ref HEAD` falls back to "HEAD".
    assert_eq!(u_local, git::list_local_branches(&unborn_repo));
    assert_eq!(u_sync, git::get_branch_sync_status(&unborn_repo));
    assert_eq!(u_branch, u_sync.branch);
    assert!(!u_branch.is_empty());
    let _ = fs::remove_dir_all(&unborn_dir);

    // 2. Normal repository with multiple branches, upstream, ahead/behind, and remote
    let (remote_dir, remote_repo) = make_temp_repo("summary_remote");
    let _ = fs::remove_dir_all(&remote_dir);
    fs::create_dir_all(&remote_dir).expect("remote dir");
    git::run_git(&remote_repo, &["init", "--bare"]).expect("init bare");

    let (work_dir, work_repo) = make_temp_repo("summary_work");
    commit_initial(&work_dir, &work_repo, "a.txt", "v1\n");
    let main_branch = git::get_current_branch(&work_repo);
    git::add_remote(&work_repo, "origin", &remote_repo, None).expect("add origin");
    git::run_git(&work_repo, &["push", "-u", "origin", &main_branch]).expect("push origin");
    git::create_local_branch(&work_repo, "feature/fast", None, false, false, false)
        .expect("create feature");
    // Advance main locally so it is ahead=1 of origin
    fs::write(work_dir.join("a.txt"), "v2\n").expect("write v2");
    git::stage_all(&work_repo).expect("stage");
    git::commit_staged(&work_repo, "ahead commit").expect("commit");

    let (n_branch, n_local, n_sync) =
        git::load_repo_branch_summary(&work_repo, None).expect("normal summary");
    assert_eq!(n_branch, git::get_current_branch(&work_repo));
    assert_eq!(n_local, git::list_local_branches(&work_repo));
    assert_eq!(n_sync, git::get_branch_sync_status(&work_repo));
    assert_eq!(n_sync.ahead, 1);
    assert_eq!(n_sync.behind, 0);
    assert_eq!(n_sync.default_remote.as_deref(), Some("origin"));

    // 3. Detached HEAD
    let head_hash = git::run_git(&work_repo, &["rev-parse", "HEAD"])
        .expect("rev-parse")
        .trim()
        .to_string();
    git::run_git(&work_repo, &["checkout", "--detach", &head_hash]).expect("detach");
    let (d_branch, d_local, d_sync) =
        git::load_repo_branch_summary(&work_repo, None).expect("detached summary");
    assert_eq!(d_branch, git::get_current_branch(&work_repo));
    assert_eq!(d_local, git::list_local_branches(&work_repo));
    assert_eq!(d_sync, git::get_branch_sync_status(&work_repo));
    assert_eq!(d_branch, "HEAD");
    assert!(d_sync.branch.is_empty());

    // 4. Already-cancelled token returns GitError::Cancelled immediately
    let token = CancelToken::new();
    token.cancel();
    assert!(matches!(
        git::load_repo_branch_summary(&work_repo, Some(&token)),
        Err(GitError::Cancelled)
    ));

    let _ = fs::remove_dir_all(&work_dir);
    let _ = fs::remove_dir_all(&remote_dir);
}
