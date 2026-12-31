//! `degree trim`, `degree convert`, `degree normalize` and `degree schema`: write another file.

use super::{degree_inputs_or_exit, each_of, is_json_path, load_degree_auto, run_batch};
use crate::args::DegreeFormat;
use crate::commands::one_line;
use nu_analytics::core::degree::json_parser::{looks_like_landscape, Conversion};
use nu_analytics::core::degree::load_degree_from_yaml;
use nu_analytics::core::report::plan_export::sanitize_filename;
use nu_analytics::core::untrusted::{is_same_file, write_result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process;

/// Run `degree trim` over one or more input files.
///
/// `out` resolution rules:
///
/// - `None` → each trimmed file is written next to its input as
///   `<input-stem>_trimmed.<ext>`.
/// - `Some(dir)` (existing directory, or a path ending in a separator) →
///   each input becomes `<dir>/<input-stem>_trimmed.<ext>`. Directory is
///   created on demand.
/// - `Some(file)` → only valid with a single input; written verbatim.
///   Multiple inputs with a file-mode `-o` is rejected.
pub fn run_trim(
    inputs: &[PathBuf],
    out: Option<&Path>,
    keep_all: &[String],
    include: Option<&[String]>,
    verbose: bool,
) {
    let degree_inputs = degree_inputs_or_exit(inputs);
    let dir_mode = out.is_some_and(looks_like_directory);

    if let Some(file_out) = out.filter(|_| degree_inputs.len() > 1 && !dir_mode) {
        eprintln!(
            "Error: -o {} is a file path, but {} input files were given; pass a directory (or end the path with '/') instead",
            file_out.display(),
            degree_inputs.len()
        );
        process::exit(1);
    }

    if let Some(dir) = out.filter(|_| dir_mode) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!(
                "Error: failed to create output directory {}: {e}",
                dir.display()
            );
            process::exit(1);
        }
    }

    let had_failure = each_of(&degree_inputs, |input| {
        let out_path = resolve_trim_output(input, out, dir_mode);
        trim_one(input, &out_path, keep_all, include, verbose)
    });
    if had_failure {
        process::exit(1);
    }
}

/// Filename suffix appended to the input stem when `degree trim` runs
/// without an explicit `-o`/`--out` path.
const TRIM_OUTPUT_SUFFIX: &str = "_trimmed";

/// Extract `(file_stem, extension)` from a path with degree-YAML-friendly
/// fallbacks when either piece is missing or non-UTF-8. Centralised so
/// [`default_trim_output`] and [`resolve_trim_output`] stay in sync.
fn trim_output_stem_ext(input: &Path) -> (&str, &str) {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("degree");
    let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("yaml");
    (stem, ext)
}

/// Default output path for `degree trim` when `-o` is not given:
/// `<input-stem>_trimmed.<ext>` next to the input file.
fn default_trim_output(input: &Path) -> PathBuf {
    let (stem, ext) = trim_output_stem_ext(input);
    input.with_file_name(format!("{stem}{TRIM_OUTPUT_SUFFIX}.{ext}"))
}

/// True if `p` should be treated as a directory destination for
/// `degree trim -o`. An existing directory always wins; otherwise we
/// honour the user's intent if they typed a trailing path separator.
fn looks_like_directory(p: &Path) -> bool {
    if p.is_dir() {
        return true;
    }
    let s = p.to_string_lossy();
    s.ends_with('/') || s.ends_with(std::path::MAIN_SEPARATOR)
}

/// Refuse to write a result over the file it was made from, however its path is written.
fn refuse_input(input: &Path, out_path: &Path) -> Result<(), String> {
    if is_same_file(input, out_path) {
        return Err(format!(
            "refusing to overwrite input file {}; give another path with -o",
            input.display()
        ));
    }
    Ok(())
}

/// Resolve an output path from a `-o` argument: `None` writes `filename` next to
/// the input, a directory destination joins `filename` under it, and a file
/// destination is used verbatim. Shared by `trim` and `convert`.
fn resolve_output_path(
    input: &Path,
    out: Option<&Path>,
    dir_mode: bool,
    filename: &str,
) -> PathBuf {
    match out {
        None => input.with_file_name(filename),
        Some(dir) if dir_mode => dir.join(filename),
        Some(file) => file.to_path_buf(),
    }
}

/// Resolve the on-disk output path for `degree trim` given the user's `-o`
/// argument and whether we determined it to be a directory destination.
fn resolve_trim_output(input: &Path, out: Option<&Path>, dir_mode: bool) -> PathBuf {
    if out.is_none() {
        return default_trim_output(input);
    }
    let (stem, ext) = trim_output_stem_ext(input);
    resolve_output_path(
        input,
        out,
        dir_mode,
        &format!("{stem}{TRIM_OUTPUT_SUFFIX}.{ext}"),
    )
}

/// Load `input`, apply
/// [`trim_program`](nu_analytics::core::degree::trim_program) with the
/// given options, and write the result to `out_path`. Prints a success
/// banner; emits the protected-subject set and orphan-course list when
/// `verbose` is set.
fn trim_one(
    input: &Path,
    out_path: &Path,
    keep_all: &[String],
    include: Option<&[String]>,
    verbose: bool,
) -> Result<(), String> {
    use nu_analytics::core::degree::{trim_program, TrimOptions};

    let program = load_degree_auto(input)
        .map_err(|e| format!("Failed to load {}: {}", input.display(), e))?;

    let opts = TrimOptions {
        keep_all_subjects: keep_all.iter().map(|s| s.to_uppercase()).collect(),
        include_courses: include.map_or_default(|v| v.iter().cloned().collect()),
    };

    let (trimmed, report) = trim_program(&program, &opts);

    refuse_input(input, out_path)?;

    // Round-trip the input format: a JSON input yields a trimmed JSON file
    // (resolve_trim_output preserves the extension), YAML stays YAML.
    save_degree_auto(&trimmed, out_path)?;

    println!("✓ Trimmed degree written to: {}", out_path.display());
    let kept = if is_json_path(out_path) {
        0
    } else {
        trimmed.minimum_grades()
    };
    report_left_out(program.grades_left_out(kept));
    let included = include.unwrap_or_default();
    report_left_out(
        program
            .undefined_includes(included)
            .map(|what| one_line(&what)),
    );
    if verbose {
        let scope = if report.protected_subjects_derived {
            "derived"
        } else {
            "from major_subjects"
        };
        println!(
            "  Protected subjects ({scope}): {}",
            one_line(&report.protected_subjects.join(", "))
        );
        if !report.orphan_courses_removed.is_empty() {
            println!(
                "  Removed {} orphan course(s): {}",
                report.orphan_courses_removed.len(),
                one_line(&report.orphan_courses_removed.join(", "))
            );
        }
    } else if !report.orphan_courses_removed.is_empty() {
        println!(
            "  Removed {} orphan course(s)",
            report.orphan_courses_removed.len()
        );
    }
    Ok(())
}

/// The JSON Schema for the unified degree format, embedded at build time.
const UNIFIED_DEGREE_SCHEMA: &str = include_str!("../../../assets/degree.schema.json");

/// Emit the unified-degree JSON Schema to a file (`out`) or stdout.
pub fn run_schema(out: Option<&Path>) {
    if let Some(path) = out {
        match write_result(path, UNIFIED_DEGREE_SCHEMA) {
            Ok(()) => println!("✓ Schema written to: {}", path.display()),
            Err(e) => {
                eprintln!("Error: Failed to write {}: {e}", path.display());
                process::exit(1);
            }
        }
    } else {
        print!("{UNIFIED_DEGREE_SCHEMA}");
    }
}

/// Run `degree normalize` over one or more inputs, emitting a flat normalized
/// course set per program as `<stem>.normalized.json`.
///
/// Accepts the same three input shapes as `degree convert`:
/// - Cluster pipeline JSON (`course_verifier` / `course_scraper`) → one file per program
/// - Unified degree JSON → one file
/// - Degree YAML → one file
pub fn run_normalize(files: &[PathBuf], out: Option<&Path>, pretty: bool, verbose: bool) {
    let dir_mode = out.is_some_and(looks_like_directory) || files.len() > 1;

    let mut total_programs: usize = 0;
    let mut total_warnings: usize = 0;

    run_batch(files, |file| {
        let (programs, warnings) = normalize_file(file, out, dir_mode, pretty, verbose)?;
        total_programs += programs;
        total_warnings += warnings;
        Ok(())
    });

    if files.len() > 1 {
        println!("Normalized {total_programs} program(s) with {total_warnings} warning(s)");
    }
}

/// Normalize one input file. Returns `(programs_written, warnings)`.
fn normalize_file(
    input: &Path,
    out: Option<&Path>,
    dir_mode: bool,
    pretty: bool,
    verbose: bool,
) -> Result<(usize, usize), String> {
    use nu_analytics::core::degree::{extract_cluster_programs, normalize_program};

    let contents = std::fs::read_to_string(input)
        .map_err(|e| format!("Failed to read {}: {e}", input.display()))?;

    if is_json_path(input) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents) {
            if let Some(cluster_programs) = extract_cluster_programs(&value) {
                let out_dir = cluster_out_dir(input, out);
                let stem = file_stem_or(input, "degree");
                let mut warnings = 0usize;
                let mut used_stems: HashSet<String> = HashSet::new();
                for (prog_name, landscape_prog) in &cluster_programs {
                    let read = Conversion::of_cluster_program(landscape_prog)
                        .map_err(|e| format!("Failed to read {prog_name}: {e}"))?;
                    warnings += read.warnings.len();
                    let normalized = normalize_program(&read.program, None, Some(prog_name));
                    let base = format!("{stem}{CLUSTER_NAME_SEP}{}", slug_filename(prog_name));
                    let program_stem = unique_stem(base, &mut used_stems);
                    let out_path = out_dir.join(format!("{program_stem}.normalized.json"));
                    write_normalized(&normalized, &out_path, pretty, verbose)?;
                }
                println!(
                    "✓ {}: {} program(s), {} warning(s)",
                    input.display(),
                    cluster_programs.len(),
                    warnings,
                );
                return Ok((cluster_programs.len(), warnings));
            }
        }
    }

    // Single-program path: unified JSON or YAML.
    let program =
        load_degree_auto(input).map_err(|e| format!("Failed to load {}: {e}", input.display()))?;
    let normalized = normalize_program(&program, None, None);
    let out_path = resolve_normalize_output(input, out, dir_mode);
    refuse_input(input, &out_path)?;
    write_normalized(&normalized, &out_path, pretty, verbose)?;
    println!("✓ {} -> {}", input.display(), out_path.display());
    Ok((1, 0))
}

/// Output path for a single-program normalize: `<stem>.normalized.json`.
fn resolve_normalize_output(input: &Path, out: Option<&Path>, dir_mode: bool) -> PathBuf {
    let stem = file_stem_or(input, "degree");
    resolve_output_path(input, out, dir_mode, &format!("{stem}.normalized.json"))
}

/// Serialize a [`NormalizedProgram`](nu_analytics::core::degree::NormalizedProgram) and write it to `path`.
fn write_normalized(
    normalized: &nu_analytics::core::degree::NormalizedProgram,
    path: &Path,
    pretty: bool,
    verbose: bool,
) -> Result<(), String> {
    let json = if pretty {
        serde_json::to_string_pretty(normalized)
    } else {
        serde_json::to_string(normalized)
    }
    .map_err(|e| format!("Failed to serialize normalized output: {e}"))?;

    write_result(path, json).map_err(|e| format!("Failed to write {}: {e}", path.display()))?;

    if verbose {
        eprintln!("  wrote {}", path.display());
    }
    Ok(())
}

/// Build a filesystem-safe slug from an arbitrary program name for use in
/// cluster output filenames. Two names can give the same one: see [`unique_stem`].
fn slug_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

/// Run `degree convert` over one or more inputs, emitting unified JSON.
pub fn run_convert(
    files: &[PathBuf],
    out: Option<&Path>,
    pretty: bool,
    out_format: DegreeFormat,
    verbose: bool,
) {
    // Directory mode when -o is a directory, or when multiple inputs share one -o.
    let dir_mode = out.is_some_and(looks_like_directory) || (out.is_some() && files.len() > 1);
    run_batch(files, |path| {
        convert_file(path, out, dir_mode, pretty, out_format, verbose)
    });
}

/// Convert one input. A cluster pipeline file (the full multi-stage ai-landscape
/// state) expands to one unified JSON per program; everything else is a single
/// unified file.
fn convert_file(
    input: &Path,
    out: Option<&Path>,
    dir_mode: bool,
    pretty: bool,
    out_format: DegreeFormat,
    verbose: bool,
) -> Result<(), String> {
    let contents = std::fs::read_to_string(input)
        .map_err(|e| format!("Failed to read {}: {e}", input.display()))?;

    if is_json_path(input) {
        // Only parse the Value to route by shape; malformed JSON falls through
        // to `convert_single`, which surfaces a proper parse error.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents) {
            if let Some(programs) = nu_analytics::core::degree::extract_cluster_programs(&value) {
                let out_dir = cluster_out_dir(input, out);
                return convert_cluster(out_format, input, &programs, &out_dir, pretty, verbose);
            }
            // Valid JSON that is neither a cluster file, an ai-landscape program
            // (`courses` category map), nor a unified degree (top-level `degree`)
            // is skipped rather than failing the batch (e.g. pipeline sidecar
            // files like checkpoint/metrics in a cluster dump).
            if !looks_like_landscape(&value) && value.get("degree").is_none() {
                println!(
                    "• {}: skipped (not a degree/program/cluster file)",
                    input.display()
                );
                return Ok(());
            }
        }
    }

    let out_path = resolve_convert_output(input, out, dir_mode, out_format);
    convert_single(input, &out_path, &contents, pretty, out_format, verbose)
}

/// Filename suffix for `degree convert` output (unified JSON).
/// Suffix for converted output, per format. `.unified.json` is what the pipeline and
/// the importer look for; `.unified.yaml` is the hand-editable twin.
fn convert_output_suffix(out_format: DegreeFormat) -> String {
    format!(".{}", out_format.extension())
}

/// Separator between school and program in a cluster output filename.
const CLUSTER_NAME_SEP: &str = "__";

/// File stem of `input` as a `&str`, or `default` when missing/non-UTF-8.
fn file_stem_or<'a>(input: &'a Path, default: &'a str) -> &'a str {
    input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(default)
}

/// Output path for `degree convert`: `<stem>.unified.{json,yaml}` (next to input, or
/// inside an `-o` directory), or the verbatim `-o` file for a single input.
fn resolve_convert_output(
    input: &Path,
    out: Option<&Path>,
    dir_mode: bool,
    out_format: DegreeFormat,
) -> PathBuf {
    let stem = file_stem_or(input, "degree");
    resolve_output_path(
        input,
        out,
        dir_mode,
        &format!("{stem}{}", convert_output_suffix(out_format)),
    )
}

/// Convert a single-program input (YAML, unified JSON, or a flat ai-landscape
/// program file) to one unified JSON at `out_path`.
fn convert_single(
    input: &Path,
    out_path: &Path,
    contents: &str,
    pretty: bool,
    out_format: DegreeFormat,
    verbose: bool,
) -> Result<(), String> {
    use nu_analytics::core::degree::json_parser::parse_degree_json_with_warnings;

    refuse_input(input, out_path)?;
    let read = if is_json_path(input) {
        parse_degree_json_with_warnings(contents)
            .map_err(|e| format!("Failed to parse {}: {e}", input.display()))?
    } else {
        let program = load_degree_from_yaml(input)
            .map_err(|e| format!("Failed to load {}: {e}", input.display()))?;
        (program, Vec::new())
    };
    let Conversion {
        program,
        warnings,
        marked,
    } = Conversion::of(read);
    write_converted(&program, out_path, pretty, out_format)?;

    println!("✓ Converted {} -> {}", input.display(), out_path.display());
    let kept = match out_format {
        DegreeFormat::Json => 0,
        DegreeFormat::Yaml => program.minimum_grades(),
    };
    report_left_out(program.grades_left_out(kept));
    report_fill_flags(&marked);
    report_warnings(&warnings, verbose);
    Ok(())
}

/// Say what a written degree does not have of the one it was made from.
fn report_left_out(what: Option<String>) {
    if let Some(what) = what {
        println!("  ⚠ {what}");
    }
}

/// Say which requirements conversion marked as fill-to-total.
///
/// The flag changes how a block is sized in every plan, so it is announced rather than
/// set silently — the converted file is where a wrong call gets corrected.
fn report_fill_flags(flagged: &[String]) {
    if !flagged.is_empty() {
        println!(
            "  • fills_to_total set on: {}",
            one_line(&flagged.join(", "))
        );
    }
}

/// Expand a cluster pipeline file into one unified JSON per program, written as
/// `<school-stem>__<program>.unified.json` under `out_dir`.
fn convert_cluster(
    out_format: DegreeFormat,
    input: &Path,
    programs: &[(String, nu_analytics::core::degree::LandscapeProgram)],
    out_dir: &Path,
    pretty: bool,
    verbose: bool,
) -> Result<(), String> {
    if programs.is_empty() {
        println!("• {}: no convertible programs", input.display());
        return Ok(());
    }

    let school = file_stem_or(input, "school");
    let mut total_warnings = 0usize;
    // Distinct program names can sanitize to the same stem; disambiguate so no
    // program silently overwrites another.
    let mut used_stems: HashSet<String> = HashSet::new();
    for (name, prog) in programs {
        total_warnings += write_cluster_program(
            input,
            school,
            name,
            prog,
            out_dir,
            &mut used_stems,
            pretty,
            out_format,
            verbose,
        )?;
    }

    let warn_note = if total_warnings > 0 {
        format!(", {total_warnings} warning(s)")
    } else {
        String::new()
    };
    println!(
        "✓ {}: {} program(s){warn_note}",
        input.display(),
        programs.len()
    );
    Ok(())
}

/// Convert one cluster program to `<school>__<program>.unified.json` under
/// `out_dir` (disambiguating colliding stems via `used_stems`), returning its
/// conversion-warning count.
#[allow(clippy::too_many_arguments)]
fn write_cluster_program(
    input: &Path,
    school: &str,
    name: &str,
    prog: &nu_analytics::core::degree::LandscapeProgram,
    out_dir: &Path,
    used_stems: &mut HashSet<String>,
    pretty: bool,
    out_format: DegreeFormat,
    verbose: bool,
) -> Result<usize, String> {
    let converted = Conversion::of_cluster_program(prog)
        .map_err(|e| format!("Failed to read {} / {name}: {e}", input.display()))?;
    let base = format!(
        "{}{CLUSTER_NAME_SEP}{}",
        sanitize_filename(school),
        sanitize_filename(name)
    );
    let stem = unique_stem(base, used_stems);
    let out_path = out_dir.join(format!("{stem}{}", convert_output_suffix(out_format)));
    write_converted(&converted.program, &out_path, pretty, out_format)?;
    if verbose {
        println!("  ✓ {}", out_path.display());
        report_fill_flags(&converted.marked);
    }
    Ok(converted.warnings.len())
}

/// Directory destination for a cluster file's per-program outputs: the `-o`
/// path (always a directory, since a cluster expands to many files; created on
/// demand), or next to the input when `-o` is omitted.
fn cluster_out_dir(input: &Path, out: Option<&Path>) -> PathBuf {
    if let Some(dir) = out {
        return dir.to_path_buf();
    }
    // `-o` omitted: write next to the input. `Path::parent` is `Some("")` for a
    // bare filename, so treat an empty parent as the current directory.
    input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Write a converted degree in the requested format.
///
/// The two formats are **not** the same document serialised two ways. JSON is the
/// unified shape, with prerequisites structured. YAML is the `DegreeProgram` shape, which is
/// what `parse_degree_yaml` reads and what people hand-author.
///
/// Writing unified-shaped YAML looks fine and round-trips lossily: serde drops the
/// fields the reader's struct does not name, so `external_credits`, `external_note` and
/// `external_requirement` came back `null`. Each format must be written in the shape its
/// own reader parses.
fn write_converted(
    program: &nu_analytics::core::DegreeProgram,
    out_path: &Path,
    pretty: bool,
    out_format: DegreeFormat,
) -> Result<(), String> {
    use nu_analytics::core::degree::{serialize_degree_json, serialize_degree_yaml};
    let text = match out_format {
        DegreeFormat::Json => serialize_degree_json(program, pretty),
        DegreeFormat::Yaml => serialize_degree_yaml(program),
    };
    let text = text.map_err(|e| format!("Failed to serialize {}: {e}", out_path.display()))?;
    write_result(out_path, text).map_err(|e| format!("Failed to write {}: {e}", out_path.display()))
}

/// Print a conversion-warning tally, expanding each warning when `verbose`.
fn report_warnings(warnings: &[String], verbose: bool) {
    if warnings.is_empty() {
        return;
    }
    println!("  {} conversion warning(s)", warnings.len());
    if verbose {
        for w in warnings {
            println!("    - {}", one_line(w));
        }
    }
}

/// Return a filename stem unique within `used`: `base`, else `base-2`, `base-3`,
/// … Records the chosen stem in `used`.
fn unique_stem(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Save a degree program, dispatching on file extension to mirror
/// [`load_degree_auto`]: `.json` writes unified JSON, everything else YAML. The
/// error carries the destination path.
fn save_degree_auto(
    program: &nu_analytics::core::DegreeProgram,
    path: &Path,
) -> Result<(), String> {
    use nu_analytics::core::degree::{save_degree_to_json, save_degree_to_yaml};
    let result = if is_json_path(path) {
        save_degree_to_json(program, path)
    } else {
        save_degree_to_yaml(program, path)
    };
    result.map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::degree::tests::SMALL_DEGREE;

    /// `normalize` wrote over its input, and the others did when `-o` spelled it another way.
    #[test]
    fn no_command_writes_over_the_file_it_reads() {
        let dir = tempfile::tempdir().expect("a folder");
        let input = dir.path().join("a.yaml");
        std::fs::write(&input, SMALL_DEGREE).expect("writes");
        std::fs::create_dir(dir.path().join("sub")).expect("a folder");
        for out in [&input, &dir.path().join("sub/../a.yaml")] {
            let yaml = DegreeFormat::Yaml;
            for refused in [
                trim_one(&input, out, &[], None, false),
                convert_file(&input, Some(out), false, false, yaml, false),
                normalize_file(&input, Some(out), false, false, false).map(|_| ()),
            ] {
                let why = refused.expect_err("the input");
                assert!(why.contains("refusing to overwrite input file"), "{why}");
            }
        }
        assert_eq!(
            std::fs::read_to_string(&input).expect("reads"),
            SMALL_DEGREE
        );
    }

    /// A folder that someone else made can have a link where a result goes by default.
    #[cfg(unix)]
    #[test]
    fn no_result_is_written_through_a_link() {
        let dir = tempfile::tempdir().expect("a folder");
        let input = dir.path().join("a.yaml");
        let mine = dir.path().join("mine");
        std::fs::write(&input, SMALL_DEGREE).expect("writes");
        std::fs::write(&mine, "mine").expect("writes");
        for name in ["a_trimmed.yaml", "a.unified.json", "a.normalized.json"] {
            std::os::unix::fs::symlink(&mine, dir.path().join(name)).expect("links");
        }
        let trimmed = resolve_trim_output(&input, None, false);
        for refused in [
            trim_one(&input, &trimmed, &[], None, false),
            convert_file(&input, None, false, false, DegreeFormat::Json, false),
            normalize_file(&input, None, false, false, false).map(|_| ()),
        ] {
            let why = refused.expect_err("a link");
            assert!(why.contains("is a link"), "{why}");
        }
        assert_eq!(std::fs::read_to_string(&mine).expect("reads"), "mine");
    }

    #[test]
    fn test_unique_stem_disambiguates_collisions() {
        let mut used = HashSet::new();
        assert_eq!(
            unique_stem("School__CS".to_string(), &mut used),
            "School__CS"
        );
        // Same base again -> suffixed.
        assert_eq!(
            unique_stem("School__CS".to_string(), &mut used),
            "School__CS-2"
        );
        assert_eq!(
            unique_stem("School__CS".to_string(), &mut used),
            "School__CS-3"
        );
        // A distinct base is untouched.
        assert_eq!(
            unique_stem("School__AI".to_string(), &mut used),
            "School__AI"
        );
    }

    #[test]
    fn test_cluster_out_dir_branches() {
        // None -> next to the input (parent dir); bare filename -> ".".
        assert_eq!(
            cluster_out_dir(Path::new("clusters/uni.json"), None),
            PathBuf::from("clusters")
        );
        assert_eq!(
            cluster_out_dir(Path::new("uni.json"), None),
            PathBuf::from(".")
        );
        // Any `-o` is the output directory (a cluster expands to many files,
        // so it can't target a single file).
        assert_eq!(
            cluster_out_dir(Path::new("clusters/uni.json"), Some(Path::new("out"))),
            PathBuf::from("out")
        );
    }

    #[test]
    fn test_looks_like_landscape() {
        // `courses` object whose first value is an array -> landscape.
        let yes: serde_json::Value =
            serde_json::from_str(r#"{"courses":{"cs_course_core":[{"course_code":"CS1"}]}}"#)
                .unwrap();
        assert!(looks_like_landscape(&yes));
        // Unified: course keys map to objects, not arrays.
        let unified: serde_json::Value =
            serde_json::from_str(r#"{"courses":{"CS1":{"name":"Intro"}}}"#).unwrap();
        assert!(!looks_like_landscape(&unified));
        // No `courses`, or `courses` not an object.
        assert!(!looks_like_landscape(&serde_json::json!({"degree": "BS"})));
        assert!(!looks_like_landscape(&serde_json::json!({"courses": []})));
    }

    #[test]
    fn yaml_and_json_conversion_round_trips_without_losing_fields() {
        // The two formats are different shapes, not one document serialised twice:
        // JSON is the unified shape, YAML is the `DegreeProgram` shape its own parser
        // reads. Writing unified-shaped YAML round-tripped lossily — serde silently
        // drops fields the reader's struct does not name — so this pins that a degree
        // survives JSON -> YAML -> JSON.
        use nu_analytics::core::degree::{
            json_parser::to_unified_value, parse_degree_yaml, serialize_degree_yaml,
        };
        let json = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/assets/degrees/bowdoin-college-computer-science.unified.json"),
        )
        .expect("fixture");
        let original = nu_analytics::core::degree::json_parser::parse_degree_json(&json)
            .expect("parse fixture");

        let yaml = serialize_degree_yaml(&original).expect("to yaml");
        let back = parse_degree_yaml(&yaml).expect("from yaml");

        let a = to_unified_value(&original).expect("unified a");
        let b = to_unified_value(&back).expect("unified b");
        assert_eq!(
            serde_json::to_string(&a).expect("a"),
            serde_json::to_string(&b).expect("b"),
            "a degree must survive a YAML round trip unchanged"
        );
    }

    #[test]
    fn test_resolve_convert_output_branches() {
        let input = Path::new("degrees/neu.json");
        assert_eq!(
            resolve_convert_output(input, None, false, DegreeFormat::Json),
            PathBuf::from("degrees/neu.unified.json")
        );
        assert_eq!(
            resolve_convert_output(input, Some(Path::new("out")), true, DegreeFormat::Json),
            PathBuf::from("out/neu.unified.json")
        );
        assert_eq!(
            resolve_convert_output(
                input,
                Some(Path::new("out/explicit.json")),
                false,
                DegreeFormat::Json
            ),
            PathBuf::from("out/explicit.json")
        );
    }

    #[test]
    fn default_trim_output_appends_suffix_preserving_extension() {
        assert_eq!(
            default_trim_output(Path::new("degree.yaml")),
            PathBuf::from("degree_trimmed.yaml")
        );
        assert_eq!(
            default_trim_output(Path::new("my-degree.yml")),
            PathBuf::from("my-degree_trimmed.yml")
        );
        assert_eq!(
            default_trim_output(Path::new("samples/degrees/neu.yaml")),
            PathBuf::from("samples/degrees/neu_trimmed.yaml")
        );
    }

    #[test]
    fn default_trim_output_falls_back_for_missing_extension() {
        assert_eq!(
            default_trim_output(Path::new("degree")),
            PathBuf::from("degree_trimmed.yaml")
        );
    }

    #[test]
    fn looks_like_directory_honours_trailing_separator() {
        assert!(looks_like_directory(Path::new("out/")));
        // A path without a trailing separator and without an existing
        // directory on disk is treated as a file. (We use a name that
        // definitely doesn't exist.)
        assert!(!looks_like_directory(Path::new(
            "/tmp/__nuanalytics_test_definitely_missing_xyz"
        )));
    }

    #[test]
    fn looks_like_directory_detects_existing_dir() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        assert!(looks_like_directory(tmp.path()));
    }

    #[test]
    fn looks_like_directory_rejects_existing_file() {
        // An actual file on disk must not be misclassified as a directory,
        // even if some future caller bypasses the trailing-separator hint.
        let f = tempfile::NamedTempFile::new().expect("tempfile");
        assert!(!looks_like_directory(f.path()));
    }

    #[test]
    fn resolve_trim_output_none_falls_back_to_default() {
        let input = Path::new("samples/degrees/neu.yaml");
        assert_eq!(
            resolve_trim_output(input, None, false),
            PathBuf::from("samples/degrees/neu_trimmed.yaml")
        );
    }

    #[test]
    fn resolve_trim_output_dir_mode_joins_under_out() {
        let input = Path::new("samples/degrees/neu.yaml");
        let out = Path::new("trimmed");
        assert_eq!(
            resolve_trim_output(input, Some(out), true),
            PathBuf::from("trimmed/neu_trimmed.yaml")
        );
    }

    #[test]
    fn resolve_trim_output_file_mode_returns_out_verbatim() {
        let input = Path::new("samples/degrees/neu.yaml");
        let out = Path::new("out/explicit.yaml");
        assert_eq!(
            resolve_trim_output(input, Some(out), false),
            PathBuf::from("out/explicit.yaml")
        );
    }
}
