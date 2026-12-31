//! Completion demographics — who earns degrees, by race and gender.
//!
//! One request, [`CompletionDemographicsRequest`], whose `group_by` picks the shape of the
//! answer:
//!
//! - `total` — one row per race/gender group, aggregated over every matched institution;
//! - `school` — one row per institution, ranked by completions;
//! - `cip` — one row per CIP code at a single institution.
//!
//! Each is one catalog query ([`super::catalog`], `completions_*.sql`), one round
//! trip. The database filters, picks the year, sums, computes each baseline, attaches CIP
//! titles and ranks; this module turns those sums into percentages and ratios. An
//! institution is matched only if it has an `institutions` row.
//!
//! **CIP 99 is never summed.** IPEDS files a grand-total row under CIP 99 — the sum of every
//! other CIP at that institution, award level and year — so an "all CIPs" sum that includes
//! it counts every graduate twice. Each baseline is likewise summed from the detail rows.
//!
//! ## Representation ratio
//!
//! `(group_completions / total_completions) / (group_baseline / total_baseline)`, where the
//! baseline is every completion in the same year and award level, across all CIPs — pooled
//! over the matched institutions for `total`, each school's own otherwise. It counts the
//! majors the request counts: first, second, or both when `major_num` is left out. The
//! response says which in `baseline_majors`.
//!
//! In `cip` answers a row is one CIP code, award level *and* major number. Leave out
//! `award_level` or `major_num`, and each row is set against a baseline of all of them.
//!
//! A ratio of 1.0 means the group is proportionally represented relative to the
//! institution's overall completion profile. Values <1 indicate underrepresentation, >1
//! overrepresentation. The response names the baseline `baseline_completions`,
//! `baseline_total` and `baseline_pct`.

use std::ops::AddAssign;
use std::sync::Arc;

use super::catalog;
use super::race::{Pooling, Race};
use super::representation::GroupCounts;
use super::sql::SqlError;
use crate::core::database::models::DemographicRepresentation;
use crate::core::database::DbClient;
use crate::core::json::{error_code, parse_comma_list, to_json_pretty};
use serde::{Deserialize, Serialize};

// ============================================================================
// Request
// ============================================================================

/// What a row of the answer is.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum DemographicsGroupBy {
    /// One row per race/gender group, aggregated over every matched institution.
    #[default]
    Total,
    /// One row per institution, ranked by completions.
    School,
    /// One row per CIP code at a single institution; needs `unitid`.
    Cip,
}

impl DemographicsGroupBy {
    /// The value as the caller writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::School => "school",
            Self::Cip => "cip",
        }
    }
}

/// Completion demographics, at whichever grouping `group_by` names.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct CompletionDemographicsRequest {
    /// Shape of the answer. Defaults to `total`.
    #[schemars(
        description = "Shape of the answer: \"total\" (aggregated over every matched school, default), \"school\" (one row per school, ranked), or \"cip\" (one row per CIP code at one school; needs unitid)"
    )]
    #[serde(default)]
    pub group_by: Option<DemographicsGroupBy>,
    /// One institution. Required by `cip`; narrows `total` and `school` to it.
    #[schemars(
        description = "IPEDS Unit ID. Required for group_by=cip; narrows the others to one school"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub unitid: Option<i32>,
    /// Carnegie classification code (15=R1, 16=R2, 17=doctoral/professional).
    #[schemars(
        description = "Carnegie classification, 2021 Basic (15=R1, 16=R2, 17=Doctoral/Professional). See get_lookup_codes(\"carnegie_class\")."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub carnegie_class: Option<i32>,
    /// Control: 1 public, 2 private non-profit, 3 for-profit.
    #[schemars(description = "Control: 1=public, 2=private nonprofit, 3=for-profit")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub control: Option<i32>,
    /// Two-letter state code.
    #[schemars(description = "Two-letter state abbreviation")]
    pub state: Option<String>,
    /// Historically Black colleges and universities only (or, if false, none of them).
    #[schemars(description = "Only Historically Black Colleges and Universities")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub hbcu: Option<bool>,
    /// Tribal colleges only (or, if false, none of them).
    #[schemars(description = "Only tribal colleges and universities")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub tribal: Option<bool>,
    /// Minimum institution size bucket (1=<1000, 2=1000-4999, 3=5000-9999, …).
    #[schemars(description = "Minimum size bucket: 2=1000+ students, 3=5000+, 4=10000+, 5=20000+")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub inst_size_min: Option<i32>,
    /// CIP code prefix in dot notation, e.g. `11.` for all computing.
    #[schemars(
        description = "CIP prefix (dot notation): \"11.\" all computing, \"11.07\" computer science, \"30.70\" data science. Omit for all CIPs."
    )]
    pub cip_prefix: Option<String>,
    /// Exact CIP codes, comma-separated. Takes priority over `cip_prefix`.
    #[schemars(
        description = "Comma-separated exact CIP codes, e.g. \"11.0101,11.0701\". Takes priority over cip_prefix."
    )]
    pub cip_codes: Option<String>,
    /// Award level: 3 associate, 5 bachelor's, 7 master's, 17/18/19 doctoral (research /
    /// professional / other).
    #[schemars(
        description = "Award level: 3=associate, 5=bachelors, 7=masters, 17/18/19=doctoral (research / professional / other). Omit for all."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub award_level: Option<i32>,
    /// Academic year, e.g. 2024. Defaults to the latest year with matching data.
    #[schemars(
        description = "Academic year, e.g. 2024. Defaults to the latest year with matching data."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub year: Option<i32>,
    /// Major number: 1 first major, 2 second major. Omit to count both. The baseline
    /// counts the same majors.
    #[schemars(
        description = "Major number: 1=first major, 2=second major. Omit to count both. The representation baseline counts the same majors, named in baseline_majors."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub major_num: Option<i32>,
    /// Include the comparisons with the baseline (default true).
    #[schemars(
        description = "Compare each group with the graduates of every field at the same award level and majors, pooled over the matched schools for total and each school's own otherwise (default true). false gives counts and shares only: no representation ratios, normalized_pct, uptake_pct or uptake_ratio_men_women (men's uptake over women's)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub include_representation: Option<bool>,
    /// The groups the pooled `URM` row adds up, comma-separated.
    #[schemars(
        description = "Groups the pooled URM row adds up, comma-separated: hispanic, black, american_indian, native_hawaiian (the default four), two_or_more, asian, white, nonresident_alien, unknown_race"
    )]
    #[serde(default)]
    pub urm_groups: Option<String>,
    /// Graduates expected at the school's rate, below which a `URM` row is `small_n`.
    #[schemars(
        description = "The URM row is marked small_n when the field would have fewer URM graduates than this at the school's rate (default 10)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i64")]
    pub small_n_cutoff: Option<i64>,
    /// `school` only: skip schools with fewer selected completions than this.
    #[schemars(description = "group_by=school only: skip schools with fewer selected completions")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i64")]
    pub min_completions: Option<i64>,
    /// `school` only: schools to return (default 50, max 200).
    #[schemars(description = "group_by=school only: schools to return (default 50, max 200)")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_usize")]
    pub limit: Option<usize>,
    /// One program at `unitid`, by `degree_id`: answered per IPEDS year under the CIP
    /// the program was filed under that year ([`super::program_demographics`]).
    #[schemars(
        description = "One program's degree_id at unitid (stored, or only registered with a confirmed CIP). Answers each IPEDS year under the CIP the program was filed under that year — confirmed in program_cips, else the stored guess — and says which (cip_source), where the CIP changed, and which other programs IPEDS counts in the same numbers. Needs unitid. Refuses cip_prefix, cip_codes, any group_by but cip, and the institution filters (state, control, carnegie_class, hbcu, tribal, inst_size_min, min_completions, limit). award_level comes from the confirmed row, else the degree type when that is unambiguous; pass it otherwise. A minor has no IPEDS line."
    )]
    pub degree_id: Option<String>,
}

/// A filter not every grouping applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoFilter {
    /// `carnegie_class`.
    CarnegieClass,
    /// `control`.
    Control,
    /// `state`.
    State,
    /// `hbcu`.
    Hbcu,
    /// `tribal`.
    Tribal,
    /// `inst_size_min`.
    InstSizeMin,
    /// `min_completions`.
    MinCompletions,
    /// `limit`.
    Limit,
}

impl DemoFilter {
    /// The request field's name.
    #[must_use]
    pub const fn field(self) -> &'static str {
        match self {
            Self::CarnegieClass => "carnegie_class",
            Self::Control => "control",
            Self::State => "state",
            Self::Hbcu => "hbcu",
            Self::Tribal => "tribal",
            Self::InstSizeMin => "inst_size_min",
            Self::MinCompletions => "min_completions",
            Self::Limit => "limit",
        }
    }
}

/// Filters the request sets that its grouping cannot apply, in field order.
///
/// Refused rather than ignored: `cip` is one school, so an institution-group filter would
/// be silently dropped and the answer would look like it honoured it; `total` is one
/// aggregate, so there is nothing to limit. The one list every surface refuses from.
#[must_use]
pub fn inapplicable_filters(req: &CompletionDemographicsRequest) -> Vec<DemoFilter> {
    let applies = |f: DemoFilter| match req.group_by.unwrap_or_default() {
        DemographicsGroupBy::School => true,
        DemographicsGroupBy::Total => !matches!(f, DemoFilter::MinCompletions | DemoFilter::Limit),
        DemographicsGroupBy::Cip => false,
    };
    set_filters(req)
        .into_iter()
        .filter(|&f| !applies(f))
        .collect()
}

/// Every [`DemoFilter`] the request sets, in field order — the one table of them, so a
/// filter added to the request is refused or applied the same way everywhere.
#[must_use]
pub fn set_filters(req: &CompletionDemographicsRequest) -> Vec<DemoFilter> {
    [
        (req.carnegie_class.is_some(), DemoFilter::CarnegieClass),
        (req.control.is_some(), DemoFilter::Control),
        (req.state.is_some(), DemoFilter::State),
        (req.hbcu.is_some(), DemoFilter::Hbcu),
        (req.tribal.is_some(), DemoFilter::Tribal),
        (req.inst_size_min.is_some(), DemoFilter::InstSizeMin),
        (req.min_completions.is_some(), DemoFilter::MinCompletions),
        (req.limit.is_some(), DemoFilter::Limit),
    ]
    .into_iter()
    .filter_map(|(is_set, f)| is_set.then_some(f))
    .collect()
}

/// The CIP selection: exact codes when given, else the prefix, else every CIP.
struct CipSelection<'a> {
    prefix: Option<&'a str>,
    codes: Option<Vec<String>>,
    /// How the filter is shown back to the caller.
    label: String,
}

impl<'a> CipSelection<'a> {
    fn of(req: &'a CompletionDemographicsRequest) -> Self {
        let codes = req
            .cip_codes
            .as_deref()
            .map(parse_comma_list)
            .filter(|c| !c.is_empty());
        let prefix = if codes.is_some() {
            None
        } else {
            req.cip_prefix.as_deref()
        };
        let label = match (&codes, prefix) {
            (Some(c), _) => c.join(","),
            (None, Some(p)) => p.to_string(),
            (None, None) => "(all CIPs)".to_string(),
        };
        Self {
            prefix,
            codes,
            label,
        }
    }
}

// ============================================================================
// Counts
// ============================================================================

/// The 21 demographic columns IPEDS reports, summed.
///
/// Field names are the column names, which is what the catalog queries emit — a test
/// checks each `completions_*.sql` names all of them.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
struct DemographicCounts {
    total: i64,
    total_men: i64,
    total_women: i64,
    nonresident_alien_men: i64,
    nonresident_alien_women: i64,
    hispanic_men: i64,
    hispanic_women: i64,
    american_indian_men: i64,
    american_indian_women: i64,
    asian_men: i64,
    asian_women: i64,
    black_men: i64,
    black_women: i64,
    native_hawaiian_men: i64,
    native_hawaiian_women: i64,
    white_men: i64,
    white_women: i64,
    two_or_more_men: i64,
    two_or_more_women: i64,
    unknown_race_men: i64,
    unknown_race_women: i64,
}

impl AddAssign<&Self> for DemographicCounts {
    fn add_assign(&mut self, src: &Self) {
        macro_rules! add {
            ($($field:ident),+) => { $( self.$field += src.$field; )+ };
        }
        add!(
            total,
            total_men,
            total_women,
            nonresident_alien_men,
            nonresident_alien_women,
            hispanic_men,
            hispanic_women,
            american_indian_men,
            american_indian_women,
            asian_men,
            asian_women,
            black_men,
            black_women,
            native_hawaiian_men,
            native_hawaiian_women,
            white_men,
            white_women,
            two_or_more_men,
            two_or_more_women,
            unknown_race_men,
            unknown_race_women
        );
    }
}

/// The majors the baseline counts, reported as `baseline_majors`. Before 0.9.0 every
/// baseline counted both, so a saved answer has to say.
///
/// `None` when the request asks for no baseline, and for a `major_num` IPEDS does not have,
/// which matches no completions.
fn baseline_majors(req: &CompletionDemographicsRequest) -> Option<&'static str> {
    if !wants_baseline(req) {
        return None;
    }
    match req.major_num {
        None => Some("both"),
        Some(1) => Some("first"),
        Some(2) => Some("second"),
        Some(_) => None,
    }
}

/// What the request's `URM` rows add up.
///
/// # Errors
/// A message naming the groups that do not exist.
pub(super) fn pooling(req: &CompletionDemographicsRequest) -> Result<Pooling, String> {
    Pooling::of(req.urm_groups.as_deref(), req.small_n_cutoff)
}

/// Whether the request asks for representation ratios, and so for a baseline.
fn wants_baseline(req: &CompletionDemographicsRequest) -> bool {
    req.include_representation.unwrap_or(true)
}

/// Counts of nobody, for a test elsewhere to build an answer from.
#[cfg(test)]
pub(super) fn empty_counts() -> impl Serialize {
    DemographicCounts::default()
}

/// A baseline worth dividing by: one with any completions in it.
fn usable(baseline: Option<DemographicCounts>) -> Option<DemographicCounts> {
    baseline.filter(|b| b.total > 0)
}

// ============================================================================
// Response types
// ============================================================================

/// Gender breakdown within a single racial/ethnic group.
///
/// This is the cross-tabulation layer: for each race group you can see both
/// gender parity within the group (`women_pct_within_group`) and how each
/// gender-race combination compares to the institution's overall profile
/// (`women_representation_ratio`, `men_representation_ratio`).
#[derive(Debug, Serialize)]
pub struct CrossTabRow {
    /// Racial/ethnic group (e.g. "Hispanic/Latino", "Black or African American")
    pub group: &'static str,
    /// Number of women completers in this race group
    pub women_count: i64,
    /// Number of men completers in this race group
    pub men_count: i64,
    /// % of this race group that are women — gender parity within race
    /// (e.g. 38.0 means 38 % of Hispanic CS graduates are women)
    pub women_pct_within_group: f64,
    /// Women of this race as % of **all** selected completions
    pub women_pct_of_total: f64,
    /// Men of this race as % of **all** selected completions
    pub men_pct_of_total: f64,
    /// Representation ratio for women: `(women_of_race / total) / (women_of_race_baseline /
    /// total_baseline)`. 1.0 = proportional. `None` without a baseline.
    pub women_representation_ratio: Option<f64>,
    /// Representation ratio for men (same formula as women).
    pub men_representation_ratio: Option<f64>,
}

#[derive(Debug, Serialize)]
struct DemographicsResponse {
    group_by: &'static str,
    filters: FilterSummary,
    institutions_matched: usize,
    /// See [`baseline_majors`].
    baseline_majors: Option<&'static str>,
    /// The groups the `URM` row adds up.
    urm_groups: Vec<&'static str>,
    small_n_cutoff: i64,
    total_completions: i64,
    /// See [`uptake_ratio_men_women`].
    uptake_ratio_men_women: Option<f64>,
    demographics: Vec<DemographicRepresentation>,
    /// Race × gender cross-tabulation — gender parity within each racial group
    /// and representation ratios for each gender-race combination.
    cross_tab: Vec<CrossTabRow>,
}

#[derive(Debug, Serialize)]
struct FilterSummary {
    unitid: Option<i32>,
    carnegie_class: Option<i32>,
    control: Option<i32>,
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hbcu: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tribal: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inst_size_min: Option<i32>,
    cip_prefix: String,
    award_level: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    major_num: Option<i32>,
    year: Option<i32>,
}

#[derive(Debug, Serialize)]
struct RowDemographic {
    group: String,
    count: i64,
    cip_pct: f64,
    baseline_completions: Option<i64>,
    baseline_pct: Option<f64>,
    representation_ratio: Option<f64>,
    uptake_pct: Option<f64>,
    // The rest as in [`DemographicRepresentation`].
    #[serde(skip_serializing_if = "Option::is_none")]
    normalized_pct: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pooled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    small_n: Option<bool>,
}

#[derive(Debug, Serialize)]
struct CompletionRow {
    /// Reporting cycle year (e.g. 2024 for 2023-2024). Always present.
    year: Option<i32>,
    cip_code: String,
    cip_title: Option<String>,
    award_level: Option<i32>,
    major_num: Option<i32>,
    total: i64,
    /// See [`uptake_ratio_men_women`].
    uptake_ratio_men_women: Option<f64>,
    demographics: Vec<RowDemographic>,
}

#[derive(Debug, Serialize)]
struct InstitutionCompletionsResponse {
    group_by: &'static str,
    unitid: i32,
    name: Option<String>,
    year: Option<i32>,
    award_level: Option<i32>,
    cip_prefix: String,
    /// See [`baseline_majors`].
    baseline_majors: Option<&'static str>,
    /// The groups the `URM` rows add up.
    urm_groups: Vec<&'static str>,
    small_n_cutoff: i64,
    total_rows: usize,
    note: &'static str,
    rows: Vec<CompletionRow>,
    /// Race × gender cross-tabulation aggregated across all selected CIP codes.
    cross_tab: Vec<CrossTabRow>,
}

#[derive(Debug, Serialize)]
struct SchoolDemographicsResult {
    unitid: i32,
    name: String,
    city: Option<String>,
    state: Option<String>,
    carnegie_class: Option<i32>,
    year: Option<i32>,
    total_completions: i64,
    /// See [`uptake_ratio_men_women`].
    uptake_ratio_men_women: Option<f64>,
    demographics: Vec<DemographicRepresentation>,
    /// Race × gender cross-tabulation for this school's selected completions.
    cross_tab: Vec<CrossTabRow>,
}

/// A CIP with completions at the school, suggested when the caller's filter matched none.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NearbyCip {
    cip_code: String,
    cip_title: Option<String>,
    total_completions: i64,
}

// ============================================================================
// Query params and envelopes — what the catalog queries read and return
// ============================================================================

/// What `completions_total.sql` reads from `$1`. Every key is always sent.
#[derive(Debug, Default, Serialize)]
struct TotalParams<'a> {
    unitid: Option<i32>,
    carnegie_class: Option<i32>,
    control: Option<i32>,
    state: Option<&'a str>,
    hbcu: Option<bool>,
    tribal: Option<bool>,
    inst_size_min: Option<i32>,
    cip_prefix: Option<&'a str>,
    cip_codes: Option<&'a [String]>,
    award_level: Option<i32>,
    major_num: Option<i32>,
    year: Option<i32>,
    with_baseline: bool,
}

impl<'a> TotalParams<'a> {
    fn of(req: &'a CompletionDemographicsRequest, cip: &'a CipSelection<'a>) -> Self {
        Self {
            unitid: req.unitid,
            carnegie_class: req.carnegie_class,
            control: req.control,
            state: req.state.as_deref(),
            hbcu: req.hbcu,
            tribal: req.tribal,
            inst_size_min: req.inst_size_min,
            cip_prefix: cip.prefix,
            cip_codes: cip.codes.as_deref(),
            award_level: req.award_level,
            major_num: req.major_num,
            year: req.year,
            with_baseline: wants_baseline(req),
        }
    }
}

/// What `completions_by_school.sql` reads: the total's keys plus ranking and limit.
#[derive(Debug, Default, Serialize)]
struct SchoolParams<'a> {
    #[serde(flatten)]
    common: TotalParams<'a>,
    min_completions: Option<i64>,
    limit: usize,
}

/// What `completions_by_cip.sql` reads from `$1`.
#[derive(Debug, Default, Serialize)]
struct CipParams<'a> {
    unitid: i32,
    cip_prefix: Option<&'a str>,
    cip_codes: Option<&'a [String]>,
    award_level: Option<i32>,
    major_num: Option<i32>,
    year: Option<i32>,
    with_baseline: bool,
}

/// Schools a `school` answer lists when the request does not say.
const DEFAULT_SCHOOL_LIMIT: usize = 50;

/// The most schools a `school` answer lists. `completions_by_school.sql` applies the same
/// bounds, which a test checks.
const MAX_SCHOOL_LIMIT: usize = 200;

/// `min_completions` as the query can read it: `::int`, so clamped — beyond `i32::MAX` no
/// school qualifies anyway, and an unclamped value would fail the cast (SQLSTATE 22003).
fn min_completions_param(requested: i64) -> i64 {
    requested.clamp(0, i64::from(i32::MAX))
}

/// Schools a `school` answer lists: the request's own limit, or the default, at most the cap.
fn school_limit(req: &CompletionDemographicsRequest) -> usize {
    req.limit
        .unwrap_or(DEFAULT_SCHOOL_LIMIT)
        .min(MAX_SCHOOL_LIMIT)
}

#[derive(Debug, Deserialize)]
struct TotalEnvelope {
    year: Option<i32>,
    institutions_matched: usize,
    counts: DemographicCounts,
    baseline: Option<DemographicCounts>,
}

#[derive(Debug, Deserialize)]
struct SchoolsEnvelope {
    year: Option<i32>,
    institutions_matched: usize,
    schools: Vec<SchoolRow>,
}

#[derive(Debug, Deserialize)]
struct SchoolRow {
    unitid: i32,
    name: String,
    city: Option<String>,
    state: Option<String>,
    carnegie_class: Option<i32>,
    counts: DemographicCounts,
    baseline: Option<DemographicCounts>,
}

#[derive(Debug, Deserialize)]
struct CipEnvelope {
    unitid: i32,
    name: Option<String>,
    year: Option<i32>,
    rows: Vec<CipRow>,
    baseline: Option<DemographicCounts>,
    nearby_year: Option<i32>,
    nearby_cips_with_data: Option<Vec<NearbyCip>>,
}

#[derive(Debug, Deserialize)]
struct CipRow {
    year: Option<i32>,
    cip_code: String,
    cip_title: Option<String>,
    award_level: Option<i32>,
    major_num: Option<i32>,
    #[serde(flatten)]
    counts: DemographicCounts,
}

// ============================================================================
// Entry points
// ============================================================================

/// The answer, whatever its grouping: a response, or a payload saying why there is none.
///
/// Opaque, and serialised field by field in the order the response structs declare —
/// going through a `serde_json::Value` would sort the keys alphabetically.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Demographics(Answer);

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Answer {
    Total(DemographicsResponse),
    Cip(InstitutionCompletionsResponse),
    /// The schools answer, and every no-result payload.
    Json(serde_json::Value),
}

/// Answer `req` at its grouping, as JSON.
///
/// A result with nothing in it — no institution matched, no completions for the filters —
/// is an `Ok` payload with an `error` or `note` saying so.
/// Callers are expected to have refused [`inapplicable_filters`] already; [`execute_json`]
/// does.
///
/// # Errors
/// [`SqlError`] when the query does not run or its answer does not decode.
pub async fn execute(
    client: &DbClient,
    req: &CompletionDemographicsRequest,
) -> Result<Demographics, SqlError> {
    let pooling = match pooling(req) {
        Ok(pooling) => pooling,
        Err(message) => {
            return Ok(Demographics(Answer::Json(serde_json::json!({
                "error": message,
                "code": error_code::BAD_ARGUMENTS,
            }))));
        }
    };
    let cip = CipSelection::of(req);
    match req.group_by.unwrap_or_default() {
        DemographicsGroupBy::Total => {
            let params = TotalParams::of(req, &cip);
            let env = catalog::run_one(client, &catalog::COMPLETIONS_TOTAL, &params).await?;
            Ok(Demographics(total_response(env, req, cip.label, &pooling)))
        }
        DemographicsGroupBy::School => {
            let params = SchoolParams {
                common: TotalParams::of(req, &cip),
                min_completions: req.min_completions.map(min_completions_param),
                limit: school_limit(req),
            };
            let env = catalog::run_one(client, &catalog::COMPLETIONS_BY_SCHOOL, &params).await?;
            Ok(Demographics(schools_response(
                env, req, &cip.label, &pooling,
            )))
        }
        DemographicsGroupBy::Cip => {
            let Some(unitid) = req.unitid else {
                return Ok(Demographics(Answer::Json(serde_json::json!({
                    "error": "group_by cip needs unitid: per-CIP rows are scoped to one institution",
                    "code": error_code::BAD_ARGUMENTS,
                    "tip": "Pass unitid, or group by school to compare institutions",
                }))));
            };
            let params = CipParams {
                unitid,
                cip_prefix: cip.prefix,
                cip_codes: cip.codes.as_deref(),
                award_level: req.award_level,
                major_num: req.major_num,
                year: req.year,
                with_baseline: wants_baseline(req),
            };
            let env = catalog::run_one(client, &catalog::COMPLETIONS_BY_CIP, &params).await?;
            Ok(Demographics(cip_response(env, req, cip.label, &pooling)))
        }
    }
}

/// [`execute`] as pretty JSON, refusing inapplicable filters by field name first.
pub async fn execute_json(client: &Arc<DbClient>, req: CompletionDemographicsRequest) -> String {
    if req.degree_id.is_some() {
        return super::program_demographics::execute_json(client, &req).await;
    }
    let refused = inapplicable_filters(&req);
    if !refused.is_empty() {
        let names: Vec<&str> = refused.iter().map(|f| f.field()).collect();
        let grouping = req.group_by.unwrap_or_default().as_str();
        return serde_json::json!({
            "error": format!("group_by {grouping} cannot apply {}", names.join(", ")),
            "code": error_code::BAD_ARGUMENTS,
            "group_by": grouping,
            "unsupported": names,
        })
        .to_string();
    }
    match execute(client, &req).await {
        Ok(answer) => to_json_pretty(&answer),
        Err(e) => e.to_json_value(client.endpoint()).to_string(),
    }
}

// ============================================================================
// Envelope → response
// ============================================================================

fn total_response(
    env: TotalEnvelope,
    req: &CompletionDemographicsRequest,
    cip_label: String,
    pooling: &Pooling,
) -> Answer {
    if env.institutions_matched == 0 {
        return Answer::Json(serde_json::json!({
            "error": "No institutions found matching the given filters",
            "suggestion": "Try broadening institution filters (carnegie_class, control, state, unitid)"
        }));
    }
    if env.counts.total == 0 {
        return Answer::Json(serde_json::json!({
            "total_rows": 0,
            "note": "No completion records found for the given filters",
            "institutions_checked": env.institutions_matched,
            "cip_filter": cip_label,
            "year": env.year,
        }));
    }
    let baseline = usable(env.baseline);
    Answer::Total(DemographicsResponse {
        group_by: DemographicsGroupBy::Total.as_str(),
        filters: FilterSummary {
            unitid: req.unitid,
            carnegie_class: req.carnegie_class,
            control: req.control,
            state: req.state.clone(),
            hbcu: req.hbcu,
            tribal: req.tribal,
            inst_size_min: req.inst_size_min,
            cip_prefix: cip_label,
            award_level: req.award_level,
            major_num: req.major_num,
            year: env.year,
        },
        institutions_matched: env.institutions_matched,
        baseline_majors: baseline_majors(req),
        urm_groups: pooling.labels(),
        small_n_cutoff: pooling.small_n_cutoff,
        total_completions: env.counts.total,
        uptake_ratio_men_women: uptake_ratio_men_women(&env.counts, baseline.as_ref()),
        demographics: build_demographics(&env.counts, baseline.as_ref(), pooling),
        cross_tab: build_cross_tab(&env.counts, baseline.as_ref()),
    })
}

fn schools_response(
    env: SchoolsEnvelope,
    req: &CompletionDemographicsRequest,
    cip_label: &str,
    pooling: &Pooling,
) -> Answer {
    if env.institutions_matched == 0 {
        let suggestion = if req.unitid.is_some() {
            "Check that the unitid is correct (search institutions to find it)"
        } else {
            "Try broadening carnegie_class, control, state, or inst_size_min filters"
        };
        return Answer::Json(serde_json::json!({
            "error": "No institutions matched the given filters",
            "suggestion": suggestion
        }));
    }
    let year = env.year;
    let schools: Vec<SchoolDemographicsResult> = env
        .schools
        .into_iter()
        .map(|s| {
            let baseline = usable(s.baseline);
            SchoolDemographicsResult {
                unitid: s.unitid,
                name: s.name,
                city: s.city,
                state: s.state,
                carnegie_class: s.carnegie_class,
                year,
                total_completions: s.counts.total,
                uptake_ratio_men_women: uptake_ratio_men_women(&s.counts, baseline.as_ref()),
                demographics: build_demographics(&s.counts, baseline.as_ref(), pooling),
                cross_tab: build_cross_tab(&s.counts, baseline.as_ref()),
            }
        })
        .collect();
    Answer::Json(serde_json::json!({
        "group_by": DemographicsGroupBy::School.as_str(),
        "count": schools.len(),
        "institutions_matched": env.institutions_matched,
        "baseline_majors": baseline_majors(req),
        "urm_groups": pooling.labels(),
        "small_n_cutoff": pooling.small_n_cutoff,
        "filters": {
            "unitid": req.unitid,
            "carnegie_class": req.carnegie_class,
            "control": req.control,
            "state": req.state,
            "hbcu": req.hbcu,
            "tribal": req.tribal,
            "inst_size_min": req.inst_size_min,
            "cip_filter": cip_label,
            "award_level": req.award_level,
            "major_num": req.major_num,
            "year": year,
        },
        "schools": schools
    }))
}

fn cip_response(
    env: CipEnvelope,
    req: &CompletionDemographicsRequest,
    cip_label: String,
    pooling: &Pooling,
) -> Answer {
    if env.rows.is_empty() {
        return Answer::Json(serde_json::json!({
            "group_by": DemographicsGroupBy::Cip.as_str(),
            "unitid": env.unitid,
            "name": env.name,
            "year": env.year,
            "award_level": req.award_level,
            "cip_prefix": cip_label,
            "total_rows": 0,
            "note": "No completion records found for the given filters",
            // The year the suggestions describe: the requested one, or the school's latest.
            "nearby_year": env.nearby_year,
            "nearby_cips_with_data": env.nearby_cips_with_data.unwrap_or_default(),
        }));
    }
    let baseline = usable(env.baseline);
    let mut selected = DemographicCounts::default();
    for row in &env.rows {
        selected += &row.counts;
    }
    let rows: Vec<CompletionRow> = env
        .rows
        .into_iter()
        .map(|row| build_completion_row(row, baseline.as_ref(), pooling))
        .collect();
    Answer::Cip(InstitutionCompletionsResponse {
        group_by: DemographicsGroupBy::Cip.as_str(),
        unitid: env.unitid,
        name: env.name,
        year: env.year,
        award_level: req.award_level,
        cip_prefix: cip_label,
        baseline_majors: baseline_majors(req),
        urm_groups: pooling.labels(),
        small_n_cutoff: pooling.small_n_cutoff,
        total_rows: rows.len(),
        note: cip_note(req),
        rows,
        cross_tab: build_cross_tab(&selected, baseline.as_ref()),
    })
}

/// What a `cip` row is compared with. A row is one award level and one major number, so a
/// request that leaves either open gets a baseline wider than its rows, which comes first:
/// a table shows only the start of a long note.
fn cip_note(req: &CompletionDemographicsRequest) -> &'static str {
    if !wants_baseline(req) {
        "counts and shares only: no comparison with the school was asked for"
    } else if req.award_level.is_some() && req.major_num.is_some() {
        "baseline_pct, the ratios, normalized_pct and uptake compare each CIP row with the school's completions across all CIPs"
    } else {
        "pass award_level and major_num to compare like with like: a row is one of each, and the baseline covers every one not filtered. baseline_pct, the ratios, normalized_pct and uptake compare each CIP row with the school's completions across all CIPs"
    }
}

/// One CIP row with its demographic breakdown against the school baseline.
fn build_completion_row(
    row: CipRow,
    school: Option<&DemographicCounts>,
    pooling: &Pooling,
) -> CompletionRow {
    CompletionRow {
        year: row.year,
        uptake_ratio_men_women: uptake_ratio_men_women(&row.counts, school),
        demographics: build_row_demographics(&row.counts, school, pooling),
        cip_code: row.cip_code,
        cip_title: row.cip_title,
        award_level: row.award_level,
        major_num: row.major_num,
        total: row.counts.total,
    }
}

/// Per-group breakdown of one CIP row, compared with the school baseline.
fn build_row_demographics(
    row: &DemographicCounts,
    school: Option<&DemographicCounts>,
    pooling: &Pooling,
) -> Vec<RowDemographic> {
    compare_groups(row, school, pooling)
        .into_iter()
        .map(|g| RowDemographic {
            group: g.label.to_string(),
            count: g.count,
            cip_pct: g.pct,
            baseline_completions: g.baseline_count,
            baseline_pct: g.baseline_pct,
            representation_ratio: g.ratio,
            uptake_pct: g.uptake_pct,
            normalized_pct: g.normalized_pct,
            pooled: g.pooled,
            small_n: g.small_n,
        })
        .collect()
}

// ============================================================================
// Shared presentation math
// ============================================================================

/// One row of a demographics answer: a group and its graduates.
struct Group {
    label: &'static str,
    count: i64,
    kind: GroupKind,
}

/// Which fields a group's row has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Gender,
    Race,
    Pooled,
}

/// The name of the row that adds up the underrepresented minority groups.
const URM_LABEL: &str = "URM";

/// One racial/ethnic group's completions.
struct RaceCounts {
    men: i64,
    women: i64,
}

impl RaceCounts {
    const fn total(&self) -> i64 {
        self.men + self.women
    }
}

impl DemographicCounts {
    /// One group's completions, from its own columns.
    const fn race(&self, race: Race) -> RaceCounts {
        let (men, women) = match race {
            Race::Hispanic => (self.hispanic_men, self.hispanic_women),
            Race::Black => (self.black_men, self.black_women),
            Race::Asian => (self.asian_men, self.asian_women),
            Race::White => (self.white_men, self.white_women),
            Race::AmericanIndian => (self.american_indian_men, self.american_indian_women),
            Race::NativeHawaiian => (self.native_hawaiian_men, self.native_hawaiian_women),
            Race::TwoOrMore => (self.two_or_more_men, self.two_or_more_women),
            Race::NonresidentAlien => (self.nonresident_alien_men, self.nonresident_alien_women),
            Race::Unknown => (self.unknown_race_men, self.unknown_race_women),
        };
        RaceCounts { men, women }
    }

    /// Women, men, each racial/ethnic group, then the groups `pooling` adds up: the rows of
    /// a demographics answer.
    fn groups(&self, pooling: &Pooling) -> Vec<Group> {
        let row = |label, count, kind| Group { label, count, kind };
        let races = Race::ALL.map(|r| row(r.label(), self.race(r).total(), GroupKind::Race));
        let pooled = pooling.groups.iter().map(|&r| self.race(r).total()).sum();
        [
            row("Women", self.total_women, GroupKind::Gender),
            row("Men", self.total_men, GroupKind::Gender),
        ]
        .into_iter()
        .chain(races)
        .chain([row(URM_LABEL, pooled, GroupKind::Pooled)])
        .collect()
    }
}

/// One group's share of the selected completions, beside its share of the baseline.
struct GroupComparison {
    label: &'static str,
    count: i64,
    pct: f64,
    baseline_count: Option<i64>,
    baseline_pct: Option<f64>,
    ratio: Option<f64>,
    uptake_pct: Option<f64>,
    normalized_pct: Option<f64>,
    pooled: bool,
    small_n: Option<bool>,
}

/// Every group of `counts` ([`DemographicCounts::groups`]) compared with `baseline`.
fn compare_groups(
    counts: &DemographicCounts,
    baseline: Option<&DemographicCounts>,
    pooling: &Pooling,
) -> Vec<GroupComparison> {
    let baseline_groups = baseline.map(|b| b.groups(pooling));
    counts
        .groups(pooling)
        .into_iter()
        .enumerate()
        .map(|(i, Group { label, count, kind })| {
            let against = baseline.zip(baseline_groups.as_ref());
            let raw = against.map(|(school, groups)| GroupCounts {
                group_in_field: count,
                field: counts.total,
                group_in_school: groups[i].count,
                school: school.total,
            });
            let share = pct(count, counts.total);
            let baseline_pct = raw.map(|r| pct(r.group_in_school, r.school));
            let mut row = GroupComparison {
                label,
                count,
                pct: share,
                baseline_count: raw.map(|r| r.group_in_school),
                baseline_pct,
                ratio: baseline_pct.and_then(|bp| representation_ratio(share, bp)),
                uptake_pct: raw.and_then(GroupCounts::uptake_pct),
                normalized_pct: None,
                pooled: kind == GroupKind::Pooled,
                small_n: None,
            };
            match (kind, raw) {
                (GroupKind::Gender, Some(raw)) => row.normalized_pct = raw.normalized_pct(),
                (GroupKind::Pooled, Some(raw)) => {
                    // From the counts. The other rows keep the ratio of their rounded
                    // percentages: changing it would move answers people have saved.
                    row.ratio = raw.representation_ratio();
                    row.small_n = Some(raw.expects_fewer_than(pooling.small_n_cutoff));
                }
                (GroupKind::Race, _) | (_, None) => {}
            }
            row
        })
        .collect()
}

/// Men's uptake of the field over women's: 2.0 means men take it at twice women's rate.
/// `None` without a baseline, when no women took the field, and when the baseline has no men.
fn uptake_ratio_men_women(
    counts: &DemographicCounts,
    baseline: Option<&DemographicCounts>,
) -> Option<f64> {
    let baseline = baseline?;
    let group = |group_in_field, group_in_school| GroupCounts {
        group_in_field,
        field: counts.total,
        group_in_school,
        school: baseline.total,
    };
    let men = group(counts.total_men, baseline.total_men);
    men.uptake_over(group(counts.total_women, baseline.total_women))
}

/// Build the race × gender cross-tabulation from aggregated demographic counts.
///
/// For each racial/ethnic group this produces:
/// - `women_pct_within_group` — gender balance within the race (e.g. "38 % of Hispanic CS grads are women")
/// - `women/men_pct_of_total` — each gender-race cell as share of all selected completions
/// - `women/men_representation_ratio` — cell vs the baseline (none without one)
fn build_cross_tab(c: &DemographicCounts, inst: Option<&DemographicCounts>) -> Vec<CrossTabRow> {
    Race::ALL
        .into_iter()
        .map(|race| {
            let cell = c.race(race);
            let women_pct_of_total = pct(cell.women, c.total);
            let men_pct_of_total = pct(cell.men, c.total);
            let ratio = |share: f64, count: fn(&RaceCounts) -> i64| {
                let inst = inst?;
                representation_ratio(share, pct(count(&inst.race(race)), inst.total))
            };
            CrossTabRow {
                group: race.label(),
                women_count: cell.women,
                men_count: cell.men,
                women_pct_within_group: pct(cell.women, cell.total()),
                women_pct_of_total,
                men_pct_of_total,
                women_representation_ratio: ratio(women_pct_of_total, |r| r.women),
                men_representation_ratio: ratio(men_pct_of_total, |r| r.men),
            }
        })
        .collect()
}

fn pct(part: i64, total: i64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let result = part as f64 / total as f64 * 10_000.0;
    result.round() / 100.0
}

fn representation_ratio(comp_pct: f64, baseline_pct: f64) -> Option<f64> {
    if baseline_pct < 0.001 {
        None
    } else {
        Some((comp_pct / baseline_pct * 100.0).round() / 100.0)
    }
}

fn build_demographics(
    c: &DemographicCounts,
    baseline: Option<&DemographicCounts>,
    pooling: &Pooling,
) -> Vec<DemographicRepresentation> {
    compare_groups(c, baseline, pooling)
        .into_iter()
        .map(|g| DemographicRepresentation {
            group: g.label.to_string(),
            completions: g.count,
            total_completions: c.total,
            completion_pct: g.pct,
            baseline_completions: g.baseline_count,
            baseline_total: baseline.map(|b| b.total),
            baseline_pct: g.baseline_pct,
            representation_ratio: g.ratio,
            uptake_pct: g.uptake_pct,
            normalized_pct: g.normalized_pct,
            pooled: g.pooled,
            small_n: g.small_n,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::sql::prepare_query_text;
    use super::*;

    /// Assert two floats are equal within a small epsilon. Avoids `float_cmp` lint
    /// on `assert_eq!` while keeping test assertions readable.
    #[track_caller]
    fn assert_float_eq(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "float mismatch: {actual} != {expected}"
        );
    }

    #[track_caller]
    fn assert_float_opt_eq(actual: Option<f64>, expected: Option<f64>) {
        match (actual, expected) {
            (Some(a), Some(e)) => assert_float_eq(a, e),
            (None, None) => {}
            _ => panic!("float option mismatch: {actual:?} != {expected:?}"),
        }
    }

    use crate::core::database::ipeds::ingest::GRAND_TOTAL_CIP;

    fn to_json(answer: impl Serialize) -> serde_json::Value {
        serde_json::to_value(answer).expect("answer serialises")
    }

    fn counts(total: i64, men: i64, women: i64) -> DemographicCounts {
        DemographicCounts {
            total,
            total_men: men,
            total_women: women,
            white_men: men,
            white_women: women,
            ..Default::default()
        }
    }

    fn cip_row(cip_code: &str, title: Option<&str>, c: DemographicCounts) -> CipRow {
        CipRow {
            year: Some(2024),
            cip_code: cip_code.to_string(),
            cip_title: title.map(str::to_string),
            award_level: Some(5),
            major_num: Some(1),
            counts: c,
        }
    }

    fn urm() -> Pooling {
        Pooling::of(None, None).expect("the default groups exist")
    }

    fn request(group_by: DemographicsGroupBy) -> CompletionDemographicsRequest {
        CompletionDemographicsRequest {
            group_by: Some(group_by),
            ..Default::default()
        }
    }

    // ── catalog agreement ────────────────────────────────────────────────────

    const COMPLETIONS_QUERIES: [&catalog::NamedQuery; 3] = [
        &catalog::COMPLETIONS_TOTAL,
        &catalog::COMPLETIONS_BY_SCHOOL,
        &catalog::COMPLETIONS_BY_CIP,
    ];

    #[test]
    fn each_params_struct_sends_exactly_the_keys_its_query_reads() {
        catalog::assert_params_match(&catalog::COMPLETIONS_TOTAL, &TotalParams::default());
        catalog::assert_params_match(&catalog::COMPLETIONS_BY_SCHOOL, &SchoolParams::default());
        catalog::assert_params_match(&catalog::COMPLETIONS_BY_CIP, &CipParams::default());
    }

    #[test]
    fn every_completions_query_emits_all_21_demographic_columns() {
        // A column a query forgets to emit is a decode failure at run time, since
        // `DemographicCounts` has no defaults; this catches it before then.
        let fields = serde_json::to_value(DemographicCounts::default()).expect("encode");
        for query in COMPLETIONS_QUERIES {
            for field in fields.as_object().expect("object").keys() {
                assert!(
                    query.sql.contains(&format!(" AS {field}")),
                    "{} does not emit {field}",
                    query.name
                );
            }
            let excluded = format!("cip_code <> '{GRAND_TOTAL_CIP}'");
            assert_eq!(
                query.sql.matches("FROM completions c").count(),
                query.sql.matches(excluded.as_str()).count(),
                "{}: every scan of completions must leave out the CIP 99 grand totals",
                query.name
            );
        }
    }

    #[test]
    fn every_scan_of_completions_applies_the_major_filter() {
        // A baseline that ignores it compares first majors with first and second majors
        // together, so its ratios describe two different populations.
        for query in COMPLETIONS_QUERIES {
            assert_eq!(
                query.sql.matches("FROM completions c").count(),
                query
                    .sql
                    .matches("(arg.major_num IS NULL OR c.major_num = arg.major_num)")
                    .count(),
                "{}: a scan of completions leaves out the major_num filter",
                query.name
            );
        }
    }

    // ── request handling ─────────────────────────────────────────────────────

    #[test]
    fn inapplicable_filters_refuse_what_each_grouping_cannot_apply() {
        let mut req = CompletionDemographicsRequest {
            carnegie_class: Some(15),
            state: Some("MA".into()),
            hbcu: Some(true),
            limit: Some(10),
            min_completions: Some(5),
            ..Default::default()
        };
        req.group_by = Some(DemographicsGroupBy::School);
        assert!(
            inapplicable_filters(&req).is_empty(),
            "school applies every filter"
        );

        req.group_by = Some(DemographicsGroupBy::Total);
        assert_eq!(
            inapplicable_filters(&req),
            [DemoFilter::MinCompletions, DemoFilter::Limit],
            "total applies hbcu and the other institution filters"
        );

        req.group_by = Some(DemographicsGroupBy::Cip);
        let refused: Vec<&str> = inapplicable_filters(&req)
            .iter()
            .map(|f| f.field())
            .collect();
        assert_eq!(
            refused,
            [
                "carnegie_class",
                "state",
                "hbcu",
                "min_completions",
                "limit"
            ]
        );

        crate::test_util::assert_empty(&inapplicable_filters(&request(DemographicsGroupBy::Cip)));
    }

    #[test]
    fn exact_cip_codes_take_priority_over_a_prefix() {
        let req = CompletionDemographicsRequest {
            cip_prefix: Some("11.".into()),
            cip_codes: Some("11.0101, 11.0701".into()),
            ..Default::default()
        };
        let cip = CipSelection::of(&req);
        assert_eq!(cip.prefix, None);
        assert_eq!(
            cip.codes.as_deref(),
            Some(&["11.0101".to_string(), "11.0701".to_string()][..])
        );
        assert_eq!(cip.label, "11.0101,11.0701");

        let only_prefix = CompletionDemographicsRequest {
            cip_prefix: Some("11.".into()),
            cip_codes: Some(" , ".into()),
            ..Default::default()
        };
        let cip = CipSelection::of(&only_prefix);
        assert_eq!((cip.prefix, cip.codes.is_none()), (Some("11."), true));
        assert_eq!(
            CipSelection::of(&CompletionDemographicsRequest::default()).label,
            "(all CIPs)"
        );
    }

    #[test]
    fn group_by_reads_and_defaults_the_way_callers_write_it() {
        let req: CompletionDemographicsRequest =
            serde_json::from_value(serde_json::json!({ "group_by": "school" })).expect("decode");
        assert_eq!(req.group_by, Some(DemographicsGroupBy::School));
        assert_eq!(
            CompletionDemographicsRequest::default()
                .group_by
                .unwrap_or_default(),
            DemographicsGroupBy::Total
        );
    }

    #[test]
    fn school_limit_defaults_and_caps_the_same_in_rust_and_sql() {
        let mut req = request(DemographicsGroupBy::School);
        assert_eq!(school_limit(&req), DEFAULT_SCHOOL_LIMIT);
        req.limit = Some(1_000);
        assert_eq!(school_limit(&req), MAX_SCHOOL_LIMIT);
        assert!(
            catalog::COMPLETIONS_BY_SCHOOL.sql.contains(&format!(
                "least(coalesce(lim, {DEFAULT_SCHOOL_LIMIT}), {MAX_SCHOOL_LIMIT})"
            )),
            "completions_by_school.sql must bound the limit as Rust does"
        );
    }

    #[test]
    fn total_and_school_match_institutions_and_pick_the_year_identically() {
        // The two files repeat these CTEs (catalog queries are compiled in verbatim, with
        // no templating). If they drifted, `total` and `school` would silently disagree
        // about which schools matched or which year was reported.
        let blocks = |sql: &str| -> String {
            let code: String = crate::core::query::sql::lex(sql)
                .into_iter()
                .filter(|(kind, _)| *kind != crate::core::query::sql::Span::Comment)
                .map(|(_, t)| t)
                .collect();
            let start = code.find("matched AS (").expect("matched CTE");
            let end = code.find("yr AS (").expect("yr CTE");
            let end = end + code[end..].find("\n)").expect("yr CTE closes");
            code[start..end]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            blocks(catalog::COMPLETIONS_TOTAL.sql),
            blocks(catalog::COMPLETIONS_BY_SCHOOL.sql)
        );
    }

    #[test]
    fn min_completions_is_clamped_to_what_the_query_can_read() {
        assert_eq!(min_completions_param(i64::MAX), i64::from(i32::MAX));
        assert_eq!(min_completions_param(-5), 0);
        assert_eq!(min_completions_param(20), 20);
    }

    /// A client that fails any query it is asked to run: nothing is listening on port 9.
    fn offline() -> Arc<DbClient> {
        Arc::new(DbClient::new("http://127.0.0.1:9", "anon", "jwt".into()).expect("stub client"))
    }

    #[tokio::test]
    async fn execute_json_refuses_inapplicable_filters_by_field_before_querying() {
        let req = CompletionDemographicsRequest {
            group_by: Some(DemographicsGroupBy::Cip),
            unitid: Some(1),
            state: Some("MA".into()),
            limit: Some(5),
            ..Default::default()
        };
        let v: serde_json::Value =
            serde_json::from_str(&execute_json(&offline(), req).await).expect("json");
        assert_eq!(v["unsupported"], serde_json::json!(["state", "limit"]));
        assert_eq!(v["group_by"], "cip");
    }

    #[tokio::test]
    async fn cip_without_unitid_is_an_error_payload_not_a_query() {
        let out = execute(&offline(), &request(DemographicsGroupBy::Cip))
            .await
            .expect("answered without a query");
        let out = to_json(out);
        assert!(out["error"].as_str().unwrap().contains("unitid"), "{out}");
        assert_eq!(out["code"], error_code::BAD_ARGUMENTS, "{out}");
    }

    #[test]
    fn a_response_keeps_its_declared_field_order() {
        // Through a `serde_json::Value` the keys would come out sorted, putting
        // `cross_tab` first; the text a reader sees follows the struct instead.
        let env = TotalEnvelope {
            year: Some(2024),
            institutions_matched: 1,
            counts: counts(10, 5, 5),
            baseline: None,
        };
        let text = to_json_pretty(&Demographics(total_response(
            env,
            &request(DemographicsGroupBy::Total),
            "11.".into(),
            &urm(),
        )));
        let at = |key: &str| text.find(&format!("\"{key}\"")).expect(key);
        assert!(
            at("group_by") < at("filters") && at("filters") < at("cross_tab"),
            "{text}"
        );
    }

    // ── envelope → response ─────────────────────────────────────────────────

    #[test]
    fn a_total_envelope_becomes_demographics_with_ratios_against_its_baseline() {
        let env: TotalEnvelope = serde_json::from_value(serde_json::json!({
            "year": 2024,
            "institutions_matched": 3,
            "counts": serde_json::to_value(counts(100, 60, 40)).unwrap(),
            "baseline": serde_json::to_value(counts(1000, 600, 400)).unwrap(),
        }))
        .expect("envelope decodes");
        let out = to_json(total_response(
            env,
            &request(DemographicsGroupBy::Total),
            "11.".into(),
            &urm(),
        ));
        assert_eq!(out["group_by"], "total");
        assert_eq!(out["institutions_matched"], 3);
        assert_eq!(out["total_completions"], 100);
        assert_eq!(out["filters"]["year"], 2024);
        assert_eq!(out["filters"]["cip_prefix"], "11.");
        let women = &out["demographics"][0];
        assert_eq!(women["group"], "Women");
        assert_eq!(women["representation_ratio"], 1.0);
    }

    /// Colorado State's bachelor's first majors in 2025, in computing (CIP 11.0101 and
    /// 11.0701) and in every field. Each group's graduates are all in its men column: only
    /// the sums are read here.
    fn colorado_state_2025() -> (DemographicCounts, DemographicCounts) {
        let field = DemographicCounts {
            total: 276,
            total_men: 232,
            total_women: 44,
            hispanic_men: 35,
            black_men: 4,
            two_or_more_men: 10,
            ..Default::default()
        };
        let school = DemographicCounts {
            total: 5492,
            total_men: 2423,
            total_women: 3069,
            hispanic_men: 784,
            black_men: 94,
            american_indian_men: 22,
            native_hawaiian_men: 9,
            two_or_more_men: 258,
            ..Default::default()
        };
        (field, school)
    }

    /// Answer `req` at every grouping from a stub that has one school, and return what each
    /// query was sent beside what the caller gets.
    async fn ask_every_grouping(
        req: &CompletionDemographicsRequest,
    ) -> Vec<(serde_json::Value, serde_json::Value)> {
        let (field, school) = colorado_state_2025();
        let field = serde_json::to_value(field).unwrap();
        // The queries return a null baseline unless asked for one.
        let school = wants_baseline(req).then_some(school);
        let school = serde_json::to_value(school).unwrap();
        let mut row = field.clone();
        row["cip_code"] = "11.0701".into();
        let envelope = serde_json::json!([{
            "year": 2024, "unitid": 1, "institutions_matched": 1,
            "counts": field, "baseline": school, "rows": [row],
            "schools": [{ "unitid": 1, "name": "Example", "counts": field, "baseline": school }],
        }]);
        let backend =
            crate::core::database::test_backend::routed(vec![("/rpc/", envelope.to_string())])
                .await;
        let mut asked = Vec::new();
        for group_by in [
            DemographicsGroupBy::Total,
            DemographicsGroupBy::School,
            DemographicsGroupBy::Cip,
        ] {
            let req = CompletionDemographicsRequest {
                group_by: Some(group_by),
                unitid: Some(1),
                major_num: req.major_num,
                include_representation: req.include_representation,
                urm_groups: req.urm_groups.clone(),
                small_n_cutoff: req.small_n_cutoff,
                ..Default::default()
            };
            let answer = execute(&backend.client, &req).await.expect("answered");
            let query = match group_by {
                DemographicsGroupBy::Total => &catalog::COMPLETIONS_TOTAL,
                DemographicsGroupBy::School => &catalog::COMPLETIONS_BY_SCHOOL,
                DemographicsGroupBy::Cip => &catalog::COMPLETIONS_BY_CIP,
            };
            let asked_for = backend.queries_sent().pop();
            assert_eq!(
                asked_for,
                Some(prepare_query_text(query.sql)),
                "{group_by:?}"
            );
            let sent = backend.params_sent().pop().expect("one query a grouping");
            asked.push((sent, to_json(answer)));
        }
        asked
    }

    #[tokio::test]
    async fn the_major_filter_reaches_the_query_and_the_answer_names_it() {
        for (major_num, named) in [(None, "both"), (Some(1), "first"), (Some(2), "second")] {
            let req = CompletionDemographicsRequest {
                major_num,
                ..Default::default()
            };
            for (sent, answer) in ask_every_grouping(&req).await {
                assert_eq!(sent["major_num"], serde_json::json!(major_num), "{sent}");
                assert_eq!(sent["with_baseline"], true, "{sent}");
                assert_eq!(answer["baseline_majors"], named, "{answer}");
            }
        }
    }

    /// The rows that list one entry per group, whatever the grouping calls their parent.
    fn group_rows(answer: &serde_json::Value) -> &Vec<serde_json::Value> {
        [
            &answer["demographics"],
            &answer["schools"][0]["demographics"],
            &answer["rows"][0]["demographics"],
        ]
        .into_iter()
        .find_map(serde_json::Value::as_array)
        .expect("an answer lists its groups")
    }

    #[tokio::test]
    async fn only_women_and_men_rows_have_a_normalized_percentage_at_every_grouping() {
        for include in [true, false] {
            let req = CompletionDemographicsRequest {
                include_representation: Some(include),
                ..Default::default()
            };
            for (_, answer) in ask_every_grouping(&req).await {
                let given: Vec<_> = group_rows(&answer)
                    .iter()
                    .filter_map(|row| Some((row["group"].as_str()?, row.get("normalized_pct")?)))
                    .map(|(group, index)| (group, index.as_f64()))
                    .collect();
                let expected = [("Women", Some(14.26)), ("Men", Some(95.26))];
                assert_eq!(given, &expected[..if include { 2 } else { 0 }], "{answer}");
            }
        }
    }

    #[tokio::test]
    async fn every_grouping_ends_with_one_pooled_urm_row() {
        // 39 of 276 against 909 of 5,492: 14.13% and 16.55%, a ratio of 0.854. Averaging the
        // four groups' own ratios would give 0.43.
        for (_, answer) in ask_every_grouping(&CompletionDemographicsRequest::default()).await {
            let rows = group_rows(&answer);
            let (urm, others) = rows.split_last().unwrap();
            assert_eq!(
                (urm["group"].as_str(), urm["pooled"].as_bool()),
                (Some("URM"), Some(true))
            );
            assert!(
                others.iter().all(|row| row.get("pooled").is_none()),
                "{answer}"
            );
            let graduates = urm.get("completions").or_else(|| urm.get("count"));
            assert_eq!(graduates, Some(&39.into()), "{urm}");
            assert_eq!(urm["baseline_completions"], 909, "{urm}");
            assert_eq!(urm["baseline_pct"], 16.55, "{urm}");
            assert_eq!(urm["representation_ratio"], 0.85, "{urm}");
            assert_eq!(urm["small_n"], false, "46 URM graduates expected: {urm}");
            assert_eq!(urm.get("normalized_pct"), None, "{urm}");
            assert_eq!(
                answer["urm_groups"],
                serde_json::json!([
                    "Hispanic/Latino",
                    "Black or African American",
                    "American Indian/Alaska Native",
                    "Native Hawaiian/Pacific Islander"
                ])
            );
            assert_eq!(answer["small_n_cutoff"], 10);
        }
    }

    #[tokio::test]
    async fn the_groups_pooled_and_the_small_n_cutoff_can_be_chosen() {
        // The school's rate gives 276 * 909 / 5492 = 45.7 expected URM graduates.
        for (cutoff, small) in [(45, false), (46, true)] {
            let req = CompletionDemographicsRequest {
                small_n_cutoff: Some(cutoff),
                ..Default::default()
            };
            for (_, answer) in ask_every_grouping(&req).await {
                assert_eq!(
                    group_rows(&answer).last().unwrap()["small_n"],
                    small,
                    "{answer}"
                );
                assert_eq!(answer["small_n_cutoff"], cutoff, "{answer}");
            }
        }
        // The four and Two or More Races: 49 of 276 against 1,167 of 5,492 is 0.836. The last
        // two alone, 10 against 267, are 0.745, where their rounded percentages give 0.74.
        for (groups, last, ratio) in [
            (
                "hispanic,black,american_indian,native_hawaiian,two_or_more",
                "Two or More Races",
                0.84,
            ),
            ("two_or_more,native_hawaiian", "Two or More Races", 0.75),
        ] {
            let req = CompletionDemographicsRequest {
                urm_groups: Some(groups.into()),
                ..Default::default()
            };
            for (_, answer) in ask_every_grouping(&req).await {
                let urm = group_rows(&answer).last().unwrap();
                assert_eq!(urm["representation_ratio"], ratio, "{urm}");
                let pooled = answer["urm_groups"].as_array().unwrap();
                assert_eq!(pooled.last().unwrap(), last, "{answer}");
            }
        }
    }

    /// The ratio of men's uptake to women's, read from the object that holds the list of
    /// groups: the first school, the first CIP row, or the answer itself.
    fn uptake_ratio(answer: &serde_json::Value) -> Option<&serde_json::Value> {
        [&answer["schools"][0], &answer["rows"][0], answer]
            .into_iter()
            .find(|holder| holder.is_object())?
            .get("uptake_ratio_men_women")
    }

    #[tokio::test]
    async fn every_row_has_its_uptake_and_every_list_of_groups_one_ratio() {
        for (_, answer) in ask_every_grouping(&CompletionDemographicsRequest::default()).await {
            let given: Vec<_> = group_rows(&answer)
                .iter()
                .map(|row| (row["group"].as_str().unwrap(), row["uptake_pct"].as_f64()))
                .collect();
            assert_eq!(
                given,
                [
                    ("Women", Some(1.43)),
                    ("Men", Some(9.57)),
                    ("Hispanic/Latino", Some(4.46)),
                    ("Black or African American", Some(4.26)),
                    // Nobody at the school in this stub, so there is nothing to divide by.
                    ("Asian", None),
                    ("White", None),
                    ("American Indian/Alaska Native", Some(0.0)),
                    ("Native Hawaiian/Pacific Islander", Some(0.0)),
                    ("Two or More Races", Some(3.88)),
                    ("Nonresident Alien", None),
                    ("Unknown Race/Ethnicity", None),
                    ("URM", Some(4.29)),
                ]
            );
            assert_eq!(uptake_ratio(&answer), Some(&6.68.into()), "{answer}");
        }
    }

    #[tokio::test]
    async fn uptake_is_null_without_a_baseline() {
        let req = CompletionDemographicsRequest {
            include_representation: Some(false),
            ..Default::default()
        };
        for (_, answer) in ask_every_grouping(&req).await {
            for row in group_rows(&answer) {
                assert_eq!(
                    row.get("uptake_pct"),
                    Some(&serde_json::Value::Null),
                    "{row}"
                );
            }
            assert_eq!(
                uptake_ratio(&answer),
                Some(&serde_json::Value::Null),
                "{answer}"
            );
        }
    }

    #[tokio::test]
    async fn a_urm_row_without_a_baseline_has_its_counts_only() {
        let req = CompletionDemographicsRequest {
            include_representation: Some(false),
            ..Default::default()
        };
        for (_, answer) in ask_every_grouping(&req).await {
            let urm = group_rows(&answer).last().unwrap();
            assert_eq!(urm["pooled"], true, "{urm}");
            assert_eq!(
                urm["representation_ratio"],
                serde_json::Value::Null,
                "{urm}"
            );
            assert_eq!(urm.get("small_n"), None, "{urm}");
        }
    }

    #[tokio::test]
    async fn an_unknown_urm_group_is_refused_before_any_query() {
        for (group_by, degree_id) in [
            (Some(DemographicsGroupBy::Total), None),
            (Some(DemographicsGroupBy::School), None),
            (Some(DemographicsGroupBy::Cip), None),
            (None, Some("cs".to_string())),
        ] {
            let req = CompletionDemographicsRequest {
                group_by,
                degree_id,
                unitid: Some(1),
                urm_groups: Some("latinx".into()),
                ..Default::default()
            };
            let v: serde_json::Value =
                serde_json::from_str(&execute_json(&offline(), req).await).expect("json");
            assert_eq!(v["code"], error_code::BAD_ARGUMENTS, "{v}");
            assert!(v["error"].as_str().unwrap().contains("latinx"), "{v}");
        }
    }

    #[tokio::test]
    async fn counts_without_a_baseline_name_no_baseline_majors() {
        let req = CompletionDemographicsRequest {
            major_num: Some(1),
            include_representation: Some(false),
            ..Default::default()
        };
        for (sent, answer) in ask_every_grouping(&req).await {
            assert_eq!(sent["with_baseline"], false, "{sent}");
            let field = answer.get("baseline_majors");
            assert_eq!(field, Some(&serde_json::Value::Null), "{answer}");
        }
    }

    #[test]
    fn a_major_number_ipeds_does_not_have_names_no_majors() {
        let req = CompletionDemographicsRequest {
            major_num: Some(3),
            ..Default::default()
        };
        assert_eq!(baseline_majors(&req), None);
    }

    #[test]
    fn a_cip_answer_says_what_its_rows_are_compared_with() {
        let note = |award_level, major_num, include_representation| {
            cip_note(&CompletionDemographicsRequest {
                award_level,
                major_num,
                include_representation,
                ..Default::default()
            })
        };
        let matched = note(Some(5), Some(1), None);
        assert!(matched.contains("across all CIPs") && !matched.contains("pass"));
        for (award_level, major_num) in [(None, None), (Some(5), None), (None, Some(1))] {
            let wider = note(award_level, major_num, None);
            assert!(
                wider.starts_with("pass award_level and major_num"),
                "{wider}"
            );
            let raw = note(award_level, major_num, Some(false));
            assert!(raw.starts_with("counts and shares only"), "{raw}");
        }
    }

    #[test]
    fn a_total_with_no_institutions_or_no_completions_says_which() {
        let none_matched = TotalEnvelope {
            year: None,
            institutions_matched: 0,
            counts: DemographicCounts::default(),
            baseline: None,
        };
        let out = to_json(total_response(
            none_matched,
            &request(DemographicsGroupBy::Total),
            String::new(),
            &urm(),
        ));
        assert!(out["error"].as_str().unwrap().contains("No institutions"));

        let no_rows = TotalEnvelope {
            year: Some(2024),
            institutions_matched: 5,
            counts: DemographicCounts::default(),
            baseline: None,
        };
        let out = to_json(total_response(
            no_rows,
            &request(DemographicsGroupBy::Total),
            "01.".into(),
            &urm(),
        ));
        assert_eq!(out["total_rows"], 0);
        assert_eq!(out["institutions_checked"], 5);
        assert!(
            out.get("error").is_none(),
            "an empty result is a note, not an error"
        );
    }

    #[test]
    fn an_empty_baseline_gives_no_ratio_rather_than_a_division_by_zero() {
        let env = TotalEnvelope {
            year: Some(2024),
            institutions_matched: 1,
            counts: counts(10, 5, 5),
            baseline: Some(DemographicCounts::default()),
        };
        let out = to_json(total_response(
            env,
            &request(DemographicsGroupBy::Total),
            String::new(),
            &urm(),
        ));
        assert!(out["demographics"][0]["representation_ratio"].is_null());
    }

    #[test]
    fn a_schools_envelope_keeps_the_databases_ranking_and_carries_the_year() {
        let school = |unitid: i32, total: i64| {
            serde_json::json!({
                "unitid": unitid, "name": format!("School {unitid}"), "city": null,
                "state": "MA", "carnegie_class": 15,
                "counts": serde_json::to_value(counts(total, total / 2, total - total / 2)).unwrap(),
                "baseline": null,
            })
        };
        let env: SchoolsEnvelope = serde_json::from_value(serde_json::json!({
            "year": 2024, "institutions_matched": 147,
            "schools": [school(2, 900), school(1, 400)],
        }))
        .expect("envelope decodes");
        let out = to_json(schools_response(
            env,
            &request(DemographicsGroupBy::School),
            "11.",
            &urm(),
        ));
        assert_eq!(out["count"], 2);
        assert_eq!(out["institutions_matched"], 147);
        assert_eq!(
            out["schools"][0]["unitid"], 2,
            "ranked by the query, not re-sorted"
        );
        assert_eq!(out["schools"][1]["year"], 2024);
        assert!(out["schools"][0]["demographics"][0]["representation_ratio"].is_null());
    }

    #[test]
    fn a_school_search_matching_nothing_is_an_error_naming_the_fix() {
        let env = SchoolsEnvelope {
            year: None,
            institutions_matched: 0,
            schools: Vec::new(),
        };
        let mut req = request(DemographicsGroupBy::School);
        req.unitid = Some(1);
        let out = to_json(schools_response(env, &req, "", &urm()));
        assert!(out["suggestion"].as_str().unwrap().contains("unitid"));
    }

    #[test]
    fn a_cip_envelope_gives_rows_and_a_cross_tab_summed_over_them() {
        let env = CipEnvelope {
            unitid: 167_358,
            name: Some("Northeastern University".into()),
            year: Some(2024),
            rows: vec![
                cip_row("11.0101", Some("Computer Science"), counts(100, 60, 40)),
                cip_row("11.0701", None, counts(50, 30, 20)),
            ],
            baseline: Some(counts(1000, 500, 500)),
            nearby_year: None,
            nearby_cips_with_data: None,
        };
        let mut req = request(DemographicsGroupBy::Cip);
        req.cip_prefix = Some("11.".into());
        let out = to_json(cip_response(env, &req, "11.".into(), &urm()));
        assert_eq!(out["total_rows"], 2);
        assert_eq!(out["rows"][0]["cip_title"], "Computer Science");
        assert!(out["rows"][1]["cip_title"].is_null());
        let white = out["cross_tab"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["group"] == "White")
            .unwrap();
        assert_eq!(white["women_count"], 60, "40 + 20 across both rows");
    }

    #[test]
    fn an_empty_cip_answer_suggests_the_schools_other_cips() {
        let env = CipEnvelope {
            unitid: 167_358,
            name: None,
            year: None,
            rows: Vec::new(),
            baseline: None,
            nearby_year: Some(2025),
            nearby_cips_with_data: Some(vec![NearbyCip {
                cip_code: "11.0101".into(),
                cip_title: Some("CS".into()),
                total_completions: 2043,
            }]),
        };
        let out = to_json(cip_response(
            env,
            &request(DemographicsGroupBy::Cip),
            "01.".into(),
            &urm(),
        ));
        assert_eq!(out["total_rows"], 0);
        assert_eq!(out["nearby_cips_with_data"][0]["cip_code"], "11.0101");
        assert_eq!(
            out["nearby_year"], 2025,
            "says which year the suggestions describe"
        );
        assert_eq!(
            out["cip_prefix"], "01.",
            "echoes the filter that came back empty"
        );
    }

    #[test]
    fn a_cip_row_decodes_its_counts_beside_its_identity() {
        let mut row = serde_json::to_value(counts(7, 3, 4)).unwrap();
        for (k, v) in [
            ("year", serde_json::json!(2024)),
            ("cip_code", serde_json::json!("11.0701")),
            ("cip_title", serde_json::Value::Null),
            ("award_level", serde_json::json!(5)),
            ("major_num", serde_json::json!(2)),
        ] {
            row[k] = v;
        }
        let row: CipRow = serde_json::from_value(row).expect("row decodes");
        assert_eq!(
            (row.cip_code.as_str(), row.major_num, row.counts.total),
            ("11.0701", Some(2), 7)
        );
    }

    // ── build_row_demographics() / build_completion_row() ────────────────────

    #[test]
    fn test_build_row_demographics_gender_counts() {
        let groups = build_row_demographics(&counts(100, 60, 40), None, &urm());
        let women = groups.iter().find(|d| d.group == "Women").unwrap();
        let men = groups.iter().find(|d| d.group == "Men").unwrap();
        assert_eq!(women.count, 40);
        assert_float_eq(women.cip_pct, 40.0);
        assert_eq!(men.count, 60);
        assert_float_eq(men.cip_pct, 60.0);
        assert!(women.baseline_pct.is_none()); // no school totals provided
    }

    #[test]
    fn test_build_row_demographics_race_group_sums_men_and_women() {
        let row = DemographicCounts {
            total: 200,
            total_men: 100,
            total_women: 100,
            hispanic_men: 20,
            hispanic_women: 15,
            white_men: 80,
            white_women: 85,
            ..Default::default()
        };
        let groups = build_row_demographics(&row, None, &urm());
        let hispanic = groups
            .iter()
            .find(|d| d.group == "Hispanic/Latino")
            .unwrap();
        assert_eq!(hispanic.count, 35); // 20 + 15
        assert_float_eq(hispanic.cip_pct, 17.5);
    }

    #[test]
    fn test_build_row_demographics_with_school_totals() {
        let school = DemographicCounts {
            total: 200,
            total_men: 80,
            total_women: 120,
            ..Default::default()
        };
        let groups = build_row_demographics(&counts(100, 40, 60), Some(&school), &urm());
        let women = groups.iter().find(|d| d.group == "Women").unwrap();
        // women cip_pct=60%, baseline_pct=60% → ratio=1.0
        assert_float_opt_eq(women.baseline_pct, Some(60.0));
        assert_float_opt_eq(women.representation_ratio, Some(1.0));
    }

    #[test]
    fn test_build_completion_row_carries_identity_and_computes_ratios() {
        let school = DemographicCounts {
            total: 1000,
            total_men: 600,
            total_women: 400,
            ..Default::default()
        };
        let row = build_completion_row(
            cip_row("11.0101", Some("Computer Science"), counts(100, 60, 40)),
            Some(&school),
            &urm(),
        );
        assert_eq!(row.cip_code, "11.0101");
        assert_eq!(row.cip_title.as_deref(), Some("Computer Science"));
        assert_eq!(
            (row.award_level, row.major_num, row.total),
            (Some(5), Some(1), 100)
        );
        let women = row
            .demographics
            .iter()
            .find(|d| d.group == "Women")
            .unwrap();
        // cip_pct = 40%, baseline_pct = 40% → ratio = 1.0
        assert_float_eq(women.cip_pct, 40.0);
        assert_float_opt_eq(women.representation_ratio, Some(1.0));
        // Public schema guarantee: every row serialises a `year`.
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json.get("year"), Some(&serde_json::json!(2024)));
    }

    // ── AddAssign (was merge_counts) ─────────────────────────────────────────

    #[test]
    fn test_add_assign_basic() {
        let mut dst = DemographicCounts {
            total: 100,
            total_men: 40,
            total_women: 60,
            ..Default::default()
        };
        let src = DemographicCounts {
            total: 50,
            total_men: 20,
            total_women: 30,
            ..Default::default()
        };
        dst += &src;
        assert_eq!(dst.total, 150);
        assert_eq!(dst.total_men, 60);
        assert_eq!(dst.total_women, 90);
    }

    #[test]
    fn test_add_assign_all_demographic_fields() {
        let mut dst = DemographicCounts::default();
        let src = DemographicCounts {
            total: 100,
            hispanic_men: 10,
            hispanic_women: 12,
            asian_men: 8,
            asian_women: 15,
            black_men: 5,
            black_women: 6,
            ..Default::default()
        };
        dst += &src;
        assert_eq!(dst.hispanic_men, 10);
        assert_eq!(dst.hispanic_women, 12);
        assert_eq!(dst.asian_men, 8);
        assert_eq!(dst.black_women, 6);
    }

    #[test]
    fn test_add_assign_sequential_batches() {
        let mut result = DemographicCounts::default();
        result += &DemographicCounts {
            total: 50,
            total_men: 20,
            ..Default::default()
        };
        result += &DemographicCounts {
            total: 30,
            total_men: 12,
            ..Default::default()
        };
        assert_eq!(result.total, 80);
        assert_eq!(result.total_men, 32);
    }

    // ── pct() / representation_ratio() / build_cross_tab() / build_demographics() ──

    #[test]
    fn test_pct_basic() {
        assert_float_eq(pct(50, 100), 50.0);
    }

    #[test]
    fn test_pct_zero_total_returns_zero() {
        assert_float_eq(pct(50, 0), 0.0);
    }

    #[test]
    fn test_pct_zero_part() {
        assert_float_eq(pct(0, 100), 0.0);
    }

    #[test]
    fn test_pct_rounding_two_decimals() {
        // 1/3 = 33.3333... → rounds to 33.33
        assert_float_eq(pct(1, 3), 33.33);
    }

    #[test]
    fn test_pct_very_small() {
        assert_float_eq(pct(1, 10_000), 0.01);
    }

    #[test]
    fn test_pct_full_hundred() {
        assert_float_eq(pct(100, 100), 100.0);
    }

    #[test]
    fn test_representation_ratio_proportional() {
        // (50/50 * 100).round() / 100 = 1.0 — proportional is 1.0, not 100.0
        assert_float_opt_eq(representation_ratio(50.0, 50.0), Some(1.0));
    }

    #[test]
    fn test_representation_ratio_underrepresented() {
        // (25/50 * 100).round() / 100 = 0.5
        assert_float_opt_eq(representation_ratio(25.0, 50.0), Some(0.5));
    }

    #[test]
    fn test_representation_ratio_overrepresented() {
        // (75/50 * 100).round() / 100 = 1.5
        assert_float_opt_eq(representation_ratio(75.0, 50.0), Some(1.5));
    }

    #[test]
    fn test_representation_ratio_zero_baseline_returns_none() {
        assert_eq!(representation_ratio(50.0, 0.0), None);
    }

    #[test]
    fn test_representation_ratio_below_threshold_returns_none() {
        assert_eq!(representation_ratio(50.0, 0.0009), None);
    }

    #[test]
    fn test_representation_ratio_at_threshold_returns_some() {
        // 0.001 exactly should produce a value
        assert!(representation_ratio(50.0, 0.001).is_some());
    }

    #[test]
    fn test_build_cross_tab_returns_9_groups() {
        let result = build_cross_tab(&DemographicCounts::default(), None);
        assert_eq!(result.len(), 9); // one per racial/ethnic group (no gender-only rows)
    }

    #[test]
    fn test_build_cross_tab_group_names() {
        let result = build_cross_tab(&DemographicCounts::default(), None);
        let names: Vec<&str> = result.iter().map(|r| r.group).collect();
        assert!(names.contains(&"Hispanic/Latino"));
        assert!(names.contains(&"Black or African American"));
        assert!(names.contains(&"Asian"));
        assert!(names.contains(&"White"));
    }

    #[test]
    fn test_build_cross_tab_gender_parity_within_group() {
        let c = DemographicCounts {
            total: 100,
            black_men: 30,
            black_women: 70,
            ..Default::default()
        };
        let result = build_cross_tab(&c, None);
        let black = result
            .iter()
            .find(|r| r.group == "Black or African American")
            .unwrap();
        assert_eq!(black.women_count, 70);
        assert_eq!(black.men_count, 30);
        // 70 / 100 = 70% women within the group
        assert_float_eq(black.women_pct_within_group, 70.0);
        // 70 / 100 total CS completions = 70% of all
        assert_float_eq(black.women_pct_of_total, 70.0);
        assert!(black.women_representation_ratio.is_none()); // no inst totals
    }

    #[test]
    fn test_build_cross_tab_with_institution_totals() {
        // 40 CS completions: hispanic_women=10, hispanic_men=10
        // institution total: 200, hispanic_women=40, hispanic_men=40
        let c = DemographicCounts {
            total: 100,
            hispanic_men: 10,
            hispanic_women: 10,
            ..Default::default()
        };
        let inst = DemographicCounts {
            total: 200,
            hispanic_men: 40,
            hispanic_women: 40,
            ..Default::default()
        };
        let result = build_cross_tab(&c, Some(&inst));
        let hispanic = result
            .iter()
            .find(|r| r.group == "Hispanic/Latino")
            .unwrap();
        // women_pct_of_total = 10/100 = 10%
        // inst women_pct = 40/200 = 20%
        // ratio = 10/20 = 0.5 (underrepresented)
        assert_float_eq(hispanic.women_pct_of_total, 10.0);
        assert_float_opt_eq(hispanic.women_representation_ratio, Some(0.5));
    }

    #[test]
    fn test_build_cross_tab_zero_group_total_no_divide_by_zero() {
        let c = DemographicCounts::default(); // all zeros
        let result = build_cross_tab(&c, None);
        for row in &result {
            assert_float_eq(row.women_pct_within_group, 0.0); // no division by zero
        }
    }

    #[test]
    fn test_build_cross_tab_institution_zero_subgroup_ratio_is_none() {
        // Program has Asian students but institution baseline has none for that group.
        // representation_ratio should be None (below threshold) rather than inf.
        let c = DemographicCounts {
            total: 100,
            asian_men: 5,
            asian_women: 10,
            ..Default::default()
        };
        let inst = DemographicCounts {
            total: 200,
            asian_men: 0,
            asian_women: 0, // 0% baseline → ratio undefined
            ..Default::default()
        };
        let result = build_cross_tab(&c, Some(&inst));
        let asian = result.iter().find(|r| r.group == "Asian").unwrap();
        assert_float_eq(asian.women_pct_of_total, 10.0);
        assert_eq!(asian.women_representation_ratio, None);
        assert_eq!(asian.men_representation_ratio, None);
    }

    #[test]
    fn test_build_cross_tab_men_and_women_ratios_computed_independently() {
        let c = DemographicCounts {
            total: 100,
            hispanic_men: 20,
            hispanic_women: 5,
            ..Default::default()
        };
        let inst = DemographicCounts {
            total: 200,
            hispanic_men: 20,   // inst pct = 10%
            hispanic_women: 30, // inst pct = 15%
            ..Default::default()
        };
        let result = build_cross_tab(&c, Some(&inst));
        let hispanic = result
            .iter()
            .find(|r| r.group == "Hispanic/Latino")
            .unwrap();
        // men: 20/100=20%, inst 20/200=10% → ratio = 20/10 = 2.0
        assert_float_opt_eq(hispanic.men_representation_ratio, Some(2.0));
        // women: 5/100=5%, inst 30/200=15% → ratio = 5/15 ≈ 0.33
        let ratio = hispanic
            .women_representation_ratio
            .expect("should have ratio");
        assert!((ratio - 0.33).abs() < 0.01);
    }

    #[test]
    fn test_build_cross_tab_all_9_groups_present_for_zero_counts() {
        // Even when all counts are zero, all 9 race groups must be returned.
        let result = build_cross_tab(&DemographicCounts::default(), None);
        let names: Vec<&str> = result.iter().map(|r| r.group).collect();
        assert!(names.contains(&"Unknown Race/Ethnicity"));
        assert!(names.contains(&"Nonresident Alien"));
        assert_eq!(names.len(), 9);
    }

    #[test]
    fn test_build_demographics_group_names() {
        let result = build_demographics(&DemographicCounts::default(), None, &urm());
        let names: Vec<&str> = result.iter().map(|g| g.group.as_str()).collect();
        assert!(names.contains(&"Women"));
        assert!(names.contains(&"Men"));
        assert!(names.contains(&"Hispanic/Latino"));
        assert!(names.contains(&"Asian"));
    }

    #[test]
    fn test_serialized_baseline_fields_are_named_for_what_they_count() {
        let c = DemographicCounts {
            total: 10,
            total_women: 4,
            total_men: 6,
            ..Default::default()
        };
        let group = serde_json::to_value(&build_demographics(&c, Some(&c), &urm())[0]).unwrap();
        let keys: std::collections::BTreeSet<&str> = group
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "baseline_completions",
                "baseline_pct",
                "baseline_total",
                "completion_pct",
                "completions",
                "group",
                "normalized_pct",
                "representation_ratio",
                "total_completions",
                "uptake_pct",
            ]
            .into_iter()
            .collect()
        );
        let row = serde_json::to_value(&build_row_demographics(&c, Some(&c), &urm())[0]).unwrap();
        let row_keys: std::collections::BTreeSet<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            row_keys,
            [
                "baseline_completions",
                "baseline_pct",
                "cip_pct",
                "count",
                "group",
                "normalized_pct",
                "representation_ratio",
                "uptake_pct"
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn test_build_demographics_no_baseline_no_ratio() {
        let c = DemographicCounts {
            total: 100,
            total_women: 60,
            total_men: 40,
            ..Default::default()
        };
        let result = build_demographics(&c, None, &urm());
        let women = result.iter().find(|g| g.group == "Women").unwrap();
        assert_eq!(women.completions, 60);
        assert_float_eq(women.completion_pct, 60.0);
        assert!(women.representation_ratio.is_none());
    }

    #[test]
    fn test_build_demographics_proportional_ratio_is_one() {
        // Both completions and the baseline are 60% women → ratio = 1.0 (proportional)
        let c = DemographicCounts {
            total: 100,
            total_women: 60,
            total_men: 40,
            ..Default::default()
        };
        let e = DemographicCounts {
            total: 200,
            total_women: 120,
            total_men: 80,
            ..Default::default()
        };
        let result = build_demographics(&c, Some(&e), &urm());
        let women = result.iter().find(|g| g.group == "Women").unwrap();
        assert_float_opt_eq(women.representation_ratio, Some(1.0));
    }

    /// The three presentations list the groups from one table, so each count must land under
    /// its own label in all of them. Every column here is different, and a pair adds up to
    /// no other pair.
    #[test]
    fn every_presentation_reads_each_group_from_its_own_columns() {
        const RACES: [(&str, i64, i64); 9] = [
            ("Hispanic/Latino", 1, 2),
            ("Black or African American", 4, 8),
            ("Asian", 16, 32),
            ("White", 64, 128),
            ("American Indian/Alaska Native", 256, 512),
            ("Native Hawaiian/Pacific Islander", 1_024, 2_048),
            ("Two or More Races", 4_096, 8_192),
            ("Nonresident Alien", 16_384, 32_768),
            ("Unknown Race/Ethnicity", 65_536, 131_072),
        ];
        let counts = DemographicCounts {
            total: 262_143,
            total_men: 87_381,
            total_women: 174_762,
            hispanic_men: 1,
            hispanic_women: 2,
            black_men: 4,
            black_women: 8,
            asian_men: 16,
            asian_women: 32,
            white_men: 64,
            white_women: 128,
            american_indian_men: 256,
            american_indian_women: 512,
            native_hawaiian_men: 1_024,
            native_hawaiian_women: 2_048,
            two_or_more_men: 4_096,
            two_or_more_women: 8_192,
            nonresident_alien_men: 16_384,
            nonresident_alien_women: 32_768,
            unknown_race_men: 65_536,
            unknown_race_women: 131_072,
        };
        let groups: Vec<(&str, i64)> = [("Women", 174_762), ("Men", 87_381)]
            .into_iter()
            .chain(RACES.map(|(label, men, women)| (label, men + women)))
            // 3 Hispanic, 12 Black, 768 American Indian and 3,072 Native Hawaiian.
            .chain([("URM", 3_855)])
            .collect();

        let demographics = build_demographics(&counts, Some(&counts), &urm());
        let listed: Vec<_> = demographics
            .iter()
            .map(|d| (d.group.as_str(), d.completions))
            .collect();
        assert_eq!(listed, groups);
        assert!(demographics
            .iter()
            .all(|d| d.baseline_completions == Some(d.completions)
                && d.baseline_total == Some(counts.total)));

        let rows = build_row_demographics(&counts, Some(&counts), &urm());
        let listed: Vec<_> = rows.iter().map(|r| (r.group.as_str(), r.count)).collect();
        assert_eq!(listed, groups);
        assert!(rows.iter().all(|r| r.baseline_pct == Some(r.cip_pct)));

        let cross: Vec<_> = build_cross_tab(&counts, None)
            .iter()
            .map(|r| (r.group, r.men_count, r.women_count))
            .collect();
        assert_eq!(cross, RACES);
    }

    /// Every award level a caller is told to pass is one the lookup table has: `9` was
    /// offered for doctoral, which IPEDS stopped using, and matched nothing.
    #[test]
    fn the_award_levels_named_in_the_request_exist() {
        let seed = include_str!("../../../docs/database/lookup-seed.sql");
        let levels = seed
            .split_once("INSERT INTO award_levels")
            .and_then(|(_, rest)| rest.split_once(';'))
            .map(|(insert, _)| insert)
            .expect("the seed fills award_levels");
        let schema = serde_json::to_value(schemars::schema_for!(CompletionDemographicsRequest))
            .expect("schema");
        let described = schema["properties"]["award_level"]["description"]
            .as_str()
            .expect("described");
        let named: Vec<&str> = described
            .split(|c: char| !c.is_ascii_digit())
            .filter(|n| !n.is_empty())
            .collect();
        for level in &named {
            assert!(
                levels
                    .lines()
                    .any(|l| l.trim_start().starts_with(&format!("({level},"))),
                "award_levels has no {level}: {described}"
            );
        }
        for doctoral in ["17", "18", "19"] {
            assert!(named.contains(&doctoral), "{described}");
        }
    }
}
