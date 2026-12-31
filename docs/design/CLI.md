# Command-Line Design Notes

For contributors: why three of the database commands work the way they do. How to use them is in
[Reading the database](../database/reading.md), and `nuanalytics <command> --help` lists every
option.

## `db query --sql`

**Why a Postgres function rather than a SQL endpoint.** PostgREST exposes none, and
`db exec-sql` reaches the Supabase *Management API*, which needs a project ref a
self-hosted deployment does not have. `query_readonly(q text, max_rows integer)` — defined
at the end of `docs/database/programs-schema.sql` and installed by `db bootstrap` — is
called over `/rest/v1/rpc/`, the same transport everything else uses, so one code path
serves cloud and self-hosted alike.

**The read-only guarantee is the engine's, not the CLI's**, and it is worth being exact
about which mechanism, because the obvious answer is wrong. Declaring the function
`STABLE` makes **PostgREST** run the call in a `READ ONLY` transaction, and Postgres then
refuses every write:

| sent to `/rest/v1/rpc/query_readonly` | result |
|---|---|
| `UPDATE programs SET name = name` | `42601` syntax error — DML cannot sit in a subquery |
| `SELECT 1) AS x; DROP TABLE programs; --` | `42601` — the smuggled statement cannot parse |
| `WITH x AS (DELETE … RETURNING 1) SELECT * FROM x` | `0A000` "must be at the top level" |
| `SELECT nextval('completions_id_seq')` | `25006` read-only transaction; sequence unmoved |

The last row is the one that proves it. plpgsql *does* run a non-volatile function's
dynamic SQL through SPI with `read_only` set, but that flag only rejects non-`SELECT`
commands. It does not stop a volatile function called inside a `SELECT` from writing: the
same call over `psql`, in an ordinary read-write transaction, advances the sequence. So the
protection applies only to callers that go through PostgREST. `DbClient` speaks nothing else.

**`SECURITY INVOKER` with a fixed `search_path`** keeps the caller's own row-level security in
force and blocks search-path hijack. It is not a write barrier, since the schema grants
authenticated members `FOR ALL` on several tables. The client-side check that refuses a
non-`SELECT` before the round trip exists for a clearer message, and is deliberately a filter on
obvious writes rather than a SQL parser.

**`--max-rows` is applied inside the function.** The result is one `jsonb` value, so
`PGRST_DB_MAX_ROWS` does not cap it, and without a bound a broad query would return one very large
payload. The function also sets `statement_timeout = '30s'`.

## `db report`

**It loads the stored run rather than analyzing the degree again.** That is what makes the
report's numbers match `db query metrics`: a fresh run can differ if the settings or the analyzer
version do.

The report reads only reduced statistics, all of which are stored: `analysis_runs.degree_metrics`
has the degree-level summaries that the box plots draw, `analysis_course_metrics` the per-course
ones, and `analysis_plans` the selected schedules. The degree itself comes from
`programs.document`. The `MetricsAggregator` cannot be rebuilt, since it holds every per-plan
observation and only its reduction is kept, which is why `DegreeReportContext` takes a
`ReportStats` and not the aggregator.

Two fields the schema does not carry are filled with defaults, because the HTML never reads them:
`PlanScore::avg_chain_length` and `PlanVariant::requirement_choices`. A third, the metrics of each
course in a plan (`ScoredPlan::course_metrics`), stays empty, and the graph leaves those figures out.

**Which prerequisite edge gets drawn, when there is a choice.** A course whose prerequisite is an
OR group (`CS430` needs `CS314 | CS370`) can have several options in the same plan. The graph
draws the edges of the plan's own graph, the one its metrics are made from (`plan_dag.rs`). For a
stored run that graph is built again from the stored document and the courses of the plan.

## `db query demographics`

Each `--group-by` is one SQL query (`src/core/query/catalog/completions_*.sql`), and the CIP 99
grand-total rows are left out of every sum. A filter that the chosen grouping cannot honour — an
institution filter with `cip`, which is one school, or `--limit` with `total` — is **refused by
name**. Dropping `--state` silently would answer for the one school under a heading that said
otherwise.
