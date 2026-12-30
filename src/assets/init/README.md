# NuAnalytics Research Project

This directory was scaffolded by `nuanalytics init`. It is set up for a research
workflow that combines authoring/reviewing degree program YAMLs with running
curriculum-plan analyses, driven either from the CLI or from Claude via MCP.

## Layout

- `degrees/` — degree program files (`*.yaml` or `*.unified.json`). Drop new programs here.
- `plans/` — curriculum-plan CSVs in CurricularAnalytics.org format.
- `metrics/` — generated metrics files (created on first run).
- `reports/` — generated HTML/Markdown/PDF reports (created on first run).
- `nuanalytics.toml` — this project's settings. They override your own.
- `.mcp.json` — registers the NuAnalytics MCP server with Claude Code and similar clients.
- `.claude/` — Claude Code settings and skills.

## Common commands

```sh
# Validate a single degree file (YAML or unified JSON)
nuanalytics degree validate degrees/my-program.yaml
nuanalytics degree validate degrees/my-program.unified.json

# Analyze its plans (writes metrics files and an HTML report)
nuanalytics degree analyze degrees/my-program.yaml

# Analyze every YAML degree in this project
nuanalytics degree analyze degrees/*.yaml

# Reduce it to one prerequisite path per course
nuanalytics degree trim degrees/my-program.yaml -o trimmed/

# Analyze a curriculum CSV (metrics CSV and HTML report)
nuanalytics planner plans/my-plan.csv

# Show the settings in effect
nuanalytics config
```

## Using Claude in this directory

Run `claude` from this directory. It reads `.mcp.json`, which registers the NuAnalytics
MCP server, and the skills under `.claude/skills/`. `.claude/settings.json` approves the
server, but Claude Code honours project settings only in a trusted folder. Accept the
trust prompt the first time you open the project.

The server's tools validate, audit, analyze and render degrees; read the stored programs
and their analysis; and query IPEDS (U.S. Department of Education) data on the degrees
colleges award. The database tools need a backend configured (`database.endpoint` and
`database.anon_key`) and a signed-in session (`nuanalytics db login`). The rest work
without one.

Five skills load on their own when a request matches:

- **degree-author** — build a degree file from a catalog and get it to validate.
- **degree-review** — check, fix or update an existing degree file.
- **degree-analyze** — compute and explain a degree's metrics; render its report or graphs.
- **stored-programs** — find, export, analyze and compare the programs in the database.
- **curriculum-research** — answer questions from IPEDS completions and the stored programs.
