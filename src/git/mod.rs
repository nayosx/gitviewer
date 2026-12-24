pub(crate) mod branches;
pub(crate) mod commits;
pub(crate) mod executor;
pub(crate) mod merge;
pub(crate) mod models;
pub(crate) mod parsers;
pub(crate) mod paths;
pub(crate) mod remotes;
pub(crate) mod runner;
pub(crate) mod staging;
pub(crate) mod stash;
pub(crate) mod status_diff;
pub(crate) mod tags;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use branches::load_repo_branch_summary;
pub(crate) use branches::{
    create_local_branch, delete_local_and_remote_branch, delete_local_branch, delete_remote_branch,
    fetch_remote_prune, list_branch_catalog, load_repo_branches_and_remotes_fast,
    pull_current_branch, push_current_branch_with_options, rename_branch_with_remote,
    rename_local_branch, rename_remote_branch_only, switch_branch,
};
#[cfg(test)]
pub(crate) use branches::{get_branch_sync_status, get_current_branch, list_local_branches};
pub(crate) use commits::{
    GraphRefSnapshot, cherry_pick_commit, commit_staged_with_options, get_commit_diff_raw,
    get_commit_graph_log_page, get_commit_log, get_commit_metadata, get_last_commit_message,
    remote_branches_containing_commit, revert_commit, rollback_to_commit,
};
#[cfg(test)]
pub(crate) use commits::{commit_staged, get_commit_details, get_commit_graph_log};
#[cfg(test)]
pub(crate) use merge::get_merge_comparison;
pub(crate) use merge::{
    AutomaticMergeMode, MergeAnalysis, MergeAnalysisKind, MergeBlocker, MergeExpected,
    MergeStrategy, abort_merge_operation, analyze_merge_cancellable,
    analyze_merge_hover_cancellable, analyze_merge_target_cancellable, continue_merge_operation,
    expected_merge_result, get_merge_comparison_file, get_merge_comparison_files,
    get_repo_merge_state, merge_analyzed, resolve_delete_modify_conflict,
    resolve_file_write_and_stage_checked,
};
pub(crate) use models::{
    BranchCatalog, BranchSyncStatus, CherryPickOutcome, CommitDetails, ConflictResolveError,
    DeleteModifyResolution, GraphBranchScope, LogCommit, MergeOperationKind, MergeOutcome,
    PullOutcome, RemoteActionError, RemoteEntry, RepoMergeState, ResetMode, StashEntry,
    UntrackedFile, WorkingFile, WorkingSummary,
};
#[cfg(test)]
pub(crate) use models::{BranchHeadState, GitMetaField, WorkingDiff};
pub(crate) use parsers::{
    build_fetch_prune_command, build_pull_command, build_push_all_tags_command,
    build_push_command_with_options, build_push_tag_command, build_remote_delete_command,
    build_remote_delete_tag_command, build_remote_rename_command, is_unmerged_delete_error,
    parse_semver_tag, parse_upstream_remote, suggest_next_semver_tags,
};
pub(crate) use remotes::{
    add_remote, remove_remote, update_remote, validate_remote_name, validate_remote_url,
};
pub(crate) use runner::check_git_installed;
#[cfg(test)]
pub(crate) use runner::run_git;
pub(crate) use staging::{
    discard_file_changes, stage_all, stage_file, stage_files, unstage_all, unstage_file,
};
pub(crate) use stash::{apply_stash, create_manual_stash, drop_stash, list_stashes};
#[cfg(test)]
pub(crate) use status_diff::{get_file_diff, get_working_diff, get_working_diff_with_cancel};
pub(crate) use status_diff::{
    get_files_diff_batch_with_cancel, get_working_summary_with_cancel,
    read_untracked_file_single_with_limit, validate_single_repo,
};
pub(crate) use tags::{create_tag, delete_local_tag, delete_remote_tag, push_all_tags, push_tag};
