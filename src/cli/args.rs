//! CLI argument definitions for `NuAnalytics`

use clap::{builder::BoolishValueParser, Parser, Subcommand, ValueEnum};
#[cfg(feature = "database")]
use nu_analytics::core::query::graduates::AtSchool;
use std::path::PathBuf;

use nu_analytics::config::ConfigOverrides;
use nu_analytics::logger::Level;

/// Default number of concurrent worker processes for `degree analyze` on a
/// multi-file batch. A small, machine-independent default that keeps memory
/// bounded while still overlapping I/O-bound scrape conversions.
pub const DEFAULT_ANALYZE_JOBS: usize = 8;

/// CLI log level argument
///
/// Represents log levels that can be passed via CLI arguments. Converts to lowercase
/// strings for config storage and to `nu_analytics::logger::Level` for runtime use.
#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub enum LogLevelArg {
    /// Error-level logging
    Error,
    /// Warning-level logging
    Warn,
    /// Info-level logging
    Info,
    /// Debug-level logging
    Debug,
}

impl From<LogLevelArg> for Level {
    fn from(arg: LogLevelArg) -> Self {
        match arg {
            LogLevelArg::Error => Self::Error,
            LogLevelArg::Warn => Self::Warn,
            LogLevelArg::Info => Self::Info,
            LogLevelArg::Debug => Self::Debug,
        }
    }
}

impl std::fmt::Display for LogLevelArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let as_str = match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        };
        write!(f, "{as_str}")
    }
}

/// Report format argument for CLI
///
/// Specifies the output format for curriculum reports.
#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub enum ReportFormatArg {
    /// A web page with an interactive graph
    Html,
    /// Markdown
    Md,
    /// PDF, made with headless Chrome or Chromium
    Pdf,
}

/// The summary statistic recorded with a run; reports carry both regardless
#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq, Default)]
pub enum CalcStrategyArg {
    /// Median (default) - robust to outliers
    #[default]
    Median,
    /// Mean - arithmetic average
    Mean,
}

impl std::fmt::Display for CalcStrategyArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Median => write!(f, "median"),
            Self::Mean => write!(f, "mean"),
        }
    }
}

/// Sampling strategy for plan enumeration
#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq, Default)]
pub enum SamplingStrategyArg {
    /// The first plans in order, which favours the options listed first
    Sequential,
    /// A random sample of all plans (default). The same degree gives the same sample
    #[default]
    Shuffled,
    /// Not implemented: behaves as shuffled
    Stratified,
}

impl std::fmt::Display for SamplingStrategyArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sequential => write!(f, "sequential"),
            Self::Shuffled => write!(f, "shuffled"),
            Self::Stratified => write!(f, "stratified"),
        }
    }
}

impl ReportFormatArg {
    /// Get the file extension for this format
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Md => "md",
            Self::Pdf => "pdf",
        }
    }

    /// Try to infer format from a file extension
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_lowercase().as_str() {
            "html" | "htm" => Some(Self::Html),
            "md" | "markdown" => Some(Self::Md),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }
}

impl std::fmt::Display for ReportFormatArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.extension())
    }
}

#[derive(Debug, Subcommand)]
pub enum ConfigSubcommand {
    /// Display configuration values.
    ///
    /// If a KEY is provided, displays only that configuration value.
    /// If no KEY is provided, displays all configuration values.
    Get {
        /// Optional configuration key to display (e.g., `level`, `file`, `out_dir`)
        #[arg(value_name = "KEY")]
        key: Option<String>,
    },
    /// Set a configuration value.
    Set {
        /// Configuration key to set
        #[arg(value_name = "KEY")]
        key: String,
        /// Value to set
        #[arg(value_name = "VALUE")]
        value: String,
    },
    /// Unset a configuration value.
    Unset {
        /// Configuration key to unset
        #[arg(value_name = "KEY")]
        key: String,
    },
    /// Reset configuration to defaults (requires confirmation).
    Reset,
}

/// The file format `degree convert` writes.
#[derive(Copy, Clone, PartialEq, Eq, clap::ValueEnum, Debug)]
pub enum DegreeFormat {
    /// Unified degree JSON, the form the database stores.
    Json,
    /// The same degree as YAML, which is easier to edit by hand.
    Yaml,
}

impl DegreeFormat {
    /// Suffix this format writes, replacing the input file's stem extension.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Json => "unified.json",
            Self::Yaml => "unified.yaml",
        }
    }
}

/// Subcommands of `nuanalytics degree`. Each takes its own files and flags.
#[derive(Debug, Subcommand)]
pub enum DegreeSubcommand {
    /// Check a degree file's structure, requirements, prerequisites and cross-listings.
    Validate {
        /// Degree files (YAML or JSON) to validate. A file that fails does not stop the
        /// others.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,
        /// Report a pattern that matches no listed course as a warning, not an
        /// error. For pools the degree does not enumerate, such as a gen-ed
        /// `select` over `"HUM:100+"`; the MCP `validate_degree` takes the same
        /// option.
        #[arg(long)]
        allow_unmatched_patterns: bool,
    },

    /// Print the course prerequisite graph for a degree program.
    PrintGraph {
        /// Degree files (YAML or JSON) to print.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,
    },

    /// Validate a degree, list curriculum warnings, and score likely mistakes in the document.
    ///
    /// The warnings are upper-level courses with no prerequisites, major courses at the end of
    /// a long prerequisite chain, and few prerequisites recorded. The score is 0 for a document
    /// without signs of a mistake. Several files are ranked by which to look at first.
    Audit {
        /// Degree files (YAML or JSON) to audit.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,
    },

    /// Generate a degree's plans, compute their metrics, and write a report.
    ///
    /// Plans differ in their `major` and `elective` choices. `supporting` and `gen_ed`
    /// requirements, and any without a category, use one fixed choice in every plan.
    Analyze {
        /// Degree files (YAML or JSON) to analyze. Leave out only with `--from-db`.
        #[arg(value_name = "FILES", num_args = 0..)]
        files: Vec<PathBuf>,

        /// Analyze one program stored in the database instead of a file. NAME is an exact
        /// `program_key`, an exact `degree_id`, or part of the program's name. If several
        /// programs match, they are listed and nothing is analyzed.
        #[cfg(feature = "database")]
        #[arg(long, value_name = "NAME")]
        from_db: Option<String>,

        /// Which figure to show for a metric where there is room for one. The report JSON
        /// always has both
        #[arg(long, value_enum, value_name = "STRATEGY")]
        calc_strategy: Option<CalcStrategyArg>,

        /// Which plans to analyze when there are more than `--max-plans`
        #[arg(long, value_enum, value_name = "STRATEGY")]
        sampling_strategy: Option<SamplingStrategyArg>,

        /// Number of random plans to export in full (default: 5)
        #[arg(long, value_name = "COUNT")]
        sample_plans: Option<usize>,

        /// Most plans to analyze; a degree with more is sampled (default: 1000)
        #[arg(long, value_name = "COUNT")]
        max_plans: Option<usize>,

        /// Options a requirement must offer for its credits to count as elective. A choice
        /// from fewer, such as "MATH 156 or 160", is an either/or (default: 5)
        #[arg(long, value_name = "COUNT")]
        elective_min_options: Option<usize>,

        /// Also analyze plans with the same courses as one already analyzed
        #[arg(long)]
        full_run: bool,

        /// Override reports output directory (from config)
        #[arg(long, value_name = "DIR")]
        report_dir: Option<PathBuf>,

        /// Override metrics output directory (from config)
        #[arg(long, value_name = "DIR")]
        metrics_dir: Option<PathBuf>,

        /// Skip the CSV files: the plan CSVs and the batch `index.csv` row. The report JSON
        /// and summary are still written; `--no-metrics` skips those too
        #[arg(long)]
        no_csv: bool,

        /// Write no metrics files: no report JSON, summary, plan CSVs, index row or
        /// `--school` roll-up. With `--no-report`, a run writes no output files (a worker
        /// pool still records failed degrees in `failures.log`)
        #[arg(long)]
        no_metrics: bool,

        /// Skip HTML report generation
        #[arg(long)]
        no_report: bool,

        /// Add a section to the HTML report about who graduates from the program, compared with
        /// the whole school. The numbers are the IPEDS completions in the database, so this
        /// needs a database.
        ///
        /// The school is the degree's own (`unitid`). Give its IPEDS code for a degree that does
        /// not name one, or to look at another school: with the `=` sign, or the code would be
        /// read as a file. The code is for every file given.
        ///
        /// Example: --include-demographics=126818
        #[cfg(feature = "database")]
        #[arg(
            long,
            value_name = "UNITID",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "own",
            value_parser = school_code,
            conflicts_with_all = ["no_report", "target_course"]
        )]
        include_demographics: Option<AtSchool>,

        /// Courses every plan must contain (comma-separated).
        ///
        /// A requirement that an included course satisfies is locked to it. The others stay
        /// open.
        ///
        /// Example: --include "CS3500,MATH2331,PHIL1145"
        #[arg(long, value_name = "COURSES", value_delimiter = ',')]
        include: Option<Vec<String>>,

        /// Number of files to analyze at once, each in its own process, so one that runs out
        /// of memory cannot stop the others. Applies only when several files are given;
        /// `-j 1` runs them one after another with full output for each.
        #[arg(short = 'j', long, value_name = "N", default_value_t = DEFAULT_ANALYZE_JOBS)]
        jobs: usize,

        /// Treat all input files as programs of one school and also emit a
        /// combined `<school>_school_report.json` rolling up degree-level
        /// metrics across the programs. The value is the school name.
        #[arg(long, value_name = "NAME")]
        school: Option<String>,

        /// Report which term a course lands in across the analyzed plans, as
        /// JSON on stdout, instead of writing reports. The plans are the ones
        /// `degree analyze` would analyze with the same options. Works with
        /// `--from-db`; always runs in-process, whatever `--jobs` says.
        ///
        /// Example: --target-course CSE475
        #[arg(long, value_name = "COURSE_ID")]
        target_course: Option<String>,

        /// With `--target-course`, also write the degree's report JSON — the
        /// `<degree>_report.json` a normal run writes — to this path, with
        /// the course's statistics under `analysis.target_course_stats`.
        ///
        /// Example: `--metrics-out metrics/tulane-cmps2200.json`
        #[arg(long, value_name = "PATH", requires = "target_course")]
        metrics_out: Option<PathBuf>,
    },

    /// Reduce a degree to one prerequisite path per course.
    ///
    /// Where a prerequisite or a `select` list offers alternatives, only the one with the
    /// shortest path is kept. Alternatives in a protected subject are all kept: the
    /// degree's `major_subjects`, plus any subject given with `--keep-all`.
    ///
    /// Comments in a YAML input are lost.
    #[command(after_long_help = "Examples:\n\
            \x20 # Protect the major subjects, write next to the input\n\
            \x20 nuanalytics degree trim samples/degrees/neu-khoury-bscs-boston.yaml\n\n\
            \x20 # Also keep the MATH alternatives, write to a chosen file\n\
            \x20 nuanalytics degree trim degree.yaml --keep-all MATH -o degree.trim.yaml\n\n\
            \x20 # Several files, all written to one directory\n\
            \x20 nuanalytics degree trim samples/degrees/*.yaml -o trimmed/\n\n\
            \x20 # Choose these courses wherever they are an option\n\
            \x20 nuanalytics degree trim degree.yaml --include \"MATH2331,PHIL1145\"")]
    Trim {
        /// Degree files (YAML or JSON) to trim.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,

        /// Where to write the result. Without it, each file is written next to its input as
        /// `<input-stem>_trimmed.<ext>`.
        ///
        /// Give a file path for one input. Give a directory (one that exists, or a path
        /// ending in `/`) for several: each is written there as
        /// `<input-stem>_trimmed.<ext>`.
        ///
        /// An input file is never overwritten.
        #[arg(short, long, value_name = "PATH")]
        out: Option<PathBuf>,

        /// More subjects to protect, besides the degree's `major_subjects`. Repeat it, or
        /// separate them with commas (`--keep-all MATH,PHIL`).
        #[arg(long, value_name = "SUBJECT", value_delimiter = ',')]
        keep_all: Vec<String>,

        /// Courses to choose wherever they are one of the alternatives (comma-separated).
        #[arg(long, value_name = "COURSES", value_delimiter = ',')]
        include: Option<Vec<String>>,
    },

    /// Convert degree files between unified JSON and YAML.
    ///
    /// Reads unified JSON, YAML, or scraped ai-landscape program JSON, and detects which.
    /// Problems in the data, such as assumed credits, are printed and kept in the output
    /// as `conversion_warnings`.
    Convert {
        /// Program files to convert.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,

        /// Where to write the result: a file for one input, or a directory for several.
        /// Without it, each file is written next to its input as
        /// `<input-stem>.unified.json` (or `.unified.yaml`).
        #[arg(short, long, value_name = "PATH")]
        out: Option<PathBuf>,

        /// Pretty-print the JSON output (default is compact, one line).
        #[arg(long)]
        pretty: bool,

        /// The format to write.
        #[arg(long, value_name = "FORMAT", default_value = "json")]
        format: DegreeFormat,
    },

    /// Print the JSON Schema for the unified degree format.
    ///
    /// Useful for validating unified JSON files in other tools/pipelines.
    /// Writes to `-o <path>` if given, otherwise prints to stdout.
    Schema {
        /// Write the schema to this file instead of stdout.
        #[arg(short, long, value_name = "PATH")]
        out: Option<PathBuf>,
    },

    /// Reduce degree files to a plain list of courses, for comparing two versions of one.
    ///
    /// Reads the same formats as `degree convert`. Writes one `<stem>.normalized.json` per
    /// program, with each course's prerequisites as a list of alternatives.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics degree normalize program.unified.json -o out/\n\
            \x20 nuanalytics degree normalize samples/degrees/neu-khoury-bscs-boston.yaml -o out/")]
    Normalize {
        /// Source file(s). Shell wildcards are expanded by the shell.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<PathBuf>,

        /// Output destination. Without `-o`, each normalized file is written
        /// next to its input as `<stem>.normalized.json`. With `-o`, the value
        /// is a file (single non-cluster input only) or a directory.
        #[arg(short, long, value_name = "PATH")]
        out: Option<PathBuf>,

        /// Pretty-print the JSON output (default is compact, one line).
        #[arg(long)]
        pretty: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage configuration.
    ///
    /// If no subcommand is provided, displays all configuration values.
    Config {
        #[command(subcommand)]
        subcommand: Option<ConfigSubcommand>,
    },
    /// Analyze curriculum CSV files: metrics, a term schedule and a report.
    ///
    /// Writes a CSV with the metrics added and an HTML report for each file.
    #[command(after_long_help = "Examples:\n\
            \x20 # Metrics CSV and HTML report for two files\n\
            \x20 nuanalytics planner a.csv b.csv\n\n\
            \x20 # Only the HTML report, at a chosen path\n\
            \x20 nuanalytics planner a.csv -o report.html\n\n\
            \x20 # Only the metrics CSV\n\
            \x20 nuanalytics planner a.csv --no-report\n\n\
            \x20 # A Markdown report in a chosen directory\n\
            \x20 nuanalytics planner a.csv --report-format md --report-dir ./docs")]
    Planner {
        /// Paths to curriculum CSV files (supports multiple)
        #[arg(value_name = "FILES", num_args = 1..)]
        input_files: Vec<std::path::PathBuf>,

        /// Output files, one for each input and in the same order
        ///
        /// The extension decides what is written: `.csv` writes only the metrics, and
        /// `.html`, `.md` or `.pdf` writes only the report.
        #[arg(short, long, value_name = "FILES", num_args = 1..)]
        output: Vec<std::path::PathBuf>,

        /// Report format (default: html). It wins over the extension given to `-o`
        #[arg(long, value_enum, value_name = "FORMAT")]
        report_format: Option<ReportFormatArg>,

        /// The Chrome or Chromium to make PDF reports with. Found automatically if omitted
        #[arg(long, value_name = "COMMAND")]
        pdf_converter: Option<String>,

        /// Override reports output directory (from config)
        #[arg(long, value_name = "DIR")]
        report_dir: Option<std::path::PathBuf>,

        /// Override metrics output directory (from config)
        #[arg(long, value_name = "DIR")]
        metrics_dir: Option<std::path::PathBuf>,

        /// Target credits per term for scheduling (default: 15.0)
        #[arg(long, value_name = "CREDITS")]
        term_credits: Option<f32>,

        /// Skip CSV metrics generation
        #[arg(long)]
        no_csv: bool,

        /// Skip report generation
        #[arg(long)]
        no_report: bool,
    },
    /// Validate, analyze, audit, trim, or convert a degree program (YAML or JSON).
    ///
    /// Every subcommand reads YAML or unified JSON and detects which.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics degree validate samples/degrees/neu-khoury-bscs-boston.yaml\n\
            \x20 nuanalytics degree analyze samples/degrees/csu-cs-bscs-general.yaml\n\
            \x20 nuanalytics degree trim samples/degrees/neu-khoury-bscs-boston.yaml\n\
            \x20 nuanalytics degree convert degree.yaml -o degree.unified.json\n\
            \x20 nuanalytics degree schema -o degree.schema.json")]
    Degree {
        #[command(subcommand)]
        subcommand: DegreeSubcommand,
    },
    /// Manage the `NuAnalytics` database (IPEDS data, status, import).
    #[cfg(feature = "database")]
    Db {
        /// Database subcommand to run
        #[command(subcommand)]
        subcommand: DbSubcommand,
    },
    /// Run the MCP (Model Context Protocol) server.
    ///
    /// Starts a server that exposes `NuAnalytics` tools for AI model integration
    /// via stdio transport. Compatible with Claude Desktop, Claude Code, and
    /// any MCP-compatible client.
    #[cfg(feature = "mcp")]
    #[command(long_about = "Run the MCP (Model Context Protocol) server.\n\n\
            Starts a server that exposes NuAnalytics tools for AI model integration\n\
            via stdio transport. Compatible with Claude Desktop, Claude Code, and\n\
            any MCP-compatible client. `--list-tools` prints the tools it serves.\n\n\
            Every tool only reads, except `import_degree`, which writes to the\n\
            database and is served only with `--allow-writes`.\n\n\
            Examples:\n\
            \x20 nuanalytics mcp\n\
            \x20 nuanalytics mcp --list-tools\n\
            \x20 nuanalytics mcp --allow-writes\n\
            \x20 npx @modelcontextprotocol/inspector nuanalytics mcp")]
    Mcp {
        /// Also serve the tools that write to the database (`import_degree`).
        #[arg(long)]
        allow_writes: bool,
        /// Print the tools the server would serve, and exit.
        #[arg(long)]
        list_tools: bool,
    },
    /// Initialize a new `NuAnalytics` research project directory.
    ///
    /// Writes `.mcp.json`, which registers the `NuAnalytics` MCP server, and
    /// `.claude/` with five skills: degree authoring, review, analysis, the
    /// stored programs, and IPEDS research. Running `claude` in the directory
    /// picks both up; accept the trust prompt once so its settings apply.
    #[command(
        long_about = "Initialize a new NuAnalytics research project directory.\n\n\
            Creates <DIR> if it does not exist and scaffolds:\n\
            \x20 .mcp.json                   registers the MCP server with Claude Code\n\
            \x20 .claude/settings.json       approves that server\n\
            \x20 .claude/skills/             five skills for Claude Code\n\
            \x20 degrees/                    workspace for degree YAML files\n\
            \x20 plans/                      workspace for curriculum CSV plans\n\
            \x20 nuanalytics.toml            this project's settings (override yours)\n\
            \x20 README.md                   one-page orientation\n\n\
            If any target file already exists, init aborts unless --force is set.\n\n\
            Examples:\n\
            \x20 nuanalytics init my-cs-study\n\
            \x20 nuanalytics init ./projects/curriculum-2026 --force"
    )]
    Init {
        /// Target directory to scaffold (created if it does not exist).
        #[arg(value_name = "DIR")]
        dir: std::path::PathBuf,

        /// Overwrite existing files in `<DIR>`. Without this, init aborts if
        /// any target file already exists.
        #[arg(long)]
        force: bool,
    },
}

/// `--institution-ref`: `<country>:<slug>`, normalized to a lowercase prefix.
#[cfg(feature = "database")]
fn parse_institution_ref_arg(s: &str) -> Result<String, String> {
    nu_analytics::database::import::parse_institution_ref(s).map(|r| r.reference)
}

/// Database management subcommands
#[cfg(feature = "database")]
#[derive(Debug, Subcommand)]
pub enum DbSubcommand {
    /// Sign in to Supabase and save the session for database operations.
    ///
    /// There are two ways. OAuth, the default, opens your browser to sign in with a
    /// provider such as GitHub; whoever runs the backend must have enabled that provider. A
    /// password (`--email`) needs no provider. It is prompted for, never passed as an
    /// argument.
    ///
    /// Password sign-in never creates an account. OAuth creates one on first use, unless
    /// the backend has sign-ups turned off.
    ///
    /// A session belongs to the `database.endpoint` it was made for. Sign in again after
    /// changing the endpoint.
    ///
    /// Set `database.endpoint` and `database.anon_key` first.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db login                           # OAuth with GitHub\n\
            \x20 nuanalytics db login --provider google\n\
            \x20 nuanalytics db login --email you@example.edu   # prompts for a password")]
    Login {
        /// OAuth provider to use (github, google, gitlab, discord, azure, ...). Default: github.
        #[arg(long, value_name = "PROVIDER", conflicts_with = "email")]
        provider: Option<String>,
        /// Sign in with this email address and a prompted password instead of OAuth.
        #[arg(long, value_name = "ADDRESS")]
        email: Option<String>,
    },
    /// Remove the locally saved session token. Revokes nothing server-side.
    ///
    /// This deletes the auth file and nothing else. The access token stays valid at the
    /// backend until it expires (up to an hour), and the refresh token is not revoked, so
    /// this is not an offboarding step. To remove someone's access, delete their
    /// `auth.users` row on the backend.
    Logout,
    /// Show the currently signed-in user (if any).
    Whoami,
    /// Execute an SQL file via the Supabase Management API. Cloud projects only.
    ///
    /// It can change tables and data. To read, use `db query --sql <FILE>`, which works on
    /// any deployment. A self-hosted stack has no Management API: apply SQL to it with
    /// `psql -f <file>`.
    ///
    /// It needs `database.project_ref`, the project's reference, and
    /// `database.management_key`, a personal access token from
    /// <https://supabase.com/dashboard/account/tokens>. The reference is never guessed from
    /// `database.endpoint`.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics config set database.project_ref <ref>\n\
            \x20 nuanalytics config set database.management_key <token>\n\
            \x20 nuanalytics db exec-sql docs/database/programs-schema.sql")]
    ExecSql {
        /// Path to the SQL file to execute
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
    },
    /// Report the configured backend, which config file supplied it, session validity,
    /// and whether an authenticated read succeeds. Exits 1 when the read fails.
    Status,
    /// Apply the schema and seed files a deployment needs, in the order they require.
    ///
    /// On Supabase cloud it applies the files itself, once `database.project_ref` and
    /// `database.management_key` are set. For a self-hosted stack, `--print` writes the
    /// files in order for you to pipe to `psql`.
    ///
    /// It is safe to run again on a database that already has the schema.
    #[command(after_long_help = "Examples:\n\
            \x20 # Supabase cloud\n\
            \x20 nuanalytics db bootstrap\n\n\
            \x20 # Any database psql can reach\n\
            \x20 nuanalytics db bootstrap --print | psql -v ON_ERROR_STOP=1 \"$DATABASE_URL\"\n\n\
            \x20 # A self-hosted stack, through its database container\n\
            \x20 nuanalytics db bootstrap --print | docker exec -i supabase-db \\\n\
            \x20   psql -U postgres -d postgres -v ON_ERROR_STOP=1\n\n\
            \x20 # Read it first\n\
            \x20 nuanalytics db bootstrap --print > schema.sql")]
    Bootstrap {
        /// Write the combined SQL to stdout instead of applying it. Works for any
        /// deployment and makes no network calls.
        #[arg(long)]
        print: bool,
    },
    /// Check the stored data against the IPEDS file it was imported from.
    ///
    /// `db doctor` asks whether the backend is set up correctly; this asks whether the
    /// numbers in it are right.
    ///
    /// For an institutions file (HD) it compares every column of every institution, and
    /// says which Carnegie classification year the stored values came from. The table holds
    /// one row per institution whatever the year, so only the newest HD file can match.
    ///
    /// For a completions file (`C_A`) it compares that year's row count, and every column
    /// for a sample of institutions.
    ///
    /// It reads the file with the importer's own code, so it cannot find a mistake in how
    /// the file is read. Exits 1 if anything disagrees.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db validate ~/ipeds/HD2025.zip --year 2025\n\
            \x20 nuanalytics db validate ~/ipeds/C2025_A.zip --year 2025")]
    Validate {
        /// IPEDS survey file to compare against — `.csv` or `.zip`.
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
        /// Survey year the file is from.
        #[arg(long, value_name = "YEAR")]
        year: u16,
    },
    /// Drop old analysis runs, keeping a bounded history per program.
    ///
    /// Importing a program again adds a run and keeps the old ones. This removes old runs.
    ///
    /// The history is counted per program and variant, so new `full` runs never push out a
    /// program's only `trimmed` run. It says what it will remove before removing it.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db prune --keep 3 --dry-run\n\
            \x20 nuanalytics db prune --keep 3\n\
            \x20 nuanalytics db prune --analyzer-version 0.5.3")]
    Prune {
        /// Keep this many newest runs per program and variant; delete older ones.
        #[arg(long, value_name = "N", conflicts_with = "analyzer_version")]
        keep: Option<usize>,

        /// Delete every run made by this analyzer version, whatever its age. For a version
        /// that computed something wrongly. It can remove a program's only run.
        #[arg(long, value_name = "VERSION")]
        analyzer_version: Option<String>,

        /// Report what would be deleted and stop.
        #[arg(long)]
        dry_run: bool,
    },
    /// Check a whole backend: configuration, access without signing in, session, schema and
    /// data.
    ///
    /// The checks run in order, and one that cannot run because an earlier one failed is
    /// marked as skipped. The schema checks need a signed-in session. Exits 1 if any check
    /// fails; a warning does not count as a failure.
    Doctor,
    /// Read the database: schools, degrees, analysis metrics, IPEDS demographics, CIP codes, or the lookup tables.
    ///
    /// It only reads. Results print as JSON; `--format table` prints columns for a terminal.
    ///
    /// The subcommands answer common questions. For anything else, `--sql` runs one SELECT
    /// from a file.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db query schools --state HI\n\
            \x20 nuanalytics db query schools --with-programs --format table\n\
            \x20 nuanalytics db query degrees --school 141574\n\
            \x20 nuanalytics db query metrics --degree <PROGRAM_KEY> --variant trimmed\n\
            \x20 nuanalytics db query demographics --school 141574 --cip 11. --award-level 5 --major-num 1\n\
            \x20 nuanalytics db query cip --search computer\n\
            \x20 nuanalytics db query lookup --table carnegie_class\n\
            \x20 nuanalytics db query --sql ./report.sql --max-rows 500")]
    Query {
        #[command(subcommand)]
        subcommand: Option<QuerySubcommand>,
        /// Run one read-only SELECT read from FILE.
        ///
        /// The database itself refuses any write in it. To change data or tables, use
        /// `db exec-sql` (Supabase cloud) or `psql`.
        #[arg(long, value_name = "FILE")]
        sql: Option<std::path::PathBuf>,
        /// Row cap for `--sql` (default 1000, max 10000).
        ///
        /// The result comes back as a single JSON value, so the backend's own row limit
        /// does not apply to it — without a cap a broad query returns one huge payload.
        #[arg(long = "max-rows", value_name = "N", requires = "sql")]
        max_rows: Option<usize>,
        /// Output format: `json` (default, machine-readable) or `table`.
        #[arg(long, value_enum, default_value = "json", global = true)]
        format: crate::output::OutputFormat,
    },
    /// Record the CIP codes schools confirm for their programs.
    ///
    /// A CIP is the federal code for a field of study. Most stored ones are guesses made
    /// from a program's name. One recorded here belongs to the program (a school and a
    /// `degree_id`), so it covers every catalog year. It corrects the programs already
    /// stored, and later imports use it. A program that is not stored yet can be recorded
    /// too.
    ///
    /// When a school changes a program's CIP, record the new one with `--from 2024-2025`.
    /// Without `--from`, a CIP applies to all years.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db cip set <UNITID> <DEGREE_ID> 11.0701 --source \"registrar\"\n\
            \x20 nuanalytics db cip set <UNITID> <DEGREE_ID> 11.0102 --from 2024-2025 --source \"catalog\"\n\
            \x20 nuanalytics db cip list --school <UNITID> --format table\n\
            \x20 nuanalytics db cip import confirmed.csv    # a dry run; add --apply to write")]
    Cip {
        /// The `db cip` subcommand to run.
        #[command(subcommand)]
        subcommand: CipSubcommand,
    },
    /// Generate the degree analysis report (HTML) for a stored program.
    ///
    /// It uses the stored analysis run, so its numbers match `db query metrics`. A fresh run
    /// can differ from the stored one if the settings or the analyzer version differ.
    ///
    /// It asks for anything missing or ambiguous. In a script, pass `--school`, `--degree`
    /// and `--variant`: without a terminal it lists the candidates and exits 1.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db report --school 141574\n\
            \x20 nuanalytics db report --school hawaii --variant trimmed -o ./reports\n\
            \x20 nuanalytics db report --school 141574 --degree \"computer science\" -o out.html")]
    Report {
        /// IPEDS unitid, a reference such as `ca:university-of-toronto` for a school outside
        /// the US, or part of the institution name (case-insensitive).
        #[arg(long, value_name = "ID|NAME")]
        school: Option<String>,

        /// Narrow to one degree when a school has several: program key, degree id, or
        /// part of the degree name. An exact program key needs no `--school`.
        #[arg(long, value_name = "PATTERN")]
        degree: Option<String>,

        /// Which analysed variant to report, e.g. `full` or `trimmed`.
        #[arg(long, value_name = "NAME")]
        variant: Option<String>,

        /// Where to write the report. A path ending in `.html` is the file to write;
        /// anything else is a directory, created if needed, holding
        /// `<degree-id>-analysis.html`. Defaults to the current directory.
        #[arg(short = 'o', long, value_name = "PATH")]
        output: Option<std::path::PathBuf>,

        /// Add a section about who graduates from the program, compared with the whole school,
        /// from the IPEDS completions in the database.
        ///
        /// The school is the one the program is stored for, or the one with the IPEDS code
        /// given after an `=` sign. When something else has to be asked, this is asked too.
        #[arg(
            long,
            value_name = "UNITID",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "own",
            value_parser = school_code
        )]
        include_demographics: Option<AtSchool>,
    },
    /// Import IPEDS data from locally downloaded CSV or ZIP files into Supabase.
    ///
    /// IPEDS is the U.S. Department of Education's college data. Two files are used for each
    /// year: `HD{year}` (the institutions) and `C{year}_A` (the degrees they awarded), as
    /// `.csv` or `.zip`. Download them from <https://nces.ed.gov/ipeds/use-the-data>.
    ///
    /// Every completions row is stored, about 300,000 a year. Importing a year again
    /// updates it.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db ipeds-import --year 2024 --dir ./ipeds/\n\
            \x20 nuanalytics db ipeds-import --year 2024 --institutions HD2024.zip --completions C2024_A.zip")]
    IpedsImport {
        /// Directory holding that year's CSV or ZIP files, found by name
        #[arg(long, value_name = "DIR")]
        dir: Option<std::path::PathBuf>,
        /// Path to the HD (institutions) CSV or ZIP file
        #[arg(long, value_name = "FILE")]
        institutions: Option<std::path::PathBuf>,
        /// Path to the `C_A` (completions) CSV or ZIP file
        #[arg(long, value_name = "FILE")]
        completions: Option<std::path::PathBuf>,
        /// Import an HD file older than the data already stored.
        ///
        /// There is one row per institution, so an older file would replace current values
        /// with old ones. Without this flag that is refused. Completions are not affected:
        /// they are stored per year.
        #[arg(long)]
        force: bool,
        /// IPEDS survey year: the one in the file name. `C2024_A` is 2024, and counts
        /// awards from 2023-2024. Every row is stored under it.
        #[arg(long)]
        year: u16,
    },
    /// Store degree programs and their analysis in the database.
    ///
    /// A `*_report.json` from `degree analyze` stores the program and its analysis run. A
    /// plain degree file (YAML or JSON) stores only the program.
    ///
    /// If the program is already stored and the new document differs, nothing is stored
    /// unless you pass `--replace` (or `--force`, for a program marked verified). Replacing
    /// it removes courses and requirements the new document no longer has, and keeps
    /// earlier analysis runs.
    ///
    /// With several files, one that fails does not stop the others. Files that failed or
    /// were blocked are listed in `import_failures.log` with the reason, and the command
    /// exits 1.
    #[command(after_long_help = "Examples:\n\
            \x20 nuanalytics db import metrics/neu-khoury-bscs-boston_report.json\n\
            \x20 nuanalytics db import metrics/ --dry-run\n\
            \x20 nuanalytics db import report.json --unitid 167358 --replace\n\
            \x20 nuanalytics db import report.json --version-date 2026-03-15\n\
            \x20 nuanalytics db import report.json --institution-ref ca:university-of-toronto")]
    Import {
        /// Report or degree files, or directories. From a directory, its `*_report.json`
        /// files are taken, or every `*.json` if it has none.
        #[arg(value_name = "FILES", num_args = 1..)]
        files: Vec<std::path::PathBuf>,

        /// Which kind of analysis the report holds: `full` (the default), or another name
        /// such as `trimmed`. A run that is not `full` is added to the stored program, which
        /// is left as it is and reported as skipped.
        #[arg(long, value_name = "NAME")]
        variant: Option<String>,

        /// Override the resolved institution IPEDS unit id.
        #[arg(long, value_name = "N", conflicts_with = "institution_ref")]
        unitid: Option<i32>,

        /// A school outside the US, as `<country>:<slug>` (e.g.
        /// `ca:university-of-toronto`), instead of an IPEDS unit id.
        #[arg(
            long = "institution-ref",
            value_name = "REF",
            value_parser = parse_institution_ref_arg
        )]
        institution_ref: Option<String>,

        /// Publication date of this version of the program (`YYYY-MM-DD`). Appended
        /// to the program key (`|v<date>`) and stored as `programs.version_date`, so
        /// dated revisions of one catalog year coexist. Pass the same date when
        /// importing a trimmed run so it attaches to the dated program.
        #[arg(
            long = "version-date",
            value_name = "YYYY-MM-DD",
            value_parser = nu_analytics::database::import::parse_version_date
        )]
        version_date: Option<String>,

        /// Override the institution name used for resolution.
        #[arg(long, value_name = "NAME")]
        institution: Option<String>,

        /// Override the CIP code. Not part of the program key, so a corrected CIP lands
        /// on the same program (write it with `--replace`, or `--force` if verified);
        /// stored in the document.
        #[arg(long, value_name = "CIP")]
        cip: Option<String>,

        /// Override the catalog year (part of the program identity).
        #[arg(long, value_name = "YEAR")]
        catalog: Option<String>,

        /// Override the degree id.
        #[arg(long = "degree-id", value_name = "ID")]
        degree_id: Option<String>,

        /// Replace the stored program even if it is marked verified.
        #[arg(long)]
        force: bool,

        /// Replace the stored program if the new document differs.
        #[arg(long)]
        replace: bool,

        /// Skip the program entirely if it already exists.
        #[arg(long = "skip-existing")]
        skip_existing: bool,

        /// Report what would be stored, and store nothing.
        #[arg(long = "dry-run")]
        dry_run: bool,

        /// Accepted, so that a script that passes it still runs. Files are imported one at a time.
        #[arg(short = 'j', long, value_name = "N", default_value_t = 1, hide = true)]
        jobs: usize,
    },
}

/// `db cip` subcommands.
#[cfg(feature = "database")]
#[derive(Debug, Subcommand)]
pub enum CipSubcommand {
    /// Record one program's confirmed CIP, and correct its stored programs.
    Set(SetCipArgs),
    /// Record many confirmed CIPs from a CSV file — a dry run unless `--apply`.
    ///
    /// Columns: `school,degree_id,cip_code,from,source,name,degree_type,award_level,note`
    /// (`from` is `YYYY-YYYY` or blank for all years; `name` may be blank for a stored
    /// program; `degree_type`, `award_level` and `note` are optional).
    ///
    /// The dry run checks each row against the database as it is, so two rows for one
    /// program in the same file are each reported as if the other were not there;
    /// `--apply` writes them in order and ends in the state the file describes.
    Import {
        /// The CSV file.
        file: std::path::PathBuf,
        /// Write the rows. Without it, every row is checked and nothing is written.
        #[arg(long)]
        apply: bool,
    },
    /// List the confirmed CIPs, and whether each program is built yet.
    List {
        /// One school (unitid or non-US ref).
        #[arg(long)]
        school: Option<String>,
        /// Only programs not built yet.
        #[arg(long)]
        unbuilt: bool,
        /// Output format: `json` (default) or `table`.
        #[arg(long, value_enum, default_value = "json")]
        format: crate::output::OutputFormat,
    },
    /// Move a program's confirmed CIPs to another `degree_id` — when its build was
    /// imported under a different id.
    Relink {
        /// The school (unitid or non-US ref).
        school: String,
        /// The `degree_id` the CIPs are recorded under.
        old_id: String,
        /// The `degree_id` the build has.
        new_id: String,
    },
    /// Remove a program's confirmed CIPs, then correct its stored programs: one a
    /// remaining row covers takes that row's CIP; one no row covers keeps the CIP it has.
    Remove {
        /// The school (unitid or non-US ref).
        school: String,
        /// The program's `degree_id`.
        degree_id: String,
        /// Only the row from this academic year (`YYYY-YYYY`).
        #[arg(long, value_name = "YYYY-YYYY", value_parser = nu_analytics::database::cips::parse_academic_year, conflicts_with = "all_years")]
        from: Option<i32>,
        /// Only the all-years row.
        #[arg(long = "all-years")]
        all_years: bool,
    },
}

/// `db cip set`'s arguments — a struct of their own so the dispatch can convert them in
/// one step.
#[cfg(feature = "database")]
#[derive(clap::Args, Debug)]
pub struct SetCipArgs {
    /// The school: an IPEDS unitid, or a non-US ref such as `ca:university-of-toronto`.
    pub school: String,
    /// The program's `degree_id` (`db query degrees --school <UNITID>` lists them).
    pub degree_id: String,
    /// The CIP code, dot notation (e.g. `11.0701`).
    pub cip: String,
    /// Where the CIP came from — kept with it, and noted in the stored document.
    #[arg(long)]
    pub source: String,
    /// The academic year it applies from, `YYYY-YYYY`. Omit for all years.
    #[arg(long, value_name = "YYYY-YYYY", value_parser = nu_analytics::database::cips::parse_academic_year)]
    pub from: Option<i32>,
    /// The program's name. Required when it is not stored yet.
    #[arg(long)]
    pub name: Option<String>,
    /// Its degree type (e.g. `BS`). Overrides the stored program's; give it with
    /// `--name` for one not built yet.
    #[arg(long = "degree-type", value_name = "TYPE")]
    pub degree_type: Option<String>,
    /// IPEDS award level (3 associate, 5 bachelor's, 7 master's). Derived from the
    /// degree type when that is unambiguous.
    #[arg(long = "award-level", value_name = "N")]
    pub award_level: Option<i32>,
    /// Anything else to keep with it.
    #[arg(long)]
    pub note: Option<String>,
    /// Check it and report what would change, writing nothing.
    #[arg(long)]
    pub dry_run: bool,
}

#[cfg(feature = "database")]
impl From<SetCipArgs> for nu_analytics::database::cips::NewCip {
    fn from(a: SetCipArgs) -> Self {
        Self {
            school: a.school,
            degree_id: a.degree_id,
            cip_code: a.cip,
            from_year: a.from,
            source: a.source,
            name: a.name,
            degree_type: a.degree_type,
            award_level: a.award_level,
            note: a.note,
        }
    }
}

/// Filters for `db query schools`.
#[derive(clap::Args, Clone, Debug)]
pub struct SchoolsArgs {
    /// Institution name — case-insensitive substring, e.g. `hawaii`.
    #[arg(long, value_name = "TEXT")]
    pub name: Option<String>,
    /// Two-letter state code (e.g. `HI`).
    #[arg(long, value_name = "CODE")]
    pub state: Option<String>,
    /// Carnegie classification code. `db query lookup --table carnegie_class` lists them.
    #[arg(long, value_name = "N")]
    pub carnegie_class: Option<i32>,
    /// Control code: 1 public, 2 private non-profit, 3 private for-profit.
    #[arg(long, value_name = "N")]
    pub control: Option<i32>,
    /// Only historically Black colleges and universities.
    #[arg(long)]
    pub hbcu: bool,
    /// Only tribal colleges.
    #[arg(long)]
    pub tribal: bool,
    /// Only schools that hold stored degree programs, with those programs attached.
    ///
    /// Most institutions have none, so this shortens the list, and `--limit` counts only
    /// schools that have some. `--format table` shows the number of programs, not the
    /// programs themselves.
    #[arg(long = "with-programs")]
    pub with_programs: bool,
    /// Maximum rows (engine default 25, capped at 100).
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,
}

/// Filters for `db query degrees`.
#[derive(clap::Args, Clone, Debug)]
pub struct DegreesArgs {
    /// IPEDS unitid of the institution.
    #[arg(long, value_name = "UNITID")]
    pub school: Option<i32>,
    /// CIP code prefix, e.g. `11.` for computing or `11.07` for computer science.
    #[arg(long, value_name = "PREFIX")]
    pub cip: Option<String>,
    /// Catalog year, e.g. `2024-2025`.
    #[arg(long, value_name = "YEAR")]
    pub catalog_year: Option<String>,
    /// Normalized degree type, e.g. `BS`, `BA`, `MINOR`.
    #[arg(long, value_name = "CODE")]
    pub degree_type: Option<String>,
    /// Program kind, e.g. `major`, `minor`, `concentration`, `certificate`.
    #[arg(long, value_name = "KIND")]
    pub kind: Option<String>,
    /// Words in the program name, e.g. "computer science" (case-insensitive).
    #[arg(long, value_name = "WORDS")]
    pub name: Option<String>,
    /// Maximum rows (engine default 20, capped at 50).
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,
}

/// Filters for `db query demographics`.
///
#[derive(clap::Args, Clone, Debug)]
pub struct DemographicsArgs {
    /// IPEDS unitid. Required for `--group-by cip`; narrows the others to one school.
    #[arg(long, value_name = "UNITID")]
    pub school: Option<i32>,
    /// CIP code prefix, e.g. `11.` for all computing, `11.07` for computer science.
    #[arg(long, value_name = "PREFIX")]
    pub cip: Option<String>,
    /// Exact CIP codes, comma-separated. Takes priority over `--cip`.
    #[arg(long = "cip-codes", value_name = "LIST")]
    pub cip_codes: Option<String>,
    /// IPEDS survey year, e.g. 2024 for awards from 2023-2024. Defaults to the latest year
    /// with matching data.
    #[arg(long, value_name = "YEAR")]
    pub year: Option<i32>,
    /// Award level: 3 associate, 5 bachelor's, 7 master's, 17 to 19 doctoral (research,
    /// professional, other). Omit for all.
    #[arg(long = "award-level", value_name = "N")]
    pub award_level: Option<i32>,
    /// Count first majors only (1) or second majors only (2), in the baseline too. Omit to
    /// count both, where a double major counts under each of its CIPs.
    #[arg(long = "major-num", value_name = "N", value_parser = clap::value_parser!(i32).range(1..=2))]
    pub major_num: Option<i32>,
    /// Race groups counted as underrepresented minorities, which the `URM` row adds up.
    /// Comma-separated; default `hispanic,black,american_indian,native_hawaiian`. Also takes
    /// `two_or_more`, `asian`, `white`, `nonresident_alien` and `unknown_race`.
    #[arg(long = "urm-groups", value_name = "LIST")]
    pub urm_groups: Option<String>,
    /// Mark the `URM` row `small_n` when the field would have fewer URM graduates than this
    /// even if their share matched the school's (default 10). 0 turns the mark off.
    #[arg(long = "small-n-cutoff", value_name = "N")]
    pub small_n_cutoff: Option<i64>,
    /// Two-letter state code. Refused with `--group-by cip`, which is one school.
    #[arg(long, value_name = "CODE")]
    pub state: Option<String>,
    /// Control code: 1 public, 2 private non-profit, 3 private for-profit.
    #[arg(long, value_name = "N")]
    pub control: Option<i32>,
    /// Carnegie classification code, e.g. 15 for R1.
    #[arg(long = "carnegie-class", value_name = "N")]
    pub carnegie_class: Option<i32>,
    /// Only historically Black colleges and universities. Refused with `--group-by cip`.
    #[arg(long)]
    pub hbcu: bool,
    /// Only tribal colleges. Refused with `--group-by cip`.
    #[arg(long)]
    pub tribal: bool,
    /// Shape of the result: grouped by demographic only, by school, or by CIP code.
    #[arg(long = "group-by", value_enum, default_value = "total")]
    pub group_by: DemographicsGrouping,
    /// Counts and shares only, with nothing compared to the baseline: no ratios,
    /// `normalized_pct` or uptake.
    #[arg(long)]
    pub raw: bool,
    /// Maximum schools returned by `--group-by school` (default 50, max 200).
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,
    /// One program at `--school`, by its `degree_id`: each IPEDS year under the CIP the
    /// program was filed under that year (confirmed with `db cip set`, else the stored
    /// guess). Works for a program registered but not built. Looks the CIP up itself, so
    /// it takes none of `--cip`, `--cip-codes`, `--group-by` or the institution filters.
    #[arg(
        long,
        value_name = "DEGREE_ID",
        requires = "school",
        conflicts_with_all = ["cip", "cip_codes", "group_by", "state", "control", "carnegie_class", "hbcu", "tribal", "limit"]
    )]
    pub degree: Option<String>,
}

/// How `db query demographics` should group its rows.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemographicsGrouping {
    /// One row per race/gender group, aggregated across every matched institution.
    Total,
    /// One row per institution.
    School,
    /// One row per CIP code at a single school. Requires `--school`.
    Cip,
}

// Only the `db query demographics` dispatch uses this, and that is `database`-gated.
#[cfg(feature = "database")]
impl DemographicsGrouping {
    /// The `--group-by` value that selects this variant, for use in error messages.
    ///
    /// Written out rather than read from `to_possible_value()`, which borrows from a
    /// temporary and so cannot yield `&'static str` without leaking. The duplication is
    /// held honest by `test_grouping_as_str_matches_the_accepted_flag_values`: an error
    /// must never name a value clap would reject.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::School => "school",
            Self::Cip => "cip",
        }
    }
}

/// What to read. Each variant maps onto one query engine in `nu_analytics::core::query`.
/// Every engine is also an MCP tool, so the two front ends return the same shapes.
#[derive(Subcommand, Debug, Clone)]
pub enum QuerySubcommand {
    /// List institutions, optionally filtered.
    ///
    /// `--name` is always a case-insensitive substring match: `hawaii` finds
    /// "University of Hawaii at Manoa". There is no exact or anchored form — the
    /// engine wraps the value in wildcards either way.
    Schools(SchoolsArgs),
    /// List stored degree programs, optionally filtered.
    Degrees(DegreesArgs),
    /// IPEDS completion demographics: who earns degrees, by race and gender.
    ///
    /// Reports raw counts and a representation ratio, where 1.0 is parity. `--raw` drops
    /// every comparison and leaves the counts and shares.
    ///
    /// The ratio's baseline is the group's share of every completion at the matched
    /// schools in the same year, award level and majors, across all CIPs — the
    /// `baseline_completions`, `baseline_total` and `baseline_pct` columns. A ratio below
    /// 1.0 means "under-represented among these graduates relative to all graduates
    /// there"; this database holds no enrolment data. `total` pools that denominator
    /// across every matched institution, while `school` and `cip` use each school's own.
    ///
    /// Women and men rows also have `normalized_pct`: 50 times the ratio, worked out from
    /// the counts and so more exact than the rounded ratio beside it. 50 means the group's
    /// share here equals its share of all graduates. The two need not add to 100.
    ///
    /// `uptake_pct` is the percentage of the group's graduates who took this field, which
    /// shows growth that shares hide. `uptake_ratio_men_women` is men's over women's: 6.7
    /// means men take the field at 6.7 times women's rate.
    ///
    /// Each list of groups ends with a `URM` row. It adds up the underrepresented minority
    /// groups (`--urm-groups`) and compares them as one, which averaging their ratios would
    /// not do. Its graduates are also in their own rows, so leave it out of a sum.
    ///
    /// `--group-by` picks what a row is: `total` gives one row per race/gender group
    /// aggregated over everything matched, `school` one row per institution, and `cip`
    /// one row per CIP code at a single school. A filter the chosen grouping cannot apply
    /// — an institution filter with `cip`, which is one school, or `--limit` with `total`
    /// — is refused by name rather than silently ignored.
    Demographics(DemographicsArgs),
    /// Show stored analysis metrics for one degree program.
    ///
    /// Runs append — re-importing a program adds a row rather than replacing one, so a
    /// program accumulates runs across analyzer versions. Only the newest run per variant
    /// is shown unless `--all` is given.
    Metrics {
        /// Program key (exact) or degree id. `db query degrees` lists both.
        #[arg(long, value_name = "KEY")]
        degree: String,
        /// Restrict to one variant, e.g. `full` or `trimmed`. Omit for every variant.
        #[arg(long, value_name = "NAME")]
        variant: Option<String>,
        /// Show every stored run, not just the newest per variant.
        #[arg(long)]
        all: bool,
        /// Maximum runs to read back (engine default 50, capped at 200).
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
    },
    /// Search the CIP code catalogue.
    Cip {
        /// Match against the CIP title, wildcard.
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        /// CIP code prefix, e.g. `11.`.
        #[arg(long, value_name = "PREFIX")]
        prefix: Option<String>,
        /// Maximum rows (engine default 25, capped at 100).
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
    },
    /// Dump one of the IPEDS lookup tables (what the numeric codes mean).
    Lookup {
        /// One of: `award_levels`, `carnegie_class`, `institution_control`,
        /// `institution_level`, `institution_sector`, `institution_locale`,
        /// `institution_size`.
        #[arg(long, value_name = "TABLE")]
        table: String,
    },
}

#[derive(Parser, Debug)]
#[command(
    name = "nuanalytics",
    about = "NuAnalytics command-line interface",
    version = env!("CARGO_PKG_VERSION")
)]
/// Top-level `nuanalytics` invocation: the global flags plus the chosen subcommand.
pub struct Cli {
    /// Set the runtime log level (error|warn|info|debug). Falls back to config if omitted.
    #[arg(long, value_enum)]
    pub log_level: Option<LogLevelArg>,

    /// Enable verbose output (runtime only)
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,

    /// Enable debug-level logging and runtime debug flag (shorthand)
    #[arg(long = "debug")]
    pub debug_flag: bool,

    /// Write runtime logs to a file
    #[arg(long, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    // --- Config overrides ---
    /// Override the configured log level for this run (`--log-level` wins over it)
    #[arg(long = "config-level", value_enum)]
    pub config_level: Option<LogLevelArg>,

    /// Override config log file path
    #[arg(long = "config-log-file", value_name = "PATH")]
    pub config_log_file: Option<PathBuf>,

    /// Override config verbose flag (true/false)
    #[arg(long = "config-verbose", value_parser = BoolishValueParser::new())]
    pub config_verbose: Option<bool>,

    /// Override config database anon key (Supabase anonymous key for the project)
    #[arg(long = "config-db-anon-key", value_name = "KEY")]
    pub config_db_anon_key: Option<String>,

    /// Override config database anon key (short form)
    #[arg(long = "db-anon-key", value_name = "KEY")]
    pub db_anon_key: Option<String>,

    /// Override config database endpoint
    #[arg(long = "config-db-endpoint", value_name = "URL")]
    pub config_db_endpoint: Option<String>,

    /// Override config database endpoint (short form)
    #[arg(long = "db-endpoint", value_name = "URL")]
    pub db_endpoint: Option<String>,

    /// Override config metrics output directory
    #[arg(long = "metrics-dir", value_name = "DIR")]
    pub metrics_dir: Option<PathBuf>,

    /// Override config reports output directory
    #[arg(long = "reports-dir", value_name = "DIR")]
    pub reports_dir: Option<PathBuf>,

    /// Subcommand to execute.
    /// A subcommand is required to run the CLI.
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Convert CLI flags into config overrides
    ///
    /// Transforms CLI arguments into a `ConfigOverrides` struct that can be applied to
    /// the loaded configuration. Short-form flags (e.g., `--db-anon-key`) take precedence
    /// over long-form flags (e.g., `--config-db-anon-key`) when both are provided.
    ///
    /// # Returns
    /// A `ConfigOverrides` struct with values from CLI flags, where `None` means no override.
    ///
    /// # Examples
    /// ```ignore
    /// let args = Cli::parse();
    /// let overrides = args.to_config_overrides();
    /// config.apply_overrides(&overrides);
    /// ```
    pub fn to_config_overrides(&self) -> ConfigOverrides {
        ConfigOverrides {
            level: self.config_level.map(|lvl| lvl.to_string().to_lowercase()),
            file: self
                .config_log_file
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            verbose: self.config_verbose,
            db_anon_key: self
                .db_anon_key
                .clone()
                .or_else(|| self.config_db_anon_key.clone()),
            db_endpoint: self
                .db_endpoint
                .clone()
                .or_else(|| self.config_db_endpoint.clone()),
            metrics_dir: self
                .metrics_dir
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            reports_dir: self
                .reports_dir
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
        }
    }
}

/// The value of `--include-demographics`: an IPEDS code, or the word it has without one.
#[cfg(feature = "database")]
fn school_code(text: &str) -> Result<AtSchool, String> {
    if text == "own" {
        return Ok(AtSchool::Own);
    }
    let code = text.parse().map_err(|_| {
        "a school's IPEDS code is a number, such as 126818. Find it with: nuanalytics db query \
         schools --name \"part of the name\""
            .to_string()
    })?;
    Ok(AtSchool::Code(code))
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "database")]
    use super::DemographicsGrouping;

    #[test]
    #[cfg(feature = "database")]
    fn test_grouping_as_str_matches_the_accepted_flag_values() {
        // `as_str` is duplicated from the ValueEnum by necessity. If a variant is
        // renamed and only one side is updated, an error message would tell the user to
        // pass a value clap rejects.
        use clap::ValueEnum as _;
        for g in DemographicsGrouping::value_variants() {
            let accepted = g
                .to_possible_value()
                .expect("variant is a clap value")
                .get_name()
                .to_string();
            assert_eq!(g.as_str(), accepted, "{g:?} names a value clap rejects");
        }
    }

    #[cfg(feature = "database")]
    use nu_analytics::core::query::graduates::AtSchool;

    /// What `--include-demographics` is read as in these arguments, and the files beside it.
    #[cfg(feature = "database")]
    fn demographics(args: &[&str]) -> Result<(Option<AtSchool>, Vec<String>), String> {
        use super::{Cli, Command, DegreeSubcommand};
        use clap::Parser as _;

        let args = ["nuanalytics", "degree", "analyze"].iter().chain(args);
        let cli = Cli::try_parse_from(args).map_err(|e| e.to_string())?;
        match cli.command {
            Command::Degree {
                subcommand:
                    DegreeSubcommand::Analyze {
                        files,
                        include_demographics,
                        ..
                    },
            } => {
                let files = files.iter().map(|file| file.display().to_string());
                Ok((include_demographics, files.collect()))
            }
            _ => panic!("not an analysis"),
        }
    }

    #[test]
    #[cfg(feature = "database")]
    fn a_school_code_needs_the_equals_sign_and_a_file_is_never_read_as_one() {
        let file = || vec!["a.yaml".to_string()];
        assert_eq!(demographics(&["a.yaml"]), Ok((None, file())));
        for (args, school) in [
            (["a.yaml", "--include-demographics"], AtSchool::Own),
            (["--include-demographics", "a.yaml"], AtSchool::Own),
            (
                ["a.yaml", "--include-demographics=126818"],
                AtSchool::Code(126_818),
            ),
            (
                ["--include-demographics=126818", "a.yaml"],
                AtSchool::Code(126_818),
            ),
        ] {
            assert_eq!(demographics(&args), Ok((Some(school), file())), "{args:?}");
        }
        let (school, files) =
            demographics(&["a.yaml", "--include-demographics", "126818"]).unwrap();
        assert_eq!(
            (school, files.len()),
            (Some(AtSchool::Own), 2),
            "a code after a space is a file"
        );
        assert!(demographics(&["a.yaml", "--include-demographics=colorado"]).is_err());
        // There has to be a report to put it in.
        for other in ["--no-report", "--target-course=CS1"] {
            let refused = demographics(&["a.yaml", "--include-demographics", other]).unwrap_err();
            assert!(refused.contains("cannot be used with"), "{refused}");
        }
    }

    #[test]
    fn test_cli_command_tree_is_well_formed() {
        // Clap validates the tree when the command is built and *panics* rather than
        // returning an error, so a duplicate long name or a misplaced `global` ships as
        // a panic on every invocation instead of a test failure.
        use clap::CommandFactory as _;
        Cli::command().debug_assert();
    }

    #[test]
    #[cfg(feature = "database")]
    fn test_every_query_subcommand_is_reachable_from_the_cli() {
        // Guards against adding a QuerySubcommand variant and forgetting to expose it.
        use clap::CommandFactory as _;
        let cmd = Cli::command();
        let query = cmd
            .get_subcommands()
            .find(|c| c.get_name() == "db")
            .expect("db")
            .get_subcommands()
            .find(|c| c.get_name() == "query")
            .expect("query");
        let names: Vec<&str> = query
            .get_subcommands()
            .map(clap::Command::get_name)
            .collect();
        for expected in [
            "schools",
            "degrees",
            "metrics",
            "demographics",
            "cip",
            "lookup",
        ] {
            assert!(
                names.contains(&expected),
                "{expected} missing from {names:?}"
            );
        }
    }

    use super::*;

    #[test]
    #[cfg(feature = "database")]
    fn test_demographics_degree_needs_a_school_and_no_cip_or_grouping() {
        let parse = |extra: &[&str]| {
            let mut argv = vec!["nuanalytics", "db", "query", "demographics"];
            argv.extend_from_slice(extra);
            Cli::try_parse_from(argv)
        };
        assert!(parse(&["--degree", "x"]).is_err(), "requires --school");
        for clash in [
            ["--cip", "11."],
            ["--cip-codes", "11.0701"],
            ["--group-by", "school"],
            ["--state", "MA"],
        ] {
            let mut argv = vec!["--school", "167358", "--degree", "x"];
            argv.extend_from_slice(&clash);
            assert!(parse(&argv).is_err(), "{clash:?} accepted with --degree");
        }
        assert!(parse(&["--school", "167358", "--degree", "x"]).is_ok());
    }

    #[test]
    #[cfg(feature = "database")]
    fn test_cip_remove_takes_one_year_or_the_all_years_row() {
        let remove = |extra: &[&str]| {
            let mut argv = vec!["nuanalytics", "db", "cip", "remove", "167358", "neu-cs"];
            argv.extend_from_slice(extra);
            Cli::try_parse_from(argv)
        };
        assert!(remove(&["--from", "2024-2025", "--all-years"]).is_err());
        assert!(
            remove(&["--from", "2024"]).is_err(),
            "a bare year is ambiguous"
        );
        assert!(remove(&["--all-years"]).is_ok() && remove(&[]).is_ok());
    }

    #[test]
    #[cfg(feature = "database")]
    fn test_cip_set_refuses_a_bare_year() {
        let set = |from: &str| {
            Cli::try_parse_from([
                "nuanalytics",
                "db",
                "cip",
                "set",
                "167358",
                "neu-cs",
                "11.0701",
                "--source",
                "s",
                "--from",
                from,
            ])
        };
        assert!(set("2024").is_err());
        assert!(set("2024-2025").is_ok());
    }

    #[cfg(feature = "database")]
    fn parse_import(extra: &[&str]) -> Result<Cli, clap::Error> {
        let mut argv = vec!["nuanalytics", "db", "import", "report.json"];
        argv.extend_from_slice(extra);
        Cli::try_parse_from(argv)
    }

    #[cfg(feature = "database")]
    fn import_args(cli: Cli) -> (Option<i32>, Option<String>, Option<String>) {
        match cli.command {
            Command::Db {
                subcommand:
                    DbSubcommand::Import {
                        unitid,
                        institution_ref,
                        version_date,
                        ..
                    },
            } => (unitid, institution_ref, version_date),
            other => panic!("expected db import, got {other:?}"),
        }
    }

    #[test]
    #[cfg(feature = "database")]
    fn test_import_version_date_is_validated() {
        let (_, _, date) = import_args(parse_import(&["--version-date", "2026-03-15"]).unwrap());
        assert_eq!(date.as_deref(), Some("2026-03-15"));
        for bad in ["2026-3-15", "2026-02-30", "March 2026"] {
            assert!(
                parse_import(&["--version-date", bad]).is_err(),
                "{bad} accepted"
            );
        }
        let (_, _, none) = import_args(parse_import(&[]).unwrap());
        assert!(none.is_none());
    }

    #[test]
    #[cfg(feature = "database")]
    fn test_import_institution_ref_is_validated_and_excludes_unitid() {
        let (unitid, r, _) =
            import_args(parse_import(&["--institution-ref", "CA:university-of-toronto"]).unwrap());
        assert_eq!(unitid, None);
        assert_eq!(r.as_deref(), Some("ca:university-of-toronto"));
        assert!(parse_import(&["--institution-ref", "university-of-toronto"]).is_err());
        let err = parse_import(&[
            "--unitid",
            "167358",
            "--institution-ref",
            "ca:university-of-toronto",
        ])
        .unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn test_log_level_display() {
        assert_eq!(LogLevelArg::Error.to_string(), "error");
        assert_eq!(LogLevelArg::Warn.to_string(), "warn");
        assert_eq!(LogLevelArg::Info.to_string(), "info");
        assert_eq!(LogLevelArg::Debug.to_string(), "debug");
    }

    #[test]
    fn test_report_format_arg_extension_roundtrip() {
        for fmt in [
            ReportFormatArg::Html,
            ReportFormatArg::Md,
            ReportFormatArg::Pdf,
        ] {
            assert_eq!(ReportFormatArg::from_extension(fmt.extension()), Some(fmt));
        }
    }

    #[test]
    fn test_report_format_arg_from_extension_aliases() {
        assert_eq!(
            ReportFormatArg::from_extension("HTML"),
            Some(ReportFormatArg::Html)
        );
        assert_eq!(
            ReportFormatArg::from_extension("htm"),
            Some(ReportFormatArg::Html)
        );
        assert_eq!(
            ReportFormatArg::from_extension("markdown"),
            Some(ReportFormatArg::Md)
        );
        assert_eq!(
            ReportFormatArg::from_extension("PDF"),
            Some(ReportFormatArg::Pdf)
        );
    }

    #[test]
    fn test_report_format_arg_from_extension_rejects_unknown() {
        assert_eq!(ReportFormatArg::from_extension("xlsx"), None);
        assert_eq!(ReportFormatArg::from_extension(""), None);
    }

    #[test]
    fn test_log_level_to_logger_level() {
        assert_eq!(Level::from(LogLevelArg::Error), Level::Error);
        assert_eq!(Level::from(LogLevelArg::Warn), Level::Warn);
        assert_eq!(Level::from(LogLevelArg::Info), Level::Info);
        assert_eq!(Level::from(LogLevelArg::Debug), Level::Debug);
    }

    #[test]
    fn test_to_config_overrides_empty() {
        let cli = Cli {
            log_level: None,
            verbose: false,
            debug_flag: false,
            log_file: None,
            config_level: None,
            config_log_file: None,
            config_verbose: None,
            config_db_anon_key: None,
            db_anon_key: None,
            config_db_endpoint: None,
            db_endpoint: None,
            metrics_dir: None,
            reports_dir: None,
            command: Command::Config { subcommand: None },
        };

        let overrides = cli.to_config_overrides();
        assert!(overrides.level.is_none());
        assert!(overrides.file.is_none());
        assert!(overrides.verbose.is_none());
        assert!(overrides.db_anon_key.is_none());
        assert!(overrides.db_endpoint.is_none());
        assert!(overrides.metrics_dir.is_none());
        assert!(overrides.reports_dir.is_none());
    }

    #[test]
    fn test_to_config_overrides_with_values() {
        let cli = Cli {
            log_level: None,
            verbose: false,
            debug_flag: false,
            log_file: None,
            config_level: Some(LogLevelArg::Debug),
            config_log_file: Some(PathBuf::from("/tmp/test.log")),
            config_verbose: Some(true),
            config_db_anon_key: None,
            db_anon_key: Some("test-token".to_string()),
            config_db_endpoint: None,
            db_endpoint: Some("https://test.com".to_string()),
            metrics_dir: Some(PathBuf::from("/metrics")),
            reports_dir: Some(PathBuf::from("/reports")),
            command: Command::Config { subcommand: None },
        };

        let overrides = cli.to_config_overrides();
        assert_eq!(overrides.level, Some("debug".to_string()));
        assert_eq!(overrides.file, Some("/tmp/test.log".to_string()));
        assert_eq!(overrides.verbose, Some(true));
        assert_eq!(overrides.db_anon_key, Some("test-token".to_string()));
        assert_eq!(overrides.db_endpoint, Some("https://test.com".to_string()));
        assert_eq!(overrides.metrics_dir, Some("/metrics".to_string()));
        assert_eq!(overrides.reports_dir, Some("/reports".to_string()));
    }

    #[test]
    fn test_short_form_precedence_over_long_form() {
        // Short-form flags should take precedence over long-form
        let cli = Cli {
            log_level: None,
            verbose: false,
            debug_flag: false,
            log_file: None,
            config_level: None,
            config_log_file: None,
            config_verbose: None,
            config_db_anon_key: Some("long-token".to_string()),
            db_anon_key: Some("short-token".to_string()),
            config_db_endpoint: Some("https://long.com".to_string()),
            db_endpoint: Some("https://short.com".to_string()),
            metrics_dir: Some(PathBuf::from("/metrics")),
            reports_dir: Some(PathBuf::from("/reports")),
            command: Command::Config { subcommand: None },
        };

        let overrides = cli.to_config_overrides();
        assert_eq!(overrides.db_anon_key, Some("short-token".to_string()));
        assert_eq!(overrides.db_endpoint, Some("https://short.com".to_string()));
        assert_eq!(overrides.metrics_dir, Some("/metrics".to_string()));
        assert_eq!(overrides.reports_dir, Some("/reports".to_string()));
    }

    #[test]
    fn test_long_form_when_short_form_absent() {
        // Long-form flags should be used when short-form is absent
        let cli = Cli {
            log_level: None,
            verbose: false,
            debug_flag: false,
            log_file: None,
            config_level: None,
            config_log_file: None,
            config_verbose: None,
            config_db_anon_key: Some("long-token".to_string()),
            db_anon_key: None,
            config_db_endpoint: Some("https://long.com".to_string()),
            db_endpoint: None,
            metrics_dir: None,
            reports_dir: None,
            command: Command::Config { subcommand: None },
        };

        let overrides = cli.to_config_overrides();
        assert_eq!(overrides.db_anon_key, Some("long-token".to_string()));
        assert_eq!(overrides.db_endpoint, Some("https://long.com".to_string()));
        assert!(overrides.metrics_dir.is_none());
        assert!(overrides.reports_dir.is_none());
    }
}
