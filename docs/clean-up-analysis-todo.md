# Analysis code: open work and settled decisions

For maintainers. What is still to do in the code that analyzes degrees, and the decisions that are
easy to argue again without knowing why they were made. Finished work is not listed; `git log` on
this file has it, with the measurements.

**Check a change to plan generation on the whole corpus, not only on the fixtures.** The fixtures
missed the one change of the pipeline merge that moved figures. Compare every report with the one of
the version before, count the plans too (a plan whose metrics fail is skipped without a word), and
check that every course an `all` requirement names is in every plan of its degree.

## Open work

### What the plans do not apply

[The format](degree.md#the-degree-format) lists the fields a document can state and the plans
ignore. Each moves stored figures of the degrees that use it, so each needs the corpus analyzed again:

- a pattern in `exclude`: the resolver removes only courses listed by name (3 corpus degrees have
  one that matters), while the document metrics read it;
- `strict_corequisites`: both builders of a `School` leave them out, and `TermScheduler` reads them
  from there. 73 corpus degrees have some;
- `distinct_subjects`, `min_upper_division`, `max_from_subject`, `max_from_pattern`: nothing reads
  them.

### Keys that hold a school's code

`METCS422` is CS 422. The document metrics read the prefix and number a course states
(`StatedCourse`). Plan generation, validation and trim read the key alone, so a pattern such as `CS:`
misses such courses in 16 corpus degrees, and `trim` protects none of the major in 18.

### Small defects

- The resolver orders a pool with CS, CT and DSCI courses first (`is_major_subject`), whatever the
  major is. The order decides the preferred choice, so changing it moves plans.
- The default seed comes from `DefaultHasher`, which the standard library may change with a new Rust.
  A sampled run could then draw another sample, which is why the target-course tests check only
  `earliest_term`.

## Settled decisions

- **`planner` stays apart.** It measures one fixed map and enumerates nothing. `degree analyze` and
  the MCP tools are the same analysis and share `core::degree::analysis::analyze`; what differs
  between them is the output.
- **Where the two old pipelines differed, the command line's behavior was kept**, since the stored
  corpus came from it.
- **An OR between AND groups is resolved by branch** (`plan_dag::select_or_group_branch`), and only
  for groups that have an alternative of several courses. Groups of single courses take the older
  path, because a change there moves every degree.
- **A course never stands in for its own prerequisite.** With `{CS2800, CS4820}` interchangeable and
  CS4820 needing CS2800, a plan that takes CS4820 also takes CS2800.
- **Cross-listed courses are not interchangeable.** `cross_listed_as` is validated, and the analysis
  counts them as two courses. Only `{A, B}` in a requirement makes courses stand in for each other.
- **A choice covers the groups its pool asks for** (`pool_groups.rs`). Without a `count` or `credits`
  the groups say how many courses are taken. A `count` too small for them contradicts them, and wins.
- **A full placeholder is 3 credits at schools whose usual course carries 2 to 5** (`PlaceholderSize`).
  Following a usual course of 4 exactly would move the figures of about one degree in six for little.
- **Every metric is stored with its median and its mean**, and `calc_strategy` only says which one is
  shown. A run stored before 0.9 has the mean in the place of most medians, which
  `MetricStats::has_median` tells from the numbers.
