//! The graduates of a degree, by IPEDS year, for a report about it.
//!
//! The numbers are those of the completion demographics ([`super::program_demographics`]) with
//! first majors only, in the types that a report draws. A program that is not in the database is
//! counted under the CIP its document states.

use serde::Deserialize;

use super::completions::{CompletionDemographicsRequest, DemographicsGroupBy};
use super::program_demographics;
use crate::core::database::{cips, program_kinds, tables, DatabaseError, DbClient, QueryFilters};
use crate::core::json::{coded_error, error_code, parse_json_array};
use crate::core::models::Degree;
use crate::core::report::graduates_section::{
    CipChange, GraduateGroup, GraduateYear, Graduates, GraduatesAnswer, SchoolFound,
};

/// First majors, in the field and in the school.
const FIRST_MAJORS: i32 = 1;

/// Why the graduates could not be asked for.
#[derive(Debug)]
pub enum GraduatesError {
    /// Neither the caller nor the degree says which school it is of.
    NoSchool,
    /// IPEDS has no school with this code.
    NoSuchSchool(i32),
    /// The backend did not answer.
    Backend(DatabaseError),
    /// It answered with an error, in words.
    Refused(String),
}

impl std::fmt::Display for GraduatesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSchool => f.write_str(
                "the degree does not say which school it is of: it has no unitid, the school's \
                 IPEDS code. Find it with: nuanalytics db query schools --name \"part of the name\"",
            ),
            Self::NoSuchSchool(unitid) => write!(
                f,
                "no institution has the IPEDS code {unitid}. Find it with: nuanalytics db query \
                 schools --name \"part of the name\""
            ),
            Self::Backend(error) => write!(f, "reading the graduates: {error}"),
            Self::Refused(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for GraduatesError {}

impl GraduatesError {
    /// The error as a payload for a tool that asked the backend at `endpoint`.
    #[must_use]
    pub fn to_json(&self, endpoint: &str) -> String {
        let code = match self {
            Self::NoSchool | Self::NoSuchSchool(_) => error_code::BAD_ARGUMENTS,
            Self::Backend(error) => return error.to_json("reading the graduates", endpoint),
            Self::Refused(_) => {
                return serde_json::json!({ "error": self.to_string() }).to_string();
            }
        };
        let mut payload = coded_error(code, self.to_string());
        payload["tip"] = "Pass demographics_unitid, the school's IPEDS unitid; \
                          search_institutions finds it"
            .into();
        payload.to_string()
    }
}

/// The school with this IPEDS code.
///
/// # Errors
/// [`GraduatesError::NoSuchSchool`] when there is none, and what the backend says.
async fn school(client: &DbClient, unitid: i32) -> Result<SchoolFound, GraduatesError> {
    let filters = QueryFilters::new().eq("unitid", Some(unitid));
    let rows = client
        .select(tables::INSTITUTIONS, "unitid,name", &filters, Some(1))
        .await
        .map_err(GraduatesError::Backend)?;
    let found = parse_json_array::<SchoolFound>(&rows).into_iter().next();
    found.ok_or(GraduatesError::NoSuchSchool(unitid))
}

/// Whose graduates a report is to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtSchool {
    /// Those of the degree's own school.
    Own,
    /// Those of the school with this IPEDS code.
    Code(i32),
}

/// The graduates of a degree, and what the caller should know of the school they are of.
#[derive(Debug)]
pub struct Asked {
    /// The answer for the report.
    pub answer: GraduatesAnswer,
    /// That the school asked for is not the degree's own, as a sentence.
    pub warning: Option<String>,
}

/// The graduates of `degree` at the school `asked` for.
///
/// Its own is the one its document names, or for a program of the database, with this
/// `program_key`, the one it is stored for.
///
/// # Errors
/// When no school is known, IPEDS does not have it, or the backend does not answer. A degree
/// without any numbers is an answer.
pub async fn for_degree(
    client: &DbClient,
    degree: &Degree,
    asked: AtSchool,
    program_key: Option<&str>,
) -> Result<Asked, GraduatesError> {
    // A reference of digits only is an IPEDS code, as the registry writes one.
    let referred = degree.institution_ref.as_deref();
    let referred = referred.and_then(|school| school.parse().ok());
    let own = match (degree.unitid.or(referred), program_key) {
        (None, Some(key)) => stored_for(client, key).await?,
        (unitid, _) => unitid,
    };
    let asked = match asked {
        AtSchool::Own => own,
        AtSchool::Code(unitid) => Some(unitid),
    };
    let Some(unitid) = asked else {
        if let Some(school) = &degree.institution_ref {
            return Ok(Asked {
                answer: GraduatesAnswer::Unknown(format!(
                    "IPEDS counts the graduates of schools in the United States, and this one \
                     ({school}) is not."
                )),
                warning: None,
            });
        }
        return Err(GraduatesError::NoSchool);
    };
    let school = school(client, unitid).await?;
    // A school outside the United States has a name for itself and no code.
    let own = own.map(|own| own.to_string());
    let own = own.or_else(|| degree.institution_ref.clone());
    let warning = own.filter(|own| *own != unitid.to_string()).map(|own| {
        format!(
            "the graduates are those of {} ({unitid}), and the degree is of the school {own}",
            school.name
        )
    });
    let answer = load(client, degree, &school, warning.is_none()).await?;
    Ok(Asked { answer, warning })
}

/// The school a program of the database is stored for.
async fn stored_for(client: &DbClient, program_key: &str) -> Result<Option<i32>, GraduatesError> {
    #[derive(Deserialize)]
    struct Row {
        unitid: Option<i32>,
    }
    let filters = QueryFilters::new().eq("program_key", Some(program_key));
    let rows = client
        .select(tables::PROGRAMS, "unitid", &filters, Some(1))
        .await
        .map_err(GraduatesError::Backend)?;
    let rows: Vec<Row> = parse_json_array(&rows);
    Ok(rows.into_iter().next().and_then(|row| row.unitid))
}

/// The graduates of `degree` at `school`, one of the database's or not. The CIP of its document
/// is a guess about its own school only, so `at_own` says whether this is it.
///
/// # Errors
/// When the backend does not answer. A degree without any numbers is an answer.
async fn load(
    client: &DbClient,
    degree: &Degree,
    school: &SchoolFound,
    at_own: bool,
) -> Result<GraduatesAnswer, GraduatesError> {
    let degree_id = degree.degree_id();
    if degree_id.trim().is_empty() {
        return of_document(client, degree, school).await;
    }
    let stated = stated_cip(degree).ok().flatten().filter(|_| at_own);
    let found =
        program_demographics::for_stored(client, school.unitid, &degree_id, stated, FIRST_MAJORS);
    match found.await.map_err(|payload| Refusal::of(&payload)) {
        Ok(answered) => read(client, school, answered, true).await,
        Err(refusal) if refusal.code == error_code::SOURCE_NOT_FOUND => {
            of_document(client, degree, school).await
        }
        // The only thing about this request that can be wrong.
        Err(refusal) if refusal.code == error_code::BAD_ARGUMENTS => Ok(unknown_level(degree)),
        Err(refusal) => Err(GraduatesError::Refused(refusal.message)),
    }
}

/// The CIP code that the document of `degree` states, if any.
///
/// # Errors
/// What it states, where that is no single whole code. One that is blank or a list would count
/// other programs.
fn stated_cip(degree: &Degree) -> Result<Option<&str>, &str> {
    let stated = degree.cip_code.as_deref().map(str::trim);
    match stated.filter(|code| !code.is_empty()) {
        Some(code) if !cips::is_cip(code) => Err(code),
        code => Ok(code),
    }
}

fn unknown(why: impl Into<String>) -> GraduatesAnswer {
    GraduatesAnswer::Unknown(why.into())
}

/// Of a minor.
fn no_award() -> GraduatesAnswer {
    unknown("A minor is not an IPEDS award, so its graduates are not counted.")
}

/// That IPEDS counts by award level, and which one this is cannot be told.
fn unknown_level(degree: &Degree) -> GraduatesAnswer {
    unknown(format!(
        "IPEDS counts by award level, and which one this is cannot be told from the degree type \
         \"{}\". A certificate, for one, can be of several. For a program of the database the \
         level can be recorded with nuanalytics db cip set --award-level.",
        degree.degree_type
    ))
}

/// The graduates under the CIP the document states, at the award level of its degree type.
async fn of_document(
    client: &DbClient,
    degree: &Degree,
    school: &SchoolFound,
) -> Result<GraduatesAnswer, GraduatesError> {
    if program_kinds::is_minor(Some(&degree.degree_type)) {
        return Ok(no_award());
    }
    let cip = match stated_cip(degree) {
        Ok(Some(cip)) => cip,
        Ok(None) => {
            return Ok(unknown(format!(
                "The database has no program \"{}\" at {}, and the document states no CIP code to \
                 count under.",
                degree.degree_id(),
                school.name
            )));
        }
        Err(stated) => {
            return Ok(unknown(format!(
                "The document's CIP code \"{stated}\" is not one whole code, such as 11.0701, so \
                 there is nothing to count under."
            )));
        }
    };
    let Some(award_level) = cips::default_award_level(&degree.degree_type) else {
        return Ok(unknown_level(degree));
    };
    let answered =
        program_demographics::under_cip(client, school.unitid, cip, award_level, FIRST_MAJORS);
    match answered.await {
        Ok(answered) => read(client, school, answered, false).await,
        Err(payload) => Err(GraduatesError::Refused(Refusal::of(&payload).message)),
    }
}

/// The parts of an error payload.
struct Refusal {
    code: String,
    message: String,
}

impl Refusal {
    fn of(payload: &str) -> Self {
        let payload: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
        let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        Self {
            code: text("code"),
            message: text("error"),
        }
    }
}

/// What the program answer has that a report needs.
#[derive(Debug, Deserialize)]
struct ProgramAnswer {
    #[serde(default)]
    award_level: i32,
    years: Vec<YearAnswer>,
    #[serde(default)]
    cip_changes: Vec<CipChange>,
    #[serde(default)]
    shared_cip: Vec<Named>,
}

#[derive(Debug, Deserialize)]
struct Named {
    name: String,
}

#[derive(Debug, Deserialize)]
struct YearAnswer {
    year: i32,
    cip_code: String,
    cip_source: program_demographics::CipSource,
    demographics: CipAnswer,
}

/// The answer for one CIP and year. One without graduates is a note without rows.
#[derive(Debug, Deserialize)]
struct CipAnswer {
    #[serde(default)]
    rows: Vec<CipRow>,
    #[serde(default)]
    urm_groups: Vec<String>,
    #[serde(default)]
    small_n_cutoff: i64,
}

#[derive(Debug, Deserialize)]
struct CipRow {
    cip_title: Option<String>,
    total: i64,
    demographics: Vec<GroupRow>,
}

#[derive(Debug, Deserialize)]
struct GroupRow {
    group: String,
    count: i64,
    baseline_completions: Option<i64>,
    representation_ratio: Option<f64>,
    normalized_pct: Option<f64>,
    #[serde(default)]
    pooled: bool,
}

/// An answer in the types of a report, with what it leaves out in words.
async fn read(
    client: &DbClient,
    school: &SchoolFound,
    answered: program_demographics::Answered,
    is_stored_program: bool,
) -> Result<GraduatesAnswer, GraduatesError> {
    let kind = answered.kind.as_deref();
    if program_kinds::is_minor(kind) {
        return Ok(no_award());
    }
    let answer: ProgramAnswer = serde_json::from_value(answered.payload)
        .map_err(|e| GraduatesError::Refused(format!("reading the graduates: {e}")))?;
    let Some(newest) = answer.years.last() else {
        return Ok(unknown(if answered.survey_years > 0 {
            "IPEDS counts by CIP code, and neither the database nor the document has one for \
             this program. It can be recorded with nuanalytics db cip set."
                .to_string()
        } else {
            format!("IPEDS has no graduates of {} on file.", school.name)
        }));
    };
    let near = Near {
        client,
        school,
        award_level: answer.award_level,
    };
    let (newest, cip) = (newest.year, newest.cip_code.clone());
    // One CIP, award level and year is one row.
    let counted = |of: &CipAnswer| of.rows.first().is_some_and(|row| row.total > 0);
    let known = answer.years.iter().rev();
    let known = known
        .map(|year| (year, &year.demographics))
        .find(|(_, of)| counted(of));
    let Some((latest, labels)) = known else {
        return near.none_under(&cip, newest).await;
    };

    let mut remarks = Vec::new();
    if let Some(kind) = kind.filter(|kind| program_demographics::is_part_of_a_major(kind)) {
        remarks.push(format!(
            "IPEDS does not count {} by itself, so these are the graduates of the major it \
             belongs to.",
            program_kinds::with_article(kind)
        ));
    }
    if latest.year < newest {
        let codes = near.codes_with_graduates(&cip, newest).await?;
        let instead = if codes.is_empty() {
            String::new()
        } else {
            format!(
                " It has some under these codes of the same field, so the program may be filed \
                 under one of them now: {codes}."
            )
        };
        remarks.push(format!(
            "IPEDS has no graduates under CIP {cip} in {newest}, so the newest numbers are those \
             of {}.{instead}",
            latest.year
        ));
    }
    let second = near.second_majors(&latest.cip_code, latest.year).await?;
    if second > 0 {
        remarks.push(format!(
            "{} completed the field as a second major in {} and {} not counted here.",
            if second == 1 {
                "One more student".to_string()
            } else {
                format!("Another {second}")
            },
            latest.year,
            if second == 1 { "is" } else { "are" }
        ));
    }
    let (urm_groups, small_n_cutoff) = (labels.urm_groups.clone(), labels.small_n_cutoff);
    Ok(GraduatesAnswer::Known(Graduates {
        school: school.clone(),
        is_stored_program,
        award_level: answer.award_level,
        years: answer.years.into_iter().map(year_of).collect(),
        cip_changes: answer.cip_changes,
        shared_with: answer.shared_cip.into_iter().map(|of| of.name).collect(),
        remarks,
        urm_groups,
        small_n_cutoff,
    }))
}

/// The most codes to name beside one that has no graduates.
const MOST_CODES: usize = 3;

/// Second majors, which the numbers of a report leave out.
const SECOND_MAJORS: i32 = 2;

/// What is counted near a program: at its school and award level.
struct Near<'a> {
    client: &'a DbClient,
    school: &'a SchoolFound,
    award_level: i32,
}

/// The graduates under one code in one year.
#[derive(Deserialize)]
struct UnderCode {
    cip_code: String,
    cip_title: Option<String>,
    total: i64,
}

impl Near<'_> {
    /// Each code that `codes` asks for and has graduates in `year`, the largest first.
    async fn under(
        &self,
        year: i32,
        major_num: i32,
        codes: CompletionDemographicsRequest,
    ) -> Result<Vec<UnderCode>, GraduatesError> {
        #[derive(Default, Deserialize)]
        struct Rows {
            #[serde(default)]
            rows: Vec<UnderCode>,
        }
        let request = CompletionDemographicsRequest {
            group_by: Some(DemographicsGroupBy::Cip),
            unitid: Some(self.school.unitid),
            award_level: Some(self.award_level),
            major_num: Some(major_num),
            year: Some(year),
            include_representation: Some(false),
            ..codes
        };
        let answer = super::completions::execute(self.client, &request).await;
        let answer = answer.map_err(|error| GraduatesError::Refused(error.to_string()))?;
        let answer = serde_json::to_value(answer).unwrap_or_default();
        let answer: Rows = serde_json::from_value(answer).unwrap_or_default();
        let mut rows = answer.rows;
        rows.retain(|row| row.total > 0);
        rows.sort_by(|a, b| {
            b.total
                .cmp(&a.total)
                .then_with(|| a.cip_code.cmp(&b.cip_code))
        });
        Ok(rows)
    }

    /// How many completed the field as a second major.
    async fn second_majors(&self, cip: &str, year: i32) -> Result<i64, GraduatesError> {
        let code = CompletionDemographicsRequest {
            cip_codes: Some(cip.to_string()),
            ..CompletionDemographicsRequest::default()
        };
        let rows = self.under(year, SECOND_MAJORS, code).await?;
        Ok(rows.iter().map(|row| row.total).sum())
    }

    /// The codes of the same field as `cip` with the most graduates, as text. A CIP is often a
    /// guess, and one of these the right one.
    async fn codes_with_graduates(&self, cip: &str, year: i32) -> Result<String, GraduatesError> {
        let field = cip.split('.').next().unwrap_or(cip);
        let field = CompletionDemographicsRequest {
            cip_prefix: Some(format!("{field}.")),
            ..CompletionDemographicsRequest::default()
        };
        let rows = self.under(year, FIRST_MAJORS, field).await?;
        let codes = rows.iter().take(MOST_CODES).map(|row| {
            let title = row.cip_title.as_deref().unwrap_or("untitled");
            format!("{} {title} ({})", row.cip_code, row.total)
        });
        Ok(codes.collect::<Vec<_>>().join("; "))
    }

    /// Why there are no graduates under a CIP in any year, the newest being `year`.
    async fn none_under(&self, cip: &str, year: i32) -> Result<GraduatesAnswer, GraduatesError> {
        let none = format!(
            "IPEDS has no graduates of {} under CIP {cip} at this award level, first majors.",
            self.school.name
        );
        let second = self.second_majors(cip, year).await?;
        // Then the code is the right one.
        if second > 0 {
            let who = if second == 1 {
                "one student completed it as a second major, who is".to_string()
            } else {
                format!("{second} students completed it as a second major, who are")
            };
            return Ok(unknown(format!(
                "{none} In {year}, {who} not counted here."
            )));
        }
        let codes = self.codes_with_graduates(cip, year).await?;
        Ok(unknown(if codes.is_empty() {
            format!("{none} The program may be too new to have any.")
        } else {
            format!(
                "{none} In {year} it had some under these codes of the same field: {codes}. The \
                 program may be filed under one of them, or be too new to have graduates."
            )
        }))
    }
}

fn year_of(answer: YearAnswer) -> GraduateYear {
    let row = answer.demographics.rows.into_iter().next();
    // Shares of nobody say nothing.
    let row = row.filter(|row| row.total > 0);
    let groups = row.as_ref().map_or(&[][..], |row| &row.demographics);
    // Every graduate is counted as a woman or a man, and once.
    let genders = groups
        .iter()
        .filter(|of| matches!(of.group.as_str(), "Women" | "Men"));
    let genders = genders.filter_map(|of| of.baseline_completions);
    let (total, school_total) = (row.as_ref().map_or(0, |row| row.total), genders.sum());
    GraduateYear {
        year: answer.year,
        cip_code: answer.cip_code,
        cip_title: row.as_ref().and_then(|row| row.cip_title.clone()),
        is_confirmed: answer.cip_source == program_demographics::CipSource::Confirmed,
        total,
        school_total,
        groups: groups
            .iter()
            .map(|of| group_of(of, total, school_total))
            .collect(),
    }
}

/// A group with its shares worked out from the people. The answer has them rounded to two
/// decimals, and rounded again for a page some would be off in the last digit.
fn group_of(of: &GroupRow, total: i64, school_total: i64) -> GraduateGroup {
    let school_count = of.baseline_completions;
    let own_share = share(of.count, total).unwrap_or_default();
    let school_share = school_count.and_then(|count| share(count, school_total));
    let uptake = school_count.and_then(|count| share(of.count, count));
    // Where the answer has none, there is nothing to divide by.
    let normalized = school_share.map(|school| 50.0 * own_share / school);
    GraduateGroup {
        group: of.group.clone(),
        count: of.count,
        share: own_share,
        school_share,
        school_count,
        ratio: of.representation_ratio,
        uptake,
        normalized: of.normalized_pct.and(normalized),
        is_pooled: of.pooled,
    }
}

/// `part` of `whole` in percent, unless there is none.
#[allow(clippy::cast_precision_loss)] // No school has so many graduates.
fn share(part: i64, whole: i64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::database::test_backend::{routed, unreachable, Backend};

    fn degree(degree_type: &str, cip: Option<&str>, unitid: Option<i32>) -> Degree {
        Degree {
            id: Some("cs".to_string()),
            unitid,
            ..Degree::new(
                "Computer Science".to_string(),
                degree_type.to_string(),
                cip.map(str::to_string),
                "semester".to_string(),
            )
        }
    }

    /// A school with 9 women and 1 man in the field, and 60 and 40 in all, in two years.
    fn school_with(programs: &str, registered: &str, rows: bool) -> Vec<(&'static str, String)> {
        let field = r#"{"cip_code":"11.0701","cip_title":"Computer Science","total":10,"total_women":9,"total_men":1}"#;
        let mut counts: serde_json::Value =
            serde_json::to_value(super::super::completions::empty_counts()).unwrap();
        let mut merged = |more: &str| {
            let more: serde_json::Value = serde_json::from_str(more).unwrap();
            for (key, value) in more.as_object().unwrap() {
                counts[key] = value.clone();
            }
            counts.clone()
        };
        let baseline = merged(r#"{"total":100,"total_women":60,"total_men":40}"#);
        let row = merged(field);
        let envelope = serde_json::json!([{
            "unitid": 5, "name": "Example University", "year": 2025,
            "rows": if rows { vec![row] } else { Vec::new() }, "baseline": baseline,
        }]);
        vec![
            (
                "/rest/v1/institutions",
                r#"[{"unitid":5,"name":"Example University"}]"#.to_string(),
            ),
            ("/rest/v1/program_cips", registered.to_string()),
            ("/rest/v1/programs", programs.to_string()),
            (
                "/rest/v1/institution_completion_totals",
                r#"[{"year":2024},{"year":2025}]"#.to_string(),
            ),
            ("/rpc/", envelope.to_string()),
        ]
    }

    const STORED: &str = r#"[{"degree_id":"cs","name":"CS","cip_code":"11.0701","degree_type":"BS","unitid":5},{"degree_id":"cs-ba","name":"CS, BA","cip_code":"11.0701","degree_type":"BA","unitid":5}]"#;

    async fn known(backend: &Backend, degree: &Degree) -> Graduates {
        let asked = for_degree(&backend.client, degree, AtSchool::Own, None)
            .await
            .expect("answers");
        match asked.answer {
            GraduatesAnswer::Known(graduates) => graduates,
            GraduatesAnswer::Unknown(why) => panic!("{why}"),
        }
    }

    #[tokio::test]
    async fn a_program_of_the_database_is_found_by_its_id() {
        let backend = routed(school_with(STORED, "[]", true)).await;
        let graduates = known(&backend, &degree("BS", None, Some(5))).await;
        assert!(graduates.is_stored_program);
        assert_eq!(graduates.school.name, "Example University");
        assert_eq!((graduates.award_level, graduates.years.len()), (5, 2));
        assert_eq!(graduates.shared_with, ["CS, BA"]);
        let latest = graduates.latest().expect("a year");
        assert_eq!(
            (latest.year, latest.total, latest.school_total),
            (2025, 10, 100)
        );
        // The CIP is the stored one, and a guess.
        assert_eq!(
            (latest.cip_code.as_str(), latest.is_confirmed),
            ("11.0701", false)
        );
        let women = latest.group("Women").expect("women");
        assert_eq!(
            (women.count, women.share, women.school_share),
            (9, 90.0, Some(60.0))
        );
        assert_eq!(women.normalized, Some(75.0));
        assert_eq!((women.ratio, women.uptake), (Some(1.5), Some(15.0)));
        assert!(latest.group("URM").expect("pooled").is_pooled);
        assert_eq!(latest.expected(women), Some(6.0));
        // First majors, in the field and the school, and then who is left out.
        let majors: Vec<_> = backend
            .params_sent()
            .iter()
            .map(|sent| sent["major_num"].clone())
            .collect();
        assert_eq!(majors, [1, 1, 2]);
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_is_counted_under_the_cip_of_its_document() {
        let backend = routed(school_with("[]", "[]", true)).await;
        let graduates = known(&backend, &degree("BS", Some("11.0701"), Some(5))).await;
        assert!(!graduates.is_stored_program && graduates.shared_with.is_empty());
        assert_eq!(graduates.years.len(), 2);
        let sent = backend.params_sent();
        assert!(sent
            .iter()
            .all(|sent| sent["cip_codes"] == serde_json::json!(["11.0701"])
                && sent["award_level"] == 5));
        assert_eq!(backend.write_count(), 0, "nothing is ever written");
    }

    #[tokio::test]
    async fn what_has_no_numbers_says_why() {
        let backend = routed(school_with("[]", "[]", false)).await;
        for (degree, why) in [
            (
                degree("Minor", Some("11.0701"), Some(5)),
                "A minor is not an IPEDS award",
            ),
            (degree("BS", None, Some(5)), "states no CIP code"),
            (
                degree("Certificate", Some("11.0701"), Some(5)),
                "cannot be told from the degree type \"Certificate\"",
            ),
            (
                degree("BS", Some("11.0701"), Some(5)),
                "no graduates of Example University under CIP 11.0701",
            ),
            (
                Degree {
                    institution_ref: Some("ca:example".to_string()),
                    ..degree("BS", None, None)
                },
                "(ca:example) is not",
            ),
        ] {
            let asked = for_degree(&backend.client, &degree, AtSchool::Own, None)
                .await
                .expect("answers");
            assert!(
                matches!(&asked.answer, GraduatesAnswer::Unknown(said) if said.contains(why)),
                "{why}: {:?}",
                asked.answer
            );
        }
        // So does a certificate of the database, whose level is not recorded.
        let stored = r#"[{"degree_id":"cs","name":"CS","cip_code":"11.0701","degree_type":"Certificate","unitid":5}]"#;
        let backend = routed(school_with(stored, "[]", true)).await;
        let asked = for_degree(
            &backend.client,
            &degree("Certificate", None, Some(5)),
            AtSchool::Own,
            None,
        )
        .await
        .expect("answers");
        assert!(
            matches!(&asked.answer, GraduatesAnswer::Unknown(said) if said.starts_with("IPEDS counts by award level") && said.contains("db cip set --award-level"))
        );
        // A minor of the database says so as well.
        let stored = r#"[{"degree_id":"cs","name":"CS","program_kind":"minor","unitid":5}]"#;
        let backend = routed(school_with(stored, "[]", true)).await;
        let asked = for_degree(
            &backend.client,
            &degree("BS", None, Some(5)),
            AtSchool::Own,
            None,
        )
        .await
        .expect("answers");
        assert!(
            matches!(&asked.answer, GraduatesAnswer::Unknown(said) if said.starts_with("A minor is not an IPEDS award"))
        );
    }

    #[tokio::test]
    async fn the_school_is_the_one_asked_for_or_the_degrees_own() {
        let backend = routed(school_with(STORED, "[]", true)).await;
        let of = |unitid, asked: Option<i32>, key: Option<&'static str>| {
            let asked = asked.map_or(AtSchool::Own, AtSchool::Code);
            let (degree, client) = (degree("BS", None, unitid), &backend.client);
            async move { for_degree(client, &degree, asked, key).await }
        };
        // Its own, without a word, also when it is asked for.
        assert_eq!(
            of(Some(5), None, None).await.expect("answers").warning,
            None
        );
        assert_eq!(
            of(Some(5), Some(5), None).await.expect("answers").warning,
            None
        );
        assert_eq!(
            of(None, Some(5), None).await.expect("answers").warning,
            None
        );
        let other = of(Some(7), Some(5), None).await.expect("answers").warning;
        assert_eq!(other.as_deref(), Some("the graduates are those of Example University (5), and the degree is of the school 7"));
        // Whichever code is the larger, and for a school abroad.
        let other = of(Some(3), Some(5), None).await.expect("answers").warning;
        assert!(other.expect("another").ends_with("the school 3"));
        let abroad = Degree {
            institution_ref: Some("ca:example".to_string()),
            ..degree("BS", None, None)
        };
        let by_reference = Degree {
            institution_ref: Some("5".to_string()),
            ..degree("BS", None, None)
        };
        let asked = for_degree(&backend.client, &by_reference, AtSchool::Own, None).await;
        let asked = asked.expect("answers");
        assert_eq!(asked.warning, None);
        assert!(matches!(asked.answer, GraduatesAnswer::Known(_)));
        let abroad = for_degree(&backend.client, &abroad, AtSchool::Code(5), None).await;
        assert!(abroad
            .expect("answers")
            .warning
            .expect("another")
            .ends_with("the school ca:example"));
        // A stored program can have a school that its document does not name.
        assert!(of(None, None, Some("prog:5|x")).await.is_ok());
        assert!(matches!(
            of(None, None, None).await,
            Err(GraduatesError::NoSchool)
        ));

        let nowhere = routed(vec![]).await;
        let none = for_degree(
            &nowhere.client,
            &degree("BS", None, Some(9)),
            AtSchool::Own,
            None,
        )
        .await;
        assert!(matches!(none, Err(GraduatesError::NoSuchSchool(9))));
        let down = for_degree(
            &unreachable(),
            &degree("BS", None, Some(9)),
            AtSchool::Own,
            None,
        )
        .await;
        assert!(matches!(down, Err(GraduatesError::Backend(_))));
    }

    /// Who graduated from the school: year, CIP, award level, first or second major, women, men.
    const GRADUATED: [(i64, &str, i64, i64, i64, i64); 14] = [
        (2024, "11.0701", 5, 1, 3, 7),
        (2025, "11.0701", 5, 1, 3, 348),
        (2025, "11.0701", 5, 2, 1, 3),
        (2025, "11.0701", 7, 1, 40, 50),
        // Went over to another code.
        (2024, "11.0201", 5, 1, 1, 0),
        (2024, "11.0201", 5, 2, 1, 0),
        (2025, "11.0202", 5, 1, 2, 7),
        (2025, "11.0203", 5, 1, 4, 5),
        (2025, "11.0204", 5, 1, 1, 0),
        // Bigger, at another level, as second majors, and in another field.
        (2025, "11.0205", 7, 1, 900, 0),
        (2025, "11.0206", 5, 2, 800, 0),
        (2025, "52.0201", 5, 1, 700, 0),
        (2025, "11.0301", 5, 2, 62, 0),
        (2025, "11.0302", 5, 2, 0, 1),
    ];

    /// What the per-CIP query answers over [`GRADUATED`], with all of the school as the baseline.
    fn counted(params: &serde_json::Value) -> serde_json::Value {
        let is = |key: &str, value: i64| params[key].is_null() || params[key] == value;
        let codes = params["cip_codes"].as_array();
        let prefix = params["cip_prefix"].as_str().unwrap_or_default();
        let counts = |women: i64, men: i64| {
            let mut counts =
                serde_json::to_value(super::super::completions::empty_counts()).unwrap();
            for (key, value) in [
                ("total", women + men),
                ("total_women", women),
                ("total_men", men),
            ] {
                counts[key] = value.into();
            }
            counts
        };
        let asked = GRADUATED.iter().filter(|(year, _, level, major, ..)| {
            is("year", *year) && is("award_level", *level) && is("major_num", *major)
        });
        let all = asked
            .clone()
            .fold((0, 0), |all, of| (all.0 + of.4, all.1 + of.5));
        let rows = asked.filter(|(_, cip, ..)| {
            cip.starts_with(prefix)
                && codes.is_none_or(|codes| codes.iter().any(|code| code == cip))
        });
        let rows = rows.map(|(_, cip, _, _, women, men)| {
            let mut row = counts(*women, *men);
            row["cip_code"] = (*cip).into();
            row["cip_title"] = "Title".into();
            row
        });
        serde_json::json!([{
            "unitid": 5, "name": "Example University", "year": params["year"],
            "rows": rows.collect::<Vec<_>>(), "baseline": counts(all.0, all.1),
        }])
    }

    /// The answer for `degree` at the school of [`GRADUATED`], where these `programs` are stored.
    async fn asked(
        programs: &str,
        degree: &Degree,
        school: AtSchool,
    ) -> (GraduatesAnswer, Backend) {
        use crate::core::database::test_backend::computed;
        let backend = computed(school_with(programs, "[]", true), counted).await;
        let asked = for_degree(&backend.client, degree, school, None).await;
        (asked.expect("answers").answer, backend)
    }

    /// Why there are no numbers for a degree that only its document has.
    async fn reason(degree: &Degree) -> String {
        match asked("[]", degree, AtSchool::Own).await.0 {
            GraduatesAnswer::Unknown(why) => why,
            GraduatesAnswer::Known(known) => panic!("{known:?}"),
        }
    }

    async fn numbers(programs: &str, degree: &Degree, school: AtSchool) -> Graduates {
        match asked(programs, degree, school).await.0 {
            GraduatesAnswer::Known(known) => known,
            GraduatesAnswer::Unknown(why) => panic!("{why}"),
        }
    }

    #[tokio::test]
    async fn only_first_majors_at_the_award_level_count_and_the_others_are_mentioned() {
        let graduates = numbers(
            "[]",
            &degree("BS", Some(" 11.0701 "), Some(5)),
            AtSchool::Own,
        )
        .await;
        let totals: Vec<(i32, i64)> = graduates.years.iter().map(|y| (y.year, y.total)).collect();
        assert_eq!(totals, [(2024, 10), (2025, 351)]);
        assert_eq!(
            graduates.remarks,
            ["Another 4 completed the field as a second major in 2025 and are not counted here."]
        );
        let latest = graduates.latest().expect("a year");
        assert!(!latest.is_confirmed && graduates.cip_changes.is_empty());
        // From the counts: 0.85 of the answer would be written as 0.8%, or as 0.9%.
        let women = latest.group("Women").expect("women");
        assert!(
            (women.share - 300.0 / 351.0).abs() < 1e-9,
            "{}",
            women.share
        );
        let school = women.school_share.expect("known") / 100.0;
        // 710 women and 360 men at this level.
        assert!((school - 710.0 / 1070.0).abs() < 1e-9, "{school}");
        let normalized = women.normalized.expect("known");
        assert!(
            (normalized - women.share / 2.0 / school).abs() < 1e-9,
            "{normalized}"
        );
        assert!((women.uptake.expect("known") - 300.0 / 710.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn the_code_of_the_own_document_comes_before_a_stored_guess() {
        let versions = r#"[{"degree_id":"cs","name":"CS","cip_code":"11.0202","degree_type":"BS","unitid":5,"catalog_year":"2025-2026","program_kind":"track"},{"degree_id":"cs","name":"CS","cip_code":"11.0701","degree_type":"BS","unitid":5,"catalog_year":"2026-2027","program_kind":"track"}]"#;
        let own = degree("BS", Some("11.0701"), Some(5));
        let graduates = numbers(versions, &own, AtSchool::Own).await;
        assert!(graduates.is_stored_program);
        assert_eq!(graduates.latest().expect("a year").cip_code, "11.0701");
        assert!(graduates.remarks[0].starts_with("IPEDS does not count a track by itself"));
        // At another school the document says nothing, and neither does a blank code.
        let elsewhere = degree("BS", Some("11.0701"), Some(7));
        let graduates = numbers(versions, &elsewhere, AtSchool::Code(5)).await;
        assert_eq!(graduates.latest().expect("a year").cip_code, "11.0202");
        let graduates = numbers(versions, &degree("BS", Some(" "), Some(5)), AtSchool::Own).await;
        assert_eq!(graduates.latest().expect("a year").cip_code, "11.0202");
    }

    #[tokio::test]
    async fn a_code_whose_newest_years_are_empty_says_so() {
        let graduates = numbers("[]", &degree("BS", Some("11.0201"), Some(5)), AtSchool::Own).await;
        assert_eq!(graduates.latest().expect("a year").year, 2024);
        assert_eq!(
            graduates.remarks,
            [
                "IPEDS has no graduates under CIP 11.0201 in 2025, so the newest numbers are those \
                 of 2024. It has some under these codes of the same field, so the program may be \
                 filed under one of them now: 11.0701 Title (351); 11.0202 Title (9); 11.0203 \
                 Title (9).",
                "One more student completed the field as a second major in 2024 and is not counted \
                 here.",
            ]
        );
    }

    #[tokio::test]
    async fn a_code_without_graduates_says_what_can_be_wrong_with_it() {
        let under =
            |cip: &'static str| async move { reason(&degree("BS", Some(cip), Some(5))).await };
        let said = under("11.0999").await;
        assert!(
            said.ends_with("under CIP 11.0999 at this award level, first majors. In 2025 it had some under these codes of the same field: 11.0701 Title (351); 11.0202 Title (9); 11.0203 Title (9). The program may be filed under one of them, or be too new to have graduates."),
            "{said}"
        );
        // Second majors show that the code is right.
        let said = under("11.0301").await;
        assert!(said.ends_with("first majors. In 2025, 62 students completed it as a second major, who are not counted here."), "{said}");
        let said = under("11.0302").await;
        assert!(
            said.ends_with(
                "In 2025, one student completed it as a second major, who is not counted here."
            ),
            "{said}"
        );
        let said = under("30.0801").await;
        assert!(
            said.ends_with("The program may be too new to have any."),
            "{said}"
        );
    }

    #[tokio::test]
    async fn nothing_is_counted_under_what_is_not_one_code() {
        for (cip, why) in [
            (None, "states no CIP code"),
            (Some(""), "states no CIP code"),
            (Some("  "), "states no CIP code"),
            (Some(","), "\",\" is not one whole code"),
            (Some("11"), "\"11\" is not one whole code"),
            (Some("11.0701,52.0201"), "is not one whole code"),
        ] {
            let (answer, backend) = asked("[]", &degree("BS", cip, Some(5)), AtSchool::Own).await;
            assert!(
                matches!(&answer, GraduatesAnswer::Unknown(said) if said.contains(why)),
                "{cip:?}: {answer:?}"
            );
            crate::test_util::assert_empty(&backend.params_sent());
        }
        // Stored without one, and without an id to look for.
        let stored = r#"[{"degree_id":"cs","name":"CS","degree_type":"BS","unitid":5,"program_kind":"track"}]"#;
        let (answer, _) = asked(stored, &degree("BS", None, Some(5)), AtSchool::Own).await;
        assert!(
            matches!(&answer, GraduatesAnswer::Unknown(said) if said.contains("neither the database nor the document")),
            "{answer:?}"
        );
        let blank = Degree {
            id: Some(" ".into()),
            ..degree("BS", Some("11.0701"), Some(5))
        };
        assert!(
            !numbers(STORED, &blank, AtSchool::Own)
                .await
                .is_stored_program
        );
    }

    #[tokio::test]
    async fn a_program_beside_it_under_the_same_code_is_named_for_a_document_too() {
        let other = r#"[{"degree_id":"cs-ba","name":"CS, BA","cip_code":"11.0701","degree_type":"BA","unitid":5}]"#;
        let blank = Degree {
            id: Some(" ".into()),
            ..degree("BS", Some("11.0701"), Some(5))
        };
        let graduates = numbers(other, &blank, AtSchool::Own).await;
        assert_eq!(graduates.shared_with, ["CS, BA"]);
    }

    #[test]
    fn an_answer_reads_back_as_it_was_written() {
        let answer = GraduatesAnswer::Unknown("why".to_string());
        let text = serde_json::to_string(&answer).expect("writes");
        assert_eq!(
            serde_json::from_str::<GraduatesAnswer>(&text).expect("reads"),
            answer
        );
    }
}
