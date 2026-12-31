//! The graduates of a degree, by IPEDS year, for a report about it.
//!
//! The numbers are those of the completion demographics ([`super::program_demographics`]) with
//! first majors only, in the types that a report draws. A program that is not in the database is
//! counted under the CIP its document states.

use std::fmt::Write as _;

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
    /// The error as a payload for a tool.
    #[must_use]
    pub fn to_json(&self) -> String {
        let code = match self {
            Self::NoSchool | Self::NoSuchSchool(_) => error_code::BAD_ARGUMENTS,
            Self::Backend(error) => return error.to_json("reading the graduates"),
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
    let own = match (degree.unitid, program_key) {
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
    let warning = own.filter(|own| *own != unitid).map(|own| {
        format!(
            "the graduates are those of {} ({unitid}), and the degree is of the school {own}",
            school.name
        )
    });
    let answer = load(client, degree, &school).await?;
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

/// The graduates of `degree` at `school`, one of the database's or not.
///
/// # Errors
/// When the backend does not answer. A degree without any numbers is an answer.
async fn load(
    client: &DbClient,
    degree: &Degree,
    school: &SchoolFound,
) -> Result<GraduatesAnswer, GraduatesError> {
    let degree_id = degree.degree_id();
    let found =
        program_demographics::first_majors(client, school.unitid, &degree_id, FIRST_MAJORS).await;
    match found.map_err(|payload| (Refusal::of(&payload), payload)) {
        Ok(answer) => settled(client, school, read(&answer, school, true)?).await,
        // The answer for a minor, which is early and not an error.
        Err((refusal, answer)) if refusal.message.is_empty() => {
            settled(client, school, read(&answer, school, true)?).await
        }
        Err((refusal, _)) if refusal.code == error_code::SOURCE_NOT_FOUND => {
            of_document(client, degree, school).await
        }
        // The only thing about this request that can be wrong. A certificate spans several levels.
        Err((refusal, _)) if refusal.code == error_code::BAD_ARGUMENTS => Ok(unknown_level(degree)),
        Err((refusal, _)) => Err(GraduatesError::Refused(refusal.message)),
    }
}

/// That IPEDS counts by award level, and which one this is cannot be told.
fn unknown_level(degree: &Degree) -> GraduatesAnswer {
    GraduatesAnswer::Unknown(format!(
        "IPEDS counts by award level, and which one this is cannot be told from the degree type \
         \"{}\". A certificate, for one, can be of several.",
        degree.degree_type
    ))
}

/// What was read, with the reason where it is that there are none.
async fn settled(
    client: &DbClient,
    school: &SchoolFound,
    read: Read,
) -> Result<GraduatesAnswer, GraduatesError> {
    match read {
        Read::Answer(answer) => Ok(answer),
        Read::NoneUnder {
            cip,
            year,
            award_level,
        } => none_under(client, school, &cip, year, award_level).await,
    }
}

/// The graduates under the CIP the document states, at the award level of its degree type.
async fn of_document(
    client: &DbClient,
    degree: &Degree,
    school: &SchoolFound,
) -> Result<GraduatesAnswer, GraduatesError> {
    let unknown = |reason: String| Ok(GraduatesAnswer::Unknown(reason));
    if program_kinds::is_minor(Some(&degree.degree_type)) {
        return unknown("A minor is not an IPEDS award, so its graduates are not counted.".into());
    }
    let Some(cip) = degree.cip_code.as_deref().map(str::trim) else {
        return unknown(format!(
            "The database has no program \"{}\" at {}, and the document states no CIP code to \
             count under.",
            degree.degree_id(),
            school.name
        ));
    };
    let Some(award_level) = cips::default_award_level(&degree.degree_type) else {
        return Ok(unknown_level(degree));
    };
    let answer = program_demographics::first_majors_of_cip(
        client,
        school.unitid,
        cip,
        award_level,
        FIRST_MAJORS,
    );
    match answer.await {
        Ok(answer) => settled(client, school, read(&answer, school, false)?).await,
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
    #[serde(default)]
    notes: Vec<String>,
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
    uptake_ratio_men_women: Option<f64>,
    demographics: Vec<GroupRow>,
}

#[derive(Debug, Deserialize)]
struct GroupRow {
    group: String,
    count: i64,
    cip_pct: f64,
    baseline_completions: Option<i64>,
    baseline_pct: Option<f64>,
    representation_ratio: Option<f64>,
    uptake_pct: Option<f64>,
    normalized_pct: Option<f64>,
    #[serde(default)]
    pooled: bool,
}

/// An answer in the types of a report.
fn read(
    answer: &str,
    school: &SchoolFound,
    is_stored_program: bool,
) -> Result<Read, GraduatesError> {
    let answer: ProgramAnswer = serde_json::from_str(answer)
        .map_err(|e| GraduatesError::Refused(format!("reading the graduates: {e}")))?;
    // One CIP, award level and year is one row.
    let counted = |of: &CipAnswer| of.rows.first().is_some_and(|row| row.total > 0);
    let labels = answer.years.iter().map(|year| &year.demographics);
    let labels = labels.rev().find(|of| counted(of));
    let Some((urm_groups, small_n_cutoff)) =
        labels.map(|of| (of.urm_groups.clone(), of.small_n_cutoff))
    else {
        // Without a year there is a note, as for a minor.
        return Ok(match (answer.years.last(), answer.notes.first()) {
            (Some(year), _) => Read::NoneUnder {
                cip: year.cip_code.clone(),
                year: year.year,
                award_level: answer.award_level,
            },
            (None, Some(note)) => {
                Read::Answer(GraduatesAnswer::Unknown(format!("Not counted: {note}.")))
            }
            (None, None) => Read::Answer(GraduatesAnswer::Unknown(format!(
                "IPEDS has no graduates of {} on file.",
                school.name
            ))),
        });
    };
    Ok(Read::Answer(GraduatesAnswer::Known(Graduates {
        school: school.clone(),
        is_stored_program,
        award_level: answer.award_level,
        years: answer.years.into_iter().map(year_of).collect(),
        cip_changes: answer.cip_changes,
        shared_with: answer.shared_cip.into_iter().map(|of| of.name).collect(),
        urm_groups,
        small_n_cutoff,
    })))
}

/// What was read.
enum Read {
    /// An answer for a report.
    Answer(GraduatesAnswer),
    /// No graduates in any year, the last of which was asked for under this CIP.
    NoneUnder {
        cip: String,
        year: i32,
        award_level: i32,
    },
}

/// The most codes to name beside one that has no graduates.
const MOST_CODES: usize = 3;

/// Why there are no graduates under a CIP: which codes of the same field have some there. A CIP is
/// often a guess, and one of these the right one.
async fn none_under(
    client: &DbClient,
    school: &SchoolFound,
    cip: &str,
    year: i32,
    award_level: i32,
) -> Result<GraduatesAnswer, GraduatesError> {
    #[derive(Deserialize)]
    struct Row {
        cip_code: String,
        cip_title: Option<String>,
        total: i64,
    }
    #[derive(Default, Deserialize)]
    struct Rows {
        #[serde(default)]
        rows: Vec<Row>,
    }
    let mut why = format!(
        "IPEDS has no graduates of {} under CIP {cip} at this award level, first majors.",
        school.name
    );
    let field = cip.split('.').next().unwrap_or(cip);
    let request = CompletionDemographicsRequest {
        group_by: Some(DemographicsGroupBy::Cip),
        unitid: Some(school.unitid),
        cip_prefix: Some(format!("{field}.")),
        award_level: Some(award_level),
        major_num: Some(FIRST_MAJORS),
        year: Some(year),
        include_representation: Some(false),
        ..CompletionDemographicsRequest::default()
    };
    let answer = super::completions::execute(client, &request).await;
    let answer = answer.map_err(|error| GraduatesError::Refused(error.to_string()))?;
    let answer = serde_json::to_value(answer).unwrap_or_default();
    let mut rows = serde_json::from_value::<Rows>(answer)
        .unwrap_or_default()
        .rows;
    rows.retain(|row| row.total > 0);
    rows.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| a.cip_code.cmp(&b.cip_code))
    });
    let codes = rows.iter().take(MOST_CODES).map(|row| {
        let title = row.cip_title.as_deref().unwrap_or("untitled");
        format!("{} {title} ({})", row.cip_code, row.total)
    });
    let codes: Vec<String> = codes.collect();
    if !codes.is_empty() {
        let _ = write!(
            why,
            " In {year} it had some under these codes of the same field, so the program may be \
             filed under one of them: {}.",
            codes.join("; ")
        );
    }
    Ok(GraduatesAnswer::Unknown(why))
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
    GraduateYear {
        year: answer.year,
        cip_code: answer.cip_code,
        cip_title: row.as_ref().and_then(|row| row.cip_title.clone()),
        is_confirmed: answer.cip_source == program_demographics::CipSource::Confirmed,
        total: row.as_ref().map_or(0, |row| row.total),
        school_total: genders.sum(),
        uptake_ratio_men_women: row.as_ref().and_then(|row| row.uptake_ratio_men_women),
        groups: groups
            .iter()
            .map(|of| GraduateGroup {
                group: of.group.clone(),
                count: of.count,
                share: of.cip_pct,
                school_share: of.baseline_pct,
                school_count: of.baseline_completions,
                ratio: of.representation_ratio,
                uptake: of.uptake_pct,
                normalized: of.normalized_pct,
                is_pooled: of.pooled,
            })
            .collect(),
    }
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
        let graduates = known(&backend, &degree("BS", Some("99.9999"), Some(5))).await;
        assert!(graduates.is_stored_program);
        assert_eq!(graduates.school.name, "Example University");
        assert_eq!((graduates.award_level, graduates.years.len()), (5, 2));
        assert_eq!(graduates.shared_with, ["CS, BA"]);
        let latest = graduates.latest().expect("a year");
        assert_eq!(
            (latest.year, latest.total, latest.school_total),
            (2025, 10, 100)
        );
        // The CIP is the stored one, not the document's, and a guess.
        assert_eq!(
            (latest.cip_code.as_str(), latest.is_confirmed),
            ("11.0701", false)
        );
        let women = latest.group("Women").expect("women");
        assert_eq!(
            (women.count, women.share, women.school_share),
            (9, 90.0, Some(60.0))
        );
        assert_eq!((women.ratio, women.uptake), (Some(1.5), Some(15.0)));
        assert!(latest.group("URM").expect("pooled").is_pooled);
        assert_eq!(latest.expected(women), Some(6.0));
        // First majors, in the field and the school.
        assert!(backend
            .params_sent()
            .iter()
            .all(|sent| sent["major_num"] == 1));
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
                && sent["award_level"] == 5
                && sent["major_num"] == 1));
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
            matches!(&asked.answer, GraduatesAnswer::Unknown(said) if said.starts_with("IPEDS counts by award level") && !said.contains("pass "))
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
            matches!(&asked.answer, GraduatesAnswer::Unknown(said) if said.starts_with("Not counted: a minor"))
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

    #[tokio::test]
    async fn a_code_without_graduates_names_those_of_the_field_that_have_some() {
        let row = |cip: &str, total: i64| {
            let mut counts =
                serde_json::to_value(super::super::completions::empty_counts()).unwrap();
            counts["cip_code"] = cip.into();
            counts["cip_title"] = "Title".into();
            counts["total"] = total.into();
            counts
        };
        // Years of zeros are as good as none.
        let rows = [
            row("11.0701", 0),
            row("11.0101", 7),
            row("11.0103", 9),
            row("11.0104", 9),
            row("11.0201", 1),
        ];
        let envelope = |rows: &[serde_json::Value]| {
            serde_json::json!([{ "unitid": 5, "name": "Example University", "year": 2025, "rows": rows, "baseline": row("x", 0) }]).to_string()
        };
        for (rows, says) in [
            (&rows[..], "under CIP 11.0701 at this award level, first majors. In 2025 it had some under these codes of the same field, so the program may be filed under one of them: 11.0103 Title (9); 11.0104 Title (9); 11.0101 Title (7)."),
            (&rows[..1], "under CIP 11.0701 at this award level, first majors."),
        ] {
            let mut routes = school_with(STORED, "[]", true);
            routes.pop();
            routes.push(("/rpc/", envelope(rows)));
            let backend = routed(routes).await;
            let asked = for_degree(&backend.client, &degree("BS", None, Some(5)), AtSchool::Own, None).await.expect("answers");
            let GraduatesAnswer::Unknown(said) = asked.answer else { panic!("there are none") };
            assert!(said.ends_with(says), "{said}");
            let sent = backend.params_sent();
            assert_eq!(sent.last().expect("a query")["cip_prefix"], "11.");
        }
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
