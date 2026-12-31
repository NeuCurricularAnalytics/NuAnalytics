# Changelog

All notable changes to NuAnalytics are recorded here. Format loosely
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); the
project uses semantic versioning.

## [0.9.0] — 2026-12-31

What a degree asks for and leaves open can be read from its requirements, without its plans, and
the HTML report shows it in charts. Completion demographics have three new measures, and a report
can show who graduates. The complexity, delay and credits of plans are those of 0.8.0, except for
what is under "Fixed — plans and metrics": of 1,088 real degrees, those with a requirement that has
`groups`, with a prerequisite written in one of two ways, or of a school that does not count in
credits of about 3 to a course.

### Changed — representation ratios with `major_num`
- `get_completion_demographics` now applies `major_num` to the baseline too. The baseline
  always counted first and second majors, so with `major_num=1` a ratio compared first majors
  with both. `representation_ratio`, `baseline_pct`, `baseline_completions`, `baseline_total`
  and the ratios in `cross_tab` change for calls that pass `major_num`. For most schools the
  ratios barely move. The counts move more where many students take a second major.
- An answer with results names the majors its baseline counts in `baseline_majors`: `first`,
  `second` or `both`, or null when no baseline was asked for.

### Added — metrics of a degree
- **Requirement metrics**, in `document_metrics` (`analyze_degree`, `compare_degrees`), in the
  report JSON under `analysis.metrics`, and in what `degree analyze` prints. They need no plans, so
  sampling does not change them and stored programs have them too.
  [Requirement metrics](docs/requirement-metrics.md) explains each:
  - **elective share** of the degree and of the major, with the credits by kind (fixed, either/or,
    pool, open) and the **credit composition**;
  - **free elective share**, the room for a minor, with the blocks that do not say whether they fill
    the total;
  - **nominal choice**, the number of ways to fill the major, and **effective choice**, how many of
    them need no extra course; for each option, whether it can be used and what it needs;
  - **prerequisite share**, how many courses have a prerequisite recorded.

  `elective_min_options` (an argument over MCP, `--elective-min-options`, or a setting) changes how
  many options make an elective, 5 by default.
- **Coefficient of variation** (`cv`) of complexity, delay and credits: how much a student's choices
  change each. Stored runs have it too.
- **Blocking share of complexity**, with `total_delay`, `total_blocking` and
  `highest_blocking_course`: how much of a degree's complexity comes from courses that hold up
  others. A run stored before 0.9 has none of them.
- **Audit score**: `audit_degree` and `degree audit` list signs of a mistake in the document as
  `findings`, each with a severity from 3 (likely wrong) to 1 (a note), and add them up. An audit no
  longer passes with a finding of severity 3. With several files, `degree audit` ends with those to
  look at first. A low prerequisite share is one of the findings; `prerequisite_share_warning` and
  `prerequisite_share_note` set its limits.

### Added — reports
- **Charts** in the [HTML report](docs/degree-report.md): how the degree divides, the elective share,
  credits by requirement, free electives, the choice in the major and how much of it is usable, which
  figure the choices change most, and delay against blocking. Each states its result and has its
  figures in a table. Reports of stored programs have those about the requirements.
- **Graduates**, with `--include-demographics` on `degree analyze` and `db report`, and
  `include_demographics` on `render_degree_report` and `render_stored_report`: who completes the
  program, compared with the whole school, from the IPEDS completions in the database. Off by
  default, and a report without it needs no database. The bundled samples state the codes it needs
  (`unitid` and `cip_code`), so it can be tried on them.

### Added — demographics and IPEDS
- Completion demographics have a **normalized percentage** of women and men (`normalized_pct`), a
  pooled **`URM`** row, and **uptake** (`uptake_pct`, `uptake_ratio_men_women`).
  [Reading the database](docs/database/reading.md#who-earns-the-degrees) explains them. The `URM` row
  is marked `pooled: true` and its graduates are in their own rows too, so code that adds up every
  row must skip it. `--urm-groups` and `--small-n-cutoff` change it.
- `group_by=cip` rows have `baseline_completions`, the count behind `baseline_pct`.
- `db query demographics --major-num <1|2>` counts first or second majors only, as
  `major_num` does over MCP.
- `scripts/ipeds_download.py` downloads the yearly IPEDS files, the newest year or the ones you name,
  and checks them before they are saved.

### Security
An audit of the whole version, with documents made to do harm. Any signed-in member of a shared
database can store one. No figure of a real degree changes.
- **Documents that filled the memory or took minutes are bounded or refused**: a prerequisite with
  thousands of courses beside alternatives, pools such as "2,499 of 2,500", YAML aliases (`*name`)
  that stand for more than 50 MB of text, more than 20,000 credits, a course of negative credits, and
  prerequisites that ask for more than 500 courses in a row. Several could end the MCP server.
- Plan CSVs, `index.csv` and the other files beside a report are not written through a link. A
  folder that someone else made could have one there.
- A name that a spreadsheet would run as a formula (`=…`, `+…`, `-…`, `@…`) is marked as text in the
  CSV files, and `planner` reads it as it was.
- Text of a degree or from the database can no longer write control characters to the terminal, and
  marks that turn the direction of text are replaced too, in file names as well.

### Fixed — plans and metrics
- **A requirement with groups takes what the groups ask for.** "One course from each of two areas"
  (`groups_required: 2`, `per_group: 1`), with no `count`, put every course of every group in every
  plan: 90 units in the plans of a degree of 48, with nearly three times the complexity. Where there
  was a `count`, a plan could take all of it from one group. A course that is in two groups counts for
  the one that needs it, and a list to take credits from covers its groups too, unless the credits are
  too few for that. 30 of the 1,088 corpus degrees change, half of them by much. Analyze and import
  again any degree that has `groups`.
- **Every metric has a true median, and its mean.** Of credits, chain length, and the delay, blocking
  and centrality of a course, the mean was stored as the `median`, and a standard deviation from it as
  the quartiles. With more than 1,000 plans the other medians could come from 1,000 of them. The report
  JSON, the database and MCP now have both of all, and a report of an older run says "Mean" where it
  has no median. `calc_strategy` and `--calc-strategy` were only recorded, and now choose
  [which one is shown](docs/degree.md#median-and-mean).
- **Filler courses are about the size of the school's courses.** They were 3 credits everywhere, so a
  degree of 4,200 units, 100 to a course, had 837 filler courses in a plan and 137 terms, and now has
  28 and 8. Terms are filled by the same measure. 47 of the 1,088 corpus degrees change: those whose
  usual course carries less than 2 credits or more than 5. The last filler course still takes what is
  left, now also half a credit, so filler never takes a plan past its total.
- **A degree of quarters is planned over 12 terms**, as `planner` does. It was planned over 8, as
  semesters are, so a degree of 180 quarter credits had plans of 9 terms with 20 credits in each. The
  terms and schedules of 56 corpus degrees with `system_type: quarter` change, and with them which plan
  of some is the shortest or longest. The metrics over all plans do not.
- **The longest path names every course on it.** The course after next can have the same delay as the
  next, and the path skipped to it: a plan of delay 10 listed 8 courses. This was in the HTML report,
  the plan CSVs, `critical_path` over MCP and what `planner` prints, for one selected plan in four. In
  `planner` the path could also differ from run to run. No metric changes.
- `--include` and `include_courses` no longer hang on a degree with many ways back to its first
  courses. The search took twice as long for every level. It no longer avoids a course for the sake
  of a corequisite that one of several alternatives has.
- A course that the document does not define counts 3 credits in a list to take credits from, as it does
  in the plan. It was 4 there.
- A `category` in capitals, `Major`, counts for the plans too. It was read as no category there, and
  as `major` by the requirement metrics.
- Interchangeable courses (`{MATH156, MATH160}`) written inside a group stand in for each other as
  prerequisites, as anywhere else in the requirements.
- `corequisites: CS102`, a text and not a list, is that course. It was dropped without a word.
- `degree trim` keeps courses that carry credits where a list states credits, and the prerequisites
  of a course whose key has a space in it.
- **A bundle in a prerequisite is all of its courses.** `[CHEM111, CHEM111L]` was taken for a
  minimum grade and removed, so the course had no prerequisite and `validate` said nothing.
- **A prerequisite item that is an expression keeps its meaning.** `{"and": ["A", "B | C"]}` was read
  as "A and B, or C", so a plan could take a course with only C. 0.6.0 had fixed the same for
  `{"or": ["B", "C"]}` as an item.
- **An exported plan CSV names the prerequisites its metrics used.** Where a course has
  alternatives the file named the first one in the plan, and the metrics took the one more of
  the plan refers to, so `planner` read another complexity from it. No metric changes. A plan with
  corequisites still differs: `planner` counts them and `degree analyze` does not.
- A pool with course keys in small letters beside a bundle had no fixed order: the same file could
  give other plans each time, or stop with an error.
- `degree audit` and `degree analyze` no longer hang on a degree where every course needs one of
  two before it, term after term. Where a course's branches are too many to list, the audit shows its
  shortest chain, and where a degree's are, it says how many courses it did not check
  (`deep_chains_not_checked`).
- Centrality is counted in one pass over the courses, with the same values, and a list of
  interchangeable courses is kept once: 4,000 names took 1.3 GB.

### Fixed — reports and messages
- **The report and graphs of a stored program no longer show complexity 0 for every course.** A stored
  run keeps no metrics of single courses in a plan. The graph leaves them out now, and a plan CSV
  written over MCP leaves the cells empty.
- **The curriculum graph draws the prerequisites the metrics used**, those of the plan CSV beside it.
  Where a course has alternatives it drew the first one written, so a step of the longest path could
  have no line.
- Printed and as a PDF, the graph fits the page. The last terms were cut off. A degree report takes
  more pages, since the browser used to shrink all of it for the wide graph.
- Graph columns say "Term", also for schools with quarters; term cards show the credits of
  placeholders; "Total Credits" keeps its half credits; and the rows of the planner's table have a
  colored edge where they were filled red, orange or green.
- Placeholders in a plan CSV are named after no school's requirements: `AC01` is "AC Elective". It was
  "Gen Ed Citizenship" in the plans of every school.
- The total complexity in a quarter plan's CSV is the sum of its rows, as in the planner's.
- `planner` reads a curriculum with the word "Courses" in its name.
- `_summary.jsonl` stays valid when a name has a control character, and a Markdown report no longer
  fills in a name written as `{{…}}`.
- The programs that `get_completion_demographics` lists as inside the same numbers
  (`shared_cip`) no longer include certificates beside a bachelor's degree: they are counted at
  another award level. A program is a minor when its degree type is one, whatever its name says.
- The IPEDS award level is known for more degree types, such as `BCS`, `ScB`, `BSBA`, `BTech` and
  `PhD`. Demographics for a program with one of them needed `award_level` before.
- **`index.csv` stays whole when several processes write it.** Two rows could join into one
  broken line, and a second batch started in the same folder could damage a row of the first.
- Tables (`--format table`) name the parts of an answer they leave out, such as `cross_tab`.
- `get_course_detail` lists the courses that depend on a course in the same order every time.
- A quotation mark in a course id no longer keeps the curriculum graphs from being drawn.
- `degree convert` and `degree trim` (and `convert_degree`, `trim_degree`) say how many minimum grades
  (`CS165[C]`) their copy leaves out. They went without a word.
- A course named with `--include` or `include_courses` that the document does not define is named in
  a warning. It was taken as a placeholder of 3 credits, a misspelled one too.
- `validate` no longer calls a course optional that an `all` requirement has in a bundle.
- `config set` refuses a log level that does not exist, and a number too large for the configuration
  file. It wrote one, and the file could not be read again.
- Output cut off by another command, as with `| head`, ends quietly and not with a panic.

### Fixed — database
- Dated versions of one program count as one for `degree analyze --from-db` and `db report --degree`,
  which take the newest, as the MCP tools do, for a `degree_id` and for a part of a name. They refused
  the `degree_id` as ambiguous.
- `db report` finds programs of schools outside the US: `--school` takes a reference such as
  `ca:university-of-toronto`, and an exact `program_key` in `--degree` needs no school.
- The plans of a stored run have one order everywhere, so "sample 2" of a report is the second one
  that `get_stored_analysis` lists.
- A search for programs or schools that stops at its limit says `truncated: true`: 20 of a school's 35
  programs came with a `count` of 20. A list of schools `--with-programs` gives the total instead.
- `db import --dry-run` and `import_degree` count the rows that would be written. They counted all rows
  of a program that was skipped.
- `db prune` and `db validate` refuse to go on when the backend cut an answer short.
- A failed call says what to do next, as `db status` does (`next_steps` in JSON).

### Fixed — degree files and settings
- `convert_degree` marks free electives that fill the total, as `degree convert` does, and names them in
  `fills_to_total_set_on`. The same file gave another document, and other plans, over MCP.
- `degree trim`, `convert` and `normalize` refuse to replace their input however its path is written.
  `-o ./a.yaml` replaced `a.yaml`, and so did a way through a folder that is not there yet. They do
  not write through a link either.
- `validate` no longer warns that the credits cannot add up when free electives fill the total.
- `degree audit` and `audit_degree` have one rule for what passes, with the same default: a chain of 4
  courses is deep. Over MCP it was 3. They also find the courses of a major whose
  keys hold a school's code, such as `CSCIA125`. In 18 corpus degrees the audit looked at none.
- `degree normalize` writes the courses in one order. It changed from run to run.
- A setting that the user file leaves out has the default that
  [the documentation](docs/config.md) gives: a file with only an endpoint turned the database off.
  0.8 could also save `enabled = false` into such a file, which stays after the upgrade: if a command
  says that the database is disabled, `config set database.enabled true` turns it on. The key is new.
- `config` takes `-` for `_` in every key, and in the name of a section.

### Removed from the library
Public items of the crate that nothing in the program used: the statistics strategies and shared
aggregator, `ReportFormat`, `CurriculumGraphRenderer`, `PlanExportConfig`, `MetricsExporter`,
`PlanValidator` (now `check_plan`), `GenEdSummary`, the cross-listing helpers of `Course` and
`DegreeProgram`, several accessors of `School`, `Plan` and `CourseGraph`, the logger's switches with the
feature `verbose`, `CipCode`, `StoredDegree`, `GetInstitutionRequest`, `CsvExporter`,
`Config::merge_defaults`, `DbClient::auth_path` and `persist_session`, `is_relevant_cip`, the types of
the box plots, `AggregatorConfig`, `CourseAggregator` and the quantile reservoirs, and
`ValidationWarning::IsolatedCourse`. `build_import_plan` and `DatabaseError::to_json` take one more
argument, and `DatabaseError` has the variant `Truncated`.

### Documentation
- `docs/degree.md` is split: [requirement metrics](docs/requirement-metrics.md) and
  [the degree report](docs/degree-report.md) have pages of their own.
  [Reading the database](docs/database/reading.md) is the guide to `db query` and `db report`, which
  was in the design notes.
- The degree format says which fields the plans do not apply yet, such as `distinct_subjects`. It said
  that `include` replaces `pattern`; a pool has what matches either.

## [0.8.0] — 2026-12-30

**Before upgrading, if you run a database:**

1. **Re-apply `docs/database/programs-schema.sql`** (safe to run again). Until you do, anyone
   who has your endpoint and anon key can run `SELECT`s without signing in; see Security.
2. **Sign in once more** with `nuanalytics db login`. A saved session now names the backend
   it is for, and one saved by an earlier version does not.
3. Run `nuanalytics db doctor`, which now checks both of these and whether strangers can
   create accounts.
4. **Analyze and import your degrees again** when you want their figures to match this
   version (next section). Stored runs keep theirs until then.

### Analysis results change
Six defects made plans differ from what a degree asks for. Fixing them changes the figures of
about four in ten degrees in our test collection, one in eight by 5% or more.

- **Required gen-ed courses were missing from every plan.** A `gen_ed` requirement that
  states neither `credits` nor `count`, such as an `all` list of courses, was skipped, and
  elective filler took its place. A `count` of four or more 4-credit courses stopped early.
- **A `select` by `credits` could take far too many.** The number of courses came from the
  smallest ones, then any courses of that number were taken: 8 credits from three 1-credit
  and five 4-credit courses gave up to 20. It now takes no more than it needs, and counts
  half credits as halves.
- **Real courses with the subject `ELEC` were removed from plans** as if they were elective
  filler.
- **Two requirements could share placeholder names**, and the credits of one were lost:
  `free_electives` and `foreign_experience` both made `FE01`.
- **A course with only a `credit_range` counted as 0 credits.** It counts the least of its
  range.
- **One course with the right attribute cancelled a gen-ed requirement of any size.** It now
  counts for the credits it carries, and the plan takes the rest.

### Security
- **The SQL functions could be called without signing in.** `query_readonly` and
  `query_readonly_params` were revoked from `PUBLIC`, but Supabase installations also grant
  every new function to the `anon` role by name, and that grant stayed. The anon key is
  public by design. Row-level security still hid every table, but not the database's
  settings, and self-hosted stacks created before Supabase docker 0.8.2 keep the JWT signing
  secret there. On such a stack, follow "Databases set up before 0.8.0" in
  `docs/database/setup.md`, which includes changing the secret.
- **A project's `nuanalytics.toml` could receive your session.** It may set the endpoint, and
  the saved session went to whatever endpoint was configured. A session is now sent only to
  the backend that issued it.
- **HTML reports could run script from a degree.** Course titles, ids and names went into
  the page unescaped, so a program stored by one member could run script in another's
  browser. Everything taken from a degree is now escaped.
- **MCP tools could read and replace files that are not degrees.** A `path` is now read only
  when it is a `.yaml`, `.yml` or `.json` file of at most 16 MB, and a parse error no longer
  repeats the file. A tool writes only its own file types, and without `overwrite=true` never
  over an existing file or through a link. `convert_degree`, `trim_degree` and
  `render_plan_graph` are marked destructive, so a client may ask before running them.
- PDF reports no longer turn off Chrome's sandbox (so they cannot be made as root), and the
  page is printed from a private temporary file.
- A prerequisite nested more than 64 parentheses deep is refused when a degree is read. It
  could overflow the stack and stop the MCP server.
- **A project's `nuanalytics.toml` could write to any of your files.** Its log file could be
  aimed at a shell startup file. `logging.file` and `database.auth_file` in a project file
  must now stay inside the project; anything else is ignored with a warning.
- The setup guide did not say to turn sign-ups off, and every signed-in account can change
  the data. It does now, and `db doctor` warns when they are open.
- `database.management_key` is masked wherever the configuration is shown, and the file that
  holds it is readable only by its owner. The session file is owner-only from the moment it
  is created, and is replaced in one step.
- Redirects are followed only within the backend, and signing in over plain `http` to
  another machine prints a warning.
- Dependencies updated: 34 of the 35 advisories `cargo audit` listed are gone. The one left
  is in an HTTP client this tool does not use.

### Fixed
- **`degree analyze` no longer runs out of memory on a `one_of` whose options hold several
  large pools.** Each option was multiplied out into a list of every combination before
  `max_plans` applied: 13.9 million for Indiana University Bloomington's BS in Computer
  Science, which took over 23 GB. The pools are now stored once and a combination is worked
  out when its plan is analyzed. That degree peaks under 20 MB at 10,000 plans.
- Samples were reported as the full population (the MCP's `is_full_population`,
  `was_truncated` and `population_size`) in two cases: when dropped duplicates left a run a
  few plans below `max_plans`, and when a `select` pool had more than 2,000 combinations, of
  which only 2,000 are listed. Whether a run is complete, fresh or stored, now depends on
  the size of the degree's plan space and not on the number of plans processed.
- **`--include` no longer locks a `one_of` to an option that lists no courses.** With any
  included course, a choice such as "Technology Focus or Minor" was locked to the minor,
  whose courses are not listed, and the other option was left out of every plan. Colorado
  State's plan space shrank by a factor of 42,001 on `--include MATH156`, a course that
  choice does not offer. Only a choice made of included courses is locked in now.
- `--include` counts toward an `exclude_used` requirement instead of adding a course on top
  of it. Results of `--include` runs can change.
- A plan space with more combinations than a 64-bit integer holds is sampled across every
  requirement. Its first requirements used to stay near their first choices.
- Overlapping circular prerequisites no longer leave a degree with 0 plans.
- **`db import` could pair a new analysis with an old document.** A changed full report
  imported without `--replace` stored its run beside the program it did not match. It now
  stores nothing. A trimmed (or other non-full) run attaches to an existing program without
  `--replace`, which it never needed.
- Replacing a program removes the course and requirement rows its new document no longer
  has. SQL queries still saw them.
- `db ipeds-import --dir` could take another year's file and store it under `--year`. It now
  takes only that year's, and prefers a loose revised (`_RV`) file.
- A project's `nuanalytics.toml` that could not be used was dropped without a word, and one
  using the old key name `token` always was. The old name works, and any problem with a
  configuration file is printed on every command.
- Every database request renews a rejected session once. Three kinds did not, and reported
  that they had. Token refresh has a time limit.
- `db doctor` recognises a missing table on PostgREST 13 and later, and `db validate`
  refuses to compare rows the backend cut short.
- The planner reads and writes course names containing commas. Such rows lost their credits
  and course number. Plan CSVs quote curriculum and institution names that contain one.
- `degree validate` no longer reports circular prerequisites that are not there, accepts
  `*:300+`, and lists findings in a fixed order.
- `degree trim` honours `credit_range`, bundles and strict corequisites, and gives the same
  file every time, with YAML in key order.
- Course names and gen-ed codes with accented letters no longer crash reports or analysis,
  and box plots of a single value draw their axis.
- MCP: `get_course_detail` reported success for a course a stored program does not have;
  `analyze_degree` suggested a larger `max_plans` when the time limit had stopped the run;
  `compare_degrees` ignored a `variant` it could not use; and more failures carry a specific
  error code.
- Doctoral award levels were described as 9. They are 17, 18 and 19.

### Changed
- **A sampled degree represents every option of a `one_of`.** An option with few
  combinations beside one with millions could be missing from the sample, and the shortest
  path with it: Colorado State's simplest plan (complexity 146) was missing from its sample of
  10,000. Each option now gets at least a tenth of an equal share, or all it has.
- **`degree validate` reports a pattern that no plan can draw from** as an error, where the
  subject in the pattern is not how the course codes begin (`COMP SCI:2000+` for
  `COMPSCI5100`). Such a pool was already empty in analysis. `--allow-unmatched-patterns`
  makes it a warning.
- A `prerequisites` list (`[CS101]`) is an error. It was ignored.
- `db ipeds-import` requires `--year`. It defaulted to 2023.
- Commands that reported a failure and exited 0 now exit 1: `planner`, `db import` with
  several files, `db exec-sql`, `config get` with an unknown key, `degree normalize`, and
  `degree analyze` when the report JSON cannot be written.
- `import_failures.log` also lists files that were blocked, with the reason, and
  `failures.log` is written with `--no-metrics`.
- `schema.sql` can be run again, and both schema files grant table access to signed-in users.
  Supabase installations made since 2026-12-21 no longer do that by default, so 0.7.1's
  schema did not work on them.
- HTML report file names replace spaces and path characters with `_`.
- `ResolvedRequirement::choices` is a `ChoiceSpace` instead of a `Vec<Vec<String>>`
  (library API).
- Maintainer notes are no longer part of the published crate.
- Builds with Rust 1.100, pinned in `rust-toolchain.toml` for local builds and CI alike, so
  a new stable release cannot fail the lint gate on unchanged code.

## [0.7.1] — 2026-10-27

**Fixed:** `db cip set` and `db cip import` no longer warn that a minor has no award
level. The warning said demographics would need one, but a minor has no IPEDS line and
`db query demographics --degree` refuses it whatever its award level. The minor check is
now one function, `program_kinds::is_minor`, shared by the registry and the
demographics query.

## [0.7.0] — 2026-10-26

**Breaking for stored data: the CIP is no longer part of `program_key`.** Most stored CIPs
are guesses, and a program whose CIP is corrected must keep its identity; with the CIP in
the key, a correction imported as a second program and left the first, with its runs,
behind.

A database created before 0.7.0 must be re-keyed once, with every importer stopped:
`docs/database/historical/program-key-drop-cip.sql` (psql, one transaction). It re-keys
the six tables that carry `program_key`, writes an `old_key,new_key` mapping for anything
outside the database that stored keys, and adds a `program_key_has_no_cip` constraint to
each of the six tables. Stop every client that imports while it runs: a 0.7.0 importer
against an un-migrated database, or a 0.6.x one against a migrated database, inserts a
second copy of any program it re-imports. The constraints turn the second case into a
refused import. Re-applying `programs-schema.sql` adds them too, but only once the keys
are migrated; before that it raises a NOTICE, which `db bootstrap` does not display.
0.6.x clients can still read a migrated database. A key saved before the migration no
longer resolves; look the program up by `degree_id` instead.

It also adds `program_cips`, the registry of CIPs the schools confirm — the reason the
CIP had to leave the key. Apply `docs/database/programs-schema.sql` (idempotent; needs
Postgres 15+ for `UNIQUE NULLS NOT DISTINCT`) before using `db cip`. On a schema without
the table, imports go ahead with the document's CIP and say the registry was not checked,
and `db doctor`'s schema check names `program_cips` as missing.

### Added
- **Confirmed CIP codes**: the `program_cips` table and `db cip set | import | list |
  relink | remove`. A CIP a school confirms is recorded against the program — school and
  `degree_id`, across catalog years and dated versions — with a history for recodes
  (`--from YYYY-YYYY`; without it, all years). Setting one corrects the stored programs
  in place (`cip_code`, document, hash; never the key or a run), and `db import` uses it
  in place of the document's guess — an explicit `--cip` still wins, with a warning. A
  program not built yet can be registered (`--name`, `--degree-type`) and links when its
  build is imported under that `degree_id`.
- `db query demographics --school <UNITID> --degree <DEGREE_ID>` (MCP
  `get_completion_demographics.degree_id`): one program's IPEDS demographics, each year
  under the CIP it was filed under that year, marked `confirmed` or `guessed`, with where
  the CIP changed and which other programs IPEDS counts in the same numbers.
- Degree search reports each program's `degree_id`; search and a lookup that resolves to
  one program report `cip_confirmed`.

### Changed
- `program_key` for an institution is now
  `prog:<unitid or ref>|<catalog_year>|<degree_type>|<degree_id or name>[|v<date>]`. The
  `prog:<degree_id>|<catalog_year>` and `fp:` forms are unchanged (they never held a CIP).

### Fixed
- `db import --cip` (and MCP `import_degree.cip`) now reaches the stored document, so a
  degree pulled back out (`degree analyze --from-db`, `get_degree`) has the CIP its row
  was imported with. The same holds for `--catalog`, `--degree-id`, `--institution`,
  `--unitid` and `--institution-ref`; setting one of the last two clears the other in the
  document. A program imported with one of these flags, where the flag's value differs
  from the file's, is seen as changed the first time it is re-imported with that flag:
  `needs_confirmation` as usual for a changed program, `updated` with `--replace` (or
  `--force` when verified).

## [0.6.1] — 2026-10-09

Backward compatible with 0.6.0 clients: new columns are additive and 0.6.0 ignores them. Apply
`docs/database/programs-schema.sql` (idempotent) before using the new flags.

### Added
- `db import --version-date YYYY-MM-DD` (and MCP `import_degree.version_date`): appends
  `|v<date>` to the `program_key`, so a re-built program gets a new dated entry instead of
  overwriting. `programs.version_date` column and `programs_latest` view.
- Non-US institutions: `institutions_intl` table and `db import --institution-ref <cc:slug>`
  (e.g. `ca:university-of-toronto`); such programs have `unitid` NULL and `programs.country`.

### Changed
- Resolving a `degree_id` that matches several dated versions of one program (keys equal
  apart from their `|v<date>` suffix) now returns the newest version instead of an
  ambiguity error. Matches that differ in any other part of the key are still ambiguous.
  A 0.6.0 client still reports dated versions as ambiguous and needs the exact
  `program_key`.
- MCP `import_degree`: a malformed `version_date` or `institution_ref`, or `unitid` with
  `institution_ref`, is refused as a `bad_arguments` error before anything is read.

## [0.6.0] — 2026-10-03

The MCP server is redesigned: fewer, broader tools; SQL access in layers; stored analysis
reachable; skills rewritten. **Breaking for MCP clients**: tools and parameters are renamed
or removed, as below. The CLI breaks in two small places — `degree analyze --metrics-out`'s
file and `--no-csv` — both below. **Analysis figures move** for degrees with an OR between
groups of courses, or with a course that could stand in for its own prerequisite (Fixed,
below); every other degree analyzes exactly as before, and the stored corpus has been
re-imported to match.

### Breaking — MCP tools

| Was | Now |
|---|---|
| `get_degree_schema`, `get_degree_json_schema` | `get_reference(topic="degree-yaml" \| "degree-json-schema" \| "database")` |
| `generate_degree_report` | `render_degree_report` |
| `get_institution` | `search_institutions(unitid=…)` returns the full record |
| `get_institution_completions`, `get_schools_completion_demographics` | `get_completion_demographics(group_by="cip" \| "school")` |
| `cache_yaml` | none: inline `content` is cached by every degree tool, and its handle returned as `source.handle` |
| `degree_pipeline` | none: call `validate_degree`, `audit_degree` and `analyze_degree` in parallel |
| `get_curriculum_visualization` | `render_plan_graph` |
| `scaffold_degree_yaml` | none: it read the legacy `degrees` table |
| `import_degree` | unchanged, but served only with `nuanalytics mcp --allow-writes` |

| Parameter was | Now |
|---|---|
| `yaml_content` | `content` |
| `yaml_path` | `path` |
| `degree_id` (on degree tools) | `degree`, which also takes `sample:<key>`, `cache:<hash>` and a stored `program_key` |
| `trimmed_cache_id` (in `trim_degree`'s response) | `trimmed_degree` |
| `analyze_degree(include_graph_spec, plan_indices)` | removed; `render_plan_graph` draws a plan |
| `compare_degrees(degree_ids, include_metrics)` | `sources: [{label?, degree \| content \| path}]`, with `metrics: stored \| fresh \| none` |

### Breaking — demographics fields (MCP and `db query demographics`)

The baseline a representation ratio compares against is completions in every field at the
same schools. It was named as if it were enrollment; there is no enrollment data.

| Was | Now |
|---|---|
| `enrolled` | `baseline_completions` |
| `total_enrolled` | `baseline_total` |
| `enrollment_pct` | `baseline_pct` |
| `school_pct` (in `group_by=cip` rows) | `baseline_pct` |

A failed call now returns `isError: true` and one envelope,
`{"error": {"code", "message", "next_steps"?, "details"?}}`. An argument a tool does not
take is refused by name instead of ignored.

### Breaking — `degree analyze --metrics-out`

The file is now the degree's report JSON — the `<degree>_report.json` a normal run writes —
with the target course's statistics under `analysis.target_course_stats`. It was the MCP
`analyze_degree` response. `--target-course`'s stdout is unchanged in shape.

### Breaking — `degree analyze --no-csv`

`--no-csv` now skips only the CSV files: the plan CSVs and the `index.csv` row. The report
JSON — the file `db import` reads — and the summary JSONL are written regardless; before,
`--no-csv` skipped them too. The new `--no-metrics` skips every metrics file, a
`--school` roll-up included, so a run that writes no output files is
`--no-metrics --no-report`.

### Added

- **`"{[A, B], C}"` — a choice of course groups — in an `all` list.** Documented since
  schema v5.1 but never parsed: validation reported `[A` as a missing course. The parser
  now expands it into the equivalent `one_of`, one option per group. Supported in the
  course list of an `all` requirement, top-level or inside a `one_of` option; elsewhere
  validation names it instead of reporting a missing course. No stored degree used it:
  all 1,088 stored documents, every fixture and sample parse and serialize byte-identically
  before and after.
- `degree validate --allow-unmatched-patterns`, as the MCP `validate_degree` already had.
- **`get_stored_analysis`**: a stored program's newest run per variant, with its plans and
  course metrics on request. **`render_stored_report`**: the same HTML as `db report`,
  from the stored run.
- **`query_sql`**: one read-only statement, inputs bound through `$1` via the new
  `query_readonly_params` database function, capped at 2,000 rows and 30 seconds.
- `get_reference(topic="database")`: the tables, columns and joins, generated from the
  compiled-in schema files.
- `search_degrees(name=…)` and `db query degrees --name`.
- `output_path` / `output_dir` on the tools that render, refusing to replace a file unless
  `overwrite=true`. `nuanalytics mcp --list-tools`.
- `db doctor` checks that the two query functions are installed.

### Changed

- **`--calc-strategy` / `calc_strategy` are described as what they are:** recorded in each
  run's parameters, read by nothing else. Every report carries both the median and the
  mean; the help text and docs had promised it chose between them.

- **A stored program means its stored run** — breaking for MCP clients that pass a
  `program_key` to the analysis tools. `analyze_degree`, `render_degree_report`,
  `render_plan_graph` and `get_course_detail` read a stored program's newest stored run
  (`variant`, default `full`) instead of enumerating its document afresh; the response's
  `source.run` names the run. `fresh=true` enumerates it afresh, and is required for
  `max_plans`, `include_courses`, `random_seed`, `analysis_timeout_seconds` and
  `target_course`, which are refused for a stored program without it rather than
  ignored. A program with no run of that variant is `source_not_found`, never a silent
  fresh run. `render_degree_report` on a stored program renders the page
  `render_stored_report` and `db report` do. `compare_degrees` without `metrics` now
  reads each stored program's stored run and enumerates the other sources; each entry's
  `metrics_from` says which. Files, inline content and samples are analyzed fresh, as
  before.
- **One analysis pipeline.** The MCP's `analyze_degree`, `render_degree_report`,
  `render_plan_graph`, `get_course_detail` and fresh `compare_degrees` metrics run the
  pipeline `degree analyze` runs (`core::degree::analysis`), so at equal settings their
  figures equal the CLI's — and so the stored runs', which the CLI produced. The MCP had
  its own copy, which built courses, equivalences and prerequisite expansion differently;
  its complexity means differed from the CLI's by up to 2.5% on the test fixtures. The
  CLI's output is unchanged. The MCP's default seed now follows the degree rather than its
  text, so reformatting a file no longer changes which plans are sampled, and `seed_used`
  differs from before.
- `degree analyze --target-course` uses the CLI's configuration (`max_plans`, sampling
  strategy) instead of the MCP's defaults, and works with `--from-db` and in builds
  without the `mcp` feature. `--from-db` prints its "Loaded stored program" line on
  stderr, so stdout carries only the answer.
- **Completion demographics run as one SQL query each**, from compiled-in `.sql` files,
  instead of up to 252 PostgREST calls. They no longer miss the latest year, cap at 5,000
  institutions, or drop a failed batch silently.
- `nuanalytics init` ships five rewritten skills (degree-author, degree-review,
  degree-analyze, stored-programs, curriculum-research) and writes `.mcp.json` plus a
  `settings.json` that approves it. The old `mcpServers` block in `settings.json` was never
  read.

### Fixed

- **`config set` and `config unset` no longer copy a project's settings into the user's
  defaults.** They saved the merged configuration — a project `nuanalytics.toml` and any
  override flags included — to the user file. They now change the one key in the user file
  read on its own, say which file they wrote (noting a project file that outranks it), and
  leave a user file that does not parse untouched.
- **`planner` read no courses when a blank line followed `Courses`**, and reported success
  with a complexity of 0. The header is now the first non-blank line after `Courses`, and
  a file from which no course can be read is an error.
- **`degree print-graph` showed a cycle's first course twice** (`CS152 → CS152 → CS163 →
  CS152`).
- **A stored run that failed to load lost the database error's kind,** so the MCP tools
  answered `tool_error` where they should have said `unreachable`, `not_authenticated` or
  whatever failed.
- **A blank `degree` with a `variant`** was told "a stored program is always analyzed
  afresh"; it is refused as blank.
- **An IPEDS file you download and pass to `db ipeds-import` or `db validate` with an
  upper-case `.ZIP` extension** was read as CSV instead of opened as an archive.
- **A course no longer stands in for its own prerequisite, which silently discarded
  plans.** Northeastern offers `{CS2800, CS4820}` as one slot, and CS4820 requires CS2800.
  A plan taking CS4820 resolved that prerequisite through the equivalence to CS4820
  itself, so expansion never added CS2800, the plan's graph had a self-loop, and the plan
  was dropped without a word. Four corpus degrees lost plans this way — Miami's BS 17%
  (4,889 analyzed of 5,922), Northeastern's BS concentration 8.9% and BA 6.2%, Duke 4.4%.
  Now the plan gets CS2800 and is kept. The other 1,084 full degrees are byte-identical.
- **IPEDS 2022 completions had no count of nonresident-alien women.** The 2022 files pad
  the header `CNRALW` with two trailing spaces and the importer matched names exactly, so
  the column was never found and all 301,055 rows stored NULL (271,668 completions).
  Headers are now trimmed. `db validate` could not catch it: it parses the file with the
  importer's own code. The 2022 completions have been re-imported; all four stored years
  now equal their files in every row count and column sum.
- **A run stopped by the time limit reported itself as the full population.**
  `render_degree_report` said `is_full_population: true` for an MCP run its 180-second
  limit cut short; `analyze_degree` corrected it locally but still reported the plans
  analyzed as the population size. Both now report a clock-stopped run as a sample.
- **`--include`'s exclusion check read a course two branches share as open.** In
  `(A & B) | (A & C)` with A excluded, the second branch found A already visited and
  counted as satisfiable. Only runs with `--include` are affected.
- **An OR between groups of courses is resolved by the branch a plan takes.** CSU's
  MATH156 needs `(MATH124 & MATH126) | MATH127`; the analysis read that as "any one of the
  three", so a plan taking the two-course branch was credited one prerequisite, and
  prerequisite expansion could add MATH124 alone and call MATH156 satisfied (CSU's Longest
  Path did). Each plan now gets every course of the branch it completes, and expansion adds
  a whole branch, the one needing the fewest new courses. 91 of the 1,088 corpus degrees
  move (median complexity +0.4%, 24 by 5% or more); 992 reports are byte-identical,
  including all 958 degrees without such an OR.
- **`A & B | C` was read as `A & (B | C)`.** The analysis's prerequisite parser gave `|`
  the tighter binding — the opposite of every other reader — which mattered for any
  prerequisite stored as a structured tree: those read back without the parentheses
  precedence implies. A stored program re-analysed (`degree analyze --from-db`,
  `fresh=true`) therefore disagreed with the file it came from, BYU by 21%.
- **Fresh analysis is reproducible.** The same degree gave different named plans between
  runs in 21 of 60 sampled corpus degrees, and different random samples in 55; CSU's CLI
  aggregates moved about one run in 20. The causes were hash-order tie-breaks: the order of
  sampled plans, the order OR-groups resolve in, which edge a tied prerequisite cycle
  loses, and which critical path a tie reports. The CLI also never seeded its plan
  selector. After the fix, 0 of 60 vary in anything. Stored runs are read, not re-run, so
  they are unaffected.
- A trimmed run's stored report (`db report --variant trimmed`, `render_stored_report`)
  was built from the program's full document instead of the trimmed degree the run
  analyzed, so its plan graphs could draw prerequisites the run never used — UHM's
  ICS235 from MATH215, where its trimmed degree has MATH203. All 3,948 stored trimmed
  runs carry their own document; it is now used.
- `db report --degree` matched only part of a degree's name, though its help offered a
  program key or degree id too. It now tries those exactly first.
- `degree analyze --target-course` over several files ignored the flag and wrote full
  reports: the worker processes were never given it. A target-course query now always
  runs in-process.
- The verbose plan-validation breakdown credited a course listed under two requirements
  to whichever the hash visited first.
- The server advertised `import_degree` in `tools/list` without `--allow-writes`, because
  `#[tool_handler]` defaulted to a fresh full router.
- `get_reference(topic="database")` invented columns from words in comments (`not`, `so`,
  `which`) and dropped real ones (`complexity_mean`, `random_seed`, …).
- `trim_degree` replaced existing files without asking, and its input guard could be
  bypassed by another spelling of the path.
- A prerequisite cycle broken for analysis was drawn again in the report's graph.
- Course keys containing `_` lost their prerequisites in the report's course list.
- The degree-format reference's quickstart keys no longer look like elective placeholders.
- `institution_completion_totals` ingest no longer adds IPEDS's CIP `99` grand-total rows
  to the totals, which doubled every row. The stored 2022–2025 totals have been rebuilt
  and now equal the detail rows they sum, so the table can be queried directly again; the
  database reference and the `curriculum-research` skill no longer tell models to avoid
  it.

## [0.5.1] — 2026-06-10

Bug-fix release addressing issues found while live-testing the MCP server
against the v0.5.0 stored-program schema. Additive — no breaking changes.

### Fixed

- **Stored-program read tools now query the `programs` table.** `search_degrees`,
  `get_degree`, and `compare_degrees` were still reading the legacy `degrees`
  yaml-blob table, so they returned zero results even after `import_degree` had
  written programs. They now read the normalized `programs` table:
  `search_degrees` gained `degree_type` / `program_kind` / `discipline` filters,
  `get_degree` resolves by `program_key` → `degree_id` → natural key and returns
  the lossless unified-JSON `document`.
- **MCP server JWT auto-refresh.** `DbClient` held a single access token for the
  life of the process, so every database tool started failing ~1 hour in (a
  client re-login didn't help — only a server restart). The client now keeps the
  full session behind a lock and refreshes the token per request: proactively
  when it has expired (re-reading the on-disk auth file, so a fresh
  `nuanalytics db login` is picked up without a restart) and reactively once on a
  `401`. HTTP requests also gained explicit timeouts so a stalled call fails fast
  instead of hanging.
- **`render_plan_graph` no longer hangs** on `plan_category="sample"` /
  `plan_index ≥ 2`. Prerequisite DNF expansion (`parse_to_dnf`) of a pathological
  AND-of-ORs grew as `2^n`; it is now bounded so per-plan graph rendering stays
  fast for every selected plan.
- **`yaml_content` starting with `@`** is rejected fast with a directive error
  (use `yaml_path` / `degree_id`) instead of stalling the YAML parser.
- **Cache-handle errors distinguish expired from unknown**, and the `cache_yaml`
  description's stale "about 1 hour" TTL is corrected to 24 hours.

### Added

- **`analyze_degree` returns `recommended_max_plans`** — a machine-readable
  companion to the truncation follow-up (the current cap when complexity is
  CV-stable, otherwise the doubled-and-capped next value; omitted for a
  full-population run).

## [0.5.0] — 2026-06-09

Adds database-backed degree storage: a normalized, queryable projection of
imported degree programs alongside the lossless source document, plus the CLI,
MCP, and analyze paths that write to and read from it. Additive — no breaking
changes.

### Added

- **Normalized program storage schema** (`docs/database/programs-schema.sql`,
  seeded by `docs/database/program-lookup-seed.sql`). Eight new tables:
  `degree_types` (lookup), `programs` (one row per program, with the lossless
  unified-JSON `document` JSONB as the source of truth plus a queryable scalar
  projection), `courses` (shared per-institution catalog), `program_courses`
  (M:N junction with per-program credit/name overrides), `program_requirements`
  (the requirement tree flattened by `req_path`/`parent_path`, with JSONB
  `selection_spec`/`req_constraints` and `is_impossible`/`allow_double_count`
  flags), `analysis_runs` (one per `degree analyze` run: `variant`, `trimmed`,
  `variations_run`, `sample_type`, the `degree_metrics` JSONB plus promoted
  `complexity_mean`/`delay_mean`/`credits_mean`), `analysis_course_metrics`
  (per run × course), and `analysis_plans` (per run × selected plan). Design is
  hybrid (lossless document + normalized projection) with FK-free natural keys
  (`program_key`, `(institution_ref, course_code)`) matching the existing
  `degrees`/`completions` convention, RLS gated on
  `auth.role() = 'authenticated'` for every read and write, and idempotent
  re-sync via a per-import `generation` stamp. Apply with
  `nuanalytics db exec-sql docs/database/programs-schema.sql` then
  `nuanalytics db exec-sql docs/database/program-lookup-seed.sql`.

- **`db import <FILES>...`** — import degree-first analysis reports
  (`*_report.json`) or plain unified/ai-landscape/YAML degrees into the
  normalized program tables. One report populates the program projection
  (`programs`, `courses`, `program_courses`, `program_requirements`) and, when
  it carries an `analysis` block, one analysis run with its course metrics and
  selected plans. Resolves the institution (`degree.unitid` fast-path → name+CIP
  lookup → name slug; an ambiguous name lists candidate institutions and writes
  nothing). `program_key` includes `catalog_year`, so different years coexist;
  overwriting an existing program needs `--replace` (unverified) or `--force`
  (verified). Flags: `--variant`, `--unitid`, `--institution`, `--cip`,
  `--catalog`, `--degree-id`, `--force`, `--replace`, `--skip-existing`,
  `--dry-run`, `-j/--jobs`. A single file prints a detailed outcome; a
  directory/batch isolates per-file failures to `import_failures.log` with a
  summary.

- **`import_degree` MCP tool** — the same import core over MCP. Takes
  `json_content` or `json_path` (exactly one) plus the import overrides; returns
  a structured result tag (`created`/`updated`/`skipped`/`needs_confirmation`/
  `institution_ambiguous`/`rejected`) with the row counts, and attaches
  `institution_candidates`/`reason`/`errors` on the blocked variants. DB-gated
  (registered only with a logged-in session); `dry_run` previews without
  writing.

- **`degree analyze --from-db <NAME>`** — analyze a stored program pulled from
  the database instead of a file. Resolves by exact `program_key`, then exact
  `degree_id`, then a `name` substring; an ambiguous name lists the candidates
  and stops. Mutually exclusive with positional `FILES`; single-program only
  (no worker pool).

- **`degree.unitid` field** — optional IPEDS unit id on the degree model, set in
  a degree file's `degree:` block, used to link an imported program to its
  institution.

## [0.4.1] — 2026-06-04

This release is additive — no breaking changes from 0.4.0. It introduces a
unified JSON degree format and the tooling around it, parallel/process-isolated
batch analysis, and two new MCP tools, plus two engine fixes that make
machine-converted catalogs analyzable.

### Added

- **Unified JSON degree format.** Degree programs can now be authored and
  consumed as JSON (the `DegreeProgram` model serialized directly) alongside
  YAML. Every `degree` subcommand auto-detects the format on load (content
  starting with `{`/`[` → JSON, otherwise YAML), and raw ai-landscape JSON
  shapes are converted on the fly. Prerequisites serialize as a symmetric
  tagged structure (`{"and"|"or": [...]}`, with a bare string as a leaf), and
  `tags` are available on degrees, requirements, and courses.

- **`degree convert`** — convert ai-landscape program JSON into the unified
  format. Category lists and picklists map to requirements, AND-of-OR
  prerequisites flip into the internal `PrereqExpr` tree, and missing credits
  default to 3 (with warnings). ai-landscape *cluster* pipeline files
  (`course_verifier`/`course_scraper.<program>.results`) expand into one unified
  file per program with collision-safe `<school>__<program>.unified.json` names.
  `-o <PATH>` accepts a file (single input) or directory; `--pretty` pretty-prints.

- **`degree schema`** — emit the unified-degree JSON Schema
  (`src/assets/degree.schema.json`), the same schema the MCP server serves, to
  stdout or `-o <PATH>`. The schema now documents the `from` clause
  (`fromClause`: courses / pattern / include / exclude / groups), confirming the
  unified format supports the same wildcard gen-ed/elective pools as YAML
  (e.g. `"CS:2500+"`, `"*:*"`).

- **Parallel `degree analyze` (`-j`/`--jobs`, default 8).** A multi-file analyze
  now runs as a rolling pool of worker processes, one file per OS process. A
  pathological degree (e.g. a full-catalog scrape) is contained to its own
  process: if it OOMs or crashes, the kernel kills only that child, the parent
  records it in `<metrics-dir>/failures.log` with its exit status (so a
  `SIGKILL` is distinguishable from a non-zero exit), and the rest continue.
  Single-file, `--school`, and `-j 1` runs stay in-process with full per-degree
  output.

- **`--school <NAME>` on `degree analyze`** — treat all inputs as programs of
  one school and emit a combined `<school>_school_report.json` rolling up
  degree-level metrics across the programs.

- **`scripts/analyze-batch.sh`** — process-isolated batch analyze with a
  per-process virtual-memory cap (`ulimit -v`) and a timeout, for running large
  directories of degrees without the OS OOM-killer taking down the whole batch.

- **JSON input for `degree trim`.** Trim now accepts unified (and raw
  ai-landscape) JSON and writes the trimmed program back in the input's format —
  a `.json` input yields a trimmed `.json`; YAML stays YAML.

- **Metrics-rich report JSON.** Output JSON now opens with the degree block and
  is laid out degree → analysis → requirements → selected plans → courses. Each
  selected plan carries its courses, credits, course count, critical path, and a
  term-by-term schedule (mirroring the MCP `analyze_degree` shape). `total_credits`
  surfaces at the top.

- **New MCP tools.** `convert_degree` (ai-landscape JSON → unified JSON +
  warnings, caching the result for chaining by `degree_id`; a cluster file
  returns a bounded program inventory) and `get_degree_json_schema` (returns the
  machine JSON Schema). The existing degree tools
  (`validate_degree` / `analyze_degree` / `audit_degree` / `trim_degree` /
  `get_course_detail`) now accept unified and ai-landscape JSON content — and the
  `cache:<hash>` handle from `convert_degree` — in addition to YAML, via a
  content-level format sniff; `validate_degree` surfaces any
  `conversion_warnings`.

### Fixed

- **Out-of-memory on large select pools.** `RequirementResolver` materialized
  every `C(n, k)` combination of a select pool — a "choose 15 of 42" pool
  (~10¹¹) could allocate tens of GB and get OOM-killed even for an otherwise
  tiny program. Combination generation is now bounded: when `C(n, k)` exceeds
  2000, it deterministically down-samples to that cap. Peak memory on the worst
  catalog programs drops from >6 GB to ~25–120 MB.

- **Converted programs collapsed to a single plan.** Elective-category selects
  were excluded from the plan space (`ENUMERABLE_CATEGORIES` was `["major"]`
  only), so converted programs produced one plan with `std_dev = 0`. Electives
  are now enumerated (plan-count estimation uses saturating multiplication so a
  capped pool can't overflow), restoring real metric spread.

- **JSON parse errors** now report as a distinct `JsonError` rather than
  "YAML Parse Error".

## [0.4.0] — 2026-05-20

### Breaking changes

- **`degree` is now a subcommand dispatcher.** The flag-based form
  (`degree --validate <FILE>`, `degree --analyze <FILE>`, …) has been
  removed. Use explicit subcommands instead:

  | Before                                | After                                  |
  | ------------------------------------- | -------------------------------------- |
  | `degree --validate <FILES>...`        | `degree validate <FILES>...`           |
  | `degree --audit <FILES>...`           | `degree audit <FILES>...`              |
  | `degree --print-graph <FILE>`         | `degree print-graph <FILE>`            |
  | `degree --analyze <FILES>... [opts]`  | `degree analyze <FILES>... [opts]`     |
  | *(no default action)*                 | a subcommand is now required           |

  Combining actions in one call (e.g. `degree --validate --print-graph`)
  is no longer supported — call the relevant subcommands separately.

- **Database access requires authentication for both reads and writes.**
  Supabase row-level security on every table — IPEDS data, stored
  degrees, and the seven lookup tables — now requires
  `auth.role() = 'authenticated'`. The anon key continues to identify
  the project but no longer authorises any operation. Existing
  deployments should re-run `docs/database/rls-patch.sql` (idempotent)
  and update clients to `0.4.0` simultaneously. Users must run
  `nuanalytics db login` once before any database operation.

  The client automatically refreshes the user JWT when it's within 60s
  of expiry, so a single `db login` keeps long-running CLI batches and
  MCP servers usable across the default 1-hour token TTL.

### Added

- **`degree trim`** — collapse a degree YAML to one walkable
  shortest-path-per-course variant. Alternatives outside the major
  collapse to the smallest-prereq-depth choice; equivalents groups
  propagate substitutions to downstream prereq references; pattern
  pools (e.g. `ICS:400+` electives) survive orphan pruning.
  - `--keep-all <SUBJ>` — protect extra subject prefixes beyond
    `major_subjects`.
  - `--include <COURSES>` — pin specific courses as winners at choice
    points.
  - Shell wildcards work for `<FILES>...`; `-o <PATH>` accepts either
    a file (single input) or a directory (any number of inputs —
    auto-creates `<stem>_trimmed.<ext>` per input).
  - Refuses to overwrite the input file.

- **`trim_degree` MCP tool** — the same transform exposed over MCP.
  Returns the trimmed YAML inline alongside a fresh `cache:<hash>`
  handle (`trimmed_cache_id`) so callers can chain `validate_degree`
  / `audit_degree` against the result without re-pasting the body.

- **Token refresh** — `auth.rs` now exchanges the saved refresh token
  for a new access token when the current one is near expiry. Persists
  the refreshed state back to disk for the next process startup.

- **`db status` diagnostics** — prints endpoint / anon-key / auth-file
  state with expiry + email, then probes the database. On 401 it
  surfaces `→ run nuanalytics db login` and exits non-zero.

- **`init` skill updates** — the scaffolded `degree-author` skill now
  documents an optional `trim_degree` step; the scaffolded README +
  `plan-analyze` skill use the new subcommand syntax and list
  `trim_degree` among the available MCP tools.

### Changed

- **`DbClient::new`** requires a non-empty `user_jwt: String` (was
  `Option<String>`). `DbClient::from_config` is now `async` and
  returns `DatabaseError::NotAuthenticated(detail)` when no valid
  session is available.
- **MCP server boot** logs a clear warning and skips registering
  DB-backed tools when the database is unavailable (no config or no
  auth) rather than crashing — the non-DB tools (validate, audit,
  analyze, trim, …) keep working.
- **Trim metric** — the shortest-path choice uses pure upstream
  prerequisite depth (`Course → recurse; All → max; Any → min`) rather
  than the bidirectional `compute_delay`. Downstream blocking no
  longer influences which alternative wins.
- **PostgREST URL building** is in-tree (`build_select_url`) using
  `form_urlencoded::byte_serialize` — the Supabase SDK is no longer
  used for reads. Filter wildcards (`*`) survive encoding; spaces and
  other unsafe characters are encoded normally.

### Migration checklist (0.3.x → 0.4.0)

1. Run `docs/database/rls-patch.sql` against your Supabase project
   (idempotent — safe to re-run).
2. `nuanalytics db login` once on every machine that talks to the
   database (CLI, MCP servers, CI).
3. Update any scripts / docs that call `degree --validate /
   --analyze / --audit / --print-graph` to the new subcommand form.
4. If you have anything reading from your Supabase project with only
   the anon key (e.g. dashboards, downstream tools), provision them a
   real user session.

---

## [0.3.2] — earlier

See `git log v0.3.1..v0.3.2` for details:

- `chore: deny rustdoc::invalid_html_tags + broken intra-doc links`
- `fix(cli): escape <DIR> in init doc comment for rustdoc`
- `chore(release): v0.3.2 — init polish + local-config fix`
- `chore(init): drop +x bit on embedded skill reference files`
- `feat(cli): nuanalytics init <dir> — scaffold a research project`
