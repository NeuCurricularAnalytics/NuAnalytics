# MCP Server

`nuanalytics mcp` is an MCP (Model Context Protocol) server. MCP is how an AI assistant such
as Claude calls outside tools. With it, a model can write, validate, analyze and render
degree programs; read the programs stored in the database and their analysis; and query
IPEDS data (the U.S. Department of Education's data on the degrees colleges award).

- [Quick start](#quick-start)
- [Installation](#installation)
- [Connecting a client](#connecting-a-client)
- [How the tools work](#how-the-tools-work)
- [Skills](#skills)
- [Testing](#testing)
- [Validation reference](#validation-reference)
- [Troubleshooting](#troubleshooting)

## Quick start

```bash
cargo install nu-analytics          # MCP is included by default
nuanalytics init my-study           # a project wired to the server, with five skills
cd my-study && claude
```

`nuanalytics mcp --list-tools` prints the tools this build serves, with their
descriptions. That list is authoritative; this page does not repeat it.

## Installation

```bash
cargo install nu-analytics                                        # from crates.io
cargo install --git https://github.com/NeuCurricularAnalytics/NuAnalytics --bin nuanalytics
```

From a checkout, `cargo run -- mcp` runs the server and rebuilds as needed.

## Connecting a client

The server speaks MCP over stdio. Any client that can launch a command works.

### Claude Code

`nuanalytics init <dir>` writes `.mcp.json` at the project root, which registers the
server. It also writes `.claude/settings.json`, which approves the server through
`enabledMcpjsonServers`. Claude Code applies project settings only in a trusted folder,
so accept the trust prompt the first time you open the project. `/mcp` lists the
connected servers.

The `command` in that file is the full path of the program that ran `init`, which can hold the
name of your home folder. Before you share the project, change it to `nuanalytics`.

To add the server to an existing project, write `.mcp.json` yourself:

```json
{
  "mcpServers": {
    "nuanalytics": {
      "type": "stdio",
      "command": "nuanalytics",
      "args": ["mcp"]
    }
  }
}
```

Servers belong in `.mcp.json`. Claude Code does not read a `mcpServers` block from
`.claude/settings.json`.

### Claude Desktop

Add the same `mcpServers` block to `claude_desktop_config.json`:
`~/Library/Application Support/Claude/` on macOS, `%APPDATA%\Claude\` on Windows. Use an
absolute `command` path if `nuanalytics` is not on the PATH Claude Desktop sees.

### Tools that write

`import_degree`, which writes a degree and its analysis into the database, is served
only when the server is started with `nuanalytics mcp --allow-writes`. The flag goes in
the `args` of `.mcp.json`, where it is visible. No other tool changes the database.

Some tools can write a file. They refuse to replace one unless passed `overwrite=true`, and
the file's extension must be the tool's own: `.html` for a report or a graph, for example.
For `render_degree_report`, `overwrite=true` also covers the plan CSVs and the summary it
writes beside [the report](degree-report.md). `include_demographics=true`, here and on
`render_stored_report`, adds [who graduates from the program](degree-report.md#graduates), at the
school with the IPEDS code `demographics_unitid` when the degree names none.

## How the tools work

### What there is

| Group | Tools |
|---|---|
| Reference | `get_reference`: the degree format, its JSON Schema, and the database schema |
| Author and check | `validate_degree`, `audit_degree`, `find_courses_matching`, `get_course_detail`, `convert_degree`, `trim_degree` |
| Analyze | `analyze_degree`, `render_degree_report`, `render_plan_graph` |
| Samples | `list_sample_degrees` |
| IPEDS | `search_institutions`, `search_cip_codes`, `get_lookup_codes`, `get_completion_demographics` |
| Stored programs | `search_degrees`, `get_degree`, `get_stored_analysis`, `render_stored_report`, `compare_degrees` |
| SQL | `query_sql` |
| Writes | `import_degree` (with `--allow-writes` only) |

### Passing a degree

Every tool that works on one degree takes exactly one of three arguments. `compare_degrees` takes
a list of them, `sources=[{"degree": "sample:csu"}, {"path": "degree.yaml"}]`. The tools that only
read stored programs differ: `get_stored_analysis` and `render_stored_report` take `degree`, and
`get_degree` takes `program_key` or a `degree_id`.

- **`degree`**, a reference. There are three kinds:
  - `sample:csu` is a bundled sample (`list_sample_degrees` lists them).
  - `cache:<hash>` is a degree an earlier call cached.
  - Anything else is a stored program's `program_key`, or a `degree_id` that names one
    program. Dated versions of one program (keys equal apart from `|v<date>`) resolve to
    the newest. A `degree_id` that matches several different programs — other catalog
    years, say — is refused, with their `program_key`s listed.
- **`content`**: the degree inline, as YAML or unified JSON. It is cached as it passes
  through, and the response's `source.handle` is a `cache:` reference to pass next time
  instead of the text.
- **`path`**: a `.yaml`, `.yml` or `.json` file on the machine the server runs on, of at most
  16 MB.

Every response says where its degree came from, in `source`.

`convert_degree` marks free electives that only fill the degree to its total, as
[`degree convert`](degree.md#free-electives-that-fill-to-the-total-fills_to_total) does, and names them
in `fills_to_total_set_on`. A stored program is given as it is stored.

### Stored or fresh

A **run** is one analysis of a degree: its plans, their statistics, and a few plans in full.

**A stored program means its stored run.** `analyze_degree`, `render_degree_report`,
`render_plan_graph`, `get_course_detail` and `compare_degrees` read the run that was stored
with the program, and compute nothing. The response's `source.run` names the run
(`run_key`, `variant`, `created_at`, `analyzer_version`). `variant` picks `full` (the
default), the degree as written, or `trimmed`, the degree
[reduced to one path per course](degree.md#trim-trim). `render_stored_report` is the exception:
without `variant` it takes the newest run of any, so pass `variant="full"` for the degree as written.

- **`document_metrics`** in `analyze_degree` and `compare_degrees` are read from the degree's
  requirements each time, so a stored program has them whatever version analyzed it.
  [Requirement metrics](requirement-metrics.md) explains each. `elective_min_options` changes where a small choice ends and an elective begins.
  What is said of each requirement (`nominal_choice_by_requirement`, `usable_options`) is only
  in `analyze_degree`. That tool reads the degree it reports on, so with `variant="trimmed"`
  they describe the trimmed degree, which has fewer options. `compare_degrees` always reads
  the program's full degree.
- **`cv`** under `complexity`, `longest_delay` and `total_credits` is the
  [coefficient of variation](degree.md#coefficient-of-variation) over the plans, null for fewer than two. A
  stored program in `compare_degrees` has `complexity_cv`, `delay_cv` and `credits_cv`.
- **`blocking_share`, `total_delay` and `total_blocking`** say
  [what complexity is made of](degree.md#blocking-share-of-complexity), over the plans, and for each selected plan of
  a fresh analysis. `highest_blocking_course` is the course that holds up the most others in the
  most plans. A run stored before 0.9 does not have them. For a stored program,
  `compare_degrees` has `blocking_share_mean`.
- **`fresh=true`** analyzes a stored program again instead. For `compare_degrees` it is
  `metrics="fresh"`. The settings that shape a run (`max_plans`, `include_courses`,
  `random_seed`, `analysis_timeout_seconds` and `target_course`) are refused for a stored
  program without it.
- **A program with no run of that variant** is reported as `source_not_found`. No fresh run
  is made in its place.
- **Files, inline content and samples** are always analyzed fresh.
- **The tools do not read your configuration.** A fresh analysis takes up to 500 plans unless
  `max_plans` says otherwise, and three random ones in full, where the command takes 1,000 and five.
  Pass the same numbers to compare the two.
- **In runs stored before 0.9, some `median`s are means:** those of credits, chain length, and a
  single course's centrality, delay and blocking. [Which, and why](degree.md#median-and-mean).

The same degree, settings and analyzer version give the same figures every time. A fresh
run can differ from a stored one that used other settings or an older version.

`is_full_population` says whether the run covers every plan the degree allows
([which plans](degree.md#which-plans) those are). When it is false, the figures describe a
sample.

Importing a program again adds a run and keeps the old ones. The tools use the newest run of
each variant unless asked for the history.

### Errors

A call that fails comes back with `isError: true` and one envelope:

```json
{"error": {"code": "source_not_found", "message": "...", "next_steps": ["..."], "details": {}}}
```

An argument of the wrong type, such as a list for a text, comes back as plain text instead.

| code | meaning |
|---|---|
| `bad_arguments` | The arguments are invalid, or name one the tool does not take |
| `source_not_found` | No such sample, handle, file or stored program |
| `ambiguous_reference` | A `degree_id` matches several programs; `details` lists them |
| `cache_expired` | The `cache:` handle is more than 24 hours old; send the degree again |
| `db_unavailable` | The database is not configured, not reachable or not signed in; `next_steps` says which |
| `unreachable`, `query_failed`, … | The database was reached and failed; the message names the operation |
| `sql_rejected` | `query_sql` refused the statement before sending it: not one read-only statement |
| `sql_backend` | The database refused the SQL; `details.sqlstate` has its code |
| `write_failed` | An output file could not be written |

An argument the tool does not take is refused by name, rather than ignored: a misspelt
filter would otherwise return unfiltered results that look like an answer.

A degree that fails validation is a finding, not an error: `validate_degree` returns it
under `errors` and `warnings`.

### The database

The IPEDS, stored-program and SQL tools need a backend (see
[database/setup.md](database/setup.md)) and a signed-in session. The server connects once,
at startup. If that fails, every database tool reports the reason and the steps to fix it.
Restart the server afterwards. The other tools work with no backend at all.

`query_sql` runs one `SELECT` or `WITH`, and the database refuses any write in it. It
returns at most 2,000 rows (200 by default), says when it left some out, and stops a
statement after 30 seconds. Its inputs go in `params`, read in the SQL as `$1`.
`get_reference(topic="database")` describes the tables and how they join.

A search that stops at its `limit` says so with `truncated: true`. Without it, `count` is all there is.

## Skills

`nuanalytics init` ships five skills in `.claude/skills/`. Each loads when a request
matches its description, and each pre-approves only tools that read:

| Skill | For |
|---|---|
| `degree-author` | Turning a catalog into a degree file that validates |
| `degree-review` | Checking, fixing or updating a degree file |
| `degree-analyze` | A degree's metrics explained; its report and plan graphs |
| `stored-programs` | Finding, exporting, analyzing and comparing stored programs |
| `curriculum-research` | IPEDS completions and cross-school questions, with SQL when needed |

For contributors: tests check that every tool, argument and file a skill names exists, and
that the example degree validates.

## Testing

```bash
nuanalytics mcp --list-tools                          # what this build serves
npx @modelcontextprotocol/inspector nuanalytics mcp   # interactive
python3 tests/scripts/test_mcp_server.py              # end-to-end over stdio
cargo test mcp::                                      # unit tests
```

## Validation reference

`validate_degree` reports these as `error_type` and `warning_type`. The findings of
`audit_degree`, with their severities and the score they add up to, are in
[What to look at first](degree.md#what-to-look-at-first).

### Errors

| Type | Meaning | Usual fix |
|---|---|---|
| `CircularPrerequisite` | A course ends up requiring itself (A→B→C→A), with no alternative that avoids it | Remove one prerequisite |
| `MissingCourse` | A requirement names a course not under `courses:` | Add the course, or fix the key |
| `MissingPrerequisite` | A prerequisite is not under `courses:` | Add it, or fix the reference |
| `MissingCorequisite` | A corequisite is not under `courses:` | Add it |
| `InvalidPattern` | A pattern is malformed | Use `CS:3000+`, `MATH:300-499`, `*:100+` |
| `PatternMatchesNoCourses` | A pattern matches no listed course | List the courses, or pass `allow_unmatched_patterns=true` for an external pool |
| `InvalidRequirement` | A requirement's fields do not fit its type | Check `type` and its required fields |
| `UnidirectionalCrossListing` | A cross-listing is one-way | Add the reciprocal `cross_listed_as` |

### Warnings

| Type | Meaning |
|---|---|
| `UnreferencedCourse` | A course no requirement or prerequisite uses |
| `BroadPattern` | A pattern that matches very many courses |
| `HiddenRequirement` | A course required only through a prerequisite chain |
| `HiddenRequirementOption` | A prerequisite choice none of whose options the degree lists |
| `HiddenPrerequisite` | An upper-level course that declares no prerequisites |
| `MissingCrossListedCourse` | A `cross_listed_as` course that does not exist |
| `PatternMatchesNoCoursesAllowed` | An unmatched pattern, allowed by `allow_unmatched_patterns` |
| `ImpliedElectiveConstraint` | An elective whose prerequisite is itself only in an optional pool |
| `DuplicateRequirementMembership` | A course in two requirements when `allow_double_counting` is false |
| `CreditTotalUnreachable` | Fixed credits plus the minimum electives already exceed `total_credits` |
| `CreditTotalImplausible` | Fixed credits plus the maximum electives still fall short of `total_credits` |

## Troubleshooting

- **The client does not list the server.** Check that `nuanalytics mcp --list-tools`
  runs from the same PATH the client uses, or use an absolute `command`. In Claude Code,
  accept the folder's trust prompt, then check `/mcp`.
- **Database tools report `db_unavailable`.** Follow the `next_steps`. `nuanalytics db
  doctor` walks configuration, reachability, sign-in and schema in order. Restart the
  server afterwards.
- **A tool refuses an argument.** The message names the arguments it does take.
- **Debug logging:** `nuanalytics --log-level debug mcp 2>debug.log`.

## See also

- [Degree command](degree.md): the CLI counterparts of the degree tools
- [Database setup](database/setup.md)
- [Sample degrees](../samples/degrees/)
- [MCP specification](https://modelcontextprotocol.io/)
