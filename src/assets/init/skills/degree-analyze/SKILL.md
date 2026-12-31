---
name: degree-analyze
description: Analyze a NuAnalytics degree, computing its plans, complexity and delay metrics, and explain the results, render its report or plan graphs, or compare degrees. Use when asked for a degree's metrics, how hard or long a program is, a report or graph, or how two degrees compare.
allowed-tools: mcp__nuanalytics__analyze_degree mcp__nuanalytics__get_course_detail mcp__nuanalytics__compare_degrees mcp__nuanalytics__list_sample_degrees mcp__nuanalytics__validate_degree
---

# Degree analyze

**Goal:** a degree's metrics, explained in terms of which courses drive them.

**Where files go:** reports go in `reports/`, graphs in `reports/graphs/`.

## Tools

- `analyze_degree(path=…)` enumerates the degree's plans now and returns JSON. It
  **writes nothing**.
- `get_course_detail(path=…, course_id=…)` shows one course's metrics and the term it
  lands in, in each selected plan. Use it to explain why a metric is high.
- `render_degree_report(path=…, output_dir="reports/")` writes the HTML report. Its charts show
  what the requirements leave to choose and which electives need a course from elsewhere, so it
  is the file to give someone who reviews the program. `include_demographics=true` adds who
  graduates from it, when the database is there; pass `demographics_unitid` for a degree without
  a `unitid`.
  `render_plan_graph(path=…, plan_category="shortest", output_path="reports/graphs/…")`
  writes one plan's graph, to an `.html` file. Both refuse to replace a file unless
  `overwrite=true`.
- `compare_degrees(sources=[{degree: …}, {path: …}])` compares degrees side by side.
- `list_sample_degrees` lists bundled degrees to try things on (`degree="sample:csu"`).

## What the numbers mean

- **Complexity** is structural complexity: each course's *delay* (the longest
  prerequisite chain through it) plus its *blocking* (how many courses depend on it),
  summed over the plan. Each figure is a five-number summary across the plans
  enumerated.
- **Every metric has a median and a mean.** Say which one you quote. In a run stored before 0.9
  (`analyzer_version`), credits, chain length, and the delay, blocking and centrality of a single
  course have the mean as `median`: call those a mean, and do not quote their `q1` and `q3`.
- **`cv`**, the coefficient of variation, is the standard deviation over the mean: how much a
  student's choices change the figure. Unlike `std_dev` it compares between degrees. For
  complexity, near 0 means every path is about as hard, and higher that the choice of courses
  matters. Say how many plans it is over (`plans_analyzed`), and compare only runs with the
  same sampling. Null for a single plan.
- **`blocking_share`** says why a degree is hard: the part of its complexity that comes from
  courses holding up others, and not from long sequences. Compare it between degrees of
  similar complexity. `highest_blocking_course` is the course that holds up the most others in
  the most plans: in `plans` of them, `blocking` on average. Say in how many, since students
  who choose another path have another one. `total_delay` adds up the delay of all courses;
  `longest_delay` is the longest single chain. All of these are null for a run stored before
  0.9.
- **Plans differ only in their `major` and `elective` choices.** `supporting` and `gen_ed`
  requirements use one fixed choice in every plan. Say so when a user asks about every
  path a student could take.
- **`is_full_population`** says whether every one of those plans was seen. When it is false,
  the figures describe a sample. `was_truncated` and `time_limit_reached` say why.
  `seed_used` reproduces the sample; pass it back as `random_seed`.
- `selected_plans` holds the shortest and longest plans plus random samples, each with a
  term-by-term schedule.
- **`document_metrics`** come from the requirements, not the plans, so no sample or cap
  changes them. They depend on how the degree was written down, so compare degrees that
  were written the same way, and not a trimmed one (`variant="trimmed"`) with a full one.
  - *How much can a student choose?* `elective_share`: credits from a list of at least five
    options (`pool_credits`) or an open slot (`open_credits`). Give `major_elective_share`
    with it, the same within the requirements tagged `major` or `supporting`, since general
    education is often alike across a school's programs.
  - *How much is fixed?* `fixed_credits` leave no choice. `either_or_credits` are a small one:
    "MATH 156 or 160", or one of a few paths.
  - *Is there room for a minor?* `free_elective_share`: what any course can fill, outside
    general education and the major. Null means the document does not say, not that there is
    none. Slots in `undecided_elective_blocks` count as stated and may be the wrong size. A
    minor offered inside the major is not in it, so look at the requirements too.
  - *How many ways are there to fill the major?* `nominal_choice_ways` and
    `nominal_choice_bits`, its base-2 logarithm. Say both, rounded: "about 64 million ways
    (25.9 bits)". Compare degrees by the bits; one more is twice the ways.
    `nominal_choice_by_requirement` says where the choice comes from, best told in ways ("66
    ways"). It is an estimate: prerequisites are not checked, and `major_open_credits` are left
    out. A requirement in `short_pools` lists fewer courses than it asks for and counts as one
    way. Look at it before you say why: options may be missing, or one course is taken
    several times.
  - *How much of that can a student use?* `effective_choice_ways` and
    `effective_choice_bits`: the ways in which every prerequisite is already in the major.
    `usable_choice_share` is their part of the ways on paper, "9.5% of them". Say "about" and
    give `effective_choice_error_bits` when `effective_choice_method` is `sampled`. Null means
    it was too much to work out, not that nothing works.
  - *Does every student need an extra course?* When `courses_to_add` is more than 0, they do,
    at least that many, and the count is of the ways that need no more. Say so with the count.
    `needs_set_aside` has the required courses that need them (`outside` names a course further
    on), and `incomplete_requirements` the requirements that no choice fills without one. Where
    `outside_degree` is false, look at the document first: it is often a mistake there.
  - *Which electives look available and are not?* `usable_options`: for each requirement how
    many options work with `every`, `some` or `no` other choices, and in `limited` what each of
    the last two `needs` and `because` of what it fails: `outside_degree` (it needs a course the
    program offers nowhere, one or more of `outside`), `other_choice` (it needs another choice),
    `not_together` (it competes with what it needs for the same pick) or `leaves_out_needed`
    (with it, another course of the major lacks what that needs). `effective_choice_cut` means
    these lists are not complete.
  - *How do two degrees differ?* `credit_composition`: `major_required`, `major_elective`,
    `other_elective`, `other_required` and `not_modeled`, which add up to 1. More than a
    credit or two of `not_modeled` means the document leaves something out, often some of the
    free electives; say so.
  - *Is the document complete enough to compare?* `prerequisite_share`: the part of the courses
    with a prerequisite recorded. Below 0.15 complexity is close to a count of courses, so do
    not compare it with other degrees; `compare_degrees` says so in `warnings`. It describes
    the document and not the degree.
  - `elective_min_options` changes how many options a list needs to count as elective. Try
    another value to see how much of a figure rests on the usual five.
- **Placeholders:** `FE01`, `ELEC001` and similar courses stand in for electives no
  specific course was chosen for. They are not real courses; say so when one shows up
  in a schedule.
- `tool_followups` suggests the next call, such as a steadier `max_plans` for a large
  degree.

## What you would otherwise get wrong

- **A file is analyzed fresh; a stored program is not.** Given a file, content or a
  sample, `analyze_degree` enumerates plans now. Given a stored program's `program_key`,
  it reads the stored run instead, and `max_plans` and the other run settings are
  refused unless `fresh=true` (the stored-programs skill).
- **A curriculum CSV** (`plans/*.csv`, the CurricularAnalytics.org format) is not a
  degree file. Run `nuanalytics planner plans/<file>.csv` in the shell. `--no-report`
  gives metrics only, and `--term-credits` changes the term load.
- **Validate before analyzing.** An invalid degree gives metrics that mean nothing.

## Done when

- The metrics are reported with whether they cover the whole population, and the seed
  when they don't.
- The courses that drive complexity or delay are named, with the reason.
- The paths of any files written are given.
