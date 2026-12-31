//! Shared utilities for MCP tool implementations.

use std::io::{Read as _, Write as _};
use std::path::Path;

use rmcp::schemars;
use serde::{Deserialize, Serialize};

use crate::core::degree::DegreeParseError;
use crate::core::json::{coded_error, error_code};
use crate::core::DegreeProgram;

// ─── DegreeParseError formatting ─────────────────────────────────────────────

/// Render a [`DegreeParseError`] into a human-readable `parse_error` string.
///
/// Shared by every tool that parses a degree, so the wording stays consistent. The parsers
/// quote the text they could not read, whole: what is quoted is shortened here, or a file
/// that is no degree would come back entire in the message saying so.
#[must_use]
pub fn format_degree_parse_error(e: &DegreeParseError) -> String {
    let message = match e {
        DegreeParseError::IoError(msg) => format!("File error: {msg}"),
        DegreeParseError::YamlError {
            message,
            line,
            column,
        } => match (line, column) {
            // Prefix the structured location so log scrapers and JSON-blind
            // clients can still see the position.
            (Some(l), Some(c)) => format!("YAML syntax error at line {l} column {c}: {message}"),
            _ => format!("YAML syntax error: {message}"),
        },
        DegreeParseError::JsonError(msg) => format!("JSON syntax error: {msg}"),
    };
    shorten_quotes(&message)
}

/// Characters of one quoted value a parse error repeats: enough to recognise the line at
/// fault, too few to read a file by.
const MAX_QUOTED_CHARS: usize = 80;

/// Characters of a whole parse error. A backstop for text the parser repeats unquoted, such
/// as the path of map keys leading to a value.
const MAX_PARSE_ERROR_CHARS: usize = 600;

/// `message` with each `"…"` or `` `…` `` value cut to [`MAX_QUOTED_CHARS`], and the whole to
/// [`MAX_PARSE_ERROR_CHARS`].
pub(crate) fn shorten_quotes(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(open) = rest.find(['"', '`']) {
        let (before, quoted) = rest.split_at(open);
        let (quote, body) = quoted.split_at(1);
        out.push_str(before);
        out.push_str(quote);
        let end = closing_quote(body, quote);
        out.push_str(&clip_end(&body[..end], MAX_QUOTED_CHARS));
        // The closing quote itself, when there is one, ends the value.
        rest = body[end..].strip_prefix(quote).map_or("", |after| {
            out.push_str(quote);
            after
        });
    }
    out.push_str(rest);
    clip_middle(&out, MAX_PARSE_ERROR_CHARS)
}

/// Where the value opened by `quote` ends in `body`; its length when it is never closed. A
/// `"` value is escaped as Rust prints a string, so a `\"` inside it does not close it.
fn closing_quote(body: &str, quote: &str) -> usize {
    let mut escaped = false;
    body.char_indices()
        .find(|&(i, c)| {
            let closes = !escaped && body[i..].starts_with(quote);
            escaped = quote == "\"" && c == '\\' && !escaped;
            closes
        })
        .map_or(body.len(), |(i, _)| i)
}

/// `text`, or its first `max` characters and an ellipsis.
fn clip_end(text: &str, max: usize) -> String {
    text.char_indices()
        .nth(max)
        .map_or_else(|| text.to_string(), |(i, _)| format!("{}…", &text[..i]))
}

/// `text`, or its first two thirds and last third of `max` characters: a parser's message
/// says what was expected, and where, at its end.
fn clip_middle(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let tail = max / 3;
    let head: String = text.chars().take(max - tail).collect();
    let tail: String = text.chars().skip(count - tail).collect();
    format!("{head} … {tail}")
}

/// A degree that did not parse, as `validate_degree` and `trim_degree` report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseFailure {
    /// The error, from [`format_degree_parse_error`].
    pub message: String,
    /// 1-indexed line, when the parser named one.
    pub line: Option<usize>,
    /// 1-indexed column, when the parser named one.
    pub column: Option<usize>,
    /// The lines around the error, from [`format_yaml_context`].
    pub context: Option<String>,
}

impl ParseFailure {
    /// What `e` says about `text`, the degree that did not parse.
    pub(crate) fn new(e: &DegreeParseError, text: &str) -> Self {
        let (line, column) = match e {
            DegreeParseError::YamlError { line, column, .. } => (*line, *column),
            DegreeParseError::IoError(_) | DegreeParseError::JsonError(_) => (None, None),
        };
        Self {
            message: format_degree_parse_error(e),
            line,
            column,
            context: line
                .zip(column)
                .map(|(line, column)| format_yaml_context(text, line, column)),
        }
    }
}

// ─── Course subjects ─────────────────────────────────────────────────────────

/// Whether `course_key`'s subject is one of the degree's `major_subjects`, ignoring case.
///
/// `None` when that cannot be told: the degree declares none, or the key does not start
/// with a subject.
pub(crate) fn in_major_subjects(course_key: &str, program: &DegreeProgram) -> Option<bool> {
    let subjects = program.degree.major_subjects.as_ref()?;
    let digits = course_key.find(|c: char| c.is_ascii_digit())?;
    let subject = &course_key[..digits];
    (!subject.is_empty()).then(|| subjects.iter().any(|s| s.eq_ignore_ascii_case(subject)))
}

// ─── Tool-name constants ─────────────────────────────────────────────────────
// Used by the `tool_followups` builders so a rename of the actual MCP handler
// in server.rs surfaces as a compile-time grep instead of silently breaking
// follow-up suggestions.

/// MCP tool name: reference material (the degree format, its JSON Schema, the database).
pub const TOOL_GET_REFERENCE: &str = "get_reference";
/// MCP tool name: degree validation.
pub const TOOL_VALIDATE_DEGREE: &str = "validate_degree";
/// MCP tool name: degree audit (deep prereq chains + missing prereqs).
pub const TOOL_AUDIT_DEGREE: &str = "audit_degree";
/// MCP tool name: full degree analysis (plan generation + aggregate metrics).
pub const TOOL_ANALYZE_DEGREE: &str = "analyze_degree";
/// MCP tool name: per-course detail view.
pub const TOOL_GET_COURSE_DETAIL: &str = "get_course_detail";
/// MCP tool name: one-call plan-graph rendering.
pub const TOOL_RENDER_PLAN_GRAPH: &str = "render_plan_graph";
/// MCP tool name: the HTML degree report, computed afresh.
pub const TOOL_RENDER_DEGREE_REPORT: &str = "render_degree_report";

/// Every tool a follow-up or hint can name, so a test can check each is one the server
/// serves.
pub const FOLLOWUP_TOOLS: [&str; 7] = [
    TOOL_GET_REFERENCE,
    TOOL_VALIDATE_DEGREE,
    TOOL_AUDIT_DEGREE,
    TOOL_ANALYZE_DEGREE,
    TOOL_GET_COURSE_DETAIL,
    TOOL_RENDER_PLAN_GRAPH,
    TOOL_RENDER_DEGREE_REPORT,
];

/// Hint about the next MCP call a tool's response suggests the caller make.
///
/// Tools attach a `tool_followups: Vec<ToolFollowup>` array when their output
/// implies an obvious next step — `analyze_degree` flagging a sample with
/// `was_truncated=true` suggesting a rerun with higher `max_plans`,
/// `audit_degree` finding deep chains suggesting `render_plan_graph` to
/// visualise them, etc. The default is an empty vector when the response
/// state doesn't warrant a follow-up — no token cost for happy-path calls.
#[derive(Debug, Serialize)]
pub struct ToolFollowup {
    /// MCP tool name the caller should consider invoking next
    /// (e.g. `"audit_degree"`, `"render_plan_graph"`).
    pub tool: &'static str,
    /// Short human-readable explanation of why this follow-up is suggested.
    pub reason: String,
    /// JSON object the caller can plug straight into the suggested tool's
    /// request. Always emitted as a JSON object even when empty so callers
    /// can spread it without a type check.
    pub suggested_args: serde_json::Value,
}

/// Where a tool's degree comes from: exactly one of three fields.
///
/// Flattened into every request that takes a degree, so the three fields sit at the top
/// level of each tool's parameters. Three fields rather than one sniffed string: a path
/// that does not exist and a `program_key` that does not match look the same as a bare
/// string, and the error would have to guess which was meant.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct DegreeSourceArgs {
    /// A degree by reference.
    #[schemars(
        description = "A degree by reference: \"sample:<key>\" (see list_sample_degrees), \"cache:<hash>\" (the source.handle an earlier call returned), or a stored program's program_key or degree_id"
    )]
    pub degree: Option<String>,
    /// The degree inline.
    #[schemars(description = "The degree inline, as YAML or unified JSON")]
    pub content: Option<String>,
    /// A degree file on the server.
    #[schemars(
        description = "Path to a degree file on the server's filesystem, ending in .yaml, .yml or .json"
    )]
    pub path: Option<String>,
}

pub use crate::core::json::bad_arguments;

/// A degree source, once exactly one was given.
#[derive(Debug, PartialEq, Eq)]
pub enum DegreeSource {
    /// Inline YAML or JSON.
    Content(String),
    /// A file on the server's filesystem.
    Path(String),
    /// `sample:<key>`, `cache:<hash>`, or a stored program.
    Reference(String),
}

/// What a `degree` reference names, decided by its prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceKind<'a> {
    /// `cache:<hash>`, an earlier call's handle (the whole reference).
    Cache(&'a str),
    /// `sample:<key>`, a bundled sample (the key).
    Sample(&'a str),
    /// Anything else: a stored program's `program_key`, or a `degree_id` naming one.
    Stored(&'a str),
}

impl<'a> ReferenceKind<'a> {
    /// Classify `reference`, ignoring surrounding whitespace.
    #[must_use]
    pub fn of(reference: &'a str) -> Self {
        let reference = reference.trim();
        if reference.starts_with(crate::mcp::cache::YAML_CACHE_PREFIX) {
            Self::Cache(reference)
        } else if let Some(key) = reference.strip_prefix(crate::mcp::tools::samples::SAMPLE_PREFIX)
        {
            Self::Sample(key)
        } else {
            Self::Stored(reference)
        }
    }
}

/// The refusal for more than one of `degree`, `content` and `path`.
const SEVERAL_SOURCES: &str = "Provide exactly one of: degree, content, or path (not several)";

impl DegreeSourceArgs {
    /// The one source given.
    ///
    /// # Errors
    /// A JSON error string when none or more than one was given, when `degree` is blank,
    /// or when `content` is an `@`-path reference rather than a degree.
    pub fn into_source(self) -> Result<DegreeSource, String> {
        self.check()?;
        match (self.degree, self.content, self.path) {
            (Some(d), None, None) => Ok(DegreeSource::Reference(d)),
            (None, Some(c), None) => Ok(DegreeSource::Content(c)),
            (None, None, Some(p)) => Ok(DegreeSource::Path(p)),
            _ => Err(bad_arguments(SEVERAL_SOURCES)),
        }
    }

    /// Why these arguments name no usable source, without consuming them: the refusal
    /// [`Self::into_source`] would give. Checked first wherever a source is examined
    /// before it is resolved, so a blank `degree` is refused as blank rather than
    /// described as a stored program.
    ///
    /// # Errors
    /// As [`Self::into_source`].
    pub fn check(&self) -> Result<(), String> {
        match (&self.degree, &self.content, &self.path) {
            (Some(d), None, None) if d.trim().is_empty() => Err(bad_arguments(
                "degree is blank; give a sample:, cache: or stored program reference",
            )),
            // A leading `@` is never valid YAML or JSON (it is a reserved YAML indicator)
            // and almost always means an at-path reference. Refuse it by name rather than
            // hand it to the parser.
            (None, Some(c), None) if c.trim_start().starts_with('@') => Err(bad_arguments(
                "content must be the degree itself, not a path reference (it starts with '@'). Use path for a file on the server, or degree for a sample:, cache: or stored reference.",
            )),
            (Some(_), None, None) | (None, Some(_), None) | (None, None, Some(_)) => Ok(()),
            (None, None, None) => Err(bad_arguments(
                "Must provide exactly one of: degree, content, or path",
            )),
            _ => Err(bad_arguments(
                SEVERAL_SOURCES,
            )),
        }
    }

    /// The stored program named, when the source is one: a non-blank `degree` alone that
    /// is neither a `cache:` handle nor a `sample:` key.
    #[must_use]
    pub fn stored_reference(&self) -> Option<&str> {
        match (&self.degree, &self.content, &self.path) {
            (Some(d), None, None) => match ReferenceKind::of(d) {
                ReferenceKind::Stored(r) if !r.is_empty() => Some(r),
                _ => None,
            },
            _ => None,
        }
    }

    /// What kind of source this is, for a message: "a sample", "inline content", ….
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match (&self.degree, &self.content, &self.path) {
            (Some(d), None, None) => match ReferenceKind::of(d) {
                ReferenceKind::Cache(_) => "a cache: handle",
                ReferenceKind::Sample(_) => "a sample",
                ReferenceKind::Stored(_) => "a stored program",
            },
            (None, Some(_), None) => "inline content",
            (None, None, Some(_)) => "a file",
            _ => "this source",
        }
    }
}

/// For a stored program: which stored run to read, or `fresh` to enumerate it instead.
///
/// A degree pulled from the database means its stored run — its plans were enumerated at
/// import — so a stored program is re-enumerated only when the caller asks. Files, inline
/// content and samples are always analyzed fresh.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct StoredRunArgs {
    /// Which stored run to read.
    #[schemars(
        description = "For a stored program: the stored run to read, \"full\" (default) or \"trimmed\". Not taken with other sources, or with fresh=true."
    )]
    pub variant: Option<String>,

    /// Enumerate a stored program's degree afresh instead of reading its stored run.
    #[schemars(
        description = "For a stored program: true enumerates its degree afresh instead of reading its stored run (default false), and is what max_plans and the other run settings need. Other sources are always fresh."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub fresh: Option<bool>,
}

/// A kind of file the tools read or write, told by its extension.
///
/// The paths come from a model, which can be mistaken or misled by what it has read. Holding
/// each tool to its own kinds is what keeps a report off a shell profile, and a degree tool
/// from being asked to read a key file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A rendered report or graph.
    Html,
    /// A degree, or a report JSON holding one.
    Degree,
}

impl FileKind {
    /// The extensions of this kind, lower-case.
    const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Html => &["html", "htm"],
            Self::Degree => &["yaml", "yml", "json"],
        }
    }

    /// The extensions as a message lists them: ".yaml, .yml or .json".
    const fn listed(self) -> &'static str {
        match self {
            Self::Html => ".html or .htm",
            Self::Degree => ".yaml, .yml or .json",
        }
    }

    /// Whether `path` ends in one of this kind's extensions, ignoring case.
    fn matches(self, path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| self.extensions().iter().any(|x| e.eq_ignore_ascii_case(x)))
    }
}

/// Why [`write_output`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRefusal {
    /// [`error_code::BAD_ARGUMENTS`] when the file exists or is of the wrong kind (the
    /// caller's to decide), [`error_code::WRITE_FAILED`] when a directory or the file could
    /// not be written.
    pub code: &'static str,
    /// What happened, naming the path.
    pub message: String,
}

impl WriteRefusal {
    /// A refusal of the arguments: the caller can put it right by passing others.
    pub(crate) fn bad_arguments(message: impl Into<String>) -> Self {
        Self {
            code: error_code::BAD_ARGUMENTS,
            message: message.into(),
        }
    }

    /// The write itself failed.
    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self {
            code: error_code::WRITE_FAILED,
            message: message.into(),
        }
    }

    /// `path` is taken, and the caller did not ask to replace it.
    pub(crate) fn exists(path: impl std::fmt::Display) -> Self {
        Self::bad_arguments(format!(
            "{path} already exists; pass overwrite=true to replace it"
        ))
    }

    /// The failure payload, coded by cause.
    #[must_use]
    pub fn to_json(&self) -> String {
        coded_error(self.code, &self.message).to_string()
    }
}

/// Write a tool's output to `path`, refusing to replace an existing file unless asked.
///
/// The rules every tool that writes follows: only its own `kind` of file, and a file that
/// exists is not replaced unless the caller passed `overwrite=true`, so a mistyped path
/// cannot destroy something. Parent directories are created.
///
/// # Errors
/// A [`WriteRefusal`] naming the path when it is not of `kind`, when it exists and
/// `overwrite` is false, or when a directory or the file cannot be written.
pub fn write_output(
    path: &str,
    content: &str,
    overwrite: bool,
    kind: FileKind,
) -> Result<(), WriteRefusal> {
    let target = Path::new(path);
    if !kind.matches(target) {
        return Err(WriteRefusal::bad_arguments(format!(
            "{path} is not a file this tool writes: give a path ending in {}",
            kind.listed()
        )));
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            WriteRefusal::failed(format!("cannot create {}: {e}", parent.display()))
        })?;
    }
    if overwrite {
        // Writing follows a link, so the file it leads to must be of `kind` as well.
        let is_link = std::fs::symlink_metadata(target).is_ok_and(|m| m.is_symlink());
        if is_link && !std::fs::canonicalize(target).is_ok_and(|real| kind.matches(&real)) {
            return Err(WriteRefusal::bad_arguments(format!(
                "{path} is a link to something other than a {} file; give another path",
                kind.listed()
            )));
        }
        return std::fs::write(target, content)
            .map_err(|e| WriteRefusal::failed(format!("cannot write {path}: {e}")));
    }
    // `create_new` rather than a check and then a write: nothing can take the name between
    // the two, and a link standing there, dangling or not, counts as taken.
    std::fs::File::create_new(target)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => WriteRefusal::exists(path),
            _ => WriteRefusal::failed(format!("cannot write {path}: {e}")),
        })
}

/// A tool's output, returned inline or written to `path`: `(inline, written_path)`, with
/// exactly one of the two set.
///
/// # Errors
/// [`write_output`]'s refusal.
pub fn deliver_output(
    content: String,
    path: Option<&str>,
    overwrite: bool,
    kind: FileKind,
) -> Result<(Option<String>, Option<String>), WriteRefusal> {
    match path {
        Some(path) => {
            write_output(path, &content, overwrite, kind).map(|()| (None, Some(path.to_string())))
        }
        None => Ok((Some(content), None)),
    }
}

/// The largest degree file read, in bytes: 16 MiB.
///
/// Several times the largest real degree or report JSON, which are a few MB, and small
/// enough that parsing one cannot exhaust the machine.
const MAX_DEGREE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Read a degree file named by a tool's `path` argument.
///
/// Only a degree: a regular file ending in `.yaml`, `.yml` or `.json`, of at most
/// 16 MiB. The tools that take a `path` are marked read-only, so a client may run them
/// unasked, and a file they cannot parse is quoted in the error.
///
/// # Errors
/// A failure payload naming the path, coded [`error_code::SOURCE_NOT_FOUND`] when there is
/// no such file and [`error_code::BAD_ARGUMENTS`] when it is not one this reads.
pub fn read_degree_file(path: &str) -> Result<String, String> {
    let payload = |code: Option<&str>, why: &dyn std::fmt::Display| {
        let mut payload = serde_json::json!({
            "error": format!("cannot read degree file {path}: {why}"),
            "path": path,
        });
        if let Some(code) = code {
            payload["code"] = code.into();
        }
        payload.to_string()
    };
    let refused = |why: &str| payload(Some(error_code::BAD_ARGUMENTS), &why);
    let failed = |e: std::io::Error| {
        let missing = e.kind() == std::io::ErrorKind::NotFound;
        payload(missing.then_some(error_code::SOURCE_NOT_FOUND), &e)
    };
    let wrong_kind = || {
        refused(&format!(
            "a degree file ends in {}",
            FileKind::Degree.listed()
        ))
    };

    // By name first, so nothing is said about whether a file of another kind exists; then
    // by the file a link leads to, which is the one that would be read.
    if !FileKind::Degree.matches(Path::new(path)) {
        return Err(wrong_kind());
    }
    let file = std::fs::canonicalize(path).map_err(failed)?;
    if !FileKind::Degree.matches(&file) {
        return Err(wrong_kind());
    }
    // Before opening it: opening a pipe would wait for a writer.
    if !std::fs::metadata(&file).map_err(failed)?.is_file() {
        return Err(refused("it is not a regular file"));
    }
    let mut bytes = Vec::new();
    // One byte past the limit is enough to know it is over, however large the file is, or
    // grows to while it is read.
    std::fs::File::open(&file)
        .and_then(|f| f.take(MAX_DEGREE_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_DEGREE_FILE_BYTES {
        return Err(refused(&format!(
            "it is larger than {} MiB, far more than any degree",
            MAX_DEGREE_FILE_BYTES / (1024 * 1024)
        )));
    }
    String::from_utf8(bytes).map_err(|_| refused("it is not UTF-8 text"))
}

/// Characters of one source line a context window shows. A degree's own lines fit; a file
/// kept on one long line does not come back whole.
const MAX_CONTEXT_LINE_CHARS: usize = 120;

/// Render a ±3-line context window around a 1-indexed `line` in `yaml`.
///
/// A caret points at `column` under the offending line. Used to give
/// `validate_degree` (and any future tool that surfaces parse errors) an
/// editor-style snippet that pins down which YAML statement broke.
///
/// Lines are 1-indexed to match `serde_yaml::Location`; the function clamps
/// to `[1, total_lines]` so an out-of-range location still emits a valid
/// window. Returns an empty string when `yaml` is empty.
#[must_use]
pub fn format_yaml_context(yaml: &str, line: usize, column: usize) -> String {
    use std::fmt::Write as _;

    if yaml.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = yaml.lines().collect();
    let total = lines.len();
    if total == 0 {
        return String::new();
    }
    let target = line.clamp(1, total);
    let start = target.saturating_sub(3).max(1);
    let end = (target + 3).min(total);

    // Pad the line-number column to the widest number we'll print so the
    // caret-column alignment is preserved regardless of digit count.
    let gutter_width = end.to_string().len();

    let mut out = String::new();
    for (idx, content) in lines.iter().enumerate().take(end).skip(start - 1) {
        let n = idx + 1;
        if n == target {
            // Build the caret line: same gutter padding + ": " + spaces up
            // to the column + a caret. Column is 1-indexed; column 0 is
            // treated as 1 so we never produce a negative offset.
            let (shown, caret_col) = window_around(content, column.max(1) - 1);
            let _ = writeln!(out, "{n:>gutter_width$}: {shown}");
            let pad = " ".repeat(gutter_width + 2 + caret_col);
            out.push_str(&pad);
            out.push_str("^ here\n");
        } else {
            let shown = clip_end(content, MAX_CONTEXT_LINE_CHARS);
            let _ = writeln!(out, "{n:>gutter_width$}: {shown}");
        }
    }
    out
}

/// The part of `line` to show around the 0-indexed `column`, and where the column falls in it.
///
/// A line that fits is shown whole. A longer one is shown from two thirds of a window before
/// the column, with an ellipsis for each end cut off.
fn window_around(line: &str, column: usize) -> (String, usize) {
    let length = line.chars().count();
    let column = column.min(length);
    if length <= MAX_CONTEXT_LINE_CHARS {
        return (line.to_string(), column);
    }
    let skipped = column.saturating_sub(MAX_CONTEXT_LINE_CHARS * 2 / 3);
    let rest: String = line.chars().skip(skipped).collect();
    let shown = clip_end(&rest, MAX_CONTEXT_LINE_CHARS);
    if skipped == 0 {
        (shown, column)
    } else {
        (format!("…{shown}"), column - skipped + 1)
    }
}

#[cfg(test)]
mod tests {
    /// The source kind decides whether a stored run is read; every shape of source is
    /// classified once, here.
    #[test]
    fn stored_reference_names_only_a_non_blank_stored_program() {
        let args =
            |degree: Option<&str>, content: Option<&str>, path: Option<&str>| DegreeSourceArgs {
                degree: degree.map(str::to_string),
                content: content.map(str::to_string),
                path: path.map(str::to_string),
            };
        let cases = [
            (args(Some("prog:1|x"), None, None), Some("prog:1|x")),
            (args(Some("  prog:1|x "), None, None), Some("prog:1|x")),
            (args(Some("degree-id"), None, None), Some("degree-id")),
            (args(Some("sample:csu"), None, None), None),
            (args(Some(" cache:00ff"), None, None), None),
            (args(Some("   "), None, None), None),
            (args(None, Some("degree: {}"), None), None),
            (args(None, None, Some("a.yaml")), None),
            (args(Some("prog:1"), Some("degree: {}"), None), None),
        ];
        for (source, want) in &cases {
            assert_eq!(source.stored_reference(), *want, "{source:?}");
        }
        assert_eq!(
            ReferenceKind::of(" sample:csu "),
            ReferenceKind::Sample("csu")
        );
        assert_eq!(
            ReferenceKind::of("cache:00ff"),
            ReferenceKind::Cache("cache:00ff")
        );
        assert_eq!(
            ReferenceKind::of(" prog:1 "),
            ReferenceKind::Stored("prog:1")
        );
        assert!(
            args(Some("   "), None, None)
                .into_source()
                .unwrap_err()
                .contains("blank"),
            "a blank degree is refused, not sent to the database"
        );
    }

    use super::*;
    use crate::core::degree::audit::PrerequisiteShareLimits;

    fn args(degree: Option<&str>, content: Option<&str>, path: Option<&str>) -> DegreeSourceArgs {
        DegreeSourceArgs {
            degree: degree.map(str::to_string),
            content: content.map(str::to_string),
            path: path.map(str::to_string),
        }
    }

    #[test]
    fn at_prefixed_content_is_refused_and_pointed_at_path() {
        // A leading `@` means the caller mistook content for an at-path reference — fail
        // fast with a directive error instead of stalling the YAML parser.
        let err = args(None, Some("@/path/to/degree.yaml"), None)
            .into_source()
            .expect_err("@-prefixed content must be rejected");
        assert!(err.contains("path") && err.contains('@'), "{err}");
        assert!(args(None, Some("   @foo"), None).into_source().is_err());
    }

    #[test]
    fn exactly_one_source_is_required() {
        let none = args(None, None, None).into_source().unwrap_err();
        assert!(none.contains("exactly one of"), "{none}");
        let several = args(Some("sample:csu"), None, Some("/tmp/x.yaml"))
            .into_source()
            .unwrap_err();
        assert!(several.contains("not several"), "{several}");
    }

    #[test]
    fn each_field_resolves_to_its_own_kind_of_source() {
        assert_eq!(
            args(None, Some("degree:\n  id: x\n"), None).into_source(),
            Ok(DegreeSource::Content("degree:\n  id: x\n".into()))
        );
        assert_eq!(
            args(None, None, Some("/tmp/x.yaml")).into_source(),
            Ok(DegreeSource::Path("/tmp/x.yaml".into()))
        );
        assert_eq!(
            args(Some("prog:1"), None, None).into_source(),
            Ok(DegreeSource::Reference("prog:1".into()))
        );
    }

    #[test]
    fn the_source_fields_sit_at_the_top_level_of_a_flattened_request() {
        #[derive(Deserialize, schemars::JsonSchema)]
        struct Probe {
            #[serde(flatten)]
            source: DegreeSourceArgs,
            other: Option<i32>,
        }
        let schema = serde_json::to_value(schemars::schema_for!(Probe)).expect("schema");
        for field in ["degree", "content", "path", "other"] {
            assert!(
                schema["properties"].get(field).is_some(),
                "{field} not top-level: {schema}"
            );
        }
        let probe: Probe =
            serde_json::from_value(serde_json::json!({"degree": "sample:csu", "other": 3}))
                .expect("decodes");
        assert_eq!(probe.source.degree.as_deref(), Some("sample:csu"));
        assert_eq!(probe.other, Some(3));
    }

    #[test]
    fn test_format_yaml_context_includes_caret_and_surrounding_lines() {
        let yaml = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        // Line 4, column 3 → "four", caret should sit under the 'u'.
        let ctx = format_yaml_context(yaml, 4, 3);
        assert!(ctx.contains("four"), "context must include offending line");
        assert!(ctx.contains("^ here"));
        // ±3 lines means we should see lines 1..=7 (clamped to total).
        assert!(ctx.contains("one"));
        assert!(ctx.contains("seven"));
    }

    #[test]
    fn test_format_yaml_context_clamps_to_file_bounds() {
        let yaml = "first\nsecond\nthird\n";
        // Line 99 is well past EOF — should clamp to the last line.
        let ctx = format_yaml_context(yaml, 99, 1);
        assert!(ctx.contains("third"));
        assert!(ctx.contains("^ here"));
    }

    #[test]
    fn test_format_yaml_context_returns_empty_for_empty_input() {
        assert_eq!(format_yaml_context("", 1, 1), "");
    }

    #[test]
    fn test_format_yaml_context_caret_aligns_with_column() {
        // Use a known-width gutter (single-digit line numbers) so we can
        // count the caret offset precisely. Line 3 column 5 means the caret
        // should sit 4 spaces past the ": " separator (column-1 spaces).
        let yaml = "alpha\nbeta\ngamma-x\ndelta\nepsilon\n";
        let ctx = format_yaml_context(yaml, 3, 5);
        // Find the caret line and check its leading spaces.
        let caret_line = ctx
            .lines()
            .find(|l| l.contains("^ here"))
            .expect("caret line must exist");
        // Gutter is "3: " (3 chars), then 4 spaces to reach column 5.
        // So the caret sits at index 3 + 4 = 7.
        let caret_pos = caret_line.find('^').expect("caret present");
        assert_eq!(caret_pos, 7, "caret offset mismatch in: {caret_line:?}");
    }

    #[test]
    fn test_write_output_refuses_codes_and_replaces_on_request() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("a/b.html");
        let path = path.to_str().unwrap();
        let write =
            |path: &str, text: &str, overwrite| write_output(path, text, overwrite, FileKind::Html);

        assert_eq!(write(path, "one", false), Ok(()), "creates parents");
        let refused = write(path, "two", false).unwrap_err();
        assert_eq!(refused.code, error_code::BAD_ARGUMENTS);
        assert!(
            refused.message.contains("overwrite=true"),
            "{}",
            refused.message
        );
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "one",
            "refusal wrote nothing"
        );

        assert_eq!(write(path, "two", true), Ok(()));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "two");

        // A parent that is a file cannot be created: an I/O failure, not a bad argument.
        assert_eq!(
            write(&format!("{path}/c.html"), "x", false)
                .unwrap_err()
                .code,
            error_code::WRITE_FAILED
        );
    }

    #[test]
    fn a_tool_writes_only_its_own_kind_of_file_even_with_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, kind, allowed) in [
            ("r.html", FileKind::Html, true),
            ("r.HTM", FileKind::Html, true),
            ("d.yaml", FileKind::Degree, true),
            ("d.yml", FileKind::Degree, true),
            ("d.json", FileKind::Degree, true),
            ("d.yaml", FileKind::Html, false),
            ("r.html", FileKind::Degree, false),
            (".bashrc", FileKind::Html, false),
            ("html", FileKind::Html, false),
            ("run.sh", FileKind::Degree, false),
        ] {
            let path = dir.path().join(name);
            let was_there = path.exists();
            let wrote = write_output(path.to_str().unwrap(), "text", true, kind);
            assert_eq!(wrote.is_ok(), allowed, "{name} as {kind:?}: {wrote:?}");
            if let Err(refusal) = wrote {
                assert_eq!(refusal.code, error_code::BAD_ARGUMENTS);
                assert_eq!(path.exists(), was_there, "{name}: refused, yet created");
            }
        }
    }

    /// A link is never written through unasked, and never to another kind of file: the name
    /// the caller gave says nothing about what stands behind it.
    #[cfg(unix)]
    #[test]
    fn a_link_does_not_lead_a_write_somewhere_else() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = |name: &str| dir.path().join(name);
        let link = |to: &str, from: &str| {
            std::os::unix::fs::symlink(target(to), target(from)).expect("symlink");
            target(from).to_str().unwrap().to_string()
        };
        std::fs::write(target("profile"), "mine").unwrap();
        std::fs::write(target("old.html"), "mine").unwrap();

        let dangling = link("nothing-yet", "dangling.html");
        for overwrite in [false, true] {
            let refused = write_output(&dangling, "x", overwrite, FileKind::Html).unwrap_err();
            assert_eq!(refused.code, error_code::BAD_ARGUMENTS, "{overwrite}");
            assert!(!target("nothing-yet").exists(), "written through the link");
        }

        let elsewhere = link("profile", "profile.html");
        assert!(write_output(&elsewhere, "x", true, FileKind::Html).is_err());
        assert_eq!(std::fs::read_to_string(target("profile")).unwrap(), "mine");

        // A link to another report is an ordinary existing file.
        let report = link("old.html", "latest.html");
        assert!(write_output(&report, "x", false, FileKind::Html).is_err());
        assert_eq!(write_output(&report, "x", true, FileKind::Html), Ok(()));
        assert_eq!(std::fs::read_to_string(target("old.html")).unwrap(), "x");
    }

    #[test]
    fn test_deliver_output_is_inline_or_written_never_both() {
        assert_eq!(
            deliver_output("body".into(), None, false, FileKind::Html),
            Ok((Some("body".into()), None))
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("out.html");
        let path = path.to_str().unwrap();
        assert_eq!(
            deliver_output("body".into(), Some(path), true, FileKind::Html),
            Ok((None, Some(path.to_string())))
        );
    }

    /// The code and message [`read_degree_file`] refuses `path` with.
    fn read_refusal(path: &Path) -> (Option<String>, String) {
        let refusal: serde_json::Value =
            serde_json::from_str(&read_degree_file(path.to_str().unwrap()).unwrap_err()).unwrap();
        (
            refusal["code"].as_str().map(str::to_string),
            refusal["error"].as_str().unwrap().to_string(),
        )
    }

    #[test]
    fn test_read_degree_file_reads_or_says_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["a.yaml", "a.yml", "a.JSON"] {
            let path = dir.path().join(name);
            std::fs::write(&path, "degree: {}\n").unwrap();
            assert_eq!(
                read_degree_file(path.to_str().unwrap()).unwrap(),
                "degree: {}\n"
            );
        }

        let (code, error) = read_refusal(Path::new("/nonexistent/nu/x.yaml"));
        assert_eq!(code.as_deref(), Some(error_code::SOURCE_NOT_FOUND));
        assert!(error.contains("/nonexistent/nu/x.yaml"), "{error}");
    }

    #[test]
    fn a_file_that_is_no_degree_is_refused_without_its_contents() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = dir.path().join("id_rsa");
        std::fs::write(&secret, "PRIVATE").unwrap();
        let folder = dir.path().join("folder.yaml");
        std::fs::create_dir(&folder).unwrap();
        // Sparse: over the limit without writing 16 MiB.
        let huge = dir.path().join("huge.yaml");
        std::fs::File::create(&huge)
            .and_then(|f| f.set_len(MAX_DEGREE_FILE_BYTES + 1))
            .unwrap();
        let mut cases = vec![
            (secret, ".yaml, .yml or .json"),
            (folder, "regular file"),
            (huge, "16 MiB"),
        ];
        #[cfg(unix)]
        {
            let link = dir.path().join("link.yaml");
            std::os::unix::fs::symlink(dir.path().join("id_rsa"), &link).unwrap();
            cases.push((link, ".yaml, .yml or .json"));
        }
        for (path, why) in cases {
            let (code, error) = read_refusal(&path);
            assert_eq!(code.as_deref(), Some(error_code::BAD_ARGUMENTS), "{error}");
            assert!(error.contains(why), "{error}");
            assert!(!error.contains("PRIVATE"), "{error}");
        }
        // Another kind of file gets the same answer whether or not it is there.
        let (code, _) = read_refusal(&dir.path().join("absent"));
        assert_eq!(code.as_deref(), Some(error_code::BAD_ARGUMENTS));
    }

    /// Whatever the text and whichever tool parses it, the error does not carry it back.
    #[test]
    fn a_text_that_is_no_degree_is_not_repeated_in_the_error() {
        use crate::mcp::tools::{
            analyze, audit, convert, course_detail, match_courses, trim, validate,
        };
        let filler = "lorem ipsum ".repeat(200);
        for text in [
            // One plain scalar over many lines, which the parser quotes whole. The last is
            // past the few lines of context shown around the first.
            format!("root x 0 0 {filler}\n{}THE-END\n", "next line\n".repeat(5)),
            // A value of the wrong type.
            format!("degree: \"{filler} THE-END\"\n"),
            format!("{{\"degree\": \"{filler} THE-END\"}}"),
            // A long key, which the parser gives unquoted as the path to the value.
            format!(
                "courses:\n  {} THE-END mid {}:\n    credits: [1]\n",
                "k".repeat(500),
                "k".repeat(500)
            ),
        ] {
            let outputs = [
                validate::execute_json(&text, false, true),
                audit::execute_json(&text, None, true, PrerequisiteShareLimits::default()),
                analyze::execute_json(&text, &analyze::AnalyzeOptions::default()),
                convert::execute_json(&text, &convert::ConvertOptions::default()),
                course_detail::execute_json(&text, "CS101", false, None),
                match_courses::execute_json(&text, vec!["CS:100+".into()], Vec::new()),
                trim::execute_json(&text, &[], &[], &trim::TrimOutput::default()),
            ];
            for output in outputs {
                let body: serde_json::Value = serde_json::from_str(&output).unwrap();
                let error = body["parse_error"]
                    .as_str()
                    .or_else(|| body["error"].as_str());
                assert!(
                    error.is_some_and(|e| e.contains('…')),
                    "not shortened: {output}"
                );
                assert!(!output.contains("THE-END"), "{output}");
            }
        }
    }

    #[test]
    fn quoted_values_are_shortened_and_the_rest_of_the_message_kept() {
        let long = "x".repeat(500);
        let short = "invalid type: string \"three\", expected f32 at line 4 column 9";
        assert_eq!(shorten_quotes(short), short, "nothing to shorten");
        assert_eq!(shorten_quotes("degree isn't a map"), "degree isn't a map");

        let cut = shorten_quotes(&format!("string \"{long}\", expected f32 at line 4"));
        let kept = "x".repeat(MAX_QUOTED_CHARS);
        assert_eq!(cut, format!("string \"{kept}…\", expected f32 at line 4"));
        // An escaped quote is part of the value, and does not end it early.
        let cut = shorten_quotes(&format!(r#"string "a\"{long}\"b", expected f32"#));
        assert!(cut.ends_with("…\", expected f32"), "{cut}");
        assert!(cut.len() < 130, "{cut}");
        // Backticks quote names; a value never closed runs to the end.
        assert!(
            shorten_quotes(&format!("unknown field `{long}`, expected `name`"))
                .ends_with("…`, expected `name`")
        );
        assert_eq!(
            shorten_quotes(&format!("found \"{long}")),
            format!("found \"{kept}…")
        );
        // Unquoted text is held by the limit on the whole message, which keeps its end.
        let cut = shorten_quotes(&format!("courses.{long}{long}: invalid type at line 4"));
        assert!(cut.chars().count() <= MAX_PARSE_ERROR_CHARS + 3, "{cut}");
        assert!(cut.ends_with("invalid type at line 4"), "{cut}");
    }

    #[test]
    fn a_long_line_is_windowed_around_the_column() {
        let line = format!("{}HERE{}", "a".repeat(300), "b".repeat(300));
        let context = format_yaml_context(&format!("{line}\nnext\n"), 1, 301);
        let mut shown = context.lines();
        let (text, caret) = (shown.next().unwrap(), shown.next().unwrap());
        assert!(text.chars().count() < MAX_CONTEXT_LINE_CHARS + 10, "{text}");
        let at = caret.chars().position(|c| c == '^').expect("caret");
        let under: String = text.chars().skip(at).take(4).collect();
        assert_eq!(under, "HERE", "{context}");

        // A column past the end of a line points at its end, not off to the right.
        let context = format_yaml_context("short\n", 1, 9_000);
        assert!(context.lines().all(|l| l.len() < 40), "{context}");
    }

    #[test]
    fn a_subject_is_major_minor_or_untold() {
        let program = |majors: &str| {
            crate::core::degree::parse_degree_auto(&format!(
                "degree: {{id: t, institution: T, name: T, total_credits: 3{majors}}}\n\
                 requirements: {{}}\ncourses: {{}}\n"
            ))
            .expect("parses")
            .0
        };
        let declared = program(", major_subjects: [CS, math]");
        for (key, want) in [
            ("CS101", Some(true)),
            ("MATH156", Some(true)),
            ("cs101", Some(true)),
            ("CSE101", Some(false)),
            ("101", None),
            ("CAPSTONE", None),
        ] {
            assert_eq!(in_major_subjects(key, &declared), want, "{key}");
        }
        assert_eq!(in_major_subjects("CS101", &program("")), None);
    }
}
