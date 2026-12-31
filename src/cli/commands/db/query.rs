//! `db query`: read-only access to the stored data.

use super::{connect_or_exit, is_error_payload, runtime_or_exit};
use crate::args::{
    DegreesArgs, DemographicsArgs, DemographicsGrouping, QuerySubcommand, SchoolsArgs,
};
use crate::output::OutputFormat;
use nu_analytics::config::Config;
use nu_analytics::database::DbClient;
use std::sync::Arc;

/// The core request `db query demographics` asks.
fn demographics_request(
    args: &DemographicsArgs,
) -> nu_analytics::core::query::completions::CompletionDemographicsRequest {
    use nu_analytics::core::query::completions::{
        CompletionDemographicsRequest, DemographicsGroupBy,
    };
    CompletionDemographicsRequest {
        // `--degree` picks its own grouping; clap's default `total` would be refused.
        group_by: args.degree.is_none().then_some(match args.group_by {
            DemographicsGrouping::Total => DemographicsGroupBy::Total,
            DemographicsGrouping::School => DemographicsGroupBy::School,
            DemographicsGrouping::Cip => DemographicsGroupBy::Cip,
        }),
        unitid: args.school,
        carnegie_class: args.carnegie_class,
        control: args.control,
        state: args.state.clone(),
        hbcu: only(args.hbcu),
        tribal: only(args.tribal),
        cip_prefix: args.cip.clone(),
        cip_codes: args.cip_codes.clone(),
        award_level: args.award_level,
        major_num: args.major_num,
        urm_groups: args.urm_groups.clone(),
        small_n_cutoff: args.small_n_cutoff,
        year: args.year,
        // `--raw` is the opt-out: both figures is the useful default, and the ratios are
        // what make counts comparable across schools of different sizes.
        include_representation: Some(!args.raw),
        limit: args.limit,
        degree_id: args.degree.clone(),
        ..CompletionDemographicsRequest::default()
    }
}

/// The CLI flag for a request filter, for refusal messages.
const fn demographics_flag(
    filter: nu_analytics::core::query::completions::DemoFilter,
) -> &'static str {
    use nu_analytics::core::query::completions::DemoFilter;
    match filter {
        DemoFilter::CarnegieClass => "--carnegie-class",
        DemoFilter::Control => "--control",
        DemoFilter::State => "--state",
        DemoFilter::Hbcu => "--hbcu",
        DemoFilter::Tribal => "--tribal",
        DemoFilter::Limit => "--limit",
        // No flag sets these; named by field if one ever does.
        DemoFilter::InstSizeMin => "inst_size_min",
        DemoFilter::MinCompletions => "min_completions",
    }
}

/// Refuse flags the chosen `--group-by` cannot honour, by flag name.
///
/// Which grouping applies which filter is core's rule
/// (`completions::inapplicable_filters`); this only names the flags. Accepting one
/// silently would answer a narrower question than the caller asked, with nothing in the
/// output to show it: `--state` with `--group-by cip` would return the one school regardless.
fn refuse_inapplicable(
    grouping: DemographicsGrouping,
    request: &nu_analytics::core::query::completions::CompletionDemographicsRequest,
) -> Option<String> {
    let ignored: Vec<&str> = nu_analytics::core::query::completions::inapplicable_filters(request)
        .into_iter()
        .map(demographics_flag)
        .collect();
    if ignored.is_empty() {
        return None;
    }

    let grouping = grouping.as_str();
    // Pointing a `--limit`-only refusal at `--group-by school` would answer a different
    // question rather than fix the flag.
    let tip = if ignored == ["--limit"] {
        format!("--group-by {grouping} returns one aggregated result set, so there is nothing to limit — drop --limit")
    } else {
        "Use --group-by school, which applies every institution filter".to_string()
    };
    Some(
        serde_json::json!({
            "error": format!("--group-by {grouping} cannot apply {}", ignored.join(", ")),
            "group_by": grouping,
            "unsupported": ignored,
            "tip": tip,
        })
        .to_string(),
    )
}

/// `db query demographics`: one core request at the chosen grouping.
async fn run_demographics(client: &Arc<DbClient>, args: DemographicsArgs) -> String {
    let request = demographics_request(&args);
    if let Some(payload) = refuse_inapplicable(args.group_by, &request) {
        return payload;
    }
    if matches!(args.group_by, DemographicsGrouping::Cip) && args.school.is_none() {
        // Returned as a payload rather than printed, so it renders and exits through the
        // same path as an engine-reported failure.
        return serde_json::json!({
            "error": "--group-by cip needs --school: per-CIP rows are scoped to one institution",
            "tip": "Add --school <UNITID>, or use --group-by school to compare institutions",
        })
        .to_string();
    }
    nu_analytics::core::query::completions::execute_json(client, request).await
}

/// A bare boolean flag as an engine filter.
///
/// `--hbcu` means "only HBCUs"; absent means "do not filter", which is `None`. Mapping
/// absent to `Some(false)` would silently exclude every HBCU from an unfiltered listing.
const fn only(flag: bool) -> Option<bool> {
    if flag {
        Some(true)
    } else {
        None
    }
}

/// Run `subcommand` against its query engine and return the engine's JSON payload.
///
/// Split from `run_query` so the plumbing there — runtime, client, rendering, exit code —
/// stays readable as the command list grows. Each arm is one engine call; the arms with
/// enough fields to obscure that live in their own function below.
async fn dispatch_query(client: &Arc<DbClient>, subcommand: QuerySubcommand) -> String {
    use nu_analytics::core::query::{cip_codes, lookup};

    match subcommand {
        QuerySubcommand::Schools(args) => query_schools(client, args).await,
        QuerySubcommand::Degrees(args) => query_degrees(client, args).await,
        QuerySubcommand::Demographics(args) => run_demographics(client, args).await,
        QuerySubcommand::Metrics {
            degree,
            variant,
            all,
            limit,
        } => query_metrics(client, degree, variant, all, limit).await,
        QuerySubcommand::Cip {
            search,
            prefix,
            limit,
        } => {
            cip_codes::execute_json(
                client,
                cip_codes::SearchCipCodesRequest {
                    query: search,
                    prefix,
                    limit,
                },
            )
            .await
        }
        QuerySubcommand::Lookup { table } => {
            lookup::execute_json(client, lookup::GetLookupCodesRequest { table }).await
        }
    }
}

/// Search institutions, optionally joined to the degree programs stored for them.
async fn query_schools(client: &Arc<DbClient>, args: SchoolsArgs) -> String {
    use nu_analytics::core::query::institutions;
    let req = institutions::SearchInstitutionsRequest {
        name: args.name,
        state: args.state,
        carnegie_class: args.carnegie_class,
        control: args.control,
        hbcu: only(args.hbcu),
        tribal: only(args.tribal),
        inst_size_min: None,
        limit: args.limit,
        unitid: None,
        with_programs: Some(args.with_programs),
    };
    institutions::execute_json(client, req).await
}

/// Search stored degree programs.
async fn query_degrees(client: &Arc<DbClient>, args: DegreesArgs) -> String {
    use nu_analytics::core::query::degrees;
    let req = degrees::SearchDegreesRequest {
        name: args.name,
        unitid: args.school,
        cip_prefix: args.cip,
        catalog_year: args.catalog_year,
        degree_type: args.degree_type,
        program_kind: args.kind,
        discipline: None,
        limit: args.limit,
    };
    degrees::execute_search_json(client, req).await
}

/// Report stored analysis runs for one program.
async fn query_metrics(
    client: &Arc<DbClient>,
    degree: String,
    variant: Option<String>,
    all: bool,
    limit: Option<usize>,
) -> String {
    use nu_analytics::core::query::metrics;
    metrics::execute_json(
        client,
        metrics::GetDegreeMetricsRequest {
            degree,
            variant,
            // `--all` is the opt-out: newest-per-variant is what "the metrics for this
            // degree" means, and history is the rarer ask.
            latest: Some(!all),
            limit,
            include_plans: None,
            include_course_metrics: None,
        },
    )
    .await
}

/// Run one `db query` subcommand: connect, dispatch, render, and set the exit status.
///
/// The engines report failure in their JSON payload rather than by returning an error, so
/// this is also where a payload carrying `error` becomes exit status 1 — a script reading
/// stdout needs the two to agree.
pub(super) fn run_query(
    config: &Config,
    subcommand: Option<QuerySubcommand>,
    sql_file: Option<&std::path::Path>,
    max_rows: Option<usize>,
    format: OutputFormat,
) {
    let rt = runtime_or_exit();
    let client = Arc::new(connect_or_exit(&rt, config));

    let json = match (subcommand, sql_file) {
        // clap cannot express "conflicts with a subcommand", so the check lives here.
        (Some(_), Some(_)) => serde_json::json!({
            "error": "--sql runs instead of a subcommand, not alongside one",
            "tip": "Drop one: `db query --sql <FILE>`, or `db query schools ...`",
        })
        .to_string(),
        (Some(sub), None) => rt.block_on(dispatch_query(&client, sub)),
        (None, Some(path)) => match std::fs::read_to_string(path) {
            Ok(sql) => rt.block_on(nu_analytics::core::query::sql::execute_json(
                &client, &sql, max_rows,
            )),
            // Named payload rather than a bare eprintln so a caller reading stdout sees
            // the failure in the same shape as every other one.
            Err(e) => serde_json::json!({
                "error": format!("cannot read {}: {e}", path.display()),
            })
            .to_string(),
        },
        (None, None) => serde_json::json!({
            "error": "nothing to run: give a subcommand or --sql <FILE>",
            "tip": "`nuanalytics db query --help` lists the subcommands",
        })
        .to_string(),
    };

    println!("{}", crate::output::render(&json, format));

    // The engines report failure in their payload rather than by returning an error, so
    // a caller scripting this needs the exit code to agree with what it just read.
    if is_error_payload(&json) {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusal `run_demographics` applies, from the flags alone.
    fn reject_unsupported_demographics_filters(args: &DemographicsArgs) -> Option<String> {
        refuse_inapplicable(args.group_by, &demographics_request(args))
    }

    fn demo_args(group_by: DemographicsGrouping) -> DemographicsArgs {
        DemographicsArgs {
            school: None,
            cip: None,
            cip_codes: None,
            year: None,
            award_level: None,
            major_num: None,
            urm_groups: None,
            small_n_cutoff: None,
            state: None,
            control: None,
            carnegie_class: None,
            hbcu: false,
            tribal: false,
            group_by,
            raw: false,
            limit: None,
            degree: None,
        }
    }

    #[test]
    fn test_reject_demographics_filters_allows_a_bare_request() {
        for g in [
            DemographicsGrouping::Total,
            DemographicsGrouping::School,
            DemographicsGrouping::Cip,
        ] {
            assert!(
                reject_unsupported_demographics_filters(&demo_args(g)).is_none(),
                "{g:?} rejected a request with no filters"
            );
        }
    }

    #[test]
    fn test_reject_demographics_filters_names_each_unsupported_flag_for_its_grouping() {
        // One case per (grouping, flag) pair the engines cannot honour. Expected labels
        // are literals rather than recomputed from `group_by`, which would just restate
        // the production match.
        type Set = fn(&mut DemographicsArgs);
        let cases: [(DemographicsGrouping, &str, &str, Set); 6] = [
            (DemographicsGrouping::Total, "total", "--limit", |a| {
                a.limit = Some(5);
            }),
            (DemographicsGrouping::Cip, "cip", "--state", |a| {
                a.state = Some("HI".to_string());
            }),
            (DemographicsGrouping::Cip, "cip", "--control", |a| {
                a.control = Some(1);
            }),
            (DemographicsGrouping::Cip, "cip", "--carnegie-class", |a| {
                a.carnegie_class = Some(15);
            }),
            (DemographicsGrouping::Cip, "cip", "--hbcu", |a| {
                a.hbcu = true;
            }),
            (DemographicsGrouping::Cip, "cip", "--limit", |a| {
                a.limit = Some(5);
            }),
        ];
        for (grouping, label, flag, set) in cases {
            let mut args = demo_args(grouping);
            set(&mut args);
            let payload = reject_unsupported_demographics_filters(&args)
                .unwrap_or_else(|| panic!("{grouping:?} silently ignored {flag}"));
            let v: serde_json::Value = serde_json::from_str(&payload).expect("valid json");
            assert_eq!(v["unsupported"], serde_json::json!([flag]), "{payload}");
            assert_eq!(v["group_by"], serde_json::json!(label), "{payload}");
            assert!(
                v["error"].as_str().is_some_and(|e| e.contains(flag)),
                "the message must name the flag, not just the array: {payload}"
            );
        }
    }

    #[test]
    fn test_reject_demographics_filters_keeps_the_filters_each_grouping_does_support() {
        // Over-rejection breaks a working command just as silently as under-rejection
        // answers the wrong question, so pin the accept side too.
        let mut total = demo_args(DemographicsGrouping::Total);
        total.school = Some(141_574);
        total.state = Some("HI".to_string());
        total.control = Some(1);
        total.carnegie_class = Some(15);
        total.year = Some(2024);
        total.award_level = Some(5);
        total.cip = Some("11.".to_string());
        // `total` applies these to the aggregate as well.
        total.hbcu = true;
        total.tribal = true;
        assert_eq!(reject_unsupported_demographics_filters(&total), None);

        let mut cip = demo_args(DemographicsGrouping::Cip);
        cip.school = Some(141_574);
        cip.year = Some(2024);
        cip.award_level = Some(5);
        cip.cip_codes = Some("11.0701".to_string());
        assert_eq!(reject_unsupported_demographics_filters(&cip), None);
    }

    #[test]
    fn test_reject_demographics_filters_accepts_every_institution_filter_by_school() {
        let mut args = demo_args(DemographicsGrouping::School);
        args.hbcu = true;
        args.tribal = true;
        args.state = Some("HI".to_string());
        args.control = Some(1);
        args.carnegie_class = Some(15);
        args.limit = Some(10);
        assert!(reject_unsupported_demographics_filters(&args).is_none());
    }

    #[test]
    fn test_reject_demographics_filters_names_every_unsupported_flag_at_once() {
        // One round trip should list them all rather than make the caller rediscover
        // the next one after each fix.
        let mut args = demo_args(DemographicsGrouping::Cip);
        args.state = Some("HI".to_string());
        args.control = Some(1);
        args.tribal = true;
        let payload = reject_unsupported_demographics_filters(&args).expect("refusal");
        for flag in ["--state", "--control", "--tribal"] {
            assert!(payload.contains(flag), "{flag} missing from {payload}");
        }
    }

    #[test]
    fn test_reject_demographics_filters_tip_for_limit_alone_does_not_change_the_question() {
        // Switching to --group-by school would answer something else, not fix --limit.
        let mut args = demo_args(DemographicsGrouping::Total);
        args.limit = Some(5);
        let payload = reject_unsupported_demographics_filters(&args).expect("refusal");
        let v: serde_json::Value = serde_json::from_str(&payload).expect("valid json");
        let tip = v["tip"].as_str().expect("tip");
        assert!(tip.contains("drop --limit"), "unhelpful tip: {tip}");
        assert!(
            !tip.contains("--group-by school"),
            "tip points at a different question: {tip}"
        );
    }

    #[test]
    fn test_reject_demographics_filters_emits_an_error_key_so_the_exit_code_agrees() {
        // run_query decides the exit status by looking for `error`; without it the
        // refusal would print and then report success.
        let mut args = demo_args(DemographicsGrouping::Total);
        args.limit = Some(5);
        let payload = reject_unsupported_demographics_filters(&args).expect("refusal");
        let v: serde_json::Value = serde_json::from_str(&payload).expect("valid json");
        assert!(v.get("error").is_some(), "no error key: {payload}");
    }

    #[test]
    fn test_degree_demographics_does_not_send_the_default_grouping() {
        // clap fills in `total` by default; degree mode refuses any grouping but cip.
        let mut a = demo_args(DemographicsGrouping::Total);
        (a.school, a.degree) = (Some(167_358), Some("neu-bscs".into()));
        let r = demographics_request(&a);
        assert!(r.group_by.is_none());
        assert_eq!(r.degree_id.as_deref(), Some("neu-bscs"));
    }

    #[test]
    fn test_demographics_request_maps_every_flag() {
        let mut a = demo_args(DemographicsGrouping::School);
        (a.hbcu, a.tribal, a.raw) = (true, true, true);
        (a.school, a.limit, a.control, a.carnegie_class) = (Some(1), Some(3), Some(1), Some(15));
        (a.year, a.award_level, a.major_num) = (Some(2024), Some(5), Some(2));
        a.state = Some("MA".into());
        a.cip = Some("11.".into());
        a.cip_codes = Some("11.0701".into());
        (a.urm_groups, a.small_n_cutoff) = (Some("black".into()), Some(5));
        let r = demographics_request(&a);
        assert_eq!(
            (r.urm_groups.as_deref(), r.small_n_cutoff),
            (Some("black"), Some(5))
        );
        assert_eq!(
            (r.hbcu, r.tribal, r.include_representation),
            (Some(true), Some(true), Some(false)),
            "a bare flag is Some(true); --raw turns the ratios off"
        );
        assert_eq!(
            (
                r.unitid,
                r.limit,
                r.control,
                r.carnegie_class,
                r.year,
                r.award_level,
                r.major_num
            ),
            (
                Some(1),
                Some(3),
                Some(1),
                Some(15),
                Some(2024),
                Some(5),
                Some(2)
            )
        );
        assert_eq!(
            (
                r.state.as_deref(),
                r.cip_prefix.as_deref(),
                r.cip_codes.as_deref()
            ),
            (Some("MA"), Some("11."), Some("11.0701"))
        );
        let bare = demographics_request(&demo_args(DemographicsGrouping::Total));
        assert_eq!(
            (bare.hbcu, bare.tribal, bare.include_representation),
            (None, None, Some(true)),
            "an unset flag filters nothing, rather than selecting non-HBCUs"
        );
        for g in [
            DemographicsGrouping::Total,
            DemographicsGrouping::School,
            DemographicsGrouping::Cip,
        ] {
            assert_eq!(
                demographics_request(&demo_args(g))
                    .group_by
                    .map(nu_analytics::core::query::completions::DemographicsGroupBy::as_str),
                Some(g.as_str())
            );
        }
    }
}
