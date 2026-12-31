//! Shared "degree import" core.
//!
//! Loads a degree-first analysis report (or a plain unified degree) into the
//! normalized program tables (`programs`, `courses`, `program_courses`,
//! `program_requirements`) plus, when the input carries an `analysis` block, one
//! analysis run (`analysis_runs`, `analysis_course_metrics`, `analysis_plans`).
//!
//! The flow is split into a **pure builder** ([`build_import_plan`]) that turns a
//! report text into row structs without touching the database (used by
//! `--dry-run`), and an **async executor** ([`execute_import`]) that resolves the
//! institution, performs the existence/verified decision, and upserts the rows
//! (children first, the `programs` commit marker last).
//!
//! See `docs/database/programs-schema.sql` and the approved design plan for the
//! exact semantics this module follows.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::error::{DatabaseError, DatabaseResult};
use super::filters::QueryFilters;
use super::models::{
    StoredAnalysisCourseMetric, StoredAnalysisPlan, StoredAnalysisRun, StoredCourse, StoredProgram,
    StoredProgramCourse, StoredProgramRequirement,
};
use super::tables;
use super::DbClient;
use crate::core::degree::{parse_degree_auto, serialize_degree_json, to_unified_value};
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::models::{Course, DegreeProgram};
use crate::core::prerequisite_parser::parse_to_ast;

/// Stable sha256 content hash (lowercase hex).
///
/// Used for persisted hashes (`document_hash`, `run_key`, fingerprint program
/// keys) — `DefaultHasher` is intentionally avoided because it is not stable
/// across Rust versions.
#[must_use]
pub fn content_hash(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        // Writing hex into a String never fails.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

// --- safe numeric conversions for projecting model fields into DB rows ------
// Degree/Course credit fields are small `u32`/`usize` counts and `f64` metric
// stats; these helpers convert into the DB column widths (`i32`/`f32`/`i64`)
// without lossy-cast lints, saturating on the (practically unreachable)
// out-of-range case.

/// `u32` count → `i32`, saturating at `i32::MAX`.
fn u32_to_i32(v: u32) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// `usize` count → `i32`, saturating at `i32::MAX`.
fn usize_to_i32(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// JSON `i64` → `i32`, saturating into range.
fn i64_to_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// `u128` epoch-ms → `i64`, saturating at `i64::MAX`.
fn u128_to_i64(v: u128) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// JSON `f64` metric stat → `f32` (the DB column width). The narrowing is
/// intentional; metric means fit comfortably in `f32`.
#[allow(clippy::cast_possible_truncation)]
const fn f64_to_f32(v: f64) -> f32 {
    v as f32
}

/// Options controlling a single degree import.
//
// The four boolean flags (`force`/`replace`/`skip_existing`/`dry_run`) map
// 1:1 onto the CLI/MCP flags this options struct mirrors; folding them into an
// enum would obscure that direct correspondence and break callers that set them
// independently, so the `struct_excessive_bools` lint is allowed here by design.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Analysis-run variant label (default `"full"`). `full` is the canonical
    /// upload that writes the program projection; non-`full` only attaches a run.
    pub variant: String,
    /// Override the resolved institution unit id.
    pub unitid: Option<i32>,
    /// Override the institution name.
    pub institution: Option<String>,
    /// Override the CIP code. Not part of the `program_key`; written into the stored
    /// document.
    pub cip_code: Option<String>,
    /// Override the catalog year (part of the program identity).
    pub catalog_year: Option<String>,
    /// Override the degree id.
    pub degree_id: Option<String>,
    /// The date this version of the program was published (`YYYY-MM-DD`). When set it
    /// is appended to the `program_key` (`|v<date>`) and stored in
    /// `programs.version_date`, so dated revisions of one catalog year coexist. Validate
    /// with [`parse_version_date`].
    pub version_date: Option<String>,
    /// A non-US institution reference (`<country>:<slug>`, e.g.
    /// `ca:university-of-toronto`) that keys the program instead of an IPEDS unit id.
    /// Skips IPEDS name resolution. Mutually exclusive with [`Self::unitid`]; validate
    /// with [`parse_institution_ref`].
    pub institution_ref: Option<String>,
    /// Overwrite a verified program / skip confirmation.
    pub force: bool,
    /// Replace an existing (unverified) program.
    pub replace: bool,
    /// Skip the program entirely if it already exists.
    pub skip_existing: bool,
    /// Build the plan but write nothing.
    pub dry_run: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            variant: super::variants::FULL.to_string(),
            unitid: None,
            institution: None,
            cip_code: None,
            catalog_year: None,
            degree_id: None,
            version_date: None,
            institution_ref: None,
            force: false,
            replace: false,
            skip_existing: false,
            dry_run: false,
        }
    }
}

impl ImportOptions {
    /// Check the options that cannot be checked one flag at a time.
    ///
    /// # Errors
    /// Returns a message when `unitid` and `institution_ref` are both set, or when
    /// `version_date` / `institution_ref` is malformed.
    pub fn validate(&self) -> Result<(), String> {
        if self.unitid.is_some() && self.institution_ref.is_some() {
            return Err(
                "unitid and institution_ref are mutually exclusive: a program is keyed on an \
                 IPEDS unit id or on a non-US institution reference, not both"
                    .to_string(),
            );
        }
        if let Some(date) = &self.version_date {
            parse_version_date(date)?;
        }
        if let Some(r) = &self.institution_ref {
            parse_institution_ref(r)?;
        }
        Ok(())
    }
}

/// Validate a `--version-date` value: a real calendar date written `YYYY-MM-DD`.
///
/// Strict on the shape (zero-padded, ten characters) because the value becomes part of
/// the `program_key`: `2026-1-5` and `2026-01-05` must not name two programs.
///
/// # Errors
/// Returns a message naming the expected format when the value is not one.
pub fn parse_version_date(s: &str) -> Result<String, String> {
    let s = s.trim();
    // `%m`/`%d` also accept one digit, so the shape is checked by formatting back.
    let canonical = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .is_ok_and(|d| d.format("%Y-%m-%d").to_string() == s);
    if canonical {
        Ok(s.to_string())
    } else {
        Err(format!(
            "version_date must be a calendar date written YYYY-MM-DD, got \"{s}\""
        ))
    }
}

/// A validated non-US institution reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstitutionRef {
    /// The normalised reference — trimmed, country prefix lower-cased — e.g.
    /// `ca:university-of-toronto`.
    pub reference: String,
    /// The country code from its prefix, upper-cased, e.g. `CA`.
    pub country: String,
}

/// Validate an `--institution-ref` value: `<country>:<slug>`, e.g.
/// `ca:university-of-toronto`.
///
/// The prefix is a two- or three-letter country code (ISO 3166 alpha-2 or alpha-3) and
/// becomes `programs.country`, upper-cased. The slug must already be in the form
/// [`institution_slug`] produces — lowercase ASCII letters and digits, single `-` between
/// them — so a typed ref and one derived from a name cannot spell one school two ways,
/// and it cannot carry the `|` that separates `program_key` fields.
///
/// # Errors
/// Returns a message describing the expected shape when the value does not match it.
pub fn parse_institution_ref(s: &str) -> Result<InstitutionRef, String> {
    let s = s.trim();
    let bad = || {
        format!(
            "institution_ref must be <country>:<slug> with a 2-3 letter country code and a \
             slug of lowercase letters and digits joined by single '-' \
             (e.g. ca:university-of-toronto), got \"{s}\""
        )
    };
    let (country, slug) = s.split_once(':').ok_or_else(bad)?;
    let country_ok =
        (2..=3).contains(&country.len()) && country.chars().all(|c| c.is_ascii_alphabetic());
    let slug_ok = !slug.is_empty() && institution_slug(slug) == slug;
    if !(country_ok && slug_ok) {
        return Err(bad());
    }
    Ok(InstitutionRef {
        reference: format!("{}:{slug}", country.to_ascii_lowercase()),
        country: country.to_ascii_uppercase(),
    })
}

/// The non-US institution this import is keyed on, if any.
///
/// `opts.institution_ref` wins; an explicit `opts.unitid` overrides whatever the
/// document says; otherwise the document's own `degree.institution_ref` applies.
///
/// # Errors
/// Returns a message when the options or the document carry both a unit id and an
/// institution ref, or when the ref is malformed.
fn effective_institution_ref(
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
) -> Result<Option<InstitutionRef>, String> {
    opts.validate()?;
    if let Some(r) = &opts.institution_ref {
        return parse_institution_ref(r).map(Some);
    }
    if opts.unitid.is_some() {
        return Ok(None);
    }
    match (&degree.institution_ref, degree.unitid) {
        (Some(r), Some(u)) => Err(format!(
            "the degree document sets both unitid ({u}) and institution_ref (\"{r}\"); remove \
             one from the document, or override it with unitid / institution_ref \
             (CLI: --unitid / --institution-ref)"
        )),
        (Some(r), None) => parse_institution_ref(r).map(Some),
        (None, _) => Ok(None),
    }
}

/// Outcome class for one import.
#[derive(Debug, Clone)]
pub enum ImportResult {
    /// The program did not exist and was created.
    Created,
    /// The program existed and was overwritten.
    Updated,
    /// The program existed and was left untouched.
    Skipped,
    /// The program exists and overwriting requires explicit confirmation.
    /// Carries a human-readable reason.
    NeedsConfirmation(String),
    /// The institution name matched several institutions; the caller must pick
    /// one and re-run with an explicit `unitid`. Carries `(unitid, name)` pairs.
    InstitutionAmbiguous(Vec<(i32, String)>),
    /// The report or the import options could not be turned into a valid plan. Carries
    /// the errors.
    Rejected(Vec<String>),
}

impl ImportResult {
    /// Its name in the JSON answer. The command prints the same with spaces.
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Skipped => "skipped",
            Self::NeedsConfirmation(_) => "needs_confirmation",
            Self::InstitutionAmbiguous(_) => "institution_ambiguous",
            Self::Rejected(_) => "rejected",
        }
    }
}

/// The full result of one import (counts + diagnostics).
#[derive(Debug, Clone)]
pub struct ImportOutcome {
    /// The deterministic program key this import resolved to.
    pub program_key: String,
    /// What happened to the program.
    pub result: ImportResult,
    /// The resolved IPEDS unit id, when one was determined.
    pub resolved_unitid: Option<i32>,
    /// The non-US institution reference the program is keyed on, when it is one.
    pub institution_ref: Option<String>,
    /// The analysis-run variant label.
    pub variant: String,
    /// Institution name from the degree (raw), for display.
    pub institution: Option<String>,
    /// Plan variations enumerated/sampled by the uploaded analysis run, stored or not
    /// ([`Self::run_written`]); `None` when the upload carried no metrics (a degree-only
    /// upload).
    pub variations_run: Option<i32>,
    /// Plan sampling strategy used by the analysis run, if any.
    pub sample_type: Option<String>,
    /// Number of `courses` rows written.
    pub courses_written: usize,
    /// Number of `program_requirements` rows written.
    pub requirements_written: usize,
    /// Whether an `analysis_runs` row was written.
    pub run_written: bool,
    /// Number of `analysis_plans` rows written.
    pub plans_written: usize,
    /// Number of `analysis_course_metrics` rows written.
    pub course_metrics_written: usize,
    /// Warnings surfaced while parsing/converting the degree.
    pub conversion_warnings: Vec<String>,
    /// Informational messages about decisions taken.
    pub messages: Vec<String>,
}

/// A fully-built set of rows ready to write — produced without touching the DB.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    /// The program row. The executor decides whether to write it, by [`Self::is_full`] and
    /// what is stored already.
    pub program: StoredProgram,
    /// Whether the variant is the canonical `full` upload.
    pub is_full: bool,
    /// Shared course catalog rows.
    pub courses: Vec<StoredCourse>,
    /// Program↔course junction rows.
    pub program_courses: Vec<StoredProgramCourse>,
    /// Flattened requirement-tree rows.
    pub requirements: Vec<StoredProgramRequirement>,
    /// The analysis run, when the report carried an `analysis` block.
    pub run: Option<StoredAnalysisRun>,
    /// Per-course analysis metric rows.
    pub course_metrics: Vec<StoredAnalysisCourseMetric>,
    /// Selected-plan rows.
    pub plans: Vec<StoredAnalysisPlan>,
}

/// Normalize an institution name into a stable slug:
/// lowercase, trimmed, non-alphanumeric → `-`, collapsed dashes, no leading/
/// trailing dash.
#[must_use]
pub fn institution_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = true; // suppress leading dashes
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Compute the `institution_ref` (course-catalog partition key).
fn institution_ref(
    intl: Option<&InstitutionRef>,
    resolved_unitid: Option<i32>,
    institution: Option<&str>,
) -> String {
    if let Some(r) = intl {
        return r.reference.clone();
    }
    resolved_unitid.map_or_else(
        || institution.map_or_else(|| "unknown".to_string(), institution_slug),
        |u| u.to_string(),
    )
}

/// A fresh run identifier.
///
/// Random rather than derived: see the note at its use site in
/// [`build_analysis_run`]. 128 bits of `fastrand`, hex-encoded — collision is not a
/// practical concern at a few thousand runs, and unlike a content hash a collision here
/// cannot be caused by forgetting to hash a field.
fn new_run_id() -> String {
    format!(
        "run_{:032x}",
        u128::from(fastrand::u64(..)) << 64 | u128::from(fastrand::u64(..))
    )
}

/// The catalog year this import is for, as the course tables key on it.
///
/// Empty string rather than `None` when a degree carries no catalog year: the column is
/// `NOT NULL DEFAULT ''` because Postgres treats NULLs as distinct in a UNIQUE
/// constraint, which would let duplicate course rows through for the ~4% of the corpus
/// with no year. Derived the same way as [`program_key`] so the two never disagree.
fn catalog_year_of(degree: &crate::core::models::Degree, opts: &ImportOptions) -> String {
    opts.catalog_year
        .clone()
        .or_else(|| degree.catalog_year.clone())
        .unwrap_or_default()
}

/// The institution name this import reports and stores: the option wins over the
/// document, as for every other override.
fn display_institution(
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
) -> Option<String> {
    opts.institution
        .clone()
        .or_else(|| degree.institution.clone())
}

/// Compute the deterministic `program_key` for a degree.
///
/// - `prog:<ref>|<catalog_year>|<degree_type>|<degree_id or name>` for a non-US
///   institution (`intl`);
/// - `prog:<unitid>|<catalog_year>|<degree_type>|<degree_id or name>` when the unit id
///   resolved;
/// - `prog:<degree_id>|<catalog_year>` when it did not but the degree has an id;
/// - `fp:<sha256>` otherwise.
///
/// With a version date every form gains a `|v<YYYY-MM-DD>` suffix; without one the key
/// has no suffix, so undated rows keep theirs.
fn program_key(
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
    resolved_unitid: Option<i32>,
    intl: Option<&InstitutionRef>,
) -> String {
    let base = base_program_key(degree, opts, resolved_unitid, intl);
    match &opts.version_date {
        Some(date) => format!("{base}{VERSION_KEY_SEPARATOR}{}", date.trim()),
        None => base,
    }
}

/// Write the options that decide a program's identity into the degree itself, so the
/// stored `document` (and its hash) says what the row is keyed on.
///
/// Without this an override keyed the row while the document kept the file's value:
/// `--cip` never reached a pulled degree, and re-importing a stored document without
/// `--institution-ref` (or `--institution`) resolved the school by name and could produce
/// a second program. Only explicit options are written — a unit id found by name
/// resolution is not, and a ref the document already carries is left as written — since
/// either would change the hash of stored programs for no gain.
fn apply_identity_overrides(
    degree: &mut crate::core::models::Degree,
    opts: &ImportOptions,
    intl: Option<&InstitutionRef>,
) {
    if let Some(name) = &opts.institution {
        degree.institution = Some(name.clone());
    }
    if let Some(cip) = &opts.cip_code {
        degree.cip_code = Some(cip.clone());
    }
    if let Some(year) = &opts.catalog_year {
        degree.catalog_year = Some(year.clone());
    }
    if let Some(id) = &opts.degree_id {
        degree.id = Some(id.clone());
    }
    // A program is keyed on one of the two, so setting one clears the other. `intl` is
    // the parsed form of `opts.institution_ref` whenever that option is set.
    if let (Some(_), Some(r)) = (&opts.institution_ref, intl) {
        degree.institution_ref = Some(r.reference.clone());
        degree.unitid = None;
    } else if let Some(unitid) = opts.unitid {
        degree.unitid = Some(unitid);
        degree.institution_ref = None;
    }
}

/// A program's stored document and its hash — built one way for every writer.
///
/// `db import` and `db cip set`'s correction of stored programs ([`super::cips`]) both
/// store documents. A corrected program re-imports as unchanged only because both hash
/// the same thing, so neither may build the pair any other way.
///
/// # Errors
/// [`DatabaseError::ParseError`] when the program cannot be rebuilt or serialized.
pub(crate) fn document_and_hash(program: &DegreeProgram) -> DatabaseResult<(Value, String)> {
    let document = to_unified_value(program)
        .map_err(|e| DatabaseError::ParseError(format!("failed to build document: {e}")))?;
    let hash = content_hash(
        &serialize_degree_json(program, false)
            .map_err(|e| DatabaseError::ParseError(format!("failed to serialize degree: {e}")))?,
    );
    Ok((document, hash))
}

/// Replace the program's CIP with the confirmed one in force for its year, if any.
///
/// An explicit `--cip` is the caller saying what they want, so it wins; when it
/// disagrees with the registry the import says so rather than choosing silently.
fn apply_confirmed_cip(
    program: &mut DegreeProgram,
    opts: &ImportOptions,
    confirmed_cips: &[super::cips::ProgramCip],
    warnings: &mut Vec<String>,
) {
    let catalog = catalog_year_of(&program.degree, opts);
    let year = super::cips::program_year(Some(&catalog), opts.version_date.as_deref());
    let Some(row) = super::cips::resolve(confirmed_cips, year) else {
        return;
    };
    if year.is_none() {
        warnings.push(format!(
            "catalog year {catalog:?} has no year in it and there is no version date: used \
             the newest confirmed cip_code"
        ));
    }
    match opts.cip_code.as_deref().map(str::trim) {
        // A matching --cip is the same confirmation, recorded the same way, so the
        // document hashes as a plain re-import does.
        None => {
            super::cips::apply_confirmed(program, row);
            warnings.push(format!(
                "cip_code {} from program_cips ({})",
                row.cip_code, row.source
            ));
        }
        Some(cip) if cip == row.cip_code => super::cips::apply_confirmed(program, row),
        Some(cip) => warnings.push(format!(
            "the cip override {cip} (--cip / cip) replaces the confirmed cip_code {} ({}); the \
             next `db cip set` for this program will put the confirmed one back",
            row.cip_code, row.source
        )),
    }
}

/// What joins a version date onto a `program_key`: `<base>|v<YYYY-MM-DD>`.
pub const VERSION_KEY_SEPARATOR: &str = "|v";

/// [`program_key`] without the version-date suffix.
fn base_program_key(
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
    resolved_unitid: Option<i32>,
    intl: Option<&InstitutionRef>,
) -> String {
    let cat = catalog_year_of(degree, opts);
    let dtype = &degree.degree_type;
    let institution_part = intl
        .map(|r| r.reference.clone())
        .or_else(|| resolved_unitid.map(|u| u.to_string()));
    if let Some(inst) = institution_part {
        // The degree id (or its name) is part of the key, not decoration. Without it,
        // `unitid|cip|catalog_year|degree_type` collides for any two programs an
        // institution offers under one CIP in one year — three of Illinois State's AI
        // certificates shared a key, and 47 of 1,088 corpus degrees were lost to the
        // last writer. Worse than losing the row: each still got its own analysis run,
        // so runs ended up pointing at a `programs.document` describing a different
        // degree. Note the fingerprint tier below already hashed the name, which is a
        // fair hint this omission was an oversight rather than a decision.
        //
        // The CIP is deliberately not part of it (0.7.0). Three-quarters of stored CIPs
        // are guesses, and a program whose CIP is corrected must keep its identity: with
        // the CIP in the key, a correction re-imported as a second program and left the
        // first, with its runs, behind.
        let discriminator = opts
            .degree_id
            .clone()
            .or_else(|| degree.id.clone())
            .unwrap_or_else(|| degree.name.clone());
        format!("prog:{inst}|{cat}|{dtype}|{discriminator}")
    } else if let Some(id) = opts.degree_id.clone().or_else(|| degree.id.clone()) {
        format!("prog:{id}|{cat}")
    } else {
        let institution = degree.institution.clone().unwrap_or_default();
        let source_url = degree.source_url.clone().unwrap_or_default();
        let fp = [
            institution,
            degree.name.clone(),
            dtype.clone(),
            cat,
            source_url,
        ]
        .join("|");
        format!("fp:{}", content_hash(&fp))
    }
}

/// Derive the normalized `program_kind` from degree type, tags, and name.
fn derive_program_kind(degree: &crate::core::models::Degree) -> String {
    let haystack = format!(
        "{} {} {}",
        degree.degree_type.to_lowercase(),
        degree.name.to_lowercase(),
        degree
            .tags
            .as_ref()
            .map_or_default(|t| t.join(" ").to_lowercase())
    );
    for &kind in super::program_kinds::ALL {
        if haystack.contains(kind) {
            return kind.to_string();
        }
    }
    super::program_kinds::MAJOR.to_string()
}

/// Derive the primary `discipline` from the degree tags (first of ai/cs/ds/cy).
fn derive_discipline(degree: &crate::core::models::Degree) -> Option<String> {
    let tags = degree.tags.as_ref()?;
    let lower: Vec<String> = tags.iter().map(|t| t.to_lowercase()).collect();
    for disc in ["ai", "cs", "ds", "cy"] {
        if lower.iter().any(|t| t == disc) {
            return Some(disc.to_string());
        }
    }
    None
}

/// Pull the `mean` of a named metric stat block out of a metrics `Value`.
fn metric_mean(metrics: &Value, key: &str) -> Option<f32> {
    metrics
        .get(key)
        .and_then(|m| m.get("mean"))
        .and_then(Value::as_f64)
        .map(f64_to_f32)
}

/// Build the structured prerequisite tree for a course from its raw expression.
fn course_prereq_value(course: &Course) -> Option<Value> {
    let raw = course.prerequisites_raw.as_deref()?;
    let expr = parse_to_ast(raw)?;
    serde_json::to_value(&expr).ok()
}

/// Build a [`StoredCourse`] from a parsed [`Course`].
fn build_course(
    course: &Course,
    course_code: &str,
    institution_ref: &str,
    resolved_unitid: Option<i32>,
    catalog_year: &str,
    generation: i64,
) -> StoredCourse {
    let (credit_min, credit_max) = course.credit_range.as_ref().map_or((None, None), |r| {
        (Some(u32_to_i32(r.min)), Some(u32_to_i32(r.max)))
    });
    StoredCourse {
        id: None,
        institution_ref: institution_ref.to_string(),
        catalog_year: catalog_year.to_string(),
        unitid: resolved_unitid,
        course_code: course_code.to_string(),
        prefix: (!course.prefix.is_empty()).then(|| course.prefix.clone()),
        number: (!course.number.is_empty()).then(|| course.number.clone()),
        name: (!course.name.is_empty()).then(|| course.name.clone()),
        credit_hours: Some(course.credit_hours),
        credit_min,
        credit_max,
        prerequisites: course_prereq_value(course),
        prerequisites_raw: course.prerequisites_raw.clone(),
        gen_ed_attributes: course.gen_ed_attributes.clone(),
        cross_listed_as: course.cross_listed_as.clone(),
        tags: course.tags.clone(),
        generation,
        created_at: None,
        updated_at: None,
    }
}

/// Derive the requirement's effective double-count flag.
///
/// `exclude_used = true`  → no double counting (`Some(false)`).
/// `exclude_used = false` → double counting allowed (`Some(true)`).
/// unset → fall back to the program's global `allow_double_counting` default.
fn allow_double_count(req: &Requirement, program_default: Option<bool>) -> Option<bool> {
    match req.constraints.as_ref().and_then(|c| c.exclude_used) {
        Some(true) => Some(false),
        Some(false) => Some(true),
        None => program_default,
    }
}

/// Whether a `select` requirement is logically impossible (`count` exceeds the
/// known explicit pool size). Only an explicit `from.courses` list yields a
/// known pool; patterns/groups → unknown → not impossible.
fn requirement_is_impossible(req: &Requirement) -> bool {
    if req.req_type != RequirementType::Select {
        return false;
    }
    let Some(count) = req.count else {
        return false;
    };
    req.from
        .as_ref()
        .and_then(|f| f.courses.as_ref())
        .is_some_and(|pool| u64::from(count) > pool.len() as u64)
}

/// Map a [`RequirementType`] to its DB string.
const fn req_type_str(t: &RequirementType) -> &'static str {
    match t {
        RequirementType::All => "all",
        RequirementType::Select => "select",
        RequirementType::OneOf => "one_of",
    }
}

/// Per-program context threaded through the requirement-tree walk (the bits
/// that stay constant across every node).
struct ReqContext<'a> {
    program_key: &'a str,
    /// Program-level `allow_double_counting` default.
    program_default: Option<bool>,
    generation: i64,
}

/// The address of one requirement node in the flattened tree.
struct ReqAddress<'a> {
    req_path: &'a str,
    parent_path: Option<&'a str>,
    map_key: Option<&'a str>,
    option_id: Option<&'a str>,
    option_name: Option<&'a str>,
}

/// Build a single [`StoredProgramRequirement`] row from a [`Requirement`].
fn build_requirement_row(
    req: &Requirement,
    ctx: &ReqContext,
    addr: &ReqAddress,
) -> StoredProgramRequirement {
    let (credit_min, credit_max) = req.credit_range.as_ref().map_or((None, None), |r| {
        (Some(u32_to_i32(r.min)), Some(u32_to_i32(r.max)))
    });
    StoredProgramRequirement {
        id: None,
        program_key: ctx.program_key.to_string(),
        req_path: addr.req_path.to_string(),
        parent_path: addr.parent_path.map(str::to_string),
        map_key: addr.map_key.map(str::to_string),
        option_id: addr.option_id.map(str::to_string),
        option_name: addr.option_name.map(str::to_string),
        name: req.name.clone(),
        req_type: req_type_str(&req.req_type).to_string(),
        category: req.category.clone(),
        count: req.count.map(u32_to_i32),
        credits: req.credits.map(u32_to_i32),
        credit_min,
        credit_max,
        tags: req.tags.clone(),
        courses: req
            .courses
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok()),
        selection_spec: req.from.as_ref().and_then(|f| serde_json::to_value(f).ok()),
        req_constraints: req
            .constraints
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok()),
        is_impossible: requirement_is_impossible(req),
        allow_double_count: allow_double_count(req, ctx.program_default),
        external_requirement: req.external_requirement,
        external_credits: req.external_credits.map(u32_to_i32),
        external_note: req.external_note.clone(),
        generation: ctx.generation,
    }
}

/// Recursively flatten a requirement (and any `one_of` options) into rows.
fn flatten_requirement(
    req: &Requirement,
    ctx: &ReqContext,
    addr: &ReqAddress,
    out: &mut Vec<StoredProgramRequirement>,
) {
    out.push(build_requirement_row(req, ctx, addr));

    if req.req_type == RequirementType::OneOf {
        if let Some(options) = req.options.as_ref() {
            for option in options {
                for (j, nested) in option.requirements.iter().enumerate() {
                    let nested_path = format!("{}#{}#{j}", addr.req_path, option.id);
                    flatten_requirement(
                        nested,
                        ctx,
                        &ReqAddress {
                            req_path: &nested_path,
                            parent_path: Some(addr.req_path),
                            map_key: None,
                            option_id: Some(&option.id),
                            option_name: Some(&option.name),
                        },
                        out,
                    );
                }
            }
        }
    }
}

/// The rows of all requirements, in the order of their keys.
fn requirement_rows(
    program: &DegreeProgram,
    program_key: &str,
    generation: i64,
) -> Vec<StoredProgramRequirement> {
    let context = ReqContext {
        program_key,
        program_default: program.degree.allow_double_counting,
        generation,
    };
    let mut keys: Vec<&String> = program.requirements.keys().collect();
    keys.sort();
    let mut rows = Vec::new();
    for key in keys {
        let address = ReqAddress {
            req_path: key,
            parent_path: None,
            map_key: Some(key),
            option_id: None,
            option_name: None,
        };
        flatten_requirement(&program.requirements[key], &context, &address, &mut rows);
    }
    rows
}

/// Build the full set of rows for an import without touching the database.
///
/// `resolved_unitid` and `generation` are supplied by the executor (or a test).
/// `confirmed_cips` are the `program_cips` rows for its school and `degree_id`: the one
/// in force for its catalog year replaces the document's CIP, unless `--cip` was given,
/// which wins (with a warning when the two disagree).
///
/// # Errors
/// Returns [`DatabaseError::ParseError`] when the report text cannot be parsed
/// as a degree or serialized back to the canonical document.
// Its length is the field-by-field mapping of the program's row, which reads clearer here than
// behind a struct of nine arguments.
#[allow(clippy::too_many_lines)]
pub fn build_import_plan(
    report_text: &str,
    opts: &ImportOptions,
    resolved_unitid: Option<i32>,
    generation: i64,
    confirmed_cips: &[super::cips::ProgramCip],
) -> Result<(ImportPlan, Vec<String>), DatabaseError> {
    // (a) canonical degree (ignores analysis / metrics / selected_plans blocks)
    let (mut program, mut conversion_warnings) = parse_degree_auto(report_text)
        .map_err(|e| DatabaseError::ParseError(format!("failed to parse degree: {e}")))?;
    // (b) raw report value for the report-only blocks
    let raw: Value = serde_json::from_str(report_text).unwrap_or(Value::Null);

    let variant = opts.variant.clone();
    let is_full = variant.eq_ignore_ascii_case(super::variants::FULL);

    let intl =
        effective_institution_ref(&program.degree, opts).map_err(DatabaseError::IngestError)?;
    apply_identity_overrides(&mut program.degree, opts, intl.as_ref());
    apply_confirmed_cip(&mut program, opts, confirmed_cips, &mut conversion_warnings);
    let degree = &program.degree;
    // A non-US institution has no IPEDS unit id, whatever the caller resolved.
    let resolved_unitid = if intl.is_some() {
        None
    } else {
        resolved_unitid
    };
    let inst_ref = institution_ref(
        intl.as_ref(),
        resolved_unitid,
        degree.institution.as_deref(),
    );
    let program_key = program_key(degree, opts, resolved_unitid, intl.as_ref());
    let catalog_year = catalog_year_of(degree, opts);

    let (document, document_hash) = document_and_hash(&program)?;

    // ---- courses + program_courses --------------------------------------
    let mut courses = Vec::with_capacity(program.courses.len());
    let mut program_courses = Vec::with_capacity(program.courses.len());
    let mut course_keys: Vec<&String> = program.courses.keys().collect();
    course_keys.sort(); // deterministic order
    for key in &course_keys {
        let course = &program.courses[*key];
        courses.push(build_course(
            course,
            key,
            &inst_ref,
            resolved_unitid,
            &catalog_year,
            generation,
        ));
        program_courses.push(StoredProgramCourse {
            id: None,
            program_key: program_key.clone(),
            institution_ref: inst_ref.clone(),
            catalog_year: catalog_year.clone(),
            course_code: (*key).clone(),
            credit_hours_override: None,
            name_as_listed: None,
            grade_minimum: course.grade_minimum.clone(),
            generation,
        });
    }

    let requirements = requirement_rows(&program, &program_key, generation);
    let has_impossible = requirements.iter().any(|r| r.is_impossible);

    // ---- program row (always built; executor decides whether to write) --
    let stored_program = StoredProgram {
        id: None,
        program_key: program_key.clone(),
        // The overrides are already in `degree` (`apply_identity_overrides`).
        degree_id: degree.id.clone(),
        unitid: resolved_unitid,
        institution_ref: inst_ref,
        institution_raw: display_institution(degree, opts),
        cip_code: degree.cip_code.clone(),
        name: degree.name.clone(),
        degree_type: (!degree.degree_type.is_empty()).then(|| degree.degree_type.clone()),
        program_kind: Some(derive_program_kind(degree)),
        discipline: derive_discipline(degree),
        system_type: degree.system_type.clone(),
        tags: degree.tags.clone(),
        catalog_year: degree.catalog_year.clone(),
        source_url: degree.source_url.clone(),
        total_credits: degree.total_credits.map(u32_to_i32),
        upper_division_credits: degree.upper_division_credits.map(u32_to_i32),
        in_major_credits: degree.in_major_credits.map(u32_to_i32),
        gpa_minimum: degree.gpa_minimum,
        gpa_major: degree.gpa_major,
        grade_minimum: degree.grade_minimum.clone(),
        major_subjects: degree.major_subjects.clone(),
        allow_double_counting: degree.allow_double_counting,
        document: document.clone(),
        document_hash: document_hash.clone(),
        verified: false,
        institution_resolved: resolved_unitid.is_some(),
        has_impossible_requirements: has_impossible,
        version_date: opts.version_date.as_ref().map(|d| d.trim().to_string()),
        // Only a non-US program sends the column; a US one leaves it to the `'US'`
        // default, so imports keep working against a database without the column.
        country: intl.as_ref().map(|r| r.country.clone()),
        generation,
        created_at: None,
        updated_at: None,
    };

    // ---- analysis run + children (only when report has `analysis`) ------
    let analysis = raw.get("analysis").filter(|v| !v.is_null());
    let (run, course_metrics, plans) = analysis.map_or_else(
        || (None, Vec::new(), Vec::new()),
        |analysis| {
            let run = build_analysis_run(BuildRunArgs {
                analysis,
                program_key: &program_key,
                variant: &variant,
                is_full,
                document,
                document_hash,
                generation,
            });
            let course_metrics = build_course_metrics(&raw, &run.run_key, &program_key, generation);
            let plans = build_plans(&raw, &run.run_key, &program_key, generation);
            (Some(run), course_metrics, plans)
        },
    );

    let plan = ImportPlan {
        program: stored_program,
        is_full,
        courses,
        program_courses,
        requirements,
        run,
        course_metrics,
        plans,
    };
    Ok((plan, conversion_warnings))
}

/// Inputs for [`build_analysis_run`] (grouped so the builder stays under the
/// argument-count limit).
struct BuildRunArgs<'a> {
    analysis: &'a Value,
    program_key: &'a str,
    variant: &'a str,
    is_full: bool,
    /// The degree the run analyzed, and its hash.
    document: Value,
    document_hash: String,
    generation: i64,
}

/// The parameters an analysis ran under, as recorded in a report's `analysis.parameters`.
///
/// Every field is optional rather than defaulted: reports written before 2026-09-22
/// carry none of this, and "the report did not say" is a different fact from "the run
/// used the default". Conflating them would make an old run look reproducible when it
/// is not.
#[derive(Debug, Default)]
struct RunParams {
    calc_strategy: Option<String>,
    sampling_strategy: Option<String>,
    analyzer_version: Option<String>,
    max_plans: Option<i32>,
    random_seed: Option<String>,
    included_courses: Option<Vec<String>>,
    /// Derived: `ignore_duplicates` off means every combination was kept.
    full_run: Option<bool>,
}

impl RunParams {
    fn from_analysis(analysis: &Value) -> Self {
        let Some(p) = analysis.get("parameters") else {
            return Self::default();
        };
        let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
        Self {
            calc_strategy: text("calc_strategy"),
            sampling_strategy: text("sampling_strategy"),
            analyzer_version: text("analyzer_version"),
            max_plans: p.get("max_plans").and_then(Value::as_i64).map(i64_to_i32),
            // `as_u64` then stringify: the seed spans the whole u64 range and `as_i64`
            // returns None above i64::MAX, which is how it arrived NULL.
            random_seed: p
                .get("random_seed")
                .and_then(Value::as_u64)
                .map(|s| s.to_string()),
            included_courses: p
                .get("included_courses")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                }),
            full_run: p
                .get("ignore_duplicates")
                .and_then(Value::as_bool)
                .map(|dedup| !dedup),
        }
    }
}

/// Build the [`StoredAnalysisRun`] from a report's `analysis` block.
fn build_analysis_run(args: BuildRunArgs) -> StoredAnalysisRun {
    let BuildRunArgs {
        analysis,
        program_key,
        variant,
        is_full,
        document,
        document_hash,
        generation,
    } = args;

    let variations_run = analysis
        .get("variations_run")
        .and_then(Value::as_i64)
        .map(i64_to_i32);
    let sample_type = analysis
        .get("sample_type")
        .and_then(Value::as_str)
        .map(str::to_string);
    let degree_metrics = analysis.get("metrics").cloned();

    // A run of another variant analyzed another degree than the stored one, so it carries its own.
    let analyzed_document = (!is_full).then_some(document);

    let params = RunParams::from_analysis(analysis);

    // Identity is a random surrogate, not a hash of the inputs. A content hash as the
    // primary key fails *closed*: omit one field — `included_courses` was omitted for
    // months — and two genuinely different runs collide, and `run_key UNIQUE` destroys
    // one. The same hash kept as an advisory fingerprint fails *open*: the same mistake
    // leaves a duplicate row that can be seen and deleted. Given the omission is the
    // predictable error, it should cost a redundant row rather than a lost run.
    let run_key = new_run_id();

    let config_fingerprint = content_hash(&format!(
        "{program_key}|{document_hash}|{variant}|{}|{}|{}|{}|{}|{}|{}|{}",
        variations_run.map_or_default(|v| v.to_string()),
        sample_type.clone().unwrap_or_default(),
        params.calc_strategy.clone().unwrap_or_default(),
        params.sampling_strategy.clone().unwrap_or_default(),
        params.max_plans.map_or_default(|v| v.to_string()),
        params.full_run.map_or_default(|v| v.to_string()),
        params
            .included_courses
            .clone()
            .unwrap_or_default()
            .join(","),
        params.random_seed.clone().unwrap_or_default(),
    ));

    let (complexity_mean, delay_mean, credits_mean) =
        degree_metrics.as_ref().map_or((None, None, None), |m| {
            (
                metric_mean(m, "complexity"),
                metric_mean(m, "delay"),
                metric_mean(m, "credits"),
            )
        });

    StoredAnalysisRun {
        id: None,
        run_key,
        program_key: program_key.to_string(),
        analyzed_document_hash: document_hash,
        variant: variant.to_string(),
        trimmed: !is_full && variant.eq_ignore_ascii_case(super::variants::TRIMMED),
        analyzed_document,
        variations_run,
        sample_type,
        calc_strategy: params.calc_strategy,
        sampling_strategy: params.sampling_strategy,
        max_plans: params.max_plans,
        full_run: params.full_run,
        included_courses: params.included_courses,
        degree_metrics,
        complexity_mean,
        delay_mean,
        credits_mean,
        analyzer_version: params.analyzer_version,
        random_seed: params.random_seed,
        config_fingerprint: Some(config_fingerprint),
        backfilled_metrics: None,
        generation,
        created_at: None,
        updated_at: None,
    }
}

/// Build per-course metric rows from the raw report's `courses.*.metrics`.
fn build_course_metrics(
    raw: &Value,
    run_key: &str,
    program_key: &str,
    generation: i64,
) -> Vec<StoredAnalysisCourseMetric> {
    let Some(courses_obj) = raw.get("courses").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut metric_keys: Vec<&String> = courses_obj.keys().collect();
    metric_keys.sort();
    let mut out = Vec::new();
    for code in metric_keys {
        let Some(metrics) = courses_obj[code].get("metrics").filter(|v| !v.is_null()) else {
            continue;
        };
        let plan_count = metrics
            .get("plan_count")
            .and_then(Value::as_i64)
            .map(i64_to_i32);
        // Drop the redundant course_id before storing.
        let mut metrics_value = metrics.clone();
        if let Some(obj) = metrics_value.as_object_mut() {
            obj.remove("course_id");
        }
        out.push(StoredAnalysisCourseMetric {
            id: None,
            run_key: run_key.to_string(),
            program_key: program_key.to_string(),
            course_code: code.clone(),
            plan_count,
            complexity_mean: metric_mean(metrics, "complexity"),
            centrality_mean: metric_mean(metrics, "centrality"),
            delay_mean: metric_mean(metrics, "delay"),
            blocking_mean: metric_mean(metrics, "blocking"),
            chain_length_mean: metric_mean(metrics, "chain_length"),
            metrics: Some(metrics_value),
            generation,
        });
    }
    out
}

/// Build selected-plan rows from the raw report's `selected_plans[]`.
fn build_plans(
    raw: &Value,
    run_key: &str,
    program_key: &str,
    generation: i64,
) -> Vec<StoredAnalysisPlan> {
    let Some(selected) = raw.get("selected_plans").and_then(Value::as_array) else {
        return Vec::new();
    };
    selected
        .iter()
        .enumerate()
        .map(|(i, plan)| StoredAnalysisPlan {
            id: None,
            run_key: run_key.to_string(),
            program_key: program_key.to_string(),
            plan_index: usize_to_i32(i),
            category: plan
                .get("category")
                .and_then(Value::as_str)
                .map(str::to_string),
            terms_required: plan
                .get("terms_required")
                .and_then(Value::as_i64)
                .map(i64_to_i32),
            total_complexity: plan
                .get("total_complexity")
                .and_then(Value::as_f64)
                .map(f64_to_f32),
            longest_delay: plan
                .get("longest_delay")
                .and_then(Value::as_f64)
                .map(f64_to_f32),
            credits: plan.get("credits").and_then(Value::as_f64).map(f64_to_f32),
            course_count: plan
                .get("course_count")
                .and_then(Value::as_i64)
                .map(i64_to_i32),
            is_calc_ready: plan.get("is_calc_ready").and_then(Value::as_bool),
            critical_path: plan.get("critical_path").cloned(),
            schedule: plan.get("schedule").cloned(),
            generation,
        })
        .collect()
}

/// Current epoch time in milliseconds (the per-import `generation` stamp).
fn now_generation() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u128_to_i64(d.as_millis()))
}

/// Snapshot of an existing program's idempotency fields.
#[derive(Debug, serde::Deserialize)]
struct ExistingProgram {
    document_hash: String,
    verified: bool,
}

/// Resolve the institution → unit id.
///
/// Returns `Ok(Some(unitid))` on a confident resolution, `Ok(None)` when the
/// institution stays unresolved, and `Err(candidates)` when the name matched
/// several institutions (the caller must disambiguate).
async fn resolve_institution(
    client: &DbClient,
    opts: &ImportOptions,
    degree: &crate::core::models::Degree,
) -> DatabaseResult<Result<Option<i32>, Vec<(i32, String)>>> {
    if let Some(u) = opts.unitid {
        return Ok(Ok(Some(u)));
    }
    if let Some(u) = degree.unitid {
        return Ok(Ok(Some(u)));
    }
    let Some(name) = opts
        .institution
        .as_deref()
        .or(degree.institution.as_deref())
    else {
        return Ok(Ok(None));
    };
    let filters = QueryFilters::new().ilike("name", Some(name));
    let value = client
        .select(
            tables::INSTITUTIONS,
            "unitid,name,state",
            &filters,
            Some(10),
        )
        .await?;
    let rows = value.as_array().cloned().unwrap_or_default();
    let candidates: Vec<(i32, String)> = rows
        .iter()
        .filter_map(|r| {
            let u = i64_to_i32(r.get("unitid").and_then(Value::as_i64)?);
            let n = r
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some((u, n))
        })
        .collect();
    match candidates.len() {
        0 => Ok(Ok(None)),
        1 => Ok(Ok(Some(candidates[0].0))),
        _ => Ok(Err(candidates)),
    }
}

/// The outcome of an import stopped before anything was built or written.
fn blocked_outcome(
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
    program_key: String,
    result: ImportResult,
    messages: Vec<String>,
) -> ImportOutcome {
    ImportOutcome {
        program_key,
        result,
        resolved_unitid: None,
        institution_ref: None,
        variant: opts.variant.clone(),
        institution: display_institution(degree, opts),
        variations_run: None,
        sample_type: None,
        courses_written: 0,
        requirements_written: 0,
        run_written: false,
        plans_written: 0,
        course_metrics_written: 0,
        conversion_warnings: Vec::new(),
        messages,
    }
}

/// Import a degree report into the database.
///
/// Resolves the institution, computes the existence/verified decision, builds
/// the row plan, and (unless `dry_run`) upserts the rows — children first, the
/// `programs` commit marker last.
///
/// Domain results (skipped, needs-confirmation, ambiguous, rejected) are
/// returned as `Ok(ImportOutcome)`; only transport/parse failures are `Err`.
///
/// # Errors
/// Returns [`DatabaseError`] when a query/upsert fails or the report cannot be
/// parsed.
pub async fn execute_import(
    client: &DbClient,
    report_text: &str,
    opts: &ImportOptions,
) -> DatabaseResult<ImportOutcome> {
    // Parse once up front so we can resolve the institution before building.
    let (program, _warn) = parse_degree_auto(report_text)
        .map_err(|e| DatabaseError::ParseError(format!("failed to parse degree: {e}")))?;
    let degree = program.degree.clone();

    // 0. options the flags cannot check one at a time (unitid vs institution_ref, the
    //    version-date and ref formats), and the document's own institution_ref.
    let intl = match effective_institution_ref(&degree, opts) {
        Ok(intl) => intl,
        Err(e) => {
            return Ok(blocked_outcome(
                &degree,
                opts,
                String::new(),
                ImportResult::Rejected(vec![e]),
                Vec::new(),
            ));
        }
    };

    // 1. institution resolution — skipped for a non-US institution, which IPEDS does
    //    not list and so could only be mis-resolved by name.
    let resolution = if intl.is_some() {
        Ok(None)
    } else {
        resolve_institution(client, opts, &degree).await?
    };
    let resolved_unitid = match resolution {
        Ok(u) => u,
        Err(candidates) => {
            return Ok(blocked_outcome(
                &degree,
                opts,
                program_key(&degree, opts, None, None),
                ImportResult::InstitutionAmbiguous(candidates),
                vec!["institution name matched multiple institutions".to_string()],
            ));
        }
    };

    // 2. generation.
    let generation = now_generation();

    // 3. the program's confirmed CIPs, then the plan.
    let (confirmed_cips, registry_note) =
        confirmed_cips_for(client, &degree, opts, intl.as_ref(), resolved_unitid).await;
    let (mut plan, mut conversion_warnings) = build_import_plan(
        report_text,
        opts,
        resolved_unitid,
        generation,
        &confirmed_cips,
    )?;
    conversion_warnings.extend(registry_note);

    // 4. existence decision.
    let program_key = plan.program.program_key.clone();
    let existing = fetch_existing_program(client, &program_key).await?;
    let hash = &plan.program.document_hash;
    let mut decision = decide_existence(existing.as_ref(), hash, plan.is_full, opts);
    // Read before a run that will not be stored is dropped, so the outcome can still say
    // the upload had one.
    let (variations_run, sample_type) = plan
        .run
        .as_ref()
        .map_or((None, None), |r| (r.variations_run, r.sample_type.clone()));
    if !decision.write_run && plan.run.is_some() {
        plan.run = None;
        plan.plans.clear();
        plan.course_metrics.clear();
        decision
            .messages
            .push("the analysis run was not stored: it is of a different document".to_string());
    }

    // The course and requirement rows are written with the program and not without it, so a dry
    // run counts none for a program that stays as it is.
    let rows_of = |rows: usize| if decision.write_program { rows } else { 0 };
    let mut outcome = ImportOutcome {
        program_key,
        courses_written: rows_of(plan.courses.len()),
        requirements_written: rows_of(plan.requirements.len()),
        result: decision.result,
        resolved_unitid,
        institution_ref: intl.map(|r| r.reference),
        variant: opts.variant.clone(),
        institution: display_institution(&degree, opts),
        variations_run,
        sample_type,
        run_written: plan.run.is_some(),
        plans_written: plan.plans.len(),
        course_metrics_written: plan.course_metrics.len(),
        conversion_warnings,
        messages: decision.messages,
    };

    // 5. dry-run: report counts, write nothing.
    if opts.dry_run {
        outcome
            .messages
            .push("dry-run: nothing written".to_string());
        return Ok(outcome);
    }

    // 6. writes — children first, run-parents as commit markers, program last.
    write_import_plan(
        client,
        plan,
        decision.write_program,
        decision.write_minimal_program,
        &mut outcome,
    )
    .await?;

    Ok(outcome)
}

/// The `program_cips` rows for the program this import names, and a note when they
/// could not be read.
///
/// Fail-soft: a schema from before `program_cips`, or a failed read, imports
/// with the document's CIP and says so, rather than refusing the import.
async fn confirmed_cips_for(
    client: &DbClient,
    degree: &crate::core::models::Degree,
    opts: &ImportOptions,
    intl: Option<&InstitutionRef>,
    resolved_unitid: Option<i32>,
) -> (Vec<super::cips::ProgramCip>, Option<String>) {
    let Some(degree_id) = opts.degree_id.clone().or_else(|| degree.id.clone()) else {
        return (Vec::new(), None);
    };
    // `institution_ref` puts a non-US ref ahead of any unit id, as the plan does.
    let inst_ref = institution_ref(
        intl,
        resolved_unitid,
        display_institution(degree, opts).as_deref(),
    );
    match super::cips::fetch(client, &inst_ref, &degree_id).await {
        Ok(rows) => (rows, None),
        Err(e) => (
            Vec::new(),
            Some(format!(
                "confirmed CIPs not checked (program_cips could not be read: {e}); the \
                 document's cip_code is used"
            )),
        ),
    }
}

/// Fetch an existing program's idempotency snapshot, if any.
async fn fetch_existing_program(
    client: &DbClient,
    program_key: &str,
) -> DatabaseResult<Option<ExistingProgram>> {
    let filters = QueryFilters::new().eq("program_key", Some(program_key));
    let value = client
        .select(
            tables::PROGRAMS,
            "program_key,document_hash,verified,generation",
            &filters,
            Some(1),
        )
        .await?;
    Ok(value
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| serde_json::from_value(v.clone()).ok()))
}

/// The outcome of the existence/verified decision.
struct ExistenceDecision {
    result: ImportResult,
    /// Whether to upsert the canonical (full) programs row.
    write_program: bool,
    /// Whether to upsert a minimal flagged programs row (non-full, missing).
    write_minimal_program: bool,
    /// Whether to store the analysis run.
    write_run: bool,
    messages: Vec<String>,
}

/// Decide what to do with an existing program, and whether the run can be stored.
///
/// A run is always read beside the degree it analyzed. A non-full run carries that degree
/// itself, so it can be attached whatever the stored program says. A full run does not: it
/// is read beside `programs.document`, so it is stored only when that document is the one
/// it analyzed — written by this import, or already identical.
fn decide_existence(
    existing: Option<&ExistingProgram>,
    document_hash: &str,
    is_full: bool,
    opts: &ImportOptions,
) -> ExistenceDecision {
    let mut messages = Vec::new();
    let (result, write_program) = match existing {
        None => (ImportResult::Created, is_full),
        Some(_) if !is_full => {
            messages.push(format!(
                "attached the `{}` run; the stored program is left as it is",
                opts.variant
            ));
            (ImportResult::Skipped, false)
        }
        Some(_) if opts.skip_existing => {
            messages.push("program exists; --skip-existing set".to_string());
            (ImportResult::Skipped, false)
        }
        Some(e) if e.document_hash == document_hash => {
            messages.push("document unchanged; skipping program".to_string());
            (ImportResult::Skipped, false)
        }
        Some(e) if e.verified && !opts.force => (
            ImportResult::NeedsConfirmation(
                "verified program; pass --force to overwrite".to_string(),
            ),
            false,
        ),
        Some(_) if !opts.force && !opts.replace => (
            ImportResult::NeedsConfirmation(
                "program exists; pass --replace/--force to overwrite".to_string(),
            ),
            false,
        ),
        Some(_) => (ImportResult::Updated, true),
    };
    let write_run =
        !is_full || write_program || existing.is_some_and(|e| e.document_hash == document_hash);
    // For a non-full variant whose program is missing, write a minimal flagged
    // program row so the run isn't orphaned.
    let write_minimal_program = !is_full && existing.is_none();
    ExistenceDecision {
        result,
        write_program,
        write_minimal_program,
        write_run,
        messages,
    }
}

/// Upsert the plan's rows: children first, the analysis run after its children,
/// then the programs row as the commit marker. Says in `outcome` what is worth knowing of it.
async fn write_import_plan(
    client: &DbClient,
    plan: ImportPlan,
    write_program: bool,
    write_minimal_program: bool,
    outcome: &mut ImportOutcome,
) -> DatabaseResult<()> {
    // The program's courses and requirements, only with the program itself.
    if write_program {
        client
            .upsert_batch(
                tables::COURSES,
                plan.courses,
                // Must match the table's UNIQUE key exactly, catalog year included, or
                // PostgREST answers 42P10 — there is no constraint to conflict on.
                &["institution_ref", "catalog_year", "course_code"],
            )
            .await?;
        client
            .upsert_batch(
                tables::PROGRAM_COURSES,
                plan.program_courses,
                &["program_key", "course_code"],
            )
            .await?;
        client
            .upsert_batch(
                tables::PROGRAM_REQUIREMENTS,
                plan.requirements,
                &["program_key", "req_path"],
            )
            .await?;
    }

    // Analysis run + children (always allowed when present): children first.
    if let Some(run) = plan.run {
        if !plan.course_metrics.is_empty() {
            client
                .upsert_batch(
                    tables::ANALYSIS_COURSE_METRICS,
                    plan.course_metrics,
                    &["run_key", "course_code"],
                )
                .await?;
        }
        if !plan.plans.is_empty() {
            client
                .upsert_batch(
                    tables::ANALYSIS_PLANS,
                    plan.plans,
                    &["run_key", "plan_index"],
                )
                .await?;
        }
        client
            .upsert_batch(tables::ANALYSIS_RUNS, vec![run], &["run_key"])
            .await?;
    }

    // Program row (commit marker) LAST. Full canonical write, or a minimal
    // flagged row for a non-full variant whose program does not yet exist.
    let (key, generation) = (plan.program.program_key.clone(), plan.program.generation);
    if write_program || write_minimal_program {
        client
            .upsert_batch(tables::PROGRAMS, vec![plan.program], &["program_key"])
            .await?;
    }
    if write_program {
        if let Err(e) = remove_superseded_rows(client, &key, generation).await {
            outcome.messages.push(format!(
                "rows for courses or requirements the program no longer has could not be \
                 removed: {e}"
            ));
        }
    } else if write_minimal_program {
        outcome
            .messages
            .push("created minimal program row for non-full variant".to_string());
    }

    Ok(())
}

/// Delete the program's course and requirement rows from before `generation`: those the
/// new document no longer has, since every row it does have was just written.
async fn remove_superseded_rows(
    client: &DbClient,
    program_key: &str,
    generation: i64,
) -> DatabaseResult<()> {
    let superseded = QueryFilters::new()
        .eq("program_key", Some(program_key))
        .lte("generation", Some(generation - 1));
    for table in [tables::PROGRAM_COURSES, tables::PROGRAM_REQUIREMENTS] {
        client.delete_where(table, &superseded).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`super::build_import_plan`] for a program without a confirmed CIP.
    fn build_import_plan(
        report: &str,
        opts: &ImportOptions,
        unitid: Option<i32>,
        generation: i64,
    ) -> Result<(ImportPlan, Vec<String>), DatabaseError> {
        super::build_import_plan(report, opts, unitid, generation, &[])
    }

    fn opts() -> ImportOptions {
        ImportOptions::default()
    }

    /// A minimal full report with `one_of` options, analysis, course metrics, and
    /// `selected_plans` — exercises every builder path.
    fn sample_report() -> String {
        r#"{
            "degree": {
                "name": "Computer Science",
                "degree_type": "BS",
                "system_type": "semester",
                "institution": "Test University",
                "catalog_year": "2024-2025",
                "cip_code": "11.0701",
                "total_credits": 120,
                "tags": ["cs"]
            },
            "requirements": {
                "core": {
                    "type": "all",
                    "category": "major",
                    "courses": ["CS101", "CS201"]
                },
                "track": {
                    "type": "one_of",
                    "name": "Track",
                    "options": [
                        {
                            "id": "ai",
                            "name": "AI Track",
                            "requirements": [
                                {"type": "all", "courses": ["CS300"]},
                                {"type": "select", "count": 1, "from": {"courses": ["CS400", "CS401"]}}
                            ]
                        }
                    ]
                }
            },
            "courses": {
                "CS101": {"name": "Intro", "prefix": "CS", "number": "101", "credit_hours": 4.0},
                "CS201": {"name": "Data Structures", "prefix": "CS", "number": "201", "credit_hours": 4.0, "prerequisites": "CS101"},
                "CS300": {"name": "AI", "prefix": "CS", "number": "300", "credit_hours": 3.0},
                "CS400": {"name": "ML", "prefix": "CS", "number": "400", "credit_hours": 3.0},
                "CS401": {"name": "NLP", "prefix": "CS", "number": "401", "credit_hours": 3.0}
            },
            "analysis": {
                "metrics": {
                    "complexity": {"mean": 12.5},
                    "delay": {"mean": 3.0},
                    "credits": {"mean": 120.0}
                },
                "sample_type": "shuffled",
                "variations_run": 137
            },
            "selected_plans": [
                {"category": "Shortest Path", "course_count": 5, "credits": 120.0,
                 "critical_path": ["CS101", "CS201"], "is_calc_ready": false,
                 "longest_delay": 3, "schedule": [{"term": 1, "courses": ["CS101"], "credits": 4.0}],
                 "terms_required": 8, "total_complexity": 12}
            ]
        }"#
        .to_string()
    }

    #[test]
    fn test_program_key_unitid_tier() {
        let report = sample_report();
        let (plan, _) = build_import_plan(&report, &opts(), Some(167_358), 1).unwrap();
        let key = &plan.program.program_key;
        assert_eq!(key, "prog:167358|2024-2025|BS|Computer Science");
    }

    #[test]
    fn correcting_the_cip_keeps_the_program_key() {
        // The reason the CIP left the key (0.7.0): most CIPs are guesses, and fixing one
        // must update the program in place, not import a second program beside it.
        let guessed = key_of(&sample_report(), &opts(), Some(167_358));
        let corrected = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            ..opts()
        };
        let fixed = key_of(&sample_report(), &corrected, Some(167_358));
        assert_eq!(fixed.program_key, guessed.program_key);
        assert_eq!(fixed.cip_code.as_deref(), Some("11.0102"));
        let by_document = key_of(
            &sample_report().replace("11.0701", "11.0102"),
            &opts(),
            Some(167_358),
        );
        assert_eq!(by_document.program_key, guessed.program_key);
    }

    #[test]
    fn no_key_starts_with_its_rows_old_prefix() {
        // Mirrors the `program_key_has_no_cip` CHECK constraint: a key built now must
        // never start with the prefix its row's columns give under the pre-0.7.0 rule,
        // or the constraint would refuse a valid import. Covers a blank CIP and a blank
        // catalog year, which leave `||` in the old and new keys respectively.
        let no_year = sample_report().replace(r#""catalog_year": "2024-2025","#, "");
        let no_cip = sample_report().replace(r#""cip_code": "11.0701","#, "");
        let neither = no_year.replace(r#""cip_code": "11.0701","#, "");
        for (report, unitid, options) in [
            (sample_report(), Some(167_358), opts()),
            (no_year, Some(167_358), opts()),
            (no_cip.clone(), Some(167_358), opts()),
            (neither.clone(), Some(167_358), opts()),
            (sample_report(), None, intl("ca:university-of-toronto")),
            (neither, None, intl("ca:university-of-toronto")),
            (no_cip, Some(167_358), dated("2026-03-15")),
        ] {
            let p = key_of(&report, &options, unitid);
            let old_prefix = format!(
                "prog:{}|{}|{}|{}|",
                p.unitid
                    .map_or_else(|| p.institution_ref.clone(), |u| u.to_string()),
                p.cip_code.clone().unwrap_or_default(),
                p.catalog_year.clone().unwrap_or_default(),
                p.degree_type.clone().unwrap_or_default(),
            );
            assert!(
                !p.program_key.starts_with(&old_prefix),
                "{} starts with its old prefix {old_prefix}",
                p.program_key
            );
        }
    }

    #[test]
    fn identity_overrides_reach_the_stored_document() {
        let overridden = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            catalog_year: Some("2025-2026".to_string()),
            degree_id: Some("test-cs".to_string()),
            unitid: Some(167_358),
            ..opts()
        };
        let p = key_of(&sample_report(), &overridden, Some(167_358));
        let degree = &p.document["degree"];
        assert_eq!(degree["cip_code"], "11.0102");
        assert_eq!(degree["catalog_year"], "2025-2026");
        assert_eq!(degree["id"], "test-cs");
        assert_eq!(degree["unitid"], 167_358);
        // The hash covers the overridden document, so re-importing it unchanged matches.
        let stored = serde_json::to_string(&p.document).unwrap();
        assert_eq!(
            key_of(&stored, &opts(), Some(167_358)).document_hash,
            p.document_hash
        );
        // A unit id found by name resolution is not written: it would rehash every row.
        let resolved = key_of(&sample_report(), &opts(), Some(167_358));
        assert!(resolved.document["degree"].get("unitid").is_none());
    }

    #[test]
    fn an_institution_override_replaces_the_documents_other_key() {
        let with_unitid = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "Test University", "unitid": 167358,"#,
        );
        let p = key_of(&with_unitid, &intl("ca:university-of-toronto"), None);
        assert_eq!(
            p.document["degree"]["institution_ref"],
            "ca:university-of-toronto"
        );
        assert!(p.document["degree"].get("unitid").is_none());

        let with_ref = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "Test University", "institution_ref": "ca:university-of-toronto","#,
        );
        let by_unitid = ImportOptions {
            unitid: Some(167_358),
            ..opts()
        };
        let p = key_of(&with_ref, &by_unitid, Some(167_358));
        assert_eq!(p.document["degree"]["unitid"], 167_358);
        assert!(p.document["degree"].get("institution_ref").is_none());
    }

    #[test]
    fn an_institution_option_settles_a_document_that_sets_both() {
        let both = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "Test University", "unitid": 167358, "institution_ref": "ca:university-of-toronto","#,
        );
        assert!(
            build_import_plan(&both, &opts(), Some(167_358), 1).is_err(),
            "with no option the document is still refused"
        );
        let by_unitid = ImportOptions {
            unitid: Some(167_358),
            ..opts()
        };
        let p = key_of(&both, &by_unitid, Some(167_358));
        assert_eq!(p.program_key, "prog:167358|2024-2025|BS|Computer Science");
        assert!(p.document["degree"].get("institution_ref").is_none());
        let p = key_of(&both, &intl("ca:university-of-toronto"), None);
        assert_eq!(
            p.program_key,
            "prog:ca:university-of-toronto|2024-2025|BS|Computer Science"
        );
        assert!(p.document["degree"].get("unitid").is_none());
    }

    #[test]
    fn a_documents_own_institution_ref_is_stored_as_written() {
        // Only explicit options are written: normalising a document's own ref would
        // rehash every stored program that wrote it differently.
        let report = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "U of T", "institution_ref": "CA:university-of-toronto","#,
        );
        let p = key_of(&report, &opts(), None);
        assert!(p.program_key.starts_with("prog:ca:university-of-toronto|"));
        assert_eq!(
            p.document["degree"]["institution_ref"],
            "CA:university-of-toronto"
        );
    }

    #[test]
    fn a_cip_override_keeps_the_key_and_changes_the_hash() {
        let before = key_of(&sample_report(), &opts(), Some(167_358));
        let fixed = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            ..opts()
        };
        let after = key_of(&sample_report(), &fixed, Some(167_358));
        assert_eq!(after.program_key, before.program_key);
        assert_ne!(
            after.document_hash, before.document_hash,
            "an equal hash would make the existence check skip the correction"
        );
        let same = ImportOptions {
            cip_code: Some("11.0701".to_string()),
            ..opts()
        };
        assert_eq!(
            key_of(&sample_report(), &same, Some(167_358)).document_hash,
            before.document_hash,
            "an override equal to the file's value is not a change"
        );
    }

    #[test]
    fn a_changed_document_needs_replace_to_update() {
        // Pins what CHANGELOG 0.7.0 says about re-importing an overridden program.
        let existing = ExistingProgram {
            document_hash: "old".to_string(),
            verified: false,
        };
        let d = decide_existence(Some(&existing), "new", true, &opts());
        assert!(matches!(d.result, ImportResult::NeedsConfirmation(_)));
        assert!(!d.write_program);
        let replace = ImportOptions {
            replace: true,
            ..opts()
        };
        let d = decide_existence(Some(&existing), "new", true, &replace);
        assert!(matches!(d.result, ImportResult::Updated) && d.write_program);
    }

    #[test]
    fn a_full_run_is_stored_only_beside_the_document_it_analyzed() {
        let existing = ExistingProgram {
            document_hash: "old".to_string(),
            verified: false,
        };
        let with = |replace, skip_existing| ImportOptions {
            replace,
            skip_existing,
            ..opts()
        };
        let stored =
            |hash, o: &ImportOptions| decide_existence(Some(&existing), hash, true, o).write_run;
        assert!(stored("old", &with(false, false)), "same document");
        assert!(stored("old", &with(false, true)), "same document, skipped");
        assert!(stored("new", &with(true, false)), "document replaced too");
        assert!(!stored("new", &with(false, false)), "document kept");
        assert!(!stored("new", &with(false, true)), "document kept, skipped");
        assert!(decide_existence(None, "new", true, &opts()).write_run);
    }

    #[test]
    fn a_trimmed_run_attaches_to_an_existing_program_without_confirmation() {
        let trimmed = ImportOptions {
            variant: "trimmed".to_string(),
            ..opts()
        };
        for verified in [false, true] {
            let existing = ExistingProgram {
                document_hash: "full".to_string(),
                verified,
            };
            let d = decide_existence(Some(&existing), "trimmed", false, &trimmed);
            assert!(matches!(d.result, ImportResult::Skipped), "{:?}", d.result);
            assert!(d.write_run && !d.write_program && !d.write_minimal_program);
        }
        let d = decide_existence(None, "trimmed", false, &trimmed);
        assert!(matches!(d.result, ImportResult::Created) && d.write_minimal_program);
    }

    #[tokio::test]
    async fn a_replaced_program_loses_the_rows_its_new_document_does_not_have() {
        let backend = crate::core::database::test_backend::routed(Vec::new()).await;
        remove_superseded_rows(&backend.client, "prog:1|2025|BS|cs", 100)
            .await
            .unwrap();
        let requests = backend.requests();
        assert_eq!(requests.len(), 2, "{requests:?}");
        for (request, table) in requests
            .iter()
            .zip(["program_courses", "program_requirements"])
        {
            assert!(request.starts_with("DELETE "), "{request}");
            assert!(request.contains(table), "{request}");
            assert!(request.contains("program_key=eq.prog%3A1"), "{request}");
            assert!(request.contains("generation=lte.99"), "{request}");
        }
    }

    #[test]
    fn a_degree_id_override_is_the_discriminator() {
        let o = ImportOptions {
            degree_id: Some("test-cs".to_string()),
            ..opts()
        };
        let p = key_of(&sample_report(), &o, Some(167_358));
        assert_eq!(p.program_key, "prog:167358|2024-2025|BS|test-cs");
        assert_eq!(p.degree_id.as_deref(), Some("test-cs"));
    }

    #[test]
    fn a_stored_document_reimports_under_its_key_without_the_flags() {
        // The defect `apply_identity_overrides` fixes: the stored document alone must
        // reproduce the row's key, including a non-US institution.
        let o = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            catalog_year: Some("2025-2026".to_string()),
            degree_id: Some("test-cs".to_string()),
            institution: Some("University of Toronto".to_string()),
            ..intl("ca:university-of-toronto")
        };
        let first = key_of(&sample_report(), &o, None);
        let stored = serde_json::to_string(&first.document).unwrap();
        let again = key_of(&stored, &opts(), None);
        assert_eq!(again.program_key, first.program_key);
        assert_eq!(again.document_hash, first.document_hash);
        assert_eq!(again.country, first.country);
        assert_eq!(
            again.institution_raw.as_deref(),
            Some("University of Toronto")
        );
    }

    #[test]
    fn a_trimmed_run_carries_the_overrides() {
        let o = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            catalog_year: Some("2025-2026".to_string()),
            ..opts()
        };
        let full = key_of(&sample_report(), &o, Some(167_358));
        let trimmed = ImportOptions {
            variant: super::super::variants::TRIMMED.to_string(),
            ..o
        };
        let (plan, _) = build_import_plan(&sample_report(), &trimmed, Some(167_358), 2).unwrap();
        let run = plan.run.unwrap();
        assert_eq!(run.program_key, full.program_key);
        let analyzed = run.analyzed_document.unwrap();
        assert_eq!(analyzed["degree"]["cip_code"], "11.0102");
        assert_eq!(analyzed["degree"]["catalog_year"], "2025-2026");
    }

    #[test]
    fn the_unresolved_key_forms_ignore_the_cip() {
        let with_id = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "id": "test-cs-2024", "catalog_year": "2024-2025", "cip_code": "11.0701"},
            "requirements": {}, "courses": {}
        }"#;
        let no_id = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "institution": "Test University", "catalog_year": "2024-2025", "cip_code": "11.0701"},
            "requirements": {}, "courses": {}
        }"#;
        assert_eq!(
            key_of(with_id, &opts(), None).program_key,
            "prog:test-cs-2024|2024-2025"
        );
        let cip = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            ..opts()
        };
        for report in [with_id, no_id] {
            assert_eq!(
                key_of(report, &cip, None).program_key,
                key_of(report, &opts(), None).program_key
            );
        }
    }

    // --- confirmed CIPs (program_cips) --------------------------------------

    fn confirmed(from_year: Option<i32>, cip: &str) -> super::super::cips::ProgramCip {
        super::super::cips::ProgramCip {
            institution_ref: "167358".to_string(),
            degree_id: "test-cs".to_string(),
            from_year,
            unitid: Some(167_358),
            cip_code: cip.to_string(),
            award_level: Some(5),
            name: "Computer Science".to_string(),
            degree_type: Some("BS".to_string()),
            source: "registrar".to_string(),
            note: None,
        }
    }

    fn with_registry(
        opts: &ImportOptions,
        rows: &[super::super::cips::ProgramCip],
    ) -> (StoredProgram, Vec<String>) {
        let (plan, warnings) =
            super::build_import_plan(&sample_report(), opts, Some(167_358), 1, rows).unwrap();
        (plan.program, warnings)
    }

    #[test]
    fn a_confirmed_cip_replaces_the_guess_and_keeps_the_key() {
        let guessed = key_of(&sample_report(), &opts(), Some(167_358));
        let (p, warnings) = with_registry(&opts(), &[confirmed(None, "11.0102")]);
        assert_eq!(p.program_key, guessed.program_key);
        assert_eq!(p.cip_code.as_deref(), Some("11.0102"));
        assert_eq!(p.document["degree"]["cip_code"], "11.0102");
        let notes = p.document["conversion_warnings"].as_array().unwrap();
        assert!(
            notes.iter().any(|n| n
                .as_str()
                .unwrap()
                .starts_with("cip_code confirmed: 11.0102")),
            "{notes:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("from program_cips")),
            "{warnings:?}"
        );
    }

    #[test]
    fn an_explicit_cip_wins_over_the_registry_and_says_so() {
        let o = ImportOptions {
            cip_code: Some("11.0103".to_string()),
            ..opts()
        };
        let (p, warnings) = with_registry(&o, &[confirmed(None, "11.0102")]);
        assert_eq!(p.cip_code.as_deref(), Some("11.0103"));
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("replaces the confirmed")),
            "{warnings:?}"
        );
    }

    #[test]
    fn an_explicit_cip_equal_to_the_registry_still_records_the_confirmation() {
        let o = ImportOptions {
            cip_code: Some("11.0102".to_string()),
            ..opts()
        };
        let (with_flag, _) = with_registry(&o, &[confirmed(None, "11.0102")]);
        let (without, _) = with_registry(&opts(), &[confirmed(None, "11.0102")]);
        assert_eq!(with_flag.document_hash, without.document_hash);
    }

    #[test]
    fn an_unreadable_catalog_year_uses_the_newest_confirmed_cip_and_says_so() {
        let report = sample_report().replace(r#""catalog_year": "2024-2025","#, "");
        let rows = [confirmed(None, "11.0101"), confirmed(Some(2025), "11.0102")];
        let (plan, warnings) =
            super::build_import_plan(&report, &opts(), Some(167_358), 1, &rows).unwrap();
        assert_eq!(plan.program.cip_code.as_deref(), Some("11.0102"));
        assert!(
            warnings.iter().any(|w| w.contains("has no year in it")),
            "{warnings:?}"
        );
    }

    #[tokio::test]
    async fn the_registry_is_skipped_without_a_degree_id_and_fails_soft() {
        let client = crate::core::database::test_backend::unreachable();
        let degree = parse_degree_auto(&sample_report()).unwrap().0.degree;
        // No degree_id: nothing to look up, and no request (the client is unreachable).
        assert_eq!(
            confirmed_cips_for(&client, &degree, &opts(), None, Some(167_358)).await,
            (Vec::new(), None)
        );
        let with_id = ImportOptions {
            degree_id: Some("test-cs".into()),
            ..opts()
        };
        let (rows, note) =
            confirmed_cips_for(&client, &degree, &with_id, None, Some(167_358)).await;
        crate::test_util::assert_empty(&rows);
        assert!(note.unwrap().contains("confirmed CIPs not checked"));
    }

    #[tokio::test]
    async fn an_import_reads_the_registry_and_a_dry_run_writes_nothing() {
        let backend = crate::core::database::test_backend::routed(vec![(
            "/rest/v1/program_cips",
            serde_json::to_string(&[confirmed(None, "11.0102")]).unwrap(),
        )])
        .await;
        let o = ImportOptions {
            unitid: Some(167_358),
            degree_id: Some("test-cs".into()),
            dry_run: true,
            ..opts()
        };
        let outcome = execute_import(&backend.client, &sample_report(), &o)
            .await
            .unwrap();
        assert!(
            outcome
                .conversion_warnings
                .iter()
                .any(|w| w.contains("11.0102 from program_cips")),
            "{:?}",
            outcome.conversion_warnings
        );
        assert_eq!(backend.write_count(), 0);
    }

    /// A dry run said it would write the courses of a program that stays as it is.
    #[tokio::test]
    async fn a_dry_run_counts_the_rows_the_import_then_writes() {
        let stored = |hash: &str| {
            let row = serde_json::json!([{ "document_hash": hash, "verified": false }]);
            vec![("/rest/v1/programs", row.to_string())]
        };
        let options = |variant: &str, dry_run| ImportOptions {
            variant: variant.to_string(),
            unitid: Some(167_358),
            replace: true,
            dry_run,
            ..opts()
        };
        let (plan, _) =
            build_import_plan(&sample_report(), &options("full", true), Some(167_358), 1)
                .expect("builds");
        let unchanged = plan.program.document_hash;
        for (what, variant, stored, courses) in [
            ("new", "full", Vec::new(), 5),
            ("changed", "full", stored("another"), 5),
            ("unchanged", "full", stored(&unchanged), 0),
            ("another variant", "trimmed", stored(&unchanged), 0),
        ] {
            let backend = crate::core::database::test_backend::routed(stored).await;
            for dry_run in [true, false] {
                let options = options(variant, dry_run);
                let outcome = execute_import(&backend.client, &sample_report(), &options)
                    .await
                    .expect("an outcome");
                assert_eq!(
                    outcome.courses_written, courses,
                    "{what}, dry run {dry_run}"
                );
                assert_eq!(outcome.requirements_written == 0, courses == 0, "{what}");
            }
            let wrote_courses = backend.requests().iter().any(|r| r.contains("/courses?"));
            assert_eq!(wrote_courses, courses > 0, "{what}");
        }
    }

    #[test]
    fn a_version_date_stands_in_for_an_unreadable_catalog_year() {
        let report = sample_report().replace(r#""catalog_year": "2024-2025","#, "");
        let rows = [confirmed(None, "11.0101"), confirmed(Some(2026), "11.0102")];
        let (plan, warnings) =
            super::build_import_plan(&report, &dated("2026-03-15"), Some(167_358), 1, &rows)
                .unwrap();
        assert_eq!(
            plan.program.cip_code.as_deref(),
            Some("11.0101"),
            "2026-03-15 is in 2025-2026, before the 2026 row"
        );
        assert!(
            !warnings.iter().any(|w| w.contains("has no year in it")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_confirmed_cip_applies_only_from_its_year() {
        // sample_report is the 2024-2025 catalog.
        let (p, _) = with_registry(&opts(), &[confirmed(Some(2025), "11.0102")]);
        assert_eq!(
            p.cip_code.as_deref(),
            Some("11.0701"),
            "2024-2025 precedes it"
        );
        let (p, _) = with_registry(&opts(), &[confirmed(Some(2024), "11.0102")]);
        assert_eq!(p.cip_code.as_deref(), Some("11.0102"));
        let history = [confirmed(None, "11.0101"), confirmed(Some(2025), "11.0102")];
        let (p, _) = with_registry(&opts(), &history);
        assert_eq!(
            p.cip_code.as_deref(),
            Some("11.0101"),
            "the all-years row before 2025"
        );
    }

    #[test]
    fn a_stored_correction_and_a_reimport_hash_the_same() {
        // `db cip set` corrects a stored program from its document; re-importing the
        // source afterwards must produce the same hash, or every corrected program would
        // come back as needs_confirmation.
        let row = confirmed(None, "11.0102");
        let stored = key_of(&sample_report(), &opts(), Some(167_358));
        let mut parsed = crate::core::degree::from_unified_value(&stored.document).unwrap();
        super::super::cips::apply_confirmed(&mut parsed, &row);
        let corrected_hash = content_hash(&serialize_degree_json(&parsed, false).unwrap());
        let (reimported, _) = with_registry(&opts(), &[row]);
        assert_eq!(reimported.document_hash, corrected_hash);
        assert_eq!(
            to_unified_value(&parsed).unwrap(),
            reimported.document,
            "the corrected document is the re-imported one"
        );
    }

    #[test]
    fn two_programs_sharing_school_year_and_type_get_different_keys() {
        // The collision that lost 47 of 1,088 corpus degrees: one institution offering
        // several programs under one CIP in one catalog year. Without a discriminator
        // they share a key, `programs.document` keeps only the last, and the earlier
        // runs end up describing a degree that is no longer stored under that key.
        let named = |name: &str| {
            sample_report().replace(
                r#""name": "Computer Science""#,
                &format!(r#""name": "{name}""#),
            )
        };
        let a = named("Undergraduate Certificate in AI for Business");
        let b = named("Undergraduate Certificate in AI for Construction");
        let key = |text: &str| {
            build_import_plan(text, &opts(), Some(136_172), 1)
                .unwrap()
                .0
                .program
                .program_key
        };
        assert_ne!(
            key(&a),
            key(&b),
            "two different programs must not share a program_key"
        );
    }

    #[test]
    fn test_program_key_id_catalog_tier() {
        // No unitid resolved, but degree carries an id.
        let report = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "id": "test-cs-2024", "catalog_year": "2024-2025"},
            "requirements": {}, "courses": {}
        }"#;
        let (plan, _) = build_import_plan(report, &opts(), None, 1).unwrap();
        let key = &plan.program.program_key;
        assert_eq!(key, "prog:test-cs-2024|2024-2025");
    }

    #[test]
    fn test_program_key_fingerprint_tier_and_catalog_year_matters() {
        // No unitid, no id → fingerprint. Different catalog_year ⇒ different key.
        let base = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "institution": "Test University", "catalog_year": "CATYEAR"},
            "requirements": {}, "courses": {}
        }"#;
        let r2024 = base.replace("CATYEAR", "2024-2025");
        let r2025 = base.replace("CATYEAR", "2025-2026");
        let (p2024, _) = build_import_plan(&r2024, &opts(), None, 1).unwrap();
        let (p2025, _) = build_import_plan(&r2025, &opts(), None, 1).unwrap();
        let k24 = &p2024.program.program_key;
        let k25 = &p2025.program.program_key;
        assert!(
            k24.starts_with("fp:"),
            "expected fingerprint key, got {k24}"
        );
        assert!(k25.starts_with("fp:"));
        assert_ne!(k24, k25, "different catalog_year must yield different keys");
    }

    #[test]
    fn test_institution_slug() {
        assert_eq!(
            institution_slug("  Northeastern University "),
            "northeastern-university"
        );
        assert_eq!(
            institution_slug("Texas A&M (College Station)"),
            "texas-a-m-college-station"
        );
        assert_eq!(institution_slug("UC—Berkeley!!!"), "uc-berkeley");
    }

    #[test]
    fn test_institution_ref_prefers_unitid() {
        assert_eq!(
            institution_ref(None, Some(167_358), Some("Test University")),
            "167358"
        );
        assert_eq!(
            institution_ref(None, None, Some("Test University")),
            "test-university"
        );
        assert_eq!(institution_ref(None, None, None), "unknown");
        let intl = parse_institution_ref("ca:university-of-toronto").unwrap();
        assert_eq!(
            institution_ref(Some(&intl), None, Some("University of Toronto")),
            "ca:university-of-toronto"
        );
    }

    // --- version dates and non-US institutions ------------------------------

    fn key_of(report: &str, opts: &ImportOptions, unitid: Option<i32>) -> StoredProgram {
        build_import_plan(report, opts, unitid, 1)
            .unwrap()
            .0
            .program
    }

    fn dated(date: &str) -> ImportOptions {
        ImportOptions {
            version_date: Some(date.to_string()),
            ..opts()
        }
    }

    fn intl(reference: &str) -> ImportOptions {
        ImportOptions {
            institution_ref: Some(reference.to_string()),
            ..opts()
        }
    }

    #[test]
    fn without_a_version_date_keys_are_unchanged() {
        let p = key_of(&sample_report(), &opts(), Some(167_358));
        assert_eq!(p.program_key, "prog:167358|2024-2025|BS|Computer Science");
        assert_eq!(p.version_date, None);
        assert_eq!(
            p.country, None,
            "US rows leave country to the column default"
        );
    }

    #[test]
    fn a_version_date_suffixes_the_us_key_and_is_stored() {
        let p = key_of(&sample_report(), &dated("2026-03-15"), Some(167_358));
        assert_eq!(
            p.program_key,
            "prog:167358|2024-2025|BS|Computer Science|v2026-03-15"
        );
        assert_eq!(p.version_date.as_deref(), Some("2026-03-15"));
        assert!(p.institution_resolved);
    }

    #[test]
    fn a_version_date_suffixes_the_unresolved_and_fingerprint_keys() {
        let with_id = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "id": "test-cs-2024", "catalog_year": "2024-2025"},
            "requirements": {}, "courses": {}
        }"#;
        assert_eq!(
            key_of(with_id, &dated("2025-08-01"), None).program_key,
            "prog:test-cs-2024|2024-2025|v2025-08-01"
        );
        let no_id = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester",
                       "institution": "Test University", "catalog_year": "2024-2025"},
            "requirements": {}, "courses": {}
        }"#;
        let plain = key_of(no_id, &opts(), None).program_key;
        let dated_key = key_of(no_id, &dated("2025-08-01"), None).program_key;
        assert!(plain.starts_with("fp:"), "{plain}");
        assert_eq!(dated_key, format!("{plain}|v2025-08-01"));
    }

    #[test]
    fn a_trimmed_run_with_the_same_date_attaches_to_the_dated_program() {
        let full = key_of(&sample_report(), &dated("2026-03-15"), Some(167_358));
        let trimmed_opts = ImportOptions {
            variant: super::super::variants::TRIMMED.to_string(),
            ..dated("2026-03-15")
        };
        let (plan, _) =
            build_import_plan(&sample_report(), &trimmed_opts, Some(167_358), 2).unwrap();
        assert!(!plan.is_full);
        assert_eq!(plan.program.program_key, full.program_key);
        assert_eq!(plan.run.unwrap().program_key, full.program_key);
        let other_date = key_of(&sample_report(), &dated("2026-09-01"), Some(167_358));
        assert_ne!(other_date.program_key, full.program_key);
    }

    #[test]
    fn an_intl_ref_keys_the_program_and_sets_country_without_a_unitid() {
        let p = key_of(&sample_report(), &intl("ca:university-of-toronto"), None);
        assert_eq!(
            p.program_key,
            "prog:ca:university-of-toronto|2024-2025|BS|Computer Science"
        );
        assert_eq!(p.institution_ref, "ca:university-of-toronto");
        assert_eq!(p.unitid, None);
        assert_eq!(p.country.as_deref(), Some("CA"));
        assert!(!p.institution_resolved, "no IPEDS unit id was resolved");
    }

    #[test]
    fn an_intl_ref_overrides_a_resolved_unitid_and_partitions_courses() {
        let opts = ImportOptions {
            version_date: Some("2026-03-15".to_string()),
            ..intl("ca:university-of-toronto")
        };
        let (plan, _) = build_import_plan(&sample_report(), &opts, Some(167_358), 1).unwrap();
        let p = plan.program;
        assert_eq!(
            p.program_key,
            "prog:ca:university-of-toronto|2024-2025|BS|Computer Science|v2026-03-15"
        );
        assert_eq!(p.unitid, None);
        assert!(plan
            .courses
            .iter()
            .all(|c| c.institution_ref == "ca:university-of-toronto" && c.unitid.is_none()));
    }

    #[test]
    fn the_document_can_carry_its_own_institution_ref() {
        let report = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "University of Toronto", "institution_ref": "ca:university-of-toronto","#,
        );
        let p = key_of(&report, &opts(), None);
        assert!(
            p.program_key.starts_with("prog:ca:university-of-toronto|"),
            "{}",
            p.program_key
        );
        assert_eq!(p.country.as_deref(), Some("CA"));
        // An explicit --unitid overrides the document's ref.
        let overridden = ImportOptions {
            unitid: Some(167_358),
            ..opts()
        };
        assert!(key_of(&report, &overridden, Some(167_358))
            .program_key
            .starts_with("prog:167358|"));
        // A document with both is refused rather than guessed at.
        let both = report.replace(r#""institution_ref""#, r#""unitid": 1, "institution_ref""#);
        let err = build_import_plan(&both, &opts(), Some(1), 1).unwrap_err();
        assert!(
            err.to_string()
                .contains("sets both unitid (1) and institution_ref"),
            "{err}"
        );
    }

    #[test]
    fn a_malformed_document_institution_ref_is_refused() {
        let report = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "U of T", "institution_ref": "University of Toronto","#,
        );
        let err = build_import_plan(&report, &opts(), None, 1).unwrap_err();
        assert!(err.to_string().contains("institution_ref must be"), "{err}");
    }

    #[test]
    fn an_institution_ref_option_overrides_a_document_carrying_both() {
        let report = sample_report().replace(
            r#""institution": "Test University","#,
            r#""institution": "Test University", "unitid": 1, "institution_ref": "gb:other","#,
        );
        let p = key_of(&report, &intl("ca:university-of-toronto"), Some(1));
        assert!(
            p.program_key.starts_with("prog:ca:university-of-toronto|"),
            "{}",
            p.program_key
        );
        assert_eq!(p.unitid, None);
    }

    #[test]
    fn an_untrimmed_version_date_keys_and_stores_the_trimmed_value() {
        // MCP input never passes through clap's parser, so the raw value reaches here.
        let p = key_of(&sample_report(), &dated(" 2026-03-15 "), Some(167_358));
        assert!(p.program_key.ends_with("|v2026-03-15"), "{}", p.program_key);
        assert_eq!(p.version_date.as_deref(), Some("2026-03-15"));
    }

    #[tokio::test]
    async fn bad_options_are_rejected_before_any_network_call() {
        // Port 9 (discard) is never answered: reaching the network would fail the test
        // with a transport error rather than return an outcome.
        let client = crate::core::database::test_backend::unreachable();
        for bad in [
            ImportOptions {
                unitid: Some(167_358),
                ..intl("ca:university-of-toronto")
            },
            dated("2026-02-30"),
            intl("university-of-toronto"),
        ] {
            let outcome = execute_import(&client, &sample_report(), &bad)
                .await
                .unwrap();
            assert!(
                matches!(outcome.result, ImportResult::Rejected(_)),
                "{bad:?}"
            );
            assert_eq!(outcome.program_key, "");
            assert!(!outcome.run_written && outcome.courses_written == 0);
        }
    }

    #[test]
    fn unitid_and_institution_ref_are_mutually_exclusive() {
        let both = ImportOptions {
            unitid: Some(167_358),
            ..intl("ca:university-of-toronto")
        };
        assert!(both.validate().unwrap_err().contains("mutually exclusive"));
        assert!(build_import_plan(&sample_report(), &both, Some(167_358), 1).is_err());
        assert!(intl("ca:university-of-toronto").validate().is_ok());
        assert!(opts().validate().is_ok());
        assert!(dated("2026-02-30").validate().is_err());
    }

    #[test]
    fn version_dates_must_be_zero_padded_calendar_dates() {
        assert_eq!(parse_version_date("2026-03-15").unwrap(), "2026-03-15");
        assert_eq!(parse_version_date(" 2024-02-29 ").unwrap(), "2024-02-29");
        for bad in [
            "2026-3-15",
            "2026/03/15",
            "2026-13-01",
            "2025-02-29",
            "20260315",
            "2026-03-15T00:00",
            "2026-02-30",
            "2026-03- 5",
            "+2026-03-15",
            "",
        ] {
            assert!(parse_version_date(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn institution_refs_need_a_country_prefix_and_a_slug() {
        let r = parse_institution_ref("ca:university-of-toronto").unwrap();
        assert_eq!(r.reference, "ca:university-of-toronto");
        assert_eq!(r.country, "CA");
        let upper = parse_institution_ref("GB:imperial-college-london").unwrap();
        assert_eq!(upper.reference, "gb:imperial-college-london");
        assert_eq!(upper.country, "GB");
        assert_eq!(parse_institution_ref("deu:tum").unwrap().country, "DEU");
        assert_eq!(
            parse_institution_ref("  ca:toronto \n").unwrap().reference,
            "ca:toronto"
        );
        for bad in [
            "",
            ":toronto",
            "ca:a:b",
            "ca:toronto-",
            "ca:a--b",
            "university-of-toronto",
            "c:toronto",
            "cana:toronto",
            "c1:toronto",
            "ca:",
            "ca:University-Of-Toronto",
            "ca:toronto|2024",
            "ca:-toronto",
            "ca:university of toronto",
        ] {
            assert!(parse_institution_ref(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn test_req_path_for_nested_one_of() {
        let report = sample_report();
        let (plan, _) = build_import_plan(&report, &opts(), Some(1), 1).unwrap();
        // Top-level `track` is a one_of; its option `ai` has two nested reqs.
        let paths: Vec<&str> = plan
            .requirements
            .iter()
            .map(|r| r.req_path.as_str())
            .collect();
        assert!(paths.contains(&"core"));
        assert!(paths.contains(&"track"));
        assert!(paths.contains(&"track#ai#0"), "nested req 0: {paths:?}");
        assert!(paths.contains(&"track#ai#1"), "nested req 1: {paths:?}");

        let nested = plan
            .requirements
            .iter()
            .find(|r| r.req_path == "track#ai#1")
            .unwrap();
        assert_eq!(nested.parent_path.as_deref(), Some("track"));
        assert_eq!(nested.option_id.as_deref(), Some("ai"));
        assert_eq!(nested.option_name.as_deref(), Some("AI Track"));
        assert!(nested.map_key.is_none());
        assert_eq!(nested.req_type, "select");

        // Top-level `core` carries map_key, no parent/option.
        let core = plan
            .requirements
            .iter()
            .find(|r| r.req_path == "core")
            .unwrap();
        assert_eq!(core.map_key.as_deref(), Some("core"));
        assert!(core.parent_path.is_none());
        assert!(core.option_id.is_none());
    }

    #[test]
    fn test_allow_double_count_derivation() {
        use crate::core::models::degree::{Requirement, RequirementConstraints, RequirementType};
        let mk = |exclude_used: Option<bool>| Requirement {
            fills_to_total: None,
            name: None,
            req_type: RequirementType::All,
            category: None,
            courses: None,
            from: None,
            count: None,
            credits: None,
            credit_range: None,
            constraints: exclude_used.map(|eu| RequirementConstraints {
                exclude_used: Some(eu),
                distinct_subjects: None,
                min_upper_division: None,
                max_from_subject: None,
                max_from_pattern: None,
                max_from_pattern_credits: None,
                grade_minimum: None,
            }),
            options: None,
            tags: None,
            external_requirement: None,
            external_credits: None,
            external_note: None,
        };
        // exclude_used = true → no double counting.
        assert_eq!(allow_double_count(&mk(Some(true)), Some(true)), Some(false));
        // exclude_used = false → double counting allowed.
        assert_eq!(allow_double_count(&mk(Some(false)), None), Some(true));
        // unset → falls back to the program default.
        assert_eq!(allow_double_count(&mk(None), Some(true)), Some(true));
        assert_eq!(allow_double_count(&mk(None), None), None);
    }

    #[test]
    fn test_is_impossible_count_exceeds_pool() {
        use crate::core::models::degree::{FromClause, Requirement, RequirementType};
        let req = Requirement {
            fills_to_total: None,
            name: None,
            req_type: RequirementType::Select,
            category: None,
            courses: None,
            from: Some(FromClause {
                courses: Some(vec!["CS1".into(), "CS2".into()]),
                pattern: None,
                include: None,
                exclude: None,
                groups: None,
                groups_required: None,
                per_group: None,
            }),
            count: Some(3), // 3 > pool of 2 → impossible
            credits: None,
            credit_range: None,
            constraints: None,
            options: None,
            tags: None,
            external_requirement: None,
            external_credits: None,
            external_note: None,
        };
        assert!(requirement_is_impossible(&req));
    }

    /// A report carrying the fields the model used to drop on the floor.
    fn report_with_recovered_fields() -> String {
        r#"{
  "degree": {"name":"T","degree_type":"bs","system_type":"semester",
             "institution":"T","total_credits":6,"cip_code":"11.0101"},
  "requirements": {
    "core":   {"type":"all","name":"Core","courses":["CS101"]},
    "gen_ed": {"type":"all","name":"Gen Ed","external_requirement":true,
               "external_credits":40,"external_note":"satisfied by the college core"}
  },
  "courses": {
    "CS101": {"name":"Intro","prefix":"CS","number":"101","credit_hours":3,
              "grade_minimum":"C-"}
  },
  "conversion_warnings": ["cip_code inferred from program name"]
}"#
        .to_string()
    }

    #[test]
    fn the_import_plan_carries_the_recovered_fields_into_typed_columns() {
        // These reach the database only if every hop keeps them: source JSON -> model ->
        // report -> import plan -> column. The model and report hops have their own
        // guards (`tests/rs/degree_fidelity.rs`); this one pins the last hop, which is
        // the one that turns them into something SQL can filter on.
        let (plan, _) = build_import_plan(&report_with_recovered_fields(), &opts(), Some(1), 1)
            .expect("report builds an import plan");

        let ext: Vec<_> = plan
            .requirements
            .iter()
            .filter(|r| r.external_requirement == Some(true))
            .collect();
        assert_eq!(ext.len(), 1, "one externally-satisfied requirement");
        assert_eq!(ext[0].external_credits, Some(40));
        assert_eq!(
            ext[0].external_note.as_deref(),
            Some("satisfied by the college core")
        );

        // The other requirement must NOT be marked external: a blanket default would
        // make every gen-ed block look externally satisfied.
        assert!(
            plan.requirements
                .iter()
                .any(|r| r.external_requirement.is_none()),
            "a plain requirement must leave external_requirement unset"
        );

        let cs101 = plan
            .program_courses
            .iter()
            .find(|c| c.course_code == "CS101")
            .expect("CS101 row");
        assert_eq!(cs101.grade_minimum.as_deref(), Some("C-"));

        // `document` is the column documented as the lossless source of truth, so the
        // provenance that has no typed column must still be inside it.
        let doc = serde_json::to_string(&plan.program.document).unwrap();
        assert!(
            doc.contains("cip_code inferred from program name"),
            "conversion_warnings must survive into programs.document"
        );
    }

    #[test]
    fn owned_rows_omit_created_by_so_the_column_default_claims_them() {
        // `created_by UUID DEFAULT auth.uid()` fires only when the column is ABSENT from
        // the INSERT. An explicit `"created_by": null` suppresses the default, and the
        // policy's `OR created_by IS NULL` disjunct means that insert still succeeds —
        // producing an unowned, globally-writable row, which is the thing ownership
        // exists to prevent. `upsert_batch` deliberately keeps `None`-valued fields (to
        // avoid PGRST102), so adding an `Option` field here without `skip_serializing_if`
        // would send the null rather than omit it.
        let (plan, _) = build_import_plan(&report_with_recovered_fields(), &opts(), Some(1), 1)
            .expect("report builds an import plan");

        let mut rows = vec![serde_json::to_value(plan.program).unwrap()];
        rows.extend(
            plan.program_courses
                .iter()
                .map(|r| serde_json::to_value(r).unwrap()),
        );
        rows.extend(
            plan.requirements
                .iter()
                .map(|r| serde_json::to_value(r).unwrap()),
        );

        for row in rows {
            assert!(
                row.get("created_by").is_none(),
                "an owned-table row must omit `created_by` entirely, not send null: {row}"
            );
        }
    }

    #[test]
    fn test_build_plan_counts() {
        let report = sample_report();
        let (plan, warnings) = build_import_plan(&report, &opts(), Some(1), 7).unwrap();
        assert!(warnings.is_empty(), "unified JSON path emits no warnings");
        assert!(plan.is_full);
        // 5 courses → 5 course rows + 5 junction rows.
        assert_eq!(plan.courses.len(), 5);
        assert_eq!(plan.program_courses.len(), 5);
        // Requirements: core + track + 2 nested = 4.
        assert_eq!(plan.requirements.len(), 4);
        // Analysis present → run + 1 plan. No per-course metrics in this report.
        assert!(plan.run.is_some());
        assert_eq!(plan.plans.len(), 1);
        assert_eq!(plan.course_metrics.len(), 0);
        // Generation propagated.
        assert_eq!(plan.program.generation, 7);
        // Degree-level means promoted off analysis.metrics.
        let run = plan.run.as_ref().unwrap();
        assert!((run.complexity_mean.unwrap() - 12.5).abs() < f32::EPSILON);
        assert!((run.credits_mean.unwrap() - 120.0).abs() < f32::EPSILON);
        assert_eq!(run.variations_run, Some(137));
        assert_eq!(run.sample_type.as_deref(), Some("shuffled"));
        // Full run: analyzed_document not stored, not trimmed.
        assert!(run.analyzed_document.is_none());
        assert!(!run.trimmed);
        assert_eq!(run.analyzed_document_hash, plan.program.document_hash);
        // Structured prereq tree built for CS201.
        let cs201 = plan
            .courses
            .iter()
            .find(|c| c.course_code == "CS201")
            .unwrap();
        assert!(cs201.prerequisites.is_some());
    }

    #[test]
    fn test_course_metrics_built_from_report() {
        // A report whose courses carry a `metrics` object → course-metric rows.
        let report = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester", "institution": "U"},
            "requirements": {"core": {"type": "all", "courses": ["CS101"]}},
            "courses": {
                "CS101": {"name": "Intro", "prefix": "CS", "number": "101", "credit_hours": 4.0,
                          "metrics": {"complexity": {"mean": 1.0}, "centrality": {"mean": 0.0},
                                      "delay": {"mean": 1.0}, "blocking": {"mean": 0.0},
                                      "course_id": "CS101", "plan_count": 42}}
            },
            "analysis": {"metrics": {"complexity": {"mean": 1.0}}, "sample_type": "sequential", "variations_run": 1}
        }"#;
        let (plan, _) = build_import_plan(report, &opts(), Some(1), 1).unwrap();
        assert_eq!(plan.course_metrics.len(), 1);
        let m = &plan.course_metrics[0];
        assert_eq!(m.course_code, "CS101");
        assert_eq!(m.plan_count, Some(42));
        assert!((m.complexity_mean.unwrap() - 1.0).abs() < f32::EPSILON);
        // course_id dropped from the stored metrics blob.
        assert!(m.metrics.as_ref().unwrap().get("course_id").is_none());
    }

    #[test]
    fn test_non_full_variant_sets_analyzed_document_and_trimmed() {
        let report = sample_report();
        let mut o = opts();
        o.variant = "trimmed".to_string();
        let (plan, _) = build_import_plan(&report, &o, Some(1), 1).unwrap();
        assert!(!plan.is_full);
        let run = plan.run.as_ref().unwrap();
        assert!(run.trimmed, "trimmed variant must set trimmed=true");
        assert!(
            run.analyzed_document.is_some(),
            "non-full variant must store the analyzed_document"
        );
        assert_eq!(run.variant, "trimmed");
    }

    #[test]
    fn test_content_hash_is_stable_hex_sha256() {
        // Known sha256 of the empty string.
        assert_eq!(
            content_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // Deterministic and hex-only.
        let h = content_hash("hello");
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_no_analysis_block_yields_no_run() {
        let report = r#"{
            "degree": {"name": "CS", "degree_type": "BS", "system_type": "semester", "institution": "U"},
            "requirements": {"core": {"type": "all", "courses": ["CS101"]}},
            "courses": {"CS101": {"name": "Intro", "prefix": "CS", "number": "101", "credit_hours": 4.0}}
        }"#;
        let (plan, _) = build_import_plan(report, &opts(), Some(1), 1).unwrap();
        assert!(plan.run.is_none());
        assert!(plan.course_metrics.is_empty());
        assert!(plan.plans.is_empty());
    }
}
