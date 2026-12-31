//! `degree analyze --jobs`: several files at once, each in a process of its own.

use super::analyze::{metrics_dir_or_default, AnalyzeOptions};
use nu_analytics::core::report::graduates_section::GraduatesAnswer;
use nu_analytics::core::untrusted::write_result;
use std::path::{Path, PathBuf};
use std::process;

/// Environment marker set on spawned worker processes so they run a single
/// file in-process instead of recursively spawning their own pool.
pub(super) const WORKER_ENV: &str = "NU_ANALYZE_WORKER";

/// Poll interval for reaping finished worker processes.
const WORKER_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Analyze a multi-file batch as a rolling pool of up to `options.jobs` worker
/// processes (each re-invokes this binary on one file). Worker output is
/// suppressed; a progress line and final summary are printed, and any failures
/// (path + exit status) are written to `<metrics-dir>/failures.log`.
///
/// Isolation here is reactive: a worker that exhausts memory is killed by the
/// OS and recorded as a failure. Unlike `scripts/analyze-batch.sh`, the pool
/// imposes no per-process memory cap or timeout — use that script when a hard
/// `ulimit -v` / `timeout` guard is required.
pub(super) fn run_analyze_parallel(inputs: &[&Path], options: &AnalyzeOptions) {
    use std::io::Write;

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: cannot locate the nuanalytics executable: {e}");
            process::exit(1);
        }
    };
    let metrics_dir = metrics_dir_or_default(options);

    // Start index.csv again, so that it does not keep the rows of an earlier batch.
    if !options.no_csv && !options.no_metrics {
        if let Err(e) =
            nu_analytics::core::report::plan_export::write_index_csv_header(&metrics_dir)
        {
            eprintln!("Warning: could not initialize index.csv: {e}");
        }
    }

    let jobs = options.jobs.max(1);
    let child_flags = analyze_child_flags(options);
    let total = inputs.len();
    println!("Analyzing {total} programs with {jobs} worker process(es)…");

    let mut next = 0usize;
    let mut running: Vec<(PathBuf, std::process::Child)> = Vec::new();
    let mut done = 0usize;
    let mut failed: Vec<(PathBuf, String)> = Vec::new();

    loop {
        while running.len() < jobs && next < total {
            let f = inputs[next];
            next += 1;
            match spawn_analyze_worker(&exe, f, &child_flags, options.graduates.get(f)) {
                Ok(child) => running.push((f.to_path_buf(), child)),
                Err(e) => {
                    failed.push((f.to_path_buf(), format!("spawn error: {e}")));
                    done += 1;
                }
            }
        }
        if running.is_empty() {
            break;
        }

        let reaped = reap_finished(&mut running, &mut failed);
        if reaped > 0 {
            done += reaped;
            print!("\r  {done}/{total} done ({} failed)   ", failed.len());
            let _ = std::io::stdout().flush();
        } else {
            std::thread::sleep(WORKER_POLL);
        }
    }
    println!();

    report_pool_outcome(total, &failed, &metrics_dir);
}

/// Reap every worker that has finished, removing it from `running` and
/// recording non-success exits in `failed` (path + status string). Returns the
/// number reaped this pass (0 ⇒ nothing finished yet).
fn reap_finished(
    running: &mut Vec<(PathBuf, std::process::Child)>,
    failed: &mut Vec<(PathBuf, String)>,
) -> usize {
    let mut reaped = 0;
    let mut i = 0;
    while i < running.len() {
        match running[i].1.try_wait() {
            Ok(Some(status)) => {
                let (f, _) = running.remove(i);
                if !status.success() {
                    // ExitStatus Display includes the signal on Unix, so an
                    // OOM-killed worker reads e.g. "signal: 9 (SIGKILL)".
                    failed.push((f, status.to_string()));
                }
                reaped += 1;
            }
            Ok(None) => i += 1,
            Err(e) => {
                let (f, _) = running.remove(i);
                failed.push((f, format!("wait error: {e}")));
                reaped += 1;
            }
        }
    }
    reaped
}

/// Spawn one isolated worker process to analyze `file` (output suppressed).
///
/// It gets the degree's `graduates` on its standard input, looked up before. A worker of its own
/// connection would refresh the one sign-in that all of them share, and end it for the others.
fn spawn_analyze_worker(
    exe: &Path,
    file: &Path,
    flags: &[String],
    graduates: Option<&GraduatesAnswer>,
) -> std::io::Result<std::process::Child> {
    use std::io::Write as _;
    use std::process::Stdio;

    let mut command = std::process::Command::new(exe);
    command
        .arg("degree")
        .arg("analyze")
        .arg(file)
        .args(flags)
        .env(WORKER_ENV, "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Some(graduates) = graduates else {
        return command.spawn();
    };
    let mut worker = command
        .arg("--include-demographics")
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = worker.stdin.take() {
        // One that ended before it read this is found by its exit code.
        let _ = input.write_all(serde_json::to_string(graduates)?.as_bytes());
    }
    Ok(worker)
}

/// Print the batch summary; on any failure, write `failures.log` (one
/// `path<TAB>status` line each) and exit 1.
fn report_pool_outcome(total: usize, failed: &[(PathBuf, String)], metrics_dir: &Path) {
    use std::fmt::Write as _;

    let succeeded = total - failed.len();
    println!(
        "✓ analyzed {succeeded}/{total} programs ({} failed)",
        failed.len()
    );
    if failed.is_empty() {
        return;
    }
    let faillog = metrics_dir.join("failures.log");
    let mut body = String::new();
    for (path, reason) in failed {
        let _ = writeln!(body, "{}\t{reason}", path.display());
    }
    match write_result(&faillog, &body) {
        Ok(()) => println!("  failures listed in {}", faillog.display()),
        Err(e) => eprint!(
            "Warning: could not write {}: {e}\n{body}",
            faillog.display()
        ),
    }
    if let Some((first, _)) = failed.first() {
        println!(
            "  re-run one for details: nuanalytics degree analyze {} -j 1",
            first.display()
        );
    }
    process::exit(1);
}

/// Reconstruct the `degree analyze` flags for a worker child from `options`.
/// Excludes `--jobs` (the worker marker prevents re-pooling) and `--school`
/// (the pool only runs when school mode is off).
///
/// This must mirror every *result-affecting* flag on the `Analyze` subcommand
/// in `src/cli/args.rs`: a flag added there but omitted here is silently dropped
/// for pooled runs, so workers would analyze with different settings than the
/// user asked for. Covered by `test_analyze_child_flags_*`.
fn analyze_child_flags(o: &AnalyzeOptions) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if let Some(d) = &o.metrics_dir {
        a.push("--metrics-dir".into());
        a.push(d.display().to_string());
    }
    if let Some(d) = &o.report_dir {
        a.push("--report-dir".into());
        a.push(d.display().to_string());
    }
    if o.no_report {
        a.push("--no-report".into());
    }
    if o.no_csv {
        a.push("--no-csv".into());
    }
    if o.no_metrics {
        a.push("--no-metrics".into());
    }
    if let Some(n) = o.max_plans {
        a.push("--max-plans".into());
        a.push(n.to_string());
    }
    if let Some(n) = o.sample_plans {
        a.push("--sample-plans".into());
        a.push(n.to_string());
    }
    if let Some(s) = &o.sampling_strategy {
        a.push("--sampling-strategy".into());
        a.push(s.clone());
    }
    if let Some(s) = &o.calc_strategy {
        a.push("--calc-strategy".into());
        a.push(s.clone());
    }
    if let Some(n) = o.elective_min_options {
        a.push("--elective-min-options".into());
        a.push(n.to_string());
    }
    if o.full_run {
        a.push("--full-run".into());
    }
    if let Some(courses) = &o.include_courses {
        if !courses.is_empty() {
            a.push("--include".into());
            a.push(courses.join(","));
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_child_flags_default_is_empty() {
        // A worker started from default options should carry no extra flags.
        let flags = analyze_child_flags(&AnalyzeOptions::default());
        assert!(flags.is_empty(), "expected no flags, got {flags:?}");
    }

    #[test]
    fn test_analyze_child_flags_excludes_jobs_and_school() {
        // --jobs and --school must never be forwarded: the worker marker stops
        // re-pooling and the pool only runs when school mode is off.
        let opts = AnalyzeOptions {
            jobs: 16,
            school: Some("Northeastern".to_string()),
            ..Default::default()
        };
        let flags = analyze_child_flags(&opts);
        assert!(!flags.iter().any(|f| f == "--jobs" || f == "-j"));
        assert!(!flags.iter().any(|f| f == "--school"));
        assert!(flags.is_empty(), "expected no flags, got {flags:?}");
    }

    #[test]
    fn test_analyze_child_flags_propagates_result_affecting_options() {
        let opts = AnalyzeOptions {
            metrics_dir: Some(PathBuf::from("m")),
            report_dir: Some(PathBuf::from("r")),
            no_report: true,
            no_csv: true,
            no_metrics: true,
            max_plans: Some(500),
            sample_plans: Some(50),
            sampling_strategy: Some("shuffled".to_string()),
            calc_strategy: Some("median".to_string()),
            elective_min_options: Some(4),
            full_run: true,
            include_courses: Some(vec!["CS3500".to_string(), "MATH2331".to_string()]),
            ..Default::default()
        };
        let flags = analyze_child_flags(&opts);
        let joined = flags.join(" ");
        for expected in [
            "--metrics-dir m",
            "--report-dir r",
            "--no-report",
            "--no-csv",
            "--no-metrics",
            "--max-plans 500",
            "--sample-plans 50",
            "--sampling-strategy shuffled",
            "--calc-strategy median",
            "--elective-min-options 4",
            "--full-run",
            "--include CS3500,MATH2331",
        ] {
            assert!(
                joined.contains(expected),
                "missing {expected:?} in {joined:?}"
            );
        }
    }

    #[test]
    fn test_analyze_child_flags_empty_include_is_omitted() {
        // An empty include list must not produce a dangling `--include`.
        let opts = AnalyzeOptions {
            include_courses: Some(Vec::new()),
            ..Default::default()
        };
        let flags = analyze_child_flags(&opts);
        assert!(!flags.iter().any(|f| f == "--include"));
    }

    #[test]
    fn test_analyze_child_flags_roundtrips_through_clap() {
        // The reconstructed flags must parse back on the `analyze` subcommand,
        // guarding against a flag name drifting away from args.rs.
        use crate::args::{Cli, Command, DegreeSubcommand, SamplingStrategyArg};
        use clap::Parser;

        let opts = AnalyzeOptions {
            no_report: true,
            max_plans: Some(1234),
            sampling_strategy: Some("stratified".to_string()),
            ..Default::default()
        };
        let mut argv = vec![
            "nuanalytics".to_string(),
            "degree".to_string(),
            "analyze".to_string(),
            "some.json".to_string(),
        ];
        argv.extend(analyze_child_flags(&opts));
        let cli = Cli::try_parse_from(argv).expect("reconstructed flags should parse");
        match cli.command {
            Command::Degree { subcommand } => match subcommand {
                DegreeSubcommand::Analyze {
                    no_report,
                    max_plans,
                    sampling_strategy,
                    ..
                } => {
                    assert!(no_report);
                    assert_eq!(max_plans, Some(1234));
                    assert_eq!(sampling_strategy, Some(SamplingStrategyArg::Stratified));
                }
                other => panic!("expected Analyze, got {other:?}"),
            },
            other => panic!("expected Degree command, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_reap_finished_records_failed_exit_and_keeps_running() {
        use std::process::Command;
        // One child exits non-zero immediately; the other stays alive.
        let dead = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 7")
            .spawn()
            .expect("spawn dead");
        let alive = Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 30")
            .spawn()
            .expect("spawn alive");
        let mut running = vec![
            (PathBuf::from("dead.json"), dead),
            (PathBuf::from("alive.json"), alive),
        ];
        let mut failed: Vec<(PathBuf, String)> = Vec::new();

        // Poll until the short-lived child is reaped (it exits near-instantly).
        let mut total = 0;
        for _ in 0..200 {
            total += reap_finished(&mut running, &mut failed);
            if total >= 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert_eq!(total, 1, "the exited child should be reaped exactly once");
        assert_eq!(failed.len(), 1, "non-zero exit must be recorded");
        assert_eq!(failed[0].0, PathBuf::from("dead.json"));
        assert!(
            !failed[0].1.is_empty(),
            "a status string should be recorded"
        );
        assert_eq!(running.len(), 1, "the still-running child must remain");
        assert_eq!(running[0].0, PathBuf::from("alive.json"));

        let _ = running[0].1.kill();
        let _ = running[0].1.wait();
    }
}
