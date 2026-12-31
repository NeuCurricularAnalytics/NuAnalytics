# Database: open work and settled decisions

For maintainers. What is still to do on the database side of the project, and the decisions
that are easy to argue again without knowing why they were made. Finished work is not listed;
`git log` on this file has it. This repository is public, so nothing here describes a
particular deployment: keep row counts, dates of operations and school-specific notes with
the deployment.

## Open work

### `db remetric` is deliberately not built

An in-place refresh of stored metrics could now call the shared pipeline
(`core::degree::analysis::analyze`). What blocks it is checking the result. A run stored by
an older analyzer can differ from today's figures for good reasons, so a command that
recomputes and compares would refuse many runs, and one that skips the comparison would
overwrite a historical record with numbers from a different analyzer.

Re-importing is the supported way: `degree analyze` the file (or `--from-db` for a program
with no file), then `db import`. It adds a run and keeps the old one; `db prune` removes
old runs.

### A stored program re-run fresh can differ from its file

Two known causes, both only when a stored program is analyzed again. Fixing either moves
stored figures, so neither is fixed.

- **The seed.** It is derived from the degree's canonical JSON. A prerequisite written with
  redundant parentheses, `(A & B) & C`, is stored as a flat list, so the stored document gets
  another seed and, when sampled, another sample.
- **Blank prerequisites.** `prerequisites: ""` counts as having a prerequisite when a choice
  pool is ordered (`requirement_resolver.rs`, `prerequisites_raw.is_some()`), and the stored
  document leaves the field out.

### Confirmed CIP codes

- **A confirmed CIP whose program disappeared is not reported.** A rebuild under a new
  `degree_id` leaves the registry row unlinked, and only `db cip list` (`built: false`)
  shows it. `db doctor` could report registry rows whose school has stored programs but none
  with that id.
- **A school's own program code and CIP have nowhere to go but a note.** `program_cips`
  holds the one CIP that IPEDS files the program under, because demographics join on it. A
  school may give each concentration its own CIP and code while reporting only the major to
  IPEDS. Those can only go in the free-text `note`, where no query finds them. A fix would
  add `school_code` and `school_cip` columns, dated by `from_year` like `cip_code`, accept
  them in `db cip set` and `db cip import`, and decide whether they belong in the stored
  document.
- **Most CIPs in converted degrees are guesses.** `db query demographics --school <UNITID>
  --degree <DEGREE_ID>` shows a wrong one: its years are empty and it lists nearby CIPs that
  have data. Correcting one needs the school's word, recorded with `db cip set`.

### Not checked

- The IPEDS `C_B` and `C_C` files are neither imported nor examined.
- The row-level-security policies are tested as SQL text and against a scratch database. No
  command compares a live backend's policies with `schema.sql`.

## Settled decisions

- **Any signed-in member may write.** Ownership policies (`created_by = auth.uid()`) were
  built and removed: they stop `db import --replace` updating a row another member created,
  which has to work. `created_by` stays on four tables as attribution; no policy reads it.
  What keeps strangers out is that sign-ups are closed (`setup.md`), which `db doctor` checks.
- **IPEDS data stays writable by members.** A separate importer role was considered and
  dropped.
- **`completions` holds every CIP code**, both major numbers, about 313,000 rows a year. It
  is not a computing-only subset.
- **`institution_completion_totals` leaves out the CIP 99 row**, which is IPEDS's own grand
  total. Adding it to the rows it totals doubled every figure.
- **A confirmed CIP belongs to a program, not to a `program_key`:** `(institution_ref,
  degree_id)`. A school's answer covers the program in every catalog year; keyed on
  `program_key`, next year's import would bring the guess back. School and name together are
  ambiguous. The cost is that a rebuild with a new `degree_id` loses the link, hence
  `db cip relink`.
- **A confirmation adds a note and does not delete the guess's warning.** Conversion
  warnings often mix the CIP guess with other facts. The `cip_code confirmed:` note after
  them supersedes the guess, and a later confirmation replaces only that note.
