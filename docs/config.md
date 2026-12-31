# Config Command

`nuanalytics config` reads and changes NuAnalytics settings. Settings come from several
places; this page says which wins, what each setting does, and the surprises.

## Where settings come from

First match wins:

1. **Command-line flags**, for one run (`--log-level debug`, `--metrics-dir ./out`).
2. **The project file**, `nuanalytics.toml` in the current directory.
3. **The user file**: `~/.config/nuanalytics/config.toml` on Linux,
   `~/Library/Application Support/nuanalytics/config.toml` on macOS,
   `%APPDATA%\nuanalytics\config.toml` on Windows. Debug builds read `dconfig.toml` in the
   same directory instead.
4. **Built-in defaults**, compiled into the binary.

A key a file mentions overrides the tiers below it, whatever its value — writing
`max_plans = 1000` or `verbose = false` in a project file takes effect even though both
equal a default. The one exception: **a blank string counts as not set**, so a blank
`endpoint` in one file never erases a working endpoint from another. To override a lower
tier, write a value; to say nothing, leave the key out or blank.

Surprises:

- **`config set` writes the user file, never the project file.** With a project file that
  sets the same key, `config set` succeeds and the project file still wins. Edit
  `nuanalytics.toml` directly to change a project setting.
- **`config set` and `config unset` change one key in the user file and nothing else.**
  Values from a project file or from flags are never copied into it. The confirmation names
  the file written, and adds a note when a `nuanalytics.toml` here outranks it. A user file
  that does not parse is reported and left as it is.
- **A project file with a mistake is ignored as a whole**, and every command then prints a
  warning that says what is wrong with it. Your own settings stay in force until it is
  fixed.
- **A project file can only name files inside its own folder.** `logging.file` and
  `database.auth_file` must be relative paths, without `..` or `$NU_ANALYTICS`. Any other
  value is ignored with a warning. Set such a path in the user file instead.
- **The user file is created on first run**, and settings added in a newer version are
  filled in from the defaults. Other users of the machine can usually read it. On Linux and
  macOS, once it holds `management_key` only you can. The sign-in session file is always
  readable only by you.

`nuanalytics db status` names the file that supplied the database endpoint, which is the
quickest way to see which tier is in effect.

A project file:

```toml
# nuanalytics.toml
[paths]
metrics_dir = "./metrics"
reports_dir = "./reports"

[logging]
level = "debug"

[degree_analysis]
max_plans = 10000
```

## Subcommands

### `config` / `config get [KEY]`

With no key, prints every setting. With a key, prints that value.

```bash
nuanalytics config
nuanalytics config get level
nuanalytics config get degree_analysis.max_plans
```

### `config set <KEY> <VALUE>`

Writes a value to the user file.

```bash
nuanalytics config set level debug
nuanalytics config set metrics_dir /path/to/metrics
nuanalytics config set database.endpoint https://supabase.example.org
```

### `config unset <KEY>`

Resets one value to its default, in the user file.

### `config reset`

Resets every value to its default, after asking for confirmation.

## Keys

Keys are accepted bare (`level`) or with their section (`logging.level`), and with `-` for `_`.

| Key | Section | Meaning |
|---|---|---|
| `level` | `logging` | Log level: `error`, `warn`, `info` or `debug`. |
| `file` | `logging` | Log file path. In the user file, `$NU_ANALYTICS` stands for the configuration directory. |
| `verbose` | `logging` | Extra detail on stdout (`true`/`false`). |
| `endpoint` | `database` | The backend's URL — a Supabase cloud project or a self-hosted stack. After changing it, sign in again with `db login`. |
| `anon_key` | `database` | The backend's anonymous key (older name: `token`, still read). It identifies the project; reading data also needs a signed-in session. |
| `auth_file` | `database` | Where `db login` saves the session. A session belongs to the endpoint it was made for: after changing `endpoint`, or upgrading from a version before 0.8.0, run `db login` once. In the user file it may use `$NU_ANALYTICS`. |
| `management_key` | `database` | A Supabase personal access token, used only by `db exec-sql` and plain `db bootstrap` on Supabase cloud. It opens your whole Supabase account, so `config` prints it as `********`. `config get management_key` prints it in full. |
| `project_ref` | `database` | The Supabase cloud project reference those two commands use. Leave blank for a self-hosted backend. |
| `enabled` | `database` | `false` turns every database feature off. Default `true`. Before 0.9, a file that did not name it could be saved with `false`: if a command says that the database is disabled, set it to `true`. |
| `metrics_dir` | `paths` | Where `planner` and `degree analyze` write metrics. |
| `reports_dir` | `paths` | Where reports are written. |
| `prerequisite_chain_threshold` | `audit` | `degree audit` flags prerequisite chains at least this long. Default 4. |
| `prerequisite_share_warning` | `audit` | `degree audit` warns when less than this part of the courses have a prerequisite recorded. Default 0.15. |
| `prerequisite_share_note` | `audit` | From there up to this part it adds a note. Default 0.25. |
| `calc_strategy` | `degree_analysis` | `median` (default) or `mean`: which one `degree analyze` and the HTML reports show where there is [room for one](degree.md#median-and-mean). Both are always stored. |
| `max_plans` | `degree_analysis` | The most plans `degree analyze` analyzes. A degree with more is sampled; [Which plans](degree.md#which-plans) says how. Default 1000. |
| `sample_plan_count` | `degree_analysis` | How many random plans to export in full (term schedules and CSVs). Statistics use every analyzed plan regardless. Default 5. |
| `ignore_duplicates` | `degree_analysis` | Skip a plan whose set of courses equals one already analyzed. Default `true`. |
| `elective_min_options` | `degree_analysis` | For `degree analyze` and `db report`: how many options a requirement must offer for its credits to count as elective. A choice from fewer is an either/or. [Requirement metrics](requirement-metrics.md) explains the figures it changes. Over MCP it is an argument of `analyze_degree` and `compare_degrees` instead, and the reports made there use 5. Default 5. |
| `sampling_strategy` | `degree_analysis` | Which plans to analyze when there are more than `max_plans`: `shuffled` (default), a random sample, or `sequential`, the first ones in order, which favours the options listed first. `stratified` is accepted but behaves as `shuffled`. |

`project_ref` is never derived from `endpoint`: a custom-domain cloud project has no
`.supabase.co` in its URL, and a self-hosted host would give a meaningless value.

## Command-line overrides

These flags apply to one run and are never saved:

| Flag | Overrides |
|---|---|
| `--log-level <LEVEL>`, `--config-level <LEVEL>` | `logging.level` |
| `-v`, `--verbose`; `--config-verbose <true\|false>` | `logging.verbose` |
| `--debug` | debug logging plus runtime debug output |
| `--log-file <PATH>`, `--config-log-file <PATH>` | `logging.file` |
| `--db-endpoint <URL>`, `--config-db-endpoint <URL>` | `database.endpoint` |
| `--db-anon-key <KEY>`, `--config-db-anon-key <KEY>` | `database.anon_key` |
| `--metrics-dir <DIR>` | `paths.metrics_dir` |
| `--reports-dir <DIR>` | `paths.reports_dir` |

They go before the subcommand:

```bash
nuanalytics --log-level debug planner input.csv
nuanalytics --db-endpoint http://localhost:8000 db status
```

## The built-in defaults

Two default files are compiled in: `src/assets/DefaultCLIConfigRelease.toml` for release
builds and `DefaultCLIConfigDebug.toml` for debug builds. They differ only in where output
goes and how chatty they are:

| | release | debug |
|---|---|---|
| `logging.level` | `warn` | `debug` |
| `logging.file` | `$NU_ANALYTICS/nuanalytics.log` | `.debug/nuanalytics.debug.log` |
| `logging.verbose` | `false` | `true` |
| `database.auth_file` | `$NU_ANALYTICS/auth.json` | `.debug/dauth.json` |
| `paths.metrics_dir` | `./metrics` | `.debug/metrics` |
| `paths.reports_dir` | `./reports` | `.debug/reports` |
| `degree_analysis.sample_plan_count` | 5 | 3 |

Both leave `endpoint` and `anon_key` blank. Until you set them, the database commands report
`Database not configured. Set endpoint and anon_key in [database] config.` Every other
feature works with no backend.

**Contributors: keep them blank.** This repository is public. A blank endpoint or key in a
user's file is also filled in from the defaults and saved, so a value here would point other
people's installations at that backend.

## Common tasks

Point at a backend and sign in:

```bash
nuanalytics config set database.endpoint https://supabase.example.org
nuanalytics config set database.anon_key <anon key>
nuanalytics db login --email you@example.org      # or `db login` for OAuth
nuanalytics db status
```

See [Database setup](database/setup.md) for standing up the backend itself.

Log to a file while investigating a problem:

```bash
nuanalytics config set file ~/logs/nuanalytics.log
nuanalytics config set level debug
```

Analyze more plans per degree:

```bash
nuanalytics config set degree_analysis.max_plans 10000
```
