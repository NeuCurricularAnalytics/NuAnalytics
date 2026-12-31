//! SQL through the Supabase Management API: a cloud project only, and the only way this tool
//! changes a schema itself. A self-hosted stack has no such API, and there `psql` does it.

use std::time::Duration;

use super::client::http_client;

const API: &str = "https://api.supabase.com/v1/projects";

/// How long one file of SQL may run. A migration of a large table takes longer than the reads
/// that the usual limit is for.
const TIMEOUT: Duration = Duration::from_mins(10);

/// Run `sql` in the project `project_ref`, with the personal access token `management_key`.
///
/// Returns how many rows came back.
///
/// # Errors
/// What went wrong, in the API's own words where it answered.
pub async fn run_sql(management_key: &str, project_ref: &str, sql: &str) -> Result<usize, String> {
    let response = http_client()
        .map_err(|e| format!("HTTP client build failed: {e}"))?
        .post(format!("{API}/{project_ref}/database/query"))
        .timeout(TIMEOUT)
        .bearer_auth(management_key)
        .json(&serde_json::json!({ "query": sql }))
        .send()
        .await
        .map_err(|e| format!("HTTP request failed: {e}"))?;
    let status = response.status();
    let answer: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("Failed to parse response: {e}"))?;
    if status.is_success() {
        return Ok(answer.as_array().map_or(0, Vec::len));
    }
    let message = answer.get("message").or_else(|| answer.get("error"));
    let message = message.unwrap_or(&answer).as_str();
    Err(message.unwrap_or("Unknown error").to_string())
}
