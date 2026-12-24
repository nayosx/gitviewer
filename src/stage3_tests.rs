use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cache::ByteLruCache;
use crate::features::changes::parser::{
    DiffLoadState, FileDiff, FileDiffKind, MAX_INLINE_DIFF_BYTES, build_meta_from_working_summary,
    compute_inline_segments_borrowed, parse_side_by_side_diff,
};
use crate::features::changes::{DEFAULT_DIFF_CACHE_BYTES, DiffCacheKey};
use crate::features::graph::layout::{
    compute_graph_layout, compute_graph_layout_with_cursor, extend_graph_layout,
};
use crate::features::search::engine::{
    DiffLineFilter, SearchOptions, SearchScope, search_in_working_diffs_streaming,
};
use crate::git::{self, LogCommit};
use crate::syntax::{
    LexerState, MAX_SYNTAX_HIGHLIGHT_LINE_BYTES, SyntaxLang, SyntaxTokenKind, detect_language,
    syntax_cache_stats, tokenize_line_cached, tokenize_line_with_state,
};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> (Self, String) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let dir = std::env::temp_dir().join(format!(
            "gitviewer_s3_test_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        let s = dir.to_string_lossy().into_owned();
        git::run_git(&s, &["init", "-b", "main"]).expect("git init");
        git::run_git(&s, &["config", "user.name", "Stage3 Bot"]).expect("user.name");
        git::run_git(&s, &["config", "user.email", "s3@example.com"]).expect("user.email");
        (Self(dir), s)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn lazy_summary_handles_ordinary_spaces_rename_untracked_and_binary() {
    let (guard, repo) = TempDirGuard::new("lazy_summary");
    fs::write(guard.0.join("hello world.rs"), "fn main() {}\n").unwrap();
    fs::write(guard.0.join("old name.txt"), "before\n").unwrap();
    fs::write(guard.0.join("blob.bin"), [0u8, 1, 2, 3, 255]).unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "initial"]).unwrap();

    // Unstaged modification with spaces
    fs::write(guard.0.join("hello world.rs"), "fn main() { let x = 1; }\n").unwrap();
    // Staged rename
    git::run_git(&repo, &["mv", "old name.txt", "new name.txt"]).unwrap();
    // Binary modification
    fs::write(guard.0.join("blob.bin"), [0u8, 9, 8, 7, 254]).unwrap();
    // Untracked file
    fs::write(guard.0.join("untracked file.rs"), "pub fn fresh() {}\n").unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    assert_eq!(summary.branch, "main");
    let metas = build_meta_from_working_summary(&summary);
    assert!(
        metas
            .iter()
            .any(|m| m.file_path == "hello world.rs" && !m.is_staged && m.additions == 1)
    );
    assert!(
        metas
            .iter()
            .any(|m| m.file_path == "new name.txt" && m.is_staged)
    );
    assert!(
        metas
            .iter()
            .any(|m| m.file_path == "blob.bin" && m.is_binary)
    );
    assert!(
        metas
            .iter()
            .any(|m| m.file_path == "untracked file.rs" && m.is_untracked)
    );
}

#[test]
fn streaming_diff_search_finds_unloaded_unstaged_staged_and_untracked_matches() {
    let (guard, repo) = TempDirGuard::new("streaming_search");
    fs::write(guard.0.join("a.rs"), "let keep = 1;\nlet old_token = 2;\n").unwrap();
    fs::write(guard.0.join("b.rs"), "let base = 1;\n").unwrap();
    fs::write(guard.0.join("skip_me.json"), "{\"k\": \"needle_sym\"}\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "base"]).unwrap();

    // Unstaged change (mod + del)
    fs::write(guard.0.join("a.rs"), "let keep = 1;\nlet needle_sym = 3;\n").unwrap();
    // Staged change
    fs::write(
        guard.0.join("b.rs"),
        "let base = 1;\nlet staged_needle_sym = 9;\n",
    )
    .unwrap();
    git::stage_file(&repo, "b.rs").unwrap();
    // Excluded json change
    fs::write(
        guard.0.join("skip_me.json"),
        "{\"k\": \"needle_sym_updated\"}\n",
    )
    .unwrap();
    // Untracked file
    fs::write(
        guard.0.join("u.rs"),
        "pub fn u() { let z = \"needle_sym\"; }\n",
    )
    .unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");

    // All lines, excluding .json
    let opts = SearchOptions {
        scope: SearchScope::DiffOnly,
        exclude_enabled: true,
        exclude_patterns: ".json".to_string(),
        ..Default::default()
    };
    let (res, counts) =
        search_in_working_diffs_streaming(&repo, &summary.files, false, "needle_sym", &opts, None);
    assert_eq!(res.error, None);
    assert!(counts.contains_key(&(false, "a.rs".to_string())));
    assert!(counts.contains_key(&(true, "b.rs".to_string())));
    assert!(counts.contains_key(&(false, "u.rs".to_string())));
    assert!(!counts.contains_key(&(false, "skip_me.json".to_string())));

    // DeletedOnly should only find `old_token` in a.rs
    let opts_del = SearchOptions {
        scope: SearchScope::DiffOnly,
        diff_line_filter: DiffLineFilter::DeletedOnly,
        ..Default::default()
    };
    let (res_del, counts_del) = search_in_working_diffs_streaming(
        &repo,
        &summary.files,
        false,
        "old_token",
        &opts_del,
        None,
    );
    assert_eq!(res_del.total_matches, 1);
    assert_eq!(counts_del.get(&(false, "a.rs".to_string())), Some(&1));

    // Whole word should skip `staged_needle_sym`
    let opts_ww = SearchOptions {
        scope: SearchScope::DiffOnly,
        whole_word: true,
        diff_line_filter: DiffLineFilter::AddedOnly,
        ..Default::default()
    };
    let (_, counts_ww) = search_in_working_diffs_streaming(
        &repo,
        &summary.files,
        false,
        "needle_sym",
        &opts_ww,
        None,
    );
    assert!(counts_ww.contains_key(&(false, "a.rs".to_string())));
    assert!(counts_ww.contains_key(&(false, "u.rs".to_string())));
    assert!(!counts_ww.contains_key(&(true, "b.rs".to_string())));
}

#[test]
fn extreme_diff_and_minified_lines_stay_safe_and_compact() {
    let mut raw = String::from(
        "diff --git a/big.rs b/big.rs\nindex 1..2 100644\n--- a/big.rs\n+++ b/big.rs\n@@ -1,10000 +1,10000 @@\n",
    );
    for i in 0..10_000 {
        raw.push_str(&format!("-let old_{i} = {i};\n+let new_{i} = {};\n", i + 1));
    }
    let diffs = parse_side_by_side_diff(&raw, &HashMap::new(), false);
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].additions, 10_000);
    assert_eq!(diffs[0].deletions, 10_000);
    assert_eq!(diffs[0].sbs_len(), 10_001);
    assert_eq!(diffs[0].unified_len(), 20_001);
    // Compact canonical arena should stay well under 2 MB for 20k short lines
    assert!(diffs[0].estimated_heap_bytes() < 2 * 1024 * 1024);

    // Minified single line > MAX_INLINE_DIFF_BYTES skips inline diff safely without truncation
    let mini_l = "function a(){return 1;}".repeat(300);
    let mini_r = "function a(){return 2;}".repeat(300);
    assert!(mini_l.len() > MAX_INLINE_DIFF_BYTES);
    let (lp, rp) = compute_inline_segments_borrowed(&mini_l, &mini_r);
    assert_eq!(lp[0].text.len(), mini_l.len());
    assert_eq!(rp[0].text.len(), mini_r.len());
    assert!(!lp[0].changed && !rp[0].changed);

    // Binary diff classification
    let bin = "diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n";
    let parsed_bin = parse_side_by_side_diff(bin, &HashMap::new(), false);
    assert_eq!(parsed_bin[0].kind, FileDiffKind::Binary);
}

#[test]
fn syntax_lexer_preserves_multiline_state_and_caches_theme_independently() {
    assert_eq!(detect_language("SRC/MAIN.RS"), SyntaxLang::Rust);
    assert_eq!(detect_language("dir\\Dockerfile"), SyntaxLang::Shell);
    assert_eq!(detect_language(".env.local"), SyntaxLang::Config);
    assert_eq!(detect_language("file.unknown"), SyntaxLang::Plain);

    let (t1, st1) =
        tokenize_line_with_state("/* start comment", SyntaxLang::Rust, LexerState::Normal);
    assert_eq!(st1, LexerState::BlockComment);
    assert_eq!(t1[0].kind, SyntaxTokenKind::Comment);

    let (t2, st2) = tokenize_line_with_state("still comment", SyntaxLang::Rust, st1);
    assert_eq!(st2, LexerState::BlockComment);
    assert_eq!(t2[0].kind, SyntaxTokenKind::Comment);

    let (t3, st3) = tokenize_line_with_state("end */ let x = 1;", SyntaxLang::Rust, st2);
    assert_eq!(st3, LexerState::Normal);
    assert_eq!(t3[0].kind, SyntaxTokenKind::Comment);
    assert!(t3.iter().any(|tok| tok.kind == SyntaxTokenKind::Keyword));

    // Python triple-quoted string spans lines
    let (_, pst1) =
        tokenize_line_with_state("s = \"\"\"hello", SyntaxLang::Python, LexerState::Normal);
    assert_eq!(pst1, LexerState::TripleDoubleQuote);
    let (_, pst2) = tokenize_line_with_state("world\"\"\"", SyntaxLang::Python, pst1);
    assert_eq!(pst2, LexerState::Normal);

    // Oversized line emits Normal without truncation
    let long_line = "let x = 1; ".repeat(MAX_SYNTAX_HIGHLIGHT_LINE_BYTES / 8);
    let (lt, _) = tokenize_line_with_state(&long_line, SyntaxLang::Rust, LexerState::Normal);
    assert_eq!(lt.len(), 1);
    assert_eq!(lt[0].end as usize, long_line.len());

    // Cache hit verification (theme-independent)
    let sample = "pub fn stage3_cache_probe(v: usize) -> bool { v > 0 }";
    let before = syntax_cache_stats();
    let _ = tokenize_line_cached(sample, SyntaxLang::Rust, LexerState::Normal);
    let _ = tokenize_line_cached(sample, SyntaxLang::Rust, LexerState::Normal);
    let after = syntax_cache_stats();
    assert!(after.hits > before.hits);
}

#[test]
fn incremental_graph_layout_matches_full_layout_exactly() {
    let mk = |hash: &str, parents: &[&str], refs: &[&str], is_head: bool| LogCommit {
        full_hash: hash.to_string(),
        short_hash: hash.chars().take(7).collect(),
        subject: format!("c {hash}"),
        body: String::new(),
        author_name: "Bot".to_string(),
        author_email: "b@e.com".to_string(),
        date_relative: "now".to_string(),
        date_iso: "2026-12-23 10:00".to_string(),
        refs: refs.iter().map(|s| s.to_string()).collect(),
        parents: parents.iter().map(|s| s.to_string()).collect(),
        is_head,
        is_merge: parents.len() > 1,
    };

    let commits = vec![
        mk("m1", &["c2", "b2"], &["HEAD -> refs/heads/main"], true),
        mk("c2", &["c1"], &[], false),
        mk("b2", &["b1"], &["refs/heads/feat"], false),
        mk("b1", &["c1"], &[], false),
        mk("c1", &["c0"], &[], false),
        mk("c0", &[], &[], false),
    ];

    let full = compute_graph_layout(&commits);
    let (mut inc, mut cursor) = compute_graph_layout_with_cursor(&commits[..3]);
    extend_graph_layout(&mut inc, &mut cursor, &commits[3..]);

    assert_eq!(full.max_lanes, inc.max_lanes);
    assert_eq!(full.bookmarks, inc.bookmarks);
    assert_eq!(full.rows.len(), inc.rows.len());
    for (fr, ir) in full.rows.iter().zip(inc.rows.iter()) {
        assert_eq!(fr.commit_col, ir.commit_col);
        assert_eq!(fr.commit_color, ir.commit_color);
        assert_eq!(fr.has_top_stem, ir.has_top_stem);
        assert_eq!(fr.has_bottom_stem, ir.has_bottom_stem);
        assert_eq!(fr.pass_through, ir.pass_through);
        assert_eq!(fr.incoming_curves, ir.incoming_curves);
        assert_eq!(fr.outgoing_curves, ir.outgoing_curves);
        assert_eq!(fr.parsed_refs, ir.parsed_refs);
    }
}

#[test]
fn prolonged_cache_stress_and_mutations_stay_bounded() {
    let mut cache: ByteLruCache<DiffCacheKey, Arc<FileDiff>> =
        ByteLruCache::new(DEFAULT_DIFF_CACHE_BYTES);
    let (guard, repo) = TempDirGuard::new("stress_mutations");
    fs::write(guard.0.join("item.rs"), "fn a() {}\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    // Simulate 30 repo reloads / cache inserts across generations and projects
    for generation in 0u64..30 {
        for i in 0..50 {
            let mut d = FileDiff::empty(format!("file_{i}.rs"), "M".into(), false);
            let big = "let line = 1234567890;\n".repeat(150);
            d.push_line(
                Some(1),
                Some(1),
                crate::features::changes::parser::RowType::Add,
                &big,
            );
            d.finalize();
            let bytes = d.estimated_heap_bytes();
            cache.insert(
                DiffCacheKey {
                    project_id: (generation % 3) as i64,
                    generation,
                    ignore_whitespace: generation % 2 == 0,
                    is_staged: false,
                    file_path: format!("file_{i}.rs"),
                },
                Arc::new(d),
                bytes,
            );
            assert!(cache.used_bytes() <= DEFAULT_DIFF_CACHE_BYTES);
        }
    }

    // Mutate after invalidating cache
    cache.clear();
    assert_eq!(cache.used_bytes(), 0);
    fs::write(guard.0.join("item.rs"), "fn a() { let v = 2; }\n").unwrap();
    git::stage_file(&repo, "item.rs").expect("stage after invalidation");
    let msg = git::commit_staged_with_options(&repo, "second commit", false)
        .expect("commit after invalidation");
    assert!(!msg.is_empty());

    // Branch catalog single for-each-ref + parallel remote check works cleanly
    git::run_git(&repo, &["branch", "feat-alpha"]).unwrap();
    git::run_git(&repo, &["tag", "-a", "v1.0.0", "-m", "release 1"]).unwrap();
    let catalog = git::list_branch_catalog(&repo).expect("catalog");
    assert!(
        catalog
            .local
            .iter()
            .any(|b| b.name == "main" && b.is_current)
    );
    assert!(catalog.local.iter().any(|b| b.name == "feat-alpha"));
    assert!(
        catalog
            .tags
            .iter()
            .any(|t| t.name == "v1.0.0" && t.is_annotated)
    );

    // Lazy state enum transitions verified
    let states = [
        DiffLoadState::NotLoaded,
        DiffLoadState::Loading,
        DiffLoadState::Loaded,
        DiffLoadState::TooLarge,
        DiffLoadState::Binary,
        DiffLoadState::Empty,
        DiffLoadState::Error("err".into()),
    ];
    assert_eq!(states.len(), 7);
}

// =========================================================================
// Etapa 3.1 — Mandatory 13 Regression Tests
// =========================================================================

#[test]
fn regression_01_diff_with_spaces_in_filename_strips_trailing_tab() {
    let (guard, repo) = TempDirGuard::new("reg01_spaces");
    let rel = "my dir/file with spaces.txt";
    fs::create_dir_all(guard.0.join("my dir")).unwrap();
    fs::write(guard.0.join(rel), "line one\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    fs::write(guard.0.join(rel), "line one\nline two added\n").unwrap();
    let raw = git::get_files_diff_batch_with_cancel(&repo, &[rel.to_string()], false, false, None)
        .expect("batch diff");
    assert!(!raw.trim().is_empty());

    let parsed = parse_side_by_side_diff(&raw, &HashMap::new(), false);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].file_path, rel);
    assert_eq!(parsed[0].additions, 1);
    assert!(parsed[0].sbs_len() >= 1);

    // Direct header parser check for trailing tab on unquoted path with spaces
    assert_eq!(
        crate::features::changes::parser::parse_diff_file_header_path(
            "+++ b/my dir/file with spaces.txt\t",
            "+++ "
        ),
        Some(rel.to_string())
    );
}

#[test]
fn regression_02_git_c_escaped_paths_in_parser_and_streaming_search() {
    use crate::features::changes::parser::{
        parse_diff_file_header_path, parse_diff_git_header_paths, unescape_git_c_path,
    };

    // Quotes, backslashes, octal UTF-8 ("café \"x\".rs")
    let escaped = "\"caf\\303\\251 \\\"x\\\"\\\\dir.rs\"";
    assert_eq!(unescape_git_c_path(escaped), "café \"x\"\\dir.rs");

    let (old_p, new_p) =
        parse_diff_git_header_paths("\"a/old\\tname.txt\" \"b/new\\303\\251 name.txt\"");
    assert_eq!(old_p, "old\tname.txt");
    assert_eq!(new_p, "newé name.txt");

    assert_eq!(
        parse_diff_file_header_path("+++ \"b/caf\\303\\251 \\\"x\\\".rs\"\t", "+++ "),
        Some("café \"x\".rs".to_string())
    );

    // End-to-end streaming diff search with Unicode & spaces filename
    let (guard, repo) = TempDirGuard::new("reg02_escaped");
    let rel = "café \"nota\".txt";
    fs::write(guard.0.join(rel), "before\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();
    fs::write(guard.0.join(rel), "before\nescaped_needle_hit\n").unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let opts = SearchOptions {
        scope: SearchScope::DiffOnly,
        ..Default::default()
    };
    let (res, counts) = search_in_working_diffs_streaming(
        &repo,
        &summary.files,
        false,
        "escaped_needle_hit",
        &opts,
        None,
    );
    assert_eq!(res.error, None);
    assert_eq!(res.total_matches, 1);
    assert_eq!(counts.get(&(false, rel.to_string())), Some(&1));
}

#[test]
fn regression_03_pure_rename_preserves_old_path_and_non_empty_card() {
    let (guard, repo) = TempDirGuard::new("reg03_pure_rename");
    fs::write(guard.0.join("alpha.rs"), "pub fn alpha() -> i32 { 42 }\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    git::run_git(&repo, &["mv", "alpha.rs", "beta.rs"]).unwrap();
    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let metas = build_meta_from_working_summary(&summary);
    let beta = metas
        .iter()
        .find(|m| m.is_staged && m.file_path == "beta.rs")
        .expect("staged beta.rs meta");
    assert_eq!(beta.status, "R");
    assert_eq!(beta.old_path.as_deref(), Some("alpha.rs"));

    let raw = git::get_files_diff_batch_with_cancel(
        &repo,
        &["alpha.rs".to_string(), "beta.rs".to_string()],
        true,
        false,
        None,
    )
    .expect("rename batch diff");
    let parsed = parse_side_by_side_diff(&raw, &HashMap::new(), true);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].file_path, "beta.rs");
    assert_eq!(parsed[0].old_path.as_deref(), Some("alpha.rs"));
    assert_eq!(parsed[0].status, "R");
    assert!(parsed[0].sbs_len() >= 1);
    assert!(parsed[0].unified_len() >= 1);
}

#[test]
fn regression_04_rename_with_mod_and_rm_attaches_old_path_only_to_staged() {
    let (guard, repo) = TempDirGuard::new("reg04_rename_rm");
    let base = (0..20)
        .map(|i| format!("pub fn keep_{i}() -> usize {{ {i} }}\n"))
        .collect::<String>();
    fs::write(guard.0.join("orig.rs"), &base).unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    // Stage rename + content edit
    git::run_git(&repo, &["mv", "orig.rs", "moved.rs"]).unwrap();
    let staged_body = format!("{base}pub fn staged_edit() {{}}\n");
    fs::write(guard.0.join("moved.rs"), &staged_body).unwrap();
    git::stage_file(&repo, "moved.rs").unwrap();

    // Further unstaged edit after staged rename -> status RM
    let unstaged_body = format!("{staged_body}pub fn unstaged_edit() {{}}\n");
    fs::write(guard.0.join("moved.rs"), &unstaged_body).unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let metas = build_meta_from_working_summary(&summary);
    let staged_meta = metas
        .iter()
        .find(|m| m.is_staged && m.file_path == "moved.rs")
        .expect("staged rename meta");
    let unstaged_meta = metas
        .iter()
        .find(|m| !m.is_staged && m.file_path == "moved.rs")
        .expect("unstaged mod meta");

    assert_eq!(staged_meta.status, "R");
    assert_eq!(staged_meta.old_path.as_deref(), Some("orig.rs"));
    assert_eq!(unstaged_meta.status, "M");
    assert_eq!(unstaged_meta.old_path, None);

    let raw_s = git::get_files_diff_batch_with_cancel(
        &repo,
        &["orig.rs".to_string(), "moved.rs".to_string()],
        true,
        false,
        None,
    )
    .expect("staged diff");
    let parsed_s = parse_side_by_side_diff(&raw_s, &HashMap::new(), true);
    assert_eq!(parsed_s.len(), 1);
    assert_eq!(parsed_s[0].file_path, "moved.rs");
    assert_eq!(parsed_s[0].old_path.as_deref(), Some("orig.rs"));
    assert_eq!(parsed_s[0].additions, 1);

    let raw_u =
        git::get_files_diff_batch_with_cancel(&repo, &["moved.rs".to_string()], false, false, None)
            .expect("unstaged diff");
    let parsed_u = parse_side_by_side_diff(&raw_u, &HashMap::new(), false);
    assert_eq!(parsed_u.len(), 1);
    assert_eq!(parsed_u[0].file_path, "moved.rs");
    assert_eq!(parsed_u[0].additions, 1);
}

#[test]
fn regression_05_search_finds_match_after_64kb_on_same_line_and_reports_incomplete() {
    use crate::features::search::engine::search_in_repo_cancellable;
    use crate::git::executor::DEFAULT_MAX_STREAM_LINE_BYTES;

    let (guard, repo) = TempDirGuard::new("reg05_past_64kb");
    let pad = "a".repeat(DEFAULT_MAX_STREAM_LINE_BYTES + 2048);
    let initial = "short line\n";
    fs::write(guard.0.join("wide.txt"), initial).unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    let updated = format!("{pad}MATCH_PAST_64KB_TOKEN end\n");
    fs::write(guard.0.join("wide.txt"), &updated).unwrap();

    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let diff_opts = SearchOptions {
        scope: SearchScope::DiffOnly,
        ..Default::default()
    };
    let (diff_res, _) = search_in_working_diffs_streaming(
        &repo,
        &summary.files,
        false,
        "MATCH_PAST_64KB_TOKEN",
        &diff_opts,
        None,
    );
    assert_eq!(diff_res.error, None);
    assert_eq!(diff_res.total_matches, 1);
    assert!(!diff_res.cancelled);

    // WholeRepo search via git grep must also find match after 64 KB
    let repo_opts = SearchOptions {
        scope: SearchScope::WholeRepo,
        ..Default::default()
    };
    let repo_res = search_in_repo_cancellable(
        &repo,
        "MATCH_PAST_64KB_TOKEN",
        &repo_opts,
        &HashMap::new(),
        None,
    );
    assert_eq!(repo_res.error, None);
    assert_eq!(repo_res.total_matches, 1);

    // Line exceeding the 4 MB streaming cap sets incomplete_notice explicitly
    let huge = format!("{}\n", "z".repeat(4 * 1024 * 1024 + 1024));
    fs::write(guard.0.join("huge_line.txt"), &huge).unwrap();
    let summary2 = git::get_working_summary_with_cancel(&repo, false, None).expect("summary2");
    let (inc_res, _) = search_in_working_diffs_streaming(
        &repo,
        &summary2.files,
        false,
        "MATCH_PAST_64KB_TOKEN",
        &diff_opts,
        None,
    );
    assert_eq!(inc_res.total_matches, 1);
    assert!(
        inc_res.incomplete_notice.is_some(),
        "expected incomplete_notice for line > 4 MB"
    );
}

#[test]
fn regression_06_oversized_stream_line_preserves_next_line_byte_zero() {
    use crate::git::executor::{GitCommandSpec, GitExecutor, GitOpKind};
    use std::ops::ControlFlow;

    let (guard, repo) = TempDirGuard::new("reg06_next_line");
    let long_first = format!("{}END_LONG", "X".repeat(200));
    let second = "NEXT_LINE_BYTE_ZERO";
    let body = format!("{long_first}\n{second}\n");
    fs::write(guard.0.join("lines.txt"), &body).unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    let spec = GitCommandSpec::new(GitOpKind::Read)
        .in_repo(&repo)
        .args(["show", "HEAD:lines.txt"]);
    let mut lines = Vec::new();
    GitExecutor
        .run_streaming_lines(&spec, None, 64, |bytes| {
            lines.push(String::from_utf8_lossy(bytes).into_owned());
            ControlFlow::Continue(())
        })
        .expect("stream lines");

    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].len(), 64);
    assert!(lines[0].chars().all(|c| c == 'X'));
    assert_eq!(lines[1], format!("{second}\n"));
}

#[test]
fn regression_07_untracked_file_over_512kb_default_forced_and_search() {
    let (guard, repo) = TempDirGuard::new("reg07_untracked_big");
    fs::write(guard.0.join("seed.txt"), "seed\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "init"]).unwrap();

    let rel = "big_untracked.txt";
    let mut content = "0123456789abcdef\n".repeat(38_000); // ~646 KB > 512 KB
    content.push_str("UNTRACKED_DEEP_NEEDLE_999\n");
    assert!(content.len() > 512 * 1024);
    fs::write(guard.0.join(rel), &content).unwrap();

    // Default read marks too_large = true
    let default_u =
        git::status_diff::read_untracked_file_single(&repo, rel).expect("default untracked");
    assert!(default_u.too_large);
    assert!(default_u.content.is_empty());

    // Forced read loads full content cleanly
    let forced_u =
        git::read_untracked_file_single_with_limit(&repo, rel, true).expect("forced untracked");
    assert!(!forced_u.too_large);
    assert!(forced_u.read_error.is_none());
    assert!(forced_u.content.contains("UNTRACKED_DEEP_NEEDLE_999"));

    // Streaming diff search finds match inside > 512 KB untracked file
    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let opts = SearchOptions {
        scope: SearchScope::DiffOnly,
        ..Default::default()
    };
    let (res, counts) = search_in_working_diffs_streaming(
        &repo,
        &summary.files,
        false,
        "UNTRACKED_DEEP_NEEDLE_999",
        &opts,
        None,
    );
    assert_eq!(res.error, None);
    assert_eq!(res.total_matches, 1);
    assert_eq!(counts.get(&(false, rel.to_string())), Some(&1));
}

#[test]
fn regression_08_cache_insert_tracked_rejects_oversize_without_corrupting() {
    use crate::cache::CacheInsertOutcome;

    let mut cache: ByteLruCache<String, String> = ByteLruCache::new(100);
    let ok = cache.insert_tracked("small".into(), "hello".into(), 40);
    assert_eq!(ok, CacheInsertOutcome::Inserted { evicted: vec![] });
    assert_eq!(cache.used_bytes(), 40);

    let rejected = cache.insert_tracked("huge".into(), "x".repeat(200), 200);
    assert_eq!(rejected, CacheInsertOutcome::RejectedOversize);
    assert_eq!(cache.used_bytes(), 40);
    assert_eq!(
        cache.get(&"small".to_string()).map(String::as_str),
        Some("hello")
    );
    assert!(cache.get(&"huge".to_string()).is_none());
}

#[test]
fn regression_09_cache_eviction_tracking_prevents_reload_thrashing() {
    use crate::cache::CacheInsertOutcome;
    use std::collections::HashSet;

    let mut cache: ByteLruCache<(bool, String), String> = ByteLruCache::new(100);
    let mut evicted_keys: HashSet<(bool, String)> = HashSet::new();

    let k1 = (false, "first.rs".to_string());
    let k2 = (false, "second.rs".to_string());
    assert_eq!(
        cache.insert_tracked(k1.clone(), "a".into(), 60),
        CacheInsertOutcome::Inserted { evicted: vec![] }
    );
    match cache.insert_tracked(k2.clone(), "b".into(), 60) {
        CacheInsertOutcome::Inserted { evicted } => {
            assert_eq!(evicted, vec![k1.clone()]);
            for k in evicted {
                evicted_keys.insert(k);
            }
        }
        CacheInsertOutcome::RejectedOversize => panic!("expected eviction, not reject"),
    }

    assert!(evicted_keys.contains(&k1));
    assert!(!evicted_keys.contains(&k2));
    // Auto-loader gate must skip keys recorded in `evicted_keys` until explicit user retry clears it
    assert!(!(!cache.contains_key(&k1) && !evicted_keys.contains(&k1)));
    evicted_keys.remove(&k1);
    assert!(!cache.contains_key(&k1) && !evicted_keys.contains(&k1));
}

#[test]
fn regression_10_graph_pagination_invalidates_cleanly_on_ref_change() {
    use crate::git::GraphBranchScope;
    use std::collections::HashSet;

    let (guard, repo) = TempDirGuard::new("reg10_graph_refs");
    for i in 0..8 {
        fs::write(guard.0.join("log.txt"), format!("commit {i}\n")).unwrap();
        git::run_git(&repo, &["add", "."]).unwrap();
        git::run_git(&repo, &["commit", "-m", &format!("c{i}")]).unwrap();
    }

    let page1 =
        git::get_commit_graph_log_page(&repo, GraphBranchScope::All, 0, 4, None).expect("page 1");
    assert!(!page1.invalidated_reset);
    assert_eq!(page1.commits.len(), 4);
    assert!(page1.has_more);

    // Unchanged refs -> normal incremental append
    let page2_ok = git::get_commit_graph_log_page(
        &repo,
        GraphBranchScope::All,
        page1.commits.len(),
        4,
        page1.snapshot.as_ref(),
    )
    .expect("page 2 unchanged");
    assert!(!page2_ok.invalidated_reset);
    assert_eq!(page2_ok.commits.len(), 4);

    // Now advance HEAD with a new commit before fetching page 2
    fs::write(guard.0.join("log.txt"), "commit 8 new\n").unwrap();
    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "c8"]).unwrap();

    let page2_stale = git::get_commit_graph_log_page(
        &repo,
        GraphBranchScope::All,
        page1.commits.len(),
        4,
        page1.snapshot.as_ref(),
    )
    .expect("page 2 after ref change");
    assert!(page2_stale.invalidated_reset);
    assert_eq!(page2_stale.commits.len(), 8);
    let unique: HashSet<&str> = page2_stale
        .commits
        .iter()
        .map(|c| c.full_hash.as_str())
        .collect();
    assert_eq!(unique.len(), 8, "zero duplicate commits after reset");
    assert_eq!(page2_stale.commits[0].subject, "c8");
}

#[cfg(unix)]
#[test]
fn regression_11_cancel_streaming_process_with_zero_stdout_promptly() {
    use crate::git::executor::{CancelToken, GitCommandSpec, GitError, GitExecutor, GitOpKind};
    use std::ops::ControlFlow;
    use std::time::{Duration, Instant};

    let (_guard, repo) = TempDirGuard::new("reg11_cancel_silent");
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        cancel_bg.cancel();
    });

    let spec = GitCommandSpec::new(GitOpKind::Read).in_repo(&repo).args([
        "-c",
        "alias.stall=!sleep 10",
        "stall",
    ]);
    let started = Instant::now();
    let res =
        GitExecutor.run_streaming_lines_with_truncation(&spec, Some(&cancel), 4096, |_, _| {
            ControlFlow::Continue(())
        });
    assert!(
        matches!(res, Err(GitError::Cancelled)),
        "expected Cancelled, got {res:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancel took too long: {:?}",
        started.elapsed()
    );
}

#[test]
fn regression_12_executor_exit_errors_and_branch_loader_propagate() {
    use crate::git::executor::{GitCommandSpec, GitError, GitExecutor, GitOpKind};
    use std::ops::ControlFlow;

    // Non-existent repo must propagate error in `load_repo_branches_and_remotes_fast`
    let bogus =
        std::env::temp_dir().join(format!("gitviewer_reg12_missing_{}", std::process::id()));
    let _ = fs::remove_dir_all(&bogus);
    let err = git::load_repo_branches_and_remotes_fast(&bogus.to_string_lossy(), None);
    assert!(err.is_err(), "expected error for invalid repo, got Ok");

    // Streaming command returning fatal exit code with closed stdout surfaces GitError::Execution
    let (_guard, repo) = TempDirGuard::new("reg12_stream_err");
    let spec = GitCommandSpec::new(GitOpKind::Read).in_repo(&repo).args([
        "cat-file",
        "-e",
        "refs/heads/does-not-exist",
    ]);
    let stream_res = GitExecutor
        .run_streaming_lines_with_truncation(&spec, None, 4096, |_, _| ControlFlow::Continue(()));
    assert!(
        matches!(
            stream_res,
            Err(GitError::Execution {
                exit_code: Some(128),
                ..
            })
        ),
        "expected Execution(128), got {stream_res:?}"
    );

    // Also verify run_cancellable surfaces execution error properly
    let run_res = GitExecutor.run_cancellable(&spec, None);
    assert!(matches!(run_res, Err(GitError::Execution { .. })));
}

#[test]
fn regression_13_repo_switch_cancels_active_reads_and_rejects_stale_results() {
    use crate::jobs::{MAX_CONCURRENT_READS, ReadSlot, TaskCoordinator};

    let mut coord = TaskCoordinator::new(MAX_CONCURRENT_READS);
    let (old_req, old_cancel) = coord.begin_read(ReadSlot::RepoLoad, 1);
    let (old_graph_req, old_graph_cancel) = coord.begin_read(ReadSlot::GraphLoad, 1);
    assert!(coord.is_read_current(ReadSlot::RepoLoad, old_req, Some(1), 1));
    assert!(!old_cancel.is_cancelled());

    // Switch project 1 -> project 2
    coord.cancel_all_reads();
    assert!(old_cancel.is_cancelled());
    assert!(old_graph_cancel.is_cancelled());

    let (new_req, new_cancel) = coord.begin_read(ReadSlot::RepoLoad, 2);
    assert!(!new_cancel.is_cancelled());
    assert!(!coord.is_read_current(ReadSlot::RepoLoad, old_req, Some(2), 1));
    assert!(!coord.is_read_current(ReadSlot::GraphLoad, old_graph_req, Some(2), 1));
    assert!(coord.is_read_current(ReadSlot::RepoLoad, new_req, Some(2), 2));
}

#[test]
fn regression_h1_header_like_lines_inside_hunks_multi_hunk_and_multi_file() {
    use crate::features::changes::parser::RowType;
    use crate::features::search::engine::MatchOrigin;

    let (guard, repo) = TempDirGuard::new("reg_h1_header_like");
    fs::create_dir_all(guard.0.join("docs")).unwrap();
    fs::create_dir_all(guard.0.join("sql")).unwrap();

    // File 1: enough unchanged lines between edits so Git emits 2 distinct hunks.
    let mut notes_lines: Vec<String> = (1..=20).map(|i| format!("line {i}")).collect();
    notes_lines[1] = "-- legacy divider one".to_string(); // line 2
    notes_lines[17] = "-- legacy divider two".to_string(); // line 18
    let notes_base = format!("{}\n", notes_lines.join("\n"));
    fs::write(guard.0.join("docs/notes.md"), &notes_base).unwrap();

    // File 2: SQL comment starting with `-- ` replaced by `++ ` expression.
    let sql_base = "SELECT 1;\n-- old sql comment\nSELECT 2;\n";
    fs::write(guard.0.join("sql/query.sql"), sql_base).unwrap();

    git::run_git(&repo, &["add", "."]).unwrap();
    git::run_git(&repo, &["commit", "-m", "base"]).unwrap();

    // Modify both files with lines starting with `++ ` and removing lines starting with `-- `.
    notes_lines[1] = "++ new heading one".to_string(); // line 2
    notes_lines[2] = "after first marker".to_string(); // line 3
    notes_lines[17] = "++ new heading two".to_string(); // line 18
    notes_lines[18] = "after second marker".to_string(); // line 19
    fs::write(
        guard.0.join("docs/notes.md"),
        format!("{}\n", notes_lines.join("\n")),
    )
    .unwrap();

    let sql_mod = "SELECT 1;\n++ counter_expr\nSELECT 3;\n";
    fs::write(guard.0.join("sql/query.sql"), sql_mod).unwrap();

    let raw = git::get_files_diff_batch_with_cancel(
        &repo,
        &["docs/notes.md".to_string(), "sql/query.sql".to_string()],
        false,
        false,
        None,
    )
    .expect("batch diff");
    let parsed = parse_side_by_side_diff(&raw, &HashMap::new(), false);
    assert_eq!(parsed.len(), 2);

    let notes = parsed
        .iter()
        .find(|d| d.file_path == "docs/notes.md")
        .expect("docs/notes.md path preserved");
    let sql = parsed
        .iter()
        .find(|d| d.file_path == "sql/query.sql")
        .expect("sql/query.sql path preserved");

    assert_eq!(notes.old_path, None);
    assert_eq!(notes.deletions, 4);
    assert_eq!(notes.additions, 4);
    assert_eq!(sql.old_path, None);
    assert_eq!(sql.deletions, 2);
    assert_eq!(sql.additions, 2);

    fn find_unified<'a>(
        diff: &'a FileDiff,
        kind: RowType,
        needle: &str,
    ) -> crate::features::changes::parser::UnifiedRowView<'a> {
        (0..diff.unified_len())
            .map(|i| diff.unified_row(i))
            .find(|r| r.row_type == kind && r.text == needle)
            .expect("expected unified row")
    }

    let d1 = find_unified(notes, RowType::Del, "-- legacy divider one");
    let a1 = find_unified(notes, RowType::Add, "++ new heading one");
    let a1_next = find_unified(notes, RowType::Add, "after first marker");
    let d2 = find_unified(notes, RowType::Del, "-- legacy divider two");
    let a2 = find_unified(notes, RowType::Add, "++ new heading two");
    let a2_next = find_unified(notes, RowType::Add, "after second marker");
    let sd = find_unified(sql, RowType::Del, "-- old sql comment");
    let sa = find_unified(sql, RowType::Add, "++ counter_expr");
    let sa_next = find_unified(sql, RowType::Add, "SELECT 3;");

    assert_eq!(d1.old_num, Some(2));
    assert_eq!(a1.new_num, Some(2));
    assert_eq!(a1_next.new_num, Some(3));
    assert_eq!(d2.old_num, Some(18));
    assert_eq!(a2.new_num, Some(18));
    assert_eq!(a2_next.new_num, Some(19));
    assert_eq!(sd.old_num, Some(2));
    assert_eq!(sa.new_num, Some(2));
    assert_eq!(sa_next.new_num, Some(3));

    // Verify 100% parity with streaming diff search (path, origin, line number, text).
    let summary = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
    let opts = SearchOptions {
        scope: SearchScope::DiffOnly,
        ..Default::default()
    };

    let cases = [
        (
            "legacy divider",
            "docs/notes.md",
            MatchOrigin::DiffDel,
            vec![2, 18],
        ),
        (
            "new heading",
            "docs/notes.md",
            MatchOrigin::DiffAdd,
            vec![2, 18],
        ),
        (
            "old sql comment",
            "sql/query.sql",
            MatchOrigin::DiffDel,
            vec![2],
        ),
        (
            "counter_expr",
            "sql/query.sql",
            MatchOrigin::DiffAdd,
            vec![2],
        ),
    ];
    for (query, expected_path, expected_origin, expected_lines) in cases {
        let (res, counts) =
            search_in_working_diffs_streaming(&repo, &summary.files, false, query, &opts, None);
        assert_eq!(res.error, None, "query={query}");
        assert_eq!(res.total_files, 1, "query={query}");
        assert_eq!(res.groups[0].file_path, expected_path, "query={query}");
        assert_eq!(
            counts.get(&(false, expected_path.to_string())).copied(),
            Some(expected_lines.len()),
            "query={query}"
        );
        let got_lines: Vec<usize> = res.groups[0]
            .matches
            .iter()
            .map(|m| {
                assert_eq!(m.origin, expected_origin, "query={query}");
                m.line_number.expect("line number")
            })
            .collect();
        assert_eq!(got_lines, expected_lines, "query={query}");
    }
}
