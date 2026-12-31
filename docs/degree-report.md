# The Degree Report

`nuanalytics degree analyze` writes one HTML page per degree. It needs no network, to open or to
print. `nuanalytics db report` writes the same page for a stored program, and over MCP
`render_degree_report` and `render_stored_report` do. It has, in this order:

- **Degree Statistics**: the plans analyzed, complexity, longest delay and credits, and from the
  requirements the elective share and the choice in the major.
- **Choice and Credits**: charts of [the requirement metrics](requirement-metrics.md). They are
  made from the degree itself, so the report of a stored program has them too.
- **Metric Distributions**: charts about the plans.
- **Graduates**, when asked for: [who completes the program](#graduates).
- **Per-Course Statistics**: a table to sort.
- **Plans**: each selected plan's schedule and curriculum graph. The lines of the graph are the
  prerequisites that the plan's metrics used. A stored run does not keep the metrics of each course
  in a plan, so the graph of a stored program shows none.

The title of a chart states its result. Point at a part of it for the exact figure. Most charts
have a table that opens below them, and on paper every table is open.

## The charts

| Chart | Shows |
|---|---|
| How the degree divides | [The composition](requirement-metrics.md#the-composition): what the major requires and leaves to choose, and the same for the rest. An empty part with a dashed edge, "Not modeled", is credits the degree states and no requirement has |
| Elective share | Credits from pools, open credits, and the rest, from 0% to 100% of the degree and of the major. Each bar is divided by its own total, which is written after it. When 5% or more of the credits are not modeled the share is called "at least" that much, since some of them could be elective |
| Credits by requirement | Every requirement with its credits, by [kind](requirement-metrics.md#credits-by-kind). It shows where the shares above come from. A remark says when a requirement lists no more courses than are to be taken, so that a choice counts as fixed, and when free electives are stated larger than the degree needs. With more than 25 requirements the table is closed at first |
| Free electives | Everything else in the degree, then the free electives, up to the credits to graduate, a dashed line. Where more free electives are stated than the degree needs, a second bar shows that. When the rest passes the line there is no room for them; by one or two credits that can come from how choices are counted. Without free electives and with nothing missing it is a sentence |
| Choice in the major | [The number of ways](requirement-metrics.md#how-many-ways-to-fill-the-major) to fill each requirement of the major that leaves a choice, the widest first. The bars are bits, which add up to the total. The metric is nominal choice |
| Usable choice | [How many of those ways need no extra course](requirement-metrics.md#how-many-of-them-need-no-extra-course), and for each requirement how many of its options always work, sometimes work and never do. The list below it has each option that does not always work and what it needs, for advising and for a review of the catalog. Where every way needs an extra course, it names the courses that a required one needs, and the requirements that no option fills without one. The metric is effective choice |
| Which figure changes most | Complexity, longest delay and credits, each by the difference of the plans from its mean, as box plots on their side, with the [coefficient of variation](degree.md#coefficient-of-variation) of each. A run stored before 0.9 has no box for credits, since it [has no quartiles](degree.md#median-and-mean) of them |
| Delay and blocking | The complexity of each selected plan in its two parts, with the [blocking share](degree.md#blocking-share-of-complexity). A stored run does not keep them for its plans, so its report says so in place of the chart |

A row is named after its requirement. Where that name only points at a list ("Select one of the
following") or is there twice, the row is named after the options: "CS250 or CS270", or "2 of CS441
and 10 others".

## Graduates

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

Over MCP it is `include_demographics=true`, with `demographics_unitid` for the school.

- **The school** is the degree's `unitid`, its IPEDS code. Give the code for a degree that has none,
  or to look at another school. Without either, the command stops and writes no report. The code
  needs the `=` sign: after a space it would be read as a file. With several files it is for all of
  them. `nuanalytics db query schools --name "colorado state"` finds a code.
- **The CIP code** is the one [confirmed](database/setup.md#confirmed-cip-codes) for the program in
  each year, where there is one: the program is looked up by its id at that school. Otherwise it is
  the one the degree's file states. Where the file states none, or the graduates are those of another
  school, it is the one stored with the program.
- **An unconfirmed code is often a guess.** When it has no graduates, or none in the newest year, the
  section names the codes of the same field that do have some there. Record the right one with
  `db cip set`. The program can also be too new to have graduates.
- **IPEDS counts by CIP code and award level**, not by concentration, so the section names the
  other programs of the school that the database has under the same code. A concentration has the
  numbers of its major.
- **A small program** has no result in its charts' titles. With fewer than ten graduates, one more
  or less changes every share.
- **Without numbers** the report is written all the same, and the section says why: a minor, a
  school outside the United States, a degree type of no single award level (record it with
  `db cip set --award-level`), or no graduates under the CIP code.

| Chart | Shows |
|---|---|
| The field and the school | A dot for each group's share of the field and one for its share of the school, in the newest year. The table below it has the counts of every year on file |
| Women's representation by year | The [normalized percentage of women](database/reading.md#who-earns-the-degrees): 50% where women are as common in the field as in the school. It is an index and not a share, so it can pass 100%. A year in which fewer than 10 women would be expected at the school's rate has a hollow point, since one more or less changes it a lot. Where the program is counted under another CIP code, the line ends and starts again |
| Representation by group | Each racial and ethnic group's share of the field over its share of the school, in the newest year: 1.0 is as in the school. The underrepresented groups together (URM) come first, and the groups they add up below. A hollow dot is a group with fewer than 10 graduates expected, where a 0 is no finding. A ratio above 2 is an arrow at the edge |
| Uptake by year | Of all women who earned one of the school's degrees of this level, the part that earned it in this field, and the same for men. Unlike a share it shows growth when both groups grow. Small years and a change of CIP code are drawn as in the chart of women |
