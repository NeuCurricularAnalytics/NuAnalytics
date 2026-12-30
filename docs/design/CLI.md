# Command Line Program Design

Every command, and why the database commands work the way they do. It is also the guide to
reading the database with [`db query`](#db-query) and [`db report`](#db-report--the-html-report-for-a-stored-program),
and to removing old analysis runs with `db prune`. `nuanalytics <command> --help` lists
every option.

## Commands
The command line program has the following top-level commands:

* `config`   — manage settings
* `init`     — scaffold a new research project (degrees/, plans/, MCP wiring, skills)
* `planner`  — handle a single CSV plan, output the traditional curricular-analytics report
* `degree`   — operate on degree YAML files via nested subcommands (see below)
* `db`       — manage and read the Supabase backend (see below)
* `mcp`      — run the Model Context Protocol server over stdio

### `db` subcommands

Access:

* `db login`        — sign in and save the session; `--email` uses a password, so it works
  on a backend with no OAuth app
* `db logout`       — delete the saved session. The backend still accepts it until it
  expires, up to an hour
* `db whoami`       — show the signed-in user

Deployment:

* `db bootstrap`    — apply the schema and seed files in order; `--print` writes them out
  for `psql` and makes no network calls
* `db status`       — the endpoint, the session, and whether a read works. Exits 1 if not
* `db doctor`       — check the whole deployment. Exits 1 if a check fails
* `db exec-sql`     — run arbitrary SQL via the Supabase **Management API**. Cloud only —
  it needs a project ref, which a self-hosted endpoint does not have. This is the
  **write/DDL** path; to read, use `db query --sql`

Data in:

* `db ipeds-import` — import the IPEDS institutions and completions files
* `db import`       — store degree programs and their analysis
* `db cip`          — record the CIP codes schools confirm (`set`, `import`, `list`,
  `relink`, `remove`). Keyed on the program — school and `degree_id` — with a history
  (`--from YYYY-YYYY`); setting one corrects the stored programs, and every later import
  uses it in place of the document's guess. A program not built yet can be registered.
  See [Confirmed CIP codes](../database/setup.md#confirmed-cip-codes)
* `db validate`     — check stored data against the IPEDS file it came from
* `db prune`        — remove old analysis runs. `--keep 3` keeps the newest three of each
  program and variant; `--dry-run` only reports

Data out:

* `db query`        — read the database (see below)
* `db report`       — regenerate a stored program's analysis report as HTML

#### `db query`

Every subcommand prints JSON on stdout; `--format table` prints columns for a terminal. Logs
go to stderr, so `db query ... | jq` works. A failure prints JSON with an `error` key and
exits 1.

* `db query schools`      — institutions. `--name` is always a case-insensitive
  substring (`hawaii`), never exact; plus `--state`, `--control`, `--carnegie-class`,
  `--hbcu`, `--tribal`, `--with-programs`, `--limit`
* `db query degrees`      — stored programs: `--school <unitid>`, `--cip`,
  `--catalog-year`, `--degree-type`, `--kind`, `--name`, `--limit`. Each has its
  `degree_id`, and `cip_confirmed`, which is true when the school confirmed its CIP code
* `db query metrics`      — analysis runs for one program: `--degree` (program key or
  degree id), `--variant`, `--all`
* `db query demographics` — IPEDS completions by race and gender: `--school`, `--cip`,
  `--cip-codes`, `--year`, `--award-level`, `--major-num`, `--group-by`,
  `--urm-groups`, `--small-n-cutoff`, `--raw`.
  `--degree <DEGREE_ID>` (with `--school`) answers for one program instead: each IPEDS year
  under the CIP it was filed under that year, marked `confirmed` or `guessed`
* `db query cip`          — the CIP catalogue: `--search`, `--prefix`, `--limit`
* `db query lookup`       — an IPEDS lookup table, i.e. what the numeric codes mean
* `db query --sql <FILE>` — one read-only SELECT from a file, plus `--max-rows`

`--year` is the IPEDS year in the file name: 2024 counts degrees awarded in 2023-2024. Award
levels are 3 associate, 5 bachelor's, 7 master's, and 17 to 19 doctoral.

**`db query schools --with-programs` lists only the schools that have stored programs**, with
those programs attached. Most institutions have none. `--limit` counts only the ones listed.

#### `db report` — the HTML report for a stored program

```sh
nuanalytics db report --school 141574 --variant trimmed -o ./reports
nuanalytics db report --school hawaii                       # asks which degree / variant
nuanalytics db report --school 144050 --degree "Machine Learning" -o out.html
```

`--school` takes an IPEDS unitid or part of the institution name; `--degree` narrows when
a school has several programs. Anything omitted or ambiguous is **asked for**, with the
candidates numbered — and each line carries degree type, catalog year, institution and
unitid, because a name search can span institutions and two programs are often otherwise
identical. With no terminal attached it prints the same list and exits 1 rather than
blocking, so a script never hangs on a prompt nothing will answer.

`-o` infers what you meant: a path ending in `.html` is the file to write, anything else
is a directory (created if needed) holding `<degree-id>-analysis.html`. The written path
is echoed on stdout and the provenance line on stderr, so `REPORT=$(… db report …)` works.

**It loads the stored run rather than analyzing the degree again.** That is faster, and it is
what makes the report's numbers match `db query metrics`. A fresh run can differ from the
stored one if the settings or the analyzer version differ.

*How it works, for contributors.* The report reads only reduced statistics, all of which are
stored: `analysis_runs.degree_metrics` supplies the degree-level five-number
summaries the box plots draw, `analysis_course_metrics` the per-course ones, and
`analysis_plans` the curated shortest / longest / sample schedules. The canonical degree
comes from `programs.document`, which the structural parts (course catalogue, DAG,
equivalences) are derived from. The one thing that cannot be rebuilt is the
`MetricsAggregator` itself — its Welford accumulators and quantile reservoirs hold every
per-plan observation and only the reduction is persisted — which is why
`DegreeReportContext` takes a `ReportStats` (the reduced view) rather than the aggregator.

**Which prerequisite edge gets drawn, when there is a choice.** A course whose
prerequisite is an OR group (`CS430` needs `CS314 | CS370`) can have several options in
the same plan. The graph draws one edge, and it picks the option the schedule actually
clears — every course in the chosen path placed strictly *before* the dependent's term. If
no option comes earlier, it draws the first one.

This is about the *picture* only. Course placement comes from the stored schedule, and
metrics use `plan_dag.rs`, so no figure depends on it.

Three fields the schema does not carry are filled with defaults that were each checked
against the renderer first: `PlanScore::avg_chain_length`,
`PlanVariant::requirement_choices` and `ScoredPlan::course_metrics` are never read when
producing HTML.

#### `db query --sql` — the read-only SQL path

```sh
nuanalytics db query --sql ./report.sql --max-rows 500
```

The file holds one `SELECT` (or `WITH … SELECT`). It returns at most 1,000 rows unless
`--max-rows` says otherwise, up to 10,000, and stops after 30 seconds. The database refuses
any write. The rest of this section is for contributors.

**Why a Postgres function rather than a SQL endpoint.** PostgREST exposes none, and
`db exec-sql` reaches the Supabase *Management API*, which needs a project ref a
self-hosted deployment does not have. `query_readonly(q text, max_rows integer)` — defined
at the end of `docs/database/programs-schema.sql` and installed by `db bootstrap` — is
called over `/rest/v1/rpc/`, the same transport everything else uses, so one code path
serves cloud and self-hosted alike.

**The read-only guarantee is the engine's, not the CLI's** — and it is worth being exact
about which engine mechanism, because the obvious answer is wrong. Declaring the function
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
commands — it does not stop a volatile function called inside a `SELECT` from writing. The
same `query_readonly('SELECT nextval(…)')` run over `psql`, in an ordinary read-write
transaction, succeeds and advances the sequence. So the protection comes from the
transaction PostgREST opens on the strength of the volatility marker, and it applies only
to callers that go through PostgREST. Nothing here calls it any other way — `DbClient`
speaks nothing else — but a direct `psql` caller gets no such protection.

`SECURITY INVOKER` with a fixed `search_path` keeps the caller's own RLS in force and
blocks search-path hijack; it is *not* itself a write barrier, since this schema grants
authenticated members `FOR ALL` on several tables. The client-side check that refuses a
non-`SELECT` before the round trip exists for a clearer message, and is deliberately a
filter on obvious writes rather than a SQL parser.

**`--max-rows` matters more here than elsewhere.** The result comes back as a single
`jsonb` value, so `PGRST_DB_MAX_ROWS` does not cap it — without a bound a broad query
returns one very large payload rather than being truncated. Default 1,000, maximum 10,000,
applied inside the function; the response carries `truncated: true` when the cap is hit.
The function also sets `statement_timeout = '30s'`.

**`db exec-sql` stays the write/DDL path** and is what `db bootstrap` uses on cloud.

**`db query metrics` defaults to the newest run per variant.** Runs *append* — importing a
program again adds a row rather than replacing one — so a program accumulates runs across
analyzer versions. `--all` shows the history.

**`db query demographics` ratios are never about enrolment.** The baseline is always the
group's share of *all completions* in the same year, award level and majors (`--major-num`,
both when left out), across every CIP — summed from `completions` with the CIP 99
grand-total rows left out; this database holds no enrolment data. The output names it
`baseline_completions`, `baseline_total` and `baseline_pct` (without `baseline_total` in the
`cip` rows).
Women and men rows add `normalized_pct`, 50 times the ratio computed from the counts: 50
means the group's share of the field equals its share of all graduates. It is an index, not
a share, and not the same as reweighting the school to half women.

Every row has `uptake_pct`, the percentage of the group's graduates who took the field
(`completions` over `baseline_completions`), and each list of groups one
`uptake_ratio_men_women`, computed from the counts and null when no women took the field or
the school graduated no men. Rates of graduates need `--major-num 1`: with both majors a
double major counts twice.

Each list of groups ends with a `URM` row, which pools the underrepresented minority
groups: their graduates added up on both sides, then one ratio, since averaging the groups'
own ratios gives a group of nine the weight of a group of 784. `--urm-groups` picks the
groups and the answer lists them. The row is marked `pooled` because its graduates are in
their own rows too, and `small_n` when the field would have fewer than `--small-n-cutoff`
of them (10) at the school's rate. Graduates who are nonresident or of unknown race count
in every total.

`--group-by` picks what a row is — one aggregate (`total`), one institution (`school`), or
one CIP code at one school (`cip`) — and each is one SQL query
(`src/core/query/catalog/completions_*.sql`). A filter the chosen grouping cannot honour —
an institution filter with `cip`, which is one school, or `--limit` with `total` — is
**refused by name** rather than silently dropped, because silently dropping `--state`
would answer for the one school under a heading that said otherwise.

### `degree` subcommands
* `degree validate    <FILES>...`         — check a degree file's structure
* `degree audit       <FILES>...`         — validate, then list curriculum warnings
* `degree print-graph <FILES>...`         — print each course's prerequisites
* `degree analyze     <FILES>...`         — plans, metrics, an HTML report and metrics files;
  `--from-db <NAME>` analyzes a stored program instead, `-j` runs several files at once
* `degree trim        <FILES>... [-o <PATH>]` — one prerequisite path per course;
  `-o` is a file (one input) or a directory (`<stem>_trimmed.<ext>` per input)
* `degree convert     <FILES>... [-o <PATH>]` — YAML, unified JSON or scraped program JSON to
  unified JSON, or to YAML with `--format yaml`
* `degree schema      [-o <PATH>]`        — the unified degree JSON Schema
* `degree normalize   <FILES>... [-o <PATH>]` — a plain course list, for comparing versions

[docs/degree.md](../degree.md) documents each.

## Config

`nuanalytics config` reads and changes settings: the database endpoint and anon key,
output directories, logging, and the degree-analysis defaults. Settings resolve, first
match winning, from command-line flags, the project's `nuanalytics.toml`, the user's
`config.toml` (`dconfig.toml` for debug builds), and the compiled-in defaults. There are
no environment variables.

```bash
nuanalytics config                     # every setting
nuanalytics config get level           # one setting
nuanalytics config set level debug     # write it to the user file
nuanalytics config unset level         # back to the default
nuanalytics config reset               # everything back, after confirmation
```

[docs/config.md](../config.md) has every key, the override flags, and the surprises — among
them that `config set` writes the user file, never the project file.
