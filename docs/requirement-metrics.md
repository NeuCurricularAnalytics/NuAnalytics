# Requirement Metrics

Some figures come from a degree's requirements alone, not from its plans, so they do not
depend on `--max-plans` or the seed. They say how much of the degree a student chooses, how
many ways there are to fill the major, and which electives can really be taken.

`nuanalytics degree analyze` prints the main ones and writes them all to the report JSON, under
`analysis.metrics.document_metrics`. Over MCP they are `document_metrics` in `analyze_degree`
and `compare_degrees`. The [HTML report](degree-report.md) draws them.

- [Which one to look at](#which-one-to-look-at)
- [The fields](#the-fields)
- [How credits are counted](#how-credits-are-counted)
- [How many ways to fill the major](#how-many-ways-to-fill-the-major), and
  [how many of them need no extra course](#how-many-of-them-need-no-extra-course)
- [Which options can be used](#which-options-can-be-used)

## Which one to look at

- **How much can a student choose?** `elective_share`, and `major_elective_share` beside it.
  General education and free electives are often the same for every program at a school, so
  the whole-degree share can hide how its programs differ. The major's shows it.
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
- **Is the document complete enough to compare?** `prerequisite_share`, and `not_modeled` in the
  composition.

Compare schools by the shares and not the credits, since a quarter credit is smaller than a
semester one.

## The fields

A field is null when it cannot be worked out. The tables say when.

### Credits by kind

Every credit of the requirements is one of four kinds, which add up to `laid_out_credits`:

| Field | Credits |
|---|---|
| `fixed_credits` | with nothing to choose |
| `either_or_credits` | of a small choice: a `select` from fewer than `elective_min_options` options, such as "MATH 156 or MATH 160", a `{A, B}` in an `all`, and everything the options of a `one_of` fix |
| `pool_credits` | chosen from a list of at least `elective_min_options` options |
| `open_credits` | any course can fill (`*:*`, or a requirement met outside the program), general education included |

An either/or is a choice, but one that rarely lets a student shape the degree, so it is
counted apart from the electives. `--elective-min-options` moves the line between them:
`elective_min_options` is the number used, 5 unless you change it. `stated_credits` is the
degree's `total_credits`.

### Shares

| Field | Meaning |
|---|---|
| `elective_share` | `pool_credits` plus `open_credits`, over the stated total, or over what the requirements add up to when that is more. Null when there are no credits |
| `major_credits` | credits of the requirements whose `category` is `major` or `supporting`, with everything inside them: what a `one_of` holds takes the category of the `one_of` |
| `major_elective_credits`, `major_elective_share` | the major's credits from pools and open slots, and their part of `major_credits`. The share is null when no requirement is tagged for the major |
| `free_elective_credits`, `free_elective_share` | credits of the open slots whose `category` is `elective`, and their part of the total of `elective_share`: the room for a minor, a second major or transfer credit. A slot inside a `one_of` is not counted, as only some students have it. Null when there is no such slot and the requirements fall short of the stated total, or none is stated: the document leaves something out, and it may be this |
| `undecided_elective_blocks` | ids of the free-elective slots that do not say whether they fill the total. Their credits count as stated, which may be more or fewer than the degree needs. Set [`fills_to_total`](degree.md#free-electives-that-fill-to-the-total-fills_to_total) on each, and if credits are also not modeled, raise its `credits` to what the catalog gives |
| `prerequisite_share` | the part of the courses under `courses` that have a prerequisite recorded: `courses_with_prerequisites` over `courses_defined`. It says how complete the document is, not what the degree is like ([the audit](degree.md#audit-audit) warns when it is low). Null when no courses are defined |

### The composition

`credit_composition` is the whole degree in five parts that add up to 1, each a share of the
same total as `elective_share`. The major is every requirement tagged `major` or `supporting`.
Everything else is "other", requirements with no category included, so if `major_credits` is 0
these parts say nothing about the major.

| Part | Credits |
|---|---|
| `major_required` | the major's fixed and either/or credits |
| `major_elective` | the major's credits from pools and open slots. `major_elective_share` counts the same credits as a part of the major |
| `other_elective` | the same for the rest: general education and free electives |
| `other_required` | fixed and either/or credits of the rest |
| `not_modeled` | credits the degree states and its requirements do not lay out. A credit or two can come from counting a choice at its smallest or its median. More means the document leaves something out, and the other parts are not the whole degree: check the free electives first, then for a missing requirement. Always 0 when no total is stated |

### Choice in the major

| Field | Meaning |
|---|---|
| `nominal_choice_ways` | the [number of ways to fill the major](#how-many-ways-to-fill-the-major), 1 when it leaves nothing to choose. Null when no requirement is tagged for the major, or the number is too large to write |
| `nominal_choice_bits` | the same on a base-2 logarithm: each bit doubles the ways |
| `nominal_choice_by_requirement` | the major's requirements that leave a choice, the widest first, each with its `id`, `name`, `ways` and `bits`. Not in `compare_degrees` |
| `major_open_credits` | credits of the major any course can fill. Their choice cannot be counted, so the ways leave it out |
| `short_pools` | ids of the major's requirements whose list has fewer options than it asks for: the document leaves options out, or one course is taken more than once, such as a seminar taken six times |
| `effective_choice_ways` | the ways in which [no course has to be added](#how-many-of-them-need-no-extra-course), or where there are none, the ways that need the fewest. Null when it could not be worked out |
| `effective_choice_bits` | the same on a base-2 logarithm |
| `effective_choice_method` | `exact`, or `sampled` for a major too large to count |
| `effective_choice_error_bits` | the 95% margin of a sampled value, in bits. Left out of an exact one |
| `usable_choice_share` | `effective_choice_ways` over `nominal_choice_ways` |
| `courses_to_add` | the fewest extra courses any of the ways needs, 0 for most degrees |
| `needs_set_aside` | [which required courses need them](#extra-courses-that-every-way-needs) |
| `incomplete_requirements` | ids of the requirements that cannot be filled without one |
| `usable_options` | for each requirement of the major that leaves a choice, [which of its options can be used](#which-options-can-be-used). Not in `compare_degrees` |
| `effective_choice_cut` | `true` when something is missing from the last three lists, because it would take too much work or text. Left out otherwise |

## How credits are counted

- `all`: its courses added up. A choice such as `{A, B}` counts the smaller of the two.
- `select`: the credits it states. If it states none, the number of courses it takes times
  the median credits of its options. A bundle `[A, B]` is one option.
- an open slot that states no credits: 3 a course, or 1 in a degree that counts courses
  instead of credits.
- `one_of`: the median over its options, worked out separately for each kind of credit. Where
  the options are of different kinds, that can come to less than any one of them.
- free electives marked `fills_to_total`: what is needed to reach the total, and never more
  than they state. Inside a `one_of` the mark has no effect.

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

## How many ways to fill the major

This is **nominal choice**. Picking 1 of 2 courses and then 2 of 10 can be done in 2 × 45 = 90
ways. Ways multiply, so a whole major easily reaches millions, and one very open major would
swamp any average. `nominal_choice_bits` is the base-2 logarithm of the ways: 90 ways are 6.49
bits. Bits add up over the requirements, so `nominal_choice_by_requirement` shows where a
major's choice comes from.

For one requirement the ways are easier to read ("66 ways"). For a whole major give both,
"about 64 million ways (25.9 bits)", and compare majors by the bits.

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
  prerequisites are in the plan.
- Too low: credits in `major_open_credits` are left out, a list in `short_pools` counts as one
  way, and a `select` by credits takes one number of courses even where its options differ in
  size.

It is not the number of plans `analyze` reports. Those vary the free electives too, keep the
supporting requirements fixed, and look at a limited number of selections from one list.

## How many of them need no extra course

This is **effective choice**. A list of electives often names courses whose prerequisites the
program does not include, or that only some of the earlier choices lead to. Say a student picks
one course from each of A (3 courses), B (4) and C (5), and one course in B needs A1, another
needs A2, and one in C needs A3. Of the 60 ways, 34 have every prerequisite in them: 12 with
A1, 12 with A2 and 10 with A3. The other 26 cost an extra course. So `nominal_choice_ways` is
60, `effective_choice_ways` 34 and `usable_choice_share` 0.57.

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

### Extra courses that every way needs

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

`needs_set_aside` lists the required courses that need one, each with:

| Field | Meaning |
|---|---|
| `of` | the required course |
| `needs` | what it needs, all of the list |
| `outside_degree` | whether no requirement offers what it needs. When false the degree does offer it, but not every way that counts has it: a required course whose two corequisites are the two options of one pick, for example. This is worth a look, since it is often a mistake in the document |
| `outside` | where what is offered needs a course from outside in turn, those that would do |

A course that lacks something of both kinds is listed twice.

`incomplete_requirements` names the requirements with a choice that no choice fills with all
they need. When neither list has anything, most often two or more requirements each need
another option of the same pick.

## Which options can be used

For each requirement that leaves a choice, `usable_options` counts the options by how they
work with what else a student can choose:

| Field | Options |
|---|---|
| `every` | that have what they need whatever else is chosen, not counting the extra courses that [every way needs](#extra-courses-that-every-way-needs) |
| `some` | that are in some of the ways `effective_choice_ways` counts |
| `no` | that are in none of them |

`limited` lists each `option` of the last two, with `works` (`some` or `no`) and:

- `needs`: what it needs that not every student has, such as `MATH256 | MATH261` (either will
  do; `&` is both). An alternative that cannot be had without a course from outside is left out
  where another can.
- `because`: why the option does not always work:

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
