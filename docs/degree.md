# Degree Command

`nuanalytics degree` works with degree programs: the requirements, the courses and their
prerequisites, written in YAML or the unified JSON format. It validates and audits them,
analyzes the plans their major and elective choices allow, and converts and trims them.

- [Analyze](#analyze-analyze): plans, metrics and a report. Two pages go with it:
  [requirement metrics](requirement-metrics.md) and [the HTML report](degree-report.md)
- [Validate](#validate-validate), [audit](#audit-audit) and
  [print the graph](#print-the-graph-print-graph)
- [Trim](#trim-trim), [convert](#convert-convert) and [schema](#schema-schema)
- [The degree format](#the-degree-format)
- [Configuration](#configuration) and [troubleshooting](#troubleshooting)

```bash
nuanalytics degree validate    degree.yaml     # is it well-formed?
nuanalytics degree audit       degree.yaml     # validation plus curriculum warnings
nuanalytics degree analyze     degree.yaml     # plans, metrics, report
nuanalytics degree print-graph degree.yaml     # the prerequisite graph as text
nuanalytics degree trim        degree.yaml     # one prerequisite path per course
nuanalytics degree convert     degree.yaml     # YAML → unified JSON, or back
nuanalytics degree schema -o degree.schema.json
```

**Unified JSON** is this tool's own JSON form of a degree, the one the database stores. It
holds what the YAML does, except the minimum grades in prerequisites: `CS165[C]` becomes `CS165`.
`convert` and `trim` say how many they leave out, so keep the YAML as your original. Every
subcommand reads either form and detects which. The program JSON that the ai-landscape scraper
writes is detected and converted too.

## Analyze (`analyze`)

```bash
nuanalytics degree analyze path/to/degree.yaml
```

`analyze` works out the degree's plans — each a set of courses that satisfies every
requirement — and for each plan:

1. adds the prerequisites the plan's courses need and do not already have (the shortest
   chain, preferring courses already in the plan);
2. schedules the plan into terms;
3. computes each course's delay, blocking, complexity, centrality and chain length.

It then reports statistics across the plans, picks out the shortest plan, the longest plan
and a few random ones, and writes an HTML report and metrics files. Shortest and longest are by
the number of terms.

It also looks for a **calc-ready** plan: the shortest plan that contains a course it
recognises as calculus, from a built-in list of course codes. That plan is shown only when it
differs from the shortest plan. Its calculus prerequisites are still counted.

### Which plans

**Plans differ only in their `major` and `elective` choices.** Every requirement has a
[category](#the-degree-format). A `supporting` or `gen_ed` requirement, or one with no
category, uses one fixed choice in every plan. So does a choice written `{A, B}` in an `all`
list, which takes the first course written.

**Up to `--max-plans` plans are all analyzed.** A degree with more is sampled: a random
sample of that size is analyzed instead, less the plans that turn out to have the same courses.
A `one_of` requirement (choose one of several options) can have one option with a few
combinations beside another with millions, and a random sample would miss the small one. So each
option is guaranteed a tenth of what an even split would give it, or all its combinations if it
has fewer.

**A `select` by `credits` takes no more courses than it needs.** For 8 credits it takes
courses that reach 8 and would not without any one of them: two 4-credit courses, say, or
one and four 1-credit labs. Where the credits do not divide evenly, a plan can go over by
part of one course.

**Large pools are cut down first.** A `select` requirement (choose some courses from a pool)
with more than 2,000 combinations is represented by a random 2,000 of them. The number of
plans is then printed as "more than N".

**Runs repeat.** The random choices start from a seed, a number derived from the degree
itself. So the same degree and settings give the same plans and figures every time.

A plan with the same courses as one already analyzed is skipped, unless `--full-run` is
given.

### How prerequisites are read

In `A & B | C`, `&` binds tighter than `|`, so it means "A and B, or C".

Some prerequisites offer a group of courses as one alternative, as in
`(MATH124 & MATH126) | MATH127`. A plan meets it with a whole alternative, never with one
course of a group. If the plan has neither, the alternative that adds the fewest courses is
added.

Courses that a requirement treats as interchangeable (`{MATH156, MATH160}`) can stand in for
each other as prerequisites. A course never stands in for its own prerequisite: if a
requirement offers `{CS2800, CS4820}` and CS4820 requires CS2800, a plan that takes CS4820
also takes CS2800. Courses that are only `cross_listed_as` each other do not stand in for each other.

### What the requirements leave open

`analyze` also prints figures that come from the requirements alone, not from the plans: how much
of the degree a student chooses, how many ways there are to fill the major, and which electives
need a course the program does not offer. [Requirement metrics](requirement-metrics.md) explains
each.

### Options

| Option | Meaning | Default |
|---|---|---|
| `--max-plans <N>` | The most plans to analyze. A degree with more is [sampled](#which-plans) | 1000 (config) |
| `--sample-plans <N>` | Random plans to export in full | 5 (config) |
| `--calc-strategy <S>` | `median` or `mean`: which of the two is shown where there is [room for one](#median-and-mean) | `median` |
| `--sampling-strategy <S>` | Which plans to take when there are too many: `shuffled` (a random sample) or `sequential` (the first ones, which favours the options listed first). `stratified` is accepted but behaves as `shuffled` | `shuffled` |
| `--elective-min-options <N>` | Options a requirement must offer for its credits to count as elective ([requirement metrics](requirement-metrics.md#credits-by-kind)) | 5 (config) |
| `--full-run` | Analyze plans with identical course sets too | off |
| `--include <COURSES>` | Courses every plan must contain (comma-separated) | none |
| `--target-course <COURSE>` | Report where one course lands across the plans, as JSON on stdout | none |
| `--metrics-out <PATH>` | With `--target-course`, also write the report JSON here | none |
| `--no-report` | Skip the HTML report | off |
| `--include-demographics[=UNITID]` | Add [who graduates from the program](degree-report.md#graduates) to the HTML report. Needs the database | off |
| `--no-csv` | Skip the CSV files: plan CSVs and the `index.csv` row. The report JSON and summary are still written | off |
| `--no-metrics` | Write no metrics files: no report JSON, summary, CSVs or `--school` report. Add `--no-report` to write no files at all (several files at once still record failures in `failures.log`) | off |
| `--report-dir <DIR>`, `--metrics-dir <DIR>` | Output directories | from config |
| `-j, --jobs <N>` | Degrees analyzed at once when several files are given | 8 |
| `--school <NAME>` | Also write a combined `<school>_school_report.json` across the files | none |
| `--from-db <NAME>` | Analyze a stored program instead of a file | none |

`FILES` may be omitted only with `--from-db`. `-v`, for more detail on the terminal, goes
before the subcommand: `nuanalytics -v degree analyze degree.yaml`.

### Include courses

`--include` pins courses into every plan, including the shortest. It answers "what if a
student has already taken these", or narrows the plan space to one choice. A requirement
that an included course satisfies is locked to it; the others stay open. A course the document
does not define is taken as a placeholder of 3 credits, and a warning names it:

```bash
nuanalytics -v degree analyze --include "CS370,STAT301" samples/degrees/csu-cs-bscs-general.yaml
# Plan Generation:
#   Included courses: CS370, STAT301
#   Estimated total plans: 2458400      (19750308480 without them)
#   Variable requirements: 6            (7 without them)
```

Prerequisite expansion also avoids alternatives to an included course, so the plan does
not take a second course for a slot the included one already fills. `degree trim` takes
`--include` too, with its own meaning — see [Trim](#trim-trim).

### Target course

`--target-course CSE475` reports which term the course lands in across the analyzed
plans, as JSON on stdout, instead of writing reports. It always runs in one process.

### Several files at once

Given several files, `analyze` runs each in its own process, `-j/--jobs` at a time (default
8). A file that crashes or runs out of memory stops only its own process. It is recorded in
`<metrics-dir>/failures.log` as `path<TAB>status` — running out of memory shows as
`signal: 9 (SIGKILL)` — and the rest carry on. You see a progress line and a summary, not
each file's own output. The [requirement metrics](requirement-metrics.md) are then
in each degree's report JSON, and not in `index.csv`.

```bash
# Analyze a directory of degrees, 12 at a time
nuanalytics degree analyze samples/degrees/*.yaml -j 12 --metrics-dir out/

# Roll the per-degree metrics up into one school report
nuanalytics degree analyze cs-programs/*.json --school "Example University"
```

A single file, `--school` and `-j 1` run one degree after another and print each one's
output. No memory limit or timeout is applied to a process; `scripts/analyze-batch.sh` runs
a batch of `.json` files with both.

### Analyze a stored program (`--from-db`)

`--from-db <NAME>` analyzes one program stored in the [database](database/setup.md) instead
of a file, with the same options. It always computes a new analysis. The MCP tools instead
read the analysis stored with the program, unless told otherwise (see
[docs/mcp.md](mcp.md#stored-or-fresh)).

`<NAME>` can be any of these, tried in this order:

1. an exact `program_key`, which names one stored program (e.g.
   `prog:167358|2025-2026|BS|neu-khoury-bscs-boston`);
2. an exact `degree_id` (e.g. `neu-khoury-bscs-boston`). Of dated versions of one program it is the
   newest;
3. part of the program's name, in any case.

If several programs match, they are listed and nothing is analyzed. Run it again with a
longer name or the exact `program_key`.

```bash
# Analyze a stored program by name
nuanalytics degree analyze --from-db "Computer Science (Boston)"

# Or pin the exact program by key, with the usual analyze options
nuanalytics degree analyze --from-db "prog:167358|2025-2026|BS|neu-khoury-bscs-boston" --sample-plans 20
```

The program it found is printed first:

```
✓ Loaded stored program: Bachelor of Science in Computer Science (Boston) (program_key prog:167358|2025-2026|BS|neu-khoury-bscs-boston · unitid 167358)
```

It needs a signed-in session (`nuanalytics db login`), and takes no `FILES`.

### Output

The default console output is a short summary. For the Colorado State sample with
`--max-plans 200` it is:

```
Degree Analysis Complete
========================
Degree: BS Bachelor of Science in Computer Science - Computer Science Concentration
Plans analyzed: 200

Degree Statistics (across all plans):
  Complexity: median 211.0, range 160.0-396.0, coefficient of variation 16.9%
  Longest Delay: median 6.0, range 5.0-10.0, coefficient of variation 15.7%
  Blocking share of complexity: median 38.3%, range 33.7%-44.1%; MATH127 holds up the most in 104 of 200 plans, 19.9 courses

Degree Requirements:
  Credits: 20 fixed, 32.5 either/or, 24 from pools, 33.5 open
  Elective: 47.9% of 120 credits, 38.1% of the major's 80
  Free electives: 8 credits, 6.7%
    As stated, since fills_to_total is not set: free_electives
  Composition: 41.2% major required, 25.4% major elective, 22.5% other elective, 2.5% other required, 8.3% not modeled
  Choice in the major: about 640 billion ways, 39.2 bits, not counting 13.5 open credits
    Every way needs at least 1 extra course. With no more than that: about 36 billion ways, 35.1 bits, 5.5% of them
      Cannot be filled without one: linear_algebra, math_calculus, statistics
```

The second half is the [requirement metrics](requirement-metrics.md). With `-v` (`nuanalytics -v
degree analyze …`) it also shows loading, any prerequisite cycle it had to break, plan generation,
the selected plans and a check of the shortest plan.

Files written, for a degree whose id is `csu-cs-bscs-general`:

| Where | File |
|---|---|
| metrics directory | `csu-cs-bscs-general_report.json` — the full analysis: degree, statistics, selected plans |
| | `csu-cs-bscs-general_summary.jsonl` — one summary line |
| | `index.csv` — one row per degree, for a batch |
| | `plans/csu-cs-bscs-general/shortest.csv`, `longest.csv`, `random-sample-N.csv`, and `calc-ready-shortest.csv` when there is one |
| reports directory | `csu-cs-bscs-general-analysis.html`, [the report](degree-report.md) |

#### Coefficient of variation

The standard deviation over the mean. It says how much a student's choices change the difficulty
of the degree. The standard deviation alone grows with complexity, so it does not compare between
programs; this does. Near 0%, every path is about as complex as the others. The higher it is, the
more the choice of courses matters, and advice about them.

- It says nothing of how many choices there are. Many options that are equally complex leave it
  near 0%; [nominal choice](requirement-metrics.md#how-many-ways-to-fill-the-major) counts them.
- Choices among `supporting` courses, such as two calculus sequences, do not count, since
  [plans do not vary them](#which-plans).
- Compare only degrees analyzed with the same `--sampling-strategy`: the first 1,000 plans of a
  large degree (`sequential`) are more alike than 1,000 drawn from all.

The report JSON has it as `cv`, a part of 1, under `complexity`, `delay` and `credits`, and so has
the school report of `--school`. It is left out for a single plan.

#### Blocking share of complexity

Why a degree is hard. Complexity adds up two things over all courses: delay, for courses that sit
on long sequences, and blocking, for courses that hold up later ones. Three courses in a row (A,
then B, then C) and two courses that are both required by two others have the same complexity, 12.
In the row 25% of it is blocking, and with the two gates 33%. The share is worked out for each plan
and then summarized.

It does not tell every structure apart: a row of five courses and one course that four others
need have the same share. Read it with the totals and the longest delay.

The line also names the course that most often holds up the most others of its plan: in how many
plans it is, and how many it holds up in those on average.

In the report JSON, `total_delay` and `total_blocking` are the delay and the blocking of a plan's
courses added up. `total_delay` is not the longest delay (`delay`), which is that of the longest
single chain. Each selected plan has them too, with its `highest_blocking_course`, and so has the
school report for each program. A run stored before 0.9 has none of these, and the plans of a
stored run never do.

#### Median and mean

Every metric has both, for the plans and for each course, with the quartiles, the range and the
standard deviation. They are worked out from every analyzed plan, and the report JSON, the database
and MCP have all of them. Where there is room for one, as in what `degree analyze` prints and in the
tables of the HTML report, it is the median, or the mean with `--calc-strategy mean` or
`calc_strategy = "mean"` in the [configuration](config.md).

**Runs stored before 0.9 have fewer medians**: those of complexity and of the longest delay of the
plans, and of the complexity of a course. For the rest their `median` is the mean, and `q1` and `q3`
are one standard deviation below and above it. A report shows such a figure as a mean. Do not
report it as a median or quartile. With more than 1,000 plans, their medians can also come from a
random 1,000. Analyze and import the program again to have them all.

## Validate (`validate`)

```bash
nuanalytics degree validate path/to/degree.yaml
```

Checks that:

- the file can be read;
- every course that a requirement or prerequisite names exists;
- each requirement has the fields its type needs;
- no course ends up requiring itself. A loop that a student can avoid by taking an
  alternative is allowed;
- cross-listings go both ways.

An error makes the command fail. A warning does not. Warnings cover courses nothing uses,
courses required only through a prerequisite chain, electives whose prerequisite is itself
only optional, and credit totals that cannot add up:

```
✓ Degree program is valid

Warnings (246):

  Unreferenced Courses:
    - Course 'CS155' is defined but never referenced in requirements

  Hidden Requirements (Implicitly Required):
    - Course 'MATH125' is implicitly required: MATH160 -> MATH126 -> MATH125
```

A pattern that matches no listed course is an error. Some pools are too large to list, such
as a gen-ed `select` over `"HUM:100+"` or `"*:100+"`. For those, pass
`--allow-unmatched-patterns` to get a warning instead.

[docs/mcp.md](mcp.md#validation-reference) lists every error and warning type.

## Audit (`audit`)

```bash
nuanalytics degree audit path/to/degree.yaml
```

Validates the degree, adds three checks, and says [what to look at
first](#what-to-look-at-first):

- upper-level courses that have no prerequisites, which are all courses above the lowest level in
  the document;
- major courses at the end of a long prerequisite chain. A chain counts as long at 4 courses;
  change that with `nuanalytics config set prerequisite_chain_threshold 5`;
- how many courses have a prerequisite recorded at all.

The last one is about the document, not the degree. A course without prerequisites, that no
other course needs, adds 1 to complexity, so where few prerequisites were recorded, complexity
is close to a count of courses and comparing it with other degrees misleads. Below 15% of the
courses the audit warns, and up to 25% it adds a note. For comparison, three of four real degrees
record one for more than half of their courses. A low share is a reason to check the catalog and no proof of a
mistake: some fields have few prerequisites by design. Change the limits with
`nuanalytics config set prerequisite_share_warning 0.1` and `prerequisite_share_note`. A
prerequisite counts when it names a course; "consent of instructor" and corequisites do not.

### What to look at first

The audit also looks for signs of mistakes in the document and gives each a severity: 3 for
likely wrong, 2 for needs checking and 1 for a note. There is at most one finding of each kind:

| Finding | Severity | What to do |
|---|---|---|
| `undefined_course`: a requirement lists a course the document does not define | 3 | Add the course under `courses:`, or correct its key |
| `short_pool`: a requirement cannot be filled with the courses it lists | 3 | Add the missing options. Give a course that is taken more than once `repeatable: true` |
| `invalid`: another validation error, such as a prerequisite loop | 3 | See the validation report above it |
| `credit_gap`: the credits the requirements lay out are 15 or more from the stated total, or more than 6 | 3, 2 | Too few: look for a requirement that is missing, often free electives. Too many: a choice written as if all of it were required |
| `missing_prerequisite`: courses need more than 3 courses the document does not define, or up to 3 | 3, 2 | Add them, or an alternative that is there |
| `few_prerequisites`: less than 15% of the courses have a prerequisite recorded, or up to 25% | 2, 1 | Look up the prerequisites in the catalog |
| `long_chain`: 12 or more courses in a row that each need the one before | 2 | Follow the chain back for a prerequisite that should be an alternative |

A requirement outside the major that lists no courses, only a subject such as `HUM:100+`, is no
finding: such pools are often left to the catalog. Corequisites count as prerequisites do. Of
alternatives, one that is defined is enough.

The **score** adds up the squares of the severities, so that one serious finding outweighs
several small ones: a course that is not defined and a small credit gap come to 9 + 4 = 13,
three things to check to 12. A clean document scores 0. The score is about the document and
says nothing of the degree.

Free electives are sized to the total before the credits are compared, so a gap means that the
other requirements pass the total or that some are missing. The 6 and 15 are for semester
credits. Where a degree counts quarter credits, units or courses, they are in proportion to its
total: 9 and 22.5 of 180 quarter credits.

With several files the audit ends with a list of them, those to look at first at the top: files
that cannot be read, then by the highest severity, and then by score.

```bash
nuanalytics degree audit degrees/*.yaml
```

```
Documents to Look at First
--------------------------
Worst  Score  File
    -      -  degrees/d.yaml  could not be read
    3     13  degrees/a.yaml  BS Computer Science
    2     12  degrees/b.yaml  BS Data Science
    0      0  degrees/c.yaml  BS Artificial Intelligence
```

The report on each file ends with a summary:

```
Audit Summary
-------------
  ⚠ Validation warnings: 246
  ⚠ Upper-level courses without prerequisites: 9
  ⚠ Courses with deep chains (≥4): 26
  ⚠ Document findings: 1 (score 4)
```

The command fails, with exit status 1, only when validation finds an error. A finding of severity
3 alone does not make it fail.

## Print the graph (`print-graph`)

```bash
nuanalytics degree print-graph path/to/degree.yaml
```

Prints any prerequisite loops, how many courses have no prerequisites and how many are not a
prerequisite of anything, and each course's prerequisites (`co:` marks corequisites):

```
Prerequisite Map (course → prerequisites):
------------------------------------------
  BZ120 → (none)
  BZ350 → BZ110 | BZ120 | LIFE102 + co: STAT301, STAT307, STAT315
```

## Trim (`trim`)

```bash
nuanalytics degree trim path/to/degree.yaml [-o <out>] [--keep-all <SUBJ>]... [--include <COURSE,...>]
```

Writes a smaller copy of a degree, in which each course has one prerequisite path. Where a
prerequisite or a `select` list offers alternatives, one is kept. This is useful for drawing
a degree, and for tools that cannot handle alternatives.

**Which alternative is kept.** The one with the shortest prerequisite chain of its own. The
choice does not depend on where the alternatives appear, so two courses that both list
`MATH156 | MATH160` keep the same one.

**Protected subjects keep all their alternatives.** By default these are the degree's
`major_subjects`. On a computer science degree with `major_subjects: [CS, CY, DS, IS]`,
`CS163 | CS164` stays as it is, while `MATH156 | MATH160` is reduced to one course. If a
prerequisite mixes the two, as in `CS163 | MATH156`, only the protected courses stay. If the
degree has no `major_subjects`, the subject its requirements name most often is protected.

**`--keep-all <SUBJ>`** protects another subject. Repeat it, or separate subjects with
commas:

```bash
nuanalytics degree trim degree.yaml --keep-all MATH --keep-all PHIL
nuanalytics degree trim degree.yaml --keep-all MATH,PHIL
```

**`--include <COURSE,...>`** chooses these courses wherever they are one of the
alternatives, whatever the rules above say:

```bash
nuanalytics degree trim degree.yaml --include MATH2331
```

**Where it writes.** Without `-o`, each result is written next to its input as
`<input-stem>_trimmed.<ext>`. An input file is never overwritten.

- `-o <FILE>` writes the result to that file. It works for one input only.
- `-o <DIR>` writes each result to that directory as `<input-stem>_trimmed.<ext>`. Give a
  directory that exists, or a path ending in `/`, which is created. Several inputs need this
  form.

**What else changes:**

- Courses that nothing refers to any more are removed. `nuanalytics -v degree trim …` lists
  them. A course that a `select` pattern such as `ICS:400+` matches is kept.
- When a choice of interchangeable courses (`{A, B}`) in an `all` list is reduced to one,
  prerequisites that named the other are changed to name the one kept.
- Comments in a YAML file are lost, and so are the minimum grades in prerequisites (`CS165[C]`).
- The copy uses the field names of the unified JSON, which are read as well: `name` for `program`
  and `title`, and `credit_hours` for a course's `credits`. Requirements are in alphabetical order.
- A `select` that uses a `pattern` or `groups`, instead of a `courses` list, is left as it is.
- Each option of a `one_of` is kept, and the requirements inside it are trimmed.

## Convert (`convert`)

```bash
nuanalytics degree convert degree.yaml                   # writes degree.unified.json
nuanalytics degree convert degree.json --format yaml     # writes degree.unified.yaml
```

Reads YAML, unified JSON, or program JSON from the ai-landscape scraper, and detects which.
Writes unified JSON, or YAML with `--format yaml`.

| Option | Description | Default |
|--------|-------------|---------|
| `-o, --out <PATH>` | Output file (one input) or directory (one `<stem>.unified.json` per input) | next to each input |
| `--format <json\|yaml>` | Format to write | `json` |
| `--pretty` | Write JSON on many lines, for reading | one line |

```bash
# Convert a directory of files into ./converted/
nuanalytics degree convert programs/*.json -o converted/
```

- Prerequisites written as text are stored as a structure in the JSON, without the minimum grades.
- The copy, YAML too, uses the field names of the unified JSON, which are read as well: `name` for
  `program` and `title`, and `credit_hours` for a course's `credits`.
- A scraped course with no credits is given 3. Problems like this are printed, and kept in
  the output as a `conversion_warnings` list.
- Free-elective blocks that exist only to reach the degree total are marked with
  `fills_to_total: true`, and the marked ones are printed. See
  [Free electives that fill to the total](#free-electives-that-fill-to-the-total-fills_to_total).
  A value already set in the input is never changed.
- An ai-landscape file that holds several programs gives one output file for each, named
  `<school>__<program>.unified.json`.

`degree normalize` reads the same formats and writes a plain list of each program's courses
and their prerequisites. It is meant for comparing two versions of the same program.

## Schema (`schema`)

Prints the JSON Schema of the unified degree format, for validating unified JSON in other
tools — the same schema the MCP server returns from
`get_reference(topic="degree-json-schema")`.

```bash
nuanalytics degree schema                       # to stdout
nuanalytics degree schema -o degree.schema.json
```

## The degree format

The full reference is `src/assets/Degree-schema.yaml`, which the MCP server serves as
`get_reference(topic="degree-yaml")`; the files in [samples/degrees/](../samples/degrees/)
are complete real examples. An outline, not a complete file:

```yaml
degree:
  id: example-bs-cs-2024
  institution: Example University
  program: B.S. Computer Science
  degree_type: BS                      # BS when it is left out
  cip_code: "11.0701"                  # the federal code of the field of study
  unitid: 126818                       # the school's IPEDS code
  system_type: semester                # or quarter
  catalog_year: "2024-2025"
  total_credits: 120
  gpa_minimum: 2.0
  major_subjects: [CS, MATH]          # what `trim` protects, and what counts as major

requirements:
  intro:
    name: Introductory CS
    type: all                          # every listed course
    category: major
    courses: [CS1100, CS2100, "{MATH1341, MATH1241}"]
  cs_electives:
    name: Upper-division CS electives
    type: select                       # `count` courses, or `credits`, from a pool
    category: major
    count: 3
    from:
      pattern: "CS:3000+"
      exclude: [CS5000]

courses:
  CS2100:
    title: Data Structures
    prefix: CS
    number: "2100"
    credits: 4
    prerequisites_raw: "CS1100[C] & (MATH1341 | MATH1241)"
```

`cip_code` and `unitid` are for the database and for [who
graduates](degree-report.md#graduates), which also counts at the award level of `degree_type`. The
bundled samples have both. `nuanalytics db query cip` and `nuanalytics db query schools`
find them. In a course, `subject` is
read as well as `prefix`, and `prerequisites` as well as `prerequisites_raw`.

**Requirement types:**

- `all`: every listed course.
- `select`: `count` courses, or enough of them for a number of `credits`, from a pool. The `from`
  block defines the pool: listed `courses`, a `pattern` or several `include` patterns, minus
  `exclude`. Do not list a course and exclude it too: the plans leave it out, and the
  [requirement metrics](requirement-metrics.md) count it. Or `groups` of courses, with
  `groups_required` (all of them unless it says) and `per_group` (1 unless it says): one course from
  each of two of three areas. Without a `count` or `credits`, that is how many are taken.
- `one_of`: exactly one of several `options`, each with its own requirements.

**Categories:** each requirement has one. It also decides
[what varies between plans](#which-plans).

- `major`: required courses and electives in the major. Its choices vary.
- `elective`: free electives. Its choices vary.
- `supporting`: courses that support the major, such as math and science. Fixed.
- `gen_ed`: general-education requirements. Fixed.

**Recorded, but not applied to the plans yet.** Write these as the catalog states them, and know
that the plans, and so complexity and delay, do not follow them:

| Field | What happens instead |
|---|---|
| a pattern in `exclude`, such as `"CS:480-499"` | the plans leave out only courses listed by name. The [requirement metrics](requirement-metrics.md) follow it |
| `distinct_subjects`, `min_upper_division`, `max_from_subject`, `max_from_pattern` | nothing reads them |
| `allow_double_counting: false` | a course can still meet two requirements; `validate` warns. To keep the courses of other requirements out of a pool, use `constraints: {exclude_used: true}`, which is applied |
| `strict_corequisites` | the schedules do not force the same term |

**Inside a course list:**

| Written | Means |
|---|---|
| `CS101` | that course |
| `[CHEM111, CHEM112]` | a bundle — all of them, together |
| `{MATH156, MATH160}` | interchangeable courses — any one. In an `all` list, plans use the first |
| `{[CHEM111, CHEM112], CHEM107}` | a choice of groups — the bundle, or CHEM107. Works only in `all` lists. It is read as a `one_of`, and a converted or trimmed copy is written that way |
| `CS:300+`, `MATH:300-499`, `*:100+` | a pattern, in a `select` pool |

**Prerequisite expressions** (`prerequisites_raw`) use `&` (and), `|` (or), parentheses,
and a `[GRADE]` suffix for a minimum grade (`ICS111[B]`). Brackets on their own are a bundle,
as in a course list: `[CHEM111, CHEM111L]` is both. `&` binds tighter than `|`. In
unified JSON the same expression is a tree: `{"and": [...]}` / `{"or": [...]}`, a bare
string being one course.

**Other course fields** include `corequisites`, `strict_corequisites` (must be taken in the
same term), `cross_listed_as`, `typically_offered`, `gen_ed_attributes` and `grade_minimum`.

### Free electives that fill to the total (`fills_to_total`)

Many degrees end with a block like "free electives to reach 120 credits". Written as a
fixed amount, it gives too many credits to a plan whose other courses already have more:

```yaml
  free_electives:
    name: "Unrestricted Electives"
    type: select
    category: elective
    from:
      include: ["*:*"]
    credits: 20
    fills_to_total: true   # size per plan, up to 20, to reach total_credits
```

With `fills_to_total: true` the block is sized for each plan: just enough to reach
`total_credits`, and never more than `credits`. A plan that already reaches the total takes
none of it. A plan that is still short after all 20 is topped up with generic
[placeholder courses](#placeholder-courses).

**You rarely set it by hand.** `degree convert` sets it on blocks it recognises and prints
which ones (`• fills_to_total set on: free_electives`). It is cautious, because marking a
real requirement by mistake would leave out credits a student needs. It marks a block only
when the block is:

- a `select` of `credits` from the pool of every course, `*:*`
- not `gen_ed`, `major` or `supporting`
- not a mixed block such as "Foreign Language and Free Electives"
- named for electives or credits, not a program ("Jewish Studies", "Second Discipline")
- described as reaching the **degree** total — graduation, the degree, or `total_credits`
  itself, not "to reach 21 credits" or "the 80-credit option total" — or named as free /
  unrestricted electives

**Correcting it.** Set `true` or `false` yourself and conversion never changes it. Leave it
out and conversion decides; a block it does not recognise stays undecided and counts as
stated ([`undecided_elective_blocks`](requirement-metrics.md#shares) lists them). To
settle one, set `true` if it is there only to reach the total, and `false` if it must be
taken in full, such as "Electives (14 hours, advisor-approved)".

The flag changes only how that block is sized. The same plans are analyzed with or without
it.

### Placeholder courses

Where a plan needs credits that no specific course supplies, it uses a **placeholder**: a
made-up course that stands for an elective. A block such as `credits: 20` from `*:*` becomes
`FE01`, `FE02`, and so on: the first letters of the requirement's id (`free_electives`) and
a number. Two requirements with the same letters share one numbering. Courses that top a
plan up to `total_credits` are `ELEC001`, `ELEC002`, and so on. The end of the name says how
many credits it stands for:

| name | credits |
|---|---|
| `FE03`, `ELEC001` | 3 — a full placeholder |
| `FE07S`, `ELEC002S` | 2 |
| `FE05S1`, `ELEC004S0.5`, `FE01S100` | what follows the `S`: 1, 0.5, 100 |

So 20 credits are `FE01` to `FE06` and `FE07S`, and 10 are `FE01` to `FE03` and `FE04S1`. The
last one takes what is left, a part of a credit too, so that filler never takes a plan past its total.

A full placeholder is about the size of the school's courses. It stands for 3 credits where the median
course of the document carries 2 to 5, and otherwise for as much as that course: 100 units, 12, or 1
at a school that counts courses. Terms are filled by the same measure: 5 usual courses each, so 15
credits at most schools, over 8 semesters, or 12 quarters where `system_type` is `quarter`. A plan
that does not fit takes more terms.

Only an `S` after the number counts: `NS04` is a 3-credit placeholder for natural sciences,
number 4.

**Each placeholder counts as one course in the metrics**, with a complexity of 1.

### Gen-ed attributes

A course's `gen_ed_attributes` (`["AUCC-1A", "GT-CO2"]`) name the general-education
requirements it satisfies. A `gen_ed` requirement with that attribute in its name, such as
"Natural Science (DP)", then needs only what is left: a 3-credit major course with `DP`
leaves 5 of 8 credits to take. A requirement of type `all` names its courses, so it always
takes them.

## Configuration

`[degree_analysis]` and `[audit]` in the configuration set the defaults these commands
use; see [docs/config.md](config.md).

## Troubleshooting

- **A parse error.** The message names the line. In YAML, check indentation (spaces, not
  tabs) and quote strings that contain `:`, `{` or `[`.
- **The degree states too many credits.** The total and all the requirements may state 20,000
  credits together, far more than any degree. Look for an extra digit in `total_credits` or a
  requirement's `credits`.
- **The prerequisites ask for too many courses in a row.** 500 is the most, and real degrees have
  13 or fewer. Look for a converter that made each course need the one before it in a list.
- **A course does not exist.** Every course a requirement or prerequisite names must be
  under `courses:`. `validate` names each one.
- **A prerequisite loop.** `validate` reports one that no alternative avoids as an error.
  `analyze` breaks a loop to go on, and `nuanalytics -v degree analyze …` says which
  prerequisite it ignored.
- **There are far too many plans.** Fix some choices with `--include`, or accept a sample and
  raise `--max-plans` for steadier figures.

## See also

- [MCP server](mcp.md) — the same operations as tools for a model
- [Config command](config.md)
- [Planner command](planner.md) — analyzing a fixed curriculum CSV
