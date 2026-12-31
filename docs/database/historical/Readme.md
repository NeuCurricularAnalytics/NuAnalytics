# Historical schema patches

These files migrated a database that was created *before* a schema change. They are kept
because `CHANGELOG.md` cites them as the upgrade step for the releases that introduced
those changes.

**A fresh install needs none of them.** Each says so in its own header, and every object
in them is already in `schema.sql` or `programs-schema.sql`:

| File | Migrated | Superseded by |
|---|---|---|
| `schema-patch-v2.sql` | Adds `completions.major_num` and `institution_completion_totals` | `schema.sql` |
| `rls-patch.sql` | Moves to the auth-required RLS model (read *and* write need `auth.role() = 'authenticated'`) | `schema.sql` |
| `program-key-drop-cip.sql` | 0.7.0: re-keys every program without the CIP, across the six tables that carry `program_key`, and adds `program_key_has_no_cip` | `programs-schema.sql` (adds the constraint; a fresh install has no old keys) |

**A database created before 0.7.0 needs `program-key-drop-cip.sql`.** The top of that file has
the steps. [setup.md](../setup.md#step-4--create-the-database-schema) has the files a new
database needs.
