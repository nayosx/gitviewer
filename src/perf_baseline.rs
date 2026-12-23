use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::features::changes::actions::build_working_file_diffs;
use crate::features::search::engine::{self as search, SearchOptions, SearchScope};
use crate::git;

fn create_temp_perf_repo() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let dir = std::env::temp_dir().join(format!(
        "git_diff_ui_perf_baseline_{}_{nonce}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp perf repo");
    let repo = dir.to_string_lossy().into_owned();

    git::run_git(&repo, &["init"]).expect("git init");
    git::run_git(&repo, &["config", "user.name", "Perf Bot"]).expect("user.name");
    git::run_git(&repo, &["config", "user.email", "perf@example.com"]).expect("user.email");

    // 120 files across nested dirs
    for i in 0..120 {
        let sub = dir.join(format!("pkg_{}/sub_{}", i % 6, i % 4));
        fs::create_dir_all(&sub).expect("mkdir");
        let body = format!(
            "// module {i}\npub fn handler_{i}(input: &str) -> String {{\n    let token = \"target_symbol_{}\";\n    format!(\"{{token}}:{{input}}\")\n}}\n",
            i % 5
        );
        fs::write(sub.join(format!("mod_{i}.rs")), body).expect("write mod");
    }

    // 400 KB large file
    let large_line = "let sample_value = \"benchmark_payload_line_0123456789\";\n";
    let large_body = large_line.repeat(400_000 / large_line.len());
    fs::write(dir.join("large_generated.rs"), large_body).expect("write large");

    git::run_git(&repo, &["add", "."]).expect("git add");
    git::run_git(&repo, &["commit", "-m", "initial fixture"]).expect("commit 0");

    // 39 more commits
    for c in 1..40 {
        let i = c % 120;
        let path = dir
            .join(format!("pkg_{}/sub_{}", i % 6, i % 4))
            .join(format!("mod_{i}.rs"));
        let mut content = fs::read_to_string(&path).expect("read");
        content.push_str(&format!("// commit revision {c}\n"));
        fs::write(&path, content).expect("write");
        git::run_git(&repo, &["add", "."]).expect("add");
        git::run_git(&repo, &["commit", "-m", &format!("commit {c}")]).expect("commit");
    }

    // 25 unstaged modified files
    for i in 0..25 {
        let path = dir
            .join(format!("pkg_{}/sub_{}", i % 6, i % 4))
            .join(format!("mod_{i}.rs"));
        let mut content = fs::read_to_string(&path).expect("read");
        content.push_str(&format!(
            "pub fn extra_{i}() {{ let x = \"target_symbol_0\"; let _ = x; }}\n"
        ));
        fs::write(&path, content).expect("write");
    }

    // 10 staged modified files
    for i in 25..35 {
        let rel = format!("pkg_{}/sub_{}/mod_{i}.rs", i % 6, i % 4);
        let path = dir.join(&rel);
        let mut content = fs::read_to_string(&path).expect("read");
        content.push_str(&format!(
            "pub fn staged_{i}() {{ let y = \"target_symbol_1\"; let _ = y; }}\n"
        ));
        fs::write(&path, content).expect("write");
        git::stage_file(&repo, &rel).expect("stage");
    }

    // 10 untracked files
    let untracked_dir = dir.join("untracked");
    fs::create_dir_all(&untracked_dir).expect("mkdir untracked");
    for i in 0..10 {
        fs::write(
            untracked_dir.join(format!("new_{i}.rs")),
            format!("pub fn untracked_{i}() {{ /* target_symbol_0 */ }}\n"),
        )
        .expect("write untracked");
    }

    dir
}

fn median_ms(samples: &mut [Duration]) -> f64 {
    samples.sort();
    samples[samples.len() / 2].as_secs_f64() * 1000.0
}

#[test]
#[ignore]
fn perf_baseline_suite() {
    let dir = create_temp_perf_repo();
    let repo = dir.to_string_lossy().into_owned();
    let runs = 5usize;

    let mut full_load_samples = Vec::with_capacity(runs);
    let mut fast_switch_samples = Vec::with_capacity(runs);
    let mut diff_load_samples = Vec::with_capacity(runs);
    let mut diff_search_samples = Vec::with_capacity(runs);
    let mut repo_search_samples = Vec::with_capacity(runs);

    let search_opts_diff = SearchOptions {
        scope: SearchScope::DiffOnly,
        ..Default::default()
    };
    let search_opts_repo = SearchOptions {
        scope: SearchScope::WholeRepo,
        ..Default::default()
    };

    for _ in 0..runs {
        let t0 = Instant::now();
        let _branch = git::get_current_branch(&repo);
        let _branches = git::list_local_branches(&repo);
        let _sync = git::get_branch_sync_status(&repo);
        let wd = git::get_working_diff(&repo, false).expect("working diff");
        let _merge = git::get_repo_merge_state(&repo, &wd.files);
        let file_diffs = build_working_file_diffs(&wd);
        full_load_samples.push(t0.elapsed());

        let tf = Instant::now();
        let (_b_res, _d_res) = std::thread::scope(|scope| {
            let h = scope.spawn(|| git::load_repo_branch_summary(&repo, None));
            let wd_f = git::get_working_diff_with_cancel(&repo, false, None).expect("fast diff");
            let _merge_f = git::get_repo_merge_state(&repo, &wd_f.files);
            let _diffs_f = build_working_file_diffs(&wd_f);
            (h.join().expect("branch thread"), wd_f)
        });
        fast_switch_samples.push(tf.elapsed());

        let t1 = Instant::now();
        let wd2 = git::get_working_diff(&repo, false).expect("working diff 2");
        let _parsed = build_working_file_diffs(&wd2);
        diff_load_samples.push(t1.elapsed());

        let t2 = Instant::now();
        let (diff_res, _) =
            search::search_in_diffs(&file_diffs, "target_symbol_0", &search_opts_diff);
        diff_search_samples.push(t2.elapsed());
        assert!(diff_res.total_matches > 0);

        let mut diff_files: HashMap<String, bool> = HashMap::new();
        for f in &file_diffs {
            diff_files.entry(f.file_path.clone()).or_insert(f.is_staged);
        }
        let t3 = Instant::now();
        let repo_res =
            search::search_in_repo(&repo, "target_symbol_0", &search_opts_repo, &diff_files);
        repo_search_samples.push(t3.elapsed());
        assert!(repo_res.error.is_none());
        assert!(repo_res.total_matches > 0);
    }

    let _ = fs::remove_dir_all(&dir);

    println!(
        "PERF_BASELINE full_repo_load_median_ms={:.2}",
        median_ms(&mut full_load_samples)
    );
    println!(
        "PERF_BASELINE fast_repo_switch_median_ms={:.2}",
        median_ms(&mut fast_switch_samples)
    );
    println!(
        "PERF_BASELINE working_diff_parse_median_ms={:.2}",
        median_ms(&mut diff_load_samples)
    );
    println!(
        "PERF_BASELINE search_in_diffs_median_ms={:.2}",
        median_ms(&mut diff_search_samples)
    );
    println!(
        "PERF_BASELINE search_in_repo_median_ms={:.2}",
        median_ms(&mut repo_search_samples)
    );
}

struct TempRepoGuard {
    dir: PathBuf,
}

impl TempRepoGuard {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let dir = std::env::temp_dir().join(format!(
            "gitviewer_s3_bench_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp bench repo");
        Self { dir }
    }

    fn path_str(&self) -> String {
        self.dir.to_string_lossy().into_owned()
    }
}

impl Drop for TempRepoGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn current_rss_kb() -> Option<u64> {
    #[cfg(unix)]
    {
        let pid = std::process::id().to_string();
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn estimate_file_diff_bytes(diffs: &[crate::features::changes::parser::FileDiff]) -> usize {
    diffs.iter().map(|d| d.estimated_heap_bytes()).sum()
}

struct BenchScenario {
    label: &'static str,
    files: usize,
    commits: usize,
    unstaged: usize,
    staged: usize,
    untracked: usize,
    branches: bool,
    extreme: bool,
}

fn build_fixture_fast_import(scenario: &BenchScenario) -> TempRepoGuard {
    let BenchScenario {
        label,
        files: num_files,
        commits: num_commits,
        unstaged: num_unstaged,
        staged: num_staged,
        untracked: num_untracked,
        branches: with_branches,
        extreme: with_extreme,
    } = *scenario;
    use std::io::{BufWriter, Write};
    use std::process::{Command, Stdio};

    let guard = TempRepoGuard::new(label);
    let repo = guard.path_str();
    git::run_git(&repo, &["init", "-b", "main"]).expect("git init");
    git::run_git(&repo, &["config", "user.name", "Bench Bot"]).expect("user.name");
    git::run_git(&repo, &["config", "user.email", "bench@example.com"]).expect("user.email");
    git::run_git(&repo, &["config", "core.autocrlf", "false"]).expect("autocrlf");

    let mut child = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git fast-import");

    {
        let stdin = child.stdin.take().expect("fast-import stdin");
        let mut w = BufWriter::with_capacity(256 * 1024, stdin);
        let ts_base = 1_700_000_000u64;

        // Initial commit with all files
        writeln!(w, "commit refs/heads/main").unwrap();
        writeln!(w, "mark :1").unwrap();
        writeln!(w, "committer Bench Bot <bench@example.com> {ts_base} +0000").unwrap();
        writeln!(w, "data 14\ninitial commit").unwrap();
        for i in 0..num_files {
            let dir = format!("pkg_{:02}/sub_{:02}", i % 20, i % 10);
            let content = format!(
                "// file {i}\npub fn handler_{i}(input: &str) -> String {{\n    let token = \"target_symbol_{}\";\n    let value = {};\n    format!(\"{{token}}:{{value}}:{{input}}\")\n}}\n",
                i % 7,
                i
            );
            writeln!(w, "M 100644 inline {dir}/mod_{i}.rs").unwrap();
            writeln!(w, "data {}\n{content}", content.len()).unwrap();
        }
        if with_extreme {
            let big: String = (0..10_000)
                .map(|i| format!("pub fn line_{i}() -> usize {{ {i} }} // target_symbol_0\n"))
                .collect();
            writeln!(w, "M 100644 inline extreme/huge_10k.rs").unwrap();
            writeln!(w, "data {}\n{big}", big.len()).unwrap();

            let mini_chunk = "function f(a,b){return a+b+target_symbol_0;}";
            let mini = mini_chunk.repeat(200_000 / mini_chunk.len());
            writeln!(w, "M 100644 inline extreme/bundle.min.js").unwrap();
            writeln!(w, "data {}\n{mini}", mini.len()).unwrap();

            let bin: Vec<u8> = (0..4096).map(|i| (i % 256) as u8).collect();
            writeln!(w, "M 100644 inline extreme/blob.bin").unwrap();
            writeln!(w, "data {}", bin.len()).unwrap();
            w.write_all(&bin).unwrap();
            writeln!(w).unwrap();
        }
        writeln!(w).unwrap();

        // Subsequent commits modifying one small file per commit
        let mut last_mark = 1usize;
        for c in 2..=num_commits {
            let i = c % num_files;
            let dir = format!("pkg_{:02}/sub_{:02}", i % 20, i % 10);
            let content = format!(
                "// file {i} rev {c}\npub fn handler_{i}(input: &str) -> String {{\n    let token = \"target_symbol_{}\";\n    let value = {};\n    format!(\"{{token}}:{{value}}:{{input}}\")\n}}\n",
                i % 7,
                c
            );
            let ts = ts_base + c as u64;
            let msg = format!("commit {c}");
            writeln!(w, "commit refs/heads/main").unwrap();
            writeln!(w, "mark :{c}").unwrap();
            writeln!(w, "committer Bench Bot <bench@example.com> {ts} +0000").unwrap();
            writeln!(w, "data {}\n{msg}", msg.len()).unwrap();
            writeln!(w, "from :{last_mark}").unwrap();
            writeln!(w, "M 100644 inline {dir}/mod_{i}.rs").unwrap();
            writeln!(w, "data {}\n{content}", content.len()).unwrap();
            writeln!(w).unwrap();
            last_mark = c;
        }

        if with_branches && num_commits >= 40 {
            let mut next_mark = num_commits + 1;
            let mut main_tip = last_mark;
            for b in 0..20 {
                let fork_mark = (num_commits / 2) + b;
                let branch_mark = next_mark;
                next_mark += 1;
                let path = format!("branches/feat_{b}.rs");
                let body = format!("pub fn feat_{b}() {{ /* branch {b} */ }}\n");
                let msg = format!("feat branch {b}");
                writeln!(w, "commit refs/heads/feat-{b}").unwrap();
                writeln!(w, "mark :{branch_mark}").unwrap();
                writeln!(
                    w,
                    "committer Bench Bot <bench@example.com> {} +0000",
                    ts_base + next_mark as u64
                )
                .unwrap();
                writeln!(w, "data {}\n{msg}", msg.len()).unwrap();
                writeln!(w, "from :{fork_mark}").unwrap();
                writeln!(w, "M 100644 inline {path}").unwrap();
                writeln!(w, "data {}\n{body}", body.len()).unwrap();
                writeln!(w).unwrap();

                let merge_mark = next_mark;
                next_mark += 1;
                let mmsg = format!("Merge feat-{b} into main");
                writeln!(w, "commit refs/heads/main").unwrap();
                writeln!(w, "mark :{merge_mark}").unwrap();
                writeln!(
                    w,
                    "committer Bench Bot <bench@example.com> {} +0000",
                    ts_base + next_mark as u64
                )
                .unwrap();
                writeln!(w, "data {}\n{mmsg}", mmsg.len()).unwrap();
                writeln!(w, "from :{main_tip}").unwrap();
                writeln!(w, "merge :{branch_mark}").unwrap();
                writeln!(w).unwrap();
                main_tip = merge_mark;
            }
        }

        w.flush().unwrap();
    }

    let out = child.wait_with_output().expect("wait fast-import");
    assert!(
        out.status.success(),
        "fast-import failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    git::run_git(&repo, &["checkout", "-f", "HEAD"]).expect("checkout HEAD");

    // Apply unstaged edits
    for i in 0..num_unstaged.min(num_files) {
        let dir = format!("pkg_{:02}/sub_{:02}", i % 20, i % 10);
        let p = guard.dir.join(&dir).join(format!("mod_{i}.rs"));
        let mut s = fs::read_to_string(&p).expect("read mod");
        s.push_str(&format!(
            "pub fn unstaged_{i}() {{ let x = \"target_symbol_0\"; let _ = x; }}\n"
        ));
        fs::write(&p, s).expect("write unstaged");
    }

    // Apply staged edits
    let mut staged_paths = Vec::new();
    let stage_start = num_unstaged.min(num_files);
    for i in stage_start..(stage_start + num_staged).min(num_files) {
        let rel = format!("pkg_{:02}/sub_{:02}/mod_{i}.rs", i % 20, i % 10);
        let p = guard.dir.join(&rel);
        let mut s = fs::read_to_string(&p).expect("read mod");
        s.push_str(&format!(
            "pub fn staged_{i}() {{ let y = \"target_symbol_1\"; let _ = y; }}\n"
        ));
        fs::write(&p, s).expect("write staged");
        staged_paths.push(rel);
    }
    for chunk in staged_paths.chunks(64) {
        let chunk_vec: Vec<String> = chunk.to_vec();
        git::stage_files(&repo, &chunk_vec).expect("stage batch");
    }

    // Untracked files
    if num_untracked > 0 {
        let ud = guard.dir.join("untracked");
        fs::create_dir_all(&ud).expect("mkdir untracked");
        for i in 0..num_untracked {
            fs::write(
                ud.join(format!("new_{i}.rs")),
                format!("pub fn untracked_{i}() {{ /* target_symbol_0 */ }}\n"),
            )
            .expect("write untracked");
        }
    }

    if with_extreme {
        let huge = guard.dir.join("extreme/huge_10k.rs");
        let mut s = fs::read_to_string(&huge).expect("read huge");
        s = s.replace("target_symbol_0", "target_symbol_modified");
        fs::write(&huge, s).expect("write huge");

        let mini = guard.dir.join("extreme/bundle.min.js");
        let mut ms = fs::read_to_string(&mini).expect("read mini");
        ms.push_str("function end(){return 42;}");
        fs::write(&mini, ms).expect("write mini");

        let bin = guard.dir.join("extreme/blob.bin");
        let mut bs = fs::read(&bin).expect("read bin");
        bs[0] ^= 0xFF;
        bs[128] ^= 0xAA;
        fs::write(&bin, bs).expect("write bin");
    }

    guard
}

#[test]
#[ignore]
fn stage3_benchmark_suite() {
    use crate::features::graph::layout::compute_graph_layout;
    use crate::git::GraphBranchScope;
    use crate::git::executor::{reset_git_metrics, snapshot_git_metrics};
    use crate::persistence::{Database, themes_dir};
    use crate::syntax::{SyntaxLang, tokenize_line};
    use crate::theme;

    println!("BENCH_S3 rss_start_kb={}", current_rss_kb().unwrap_or(0));

    // Startup micro-benchmarks
    let t = Instant::now();
    let db_res = Database::open();
    let db_open_ms = t.elapsed().as_secs_f64() * 1000.0;
    let settings_ms = if let Ok(ref db) = db_res {
        let t2 = Instant::now();
        let _ = db.load_settings();
        let d = t2.elapsed().as_secs_f64() * 1000.0;
        let t3 = Instant::now();
        let _ = db.list_git_shortcuts();
        let s = t3.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH_S3 startup_list_shortcuts_ms={s:.2}");
        d
    } else {
        0.0
    };
    let t = Instant::now();
    let _ = git::check_git_installed();
    let git_check_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let themes = theme::load_all_themes(&themes_dir());
    let themes_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH_S3 startup_db_open_ms={db_open_ms:.2} startup_settings_ms={settings_ms:.2} startup_git_check_ms={git_check_ms:.2} startup_themes_ms={themes_ms:.2} themes_count={}",
        themes.len()
    );

    // Syntax tokenization benchmarks
    let rust_sample = "pub fn process_items(items: &[String], count: usize) -> Result<Vec<usize>, Error> { // note\n";
    let t = Instant::now();
    let mut tok_count = 0usize;
    for _ in 0..10_000 {
        tok_count += tokenize_line(rust_sample, SyntaxLang::Rust).len();
    }
    let rust_tok_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mini_chunk = "function f(a,b){return a+b+target_symbol_0;}";
    let mini_line = mini_chunk.repeat(200_000 / mini_chunk.len());
    let t = Instant::now();
    let mini_toks = tokenize_line(&mini_line, SyntaxLang::JavaScript).len();
    let mini_tok_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH_S3 syntax_10k_rust_lines_ms={rust_tok_ms:.2} tokens={tok_count} syntax_200kb_mini_ms={mini_tok_ms:.2} mini_tokens={mini_toks}"
    );

    let scenarios = [
        BenchScenario {
            label: "small",
            files: 100,
            commits: 1_000,
            unstaged: 7,
            staged: 3,
            untracked: 2,
            branches: false,
            extreme: false,
        },
        BenchScenario {
            label: "medium",
            files: 5_000,
            commits: 10_000,
            unstaged: 200,
            staged: 70,
            untracked: 30,
            branches: true,
            extreme: false,
        },
        BenchScenario {
            label: "large",
            files: 25_000,
            commits: 50_000,
            unstaged: 800,
            staged: 300,
            untracked: 100,
            branches: false,
            extreme: false,
        },
        BenchScenario {
            label: "extreme",
            files: 200,
            commits: 500,
            unstaged: 10,
            staged: 5,
            untracked: 200,
            branches: true,
            extreme: true,
        },
    ];

    for scenario in &scenarios {
        let BenchScenario {
            label,
            files,
            commits,
            unstaged,
            staged,
            untracked,
            ..
        } = *scenario;
        let tg = Instant::now();
        let guard = build_fixture_fast_import(scenario);
        let gen_ms = tg.elapsed().as_secs_f64() * 1000.0;
        let repo = guard.path_str();
        println!(
            "BENCH_S3 fixture={label} files={files} commits={commits} unstaged={unstaged} staged={staged} untracked={untracked} gen_ms={gen_ms:.0}"
        );

        reset_git_metrics();
        let t_open = Instant::now();
        let (_b_res, wd_res) = std::thread::scope(|scope| {
            let bh = scope.spawn(|| git::load_repo_branch_summary(&repo, None));
            let wd = git::get_working_diff_with_cancel(&repo, false, None).expect("working diff");
            let b = bh.join().expect("branch");
            (b, wd)
        });
        let git_fetch_ms = t_open.elapsed().as_secs_f64() * 1000.0;
        let _merge = git::get_repo_merge_state(&repo, &wd_res.files);
        let t_parse = Instant::now();
        let file_diffs = build_working_file_diffs(&wd_res);
        let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
        let open_total_ms = t_open.elapsed().as_secs_f64() * 1000.0;
        let metrics = snapshot_git_metrics();
        let heap_bytes = estimate_file_diff_bytes(&file_diffs);

        // DiffOnly search
        let diff_opts = SearchOptions {
            scope: SearchScope::DiffOnly,
            ..Default::default()
        };
        let t_sd = Instant::now();
        let (sd_res, _) = search::search_in_diffs(&file_diffs, "target_symbol_0", &diff_opts);
        let sd_ms = t_sd.elapsed().as_secs_f64() * 1000.0;

        // WholeRepo search
        let mut diff_files: HashMap<String, bool> = HashMap::new();
        for f in &file_diffs {
            diff_files.entry(f.file_path.clone()).or_insert(f.is_staged);
        }
        let repo_opts = SearchOptions {
            scope: SearchScope::WholeRepo,
            ..Default::default()
        };
        let t_sr = Instant::now();
        let sr_res = search::search_in_repo(&repo, "target_symbol_0", &repo_opts, &diff_files);
        let sr_ms = t_sr.elapsed().as_secs_f64() * 1000.0;

        // Graph load + layout
        reset_git_metrics();
        let t_gl = Instant::now();
        let (g_commits, _) =
            git::get_commit_graph_log(&repo, GraphBranchScope::All, 120).expect("graph log");
        let gl_ms = t_gl.elapsed().as_secs_f64() * 1000.0;
        let t_ly = Instant::now();
        let _layout = compute_graph_layout(&g_commits);
        let ly_ms = t_ly.elapsed().as_secs_f64() * 1000.0;
        let gm = snapshot_git_metrics();

        let rss_kb = current_rss_kb().unwrap_or(0);
        println!(
            "BENCH_S3 scenario={label} open_total_ms={open_total_ms:.2} git_fetch_ms={git_fetch_ms:.2} parse_ms={parse_ms:.2} diffs_count={} diff_heap_kb={} git_spawns={} git_max_conc={} search_diff_ms={sd_ms:.2} sd_hits={} search_repo_ms={sr_ms:.2} sr_hits={} graph_load_ms={gl_ms:.2} graph_layout_ms={ly_ms:.2} graph_spawns={} rss_kb={rss_kb}",
            file_diffs.len(),
            heap_bytes / 1024,
            metrics.spawns,
            metrics.max_concurrent,
            sd_res.total_matches,
            sr_res.total_matches,
            gm.spawns,
        );

        // Single-file diff latency (for lazy loading baseline comparison)
        if let Some(first_diff) = file_diffs.iter().find(|d| d.status == "M") {
            let t_one = Instant::now();
            let _one = git::status_diff::get_file_diff(
                &repo,
                &first_diff.file_path,
                first_diff.is_staged,
                false,
            );
            println!(
                "BENCH_S3 scenario={label} single_file_diff_ms={:.2}",
                t_one.elapsed().as_secs_f64() * 1000.0
            );
        }

        // Lazy repo open (porcelain=v2 + numstat, NO full diff / NO untracked reads)
        reset_git_metrics();
        let t_lazy = Instant::now();
        let (lb_res, ls_res) = std::thread::scope(|scope| {
            let bh = scope.spawn(|| git::load_repo_branches_and_remotes_fast(&repo, None));
            let s = git::get_working_summary_with_cancel(&repo, false, None).expect("summary");
            let b = bh.join().expect("branches");
            (b, s)
        });
        let _ = lb_res;
        let lazy_metas = crate::features::changes::parser::build_meta_from_working_summary(&ls_res);
        let lazy_open_ms = t_lazy.elapsed().as_secs_f64() * 1000.0;
        let lazy_metrics = snapshot_git_metrics();
        let batch_8_paths: Vec<String> = lazy_metas
            .iter()
            .filter(|m| !m.is_staged && !m.is_untracked && !m.is_binary)
            .take(8)
            .map(|m| m.file_path.clone())
            .collect();
        let t_b8 = Instant::now();
        let _ = git::get_files_diff_batch_with_cancel(&repo, &batch_8_paths, false, false, None);
        let batch_8_ms = t_b8.elapsed().as_secs_f64() * 1000.0;

        // Streaming DiffOnly search parity & latency
        let t_stream = Instant::now();
        let (st_res, _) = search::search_in_working_diffs_streaming(
            &repo,
            &ls_res.files,
            false,
            "target_symbol_0",
            &diff_opts,
            None,
        );
        let stream_diff_ms = t_stream.elapsed().as_secs_f64() * 1000.0;

        // Branch catalog spawn count
        reset_git_metrics();
        let t_cat = Instant::now();
        let _ = git::list_branch_catalog(&repo);
        let cat_ms = t_cat.elapsed().as_secs_f64() * 1000.0;
        let cat_m = snapshot_git_metrics();

        // Incremental graph pagination
        reset_git_metrics();
        let t_gp = Instant::now();
        let page1 = git::get_commit_graph_log_page(&repo, GraphBranchScope::All, 0, 120, None)
            .expect("graph page 1");
        let (mut inc_layout, mut cursor) =
            crate::features::graph::layout::compute_graph_layout_with_cursor(&page1.commits);
        let p1_spawns = snapshot_git_metrics().spawns;
        reset_git_metrics();
        let page2 = git::get_commit_graph_log_page(
            &repo,
            GraphBranchScope::All,
            page1.commits.len(),
            120,
            page1.snapshot.as_ref(),
        )
        .expect("graph page 2");
        crate::features::graph::layout::extend_graph_layout(
            &mut inc_layout,
            &mut cursor,
            &page2.commits,
        );
        let inc_spawns = snapshot_git_metrics().spawns;
        let gp_ms = t_gp.elapsed().as_secs_f64() * 1000.0;

        println!(
            "BENCH_S3 scenario={label} lazy_open_ms={lazy_open_ms:.2} lazy_spawns={} lazy_max_conc={} first_batch8_ms={batch_8_ms:.2} stream_diff_search_ms={stream_diff_ms:.2} stream_hits={} catalog_ms={cat_ms:.2} catalog_spawns={} graph_p1_spawns={p1_spawns} graph_p2_inc_spawns={inc_spawns} graph_2page_ms={gp_ms:.2}",
            lazy_metrics.spawns, lazy_metrics.max_concurrent, st_res.total_matches, cat_m.spawns,
        );

        // Cache budget comparison on medium/large
        if label == "medium" || label == "large" {
            for mb in [8usize, 16, 32, 64] {
                let budget = mb * 1024 * 1024;
                let mut cache = crate::cache::ByteLruCache::new(budget);
                for d in &file_diffs {
                    cache.insert(
                        (d.is_staged, d.file_path.clone()),
                        d.clone(),
                        d.estimated_heap_bytes(),
                    );
                }
                for d in &file_diffs {
                    let _ = cache.get(&(d.is_staged, d.file_path.clone()));
                }
                let st = cache.stats();
                println!(
                    "BENCH_S3 scenario={label} cache_mb={mb} used_kb={} entries={} hits={} misses={} evictions={}",
                    st.used_bytes / 1024,
                    st.entries,
                    st.hits,
                    st.misses,
                    st.evictions
                );
            }
        }

        // Reload loop RSS trend on medium
        if label == "medium" {
            let rss_before = current_rss_kb().unwrap_or(0);
            for _ in 0..10 {
                let wd_r =
                    git::get_working_diff_with_cancel(&repo, false, None).expect("reload diff");
                let parsed_r = build_working_file_diffs(&wd_r);
                drop(parsed_r);
            }
            let rss_after = current_rss_kb().unwrap_or(0);
            println!(
                "BENCH_S3 scenario=medium reload_10x_rss_before_kb={rss_before} reload_10x_rss_after_kb={rss_after}"
            );
        }
    }
}
