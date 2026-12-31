//! `degree analyze --from-db`: find a stored program and analyze its document.

use super::analyze::{analyze_program, AnalyzeOptions};
use crate::commands::one_line;
use nu_analytics::config::Config;
use std::process;

/// One stored `programs` row, projected to the columns needed to resolve and
/// analyze a program by name (the lossless `document` plus identity fields used
/// for the candidate list and the "loaded" banner).
#[derive(Debug, Clone, serde::Deserialize)]
struct StoredProgramRow {
    program_key: String,
    name: String,
    unitid: Option<i32>,
    institution_raw: Option<String>,
    catalog_year: Option<String>,
    document: serde_json::Value,
}

/// Columns selected when resolving a `--from-db` program (lossless `document`
/// last, identity fields for the banner / candidate list first).
const FROM_DB_COLS: &str =
    "program_key,degree_id,name,unitid,institution_raw,catalog_year,document";

/// Cap on candidate rows fetched while resolving a `--from-db` name.
const FROM_DB_MAX_ROWS: usize = 25;

/// Run `degree analyze --from-db <NAME>`: fetch one stored program's canonical
/// degree from the database and analyze it with the same options as the
/// file-based path. This is single-program only (no worker pool / `--jobs`).
///
/// Resolution ladder: exact `program_key`, then exact `degree_id` (the newest dated
/// version of each program), then a `name` substring (`ILIKE`). Zero matches exits non-zero; multiple matches
/// print the candidates and exit non-zero; exactly one is parsed from its
/// `document` and analyzed.
pub fn run_analyze_from_db(name: &str, options: &AnalyzeOptions, config: &Config) {
    let rt = crate::commands::db::runtime_or_exit();
    let client = crate::commands::db::connect_or_exit(&rt, config);
    let rows = match rt.block_on(resolve_program_rows(&client, name)) {
        Ok(rows) => rows,
        Err(e) => {
            let e = crate::commands::db::with_next_steps(&e, client.endpoint());
            crate::commands::db::fail(&format!("Database query failed: {e}"))
        }
    };

    match rows.len() {
        0 => {
            eprintln!("✗ no stored program matches '{name}'");
            process::exit(1);
        }
        1 => {
            let row = &rows[0];
            let program = match nu_analytics::core::degree::from_unified_value(&row.document) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!(
                        "✗ failed to parse stored document for '{}': {e}",
                        row.program_key
                    );
                    process::exit(1);
                }
            };
            print_loaded_program(row);
            let graduates = options.include_demographics.map(|school| {
                let key = Some(row.program_key.as_str());
                crate::commands::graduates::of_degree(&rt, &client, &program.degree, school, key)
            });
            if let Err(e) = analyze_program(&program, graduates.as_ref(), options, config) {
                eprintln!("Error: {e}");
                process::exit(1);
            }
        }
        n => {
            eprintln!(
                "⚠ '{name}' matched {n} stored programs — re-run with a more specific name or the exact program_key:"
            );
            for line in format_program_candidates(&rows) {
                eprintln!("  • {line}");
            }
            process::exit(1);
        }
    }
}

/// Resolve a `--from-db` name to candidate `programs` rows: an exact `program_key`, then
/// an exact `degree_id`, then a `name` substring (`find_programs`), each capped at
/// [`FROM_DB_MAX_ROWS`] so an over-broad name can't pull the whole table.
async fn resolve_program_rows(
    client: &nu_analytics::database::DbClient,
    name: &str,
) -> Result<Vec<StoredProgramRow>, nu_analytics::database::DatabaseError> {
    nu_analytics::core::query::degrees::find_programs(
        client,
        FROM_DB_COLS,
        nu_analytics::database::QueryFilters::new,
        name,
        FROM_DB_MAX_ROWS,
    )
    .await
}

/// Print the "loaded program" banner for a resolved `--from-db` row
/// (name + `program_key` + unitid).
fn print_loaded_program(row: &StoredProgramRow) {
    let unitid = row
        .unitid
        .map_or_else(|| "unresolved".to_string(), |u| u.to_string());
    // Status, not output: on stderr like the file path's "Loaded degree", so a
    // `--target-course` answer on stdout stays parseable.
    let what = format!(
        "✓ Loaded stored program: {} (program_key {} · unitid {unitid})",
        row.name, row.program_key
    );
    eprintln!("{}", one_line(&what));
}

/// Format candidate program rows into one display line each for the ambiguous
/// `--from-db` message: `program_key  ·  name  ·  institution_raw  ·
/// catalog_year`. Pure (no DB / no I/O) so it can be unit-tested offline.
fn format_program_candidates(rows: &[StoredProgramRow]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let institution = r.institution_raw.as_deref().unwrap_or("(unknown)");
            let catalog = r.catalog_year.as_deref().unwrap_or("(no catalog year)");
            one_line(&format!(
                "{}  ·  {}  ·  {institution}  ·  {catalog}",
                r.program_key, r.name
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stored_program_row_parses_the_select_shape() {
        // Pins `StoredProgramRow`'s contract against what the `programs` select
        // returns: `name` required, `unitid` optional, malformed rows dropped.
        // The dropping itself is `core::json::parse_json_array`'s, tested there;
        // what is local is which columns this row type demands.
        let value = serde_json::json!([
            {
                "program_key": "prog:1|2024-2025|BS",
                "degree_id": "cs-2024",
                "name": "Computer Science",
                "unitid": 1,
                "institution_raw": "Test U",
                "catalog_year": "2024-2025",
                "document": {}
            },
            { "program_key": "prog:bad", "document": {} },
            "not-an-object"
        ]);
        let rows = nu_analytics::core::json::parse_json_array::<StoredProgramRow>(&value);
        assert_eq!(rows.len(), 1, "only the well-formed row parses");
        assert_eq!(rows[0].program_key, "prog:1|2024-2025|BS");
        assert_eq!(rows[0].name, "Computer Science");
        assert_eq!(rows[0].unitid, Some(1));
    }

    #[test]
    fn test_format_program_candidates_layout_and_fallbacks() {
        let rows = vec![
            StoredProgramRow {
                program_key: "prog:1|2024-2025|BS".to_string(),
                name: "Computer Science".to_string(),
                unitid: Some(1),
                institution_raw: Some("Test University".to_string()),
                catalog_year: Some("2024-2025".to_string()),
                document: serde_json::Value::Null,
            },
            StoredProgramRow {
                program_key: "fp:abcdef".to_string(),
                name: "Data Science".to_string(),
                unitid: None,
                institution_raw: None,
                catalog_year: None,
                document: serde_json::Value::Null,
            },
        ];
        let lines = format_program_candidates(&rows);
        assert_eq!(
            lines[0],
            "prog:1|2024-2025|BS  ·  Computer Science  ·  Test University  ·  2024-2025"
        );
        // Missing institution_raw / catalog_year fall back to placeholders.
        assert_eq!(
            lines[1],
            "fp:abcdef  ·  Data Science  ·  (unknown)  ·  (no catalog year)"
        );
    }
}
