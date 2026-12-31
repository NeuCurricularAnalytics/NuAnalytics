# Degree Command

`nuanalytics degree` works with degree programs: the requirements, the courses and their
prerequisites, written in YAML or the unified JSON format. It validates and audits them,
analyzes the plans their major and elective choices allow, and converts and trims them.

- [Analyze](#analyze-analyze): plans, metrics and a report, and
  [what the requirements leave open](#what-the-requirements-leave-open)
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
sample of that size is analyzed instead, less the plans that turn out to have the same courses. A `one_of` requirement (choose one of several
options) can have one option with a few combinations beside another with millions, and a
random sample would miss the small one. So each option is guaranteed a tenth of what an even
split would give it, or all its combinations if it has fewer.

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
also takes CS2800.

### What the requirements leave open

Some figures come from the degree's requirements alone, not from its plans, so they do not
depend on `--max-plans` or the seed. `analyze` prints the main ones and writes them all to
the report JSON, under `analysis.metrics.document_metrics`. Over MCP they are
`document_metrics` in `analyze_degree` and `compare_degrees`.

| Field | Meaning |
|---|---|
| `elective_share` | the part of the degree's credits a student chooses from a pool or an open slot: `pool_credits` plus `open_credits`, over the stated total. When the requirements add up to more than the total, over what they add up to. Null when there are no credits at all |
| `major_elective_share` | the same within the major: `major_elective_credits` over `major_credits`. Null when the major has no credits, as when no requirement is tagged for it |
| `major_elective_credits` | credits of the major chosen from a pool or an open slot |
| `major_credits` | credits of the requirements whose `category` is `major` or `supporting`, with everything inside them: what a `one_of` holds takes the category of the `one_of` |
| `free_elective_share` | the part of the degree any course can fill, outside general education and the major. It is the room for a minor, a second major or transfer credit: `free_elective_credits` over the same total as `elective_share` |
| `free_elective_credits` | credits of the open slots whose `category` is `elective`. One inside a `one_of` is not counted, as only some students have it. Null when there is no such slot and the requirements fall short of the stated total, or none is stated: the document leaves something out, and it may be this |
| `undecided_elective_blocks` | ids of the free-elective slots that do not say whether they fill the total. Their credits count as stated, which may be more or fewer than the degree needs. [Set `fills_to_total`](#free-electives-that-fill-to-the-total-fills_to_total) on each, and if credits are also not modeled, raise its `credits` to what the catalog gives |
| `credit_composition` | the whole degree in five parts that add up to 1, [below](#the-composition). Null when there are no credits |
| `fixed_credits` | credits with nothing to choose |
| `either_or_credits` | credits of a small choice: a `select` from fewer than `elective_min_options` options, such as "MATH 156 or MATH 160", a `{A, B}` in an `all`, and everything the options of a `one_of` fix |
| `pool_credits` | credits chosen from a list of at least `elective_min_options` options |
| `open_credits` | credits any course can fill (`*:*`, or a requirement met outside the program), general education included |
| `laid_out_credits` | all the requirements' credits: the four kinds above added up |
| `stated_credits` | the degree's `total_credits` |
| `elective_min_options` | the fewest options that made a pool, 5 unless you change it |
| `nominal_choice_ways` | the number of ways to fill the major, 1 when it leaves nothing to choose ([how it is counted](#how-many-ways-to-fill-the-major)). Null when no requirement is tagged for the major, or the number is too large to write |
| `nominal_choice_bits` | the same on a base-2 logarithm: each bit doubles the ways |
| `nominal_choice_by_requirement` | the major's requirements that leave a choice, the widest first, each with its `id`, `name`, `ways` and `bits`. Not in `compare_degrees` |
| `major_open_credits` | credits of the major any course can fill. Their choice cannot be counted, so the ways leave it out |
| `prerequisite_share` | the part of the courses under `courses` that have a prerequisite recorded, with `courses_with_prerequisites` and `courses_defined`. It says how complete the document is, not what the degree is like ([the audit](#audit-audit) warns when it is low). Null when no courses are defined |
| `short_pools` | ids of the major's requirements whose list has fewer options than it asks for: the document leaves options out, or one course is taken more than once, such as a seminar taken six times |
| `effective_choice_ways` | the ways to fill the major in which every course has its prerequisites, so that no course has to be added ([how it is counted](#how-many-of-them-need-no-extra-course)). Where there is none, the ways that need the fewest extra courses. Null when it could not be worked out |
| `effective_choice_bits` | the same on a base-2 logarithm |
| `effective_choice_method` | `exact`, or `sampled` for a major too large to count |
| `effective_choice_error_bits` | the 95% margin of a sampled value, in bits. Left out of an exact one |
| `usable_choice_share` | `effective_choice_ways` over `nominal_choice_ways` |
| `courses_to_add` | the fewest extra courses any of the ways needs, 0 for most degrees. `effective_choice_ways` counts the ways that need no more |
| `needs_set_aside` | which required courses need them, [below](#extra-courses-that-every-way-needs) |
| `incomplete_requirements` | ids of the requirements that cannot be filled without one |
| `usable_options` | for each requirement of the major that leaves a choice, which of its options can be used, [below](#which-options-can-be-used). Not in `compare_degrees` |
| `effective_choice_cut` | `true` when something is missing from the last three lists, because it would take too much work or text. Left out otherwise |

An either/or is a choice, but one that rarely lets a student shape the degree, so it is
counted apart from the electives. `--elective-min-options` moves the line between them.

Which one to look at:

- **How much can a student choose?** `elective_share`, and `major_elective_share` beside it.
  General education and free electives are often the same for every program at a school, so
  the whole-degree share can hide how its programs differ, and the major's shows it.
- **Is there room for a minor?** `free_elective_share`. Two degrees with the same elective
  share can differ here: one spends it on general education, the other leaves it open. A
  minor offered as an option inside the major is not in this figure; look for it in the
  requirements.
- **How many different majors can a student make of it?** `nominal_choice_ways` for one
  degree, and `nominal_choice_bits` to compare several. The shares say how many credits are
  chosen, this how much there is to choose from. `effective_choice_ways` is what is left when
  the prerequisites have to fit in the major too.
- **Which electives look available and are not?** `usable_options`.
- **How do two degrees differ at a glance?** `credit_composition`.

Compare schools by the shares and not the credits, since a quarter credit is smaller than a
semester one.

#### The composition

Each part is a share of the same total as `elective_share`. The major here is every
requirement tagged `major` or `supporting`. Everything else is "other", requirements with no
category included, so if `major_credits` is 0 these parts say nothing about the major.

| Part | Credits |
|---|---|
| `major_required` | the major's fixed and either/or credits |
| `major_elective` | the major's credits from pools and open slots |
| `other_elective` | the same for the rest: general education and free electives |
| `other_required` | fixed and either/or credits of the rest |
| `not_modeled` | credits the degree states and its requirements do not lay out. A credit or two can come from counting a choice at its smallest or its median. More means the document leaves something out, and the other parts are not the whole degree: check the free electives first, then for a missing requirement. Always 0 when no total is stated |

`major_elective` and `major_elective_share` count the same credits: the first as a part of
the degree, the second as a part of the major.

#### How many ways to fill the major

Picking 1 of 2 courses and then 2 of 10 can be done in 2 × 45 = 90 ways. Ways multiply, so a
whole major easily reaches millions, and one very open major would swamp any average.
`nominal_choice_bits` is the base-2 logarithm of the ways: 90 ways are 6.49 bits, and one bit
more is twice as many ways. Bits add up over the requirements, so
`nominal_choice_by_requirement` shows where a major's choice comes from. For one requirement
the ways are easier to read ("66 ways"); for a whole major give both, "about 64 million ways
(25.9 bits)", and compare majors by the bits.

| Requirement | Ways |
|---|---|
| `all` | 1, times the number of courses in each `{A, B}` |
| `select` | the ways to pick that many of its options |
| `select` with `groups` | the ways to pick that many options with at least `per_group` from each of `groups_required` groups |
| `one_of` | the ways inside each option, added up |
| an open slot | not counted. Its credits are in `major_open_credits` |

- Only requirements tagged `major` or `supporting` count, with everything inside them.
- In a list, a bundle `[A, B]` and a choice `{A, B}` are one option each.
- A `select` that states only credits takes as many options as reach them at the median
  option, to the nearest whole number: 7 credits from 3-credit courses are 2 courses.
- A list with fewer options than it asks for counts as one way and is in `short_pools`.

The number is an estimate, and can be off in both directions:

- Too high: a course in two lists counts in both, `constraints` such as a minimum of
  upper-division credits are not applied, and nothing checks that a chosen course's
  prerequisites are in the plan, which is what `effective_choice_ways` does.
- Too low: credits in `major_open_credits` are left out, a list in `short_pools` counts as one
  way, and a `select` by credits takes one number of courses even where its options differ in
  size.

It is not the number of plans `analyze` reports. Those vary the free electives too, keep the
supporting requirements fixed, and look at a limited number of selections from one list.

#### How many of them need no extra course

A list of electives often names courses whose prerequisites the program does not include, or
that only some of the earlier choices lead to. Say a student picks one course from each of A
(3 courses), B (4) and C (5), and one course in B needs A1, another needs A2, and one in C
needs A3. Of the 60 ways, 34 have every prerequisite in them: 12 with A1, 12 with A2 and 10
with A3. The other 26 cost an extra course. So `nominal_choice_ways` is 60,
`effective_choice_ways` 34 and `usable_choice_share` 0.57.

A way to fill the major is counted when each course in it, and each course every student
takes, has its prerequisites and corequisites among:

- the courses of that way, another pick from the same list included;
- the courses every student takes: those of the `all` requirements, and of any list with nothing
  to choose;
- the options of the other requirements, such as general education, as many as a student can
  take together with what those need. Slots any course can fill, such as free electives, are
  not used, since that would spend a free choice.

A course that is interchangeable with a prerequisite (`{MATH156, MATH160}` anywhere in the
requirements) meets it; one that is only `cross_listed_as` it does not. A prerequisite that no
requirement offers is outside the degree, whether the document defines the course or not. A
path of a `one_of` outside the major counts only with all the courses it names, and what those
need.

The count is exact for nearly every degree. For the largest majors it is `sampled`, from random
ways with a fixed seed, so a degree always gives the same value. Its margin is in
`effective_choice_error_bits`: 0.1 bits is 7% of the ways. A few majors are too large for that
as well, and are null.

#### Extra courses that every way needs

In some degrees no way is complete: a required course needs one that the degree does not
offer, or every option of a requirement does. Then `effective_choice_ways` counts the ways
that need the fewest extra courses, and `courses_to_add` says how many that is.

- An extra course is counted once, however many courses need it. If a required course needs
  MATH118, which no requirement offers, every student adds it, and an elective that needs
  MATH118 costs nothing more.
- A way that needs more than the fewest does not count. If MATH156 needs one placement course
  and MATH160 needs two, the ways with MATH156 count and those with MATH160 do not.
- What an extra course needs itself is not looked at.
- An extra course can be one the degree offers, where a way has no room for it. An option that
  needs the same course is then `some` below, and not `every`.

`needs_set_aside` lists the required courses that need one: the course (`of`), what it `needs`
(all of the list) and `outside_degree`. When that is false the degree does offer what is needed,
but not every way that counts has it: a required course whose two corequisites are the two
options of one pick, for example. This is worth a look, since it is often a mistake in the
document. Where what is offered needs a course from outside in turn, `outside` names those that
would do. A course that lacks something of both kinds is listed twice.

`incomplete_requirements` names the requirements with a choice that no choice fills with all
they need. When neither list has anything, most often two or more requirements each need
another option of the same pick.

#### Which options can be used

For each requirement that leaves a choice, `usable_options` counts the options by how they
work with what else a student can choose:

| Field | Options |
|---|---|
| `every` | that have what they need whatever else is chosen, not counting the extra courses that [every way needs](#extra-courses-that-every-way-needs) |
| `some` | that are in some of the ways `effective_choice_ways` counts |
| `no` | that are in none of them |

`limited` lists each `option` of the last two, with `works` (`some` or `no`). `needs` is what it needs that not every student
has, such as `MATH256 \| MATH261` (either will do; `&` is both). An alternative that cannot
be had without a course from outside is left out where another can. `because` says why the option does not
always work:

| `because` | Meaning |
|---|---|
| `other_choice` | it needs a course that a student has only with the right choices elsewhere |
| `outside_degree` | it needs a course that no requirement offers, itself or by way of a course it needs. `outside` lists the courses that would do, one or more of them |
| `not_together` | it cannot be taken together with all it needs: with one pick from a list, CS456 does not work if it needs CS356 from the same list. Or its requirement has no room for it, because its groups take every pick |
| `leaves_out_needed` | with it, another course lacks what that needs, most often because it, or what it needs, takes the place of a course the rest of the major needs |

For example, STAT342 needs STAT341, which is in the same list and needs STAT158, which is
nowhere in the degree: `needs` is `STAT341`, `because` is `outside_degree`, and `outside` is
`STAT158`. An option that is `some` and `outside_degree` is in a degree where every way needs
an extra course, and this is one that may be paid for.

For a `one_of` the options are its paths, and `needs` is what the courses a path names need.
Courses to choose inside a path are not judged one by one, so a path can be `every` while few ways
through it are usable. `effective_choice_ways` does count them.

#### How credits are counted

- `all`: its courses added up. A choice such as `{A, B}` counts the smaller of the two.
- `select`: the credits it states. If it states none, the number of courses it takes times
  the median credits of its options. A bundle `[A, B]` is one option.
- an open slot that states no credits: 3 a course, or 1 in a degree that counts courses
  instead of credits.
- `one_of`: the median over its options, worked out separately for each kind of credit. Where
  the options are of different kinds, that can come to less than any one of them.
- free electives marked [`fills_to_total`](#free-electives-that-fill-to-the-total-fills_to_total):
  what is needed to reach the total, and never more than they state. Inside a `one_of` the
  mark has no effect.

These figures depend on how the degree was written down:

- They follow the categories. A technical-elective requirement tagged `elective` counts
  outside the major.
- A list of four options counts as either/or and a list of five as elective. With the
  constraint `exclude_used: true`, courses the degree already requires are not options, so a
  list can be shorter than it looks.
- A list given only as `*:*` counts as open.
- Only courses defined under `courses` are options. A list of ten with three defined counts
  as three, and a pattern such as `CS:5000+` with no 5000-level course defined has none, so
  its credits count as fixed. Add the courses.

### Options

| Option | Meaning | Default |
|---|---|---|
| `--max-plans <N>` | The most plans to analyze. A degree with more is [sampled](#which-plans) | 1000 (config) |
| `--sample-plans <N>` | Random plans to export in full | 5 (config) |
| `--calc-strategy <S>` | `median` or `mean`, recorded in the run's parameters only — the statistics always include both | `median` |
| `--sampling-strategy <S>` | Which plans to take when there are too many: `shuffled` (a random sample) or `sequential` (the first ones, which favours the options listed first). `stratified` is accepted but behaves as `shuffled` | `shuffled` |
| `--elective-min-options <N>` | Options a requirement must offer for its credits to count as elective ([above](#what-the-requirements-leave-open)) | 5 (config) |
| `--full-run` | Analyze plans with identical course sets too | off |
| `--include <COURSES>` | Courses every plan must contain (comma-separated) | none |
| `--target-course <COURSE>` | Report where one course lands across the plans, as JSON on stdout | none |
| `--metrics-out <PATH>` | With `--target-course`, also write the report JSON here | none |
| `--no-report` | Skip the HTML report | off |
| `--include-demographics[=UNITID]` | Add [who graduates from the program](#graduates) to the HTML report. Needs the database | off |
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
that an included course satisfies is locked to it; the others stay open. A course the document does
not define is taken as a placeholder of 3 credits, and the command names it:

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
each file's own output. The [requirement figures](#what-the-requirements-leave-open) are then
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
2. an exact `degree_id` (e.g. `neu-khoury-bscs-boston`);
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
  Complexity: median 208.0, range 153.0-394.0, coefficient of variation 17.4%
  Longest Delay: median 6.0, range 5.0-10.0, coefficient of variation 17.2%
  Blocking share of complexity: median 38.5%, range 34.6%-43.8%; MATH127 holds up the most in 92 of 200 plans, 20.4 courses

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

The **coefficient of variation** is the standard deviation over the mean. It says how much a
student's choices change the difficulty of the degree. The standard deviation alone grows with
complexity, so it does not compare between programs; this does. Near 0%, every path is about
as complex as the others. The higher it is, the more the choice of courses matters, and advice
about them. It says nothing of how many choices there are: many options that are equally
complex leave it near 0%, which is what
[nominal choice](#how-many-ways-to-fill-the-major) is for. Choices among `supporting` courses,
such as two calculus sequences, do not count, since
[plans do not vary them](#which-plans). It is left out for a single plan. The report JSON has
it as `cv`, a part of 1, under `complexity`, `delay` and `credits`, and so has the school
report of `--school`. Compare only degrees analyzed with the same `--sampling-strategy`: the
first 1,000 plans of a large degree (`sequential`) are more alike than 1,000 drawn from all.

The **blocking share of complexity** says why a degree is hard. Complexity adds up two things
over all courses: delay, for courses that sit on long sequences, and blocking, for courses
that hold up later ones. Three courses in a row (A, then B, then C) and two courses that are
both required by two others have the same complexity, 12. In the row 25% of it is blocking, and
with the two gates 33%. The share is worked out for each plan and then summarized. The line
also names the course that is most often the one that holds up the most others of its plan: in
how many plans it is, and how many it holds up in those on average.

It does not tell every structure apart: a row of five courses and one course that four others
need have the same share. Read it with the totals and the longest delay. In the report JSON,
`total_delay` and `total_blocking` are the delay and the blocking of a plan's courses added up.
`total_delay` is not the longest delay (`delay`), which is that of the longest single chain.
They are there for each selected plan too, with the course that holds up the most in it
(`highest_blocking_course`), and in the school report for each program. A run stored before 0.9
has none of these: `analyze_degree` gives null for them, and `db query metrics` leaves them out.
The plans of a stored run never have them.

With `-v` (`nuanalytics -v degree analyze …`) it also shows loading, any prerequisite cycle
it had to break, plan generation, the selected plans and a check of the shortest plan:

```
✓ Loaded degree: BS Bachelor of Science in Computer Science - Computer Science Concentration
  Courses: 145
  Requirements: 21
⚠ Detected 1 circular prerequisite(s), breaking cycles...
  Removed edge: CS163 → CS152

Plan Generation:
  Estimated total plans: 19750308480
  Variable requirements: 7
  ⚠ Will cap at 200 plans (use --max-plans to adjust)

Selected Plans:
  Shortest: 8 terms
  Longest: 10 terms
  Calc-Ready: N/A
  Random Samples: 5
```

Files written, for a degree whose id is `csu-cs-bscs-general`:

| Where | File |
|---|---|
| metrics directory | `csu-cs-bscs-general_report.json` — the full analysis: degree, statistics, selected plans |
| | `csu-cs-bscs-general_summary.jsonl` — one summary line |
| | `index.csv` — one row per degree, for a batch |
| | `plans/csu-cs-bscs-general/shortest.csv`, `longest.csv`, `random-sample-N.csv`, and `calc-ready-shortest.csv` when there is one |
| reports directory | `csu-cs-bscs-general-analysis.html` |

#### The HTML report

One page that needs no network, to open or to print. It has, in this order:

- **Degree Statistics**: the plans analyzed, complexity, longest delay and credits, and from the
  requirements the elective share and the choice in the major.
- **Choice and Credits**: charts of [what the requirements leave
  open](#what-the-requirements-leave-open). They are made from the degree itself, so the report of
  a stored program has them too.
- **Metric Distributions**: charts about the plans.
- **Graduates**, when asked for: [who completes the program](#graduates).
- **Per-Course Statistics**: a table to sort.
- **Plans**: each selected plan's schedule and curriculum graph.

The title of a chart states its result. Point at a part of it for the exact figure. Most charts
have a table that opens below them, and on paper every table is open.

| Chart | Shows |
|---|---|
| How the degree divides | [The composition](#the-composition): what the major requires and leaves to choose, and the same for the rest. An empty part with a dashed edge, "Not modeled", is credits the degree states and no requirement has |
| Elective share | Credits from pools, open credits, and the rest, from 0% to 100% of the degree and of the major. Each bar is divided by its own total, which is written after it. When 5% or more of the credits are not modeled the share is called "at least" that much, since some of them could be elective |
| Credits by requirement | Every requirement with its credits, by [kind](#what-the-requirements-leave-open): fixed, either/or, pool and open. It shows where the shares above come from. A remark says when a requirement lists no more courses than are to be taken, so that a choice counts as fixed, and when free electives are stated larger than the degree needs. With more than 25 requirements the table is closed at first |
| Free electives | Everything else in the degree, then the free electives, up to the credits to graduate, a dashed line. Where more free electives are stated than the degree needs, a second bar shows that. When the rest passes the line there is no room for them; by one or two credits that can come from how choices are counted. Without free electives and with nothing missing it is a sentence |
| Choice in the major | [The number of ways](#how-many-ways-to-fill-the-major) to fill each requirement of the major that leaves a choice, the widest first. The bars are bits, which add up to the total. The metric is nominal choice |
| Usable choice | [How many of those ways need no extra course](#how-many-of-them-need-no-extra-course), and for each requirement how many of its options always work, sometimes work and never do. Open the list below it for each option that does not always work and what it needs, which helps in advising and in a review of the catalog. Where every way needs an extra course, it names the courses that a required one needs, and the requirements that no option fills without one. The metric is effective choice |
| Which figure changes most | Complexity, longest delay and credits, each by the difference of the plans from its mean, as box plots on their side. The [coefficient of variation](#output) is after each. Of credits only the range, the mean and the standard deviation are kept, so they have no box. The `median`, `q1` and `q3` of `credits` and `avg_chain_length` in the report JSON are made from those two, so do not report them as a median or quartiles |
| Delay and blocking | The complexity of each selected plan in its two parts, with the blocking share. A stored run does not keep them for its plans, so its report says so in place of the chart |

##### Graduates

`--include-demographics` adds a section on who completes the program, compared with the school's
graduates of the same award level in every field. The numbers are the IPEDS completions in the
[database](database/ipeds-data.md). They are first majors: how many students took the field as a
second major is said, and not counted. Without the option a report needs no database, and the
same degree always gives the same report.

```bash
nuanalytics degree analyze degree.yaml --include-demographics          # the degree's own school
nuanalytics degree analyze degree.yaml --include-demographics=126818   # the school with this code
nuanalytics db report --school 126818 --include-demographics           # a stored program
```

- **The school** is the degree's `unitid`, its IPEDS code. Give the code for a degree that has none,
  or to look at another school: without either, the command stops and writes no report. It needs the `=` sign: after a space it would be read as a file.
  With several files it is for all of them. `nuanalytics db query schools --name "colorado state"`
  finds a code.
- **The CIP code** is the one confirmed for the program in each year, where there is one: the
  program is looked up by its id at that school. Otherwise it is the one the degree's file states.
  Where the file states none, or the graduates are those of another school, it is the one stored
  with the program.
- **IPEDS counts by CIP code and award level**, not by concentration, so the section names the
  other programs of the school that the database has under the same code. A concentration has the
  numbers of its major.
- **A small program** has no result in its charts' titles. With fewer than ten graduates, one more
  or less changes every share.
- **Without numbers** the report is written all the same, and the section says why: a minor, a
  school outside the United States, a degree type of no single award level (record it with
  `db cip set --award-level`), or no graduates under the CIP code.
- **That code is often a guess.** When it has no graduates, or none in the newest year, the section
  names the codes of the same field that do have some there. Record the right one with
  [`db cip set`](design/CLI.md). The program can also be too new to have graduates.

| Chart | Shows |
|---|---|
| The field and the school | A dot for each group's share of the field and one for its share of the school, in the newest year. The table below it has the counts of every year on file |
| Women's representation by year | The [normalized percentage of women](design/CLI.md#db-query): 50% where women are as common in the field as in the school. It is an index and not a share, so it can pass 100%. A year in which fewer than 10 women would be expected at the school's rate has a hollow point, since one more or less changes it a lot. Where the program is counted under another CIP code, the line ends and starts again |
| Representation by group | Each racial and ethnic group's share of the field over its share of the school, in the newest year: 1.0 is as in the school. The underrepresented groups together (URM) come first, and the groups they add up below. A hollow dot is a group with fewer than 10 graduates expected, where a 0 is no finding. A ratio above 2 is an arrow at the edge |
| Uptake by year | Of all women who earned one of the school's degrees of this level, the part that earned it in this field, and the same for men. Unlike a share it shows growth when both groups grow. Small years and a change of CIP code are drawn as in the chart of women |

Over MCP it is `include_demographics=true` on `render_degree_report` and `render_stored_report`, with
`demographics_unitid` for the school.

#### Row names

A row is named after its requirement. Where that name only points at a list ("Select one of the
following") or is there twice, the row is named after the options: "CS250 or CS270", or "2 of CS441
and 10 others".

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
courses the audit warns, and up to 25% it adds a note. In three of four real degrees more than
half of the courses have one. A low share is a reason to check the catalog and no proof of a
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

`cip_code` and `unitid` are for the database and for [who graduates](#graduates), which also counts
at the award level of `degree_type`. The bundled samples have neither code.
`nuanalytics db query cip` and `nuanalytics db query schools` find them. In a course, `subject` is
read as well as `prefix`, and `prerequisites` as well as `prerequisites_raw`.

**Requirement types:**

- `all`: every listed course.
- `select`: `count` courses, or enough of them for a number of `credits`, from a pool. The `from` block defines
  the pool: listed `courses`, a `pattern` or several `include` patterns, minus `exclude`. Do not list
  a course and exclude it too: the plans leave it out, and the
  [figures of the requirements](#what-the-requirements-leave-open) count it.
- `one_of`: exactly one of several `options`, each with its own requirements.

A course can meet two requirements of a plan, whatever `allow_double_counting` says; `false` only makes
`validate` warn. To keep the courses of other requirements out of a pool, give the requirement
`constraints: {exclude_used: true}`.

**Categories:** each requirement has one. It also decides
[what varies between plans](#which-plans).

- `major`: required courses and electives in the major. Its choices vary.
- `elective`: free electives. Its choices vary.
- `supporting`: courses that support the major, such as math and science. Fixed.
- `gen_ed`: general-education requirements. Fixed.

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
same term; the schedules do not enforce this yet), `cross_listed_as`, `typically_offered`,
`gen_ed_attributes` and `grade_minimum`.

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
stated ([`undecided_elective_blocks`](#what-the-requirements-leave-open) lists them). To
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
| `FE05S1`, `ELEC004S1` | 1 |

So 20 credits are `FE01` to `FE06` and `FE07S`, and 10 are `FE01` to `FE03` and `FE04S1`. A
part of a credit is rounded up, so a plan is never left below its total.

Only an `S` after the number counts: `NS04` is a 3-credit placeholder for natural sciences,
number 4.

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
