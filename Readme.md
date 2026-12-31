# NuAnalytics

**Version 0.9.0**

NuAnalytics analyzes degree curricula. It is a Rust command-line tool, and also an MCP
(Model Context Protocol) server, which lets an AI assistant such as Claude use the same
tools. It measures how a curriculum is structured — the complexity, blocking, delay and
centrality of each course — and how that plays out across the plans a degree's major and
elective choices allow. It builds on the work of Greg Heileman and
[CurricularAnalytics.org](https://curricularanalytics.org).

See [CHANGELOG.md](./CHANGELOG.md) for what changed between versions, including breaking
changes.

## Features

- **Curriculum analysis** (`planner`): read a Curricular Analytics CSV, compute per-course
  metrics, schedule the courses into terms, and write CSV metrics and a report.
- **Degree programs** (`degree`): author a degree in YAML or the unified JSON format
  (detected automatically), then validate, audit, convert, trim or analyze it.
  - `degree analyze` works out the degree's plans — all of them, or a repeatable random
    sample when there are more than `--max-plans` — and reports statistics across them,
    along with the shortest and longest plans and a few random ones. `-j N` analyzes
    several degrees at once, each in its own process, so one that runs out of memory
    cannot stop the others.
  - `degree audit` lists upper-level courses without prerequisites and deep chains, and scores
    what looks like a mistake in the document. Given several files, it says which to look at
    first.
  - `degree trim` reduces a degree to one prerequisite path per course, for drawing and
    for tools that do not handle alternatives.
  - `degree convert` converts between YAML and unified JSON, and reads scraped program
    JSON. `degree schema` prints the format's JSON Schema.
- **Metrics**, per course and summed over a curriculum:
  - **Delay**: the number of courses on the longest prerequisite path through the course.
  - **Blocking**: the number of courses that cannot be taken until this one is passed.
  - **Complexity**: delay plus blocking.
  - **Centrality**: the total length of the full prerequisite paths through the course,
    each from a course with no prerequisites to a course nothing depends on.
  - **Chain length**: the number of courses in the longest prerequisite chain ending at
    the course.
- **Statistics of a degree's plans** for complexity, longest delay and credits: range, mean and
  standard deviation, for the first two the median and quartiles, and the **coefficient of
  variation**, which says how much a student's choices change the figure and compares between
  degrees. The **blocking share** says how much of the complexity is courses holding up others,
  and which course holds up the most.
- **Metrics of a degree's requirements**, which need no plans
  ([explained here](docs/degree.md#what-the-requirements-leave-open)):
  - **Elective share**, of the whole degree and of the major: the part of the credits a
    student chooses from a list of at least five courses or an open slot.
  - **Free elective share**: the part any course can fill, such as those of a minor.
  - **Nominal and effective choice**: the number of ways a student can fill the major, and how
    many of them need no course from outside it. For every elective, whether its prerequisites
    fit: with every other choice, with some, or never.
  - **Prerequisite share**: how many courses have a prerequisite recorded, a sign of how
    complete the document is.
  - **Credit composition**: how the degree divides into required and elective credits,
    inside and outside the major.
- **Reports**: HTML, PDF (through headless Chrome or Chromium) and Markdown. The HTML report of a
  degree has [charts](docs/degree.md#the-html-report) of what it requires and leaves to choose,
  which electives need a course from elsewhere, how much the plans differ and why they are
  complex, and each plan's term-by-term schedule and curriculum graph. With a database,
  `--include-demographics` adds [who graduates from the program](docs/degree.md#graduates).
- **Database** (optional): a Supabase backend, cloud or self-hosted. It holds IPEDS data
  (the U.S. Department of Education's college data: institutions, and who earns which
  degrees) and a store of degree programs with their analysis. `db import` stores analyzed
  degrees, and `db query`, `db report`, `degree analyze --from-db` and the MCP tools read
  them back. `db cip` records the CIP codes (federal codes for fields of study) that
  schools confirm for their programs. `db doctor` checks a whole database setup and names
  what to fix. Every read and write needs a signed-in session. See
  [Database setup](docs/database/setup.md).
- **Who earns the degrees** (`db query demographics`, needs the database): compares women,
  men and each racial or ethnic group among a field's graduates with all graduates of the
  same schools. It gives each group's representation ratio and its uptake (the percentage of
  the group's graduates who took the field), a pooled row for underrepresented minorities,
  and a normalized percentage for comparing schools with different gender mixes. See
  [Reading the database](docs/design/CLI.md#db-query).
- **MCP server** (optional): tools that let a model author, validate, analyze and render
  degrees, read stored programs and their analysis, and query completion demographics or
  run read-only SQL. Tools that write to the database are served only with
  `nuanalytics mcp --allow-writes`. See [docs/mcp.md](docs/mcp.md).

## Installation

You need Rust 1.100 or newer; [rustup](https://rustup.rs) installs it.

From crates.io:

```bash
cargo install nu-analytics
```

From Git, for the latest:

```bash
cargo install --git https://github.com/NeuCurricularAnalytics/NuAnalytics --bin nuanalytics
```

From a checkout:

```bash
cargo build --release      # the binary is target/release/nuanalytics
```

### Upgrading to 0.9.0

- **A few degree results change.** A bundle in a prerequisite (`[CHEM111, CHEM111L]`) and an
  expression inside a list (`{"and": ["A", "B | C"]}`) were read wrongly. Analyze and import again
  any degree that has one; the figures of all others stay the same.
- **Demographics with `major_num`** compare with the same majors of the school now, so ratios saved
  from an older version can differ.
- **The database needs no change.** Runs stored before 0.9 lack the blocking share of their plans.
  Everything read from a degree's requirements is there for them too.

**From a version before 0.8.0**, also:

- **Degree results change.** Several fixes make plans hold what a degree asks for, required
  general-education courses among them. Analyze a degree again before comparing it with an
  older result.
- **If you run a database:** apply `docs/database/programs-schema.sql` again, which closes a
  security hole; sign in once with `nuanalytics db login`; then run `nuanalytics db doctor`.
  [Databases set up before 0.8.0](docs/database/setup.md#databases-set-up-before-080) has
  the steps.

[CHANGELOG.md](./CHANGELOG.md) has the full list.

## Quick start

The examples use files from this repository, which `cargo install` does not download:

```bash
git clone https://github.com/NeuCurricularAnalytics/NuAnalytics
cd NuAnalytics
```

Analyze a curriculum CSV, writing CSV metrics to `metrics/` and an HTML report to
`reports/`:

```bash
nuanalytics planner samples/plans/Colostate_CSDegree.csv
nuanalytics planner samples/plans/Colostate_CSDegree.csv --no-csv --report-format pdf   # PDF report only
nuanalytics planner samples/plans/Colostate_CSDegree.csv --no-report                    # CSV metrics only
```

Work with a degree program:

```bash
nuanalytics degree validate samples/degrees/csu-cs-bscs-general.yaml
nuanalytics degree audit    samples/degrees/csu-cs-bscs-general.yaml
nuanalytics degree analyze  samples/degrees/csu-cs-bscs-general.yaml
nuanalytics degree trim     samples/degrees/csu-cs-bscs-general.yaml -o trimmed/
```

Start a research project — `degrees/`, `plans/`, an `.mcp.json`, and five Claude Code
skills under `.claude/skills/`:

```bash
nuanalytics init my-research-project
cd my-research-project && claude
```

Sign in to a database, once you have [set one up](docs/database/setup.md) or been given the
address and key of one:

```bash
nuanalytics config set database.endpoint https://supabase.example.org
nuanalytics config set database.anon_key <anon key>
nuanalytics db login
nuanalytics db status
```

Read and change configuration:

```bash
nuanalytics config get level
nuanalytics config set level debug
nuanalytics config set degree_analysis.max_plans 5000
```

## Configuration

Settings are resolved in this order, first match winning:

1. command-line arguments, for a single run;
2. `nuanalytics.toml` in the current directory, for a project;
3. your own settings file, `~/.config/nuanalytics/config.toml` on Linux
   ([other systems](docs/config.md#where-settings-come-from));
4. built-in defaults.

`config set` always writes your own file, so a project file that sets the same key still
overrides it. A project file looks like this:

```toml
[paths]
metrics_dir = "./metrics"
reports_dir = "./reports"

[degree_analysis]
max_plans = 10000
```

See [docs/config.md](docs/config.md) for every setting.

## Documentation

- [Degree command](docs/degree.md): the degree format, and validating, auditing,
  trimming and analyzing degrees.
- [Planner command](docs/planner.md): analyzing a curriculum CSV.
- [Config command](docs/config.md): settings and where they are read from.
- [MCP server](docs/mcp.md): the tools a model can call.
- [Database setup](docs/database/setup.md): setting up a Supabase backend, cloud or
  self-hosted, and the stored-program tables.
- [Reading the database](docs/design/CLI.md#db-query): the `db query`, `db report` and
  `db prune` commands.
- [IPEDS data](docs/database/ipeds-data.md): the yearly survey files, the script that downloads
  them, and how to import them.
- [Development.md](Development.md): building, testing and running from a checkout.

## Project structure

```
src/
├── cli/                  command-line interface (clap arguments, command handlers)
├── core/
│   ├── degree/           degree parsing, validation, plan generation and the one
│   │                     analysis pipeline (analysis.rs)
│   ├── models/           courses, degrees, plans, prerequisite graphs
│   ├── metrics.rs        delay, blocking, complexity, centrality, chain length
│   ├── planner/          Curricular Analytics CSV input
│   ├── report/           HTML, PDF and Markdown reports; term scheduling
│   ├── database/         Supabase client, auth, IPEDS import, degree import
│   ├── query/            database queries shared by the CLI and the MCP server
│   ├── statistics/       streaming summary statistics
│   └── config.rs         configuration
├── mcp/                  MCP server and its tools
└── lib.rs
tests/                    integration tests and fixtures
docs/                     documentation
```

## License

See [LICENSE](LICENSE).
