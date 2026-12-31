//! `compare_degrees`: degrees side by side, with fresh or stored metrics.
//!
//! Each entry is any degree source — a stored program, a sample, a cache handle, inline, a
//! file — which the server loads as it loads the source of every other degree tool. This
//! module turns the loaded degrees into the comparison: identity from the degree itself,
//! then metrics — read from a stored program's newest stored run, or computed afresh for
//! any other source, unless `metrics` says otherwise. The degree text is not echoed back:
//! the caller already has it, and three whole documents would dwarf the comparison.

use rmcp::schemars;
use serde::Deserialize;

use crate::core::degree::audit::{prerequisite_remark, PrerequisiteShareLimits, RemarkLevel};
use crate::core::degree::document_metrics::{DocumentMetrics, RecordedPrerequisites};
use crate::core::degree::parse_degree_auto;
use crate::core::DegreeProgram;
use crate::mcp::tools::shared::DegreeSourceArgs;

/// Where a comparison's metrics come from. Omitted, each entry follows its source: a
/// stored program's stored run, a fresh enumeration for anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CompareMetrics {
    /// Enumerate each degree's plans now, stored programs included. Works for any source.
    Fresh,
    /// The newest stored run of `variant`. Reproducible and cheap; stored programs only.
    Stored,
    /// Identity and the document's own metrics only.
    None,
}

/// One degree to compare.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CompareSource {
    /// Name to show this degree under.
    #[schemars(description = "Label for this degree in the result (optional)")]
    pub label: Option<String>,
    /// Where the degree comes from: exactly one of `degree`, `content`, `path`.
    #[serde(flatten)]
    pub source: DegreeSourceArgs,
}

/// Request parameters for `compare_degrees`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CompareDegreesRequest {
    /// The degrees to compare.
    #[schemars(
        description = "The degrees to compare: each {label?, degree | content | path}, e.g. [{\"degree\": \"sample:csu\"}, {\"degree\": \"<program_key>\"}]"
    )]
    pub sources: Vec<CompareSource>,
    /// Where the metrics come from.
    #[schemars(
        description = "Omitted: each stored program's newest stored run, and a fresh enumeration for any other source. \"fresh\" enumerates every degree now, stored programs included; \"stored\" reads stored runs only (stored programs); \"none\" gives identity and document_metrics only."
    )]
    #[serde(default)]
    pub metrics: Option<CompareMetrics>,
    /// Stored metrics: which variant's run.
    #[schemars(
        description = "Stored metrics only: the run variant, \"full\" (default) or \"trimmed\", read for every stored program among the sources"
    )]
    pub variant: Option<String>,
    /// Fresh metrics: cap on plans per degree.
    #[schemars(
        description = "Fresh metrics only: maximum plans to enumerate per degree. With a stored program among the sources it needs metrics=\"fresh\"."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_usize")]
    pub max_plans: Option<usize>,
    /// Options a pool needs for its credits to count as elective in `document_metrics`.
    #[schemars(
        description = "document_metrics: how many options a requirement must offer for its credits to count as elective (default 5)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_usize")]
    pub elective_min_options: Option<usize>,
}

/// A degree the server has loaded, ready to compare.
#[derive(Debug)]
pub struct LoadedDegree {
    /// The caller's label, if any.
    pub label: Option<String>,
    /// The degree's text.
    pub text: String,
    /// The stored program it is, when it is one.
    pub program_key: Option<String>,
    /// Where it came from, as the other tools report it.
    pub source: serde_json::Value,
}

/// Metrics computed afresh: the analysis pipeline's headline figures.
#[must_use]
pub fn fresh_metrics(yaml: &str, max_plans: Option<usize>) -> serde_json::Value {
    let response = crate::mcp::tools::analyze::execute(
        yaml,
        &crate::mcp::tools::analyze::AnalyzeOptions {
            max_plans,
            ..Default::default()
        },
    );
    if !response.success {
        return serde_json::json!({
            "parse_error": response.error,
        });
    }
    serde_json::json!({
        "plans_analyzed": response.plans_analyzed,
        "population_size": response.population_size,
        "is_full_population": response.is_full_population,
        "complexity": response.complexity,
        "longest_delay": response.longest_delay,
        "total_credits": response.total_credits,
        "blocking_share": response.blocking_share,
        "highest_blocking_course": response.highest_blocking_course,
    })
}

/// Refuse `max_plans` where no entry would be enumerated with it.
///
/// That is `metrics` "stored" or "none", or `metrics` omitted with a stored program among
/// the sources, since that one is read from its stored run. `None` when the request is
/// coherent.
#[must_use]
pub fn refuse_fresh_settings(
    max_plans: Option<usize>,
    mode: Option<CompareMetrics>,
    degrees: &[LoadedDegree],
) -> Option<String> {
    max_plans?;
    let message = match mode {
        Some(CompareMetrics::Fresh) => return None,
        Some(other) => format!(
            "max_plans shapes a fresh run, and metrics=\"{}\" enumerates nothing. Pass metrics=\"fresh\" or drop max_plans.",
            other.name()
        ),
        None if degrees.iter().any(|d| d.program_key.is_some()) => "max_plans shapes a fresh run, and a stored program among the sources is read from its stored run. Pass metrics=\"fresh\" to enumerate every degree afresh.".to_string(),
        None => return None,
    };
    Some(crate::mcp::tools::shared::bad_arguments(message))
}

/// Refuse `variant` where no entry would be read from a stored run.
///
/// That is `metrics` "fresh" or "none", or `metrics` omitted with no stored program among
/// the sources. With `metrics="stored"` it stands: an entry that is not a stored program
/// then says so itself.
#[must_use]
pub fn refuse_unread_variant(
    variant: Option<&str>,
    mode: Option<CompareMetrics>,
    degrees: &[LoadedDegree],
) -> Option<String> {
    variant?;
    let message = match mode {
        Some(CompareMetrics::Stored) => return None,
        Some(other) => format!(
            "variant selects a stored run, and metrics=\"{}\" reads none. Drop one of the two.",
            other.name()
        ),
        None if degrees.iter().any(|d| d.program_key.is_some()) => return None,
        None => "variant selects a stored program's run, and no source here is a stored program: each is enumerated afresh.".to_string(),
    };
    Some(crate::mcp::tools::shared::bad_arguments(message))
}

impl CompareMetrics {
    /// The name the request and the response use.
    const fn name(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stored => "stored",
            Self::None => "none",
        }
    }
}

/// The comparison, as JSON.
///
/// `mode` omitted reads each stored program's stored run and enumerates every other source
/// afresh; each entry's `metrics_from` says which. `stored` returns a stored program's
/// newest run, or why there is none; it is called only for degrees that are stored
/// programs. One entry's missing metrics are reported in that entry, not as the call's
/// failure.
pub fn compare_json(
    degrees: Vec<LoadedDegree>,
    mode: Option<CompareMetrics>,
    max_plans: Option<usize>,
    elective_min_options: usize,
    stored: &dyn Fn(&str) -> Result<serde_json::Value, String>,
) -> String {
    let mut warnings: Vec<String> = Vec::new();
    let entries: Vec<serde_json::Value> = degrees
        .into_iter()
        .map(|d| {
            let program = parse_degree_auto(&d.text).ok().map(|(program, _)| program);
            warnings.extend(program.as_ref().and_then(|program| warning(&d, program)));
            let mut entry = identity(&d, program.as_ref(), elective_min_options);
            let this = mode.unwrap_or_else(|| {
                if d.program_key.is_some() {
                    CompareMetrics::Stored
                } else {
                    CompareMetrics::Fresh
                }
            });
            match this {
                CompareMetrics::None => {}
                CompareMetrics::Fresh => entry["metrics"] = fresh_metrics(&d.text, max_plans),
                CompareMetrics::Stored => entry["metrics"] = stored_metrics(&d, stored),
            }
            if this != CompareMetrics::None {
                entry["metrics_from"] = this.name().into();
            }
            entry
        })
        .collect();
    let mut comparison = serde_json::json!({
        "count": entries.len(),
        "metrics": mode.map_or("by_source", CompareMetrics::name),
        "degrees": entries,
    });
    if !warnings.is_empty() {
        comparison["warnings"] = warnings.into();
    }
    crate::core::json::to_json_pretty(&comparison)
}

/// A stored program's newest run, or `{"error": why}` when it has none.
fn stored_metrics(
    d: &LoadedDegree,
    stored: &dyn Fn(&str) -> Result<serde_json::Value, String>,
) -> serde_json::Value {
    let Some(key) = d.program_key.as_deref() else {
        return serde_json::json!({
            "error": "stored metrics need a stored program; use metrics=\"fresh\" for this one",
        });
    };
    stored(key).unwrap_or_else(|why| serde_json::json!({ "error": why }))
}

/// What makes comparing a degree with others misleading: too few prerequisites recorded.
fn warning(d: &LoadedDegree, program: &DegreeProgram) -> Option<String> {
    let recorded = RecordedPrerequisites::of(&program.courses);
    let remark = prerequisite_remark(recorded, PrerequisiteShareLimits::default())?;
    let degree = &program.degree;
    let name = d.label.as_ref().unwrap_or(&degree.name);
    // Many schools have a degree of the same name.
    let of = degree.institution.as_ref();
    let of = of.map_or_else(String::new, |institution| format!(" ({institution})"));
    (remark.level == RemarkLevel::Warning).then(|| format!("{name}{of}: {}", remark.message))
}

/// Who a degree is, and what its document says whichever run its metrics come from: label,
/// source, facts and `document_metrics`.
fn identity(
    d: &LoadedDegree,
    program: Option<&DegreeProgram>,
    elective_min_options: usize,
) -> serde_json::Value {
    let degree = program.map(|p| &p.degree);
    serde_json::json!({
        "label": d.label.clone().or_else(|| degree.map(|g| g.name.clone())),
        "source": d.source,
        "program_key": d.program_key,
        "name": degree.map(|g| g.name.clone()),
        "institution": degree.and_then(|g| g.institution.clone()),
        "total_credits": degree.and_then(|g| g.total_credits),
        "course_count": program.map(|p| p.courses.len()),
        "document_metrics": program.map(|p| DocumentMetrics::figures_of(p, elective_min_options)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::document_metrics::DEFAULT_ELECTIVE_MIN_OPTIONS;

    #[test]
    fn test_fresh_metrics_returns_metrics_for_valid_yaml() {
        // Minimal valid YAML lets us assert the metrics object carries the
        // analyze fields rather than a parse_error escape hatch.
        let yaml = r#"
degree:
  id: t
  institution: T
  program: T
  total_credits: 8
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS101, CS201]

courses:
  CS101:
    title: A
    prefix: CS
    number: "101"
    credits: 4
  CS201:
    title: B
    prefix: CS
    number: "201"
    credits: 4
    prerequisites_raw: "CS101"
"#;
        let value = fresh_metrics(yaml, Some(10));
        assert!(value.is_object(), "metrics must be a JSON object");
        assert!(value.get("plans_analyzed").is_some());
        assert!(value.get("complexity").is_some());
        assert!(value.get("longest_delay").is_some());
        assert!(value.get("total_credits").is_some());
        assert!(
            value.get("parse_error").is_none(),
            "valid YAML must not surface a parse_error key"
        );
    }

    #[test]
    fn test_fresh_metrics_surfaces_parse_error_for_invalid_yaml() {
        // Failure mode the field report cared about: if a single bad YAML
        // shows up in compare_degrees, return its parse error inline so the
        // good degrees still come back with metrics.
        let value = fresh_metrics("not: valid: yaml: {{", None);
        assert!(value.is_object());
        assert!(
            value.get("parse_error").is_some(),
            "invalid YAML must surface parse_error"
        );
        assert!(
            value.get("plans_analyzed").is_none(),
            "no analysis fields when parsing fails"
        );
    }

    fn loaded(text: &str, program_key: Option<&str>) -> LoadedDegree {
        LoadedDegree {
            label: None,
            text: text.to_string(),
            program_key: program_key.map(str::to_string),
            source: serde_json::json!({ "kind": "inline" }),
        }
    }

    #[test]
    fn a_stored_program_without_a_run_says_why_without_failing_the_call() {
        let yaml = include_str!("../../../samples/degrees/uhm-ics-bscs-general.yaml");
        let stored = |key: &str| -> Result<serde_json::Value, String> {
            Err(format!("no stored `full` run for {key}"))
        };
        let out: serde_json::Value = serde_json::from_str(&compare_json(
            vec![loaded(yaml, Some("prog:none"))],
            Some(CompareMetrics::Stored),
            None,
            DEFAULT_ELECTIVE_MIN_OPTIONS,
            &stored,
        ))
        .unwrap();
        assert_eq!(
            out["degrees"][0]["metrics"]["error"],
            "no stored `full` run for prog:none"
        );
        assert!(
            out.get("error").is_none(),
            "one entry's missing run must not become the call's failure"
        );
    }

    #[test]
    fn a_comparison_names_each_degree_and_takes_stored_metrics_only_for_stored_ones() {
        let yaml = include_str!("../../../samples/degrees/uhm-ics-bscs-general.yaml");
        let stored = |key: &str| Ok(serde_json::json!({ "run_key": format!("run-{key}") }));
        let out: serde_json::Value = serde_json::from_str(&compare_json(
            vec![loaded(yaml, Some("prog:1")), loaded(yaml, None)],
            Some(CompareMetrics::Stored),
            None,
            DEFAULT_ELECTIVE_MIN_OPTIONS,
            &stored,
        ))
        .expect("json");
        assert_eq!(out["count"], 2);
        assert_eq!(out["metrics"], "stored");
        assert_eq!(out["degrees"][0]["metrics"]["run_key"], "run-prog:1");
        assert!(out["degrees"][1]["metrics"]["error"]
            .as_str()
            .unwrap()
            .contains("fresh"));
        assert!(
            out["degrees"][0]["name"].is_string(),
            "identity comes from the degree"
        );
        assert!(
            out["degrees"][0].get("text").is_none(),
            "the degree is not echoed back"
        );
    }

    /// Omitted, `metrics` follows each source: the stored program is read from its stored
    /// run, never enumerated, and the inline degree is enumerated.
    #[test]
    fn metrics_omitted_reads_stored_programs_and_enumerates_the_rest() {
        let tiny = "degree: {id: t, institution: T, program: T, total_credits: 3, gpa_minimum: 2.0}\n\
                    requirements:\n  core: {name: Core, type: all, category: major, courses: [CS101]}\n\
                    courses:\n  CS101: {title: Intro, prefix: CS, number: \"101\", credits: 3}\n";
        let stored = |key: &str| Ok(serde_json::json!({ "run_key": format!("run-{key}") }));
        let out: serde_json::Value = serde_json::from_str(&compare_json(
            vec![loaded(tiny, Some("prog:1")), loaded(tiny, None)],
            None,
            None,
            DEFAULT_ELECTIVE_MIN_OPTIONS,
            &stored,
        ))
        .expect("json");
        assert_eq!(out["metrics"], "by_source");
        assert_eq!(out["degrees"][0]["metrics_from"], "stored");
        assert_eq!(out["degrees"][0]["metrics"]["run_key"], "run-prog:1");
        assert_eq!(out["degrees"][1]["metrics_from"], "fresh");
        assert_eq!(out["degrees"][1]["metrics"]["plans_analyzed"], 1);
    }

    /// `max_plans` is taken only where some entry is enumerated with it.
    #[test]
    fn max_plans_is_refused_where_nothing_is_enumerated_with_it() {
        let yaml = "degree: {id: t}";
        let stored = || vec![loaded(yaml, Some("prog:1")), loaded(yaml, None)];
        let fresh_only = || vec![loaded(yaml, None)];
        let cases = [
            (Some(5), None, stored(), true),
            (Some(5), Some(CompareMetrics::Stored), fresh_only(), true),
            (Some(5), Some(CompareMetrics::None), fresh_only(), true),
            (Some(5), Some(CompareMetrics::Fresh), stored(), false),
            (Some(5), None, fresh_only(), false),
            (None, None, stored(), false),
        ];
        for (max_plans, mode, degrees, refused) in cases {
            let out = refuse_fresh_settings(max_plans, mode, &degrees);
            assert_eq!(out.is_some(), refused, "{max_plans:?} {mode:?}: {out:?}");
            if let Some(out) = out {
                assert!(
                    out.contains("bad_arguments") && out.contains("metrics=\\\"fresh\\\""),
                    "{out}"
                );
            }
        }
    }

    #[test]
    fn metrics_none_gives_identity_only() {
        let yaml = include_str!("../../../samples/degrees/uhm-ics-bscs-general.yaml");
        let never = |_: &str| -> Result<serde_json::Value, String> {
            panic!("stored lookup must not run for metrics=none")
        };
        let out: serde_json::Value = serde_json::from_str(&compare_json(
            vec![loaded(yaml, None)],
            Some(CompareMetrics::None),
            None,
            DEFAULT_ELECTIVE_MIN_OPTIONS,
            &never,
        ))
        .expect("json");
        assert!(out["degrees"][0].get("metrics").is_none());
    }

    #[test]
    fn a_degree_with_few_prerequisites_recorded_is_warned_of() {
        let degree = |prerequisites: &str| {
            format!(
                "degree: {{ id: t, name: T }}\nrequirements: {{}}\ncourses:\n  \
                 CS1: {{ title: A, prefix: CS, number: '1', credits: 3 }}\n  \
                 CS2: {{ title: B, prefix: CS, number: '2', credits: 3{prerequisites} }}\n"
            )
        };
        let never = |_: &str| panic!("no stored run is read");
        let compare = |texts: [&str; 2]| -> serde_json::Value {
            let degrees = texts.map(|text| loaded(text, None)).into();
            let none = Some(CompareMetrics::None);
            let json = compare_json(degrees, none, None, DEFAULT_ELECTIVE_MIN_OPTIONS, &never);
            serde_json::from_str(&json).expect("json")
        };
        let (none, half) = (degree(""), degree(", prerequisites: CS1"));
        let warnings = &compare([&half, &none])["warnings"];
        assert_eq!(warnings.as_array().map(Vec::len), Some(1), "{warnings}");
        let warning = warnings[0].as_str().expect("text");
        assert!(warning.contains("0 of 2 courses (0.0%)"), "{warning}");
        // Two schools can have a degree of the same name.
        let named = none.replace("name: T }", "name: T, institution: 'Example State' }");
        let warning = &compare([&half, &named])["warnings"][0];
        let warning = warning.as_str().expect("text");
        assert!(
            warning.starts_with("T (Example State): 0 of 2"),
            "{warning}"
        );
        assert!(compare([&half, &half]).get("warnings").is_none());
    }

    /// They come from the document, so no choice of run changes them or leaves them out.
    #[test]
    fn document_metrics_come_with_every_entry_whatever_its_metrics() {
        let yaml = include_str!("../../../samples/degrees/csu-cs-bscs-general.yaml");
        let (program, _) = parse_degree_auto(yaml).expect("the sample parses");
        let run = |_: &str| Ok(serde_json::json!({}));
        for elective_min_options in [DEFAULT_ELECTIVE_MIN_OPTIONS, 2] {
            // The figures alone: what is said of each requirement would fill a comparison.
            let figures = DocumentMetrics::figures_of(&program, elective_min_options);
            let expected = serde_json::to_value(figures).unwrap();
            assert!(expected.get("effective_choice_bits").is_some());
            assert!(expected.get("usable_options").is_none());
            assert!(expected.get("nominal_choice_by_requirement").is_none());
            for mode in [CompareMetrics::None, CompareMetrics::Stored] {
                let out: serde_json::Value = serde_json::from_str(&compare_json(
                    vec![loaded(yaml, Some("prog:1"))],
                    Some(mode),
                    None,
                    elective_min_options,
                    &run,
                ))
                .expect("json");
                assert_eq!(out["degrees"][0]["document_metrics"], expected, "{mode:?}");
            }
        }
    }

    #[test]
    fn variant_is_refused_where_no_stored_run_is_read() {
        let degree = |stored: bool| LoadedDegree {
            label: None,
            text: String::new(),
            program_key: stored.then(|| "prog:1|x".to_string()),
            source: serde_json::Value::Null,
        };
        let (stored, fresh) = (vec![degree(true), degree(false)], vec![degree(false)]);
        for (variant, mode, degrees, refused) in [
            (None, Some(CompareMetrics::Fresh), &stored, false),
            (Some("trimmed"), None, &stored, false),
            (
                Some("trimmed"),
                Some(CompareMetrics::Stored),
                &stored,
                false,
            ),
            // Each entry says it is not a stored program; the variant is not the problem.
            (Some("trimmed"), Some(CompareMetrics::Stored), &fresh, false),
            (Some("trimmed"), Some(CompareMetrics::Fresh), &stored, true),
            (Some("trimmed"), Some(CompareMetrics::None), &stored, true),
            (Some("trimmed"), None, &fresh, true),
        ] {
            let refusal = refuse_unread_variant(variant, mode, degrees);
            assert_eq!(
                refusal.is_some(),
                refused,
                "{variant:?} {mode:?}: {refusal:?}"
            );
            if let Some(refusal) = refusal {
                assert!(refusal.contains("bad_arguments"), "{refusal}");
            }
        }
    }
}
