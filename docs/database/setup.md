# Database Setup — Supabase

This page sets up the optional database behind NuAnalytics. It holds IPEDS data (the U.S.
Department of Education's data on colleges and the degrees they award) and stored degree
programs. You do not need it to analyze a curriculum or a degree file.

The database is [Supabase](https://supabase.com), which is PostgreSQL with a web API and
sign-in built around it. **You can use Supabase cloud or a stack you host yourself.** Both
behave the same. The one difference is how the schema gets applied
([Step 4](#step-4--create-the-database-schema)).

- **Supabase cloud:** follow the steps in order.
- **Self-hosted:** read [Self-hosting notes](#self-hosting-notes), then start at
  [Step 3](#step-3--configure-nuanalytics).
- **You were given the address and key of an existing database:** you need only
  [Step 3](#step-3--configure-nuanalytics) and [Step 8](#step-8--sign-in).
- **Your database was set up with an earlier version of NuAnalytics:** see
  [Databases set up before 0.8.0](#databases-set-up-before-080).

---

## Overview of credentials

There are **two separate credentials**:

| Credential | What it is | Where it lives | Used for |
|-----------|-----------|---------------|---------|
| **Anon key** | A public key that identifies the project. Starts with `eyJ` | Config file | Sent with every request |
| **Session** | Your own sign-in, made by `db login` | `auth.json`, managed for you | Every read and write |

The anon key alone gives no access to the data. **Every read and write needs a signed-in
session, and every signed-in account can change the data.** So who can create an account
matters: see [Step 6](#step-6--create-accounts-and-turn-sign-ups-off).

A session renews itself, so one `db login` per machine is enough. It belongs to the
endpoint it was made for. If you change `database.endpoint`, sign in again.

---

## Self-hosting notes

Skip this section if you are using Supabase cloud.

**Install the stack first**, with Supabase's own guide:
<https://supabase.com/docs/guides/self-hosting/docker>. Its settings are in a file named
`.env`. The commands below use `docker`; with Podman, write `podman` instead.

**Your endpoint and anon key** are `SUPABASE_PUBLIC_URL` and `ANON_KEY` in that `.env`. Do
not use `API_EXTERNAL_URL`: it is the address of the sign-in service only.

### Raise the row limit

**Set `PGRST_DB_MAX_ROWS=10000` (or more) in the stack's `.env`.** Supabase's default is
1000. A larger answer is then cut off at 1000 rows with no error, so results come out short
instead of failing. Deleting the line is not enough: the compose file falls back to 1000.
Then apply it:

```sh
docker compose up -d rest
```

`nuanalytics db doctor` checks this as **row limit**.

### Use the Supabase database image

The schema uses roles and sign-in functions (`authenticated`, `anon`, `auth.role()`) that
Supabase's own database image, `supabase/postgres`, creates. On a plain `postgres` image the
schema files fail.

### The reference tables are read-only

`cip_codes`, the seven lookup tables and `degree_types` hold reference data. They can be read
through the API but not changed. The seed files fill them, and `db bootstrap` includes those.

### Podman and SELinux

- `podman-compose` 1.6.0 can hang while it pulls images. Pull them first with
  `podman pull <image>`, then run `podman-compose up -d`.
- On a host that enforces SELinux, the gateway container may not be able to read its
  configuration, and restarts over and over. Change its mounts in the compose file from `:ro`
  to `:ro,Z`.
- Guides written for the older Kong gateway do not match the current compose file, which uses
  Envoy.

---

## Step 1 — Create a Supabase account and project

1. Go to <https://supabase.com> and sign up for a free account.
2. Click **New project**.
3. Choose an **organisation** (or create one), name the project, set a **database
   password**, and pick a region close to you. Keep the password.
4. Click **Create new project** and wait about two minutes.

---

## Step 2 — Find your project URL and anon key

In the Supabase dashboard:

1. Click **Connect** at the top of your project and copy the project URL. It looks like
   `https://abcdefgh.supabase.co`.
2. Go to **Settings → API Keys** and copy the legacy **anon** key, which starts with `eyJ`.

Do **not** use the `service_role` or secret key. It skips every access rule.

> Supabase plans to retire the legacy keys in early 2027, in favour of publishable keys
> (`sb_publishable_…`). NuAnalytics has not been tested with those yet.

---

## Step 3 — Configure NuAnalytics

```sh
nuanalytics config set database.endpoint https://abcdefgh.supabase.co
nuanalytics config set database.anon_key eyJhbGc...
```

`nuanalytics db status` shows the endpoint in use and the file it came from. Its `ping` line
fails until you sign in, in Step 8.

> **Running from source?** A debug build (`cargo run`) keeps its settings in a different file
> from an installed one. See [config.md](../config.md#where-settings-come-from).

---

## Step 4 — Create the database schema

The schema is five SQL files that must be applied in order. `db bootstrap` does that for you.

**Supabase cloud.** Create a personal access token at
<https://supabase.com/dashboard/account/tokens>. The project reference is the first part of
your project URL (`abcdefgh`):

```sh
nuanalytics config set database.project_ref abcdefgh
nuanalytics config set database.management_key <token>
nuanalytics db bootstrap
```

**Self-hosted.** Pipe the files into the database container, on the machine that runs the
stack:

```sh
nuanalytics db bootstrap --print \
  | docker exec -i supabase-db psql -U postgres -d postgres -v ON_ERROR_STOP=1
```

**Any database `psql` can reach.** `DATABASE_URL` is its connection string. On Supabase cloud
that is under **Connect**:

```sh
nuanalytics db bootstrap --print | psql -v ON_ERROR_STOP=1 "$DATABASE_URL"
```

`--print` only writes the SQL out. It needs no configuration and no network, so you can also
save it to a file and read it first.

If a file fails, `db bootstrap` stops and names it. Fix the problem and run it again: it is
safe to run on a database that already has some or all of the schema.

### What gets created

22 tables, in two groups:

- **IPEDS and reference data** (12 tables, `schema.sql`): `institutions`, `completions`,
  `institution_completion_totals`, `cip_codes`, `degrees`, and seven lookup tables that turn
  IPEDS's numeric codes into words.
- **Stored programs** (10 tables and a view, `programs-schema.sql`): see
  [Stored programs](#stored-programs-normalized).

There are no foreign keys between tables. IPEDS files do not promise that every institution
or CIP code they use exists in the other files, so queries should use `LEFT JOIN`.

### Step 4b — The five files, if you are applying them by hand

| # | File | Creates or fills |
|---|------|-----------------|
| 1 | `docs/database/schema.sql` | IPEDS and reference tables, and who can use them |
| 2 | `docs/database/cip-seed.sql` | `cip_codes`: 2,173 CIP 2020 codes |
| 3 | `docs/database/lookup-seed.sql` | The seven lookup tables |
| 4 | `docs/database/programs-schema.sql` | Stored-program tables, and the functions that run read-only SQL |
| 5 | `docs/database/program-lookup-seed.sql` | `degree_types` |

Files 2 and 3 fill tables that file 1 creates, and file 5 fills one that file 4 creates. All
five are safe to run again.

On Supabase cloud, `nuanalytics db exec-sql <file>` applies one file. A self-hosted stack
does not have the service that command uses.

> `docs/database/historical/` holds migrations for older databases. A new database needs none
> of them. **A database created before 0.7.0 needs `program-key-drop-cip.sql`**; the top of
> that file has the steps.

### Step 4c — Updating the SQL functions

`programs-schema.sql` ends with two functions, `query_readonly` and `query_readonly_params`.
`db query` and the MCP tools need them. Apply the file again after upgrading NuAnalytics, or
when a command says:

    The backend has no `query_readonly_params` function: apply docs/database/programs-schema.sql ...

On Supabase cloud:

```sh
nuanalytics db exec-sql docs/database/programs-schema.sql
```

On a self-hosted stack, also tell the API to look for new functions. Until then it answers as
if they did not exist:

```sh
docker exec -i supabase-db psql -U postgres -d postgres -v ON_ERROR_STOP=1 \
  < docs/database/programs-schema.sql
docker exec supabase-db psql -U postgres -d postgres -c "NOTIFY pgrst, 'reload schema';"
```

> **Do not change these functions to `VOLATILE`.** They are declared `STABLE`, which makes
> the API run them in a read-only transaction. That is what stops `db query --sql` from
> writing. [CLI.md](../design/CLI.md#db-query---sql--the-read-only-sql-path) has the details.

---

## Step 5 — Row-level security

Row-level security (RLS) is the PostgreSQL feature that decides which rows an account can
use. The schema files set it up, so there is nothing to do here. To check it:

```sql
SELECT tablename, policyname, cmd
FROM pg_policies
WHERE schemaname = 'public'
ORDER BY tablename, cmd;
```

Each of the 22 tables has a `SELECT` policy, for signed-in accounts. Thirteen also have an
`ALL` policy, which allows writing. The other nine are the
[reference tables](#the-reference-tables-are-read-only).

---

## Step 6 — Create accounts, and turn sign-ups off

**Do this before anyone signs in. Any signed-in account can read everything and change the
data.** A new Supabase project or stack lets anyone who has its address and anon key create
an account.

1. **Create an account for each person.** In the dashboard (Studio, on a self-hosted stack),
   go to **Authentication → Users → Add user**. Enter an email address and a password, and
   mark the address as confirmed. If the person will sign in with GitHub, use the email
   address of their GitHub account.
2. **Turn sign-ups off.** On Supabase cloud, go to **Authentication → Sign In / Providers**
   and turn off **Allow new users to sign up**. On a self-hosted stack, set
   `DISABLE_SIGNUP=true` in `.env` and run `docker compose up -d auth`.

`nuanalytics db doctor` checks this as **sign-ups**, and warns if they are open.

---

## Step 7 — Enable an OAuth provider (optional)

There are two ways to sign in:

| | Setup needed | Use it when |
|---|---|---|
| **Password** (`db login --email`) | None | You want to get going |
| **OAuth** (`db login`) | This step | You want people to sign in through GitHub or a similar provider |

**To use passwords, skip to [Step 8](#step-8--sign-in).**

Password sign-in never creates an account. OAuth sign-in creates one on first use, unless
sign-ups are off. With sign-ups off, it works for people who already have an account with the
same email address.

### 7a — Create a GitHub OAuth app

GitHub is what `nuanalytics db login` uses unless told otherwise.

1. Go to <https://github.com/settings/developers> → **OAuth Apps** → **New OAuth App**.
2. Fill in:
   - **Application name**: `NuAnalytics`, or any name
   - **Homepage URL**: your endpoint, e.g. `https://abcdefgh.supabase.co`
   - **Authorization callback URL**: your endpoint followed by `/auth/v1/callback`
3. Click **Register application** and copy the **Client ID**.
4. Click **Generate a new client secret** and copy it. It is shown only once.

### 7b — Give the app to Supabase

**Supabase cloud:** go to **Authentication → Sign In / Providers → GitHub**, turn it on,
paste the client ID and secret, and save.

**Self-hosted:** set `GITHUB_ENABLED`, `GITHUB_CLIENT_ID` and `GITHUB_SECRET` in `.env`, and
uncomment the matching `GOTRUE_EXTERNAL_GITHUB_*` lines in the compose file.
`API_EXTERNAL_URL` must be your public endpoint followed by `/auth/v1`. Supabase's
[guide](https://supabase.com/docs/guides/self-hosting/self-hosted-oauth) shows each step.

### 7c — Check that it works

Open this address in a browser, with your own endpoint:

```
https://abcdefgh.supabase.co/auth/v1/authorize?provider=github
```

- **A GitHub login page:** it works.
- **An error from Supabase:** the provider is not turned on, or the ID and secret are not
  saved.
- **A redirect URI mismatch from GitHub:** the callback URL in the GitHub app is wrong.

After sign-in, the browser returns to a temporary address on your own computer
(`http://127.0.0.1` with a random port). Current versions of Supabase allow that. If an older
one sends you somewhere else, add `http://127.0.0.1:*/callback` under **Authentication → URL
Configuration → Redirect URLs**, or to `ADDITIONAL_REDIRECT_URLS` in `.env`.

Google, GitLab, Discord and Azure work the same way.

---

## Step 8 — Sign in

```sh
nuanalytics db login --email you@example.edu  # password, asked for
nuanalytics db login                          # OAuth, in the browser, with GitHub
nuanalytics db login --provider google        # OAuth with another provider you enabled
```

**Password.** You are asked for the password; it is not shown as you type. Never put it on
the command line, where it would stay in your shell history. This needs a terminal you can
type in.

**OAuth.** Your browser opens. After you approve, the terminal shows
`✓ Signed in as you@example.edu`.

If the backend refuses, its own message is shown:

```
✗ Login failed: https://db.example.edu refused the sign-in: Invalid login credentials (HTTP 400)
```

If the endpoint starts with `http://` and is not on your own computer, `db login` warns you:
anyone on the network between could read the password.

`nuanalytics db whoami` shows who is signed in, and `nuanalytics db logout` removes the saved
session.

---

## Step 9 — Check the deployment

`db status` answers "can I reach it?":

```sh
nuanalytics db status
```

```
endpoint:      https://db.example.edu ✓
  endpoint from: /home/you/.config/nuanalytics/config.toml
anon key:      set ✓
auth file:     /home/you/.config/nuanalytics/auth.json ✓ (expires in 47 min as you@example.edu)
ping:          ✓ authenticated read succeeded
```

`db doctor` answers "is it set up right?". Run it first on any backend you did not set up
yourself:

```sh
nuanalytics db doctor
```

```
Backend:  https://db.example.edu
  endpoint from: /home/you/.config/nuanalytics/config.toml

✓ configuration        endpoint https://db.example.edu, anon key set, enabled
✓ reachability         https://db.example.edu answered
✓ anon-key read        no rows without signing in, as intended
✓ anon SQL             refused without signing in, as intended
✓ sign-ups             closed; only an administrator adds accounts
✓ session              valid, you@example.edu
✓ authenticated read   succeeded
✓ schema               all 22 tables present
✓ seed data            cip_codes has all 2173 rows
✓ row limit            completions returned all 5000 rows of a 5000-row request
✓ query functions      query_readonly and query_readonly_params answer

11 passed, 0 warning(s), 0 failed, 0 skipped
```

| Check | What it looks for |
|---|---|
| anon-key read | The anon key alone must not return any rows |
| anon SQL | The anon key alone must not run SQL. If it can, see [below](#databases-set-up-before-080) |
| sign-ups | Warns if anyone can create an account ([Step 6](#step-6--create-accounts-and-turn-sign-ups-off)) |
| schema, seed data | Every table is there, and the CIP codes are loaded |
| row limit | Large answers are not cut short ([Raise the row limit](#raise-the-row-limit)) |
| query functions | The SQL functions are installed and current ([Step 4c](#step-4c--updating-the-sql-functions)) |

Checks that need an earlier one to pass are marked `-` (skipped). The command exits 1 if any
check fails. A warning does not count as a failure.

**Next:** load [IPEDS data](ipeds-data.md), or [store degree programs](#importing-programs).

---

## Databases set up before 0.8.0

Do this once after upgrading.

1. **Apply `programs-schema.sql` again**, as in [Step 4c](#step-4c--updating-the-sql-functions).
   As set up before 0.8.0, anyone with the anon key could run its SQL functions without
   signing in. The tables stayed hidden, but the database's settings did not.
2. **Sign in again** with `nuanalytics db login`. A session saved by an earlier version does
   not say which endpoint it is for, so it is no longer used.
3. **Run `nuanalytics db doctor`.** The **anon SQL** check must pass.

### Self-hosted stacks: was the JWT secret readable?

The JWT secret signs every session, so anyone who has it can sign in as anyone. Supabase's
Docker files before 0.8.2 (September 2026) also stored it as a database setting, where SQL can
read it. If your stack was created from those files, check. Put this in `check.sql`:

```sql
SELECT current_setting('app.settings.jwt_secret', true) IS NOT NULL AS jwt_secret_readable
```

```sh
nuanalytics db query --sql check.sql
```

If the answer is `true`, remove the setting and replace the secret. (If you wrote SQL of your
own that reads this setting, move the secret to
[Supabase Vault](https://supabase.com/docs/guides/database/vault) first.)

1. Remove it from the database:

   ```sh
   docker exec supabase-db psql -U supabase_admin -d postgres \
     -c 'ALTER DATABASE postgres RESET "app.settings.jwt_secret"'
   ```

2. In the compose file, delete the line `PGRST_APP_SETTINGS_JWT_SECRET: ${JWT_SECRET}` from
   the `rest` service.
3. Make new values for `JWT_SECRET`, `ANON_KEY` and `SERVICE_ROLE_KEY`, and put them in
   `.env`. Supabase's `sh utils/generate-keys.sh` prints a set. **Answer no when it offers to
   update `.env`**, and copy only those three lines: it would also change the database
   password. If your `.env` sets `JWT_KEYS`, then run `sh utils/add-new-auth-keys.sh` too.
4. Restart the stack so that every service reads the new values: `docker compose up -d`.
5. Run the check again. It must answer `false`.

Everyone then needs the new anon key (`nuanalytics config set database.anon_key …`) and has to
sign in again.

---

## Stored programs (normalized)

Each stored program keeps its whole degree document, and the same information spread over
tables so that it can be queried. [Step 4](#step-4--create-the-database-schema) creates ten
tables and a view:

| Table | What it holds |
|-------|---------------|
| `degree_types` | The degree type codes (`BS`, `BA`, `MINOR`, …) and what they mean |
| `programs` | One row per program. `document` holds the whole degree, as unified JSON; the other columns repeat parts of it for searching. `program_key` identifies the program (see [Program keys](#program-keys)). `version_date` dates a revision; `country` is `US` unless the school is in `institutions_intl` |
| `programs_latest` | View over `programs`: the newest version of each program, one row per school (`unitid`, else `institution_ref`) and `degree_id`, by `version_date` (undated last) then latest import |
| `institutions_intl` | Schools outside the US, which IPEDS does not cover: `ref` (`<country>:<slug>`, e.g. `ca:university-of-toronto`), `country`, `region`, `name`, `alternate_names`, `website`, `source`. Programs there carry `institution_ref = ref` and a NULL `unitid` |
| `program_cips` | CIP codes the schools confirmed, keyed on the program — `(institution_ref, degree_id)` — with a history (`from_year`, NULL = all years). Read by `db import`, written by `db cip set`; see [Confirmed CIP codes](#confirmed-cip-codes) |
| `courses` | One row per course at a school, `(institution_ref, course_code)`, shared by the school's programs |
| `program_courses` | Which courses a program uses, with that program's own `credit_hours_override` and `name_as_listed` |
| `program_requirements` | One row per requirement. `req_path` and `parent_path` say how requirements nest |
| `analysis_runs` | One row per stored analysis of a program: which `variant`, how many plans, and the statistics (`degree_metrics`, with the means also in columns of their own) |
| `analysis_course_metrics` | For each run, the statistics of each course |
| `analysis_plans` | For each run, the plans kept in full: shortest, longest and samples |

Tables are joined on `program_key`, on `(institution_ref, course_code)`, and on `run_key` for
the analysis tables. There are no foreign keys. `institution_ref` is the school: its IPEDS
unit id, or a reference such as `ca:university-of-toronto` outside the US.

### Importing programs

Sign in, then use `db import` (or the `import_degree` MCP tool). A `*_report.json` from
`degree analyze` stores the program and its analysis. A plain degree file (YAML or JSON)
stores only the program.

The school is found from the degree's `unitid` (its IPEDS number), or else from its name. If
the name matches several schools, they are listed and nothing is stored: run it again with
`--unitid`. Import [IPEDS data](ipeds-data.md) first, so that there are schools to match.

```sh
# Import one report
nuanalytics db import metrics/neu-khoury-bscs-boston_report.json

# Preview a directory of reports without writing
nuanalytics db import metrics/ --dry-run

# Name the school by its IPEDS number, and replace the stored program
nuanalytics db import report.json --unitid 167358 --replace
```

**When the program is already stored:**

- If the document is the same, only a new analysis run is added.
- If the document differs, nothing is stored, not even the run, unless you pass `--replace`
  (or `--force`, for a program marked verified). Replacing a program also removes the courses
  and requirements that the new document no longer has. Earlier runs stay.
- An analysis of another variant, such as `--variant trimmed`, needs no `--replace`. It adds
  its run to the stored program and leaves the program as it is, so the program is reported as
  `skipped`.

**Several files at once:** one that fails does not stop the others. Files that failed or were
blocked are listed in `import_failures.log`, in the current directory, with the reason. The
command then exits 1.

`--dry-run` reports the row counts without writing:

```
ℹ <report>.json: skipped (dry-run)
  institution:    Colorado State University (unitid 126818)
  program_key:    prog:126818|2025-2026|BS|colorado-state-university-bs-computer-science
  variant:        full
  analysis:       10000 variations (shuffled), 7 sample plans
  rows:           82 courses, 32 requirements, 72 course-metrics
```

#### Program keys

`program_key` is built from the degree, so re-importing the same program updates
its row:

| Institution | Key |
|---|---|
| Non-US (`--institution-ref` or `degree.institution_ref`) | `prog:<ref>\|<catalog_year>\|<degree_type>\|<degree_id or name>` |
| IPEDS unitid resolved | `prog:<unitid>\|<catalog_year>\|<degree_type>\|<degree_id or name>` |
| Unresolved, degree has an `id` | `prog:<degree_id>\|<catalog_year>` |
| Otherwise | `fp:<sha256(institution\|name\|degree_type\|catalog_year\|source_url)>` |

The CIP code is not part of the key, so correcting it updates the same program instead of
adding a second one. Like any changed program, it needs `--replace`. The values of `--cip`,
`--catalog`, `--degree-id`, `--institution`, `--unitid` and `--institution-ref` are also
written into the stored document.

`--version-date YYYY-MM-DD` appends `|v<YYYY-MM-DD>` to any of these and stores the
date in `programs.version_date`, so dated revisions of one catalog year are kept side by
side (`programs_latest` picks the newest). Without the flag the key is unchanged. When
attaching a trimmed (or other non-`full`) run to a dated program, pass the same
`--version-date`, or the run lands on the undated key.

```sh
# A dated revision
nuanalytics db import report.json --version-date 2026-03-15
nuanalytics db import report_trimmed.json --variant trimmed --version-date 2026-03-15

# A school outside the US: no IPEDS lookup, unitid NULL, country CA
nuanalytics db import report.json --institution-ref ca:university-of-toronto
```

`--institution-ref` takes `<country>:<slug>` — a 2- or 3-letter country code, then
lowercase letters, digits and `-` — and is mutually exclusive with `--unitid`. A degree
can carry the same value as `degree.institution_ref` instead (an explicit `--unitid`
overrides it; a degree with both `unitid` and `institution_ref` is rejected). Add the
school to `institutions_intl` so queries can name it; the import does not require it.

`nuanalytics db import --help` lists every option. The
[MCP `import_degree` tool](../mcp.md#tools-that-write) takes the same ones. To analyze a
stored program again, use
[`degree analyze --from-db`](../degree.md#analyze-a-stored-program---from-db). To read stored
programs and their reports, see [`db query` and `db report`](../design/CLI.md#db-query).

### Confirmed CIP codes

A CIP code is the federal code for a field of study; IPEDS counts graduates by it. Most
stored CIPs are guesses made from the program's name. When a school confirms a program's CIP,
record it with `db cip set`:

```sh
# Find the program's degree_id
nuanalytics db query degrees --school <UNITID>

# All years
nuanalytics db cip set <UNITID> <DEGREE_ID> 11.0701 --source "registrar"

# The school changed it from 2024-2025 on
nuanalytics db cip set <UNITID> <DEGREE_ID> 11.0102 --from 2024-2025 --source "catalog"
```

The CIP is recorded for the **program**, which is a school and a `degree_id`, so it covers
every catalog year. Setting one corrects the stored programs at once, and later imports use
it in place of the guess in the degree file. An explicit `--cip` on an import still wins, with a warning. The
program's key and its stored analysis do not change.

**When a school changes a CIP.** A CIP recorded with `--from 2024-2025` applies from that
academic year until the next one recorded. One recorded without `--from` applies to every
other year. A year that nothing covers keeps the guess.

`--from` takes an academic year such as `2024-2025`, never a single year, because IPEDS
numbers its years differently: IPEDS 2025 counts degrees awarded in 2024-2025.

**A program that is not stored yet** can be recorded too: pass `--name` and `--degree-type`.
It is matched when a degree with the same `degree_id` is imported (`db import --degree-id`).
If the degree arrives under another id, `db cip relink` moves the record.
`db cip list --unbuilt` shows the ones still waiting.

**Demographics for one program.** `db query demographics --school <UNITID> --degree
<DEGREE_ID>` (over MCP, `degree_id` on `get_completion_demographics`) shows who graduated from
a program, for each IPEDS year. It looks up the CIP the program had that year, so it takes no
CIP filter, and no school filter but `--school`. Add `--major-num 1` to count each graduate
once and compare first majors with first majors. [The fields are explained
here](../design/CLI.md#db-query-demographics--who-earns-the-degrees). The answer says:

- whether each year's CIP was confirmed or guessed, and where it changed;
- which of the school's other programs are in the same numbers. IPEDS counts by CIP and award
  level, so it cannot tell a BS from a BA with the same CIP;
- that a minor is not counted by IPEDS, and that a concentration is counted with its major.

The award level comes from `--award-level`, or from `db cip set`, or from the degree type (BS
and BA are 5, MS is 7). For a certificate, give it yourself.

**Many at once.** `db cip import <file.csv>` reads the columns
`school,degree_id,cip_code,from,source,name,degree_type,award_level,note`. It only checks the
file unless you pass `--apply`.

A program that was imported with no `unitid` and no non-US reference cannot be named by
`db cip set`. Import it again with `--unitid` first. The `program_cips` table needs Postgres
15 or later, which Supabase provides.

---

## Configuration reference

| Config key | Description | Example |
|-----------|-------------|---------|
| `database.endpoint` | Supabase project URL | `https://abcdefgh.supabase.co` |
| `database.anon_key` | Anon (public) API key | `eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9...` |
| `database.enabled` | Turn every database feature off (`false`); set in the file, not with `config set` | `true` |

[config.md](../config.md) has the rest, and says where the configuration file is on each
system. The session is saved beside it, as `auth.json`; do not edit it.

---

## Troubleshooting

| Problem | Solution |
|---------|----------|
| `Database not configured` | Set `endpoint` and `anon_key` ([Step 3](#step-3--configure-nuanalytics)) |
| `401 Invalid API key` | `anon_key` is wrong. Copy the legacy **anon** key, which starts with `eyJ`, from **Settings → API Keys**. On a self-hosted stack it is `ANON_KEY` in `.env` |
| The session is for a different backend, or was made by a version before 0.8.0 | Run `nuanalytics db login`. A session works only with the endpoint it was made for |
| An error page when the login address opens | The OAuth provider is not turned on. Do [Step 7](#step-7--enable-an-oauth-provider-optional), or sign in with `db login --email <address>` |
| `refused the sign-in: Invalid login credentials` | The address or password is wrong, or the account has no password because it was created through OAuth. `--email` never creates an account |
| `refused the sign-in: Email not confirmed` | The account exists but its address was never confirmed. Confirm it in **Authentication → Users** |
| `--email` needs an interactive terminal | It asks for the password, so it cannot run in a script. Sign in once by hand; the saved session renews itself |
| GitHub error: `redirect_uri_mismatch` | Authorization callback URL in your GitHub OAuth App is not your endpoint followed by `/auth/v1/callback` |
| After sign-in, `site can't be reached` (Windows with WSL) | The Windows browser could not reach the tool inside WSL. Check that `WSL_DISTRO_NAME` is set in the WSL shell |
| After sign-in, the browser goes to the wrong site | Allow the return address: see the end of [Step 7c](#7c--check-that-it-works) |
| `signup_disabled` | There is no account with that email address. [Create it](#step-6--create-accounts-and-turn-sign-ups-off), using the address of the person's GitHub account |
| `access_denied` from OAuth | The provider or Supabase refused. The address bar has the reason, after `error_description` |
| `Login failed: Cannot create auth client` | Check that `database.endpoint` is right |
| `requires authentication` | Run `nuanalytics db login` |
| `42501 permission denied` | On a reference table such as `cip_codes`: those are [read-only](#the-reference-tables-are-read-only). On any other table: apply the schema again ([Step 4](#step-4--create-the-database-schema)) |
| `db doctor` says `PGRST_DB_MAX_ROWS` is capping responses, or a stored report looks short | [Raise the row limit](#raise-the-row-limit) |
| Timed out waiting for the browser | Sign-in was not finished within two minutes. Run `db login` again |
