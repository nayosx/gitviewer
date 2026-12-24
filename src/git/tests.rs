use std::fs;

use crate::git::branches::{
    get_branch_sync_status, get_current_branch, list_local_branches, pull_current_branch,
    push_current_branch, switch_branch,
};
use crate::git::commits::{
    cherry_pick_commit, commit_staged, commit_staged_with_options, get_commit_details,
    get_commit_graph_log, get_commit_log, get_last_commit_message, revert_commit,
    rollback_to_commit,
};
use crate::git::merge::{
    MergeAnalysisKind, MergeStrategy, abort_merge_operation, analyze_merge,
    analyze_merge_cancellable, continue_merge_operation, get_repo_merge_state, merge_analyzed,
    merge_branch, resolve_file_write_and_stage,
};
use crate::git::models::{
    CherryPickOutcome, GraphBranchScope, MergeOperationKind, MergeOutcome, PullOutcome, ResetMode,
    WorkingFile,
};
use crate::git::parsers::{
    build_fetch_prune_command, build_pull_command, build_push_all_tags_command, build_push_command,
    build_push_command_with_options, build_push_tag_command, build_remote_delete_command,
    build_remote_delete_tag_command, build_remote_rename_command, detect_diff_needs,
    is_unmerged_delete_error, parse_commit_log_output, parse_porcelain_z, parse_remote_v_output,
    parse_semver_tag, parse_upstream_remote, parse_upstream_track, shell_quote_arg,
    suggest_next_semver_tags,
};
use crate::git::remotes::{
    add_remote, list_remotes, remove_remote, update_remote, validate_remote_name,
    validate_remote_url,
};
use crate::git::runner::{check_git_installed, run_git};
use crate::git::staging::{discard_file_changes, stage_all, stage_file, stage_files, unstage_file};
use crate::git::stash::{apply_stash, create_manual_stash, list_stashes};
use crate::git::status_diff::get_working_diff;
use crate::git::tags::{
    create_tag, delete_local_tag, delete_remote_tag, list_tags, push_all_tags, push_tag,
    validate_tag_name,
};

#[test]
fn parses_porcelain_z_and_detects_diff_needs() {
    let raw = "M  src/a.rs\0 M src/b.rs\0MM src/c.rs\0?? nuevo archivo.txt\0R  new name.rs\0old name.rs\0";
    let files = parse_porcelain_z(raw);
    assert_eq!(files.len(), 5);
    assert!(files[0].is_staged() && !files[0].is_unstaged());
    assert!(!files[1].is_staged() && files[1].is_unstaged());
    assert!(files[2].is_staged() && files[2].is_unstaged());
    assert!(!files[3].is_staged() && files[3].is_unstaged());
    assert_eq!(files[3].path, "nuevo archivo.txt");
    assert_eq!(files[4].path, "new name.rs");
    assert_eq!(files[4].old_path.as_deref(), Some("old name.rs"));

    assert_eq!(detect_diff_needs(&files[..1]), (false, true));
    assert_eq!(detect_diff_needs(&files[1..2]), (true, false));
    assert_eq!(detect_diff_needs(&files[3..4]), (false, false));
    assert_eq!(detect_diff_needs(&files), (true, true));
}

#[test]
fn stage_unstage_and_commit_lifecycle() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_test_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init"]).expect("git init");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("git config user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("git config user.email");

    let file_a = dir.join("archivo con espacio.txt");
    fs::write(&file_a, "hola\n").expect("write file_a");

    // Stage & unstage on unborn HEAD
    stage_file(&repo, "archivo con espacio.txt").expect("stage on unborn");
    let wd = get_working_diff(&repo, false).expect("diff after stage");
    assert_eq!(wd.files.len(), 1);
    assert!(wd.files[0].is_staged());

    unstage_file(&repo, "archivo con espacio.txt", None).expect("unstage on unborn");
    let wd2 = get_working_diff(&repo, false).expect("diff after unstage");
    assert!(!wd2.files[0].is_staged());

    // Stage and commit
    stage_file(&repo, "archivo con espacio.txt").expect("stage again");
    let summary = commit_staged(&repo, "Initial commit\n\nCon cuerpo").expect("commit");
    assert!(!summary.is_empty());

    let wd3 = get_working_diff(&repo, false).expect("diff after commit");
    assert!(wd3.files.is_empty());

    // Modify, stage, unstage with existing HEAD
    fs::write(&file_a, "hola mundo\n").expect("modify file_a");
    stage_file(&repo, "archivo con espacio.txt").expect("stage modified");
    assert!(get_working_diff(&repo, false).unwrap().files[0].is_staged());

    unstage_file(&repo, "archivo con espacio.txt", None).expect("unstage with HEAD");
    let wd4 = get_working_diff(&repo, false).expect("diff after restore --staged");
    assert!(!wd4.files[0].is_staged());
    assert!(wd4.files[0].is_unstaged());

    let file_b = dir.join("special[1].txt");
    fs::write(&file_b, "otro archivo\n").expect("write file_b");
    stage_files(
        &repo,
        &[
            "archivo con espacio.txt".to_string(),
            "special[1].txt".to_string(),
        ],
    )
    .expect("stage selected files");
    let wd5 = get_working_diff(&repo, false).expect("diff after staging selection");
    assert_eq!(wd5.files.len(), 2);
    assert!(wd5.files.iter().all(WorkingFile::is_staged));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_git_installed_succeeds_in_dev_env() {
    let ver = check_git_installed().expect("git must be installed in dev environment");
    assert!(ver.to_ascii_lowercase().contains("git version"));
}

#[test]
fn parses_commit_log_pagination_and_flags() {
    let raw = concat!(
        "aaaa1111\x1faaaa111\x1fMerge branch 'feat'\x1fBody line\x1fAlice\x1fa@x.com\x1fhace 5 min\x1f2026-12-14 10:00\x1fHEAD -> main, origin/main\x1fbbbb2222 cccc3333\x1e",
        "bbbb2222\x1fbbbb222\x1fSecond commit\x1f\x1fBob\x1fb@x.com\x1fhace 1 hora\x1f2026-12-14 09:00\x1f\x1fcccc3333\x1e"
    );
    let (list, has_more) = parse_commit_log_output(raw, 0, 1);
    assert!(has_more);
    assert_eq!(list.len(), 1);
    assert!(list[0].is_head);
    assert!(list[0].is_merge);
    assert_eq!(list[0].refs, vec!["HEAD -> main", "origin/main"]);

    let (list2, has_more2) = parse_commit_log_output(raw, 0, 5);
    assert!(!has_more2);
    assert_eq!(list2.len(), 2);
    assert!(!list2[1].is_head);
    assert!(!list2[1].is_merge);
}

#[test]
fn log_details_rollback_stash_and_revert_lifecycle() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(2);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_rollback_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init"]).expect("git init");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

    let file_a = dir.join("uno.txt");
    fs::write(&file_a, "v1\n").expect("write v1");
    stage_file(&repo, "uno.txt").expect("stage v1");
    commit_staged(&repo, "Commit 1").expect("commit 1");

    let file_b = dir.join("dos.txt");
    fs::write(&file_b, "v2\n").expect("write v2");
    stage_file(&repo, "dos.txt").expect("stage v2");
    commit_staged(&repo, "Commit 2").expect("commit 2");

    // Pagination check
    let (page1, has_more) = get_commit_log(&repo, 0, 1).expect("log page 1");
    assert!(has_more);
    assert_eq!(page1.len(), 1);
    assert_eq!(page1[0].subject, "Commit 2");

    let (page2, has_more2) = get_commit_log(&repo, 1, 1).expect("log page 2");
    assert!(!has_more2);
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0].subject, "Commit 1");

    // Commit details
    let details = get_commit_details(&repo, &page1[0].full_hash).expect("details");
    assert_eq!(details.files.len(), 1);
    assert_eq!(details.files[0].path, "dos.txt");
    assert_eq!(details.files[0].additions, Some(1));
    assert!(!details.diff_raw.is_empty());

    // Dirty working tree -> rollback --hard with stash backup
    let local_tmp = dir.join("nota.txt");
    fs::write(&local_tmp, "pendiente\n").expect("write nota");
    let rb_msg = rollback_to_commit(
        &repo,
        &page2[0].full_hash,
        &page2[0].short_hash,
        ResetMode::Hard,
        true,
    )
    .expect("rollback");
    assert!(rb_msg.contains("Stash"));
    assert!(!file_b.exists());
    assert!(!local_tmp.exists());

    let stashes = list_stashes(&repo).expect("list_stashes");
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].files.iter().any(|f| f == "nota.txt"));

    // Apply and drop stash
    apply_stash(&repo, &stashes[0].reference, true).expect("pop stash");
    assert!(local_tmp.exists());
    assert!(list_stashes(&repo).expect("empty stashes").is_empty());

    // Revert Commit 1? Let's make a Commit 3 and revert it cleanly
    fs::write(&file_b, "v3\n").expect("write v3");
    stage_file(&repo, "dos.txt").expect("stage v3");
    commit_staged(&repo, "Commit 3").expect("commit 3");
    let (latest, _) = get_commit_log(&repo, 0, 1).expect("latest");
    revert_commit(
        &repo,
        &latest[0].full_hash,
        &latest[0].short_hash,
        false,
        true,
    )
    .expect("revert");
    assert!(!file_b.exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stage_all_amend_branches_manual_stash_and_discard_lifecycle() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(3);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_extra_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init", "-b", "main"]).expect("git init");
    run_git(&repo, &["config", "core.autocrlf", "false"]).expect("autocrlf");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

    let file_a = dir.join("a.txt");
    let file_b = dir.join("b.txt");
    fs::write(&file_a, "hola\n").expect("write a");
    fs::write(&file_b, "mundo\n").expect("write b");

    stage_all(&repo).expect("stage_all");
    commit_staged(&repo, "Primer commit").expect("commit 1");
    assert_eq!(
        get_last_commit_message(&repo).expect("last msg"),
        "Primer commit"
    );

    // Amend message without new staged changes
    commit_staged_with_options(&repo, "Primer commit enmendado", true).expect("amend");
    assert_eq!(
        get_last_commit_message(&repo).expect("amended msg"),
        "Primer commit enmendado"
    );

    // Create and switch branches
    run_git(&repo, &["branch", "feature/test"]).expect("create branch");
    let branches = list_local_branches(&repo);
    assert!(branches.contains(&"main".to_string()));
    assert!(branches.contains(&"feature/test".to_string()));
    switch_branch(&repo, "feature/test", false).expect("switch branch");
    assert_eq!(get_current_branch(&repo), "feature/test");

    // Manual stash
    fs::write(&file_a, "cambio temporal\n").expect("modify a");
    create_manual_stash(&repo, "Mi respaldo", true).expect("manual stash");
    let stashes = list_stashes(&repo).expect("list stashes");
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.contains("Mi respaldo"));
    apply_stash(&repo, &stashes[0].reference, true).expect("pop stash");

    // Discard tracked with stash backup
    let msg = discard_file_changes(&repo, "a.txt", false, true).expect("discard with stash");
    assert!(msg.contains("Stash"));
    assert_eq!(fs::read_to_string(&file_a).unwrap().trim(), "hola");

    // Discard tracked directly
    fs::write(&file_a, "otra vez\n").expect("modify a again");
    discard_file_changes(&repo, "a.txt", false, false).expect("discard direct");
    assert_eq!(fs::read_to_string(&file_a).unwrap().trim(), "hola");

    // Discard untracked directly & reject path traversal
    let untracked = dir.join("temp_untracked.txt");
    fs::write(&untracked, "borrar\n").expect("write untracked");
    discard_file_changes(&repo, "temp_untracked.txt", true, false).expect("discard untracked");
    assert!(!untracked.exists());
    assert!(discard_file_changes(&repo, "../fuera.txt", false, false).is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn branch_helpers_and_command_builders() {
    assert_eq!(parse_upstream_track(""), (0, 0, false));
    assert_eq!(parse_upstream_track("[ahead 2]"), (2, 0, false));
    assert_eq!(parse_upstream_track("[behind 5]"), (0, 5, false));
    assert_eq!(parse_upstream_track("[ahead 3, behind 1]"), (3, 1, false));
    assert_eq!(parse_upstream_track("[gone]"), (0, 0, true));

    let remotes = vec!["origin".to_string(), "upstream/fork".to_string()];
    assert_eq!(
        parse_upstream_remote("origin/feature/login", &remotes),
        Some(("origin".to_string(), "feature/login".to_string()))
    );
    assert_eq!(
        parse_upstream_remote("upstream/fork/main", &remotes),
        Some(("upstream/fork".to_string(), "main".to_string()))
    );
    assert_eq!(parse_upstream_remote("invalid", &remotes), None);

    assert_eq!(shell_quote_arg("feature/login"), "feature/login");
    assert_eq!(
        shell_quote_arg("rama con espacios"),
        "\"rama con espacios\""
    );
    assert_eq!(
        build_fetch_prune_command(Some("origin")),
        "git fetch --prune origin"
    );
    assert_eq!(build_fetch_prune_command(None), "git fetch --all --prune");
    assert_eq!(
        build_remote_delete_command("origin", "feat/old"),
        "git push origin --delete feat/old"
    );
    assert_eq!(
        build_remote_rename_command("origin", "old", "new", true),
        "git push -u origin new && git push origin --delete old"
    );
    assert_eq!(
        build_remote_rename_command("origin", "old", "new", false),
        "git push origin refs/remotes/origin/old:refs/heads/new && git push origin --delete old"
    );
    assert!(is_unmerged_delete_error(
        "error: the branch 'feat' is not fully merged."
    ));
    assert!(is_unmerged_delete_error(
        "If you are sure you want to delete it, run 'git branch -D feat'."
    ));
    assert!(!is_unmerged_delete_error("branch 'feat' not found"));
}

#[test]
fn detects_conflicted_porcelain_statuses() {
    let mk = |x: char, y: char| WorkingFile {
        status: format!("{x}{y}").trim().to_string(),
        path: "f.txt".to_string(),
        old_path: None,
        index_status: x,
        worktree_status: y,
        git_meta: crate::git::models::WorkingFileGitMeta::default(),
    };
    assert!(mk('U', 'U').is_conflicted());
    assert!(mk('A', 'A').is_conflicted());
    assert!(mk('D', 'D').is_conflicted());
    assert!(mk('A', 'U').is_conflicted());
    assert!(mk('U', 'A').is_conflicted());
    assert!(mk('D', 'U').is_conflicted());
    assert!(mk('U', 'D').is_conflicted());

    assert!(!mk('M', ' ').is_conflicted());
    assert!(!mk(' ', 'M').is_conflicted());
    assert!(!mk('?', '?').is_conflicted());
    assert!(!mk('A', ' ').is_conflicted());
}

#[test]
fn divergent_clean_merge_creates_a_two_parent_commit() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_diverged_{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let repo = dir.to_string_lossy().into_owned();
    run_git(&repo, &["init", "-b", "main"]).unwrap();
    run_git(&repo, &["config", "user.name", "Test User"]).unwrap();
    run_git(&repo, &["config", "user.email", "test@example.com"]).unwrap();
    fs::write(dir.join("base"), "base").unwrap();
    run_git(&repo, &["add", "base"]).unwrap();
    run_git(&repo, &["commit", "-m", "base"]).unwrap();
    run_git(&repo, &["checkout", "-b", "incoming"]).unwrap();
    fs::write(dir.join("incoming"), "incoming").unwrap();
    run_git(&repo, &["add", "incoming"]).unwrap();
    run_git(&repo, &["commit", "-m", "incoming"]).unwrap();
    run_git(&repo, &["checkout", "main"]).unwrap();
    fs::write(dir.join("local"), "local").unwrap();
    run_git(&repo, &["add", "local"]).unwrap();
    run_git(&repo, &["commit", "-m", "local"]).unwrap();
    let analysis = analyze_merge(&repo, "incoming").unwrap();
    assert_eq!(analysis.kind, MergeAnalysisKind::Clean);
    assert!(merge_analyzed(&repo, &analysis, MergeStrategy::FastForwardOnly).is_err());
    merge_analyzed(&repo, &analysis, MergeStrategy::MergeCommit).unwrap();
    assert_eq!(
        run_git(&repo, &["rev-list", "--parents", "-n", "1", "HEAD"])
            .unwrap()
            .split_whitespace()
            .count(),
        3
    );
    assert_eq!(
        analyze_merge(&repo, "incoming").unwrap().kind,
        MergeAnalysisKind::AlreadyMerged
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merge_analysis_checks_snapshots_and_squash_stages_without_moving_head() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_preview_{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let repo = dir.to_string_lossy().into_owned();
    run_git(&repo, &["init", "-b", "main"]).unwrap();
    run_git(&repo, &["config", "user.name", "Test User"]).unwrap();
    run_git(&repo, &["config", "user.email", "test@example.com"]).unwrap();
    fs::write(dir.join("base"), "base").unwrap();
    run_git(&repo, &["add", "base"]).unwrap();
    run_git(&repo, &["commit", "-m", "base"]).unwrap();
    run_git(&repo, &["checkout", "-b", "incoming"]).unwrap();
    fs::write(dir.join("feature"), "feature").unwrap();
    run_git(&repo, &["add", "feature"]).unwrap();
    run_git(&repo, &["commit", "-m", "feature"]).unwrap();
    run_git(&repo, &["checkout", "main"]).unwrap();
    let head = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
    let cancel = crate::git::executor::CancelToken::new();
    cancel.cancel();
    assert!(analyze_merge_cancellable(&repo, "incoming", Some(&cancel)).is_err());
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
    assert!(
        run_git(&repo, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    );
    let analysis = analyze_merge(&repo, "incoming").unwrap();
    assert_eq!(analysis.kind, MergeAnalysisKind::FastForward);
    // Context menu uses the current branch implicitly; dropping on the active
    // branch names it explicitly. Both must analyze the same refs and changes.
    let context_analysis = analyze_merge_cancellable(&repo, "refs/heads/incoming", None).unwrap();
    let drop_analysis = crate::git::analyze_merge_target_cancellable(
        &repo,
        "refs/heads/incoming",
        "main",
        &crate::git::executor::CancelToken::new(),
    )
    .unwrap();
    assert_eq!(context_analysis.source_oid, drop_analysis.source_oid);
    assert_eq!(context_analysis.target_oid, drop_analysis.target_oid);
    assert_eq!(context_analysis.kind, drop_analysis.kind);
    assert_eq!(
        context_analysis.incoming_commits,
        drop_analysis.incoming_commits
    );
    assert_eq!(
        context_analysis.comparison.as_ref().map(|stats| (
            stats.files,
            stats.additions,
            stats.deletions,
            stats.binary_files
        )),
        drop_analysis.comparison.as_ref().map(|stats| (
            stats.files,
            stats.additions,
            stats.deletions,
            stats.binary_files
        ))
    );
    run_git(&repo, &["branch", "alternate"]).unwrap();
    let other_target = crate::git::analyze_merge_target_cancellable(
        &repo,
        "incoming",
        "alternate",
        &crate::git::executor::CancelToken::new(),
    )
    .unwrap();
    assert_eq!(other_target.active_ref, "main");
    assert_eq!(other_target.target_ref, "alternate");
    assert!(merge_analyzed(&repo, &other_target, MergeStrategy::Automatic).is_err());
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
    assert_eq!(analysis.incoming_commits, Some(1));
    let comparison = analysis.comparison.as_ref().expect("comparison statistics");
    assert_eq!(
        (
            comparison.files,
            comparison.additions,
            comparison.deletions,
            comparison.binary_files
        ),
        (1, 1, 0, 0)
    );
    let comparison_diff = crate::git::get_merge_comparison(
        &repo,
        &analysis.target_oid,
        &analysis.source_oid,
        &crate::git::executor::CancelToken::new(),
    )
    .unwrap();
    assert!(comparison_diff.contains("+feature"));
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
    assert!(
        run_git(&repo, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    );
    run_git(&repo, &["branch", "-f", "incoming", "main"]).unwrap();
    assert!(merge_analyzed(&repo, &analysis, MergeStrategy::Squash).is_err());
    run_git(&repo, &["branch", "-f", "incoming", &analysis.source_oid]).unwrap();
    merge_analyzed(&repo, &analysis, MergeStrategy::Squash).unwrap();
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
    assert!(
        run_git(&repo, &["diff", "--cached", "--name-only"])
            .unwrap()
            .contains("feature")
    );
    let files =
        parse_porcelain_z(&run_git(&repo, &["status", "--porcelain", "-uall", "-z"]).unwrap());
    assert!(get_repo_merge_state(&repo, &files).squash_pending);
    run_git(&repo, &["commit", "-m", "squash result"]).unwrap();
    assert!(!get_repo_merge_state(&repo, &[]).squash_pending);

    run_git(&repo, &["checkout", "-b", "fast-forward-source"]).unwrap();
    fs::write(dir.join("fast-forward"), "incoming\n").unwrap();
    run_git(&repo, &["add", "fast-forward"]).unwrap();
    run_git(&repo, &["commit", "-m", "fast-forward source"]).unwrap();
    let source_head = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
    run_git(&repo, &["checkout", "main"]).unwrap();
    let ff_analysis = analyze_merge(&repo, "fast-forward-source").unwrap();
    assert_eq!(ff_analysis.kind, MergeAnalysisKind::FastForward);
    merge_analyzed(&repo, &ff_analysis, MergeStrategy::FastForwardOnly).unwrap();
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), source_head);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merge_comparison_lists_metadata_and_loads_only_the_requested_file() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_comparison_{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let repo = dir.to_string_lossy().into_owned();
    run_git(&repo, &["init", "-b", "main"]).unwrap();
    run_git(&repo, &["config", "user.name", "Test User"]).unwrap();
    run_git(&repo, &["config", "user.email", "test@example.com"]).unwrap();
    fs::write(dir.join("old name.txt"), "rename content\n").unwrap();
    fs::write(dir.join("deleted.txt"), "delete\n").unwrap();
    fs::write(dir.join("binary.bin"), [0, 1, 2, 3]).unwrap();
    run_git(&repo, &["add", "--all"]).unwrap();
    run_git(&repo, &["commit", "-m", "base"]).unwrap();
    let target = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
    run_git(&repo, &["checkout", "-b", "incoming"]).unwrap();
    fs::rename(dir.join("old name.txt"), dir.join("new name.txt")).unwrap();
    fs::remove_file(dir.join("deleted.txt")).unwrap();
    fs::write(dir.join("binary.bin"), [0, 4, 5, 6]).unwrap();
    for i in 0..500 {
        fs::write(dir.join(format!("file-{i:03}.txt")), format!("line {i}\n")).unwrap();
    }
    fs::write(dir.join("literal[1].txt"), "literal\n").unwrap();
    fs::write(dir.join("literal1.txt"), "other\n").unwrap();
    fs::write(dir.join("tab\tname café.txt"), "tab and unicode\n").unwrap();
    run_git(&repo, &["add", "--all"]).unwrap();
    run_git(&repo, &["commit", "-m", "incoming"]).unwrap();
    let source = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
    let cancel = crate::git::executor::CancelToken::new();
    let files =
        crate::git::get_merge_comparison_files(&repo, target.trim(), source.trim(), &cancel)
            .unwrap();
    assert_eq!(files.len(), 506);
    let analysis =
        crate::git::analyze_merge_target_cancellable(&repo, "refs/heads/incoming", "main", &cancel)
            .unwrap();
    assert_eq!(
        analysis.comparison.as_ref().unwrap().files,
        files.len() as u64
    );
    let renamed = files
        .iter()
        .find(|file| file.path == "new name.txt")
        .unwrap();
    assert_eq!(renamed.status, "R");
    assert_eq!(renamed.old_path.as_deref(), Some("old name.txt"));
    assert_eq!(
        files
            .iter()
            .find(|file| file.path == "deleted.txt")
            .unwrap()
            .status,
        "D"
    );
    assert!(
        files
            .iter()
            .find(|file| file.path == "binary.bin")
            .unwrap()
            .is_binary
    );
    let literal = files
        .iter()
        .find(|file| file.path == "literal[1].txt")
        .unwrap();
    assert!(files.iter().any(|file| file.path == "tab\tname café.txt"));
    let diff = crate::git::get_merge_comparison_file(
        &repo,
        target.trim(),
        source.trim(),
        literal,
        &cancel,
    )
    .unwrap();
    assert!(diff.contains("+literal"));
    assert!(!diff.contains("+other"));
    let renamed_diff = crate::git::get_merge_comparison_file(
        &repo,
        target.trim(),
        source.trim(),
        renamed,
        &cancel,
    )
    .unwrap();
    assert!(renamed_diff.contains("rename from old name.txt"));
    let renamed_parsed = crate::features::changes::parser::parse_side_by_side_diff(
        &renamed_diff,
        &std::collections::HashMap::new(),
        false,
    );
    assert_eq!(renamed_parsed.len(), 1);
    let binary = files.iter().find(|file| file.path == "binary.bin").unwrap();
    let binary_diff =
        crate::git::get_merge_comparison_file(&repo, target.trim(), source.trim(), binary, &cancel)
            .unwrap();
    let binary_parsed = crate::features::changes::parser::parse_side_by_side_diff(
        &binary_diff,
        &std::collections::HashMap::new(),
        false,
    );
    assert_eq!(binary_parsed.len(), 1);
    assert_eq!(
        binary_parsed[0].kind,
        crate::features::changes::parser::FileDiffKind::Binary
    );
    assert!(binary_parsed[0].unified_len() > 0);
    cancel.cancel();
    assert!(
        crate::git::get_merge_comparison_file(
            &repo,
            target.trim(),
            source.trim(),
            literal,
            &cancel
        )
        .is_err()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merge_rejects_dirty_detached_and_active_operation_without_mutation() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_guard_{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let repo = dir.to_string_lossy().into_owned();
    run_git(&repo, &["init", "-b", "main"]).unwrap();
    run_git(&repo, &["config", "user.name", "Test User"]).unwrap();
    run_git(&repo, &["config", "user.email", "test@example.com"]).unwrap();
    fs::write(dir.join("tracked"), "base\n").unwrap();
    run_git(&repo, &["add", "tracked"]).unwrap();
    run_git(&repo, &["commit", "-m", "base"]).unwrap();
    run_git(&repo, &["branch", "incoming"]).unwrap();
    let head = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();

    fs::write(dir.join("tracked"), "local\n").unwrap();
    assert!(merge_branch(&repo, "incoming", false).is_err());
    assert_eq!(fs::read_to_string(dir.join("tracked")).unwrap(), "local\n");
    run_git(&repo, &["checkout", "--", "tracked"]).unwrap();
    fs::write(dir.join("untracked"), "keep\n").unwrap();
    assert!(merge_branch(&repo, "incoming", false).is_err());
    assert_eq!(fs::read_to_string(dir.join("untracked")).unwrap(), "keep\n");
    fs::remove_file(dir.join("untracked")).unwrap();

    run_git(&repo, &["checkout", "--detach"]).unwrap();
    assert!(merge_branch(&repo, "incoming", false).is_err());
    run_git(&repo, &["checkout", "main"]).unwrap();
    fs::write(dir.join(".git/CHERRY_PICK_HEAD"), head.trim()).unwrap();
    assert!(merge_branch(&repo, "incoming", false).is_err());
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
    assert!(dir.join(".git/CHERRY_PICK_HEAD").exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn merge_conflict_resolve_continue_and_abort_lifecycle() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(42);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_merge_test_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp repo");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init", "-b", "main"]).expect("git init");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

    let conflict_file = dir.join("shared.txt");
    fs::write(&conflict_file, "base line\n").expect("write base");
    run_git(&repo, &["add", "shared.txt"]).expect("add base");
    run_git(&repo, &["commit", "-m", "initial"]).expect("commit base");

    // Create branch with conflicting change
    run_git(&repo, &["checkout", "-b", "feat/incoming"]).expect("checkout feat");
    fs::write(&conflict_file, "from incoming\n").expect("write incoming");
    run_git(&repo, &["commit", "-am", "incoming change"]).expect("commit incoming");

    // Back to main with conflicting change
    run_git(&repo, &["checkout", "main"]).expect("checkout main");
    fs::write(&conflict_file, "from local\n").expect("write local");
    run_git(&repo, &["commit", "-am", "local change"]).expect("commit local");

    // 1. Merge triggers conflicts -> abort restores clean main
    assert_eq!(
        analyze_merge(&repo, "feat/incoming").unwrap().kind,
        MergeAnalysisKind::Conflicts
    );
    let outcome = merge_branch(&repo, "feat/incoming", false).expect("merge conflict");
    assert!(matches!(outcome, MergeOutcome::Conflicts { .. }));

    let status_out = run_git(
        &repo,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )
    .expect("status");
    let files = parse_porcelain_z(&status_out);
    let state = get_repo_merge_state(&repo, &files);
    assert_eq!(state.operation, Some(MergeOperationKind::Merge));
    assert_eq!(state.conflicted_files.len(), 1);
    assert_eq!(state.conflicted_files[0].path, "shared.txt");

    abort_merge_operation(&repo, MergeOperationKind::Merge).expect("abort merge");
    let after_abort = get_repo_merge_state(&repo, &[]);
    assert_eq!(after_abort.operation, None);
    assert_eq!(
        fs::read_to_string(&conflict_file).unwrap().trim(),
        "from local"
    );

    // 2. Merge again -> parse markers -> resolve with BothCurrentFirst -> write & stage -> continue
    let outcome2 = merge_branch(&repo, "feat/incoming", false).expect("merge conflict 2");
    assert!(matches!(outcome2, MergeOutcome::Conflicts { .. }));

    let raw_conflict = fs::read_to_string(&conflict_file).expect("read conflicted");
    let mut parsed = crate::features::conflicts::parser::parse_conflict_text(
        "shared.txt",
        &raw_conflict,
        'U',
        'U',
    );
    assert_eq!(parsed.conflict_count(), 1);
    parsed.apply_all(crate::features::conflicts::parser::ConflictChoice::BothCurrentFirst);
    let resolved = parsed.render_resolved_text();

    resolve_file_write_and_stage(&repo, "shared.txt", &resolved, true).expect("write and stage");
    continue_merge_operation(&repo, MergeOperationKind::Merge, Some("Resolve conflict"))
        .expect("continue merge");

    let after_finish = get_repo_merge_state(&repo, &[]);
    assert_eq!(after_finish.operation, None);
    assert!(after_finish.conflicted_files.is_empty());
    let final_text = fs::read_to_string(&conflict_file).unwrap();
    assert!(final_text.contains("from local"));
    assert!(final_text.contains("from incoming"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn push_pull_command_builders() {
    assert_eq!(build_pull_command(false, None, None), "git pull");
    assert_eq!(build_pull_command(true, None, None), "git pull --rebase");
    assert_eq!(
        build_pull_command(false, Some("origin"), Some("feat/new")),
        "git pull origin feat/new"
    );
    assert_eq!(
        build_pull_command(true, Some("origin"), Some("my branch")),
        "git pull --rebase origin \"my branch\""
    );
    assert_eq!(build_push_command(None, None), "git push");
    assert_eq!(
        build_push_command(Some("origin"), Some("feat/new")),
        "git push -u origin feat/new"
    );
}

#[test]
fn push_pull_and_pull_conflict_lifecycle_with_local_bare_remote() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(99);
    let root = std::env::temp_dir().join(format!("git_diff_ui_push_pull_test_{nonce}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create temp root");

    let bare_dir = root.join("remote.git");
    let clone_a_dir = root.join("clone_a");
    let clone_b_dir = root.join("clone_b");
    let root_str = root.to_string_lossy().into_owned();
    let bare_str = bare_dir.to_string_lossy().into_owned();
    let clone_a = clone_a_dir.to_string_lossy().into_owned();
    let clone_b = clone_b_dir.to_string_lossy().into_owned();

    run_git(&root_str, &["init", "--bare", "-b", "main", "remote.git"]).expect("init bare");

    // Setup clone_a without upstream yet
    fs::create_dir_all(&clone_a_dir).expect("mkdir clone_a");
    run_git(&clone_a, &["init", "-b", "main"]).expect("init a");
    run_git(&clone_a, &["config", "user.name", "User A"]).expect("user.name a");
    run_git(&clone_a, &["config", "user.email", "a@example.com"]).expect("email a");
    run_git(&clone_a, &["config", "pull.rebase", "false"]).expect("pull.rebase a");
    run_git(&clone_a, &["remote", "add", "origin", &bare_str]).expect("add remote a");

    fs::write(clone_a_dir.join("notes.txt"), "v1\n").expect("write v1");
    run_git(&clone_a, &["add", "notes.txt"]).expect("add v1");
    run_git(&clone_a, &["commit", "-m", "initial commit"]).expect("commit v1");

    let sync0 = get_branch_sync_status(&clone_a);
    assert_eq!(sync0.branch, "main");
    assert_eq!(sync0.upstream, None);
    assert_eq!(sync0.default_remote.as_deref(), Some("origin"));

    // First push sets upstream
    push_current_branch(&clone_a, Some("origin"), Some("main")).expect("push -u");
    let sync1 = get_branch_sync_status(&clone_a);
    assert_eq!(sync1.upstream.as_deref(), Some("origin/main"));
    assert_eq!(sync1.ahead, 0);
    assert_eq!(sync1.behind, 0);

    // Clone into clone_b, commit & push
    run_git(&root_str, &["clone", "-b", "main", &bare_str, "clone_b"]).expect("clone_b");
    run_git(&clone_b, &["config", "user.name", "User B"]).expect("user.name b");
    run_git(&clone_b, &["config", "user.email", "b@example.com"]).expect("email b");
    fs::write(clone_b_dir.join("notes.txt"), "from clone_b\n").expect("write b");
    run_git(&clone_b, &["commit", "-am", "commit from b"]).expect("commit b");

    let sync_b = get_branch_sync_status(&clone_b);
    assert_eq!(sync_b.ahead, 1);
    push_current_branch(&clone_b, None, None).expect("push b");

    // Conflicting commit in clone_a -> pull triggers Conflicts outcome
    fs::write(clone_a_dir.join("notes.txt"), "from clone_a\n").expect("write a");
    run_git(&clone_a, &["commit", "-am", "commit from a"]).expect("commit a");

    let pull_res = pull_current_branch(&clone_a, false, None, None).expect("pull conflict");
    assert!(matches!(pull_res, PullOutcome::Conflicts { .. }));

    let status_out = run_git(
        &clone_a,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )
    .expect("status a");
    let files = parse_porcelain_z(&status_out);
    let merge_state = get_repo_merge_state(&clone_a, &files);
    assert_eq!(merge_state.operation, Some(MergeOperationKind::Merge));
    assert_eq!(merge_state.conflicted_files.len(), 1);
    assert_eq!(merge_state.conflicted_files[0].path, "notes.txt");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn graph_log_tracks_parents_refs_and_head_across_branches() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(77);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_graph_test_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp repo");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init", "-b", "main"]).expect("git init");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

    fs::write(dir.join("app.txt"), "v1\n").expect("write v1");
    run_git(&repo, &["add", "app.txt"]).expect("add v1");
    run_git(&repo, &["commit", "-m", "initial"]).expect("commit 1");

    // Branch feat/ui and commit
    run_git(&repo, &["checkout", "-b", "feat/ui"]).expect("branch feat/ui");
    fs::write(dir.join("ui.txt"), "ui\n").expect("write ui");
    run_git(&repo, &["add", "ui.txt"]).expect("add ui");
    run_git(&repo, &["commit", "-m", "add ui"]).expect("commit ui");

    // Back to main, merge --no-ff
    run_git(&repo, &["checkout", "main"]).expect("checkout main");
    fs::write(dir.join("app.txt"), "v2\n").expect("write v2");
    run_git(&repo, &["commit", "-am", "main v2"]).expect("commit v2");
    run_git(
        &repo,
        &["merge", "--no-ff", "feat/ui", "-m", "Merge feat/ui"],
    )
    .expect("merge feat/ui");

    // Create another unmerged branch on top so HEAD is not row 0 when querying --all
    run_git(&repo, &["checkout", "-b", "feat/extra"]).expect("branch feat/extra");
    fs::write(dir.join("extra.txt"), "extra\n").expect("write extra");
    run_git(&repo, &["add", "extra.txt"]).expect("add extra");
    run_git(&repo, &["commit", "-m", "extra work"]).expect("commit extra");
    run_git(&repo, &["checkout", "main"]).expect("back to main");

    let (commits, has_more) =
        get_commit_graph_log(&repo, GraphBranchScope::All, 50).expect("graph log");
    assert!(!has_more);
    assert_eq!(commits.len(), 5);

    let merge_c = commits
        .iter()
        .find(|c| c.subject == "Merge feat/ui")
        .expect("merge commit");
    assert!(merge_c.is_merge);
    assert!(merge_c.is_head);
    assert_eq!(merge_c.parents.len(), 2);
    assert!(merge_c.refs.iter().any(|r| r.contains("refs/heads/main")));

    let head_count = commits.iter().filter(|c| c.is_head).count();
    assert_eq!(head_count, 1);

    let extra_c = commits
        .iter()
        .find(|c| c.subject == "extra work")
        .expect("extra commit");
    assert!(!extra_c.is_head);
    assert!(extra_c.refs.iter().any(|r| r == "refs/heads/feat/extra"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cherry_pick_clean_and_conflict_lifecycle() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(123);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_cherry_pick_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp repo");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init", "-b", "main"]).expect("git init");
    run_git(&repo, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&repo, &["config", "user.email", "test@example.com"]).expect("user.email");

    let shared = dir.join("shared.txt");
    fs::write(&shared, "base\n").expect("write base");
    run_git(&repo, &["add", "shared.txt"]).expect("add base");
    run_git(&repo, &["commit", "-m", "initial"]).expect("commit 1");

    // Create branch with clean commit + conflicting commit
    run_git(&repo, &["checkout", "-b", "feat/cp"]).expect("checkout feat/cp");
    let feature_only = dir.join("only_cp.txt");
    fs::write(&feature_only, "clean cp content\n").expect("write only_cp");
    run_git(&repo, &["add", "only_cp.txt"]).expect("add only_cp");
    run_git(&repo, &["commit", "-m", "clean cp commit"]).expect("commit clean cp");
    let clean_hash = run_git(&repo, &["rev-parse", "HEAD"])
        .expect("rev-parse clean")
        .trim()
        .to_string();

    fs::write(&shared, "from feat/cp\n").expect("write conflict cp");
    run_git(&repo, &["commit", "-am", "conflicting cp commit"]).expect("commit conflict cp");
    let conflict_hash = run_git(&repo, &["rev-parse", "HEAD"])
        .expect("rev-parse conflict")
        .trim()
        .to_string();

    // Switch to main and make conflicting edit
    run_git(&repo, &["checkout", "main"]).expect("checkout main");
    fs::write(&shared, "from main\n").expect("write main");
    run_git(&repo, &["commit", "-am", "main change"]).expect("commit main");

    // 1. Clean cherry-pick applies smoothly
    let out_clean = cherry_pick_commit(&repo, &clean_hash, &clean_hash[..7], false, false)
        .expect("clean cherry-pick");
    assert!(matches!(out_clean, CherryPickOutcome::Applied { .. }));
    assert_eq!(
        fs::read_to_string(&feature_only).unwrap().trim(),
        "clean cp content"
    );

    // 2. Conflicting cherry-pick transitions into CherryPick merge state -> abort restores main
    let out_conflict = cherry_pick_commit(&repo, &conflict_hash, &conflict_hash[..7], false, false)
        .expect("conflict cherry-pick");
    assert!(matches!(out_conflict, CherryPickOutcome::Conflicts { .. }));

    let status_out = run_git(
        &repo,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain",
            "-uall",
            "-z",
        ],
    )
    .expect("status");
    let files = parse_porcelain_z(&status_out);
    let state = get_repo_merge_state(&repo, &files);
    assert_eq!(state.operation, Some(MergeOperationKind::CherryPick));
    assert_eq!(state.conflicted_files.len(), 1);
    assert_eq!(state.conflicted_files[0].path, "shared.txt");

    abort_merge_operation(&repo, MergeOperationKind::CherryPick).expect("abort cherry-pick");
    assert_eq!(fs::read_to_string(&shared).unwrap().trim(), "from main");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn semver_and_tag_lifecycle_with_remote_push_and_delete() {
    assert!(parse_semver_tag("v1.16.13-release").is_ok());
    assert!(parse_semver_tag("v1.2.3").is_ok());
    assert!(parse_semver_tag("1.2.3-rc.1+2026").is_ok());
    assert!(parse_semver_tag("v01.2.3").is_err());
    assert!(parse_semver_tag("v1.2").is_err());
    assert!(parse_semver_tag("latest").is_err());

    assert_eq!(
        build_push_command_with_options(None, None, true),
        "git push --follow-tags"
    );
    assert_eq!(
        build_push_tag_command("origin", "v1.0.0"),
        "git push origin refs/tags/v1.0.0"
    );
    assert_eq!(
        build_push_all_tags_command("origin"),
        "git push origin --tags"
    );
    assert_eq!(
        build_remote_delete_tag_command("origin", "v1.0.0"),
        "git push origin :refs/tags/v1.0.0"
    );

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(99);
    let root = std::env::temp_dir().join(format!("git_diff_ui_tags_{nonce}"));
    let _ = fs::remove_dir_all(&root);
    let bare = root.join("remote.git");
    let local = root.join("local");
    fs::create_dir_all(&bare).expect("create bare");
    fs::create_dir_all(&local).expect("create local");
    let bare_str = bare.to_string_lossy().into_owned();
    let local_str = local.to_string_lossy().into_owned();

    run_git(&bare_str, &["init", "--bare"]).expect("bare init");
    run_git(&local_str, &["init", "-b", "main"]).expect("local init");
    run_git(&local_str, &["config", "user.name", "Test User"]).expect("user.name");
    run_git(&local_str, &["config", "user.email", "test@example.com"]).expect("user.email");
    fs::write(local.join("README.md"), "hello\n").expect("write readme");
    run_git(&local_str, &["add", "README.md"]).expect("add readme");
    run_git(&local_str, &["commit", "-m", "initial"]).expect("commit");
    run_git(&local_str, &["remote", "add", "origin", &bare_str]).expect("add origin");
    push_current_branch(&local_str, Some("origin"), Some("main")).expect("push main");

    // Invalid tag name rejected
    assert!(validate_tag_name(&local_str, "bad tag", false).is_err());
    assert!(create_tag(&local_str, "not-semver", None, None, true).is_err());

    // Create annotated & lightweight tags
    create_tag(&local_str, "v1.0.0", None, Some("First release"), true).expect("create v1.0.0");
    create_tag(&local_str, "v1.1.0-beta.1", None, None, true).expect("create v1.1.0-beta.1");

    let tags = list_tags(&local_str).expect("list_tags");
    assert_eq!(tags.len(), 2);
    let v1 = tags.iter().find(|t| t.name == "v1.0.0").expect("v1.0.0");
    assert!(v1.is_annotated);
    assert_eq!(v1.annotation, "First release");
    assert_eq!(v1.subject, "initial");

    let (next_patch, next_minor, next_major) = suggest_next_semver_tags(&tags);
    assert_eq!(next_patch, "v1.1.1");
    assert_eq!(next_minor, "v1.2.0");
    assert_eq!(next_major, "v2.0.0");

    // Push single tag & verify on bare remote
    push_tag(&local_str, "origin", "v1.0.0").expect("push v1.0.0");
    let remote_refs = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref");
    assert!(remote_refs.contains("refs/tags/v1.0.0"));
    assert!(!remote_refs.contains("refs/tags/v1.1.0-beta.1"));

    // Push all tags
    push_all_tags(&local_str, "origin").expect("push all tags");
    let remote_refs_2 = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref 2");
    assert!(remote_refs_2.contains("refs/tags/v1.1.0-beta.1"));

    // Delete remote & local tag
    delete_remote_tag(&local_str, "origin", "v1.1.0-beta.1").expect("delete remote tag");
    let remote_refs_3 = run_git(&bare_str, &["show-ref", "--tags"]).expect("remote show-ref 3");
    assert!(!remote_refs_3.contains("refs/tags/v1.1.0-beta.1"));
    delete_local_tag(&local_str, "v1.1.0-beta.1").expect("delete local tag");
    assert_eq!(list_tags(&local_str).unwrap().len(), 1);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn remote_origin_crud_and_protocol_detection() {
    let parsed = parse_remote_v_output(
        "upstream\tgit@github.com:org/repo.git (fetch)\n\
             upstream\tgit@github.com:org/repo.git (push)\n\
             origin\thttps://github.com/user/repo.git (fetch)\n\
             origin\tssh://git@github.com/user/repo.git (push)\n",
    );
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].name, "origin");
    assert_eq!(parsed[0].protocol_badge(), "HTTPS");
    assert!(parsed[0].has_custom_push_url());
    assert_eq!(parsed[1].name, "upstream");
    assert_eq!(parsed[1].protocol_badge(), "SSH");
    assert!(!parsed[1].has_custom_push_url());

    assert!(validate_remote_name("origin").is_ok());
    assert!(validate_remote_name("bad name").is_err());
    assert!(validate_remote_name("-origin").is_err());
    assert!(validate_remote_url("https://gitlab.com/a/b.git").is_ok());
    assert!(validate_remote_url("").is_err());

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(77);
    let dir = std::env::temp_dir().join(format!("git_diff_ui_remotes_{nonce}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    let repo = dir.to_string_lossy().into_owned();

    run_git(&repo, &["init", "-b", "main"]).expect("git init");
    assert!(list_remotes(&repo).is_empty());

    add_remote(
        &repo,
        "origin",
        "https://github.com/example/app.git",
        Some("git@github.com:example/app.git"),
    )
    .expect("add origin");

    let list1 = list_remotes(&repo);
    assert_eq!(list1.len(), 1);
    assert_eq!(list1[0].name, "origin");
    assert_eq!(list1[0].fetch_url, "https://github.com/example/app.git");
    assert_eq!(list1[0].push_url, "git@github.com:example/app.git");
    assert!(list1[0].has_custom_push_url());

    let sync = get_branch_sync_status(&repo);
    assert_eq!(sync.default_remote.as_deref(), Some("origin"));
    assert_eq!(
        sync.default_remote_url.as_deref(),
        Some("https://github.com/example/app.git")
    );

    // Update URL, clear custom push URL, and rename remote
    update_remote(
        &repo,
        "origin",
        "upstream",
        "git@gitlab.com:example/app.git",
        None,
    )
    .expect("update remote");

    let list2 = list_remotes(&repo);
    assert_eq!(list2.len(), 1);
    assert_eq!(list2[0].name, "upstream");
    assert_eq!(list2[0].fetch_url, "git@gitlab.com:example/app.git");
    assert!(!list2[0].has_custom_push_url());

    remove_remote(&repo, "upstream").expect("remove remote");
    assert!(list_remotes(&repo).is_empty());

    let _ = fs::remove_dir_all(&dir);
}
