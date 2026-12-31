# Reading the Database

How to search the [database](setup.md) and get a stored program's report from the command line.
You need a signed-in session (`nuanalytics db login`). The [MCP tools](../mcp.md) read the same
data with the same queries.

- [The `db` commands](#the-db-commands)
- [`db query`](#db-query): schools, programs, metrics, codes, and
  [who earns the degrees](#who-earns-the-degrees)
- [`db query --sql`](#your-own-sql): your own SQL, read-only
- [`db report`](#db-report): a stored program's HTML report
- [`db prune`](#db-prune): removing old analysis runs

## The `db` commands

`nuanalytics db <command> --help` lists every option.

| Command | What it does |
|---|---|
| `db login`, `db logout`, `db whoami` | [Sign in](setup.md#step-8--sign-in), and see who is. `logout` deletes the saved session; the backend still accepts it until it expires, up to an hour |
| `db status`, `db doctor` | [Can I reach it, and is it set up right?](setup.md#step-9--check-the-deployment) Both exit 1 if not |
| `db bootstrap` | [Create the schema](setup.md#step-4--create-the-database-schema) |
| `db exec-sql` | Run SQL that writes, on Supabase cloud only. To read, use `db query --sql` |
| `db ipeds-import`, `db validate` | [Import IPEDS files](ipeds-data.md), and compare what is stored with them |
| `db import` | [Store degree programs](setup.md#importing-programs) and their analysis |
| `db cip` | Record the [CIP codes schools confirm](setup.md#confirmed-cip-codes) |
| `db query`, `db report`, `db prune` | This page |

## `db query`

| Command | Finds | Filters |
|---|---|---|
| `db query schools` | institutions | `--name`, `--state`, `--control`, `--carnegie-class`, `--hbcu`, `--tribal`, `--with-programs`, `--limit` |
| `db query degrees` | stored programs, each with its `degree_id` and whether the school confirmed its CIP code (`cip_confirmed`) | `--school`, `--cip`, `--catalog-year`, `--degree-type`, `--kind`, `--name`, `--limit` |
| `db query metrics` | the analysis runs of one program | `--degree` (a program key or degree id), `--variant`, `--all` |
| `db query demographics` | IPEDS completions by race and gender | [below](#who-earns-the-degrees) |
| `db query cip` | CIP codes and their titles | `--search`, `--prefix`, `--limit` |
| `db query lookup` | what an IPEDS numeric code means | |

- **`--name`** is part of a name, in any case (`hawaii`).
- **`--with-programs`** lists only the schools that have stored programs, with those programs.
- **`metrics` shows the newest run of each variant.** Importing a program again adds a run and
  keeps the old ones; `--all` shows them.
- **`--year`** is the year in the IPEDS file's name: 2024 counts degrees awarded in 2023-2024.
- **Award levels** are 3 associate, 5 bachelor's, 7 master's, and 17 to 19 doctoral.

**Output.** JSON on stdout, or columns with `--format table`. A table shortens long values, so
copy a `degree_id` or `program_key` from the JSON, and it says below when something is left out. An
answer with no single list of rows, such as `demographics --degree`, prints as JSON either way.
Logs go to stderr, so `db query ... | jq` works.

**Failures.** A failed query prints JSON with an `error` key and exits 1. Without a usable database
the message is text on stderr, and nothing is on stdout. A wrong option exits 2. A search that finds
nothing is not a failure: it gives an empty list or a `note`.

### Who earns the degrees

```sh
# computing bachelor's degrees at one school, first majors only
nuanalytics db query demographics --school 126818 --cip-codes 11.0101,11.0701 \
    --award-level 5 --major-num 1 --format table
```

Each row is a group: women, men, the race and ethnicity groups IPEDS reports, then `URM`,
the underrepresented minority groups added together. A row compares the group's graduates in
the field you chose with the **baseline**: all graduates of the same schools, in every field,
for the same year, award level and majors.

| Field | Meaning |
|---|---|
| `completions`, `completion_pct` | the group's graduates in the field, and their share of it |
| `baseline_completions`, `baseline_pct` | the group's graduates in every field, and their share of those |
| `representation_ratio` | the first share over the second. 1.0 is parity; 0.29 means the group is represented at 29% of the level its share of all graduates would give |
| `normalized_pct` | women and men only: 50 times that ratio, so 50 is parity. For comparing schools whose gender mix differs. An index, not a share, and not the same as reweighting a school to half women |
| `uptake_pct` | the percentage of the group's graduates who took the field |
| `uptake_ratio_men_women` | men's uptake over women's, once for each list of groups. Null when no women took the field or the school graduated no men |
| `small_n` | `URM` only: true when the field would have fewer than 10 of these graduates (`--small-n-cutoff`) even at the school's share, too few to judge. False does not show that a difference is real |

`normalized_pct`, uptake and the `URM` ratio are worked out from the counts, and so can
differ slightly from what the rounded figures beside them give.

- **Pass `--award-level` and `--major-num 1`.** Without them the answer mixes levels, and a
  double major counts twice.
- **`URM`** is Hispanic/Latino, Black or African American, American Indian/Alaska Native and
  Native Hawaiian/Pacific Islander. `--urm-groups` changes the list, and the answer names it.
  It is pooled because averaging the groups' ratios would give a group of nine the weight of
  a group of 784. Its graduates are in their own rows too, so leave the row out of a sum.
- **Graduates who are nonresident or of unknown race** count in every total.
- **There is no enrolment data.** Every figure compares graduates with graduates.

`--group-by` picks what the answer lists:

| `--group-by` | One list of groups for |
|---|---|
| `total` (the default) | every matched school added together |
| `school` | each school, compared with its own baseline |
| `cip` | each CIP code, award level and major number at one school. Here the counts are named `count` and `cip_pct`, and the field's total is `total` |

A table shows the lists of groups for `total` only. Use JSON for the groups under each school
or CIP, for `--degree`, and for `cross_tab`, which splits each race and ethnicity group into
women and men and compares each with its share of all graduates.

#### One stored program

```sh
nuanalytics db query demographics --school <UNITID> --degree <DEGREE_ID> --major-num 1
```

This shows who graduated from one program, for each IPEDS year (over MCP, `degree_id` on
`get_completion_demographics`). It looks up the CIP code the program had that year, so it takes no
CIP filter, and no school filter but `--school`. The answer says:

- whether each year's CIP was [confirmed](setup.md#confirmed-cip-codes) or guessed, and where it
  changed;
- which of the school's other programs are in the same numbers. IPEDS counts by CIP and award
  level, so it cannot tell a BS from a BA with the same CIP;
- that a minor is not counted by IPEDS, and that a concentration is counted with its major.

The award level comes from `--award-level`, or from `db cip set`, or from the degree type (BS
and BA are 5, MS is 7). For a certificate, give it yourself.

### Your own SQL

```sh
nuanalytics db query --sql ./report.sql --max-rows 500
```

The file holds one `SELECT` (or `WITH … SELECT`). It returns at most 1,000 rows unless
`--max-rows` says otherwise, up to 10,000, and stops after 30 seconds. `truncated: true` in the
answer says that rows were left out. The database refuses any write.

## `db report`

```sh
nuanalytics db report --school 141574 --variant trimmed -o ./reports
nuanalytics db report --school hawaii                       # asks which degree and variant
nuanalytics db report --school 144050 --degree "Machine Learning" -o out.html
```

This makes [the HTML report](../degree-report.md) from the program's stored run. It does not
analyze the degree again, so its numbers are those of `db query metrics`.

- **`--school`** takes an IPEDS unit id, a reference such as `ca:university-of-toronto`, or part of
  the institution's name, and `--degree` narrows when a school has several programs. With an exact
  `program_key` in `--degree` no school is needed. Anything left out or ambiguous is asked for, with the
  candidates numbered. Without a terminal the list is printed and the command exits 1, so a script
  never waits on a prompt.
- **`-o`** is the file to write when it ends in `.html`. Anything else is a directory, created if
  needed, for `<degree-id>-analysis.html`. The path is printed on stdout and where the numbers come
  from on stderr, so `REPORT=$(nuanalytics db report …)` works.
- **`--include-demographics[=UNITID]`** adds [who graduates from the
  program](../degree-report.md#graduates). When the command has asked for anything else, it asks
  about this too, and Enter means no.

## `db prune`

Each import adds an analysis run. `db prune --keep 3` keeps the newest three of each program and
variant and removes the rest; `--dry-run` only reports.
