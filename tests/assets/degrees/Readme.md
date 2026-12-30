# Test degree fixtures

Unified-degree JSON compiled into the integration tests with `include_str!`. These are
real, catalog-sourced degree builds, not synthetic data.

> [!WARNING]
> These files are `include_str!`d at compile time by `tests/rs/degree_fixtures.rs`.
> Removing or renaming one breaks the build of the `integration` test target, not just a
> test.

## Provenance

Copied from a private collection of degree builds that only the maintainers can read. Each
build was made from the institution's public catalog and checked with
`nuanalytics degree validate`. The file name is the build's name in that collection.

The collection has since marked some blocks with `fills_to_total`, which these copies do not
have. The flag changes only how large such a block is, not which plans are analyzed.

| Test label | Institution | Degree | Target course(s) |
|---|---|---|---|
| Tulane | Tulane University of Louisiana | BS Computer Science | `CMPS2200`, `CMPS3340` |
| CoC | College of Charleston | BS Computer Science | `CSCI218`, `CSCI495` |
| Bowdoin | Bowdoin College | Computer Science Major (AB) | `CSCI2101`, `CSCI3465` |
| NMSU | New Mexico State University (main campus) | Computer Science - BS | `CSCI2220`, `CSCI4270` |
| Liberty | Liberty University | BS Computer Science - General (Resident) | `CSIS316`, `CSCN354` |
| RIC | Rhode Island College | BS Artificial Intelligence | `DATA245`, `CSCI446` |
| CalStateLA | California State University, Los Angeles | BS Computer Science | `CS4963` |
| Metro | Metropolitan State University of Denver | Computer Science Major, B.S. | `CS4050` |
| WKU | Western Kentucky University | BS Computer Science | `STAT402` |
| TxState | Texas State University | BS Computer Science | `CS4398` |
| ASU | Arizona State University | BS Computer Science | `MAT266`, `DAT402` |
| Syracuse | Syracuse University | BS Computer Science | `MAT397` |
| Bellevue | Bellevue College | Software Development BAS, AI Concentration | `AI240` |

Two that are easy to confuse:

- **Metro** is Metropolitan State University of **Denver**, whose `CS4050` the test uses.
  Metropolitan State University in Minnesota has no such course.
- **WKU** is the BS in Computer Science, not the AI and analytics certificate.

### Colorado State, starting at calculus

Eight more files, `colorado-state-university-*-calc-ready.unified.json`: every computer science
concentration in Colorado State's 2026-2027 catalog, as taken by a student who is placed into
calculus and so skips precalculus. They come from one school and one catalog, so they can be
compared with each other. The tests of the choice and credit metrics use them, against values
worked out by a separate program.

`degree`, `requirements` and `courses` are unchanged. The conversion notes were removed because
they are private, and `tests/rs/calc_ready_fixtures.rs` fails if a refreshed copy brings them back.

> [!NOTE]
> The seed for sampling plans comes from the whole document, notes included. Without its notes a
> degree is analyzed on a different sample of plans, so its averages differ a little from those of
> the same degree with them.

## Refreshing a fixture

Maintainers: copy the newer build over the file here and keep its name.

If the build changed, `earliest_term_matches_recorded_baseline` in
`tests/rs/target_course_population.rs` fails and names every case that moved. Work out why
each one moved before recording the new values, and say so in the commit: those values are
the only thing that catches a regression in these cases.

## The original hand-checked expectations

Someone worked out by hand the term each course should land in, using earlier and less
complete versions of these degrees. The tests do **not** check these numbers. They are kept
because nothing else was checked by hand. The values the tests do check are in `CASES`, in
`tests/rs/target_course_population.rs`.

The last column says how each number compared with the result when the current files were
added.

`=` agreed · `~` agreed with one of two conflicting group values · `x` differed

| Institution | Course | Original expectation(s) | |
|---|---|---|---|
| Tulane | `CMPS2200` | reasonable_true=3 | = |
| Tulane | `CMPS3340` | reasonable_true=2 / reasonable_false=2 | = |
| CoC | `CSCI218` | reasonable_true=2 | x |
| CoC | `CSCI495` | reasonable_true=4 | x |
| Bowdoin | `CSCI2101` | reasonable_true=3 | x |
| Bowdoin | `CSCI3465` | reasonable_true=5 | x |
| NMSU | `CSCI2220` | reasonable_true=3 | = |
| NMSU | `CSCI4270` | reasonable_true=6 / reasonable_false=6 | = |
| Liberty | `CSIS316` | reasonable_true=2 | = |
| Liberty | `CSCN354` | reasonable_true=2 | x |
| RIC | `DATA245` | reasonable_true=2 | x |
| RIC | `CSCI446` | reasonable_true=5 / reasonable_false=4 | ~ |
| CalStateLA | `CS4963` | reasonable_true=10 / reasonable_false=8 | x |
| Metro | `CS4050` | reasonable_false=6 | x |
| WKU | `STAT402` | reasonable_false=4 | x |
| TxState | `CS4398` | reasonable_false=7 | = |
| ASU | `MAT266` | calc_ready=2 / not_calc_ready=2 | = |
| Syracuse | `MAT397` | calc_ready=3 / not_calc_ready=4 | ~ |
| Bellevue | `AI240` | not_calc_ready=4 | x |

The labels `reasonable_true`, `reasonable_false`, `calc_ready` and `not_calc_ready` match no
analysis option and were never defined. Two rows for one course asked the same question, so
where their numbers differ only one can be right. `ASU DAT402` has no hand-checked number.
