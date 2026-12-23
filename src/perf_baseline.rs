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
