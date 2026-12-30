# IPEDS Data — What to Download and How to Import

IPEDS (the Integrated Postsecondary Education Data System) is the U.S. Department of
Education's database of colleges and universities. NuAnalytics imports two of its yearly
files: one lists the institutions, and one counts the degrees they awarded, by field, race
and gender. IPEDS calls an awarded degree or certificate a **completion**.

You need a [database](setup.md) and a signed-in session.

## What is imported

| Survey | File | Tables | Content |
|---|---|---|---|
| **HD** — institutions | `HD{year}.zip` | `institutions` | Name, location, public or private, level, size, setting, Carnegie classification, HBCU and tribal status |
| **C_A** — completions by award level | `C{year}_A.zip` | `completions`, `institution_completion_totals` | Every completions row, and each institution's totals |

**A completions file is named for the year it ends in.** `C2024_A` counts degrees awarded
from July 2023 to June 2024, the 2023-2024 academic year. Every command here takes the year
in the file's name.

The tables treat years differently:

- **`institutions` has no year.** It holds one row per institution, and the last HD file
  imported wins. Import years oldest first; importing an HD file older than what is stored
  is refused unless you pass `--force`, because it would overwrite current values with
  stale ones.
- **`completions` is keyed by year.** Each year's rows sit beside the others, so years can
  be imported in any order and re-imported without touching another year.

Every completions row is stored, about 300,000 a year: every CIP code (the federal code for a
field of study), every award level, and both first and second majors. Nothing is left out on
import. You choose the fields when you query. Computing, for example, is the codes that start
with `11`, plus `30.7001` for data science.

`institution_completion_totals` holds each institution's totals per award level and year,
for your own SQL. It counts first and second majors together. CIP code 99 is IPEDS's own
grand total, so it is left out: adding it to the other rows would count everyone twice.

IPEDS enrollment data is not used. When a query compares a group's share of computing
degrees, it compares it with the group's share of all degrees at the same institutions.

## Where to download

Start at <https://nces.ed.gov/ipeds/use-the-data>. The complete list of files is at
<https://nces.ed.gov/ipeds/datacenter/DataFiles.aspx>. Past years download directly:

```sh
mkdir -p ~/ipeds && cd ~/ipeds
curl -L -O https://nces.ed.gov/ipeds/datacenter/data/HD2024.zip
curl -L -O https://nces.ed.gov/ipeds/datacenter/data/C2024_A.zip
```

**The newest year may not download this way.** If `curl` gets a 404, save the files from the
Data Center in a browser.

## Things the files do that the importer handles

- **Revised releases.** IPEDS often corrects a year later. The archive then holds both the
  first file and the revised one, whose name ends in `_RV`. The importer uses the revised
  one. It does the same when `--dir` holds both as separate files.
- **Spaces in column names.** They are removed before columns are matched.
- **Upper and lower case.** File names vary from year to year (`hd2022.csv`, `HD2023.csv`).
  `--dir` finds either.
- **Text encoding.** Some years are not in UTF-8. The importer tries UTF-8, then CP1252, and
  says which file needed it.
- **Several Carnegie classifications.** An HD file can hold the classifications of several
  years. The importer takes the newest.

## Importing

Sign in first; importing writes to the database.

```sh
nuanalytics db login --email you@example.org      # or `db login` for OAuth
nuanalytics db status                             # ping: ✓ authenticated read succeeded
```

Then import a year, naming the files or a directory to search:

```sh
nuanalytics db ipeds-import --year 2024 \
  --institutions ~/ipeds/HD2024.zip \
  --completions  ~/ipeds/C2024_A.zip

nuanalytics db ipeds-import --year 2024 --dir ~/ipeds/     # finds HD2024.* and C2024_A.*
```

`--year` is required, and `--dir` takes only that year's files. Every row is stored under
`--year`, so when you name a file yourself, give the year in its name.

Either file can be imported alone. Importing a year again updates it.

The output looks like this:

```
Importing institutions from /home/you/ipeds/HD2024.zip ...
  ✓ 6072 read, 6072 upserted, 0 skipped
Importing completions from /home/you/ipeds/C2024_A.zip ...
  (all CIP codes stored; query with CIP filter for CS vs all-programs)
  ✓ 307707 rows read, 307707 with a usable UNITID, 307707 upserted, 0 skipped
```

## Verifying an import

```sh
nuanalytics db validate ~/ipeds/C2024_A.zip --year 2024
nuanalytics db validate ~/ipeds/HD2025.zip  --year 2025
```

For completions it compares the number of rows for the year, and every column for a sample of
150 institutions. For HD it compares every column of every institution, and says which year's
Carnegie classification is stored.

Two limits:

- **It reads the file with the importer's own code**, so it cannot find a mistake in how the
  file is read. To check that, add up a few columns of the CSV yourself and compare them with
  sums over `completions`.
- **Only the newest HD file can match.** `institutions` holds one row per institution, from
  the last file imported. An older file shows differences, which is expected.

## CIP code seed data

The `cip_codes` table gives the title of each of the 2,173 CIP 2020 codes. `db bootstrap`
fills it when the database is [set up](setup.md). The file is `docs/database/cip-seed.sql`,
made from the government's
[2010 to 2020 crosswalk](https://nces.ed.gov/ipeds/cipcode/Files/Crosswalk2010to2020.csv).
Completions with a code that is not in the table are still imported.

## Data use

IPEDS data is free and public. Cite it in publications as:

> U.S. Department of Education, National Center for Education Statistics, Integrated
> Postsecondary Education Data System (IPEDS), [Survey Component], [Year].
