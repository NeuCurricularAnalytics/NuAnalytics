# NuAnalytics — notes for Claude

Rust CLI + MCP server for curricular analytics. Crate `nu-analytics`, library
`nu_analytics`, binary `nuanalytics` (`src/cli/main.rs`).

This file covers the things that are easy to get wrong. It is not a full tour of the
codebase — run `/init` if you want that.

## Build and test

Rust is pinned to 1.100 in `rust-toolchain.toml`, for local builds, the commit hooks and CI
alike. Raise it there and in `Cargo.toml`'s `rust-version` together. An emptiness assertion
in a unit test uses `crate::test_util::assert_empty`, which `clippy::assert_is_empty` wants.

Default features: `log-info`, `log-debug`, `file-logging`, `database`, `mcp`.

    cargo test --all-features
    cargo test --no-default-features --features database   # the CLI's feature set
    cargo build --features database

**Three feature sets are tested in CI, and the middle one is load-bearing.** The query
engines live in `src/core/query/` so the CLI can call them without `mcp`; if `core` ever
imports `crate::mcp` again, only `--no-default-features --features database` catches it.

**Degree fixtures are compiled in, so a missing one is a build error, not a test
failure.** `tests/rs/degree_fixtures.rs` `include_str!`s 21 real degree builds from
`tests/assets/degrees/`; renaming or deleting one takes out the whole `integration`
target rather than failing a test. That directory's `Readme.md` records where each came
from (a private corpus of converted degrees) and how to refresh one.

**Only `earliest_term` is baselined in the target-course cases, deliberately.** The other
population figures move when the enumeration seed does. Read the module doc in
`tests/rs/target_course_population.rs` before adding an assertion on them.

**Builds are memory-hungry on a loaded machine.** A release build alongside several
`rust-analyzer` instances can exhaust 32 GB. Prefer running long builds in their own
cgroup:

    systemd-run --user --scope -p MemoryMax=8G -p MemoryHigh=6G -- cargo build --features database

## Quality gate

`/check-rs` (`.claude/skills/check-rs/`) is the project's Rust quality pass — fmt, clippy,
then review agents. Run it between steps rather than at the end.

## The database is an optional, swappable backend

Everything except the database features works with no backend at all. Two deployments are
supported and must behave the same: Supabase cloud, and a self-hosted Supabase stack.

**The client speaks PostgREST over HTTP, never the SQL wire protocol.** `DbClient`
(`src/core/database/client.rs`) issues `GET`/`POST` against `/rest/v1/...`
(`REST_API_PREFIX`, `:46`); auth goes to `/auth/v1/...` via `supabase-client-auth`. There is
no connection string and no SQL. Anything that assumes a Postgres connection is wrong.

    src/core/database/client.rs   REST calls, batching (WRITE_BATCH_SIZE = 500), 60s timeout
    src/core/database/auth.rs     session file, load_and_refresh, 60s expiry buffer
    src/cli/commands/db/          one module per group of db commands; session.rs has the OAuth PKCE flow
    src/core/config.rs            precedence, merging, save
    src/mcp/server.rs             builds DbClient ONCE at startup

## Do not put credentials in the default assets

`src/assets/DefaultCLIConfigRelease.toml` and `DefaultCLIConfigDebug.toml` are compiled in
with `include_str!` and **this repo is public**. They ship `endpoint = ""` and
`anon_key = ""` and must stay that way. Each file carries a SECURITY comment explaining it.

This is not cosmetic. A blank endpoint or anon key in the user file is filled in from these
defaults and the file is then **saved** (`Config::read_user_file`), so any value here silently
re-points a self-hosted user at that backend and persists it.
`config unset database.endpoint` does the same. Blank means "configure it explicitly",
which is the intended behaviour: the tool reports

    Database not configured. Set `endpoint` and `anon_key` in [database] config.

## Config precedence surprises

Local `nuanalytics.toml` > home `config.toml` > compiled defaults — but `config set`
writes to **home**. A user with a project-local file can run `config set`, see it succeed,
and still hit the old backend. `config.toml` is written at the default umask unless it holds
the management key; the auth file is always 0600. Both go through `write_private`.

**The tiers are merged as `toml::Table`s, before anything is deserialised**
(`Config::merge_tables`). This is load-bearing, not a style choice: once serde has run, a
key the file never mentioned is indistinguishable from one written with its default value,
and the previous struct-level merge had to guess from the value — wrongly, for three
different kinds of value. A local file that mentioned only `endpoint` silently reset
`auth_file` to its non-empty default, so `db whoami` reported a signed-in user as signed
out; `max_plans = 1000` written explicitly was discarded for equalling the default; and
`verbose = false` could not turn off a `true` from a lower tier. Add a field and it is
handled automatically — there is no per-field merge list any more.

**`config set` and `config unset` write the user file read on its own**
(`Config::load_user_file` + `save_to`), never the merged `Config` — saving the merged view
copied a project's `nuanalytics.toml` and any override flags into the user's defaults
(fixed in 0.6.0). Anything that persists configuration must do the same.

**An explicitly blank string is treated as absent and never overrides.** Blank means "not
configured" everywhere in this tool, so a blank in one tier erasing a working value from
another could only be a footgun. Writing a value is how you override a lower tier;
blanking a key is how you say nothing. `Config::table_sets_endpoint` follows the same
rule, so `db status` does not name a file that blanked the endpoint as the file that set
it.

## Current work

`docs/database-audit-todo.md` is the database work list, and records the settled decisions
that are easy to re-litigate — notably that **writes stay open to any authenticated
member**. `docs/clean-up-analysis-todo.md` is the same for the analysis code.

**This repository is public, and so is the crate.** No hostname, path, row count or date of
a particular deployment, no partner school's status, and nothing from a private repository
belongs in it, tests and commit messages included; use `example.org` names. `Cargo.toml`'s
`exclude` keeps the maintainer notes out of the crate, not off GitHub.

**`schema.sql` and `programs-schema.sql` are safe to run again, and grant what they create.**
Supabase stopped granting new tables to `authenticated` on installations made since
2026-12-21, so a new table needs its `GRANT` (and its `_id_seq`) as well as its policies, and
a new function needs `REVOKE … FROM PUBLIC, anon`: older installations grant every function to
`anon` by name, which a revoke from PUBLIC leaves in place, and the anon key is public. Both
are tested in `bootstrap.rs`.

**A session is sent only to the backend that issued it** (`AuthState::endpoint`, checked in
`load_session_for`). The endpoint can come from a project's `nuanalytics.toml`, so from
whoever wrote the folder. For the same reason that file may name a log or session file only
inside its own folder (`Config::drop_outside_files`). Anything that reads the auth file in
order to send it goes through `load_session_for`.

**Standing up a new backend is four commands**, none of which need a checkout or an OAuth
app: `config set database.endpoint`, `config set database.anon_key`,
`db bootstrap --print | psql "$DATABASE_URL"`, `db login --email <addr>`, then
`db doctor` to confirm.

**`db bootstrap` owns the file order, not the connection.** `--print` emits the five
schema/seed files in dependency order and makes no network calls and reads no config —
that is the state someone is in before setup. Plain `db bootstrap` applies them via the
Management API on Supabase cloud only, and refuses on a self-hosted endpoint rather than
inventing a project ref. The files are `include_str!`'d from `docs/database/`, so there is
one copy and no drift; `bootstrap::SCHEMA_FILES` is guarded by a test that diffs it
against `docs/database/*.sql`, so a new file added there must be wired in or moved to
`historical/`.

**There are two ways to sign in and OAuth is only one of them.** `db login --email <addr>`
uses GoTrue's `grant_type=password`, which needs no external identity provider, so it is
the way into a stack whose operator has not registered an OAuth app. Both grants return
the same body and share one `TokenResponse`/`into_auth_state` in `auth.rs`, which is where
`expires_at` is recomputed from `expires_in` (self-hosted GoTrue does not always send the
absolute field). Sign-in failures are a typed `SignInError` split like `RefreshError` —
`Transport` means never reached, `Rejected` means answered and refused — and rejections
quote GoTrue's own text via `gotrue_error_text`, which tries `error_description`, `msg`,
`message`, `error_code`, `error` in that order because GoTrue has shipped all of those
shapes. Do not add a cause of our own to a rejection. The password is prompted via
`rpassword` and must never become an argument.

**`nuanalytics db doctor` is the first thing to run against an unfamiliar deployment.** It
walks configuration → reachability → anon-key read → anon SQL → sign-ups → session →
authenticated read → schema
(all 22 tables) → seed data → row limit → query functions, each check gating the next so the report names one
cause rather than repeating it. Logic is in `src/core/database/doctor.rs`; the CLI only
formats. A check added to `diagnose` must also be added to the three `*_DEPENDENTS` arrays,
or it silently disappears from the report when an earlier check fails —
`every_early_exit_lists_the_same_checks_as_a_full_run` compares each early exit's check
names with a full run's to catch exactly that.

**`db validate` cannot see a parsing defect** — it parses the survey file with the
importer's own code, so both sides share any mistake. The 2022 completions header pads
`CNRALW` with spaces; untrimmed, the importer never found the column and every 2022 row
stored NULL, and validation passed. Headers are trimmed now (`read_headers`). To check
an import independently, compare per-column sums computed from the CSV yourself.

**The row-limit check is the one that catches wrong answers rather than errors.** A
`PGRST_DB_MAX_ROWS` below 5,000 truncates a large `PostgREST` select — today the stored
report's course metrics — with an HTTP 200 and no indication. The SQL-backed queries
(`core::query::catalog`, the demographics among them) return one `jsonb` value and are not
subject to it. It is detected by disagreement between `count_rows` (`count=exact`, which
the cap does not apply to) and `DbClient::rows_returned` (a real select), so the reported
cap is observed, not guessed. Probing `completions` covers the full 5,000; the `cip_codes`
fallback only proves a cap is above 2,173 and **says so** rather than implying coverage it
does not have.

**Failure messages are shared, not per-call-site.** `DatabaseError::next_steps(endpoint)`
(`src/core/database/error.rs`) owns the remediation text for every variant, and both
`db status` and the MCP server's `db_not_configured_response` render it. Add wording there
rather than at a call site, and keep to the rule the TODO sets: name the backend, name
what failed, name the next step, and assert no cause the code has not established.

**`program_key` does not contain the CIP (0.7.0).** It is
`prog:<unitid or ref>|<catalog_year>|<degree_type>|<degree_id or name>[|v<date>]`, built
only in `base_program_key`; everything else treats it as opaque. Most stored CIPs are
guesses, and a corrected CIP must land on the same row. Every table that carries
`program_key` has a `program_key_has_no_cip` CHECK refusing the old shape, so a pre-0.7.0
client's import fails instead of forking the program — keep any new table that carries the
key in that set. Import overrides (`--cip`, `--catalog`, `--degree-id`, `--institution`,
`--unitid`, `--institution-ref`) are written into the stored document by
`apply_identity_overrides`, so a pulled degree re-imports under its own key; a unit id
found by name resolution is deliberately not. The migration for a database from before
0.7.0 is `docs/database/historical/program-key-drop-cip.sql` (its header has the procedure);
what is left of the work is in `docs/database-audit-todo.md`.

**Confirmed CIPs live in `program_cips` (0.7.0), keyed on the program, not the key** —
`(institution_ref, degree_id, from_year)`, NULL `from_year` = all years, history resolved
by `cips::resolve`. `db import` applies the row in force (`build_import_plan`), and
`db cip set` corrects stored programs through `cips::reapply`; both go through
`cips::apply_confirmed` and hash with `serialize_degree_json`, which is what makes a
corrected program re-import as unchanged — `a_stored_correction_and_a_reimport_hash_the_same`
pins it, so never let the two paths build the document differently. IPEDS survey year Y
is academic year Y-1 (`ipeds_academic_year`).

## The MCP server

**Layering:** a handler in `src/mcp/server.rs` parses arguments and calls one engine. The
database engines are in `src/core/query/`, shared with the CLI; SQL is `include_str!`'d
from `src/core/query/catalog/*.sql` and bound through `$1` (`query_readonly_params`),
never spliced. MCP code never builds SQL or calls `DbClient`.

Things that are easy to get wrong:

- **`#[tool_handler(router = self.tool_router)]` is load-bearing.** The macro's default is
  `Self::tool_router()`, a fresh full router, so `tools/list` would advertise
  `import_degree` on a server that removed it. `--allow-writes` is the only way to serve it.
- **Unknown arguments are refused** in the `call_tool` override, against each tool's input
  schema. Serde ignores unknown fields, and `deny_unknown_fields` does not work with the
  flattened `DegreeSourceArgs`.
- **Failures are `{"error": …, "code": …}` payloads** that `src/mcp/envelope.rs` turns into
  `isError` envelopes. Codes come from `core::json::error_code`; the envelope never guesses
  one from a payload's shape. A validation finding is not a failure.
- **Every file-writing tool goes through `shared::write_output`**: it refuses to replace a
  file without `overwrite=true`.
- **The skills `nuanalytics init` ships are tested against the server** (`capability_tests`
  in `server.rs`, tests in `src/core/init_assets.rs`): every tool and argument they name
  must exist, `allowed-tools` may list only read-only tools, a denylist of retired names
  must not appear, and `example.yaml` must validate. `CAPABILITIES` must equal the router.

**Values from a degree are untrusted text.** Any signed-in member can store one. In HTML they go
through `report::markup` (`escape_html`, `script_json`); in a planner or plan CSV through
`planner::csv_format`; prerequisites deeper than `MAX_NESTING_DEPTH` are refused on read.

**A prerequisite is read once, by `prerequisite_parser`.** An item of a list that is itself an
expression ("A and [B | C]") keeps its parentheses, and `[A, B]` where a course may stand is
both (#59, #60). An exported plan takes its prerequisites from the plan's graph, which the
metrics use (#61). Programs imported before 0.9.0 can hold the old reading.

**One matcher reads course patterns** (`src/core/degree/course_pattern.rs`), for the resolver,
validation and trim. They still differ on a bare number, on purpose: `CS:3000` is the whole
thousand in analysis and one course in the other two (`ExactNumber`), because changing
analysis would move stored results. The document metrics also read the prefix and number a
course states (`StatedCourse`), which the other three do not, for the same reason: keys
such as `METCS422` for `CS 422` are missed by a `CS:` pattern in 16 corpus degrees.

**Both parsers end in `yaml_parser::ready_to_use`**, the one place for what a degree needs
once it is read. It refuses a course whose credits are negative or no number, and a degree
that states more than 20,000 credits in all (`MAX_STATED_CREDITS`, less where a placeholder is smaller). Every three credits
without a named course are a placeholder in every plan, and a few hundred bytes stating four
billion of them, or a course of minus three billion, filled all memory. It also refuses
prerequisites that ask for more than 500 courses in a row (`prerequisite_depth.rs`; real degrees
have 13 at most), because everything that follows prerequisites is recursive and 2,000 ended the
MCP server. Run a made-up degree under a memory limit.

**Every size that a document can choose has a limit, far above any real degree**: names in all paths
of a prerequisite (`MAX_DNF_NAMES`), courses in all listed combinations (`MAX_LISTED_COURSES`), text
that YAML aliases stand for, stated credits, courses in a row. Something new that multiplies two
sizes of a document needs one too, and a test with a document made for it. `core/untrusted.rs` has
what to do with text and paths of others: `is_steering` for what is printed or names a file,
`refuse_link` before a result is written.

**A search through prerequisites answers once for each course** (`Walk` in `course_graph.rs`). An
answer that a cycle was met for holds only on the way it was met on and is not kept, and the
structured chain, which depends on its siblings, has a budget instead. The budgets are far above
what any corpus degree takes: measure that again before lowering one. Interchangeable courses are
kept as groups (`Equivalences`), never as a set for each course.

**`"{[A, B], C}"` is expanded at parse time** (`src/core/degree/group_choice.rs`, called
from `ready_to_use`) into the `one_of` it means, so nothing
downstream knows the syntax. A degree using it therefore re-serializes — `convert`, `trim`,
import — as that `one_of`. The expansion scans first and touches nothing when the syntax is
absent; that was proven byte-for-byte over all 1,088 stored documents before it shipped.

**A stored program means its stored run.** Pulled from the database, a degree is read
from its stored run and never re-enumerated unless the caller passes `fresh=true`; files,
inline content and samples are always analyzed fresh. The four MCP tools that present an
analysis read an `AnalysisView` (`src/mcp/tools/view.rs`), which a fresh `DegreeAnalysis`
and a stored run both provide, so a tool cannot reach for a figure the database does not
keep — the view offers only `ReportStats`. `stored_analysis` in `server.rs` is the one
place the rule is applied: fresh-run settings on a stored program are refused by name,
and a missing run is `source_not_found`, never a silent fresh run.

**The degree analysis pipeline exists once**, in `src/core/degree/analysis.rs`:
`analyze(program, &AnalysisConfig, on_event) -> DegreeAnalysis`. `degree analyze`
(including `--target-course` and `--from-db`) and every MCP analysis tool call it; each
keeps only its defaults and its output layer (`tests/rs/one_pipeline.rs`). Do not give either
surface a pipeline step of its own; add an `AnalysisConfig` option instead. `planner` is a
different level of analysis and stays out.

**Gate an analyzer change on the whole corpus, not only the fixtures**: the fixtures missed the one
change of the pipeline merge that moved figures. Compare the reports with those of the version
before, and count the plans. `docs/clean-up-analysis-todo.md` has what is open and what is settled,
such as the fields of the format that the plans do not apply.

**Document metrics read the degree, not its plans** (`src/core/degree/document_metrics/`):
elective share and the figures that build on it. Every surface calls `DocumentMetrics::of` on
the program it already has, so a stored run needs nothing stored; the report JSON carries
them in `analysis.metrics` so that an import keeps them. They count a pool's options as
written (`pool.rs`), not as the resolver enumerates it: it caps, reorders, and does not read
a pattern in `exclude`. The issues' rules were checked on
the whole corpus against a separate program, so check a change to them the same way.

**Effective choice costs each way the fewest courses to add** (`effective.rs`, #26), and counts
the ways that cost the least: nothing is "set aside" by an owner's name. A course is of use only
with all that comes with it (a bundle, a path of a `one_of`), so `reach::each_offer` is the one
place that says what a course is offered with. A stored degree is untrusted, so every loop here
is charged (`Counter::spend`) or bounded by size, and a list cut short sets
`effective_choice_cut`. `tests/assets/effective-choice-cases.json` holds small degrees answered
by a separate program that lists every way. After changing a rule, get new answers from such a
program and not from this code.

**The charts of the HTML report add no number of their own.** `src/core/report/charts/` draws
(static SVG, and `Ledger`, a table with a bar in each row, for what can be long),
`choice_section/` has the charts made from `DocumentMetrics`, so a stored run has them, and
`plan_charts/` those about the plans. A chart's title states its result, so read the title in
every case after a change, and look at the page, wide, narrow and printed. A stored run does not
keep a plan's delay and blocking, and `RunOrigin` lets the page say so. The report reads
`elective_min_options` from the configuration on the command line and always takes 5 over MCP.

**The Graduates section says what its numbers are not** (`core/query/graduates.rs`,
`graduates_section/`): first majors only, at one award level, under the confirmed CIP or else the
one of the degree's own document. A blank or partial CIP is refused, since the query takes it for
every CIP. A title states no result where fewer than ten graduates are expected. Shares are worked
out from the counts, since a rounded share rounded again is off by a digit; the ratios of single
groups are the query's, which are made from rounded shares on purpose.

**Two chain lengths are reported, and they differ on purpose.** The audit's `deep_chains`
counts every course that a course needs before it, and the `long_chain` finding counts courses
in a row, with an alternative taken at its shortest (`src/core/degree/audit_score.rs`). A pool
that cannot be filled is judged in `document_metrics/extent.rs`, from the pool as written.

**An OR between AND groups is resolved per plan, by branch.** `(MATH124 & MATH126) | MATH127` is not
"any one of three": the parser records each such OR-group's branches (`CourseNode::or_branches`), the
plan DAG draws every course of the branch the plan completes (`plan_dag::select_or_group_branch` —
smallest, ties by in-plan references), and expansion adds a whole branch (fewest new courses). Only
groups with a multi-course alternative take that path. A rule change for single-course OR-groups
moves every degree.

**The longest path is found once, by `metrics::longest_chain`**, for the planner and for plans. Delay
is that of the longest path *through* a course, so following the highest delay skips courses: a step
needs the next chain length too. Two copies got this wrong, for one selected plan in four.
The drawn graph takes its lines from the plan's DAG, as the metrics do.

**A plan holds what the degree asks for, and six rules keep it so.** Each was broken once, and filler
hid it by topping the plan up to its total:

- A `gen_ed` requirement is reduced only by courses that carry its attribute, and an `all`
  never is (`process_gen_ed_requirements`). "No credits stated" is not "nothing needed".
- A `select` by `credits` takes a set that reaches them and would not without any one course
  (`credit_choices.rs`). Where every such set has one size, `fixed_count`, the older
  combinations path runs, which keeps those degrees' samples as they were.
- A `select` from `groups` covers the groups it asks for, and without a size they give it
  (`pool_groups.rs`, `FromClause::groups_asked`). It took every course of every group.
- A name is filler or a placeholder only when the catalog does not have it: `ELEC` is a
  subject and `CS70` a course. `is_placeholder_course` judges the name alone.
- Placeholder names are numbered per prefix across the plan (`next_placeholder`); options of
  one `one_of` share numbers, since a plan takes one of them.
- Filler is cut to fit: full placeholders and one for what is left (8 credits are 3, 3 and 2), so
  it never takes a plan past the total. Their size follows the school's usual course
  (`PlaceholderSize`), 3 where that carries 2 to 5 credits, and so do the credits of a term
  (`SchedulerConfig::of_degree`: 8 semesters or 12 quarters, for `planner` and analysis alike). Only a
  name says what a placeholder is worth, so change `names` and `placeholder_credits` together.

After changing plan generation, check over the corpus that every course an `all` requirement
names is in every plan, and that plan credits are near those the degree states.

**Never multiply a `one_of` out.** Its options stay factored (`ChoiceSpace`,
`src/core/degree/choice_space.rs`), and choice `i` is decoded when a plan needs it; a list of
the combinations took 23 GB on one ordinary degree. The index order is the multiplied-out
list's, which is what keeps stored runs reproducible — do not reorder it. Which plans a
sampled run visits is `src/core/degree/plan_order.rs`: the uniform sample as always, then
each `one_of` option topped up to a tenth of an equal share (`EQUAL_SHARE_DIVISOR`; 1 would
split every `one_of` evenly, and move every sampled degree that has one). The top-up touches
only a sample that starves an option.

**A course never stands in for its own prerequisite.** An equivalence group `{X, Y}` lets an
in-plan Y satisfy a prerequisite on X — unless Y is the course whose prerequisite it is.
Both expansion and `plan_dag::equivalent_in_plan` exclude the dependent; before that, a plan taking Y without X got a self-loop and was silently
dropped (Miami's BS lost 17% of its plans). A plan whose metrics fail is skipped and not
counted, so a defect that breaks plans shows up only as a lower `plans_analyzed` — compare
plan counts when gating.
