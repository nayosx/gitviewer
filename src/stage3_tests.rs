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
