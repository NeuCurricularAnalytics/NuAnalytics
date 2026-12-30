# IPEDS completions: what the figures mean

IPEDS is the U.S. Department of Education's institutional survey. Its completions data
counts the awards each school confers each year, by program (CIP code), award level,
race/ethnicity and gender. The data is annual and the schools report it themselves.

## CIP codes

CIP codes are hierarchical: `11.` is a family and `11.0701` a program. Pass a family as a
prefix with its trailing dot (`cip_prefix="11."`), so that `11` does not also match
`110`.

| code | program |
|---|---|
| `11.` | Computer and Information Sciences (the whole family) |
| `11.0101` | Computer and Information Sciences, General |
| `11.0102` | Artificial Intelligence |
| `11.0103` | Information Technology |
| `11.0701` | Computer Science |
| `11.1003` | Computer and Information Systems Security / Information Assurance |
| `14.0901` | Computer Engineering, General |
| `14.0903` | Computer Software Engineering |
| `30.7001` | Data Science, General |

Schools choose their own codes. The same program can be `11.0701` at one school,
`11.0101` at another, and `14.0903` at a third. For "computing", use the `11.` family
and say so; for one discipline, check what the schools you care about actually use.

**CIP `99` is a grand total, not a program:** each school's sum over all its CIPs.
The typed tools never add it in. In SQL, leave it out of every sum
(`cip_code <> '99'`), or every graduate is counted twice.

## Award levels

Confirm with `get_lookup_codes(table="award_levels")`.

| code | award |
|---|---|
| 3 | Associate's degree |
| 5 | Bachelor's degree |
| 7 | Master's degree |
| 17, 18, 19 | Doctor's degree: research, professional practice, other |
| 2, 4, 20, 21 | Undergraduate certificates of various lengths |
| 6, 8 | Post-baccalaureate and post-master's certificates |

With no `award_level`, every level is counted together. That is rarely what a question
about "graduates" means, so set it.

## Carnegie classes (2021)

| code | class |
|---|---|
| 15 | Doctoral Universities: Highest Research Activity (R1) |
| 16 | Doctoral Universities: Higher Research Activity (R2) |
| 17 | Doctoral/Professional Universities |
| 18–20 | Master's Colleges and Universities (larger, medium, small programs) |
| 21–22 | Baccalaureate Colleges |

Control is 1 public, 2 private not-for-profit, 3 private for-profit.

## Reading the demographics

- **`representation_ratio`** is a group's share of the selected completions divided by
  its share of the baseline. 1.0 is parity; 0.57 means the group earns these degrees at
  57% of the rate its presence among the schools' graduates would predict.
- **`normalized_pct`**, on the women and men rows, puts that ratio on a percentage scale:
  50 means the group's share of the field equals its share of all graduates, less means it
  is underrepresented. Use it to compare schools whose overall gender mix differs. It is an
  index, not a share: the women and men values need not add to 100, and it passes 100 when
  the ratio passes 2. It is 50 times the ratio, from the counts, so it can differ slightly
  from 50 times the rounded `representation_ratio`. Reweighting a school to exactly half
  women is a different calculation, with a slightly different answer: women's uptake over
  the sum of women's and men's (next).
- **`uptake_pct`**, on every row, is the percentage of the group's graduates who took this
  field: 1.4 for women means 1.4% of the women who graduated. A group's share says who is
  in the field; uptake says how often the group chooses it. When a field grows for
  everyone, shares can stand still while uptake rises, so use uptake for change over years.
- **`uptake_ratio_men_women`** is men's uptake over women's, given once for each list of
  groups: 6.7 means men take the field at 6.7 times women's rate, 1.0 that they take it
  equally. It is null when no women took the field or the school graduated no men.
- **Pass `major_num=1` for uptake.** Otherwise a double major counts twice, and the rate is
  of majors, not of graduates.
- **The `URM` row** is last and marked `pooled: true`. It adds up the underrepresented
  minority groups and compares them as one. Use it instead of averaging their ratios: two
  groups with a handful of graduates would weigh as much as the rest. Its graduates are in
  their own rows too, so leave it out of any sum. The answer lists what it adds up in
  `urm_groups`: Hispanic/Latino, Black or African American, American Indian/Alaska Native
  and Native Hawaiian/Pacific Islander. Definitions vary, so name them; the `urm_groups`
  argument changes them, for example to add `two_or_more`. Its ratio comes from the counts.
  A group's own row uses rounded percentages, so when `urm_groups` names one group that is a
  tiny share of the school, the two rows can disagree.
- **`small_n: true`** on that row means the field would have fewer than 10 of these
  graduates even at the school's rate (`small_n_cutoff` changes the 10). Give the counts,
  and draw no conclusion from the ratio. `false` does not show that a difference is real: a
  gap of a few graduates can still be chance.
- **`cross_tab`** splits each race and ethnicity group into women and men. Its ratios work
  the same way: Hispanic women's share of the field over their share of all graduates. It has
  no `URM` row.
- **In `group_by="cip"` rows** the counts are named `count`, `cip_pct` and `total` instead of
  `completions`, `completion_pct` and `total_completions`.
- **The baseline is all completions at the same schools, in every field.** For
  `group_by="total"` it is pooled across the matched schools; otherwise it is each
  school's own. The response carries it as `baseline_completions`, `baseline_total` and
  `baseline_pct`, without `baseline_total` in `group_by="cip"` rows. The database holds no
  enrollment data.
- **`major_num`:** 1 is a graduate's first major and 2 the second. The default counts
  both, so a CS–math double major appears under both CIPs. Totals across CIPs then
  exceed the number of people. Use `major_num=1` for one count per graduate. The baseline
  counts the same majors, and `baseline_majors` names them: `first`, `second` or `both`.
  An answer that has ratios but no `baseline_majors` came from an older version, whose
  baseline always counted both.
- **With `group_by="cip"`, pass `award_level` and `major_num`.** Each row is one award
  level and one major number. Leave either out, and the row is compared with a baseline of
  all of them. The same holds for `major_num` with `degree_id`.
- **Race categories** are the IPEDS ones, including "Nonresident Alien" (international
  students, counted in no race group) and "Unknown Race/Ethnicity". Say which groups a
  figure leaves out. Both count in every total, so a field with a larger share of
  international students than its school shows lower ratios for the others, `URM` included.
- **Small cells.** A school with 12 CS graduates can swing from 0 to 2.0 on one student.
  Put the counts beside every ratio. When ranking schools, set `min_completions`.
- **Year.** The default is the latest year with data for the matched schools. Name the
  year in every answer, and compare years only when both are named.
- **Empty results.** `group_by="cip"` for a school that reports nothing under the CIP you
  asked for returns `nearby_cips_with_data`: the school's largest other programs. A CS
  program filed under `11.0101` is the common case.
