# NuAnalytics Roadmap

What is planned and not built, by area. What exists is in the [README](../../Readme.md) and
[CHANGELOG.md](../../CHANGELOG.md).

🚧 is partly done and 📋 not started. **The commands shown are proposals and do not work yet.**
`nuanalytics --help` lists the ones that do.

## Phase 1: Plans from Degrees 🚧

`degree analyze` enumerates, analyzes and validates the plans of a degree. Open:

- 📋 **Apply every constraint of the format to the plans.** [Recorded, but not applied to the plans
  yet](../degree.md#the-degree-format) lists what is ignored.
- 📋 **Existing plans** (`--include-plans plan1.csv,plan2.csv:shortest`): use CSV plans as
  templates, checked against the degree's requirements, with a merge strategy of `shortest`,
  `calc-ready`, `longest` or `replace`.
- 📋 **Exclude courses** (`--exclude CS356,CS430`): keep courses out of every plan, with an error when
  one is mandatory or leaves no other way.
- 📋 **Match by keyword** (`--match "machine learning"`): prefer electives whose title or description
  matches, with their prerequisites, within the credit limits.
- 📋 **More strategies** beside shortest, longest and calc-ready: *balanced* (even credits over the
  terms), *frontloaded* (the major early, for co-ops) and *flexible* (electives late).

## Phase 2: Database 🚧

The Supabase backend holds IPEDS institutions and completions, and degree programs with their
analysis. Open:

- 📋 **Schema migrations.** The schema files are safe to run again, but no version is recorded.
- 📋 **More of IPEDS**: graduation rates, enrollment and faculty.
- 📋 **Search by course and prerequisite**: `db search courses --prereq-includes CS2500`, or how
  schools differ in what they require before a course. Today that takes `db query --sql`.
- 📋 **Store plans of their own**, not only those of an analysis, and edit a single course.
- 🚧 **Compare programs.** The MCP tool `compare_degrees` does; there is no command, and nothing
  follows a curriculum over catalog years or finds outliers.

## Phase 3: MCP Server 🚧

[docs/mcp.md](../mcp.md) describes the tools. Open:

- 📋 **CSV plans over MCP** (`analyze_plan`, `schedule_plan`). The skills send them to
  `nuanalytics planner`.
- 📋 **MCP resources and prompts**: the `get_reference` topics as resources, and the skills as
  prompts, for clients without skill support.

---

## Phase 4: Advanced Analysis Features 📋

**Goal**: Add sophisticated curriculum analysis capabilities beyond basic metrics.

### 4.1 Bottleneck Detection
- **Status**: 📋 Not Started
- **Description**: Identify courses that create student progression barriers
- **Metrics**:
  - High blocking factor (many courses depend on it)
  - Low alternative paths (limited ways to satisfy prerequisites)
  - Term availability constraints (offered only once per year)
  - Capacity limitations (historically full sections)
- **Output**: Ranked list of bottleneck courses with recommendations

### 4.2 Cohort Flow Analysis
- **Status**: 📋 Not Started
- **Description**: Simulate student cohort progression through curricula
- **Features**:
  - Model course-taking patterns and failures
  - Predict time-to-degree distributions
  - Identify courses with high drop rates
  - Optimize course offering schedules
- **Input**: Historical enrollment and success rate data
- **Output**: Flow diagrams, retention predictions, scheduling recommendations

### 4.3 Curriculum Comparison and Evolution
- **Status**: 📋 Not Started
- **Description**: Track and analyze curriculum changes over time
- **Features**:
  - Diff two degree versions (show added/removed/changed courses)
  - Track complexity evolution across catalog years
  - Identify requirement restructuring patterns
  - Generate migration guides for students (old catalog → new catalog)
- **Example**: `nuanalytics compare neu-cs-2024 neu-cs-2025 --show-migrations`

### 4.4 Transfer Credit Analysis
- **Status**: 📋 Not Started
- **Description**: Analyze transfer pathways between institutions
- **Features**:
  - Map equivalent courses across institutions
  - Identify common articulation agreements
  - Compute "transfer-ability" metrics for curricula
  - Generate transfer student plans (optimize based on already-completed courses)
- **Use Case**: Community college → 4-year university pathways

### 4.5 Prerequisite Pattern Mining
- **Status**: 📋 Not Started
- **Description**: Extract common prerequisite patterns across institutions
- **Analysis**:
  - Cluster courses by prerequisite structure similarity
  - Identify consensus prerequisites for common courses
  - Detect institutional outliers (unusual prerequisite choices)
  - Recommend prerequisite adjustments based on peer institutions
- **Example**: "90% of CS programs require discrete math before data structures, but yours doesn't"

---

## Phase 5: Visualization and Reporting Enhancements 📋

**Goal**: Improve visual communication of curriculum analysis results.

### 5.1 Interactive HTML Enhancements
- **Status**: 🚧 Partial — the report has static charts with their numbers, which print; the interactive parts below are not started
- **Features**:
  - Drag-and-drop course reordering with live metric updates
  - Filter courses by subject, level, or complexity
  - Click course to see details panel (prerequisites, dependents, metrics)
  - Export modified plan back to CSV
  - Side-by-side plan comparison view

### 5.2 Graph Visualization
- **Status**: 🚧 Partial (reports and `render_plan_graph` draw each selected plan's curriculum graph)
- **Enhancements**:
  - Interactive graph with zoom and pan
  - Color-code nodes by complexity level
  - Highlight critical paths (longest delay paths)
  - Show/hide optional prerequisites (OR groups)
  - Export to DOT format for Graphviz rendering
  - Force-directed layout for large graphs

### 5.3 Dashboard and Summary Views
- **Status**: 📋 Not Started
- **Features**:
  - Institutional dashboard (all degrees, aggregate metrics)
  - Degree comparison matrix (side-by-side metrics)
  - Complexity heat maps (identify high-complexity areas)
  - Prerequisite chain sankey diagrams
  - Time-to-degree projections

### 5.4 Export Formats
- **Status**: 🚧 Partial — HTML, Markdown, PDF and the report JSON exist
- **Additional Formats**:
  - LaTeX (for academic papers)
  - Excel/XLSX (for institutional research offices)
  - PNG/SVG graph exports

---

## Phase 6: CLI Enhancements 📋

**Goal**: Improve user experience and add power-user features.

### 6.1 Batch Processing
- **Status**: 🚧 Partial — `degree analyze` runs several files at once; `planner` runs them one by one
- **Features**: parallel processing and a summary report for `planner`

### 6.2 Watch Mode
- **Status**: 📋 Not Started
- **Features**:
  - Auto-regenerate reports when files change
  - Live preview server for HTML reports
  - Hot reload in browser when reports update
- **Example**: `nuanalytics planner --watch curriculum.csv`

### 6.3 Template Generation
- **Status**: 📋 Not Started
- **Features**:
  - Generate starter degree YAML from questionnaire
  - Create CSV plan template with common courses
  - Export degree to CSV plan format
- **Example**: `nuanalytics template degree --institution NEU --program CS`

### 6.4 Shell Completions
- **Status**: 📋 Not Started
- **Description**: Generate shell completions for bash, zsh, fish
- **Implementation**: Use `clap_complete` crate
- **Example**: `nuanalytics completions bash > ~/.bash_completions/nuanalytics`

---

## Phase 7: Web Interface 📋

**Goal**: Browser-based curriculum analysis and degree building tool.

### 7.1 Web Application
- **Status**: 📋 Not Started
- **Architecture**:
  - Backend: Rust web server (Axum or Actix)
  - Frontend: SPA (React/Vue/Svelte)
  - API: RESTful endpoints wrapping core library
- **Features**:
  - Upload CSV/YAML files for analysis
  - Visual degree builder (drag-and-drop course requirements)
  - Live validation feedback as you build
  - Generate and download reports
  - Share analysis results via links

### 7.2 Collaborative Features
- **Status**: 📋 Not Started
- **Features**:
  - Multi-user editing of degree definitions
  - Comment threads on specific courses or requirements
  - Version history and rollback
  - Change proposals and approval workflows
- **Use Case**: Curriculum committees collaborating on degree revisions

---

## Phase 8: Research and Analytics 📋

**Goal**: Support academic research on curriculum design and student success.

### 8.1 Statistical Analysis
- **Status**: 📋 Not Started
- **Features**:
  - Correlate complexity metrics with graduation rates
  - Identify prerequisite structures that improve retention
  - A/B test different curriculum designs
  - Generate publication-ready figures and tables

### 8.2 Machine Learning Integration
- **Status**: 📋 Not Started
- **Features**:
  - Predict student success based on course history
  - Recommend courses based on student profile
  - Optimize curriculum structure using ML
  - Identify at-risk students early

### 8.3 Data Export for Research
- **Status**: 📋 Not Started
- **Features**:
  - Anonymized dataset export
  - Integration with R/Python for statistical analysis
  - Generate reproducible analysis scripts
  - Export citation-ready data summaries

---

## Technical Debt and Maintenance

### Code Quality
- 📋 Measure and raise test coverage
- 📋 Add property-based testing for complex algorithms
- 🚧 Performance benchmarks (`benches/render_perf` covers report rendering; plan enumeration has none)

### Documentation
- 📋 User guide with tutorials and examples
- 📋 Video walkthroughs for common workflows
- 📋 Architecture documentation (design decisions, data flow)

### Compatibility
- 📋 Support older CSV formats from CurricularAnalytics.org
- 📋 Export to CurricularAnalytics.org JSON format
- 📋 Import from Banner, PeopleSoft, other SIS systems

---

## Contributing

This roadmap is a living document. If you're interested in contributing to any of these features:

1. Check the [Development Guide](../../Development.md) for setup instructions
2. Look for issues tagged with the relevant phase on GitHub
3. Propose new features by opening an issue with the `enhancement` label
4. Discuss major architectural changes before implementing

**Priority guidance**: the open items in Phases 1–2 align with the project's core goals and will be reviewed fastest.
