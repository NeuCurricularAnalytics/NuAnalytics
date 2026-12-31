-- NuAnalytics Programs Schema (normalized degree storage)
-- Run in Supabase SQL Editor or via: nuanalytics db exec-sql docs/database/programs-schema.sql
--
-- After running this file, also run:
--   docs/database/program-lookup-seed.sql   (degree_types lookup)
--
-- Adds the normalized, queryable storage for imported degree programs:
--   programs              one row per degree program (+ lossless `document` JSONB)
--   programs_latest       view: the newest version of each program per institution
--   institutions_intl     non-US institutions (IPEDS covers only the US)
--   courses               shared per-institution course catalog
--   program_courses       M:N junction programs <-> courses (with per-program overrides)
--   program_requirements  the requirement tree, flattened by `req_path`
--   degree_types          small lookup for degree_type codes
--
-- Design notes:
--   * Rows link by NATURAL keys (program_key, (institution_ref, course_code)),
--     NOT surrogate-id FKs — matching the FK-free / LEFT JOIN convention used by
--     `degrees` and `completions`, so write order never matters.
--   * `programs.document` is the authoritative, lossless unified-JSON degree;
--     the normalized rows are a queryable projection. Reads reconstruct from
--     `document`, so a partially-written projection is never user-visible.
--   * Child rows carry a `generation` stamp. A re-import writes the program row last,
--     then deletes the program_courses and program_requirements rows left over from
--     earlier generations (what the new document no longer has).
--
-- Safe to run on a live database: every object uses IF NOT EXISTS, columns added after
-- a table first shipped are `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` (see "later
-- columns" below -- `CREATE TABLE IF NOT EXISTS` does NOT add a column to a table that
-- already exists), and policies are dropped before being (re)created. The file is
-- idempotent.

-- Trigram index support for course-name substring search ("all calculus courses").
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- =============================================================================
-- degree_types — lookup for normalized degree_type codes
-- Seeded from docs/database/program-lookup-seed.sql.
-- =============================================================================
CREATE TABLE IF NOT EXISTS degree_types (
    code      TEXT PRIMARY KEY,            -- 'BS','BA','BSE','BAS','AS','MS','MINOR','CERT','MICRO'
    label     TEXT NOT NULL,
    level     TEXT,                        -- 'undergraduate' | 'graduate'
    is_degree BOOLEAN NOT NULL DEFAULT true
);

-- =============================================================================
-- programs — one row per degree program
--
-- program_key is the deterministic idempotency key (ON CONFLICT target), built in
-- src/core/database/import.rs:
--   "prog:<ref>|<catalog_year>|<degree_type>|<degree.id or name>"
--        (a non-US institution: `db import --institution-ref ca:university-of-toronto`
--         or `degree.institution_ref`; unitid stays NULL)
--   "prog:<unitid>|<catalog_year>|<degree_type>|<degree.id or name>"
--        (when the IPEDS unitid resolved)
--   "prog:<degree.id>|<catalog_year>"                   (else, when degree.id is present)
--   "fp:<sha256(institution_raw|name|degree_type|catalog_year|source_url)>"  (fallback)
-- The CIP is not part of the key (since 0.7.0): most stored CIPs are guesses, and a
-- program whose CIP is corrected keeps its identity. Keys from before 0.7.0 carried it
-- after the institution; docs/database/historical/program-key-drop-cip.sql re-keys them,
-- and `program_key_has_no_cip` (below) refuses such keys from an older client.
-- `db import --version-date YYYY-MM-DD` appends "|v<YYYY-MM-DD>" to every form and
-- stores the date in `version_date`; without it the key is unchanged, so rows imported
-- before version dates existed keep their keys.
--
-- No FK on unitid / cip_code / degree_type: LEFT JOIN institutions / cip_codes /
-- degree_types (IPEDS cross-survey coverage isn't guaranteed; degree_type may be
-- a value not yet seeded). A non-US program (country <> 'US') joins
-- institutions_intl on institution_ref = institutions_intl.ref instead.
-- =============================================================================
CREATE TABLE IF NOT EXISTS programs (
    id                          BIGSERIAL PRIMARY KEY,
    program_key                 TEXT UNIQUE NOT NULL,

    -- Attribution only: who imported this row. Writes are NOT restricted by it -- the
    -- policies below stay open to any authenticated member, so `db import --replace`
    -- works regardless of who created the row. The column is here so damage is
    -- traceable, and so ownership can be turned on later without a second migration.
    created_by                  UUID DEFAULT auth.uid(),

    -- identity / provenance
    degree_id                   TEXT,           -- Degree.id (may be null; non-unique here)
    unitid                      INTEGER,        -- resolved IPEDS unit id (no FK)
    institution_ref             TEXT NOT NULL,  -- unitid-as-text when resolved, else normalized slug
    institution_raw             TEXT,           -- original Degree.institution string
    cip_code                    TEXT,           -- no FK; LEFT JOIN cip_codes

    -- queryable type dimensions
    name                        TEXT NOT NULL,
    degree_type                 TEXT,           -- normalized -> degree_types.code (no FK)
    program_kind                TEXT,           -- major|minor|concentration|certificate|track|specialization|emphasis|micro
    discipline                  TEXT,           -- ai|cs|ds|cy|...
    system_type                 TEXT NOT NULL DEFAULT 'semester',
    tags                        TEXT[],         -- raw tag set (GIN-indexed)

    -- scalar projection of Degree
    catalog_year                TEXT,
    version_date                DATE,           -- publication date of this version (NULL = undated)
    country                     TEXT DEFAULT 'US',  -- 'US' for IPEDS schools; else institutions_intl.country
    source_url                  TEXT,
    total_credits               INTEGER,
    upper_division_credits      INTEGER,
    in_major_credits            INTEGER,
    gpa_minimum                 REAL,
    gpa_major                   REAL,
    grade_minimum               TEXT,
    major_subjects              TEXT[],
    allow_double_counting       BOOLEAN,        -- GLOBAL DEFAULT ONLY; effective control is per-requirement

    -- authoritative document + control
    document                    JSONB NOT NULL, -- lossless unified-JSON degree (source of truth)
    document_hash               TEXT NOT NULL,  -- sha256 of canonical document (change detection)
    verified                    BOOLEAN NOT NULL DEFAULT false,  -- human-confirmed; gates overwrite
    institution_resolved        BOOLEAN NOT NULL DEFAULT false,
    has_impossible_requirements BOOLEAN NOT NULL DEFAULT false,
    generation                  BIGINT  NOT NULL DEFAULT 0,       -- re-import commit marker
    created_at                  TIMESTAMPTZ DEFAULT NOW(),
    updated_at                  TIMESTAMPTZ DEFAULT NOW()
);

-- =============================================================================
-- institutions_intl — institutions outside the US
--
-- IPEDS (`institutions`) covers US schools only. A program at a school abroad is
-- keyed on `ref` instead of a unitid: programs.institution_ref = institutions_intl.ref,
-- programs.unitid IS NULL, programs.country = institutions_intl.country.
-- `ref` is "<country>:<slug>", lowercase (e.g. 'ca:university-of-toronto'); the
-- country prefix is ISO 3166 alpha-2 (or alpha-3), stored upper-case in `country`.
-- No FK from programs (the FK-free convention above): LEFT JOIN on the ref.
-- =============================================================================
CREATE TABLE IF NOT EXISTS institutions_intl (
    ref             TEXT PRIMARY KEY,      -- '<country>:<slug>', e.g. 'ca:university-of-toronto'
    country         TEXT NOT NULL,         -- upper-case country code, e.g. 'CA'
    region          TEXT,                  -- province / state / region, free text
    name            TEXT NOT NULL,
    alternate_names TEXT[],
    website         TEXT,
    source          TEXT,                  -- where the record came from
    created_at      TIMESTAMPTZ DEFAULT NOW()
);

-- =============================================================================
-- program_cips — confirmed CIP codes, one row per CIP a program has had
--
-- Most stored CIPs are guesses. A CIP confirmed by the school goes here, keyed on the
-- program — (institution_ref, degree_id), which spans catalog years and dated versions
-- — not on one program_key. `db import` reads it and overrides the guess; `db cip set`
-- writes it and corrects the programs already stored. No FK to programs: a row may
-- name a program that is not built yet, so its CIP can line up with IPEDS demographics
-- before there is a degree to analyze.
--
-- History: a school can recode a program. `from_year` is the start of the academic
-- year the CIP applies from (2024 = 2024-2025), until the next row's; NULL means all
-- years (in a history, every year before the first dated row). A year before every
-- dated row, with no NULL row, has no confirmed CIP. NULLS NOT DISTINCT (Postgres 15+)
-- makes the all-years row unique too, so it can be the upsert target.
-- =============================================================================
CREATE TABLE IF NOT EXISTS program_cips (
    id              BIGSERIAL PRIMARY KEY,
    institution_ref TEXT NOT NULL,          -- as programs.institution_ref: unitid-as-text, or 'cc:slug'
    degree_id       TEXT NOT NULL,          -- as programs.degree_id
    from_year       INTEGER,                -- academic-year start; NULL = all years
    unitid          INTEGER,                -- NULL for non-US; what completions join on
    cip_code        TEXT NOT NULL,          -- dot notation; checked against cip_codes by the CLI
    award_level     INTEGER,                -- IPEDS award level (5 = bachelor's, …)
    name            TEXT NOT NULL,          -- the program as the school names it
    degree_type     TEXT,
    source          TEXT NOT NULL,          -- where the CIP came from: an email, a URL, …
    note            TEXT,
    created_by      UUID DEFAULT auth.uid(),  -- attribution only, as on programs
    created_at      TIMESTAMPTZ DEFAULT NOW(),
    updated_at      TIMESTAMPTZ DEFAULT NOW(),
    CONSTRAINT program_cips_identity UNIQUE NULLS NOT DISTINCT (institution_ref, degree_id, from_year)
);

-- =============================================================================
-- courses — shared, per-institution course catalog
--
-- institution_ref partitions the catalog (so courses dedup within an institution
-- even when its unitid is unresolved). Canonical attributes are best-effort
-- (last-write-wins); a program's divergent credits/name live on program_courses.
-- Courses are NOT generation-swept per program (they belong to many programs).
-- =============================================================================
CREATE TABLE IF NOT EXISTS courses (
    id                 BIGSERIAL PRIMARY KEY,
    institution_ref    TEXT NOT NULL,
    unitid             INTEGER,
    -- Part of the uniqueness key: a course definition belongs to a catalog year, the
    -- same way `programs.program_key` embeds one. Without it a 2026-2027 import would
    -- overwrite the definitions a 2025-2026 program was analysed against, and every
    -- SQL query against the older program would silently describe a degree that never
    -- existed. NOT NULL with an empty default because Postgres treats NULLs as distinct
    -- in a UNIQUE constraint, which would let duplicates through for the ~4% of degrees
    -- that carry no catalog year.
    catalog_year       TEXT NOT NULL DEFAULT '',
    course_code        TEXT NOT NULL,      -- the DegreeProgram course-map key, e.g. "CMPSC121"
    prefix             TEXT,
    number             TEXT,
    name               TEXT,
    credit_hours       REAL,
    credit_min         INTEGER,
    credit_max         INTEGER,
    prerequisites      JSONB,              -- {and|or|leaf} tree
    prerequisites_raw  TEXT,
    gen_ed_attributes  TEXT[],
    cross_listed_as    TEXT[],
    tags               TEXT[],
    generation         BIGINT NOT NULL DEFAULT 0,
    created_at         TIMESTAMPTZ DEFAULT NOW(),
    updated_at         TIMESTAMPTZ DEFAULT NOW(),
    UNIQUE (institution_ref, catalog_year, course_code)
);

-- =============================================================================
-- program_courses — M:N junction programs <-> courses
-- Joins to courses on (institution_ref, course_code). Carries per-program
-- overrides for the divergent-attribute case. Generation-swept per program.
-- =============================================================================
CREATE TABLE IF NOT EXISTS program_courses (
    id                    BIGSERIAL PRIMARY KEY,
    program_key           TEXT NOT NULL,
    -- Attribution; see `programs.created_by`.
    created_by            UUID DEFAULT auth.uid(),
    institution_ref       TEXT NOT NULL,
    catalog_year          TEXT NOT NULL DEFAULT '',  -- joins courses; see the note there
    course_code           TEXT NOT NULL,
    credit_hours_override REAL,
    name_as_listed        TEXT,
    -- Minimum passing grade as the catalog words it ("C", "C-", "B"). Fidelity only;
    -- the analysis does not read it.
    grade_minimum         TEXT,
    generation            BIGINT NOT NULL DEFAULT 0,
    UNIQUE (program_key, course_code)
);

-- =============================================================================
-- program_requirements — the requirement tree, flattened
--
-- req_path is a deterministic address of the node within the requirement tree;
-- parent_path gives the one_of adjacency. e.g. a one_of `concentrations`, option
-- `thesis`, its 2nd nested requirement -> req_path='concentrations#thesis#1',
-- parent_path='concentrations', option_id='thesis'. Top-level map entry `core`
-- -> req_path='core', parent_path=NULL, map_key='core'.
--
-- The irreducible/recursive bits stay as JSONB: `courses` (type=all list),
-- `selection_spec` (the whole from-clause incl. patterns/groups/include/exclude;
-- wildcards like "CS:2500+"/"*:*" aren't enumerable), and `req_constraints`.
-- Generation-swept per program.
-- =============================================================================
CREATE TABLE IF NOT EXISTS program_requirements (
    id                 BIGSERIAL PRIMARY KEY,
    program_key        TEXT NOT NULL,
    -- Attribution; see `programs.created_by`.
    created_by         UUID DEFAULT auth.uid(),
    req_path           TEXT NOT NULL,
    parent_path        TEXT,               -- NULL for top-level; else parent req_path
    map_key            TEXT,               -- top-level requirements-map key (NULL for nested)
    option_id          TEXT,               -- RequirementOption.id when under a one_of option
    option_name        TEXT,
    name               TEXT,
    req_type           TEXT NOT NULL,      -- 'all' | 'select' | 'one_of'
    category           TEXT,               -- major | supporting | gen_ed | elective
    count              INTEGER,
    credits            INTEGER,
    credit_min         INTEGER,
    credit_max         INTEGER,
    tags               TEXT[],
    courses            JSONB,              -- Vec<String> for type=all
    selection_spec     JSONB,              -- the FromClause (courses/pattern/include/exclude/groups/...)
    req_constraints    JSONB,              -- RequirementConstraints
    is_impossible      BOOLEAN NOT NULL DEFAULT false,  -- count > resolvable pool (queryable, not dropped)
    allow_double_count BOOLEAN,            -- derived from constraints.exclude_used (+ program default)
    -- Satisfied outside the modelled program: a gen-ed slate another office owns,
    -- transfer credit, and so on. Columns rather than JSONB because "which programs
    -- push credit outside themselves, and how much" is a cross-degree question. Carried
    -- for fidelity only -- the analysis does not add `external_credits` to any total.
    external_requirement BOOLEAN,
    external_credits   INTEGER,
    external_note      TEXT,
    generation         BIGINT NOT NULL DEFAULT 0,
    UNIQUE (program_key, req_path)
);

-- =============================================================================
-- analysis_runs — one row per `degree analyze` run of a program
--
-- Metrics are NOT columns on programs because they vary by run parameters
-- (iterations / sampling / mean-vs-median) AND by whether the analyzed degree
-- was trimmed. A run links to its parent program (program_key) but records the
-- exact analyzed artifact: `analyzed_document_hash` (always) and
-- `analyzed_document` (only when it differs from the program's document, e.g. a
-- trimmed variant that is NOT itself a stored program). Different configurations
-- of the same program coexist as distinct rows; `run_key` makes re-imports
-- idempotent:
--   run_key = sha256(program_key | analyzed_document_hash | variant |
--                    variations_run | sample_type | calc_strategy |
--                    sampling_strategy | max_plans | full_run | sort(include))
-- =============================================================================
CREATE TABLE IF NOT EXISTS analysis_runs (
    id                     BIGSERIAL PRIMARY KEY,
    run_key                TEXT UNIQUE NOT NULL,
    program_key            TEXT NOT NULL,            -- parent program (no FK; LEFT JOIN programs)
    analyzed_document_hash TEXT NOT NULL,            -- hash of the exact degree analyzed (trimmed variant if trimmed)
    variant                TEXT NOT NULL DEFAULT 'full',  -- 'full' | 'trimmed' | other transform label
    trimmed                BOOLEAN NOT NULL DEFAULT false,
    analyzed_document      JSONB,                    -- the analyzed degree when it differs from the program's document; NULL for full runs

    -- run parameters (nullable: a report may not record all of them)
    variations_run         INTEGER,
    sample_type            TEXT,
    calc_strategy          TEXT,                     -- mean | median
    sampling_strategy      TEXT,                     -- sequential | shuffled | stratified
    max_plans              INTEGER,
    full_run               BOOLEAN,
    included_courses       TEXT[],

    -- degree-level aggregate metrics
    degree_metrics         JSONB,                    -- {complexity:{min..q3}, credits:{...}, delay:{...}}
    complexity_mean        REAL,                     -- promoted from degree_metrics for ranking/filtering
    delay_mean             REAL,
    credits_mean           REAL,

    -- provenance and reproduction
    analyzer_version       TEXT,       -- crate version that produced the numbers
    -- TEXT, not BIGINT: the seed is a u64 and the enumeration routinely produces values
    -- above i64::MAX, which a BIGINT cannot hold — they arrived as NULL, silently
    -- defeating the reproducibility this column exists for. It is an opaque token, never
    -- range-queried, so storing the digits is both correct and clearer than a bit-cast
    -- that would display as negative.
    random_seed            TEXT,
    -- Advisory duplicate check, NOT the identity. `run_key` is a random surrogate, so
    -- omitting a field from this fingerprint costs a redundant row you can see and
    -- delete; using a content hash as the key made the same mistake destroy a run.
    config_fingerprint     TEXT,
    -- Metrics written by `db remetric` rather than by the run itself, so a patched row
    -- says so and the history stays honest.
    backfilled_metrics     TEXT[],

    generation             BIGINT NOT NULL DEFAULT 0,
    created_at             TIMESTAMPTZ DEFAULT NOW(),
    updated_at             TIMESTAMPTZ DEFAULT NOW()
);

-- =============================================================================
-- analysis_course_metrics — per run x course graph metrics
-- Promoted *_mean columns for cross-program ranking; full 7-stat breakdown in
-- `metrics` JSONB. Generation-swept per run.
-- =============================================================================
CREATE TABLE IF NOT EXISTS analysis_course_metrics (
    id              BIGSERIAL PRIMARY KEY,
    run_key         TEXT NOT NULL,
    program_key     TEXT NOT NULL,        -- denormalized for cross-run course queries
    course_code     TEXT NOT NULL,
    plan_count      INTEGER,              -- how many variations included this course
    complexity_mean REAL,
    centrality_mean REAL,
    delay_mean      REAL,
    blocking_mean   REAL,
    chain_length_mean REAL,            -- longest incoming prerequisite chain, per course
    metrics         JSONB,                -- {complexity,centrality,delay,blocking,chain_length} each {min..q3}
    generation      BIGINT NOT NULL DEFAULT 0,
    UNIQUE (run_key, course_code)
);

-- =============================================================================
-- analysis_plans — per run x selected exemplar plan (shortest/longest/samples)
-- Generation-swept per run.
-- =============================================================================
CREATE TABLE IF NOT EXISTS analysis_plans (
    id               BIGSERIAL PRIMARY KEY,
    run_key          TEXT NOT NULL,
    program_key      TEXT NOT NULL,
    plan_index       INTEGER NOT NULL,    -- position within the run's selected_plans
    category         TEXT,                -- 'Shortest Path' | 'Longest Path' | 'Random Sample' | ...
    terms_required   INTEGER,
    total_complexity REAL,
    longest_delay    REAL,
    credits          REAL,
    course_count     INTEGER,
    is_calc_ready    BOOLEAN,
    critical_path    JSONB,               -- [course_code, ...]
    schedule         JSONB,               -- [{term, courses:[...], credits}, ...]
    generation       BIGINT NOT NULL DEFAULT 0,
    UNIQUE (run_key, plan_index)
);

-- =============================================================================
-- Indexes
-- =============================================================================
CREATE INDEX IF NOT EXISTS idx_programs_unitid       ON programs (unitid);
CREATE INDEX IF NOT EXISTS idx_programs_cip_code     ON programs (cip_code);
CREATE INDEX IF NOT EXISTS idx_programs_degree_type  ON programs (degree_type);
CREATE INDEX IF NOT EXISTS idx_programs_program_kind ON programs (program_kind);
CREATE INDEX IF NOT EXISTS idx_programs_discipline   ON programs (discipline);
CREATE INDEX IF NOT EXISTS idx_programs_tags         ON programs USING GIN (tags);
CREATE INDEX IF NOT EXISTS idx_programs_verified     ON programs (verified) WHERE verified = true;
CREATE INDEX IF NOT EXISTS idx_programs_unresolved   ON programs (institution_resolved) WHERE institution_resolved = false;
CREATE INDEX IF NOT EXISTS idx_programs_impossible   ON programs (has_impossible_requirements) WHERE has_impossible_requirements = true;

CREATE INDEX IF NOT EXISTS idx_courses_prefix_number ON courses (prefix, number);
CREATE INDEX IF NOT EXISTS idx_courses_name_trgm     ON courses USING GIN (name gin_trgm_ops);
CREATE INDEX IF NOT EXISTS idx_courses_unitid        ON courses (unitid);
CREATE INDEX IF NOT EXISTS idx_courses_inst_ref      ON courses (institution_ref, catalog_year);

CREATE INDEX IF NOT EXISTS idx_program_courses_pk     ON program_courses (program_key);
CREATE INDEX IF NOT EXISTS idx_program_courses_lookup ON program_courses (institution_ref, catalog_year, course_code);

CREATE INDEX IF NOT EXISTS idx_program_reqs_pk       ON program_requirements (program_key);
CREATE INDEX IF NOT EXISTS idx_program_reqs_parent   ON program_requirements (program_key, parent_path);
CREATE INDEX IF NOT EXISTS idx_program_reqs_dblcount ON program_requirements (allow_double_count) WHERE allow_double_count = true;
CREATE INDEX IF NOT EXISTS idx_program_reqs_category ON program_requirements (category);

CREATE INDEX IF NOT EXISTS idx_analysis_runs_program    ON analysis_runs (program_key);
CREATE INDEX IF NOT EXISTS idx_analysis_runs_variant    ON analysis_runs (variant);
CREATE INDEX IF NOT EXISTS idx_analysis_runs_complexity ON analysis_runs (complexity_mean);

CREATE INDEX IF NOT EXISTS idx_acm_run            ON analysis_course_metrics (run_key);
CREATE INDEX IF NOT EXISTS idx_acm_program_course ON analysis_course_metrics (program_key, course_code);
CREATE INDEX IF NOT EXISTS idx_acm_complexity     ON analysis_course_metrics (complexity_mean);

CREATE INDEX IF NOT EXISTS idx_analysis_plans_run     ON analysis_plans (run_key);
CREATE INDEX IF NOT EXISTS idx_analysis_plans_program ON analysis_plans (program_key);
CREATE INDEX IF NOT EXISTS idx_analysis_plans_category ON analysis_plans (category);

-- =============================================================================
-- Row-Level Security
-- Mirrors the auth-required model: every read AND write needs
-- `auth.role() = 'authenticated'`. Idempotent: policies dropped before create.
-- degree_types is a static lookup (read-only for clients; seeded via exec-sql).
-- =============================================================================
ALTER TABLE programs                ENABLE ROW LEVEL SECURITY;
ALTER TABLE courses                 ENABLE ROW LEVEL SECURITY;
ALTER TABLE program_courses         ENABLE ROW LEVEL SECURITY;
ALTER TABLE program_requirements    ENABLE ROW LEVEL SECURITY;
ALTER TABLE degree_types            ENABLE ROW LEVEL SECURITY;
ALTER TABLE analysis_runs           ENABLE ROW LEVEL SECURITY;
-- =============================================================================
-- Later columns
--
-- Added after these tables first shipped. `CREATE TABLE IF NOT EXISTS` above is a no-op
-- on an existing database, so without these an instance created before 2026-09-23 would
-- reach the policies below and fail with `42703 column "created_by" does not exist`.
-- =============================================================================
ALTER TABLE programs             ADD COLUMN IF NOT EXISTS created_by           UUID DEFAULT auth.uid();
ALTER TABLE program_courses      ADD COLUMN IF NOT EXISTS created_by           UUID DEFAULT auth.uid();
ALTER TABLE program_courses      ADD COLUMN IF NOT EXISTS grade_minimum        TEXT;
ALTER TABLE program_requirements ADD COLUMN IF NOT EXISTS created_by           UUID DEFAULT auth.uid();
ALTER TABLE program_requirements ADD COLUMN IF NOT EXISTS external_requirement BOOLEAN;
ALTER TABLE program_requirements ADD COLUMN IF NOT EXISTS external_credits     INTEGER;
ALTER TABLE program_requirements ADD COLUMN IF NOT EXISTS external_note        TEXT;
ALTER TABLE analysis_course_metrics ADD COLUMN IF NOT EXISTS chain_length_mean REAL;
ALTER TABLE courses              ADD COLUMN IF NOT EXISTS catalog_year         TEXT NOT NULL DEFAULT '';
ALTER TABLE program_courses      ADD COLUMN IF NOT EXISTS catalog_year         TEXT NOT NULL DEFAULT '';
ALTER TABLE programs             ADD COLUMN IF NOT EXISTS version_date         DATE;
ALTER TABLE programs             ADD COLUMN IF NOT EXISTS country              TEXT DEFAULT 'US';

-- Indexes on the later columns: they cannot sit with the others above, which run
-- before these columns exist on a database created earlier.
CREATE INDEX IF NOT EXISTS idx_programs_degree_version ON programs (degree_id, version_date);
CREATE INDEX IF NOT EXISTS idx_programs_country        ON programs (country);
CREATE INDEX IF NOT EXISTS idx_institutions_intl_country ON institutions_intl (country);

-- program_key_has_no_cip: refuse pre-0.7.0 keys, so an old client importing into a
-- re-keyed database fails loudly instead of inserting a second copy of the program.
--
-- On `programs` a key is refused when it starts with exactly the prefix its own columns
-- give under the old rule, `prog:<inst>|<cip>|<catalog_year>|<degree_type>|` — exact, not
-- a pattern, so a new key cannot match by accident, even with a blank CIP or catalog year.
-- The five child tables carry no CIP column, so they refuse the old shape instead, a CIP
-- right after the institution. They need it as much as `programs` does: an import writes
-- the program row last, so without them an old client's refused import would still leave
-- its child rows behind under a key that names no program. (A pre-0.7.0 key with a
-- *blank* CIP, `prog:<inst>||…`, passes the child check — no shape tells it from a new key
-- with a blank catalog year — and is refused only at the program row.)
--
-- Each is added only if every existing row satisfies it, so re-applying this file to a
-- database that still holds old keys does not fail; it raises a NOTICE instead. Run
-- docs/database/historical/program-key-drop-cip.sql there, which re-keys and adds them.
-- `db bootstrap` (the Management API) does not show NOTICEs; `--print | psql` does.
DO $$
DECLARE
  t text;
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_constraint
                  WHERE conname = 'program_key_has_no_cip' AND conrelid = 'programs'::regclass) THEN
    BEGIN
      ALTER TABLE programs ADD CONSTRAINT program_key_has_no_cip CHECK (NOT starts_with(
        program_key,
        'prog:' || coalesce(unitid::text, institution_ref) || '|' || coalesce(cip_code, '')
          || '|' || coalesce(catalog_year, '') || '|' || coalesce(degree_type, '') || '|'));
    EXCEPTION WHEN check_violation THEN
      RAISE NOTICE 'programs still holds pre-0.7.0 keys (with the CIP); program_key_has_no_cip '
                   'not added. Run docs/database/historical/program-key-drop-cip.sql.';
      RETURN;
    END;
  END IF;
  FOREACH t IN ARRAY ARRAY['program_courses', 'program_requirements', 'analysis_runs',
                           'analysis_plans', 'analysis_course_metrics'] LOOP
    IF NOT EXISTS (SELECT 1 FROM pg_constraint
                    WHERE conname = 'program_key_has_no_cip' AND conrelid = t::regclass) THEN
      BEGIN
        EXECUTE format('ALTER TABLE %I ADD CONSTRAINT program_key_has_no_cip CHECK (program_key !~ %L)',
                       t, '^prog:[^|]+\|\d\d\.\d{4}\|');
      EXCEPTION WHEN check_violation THEN
        RAISE NOTICE '% still holds pre-0.7.0 keys; program_key_has_no_cip not added. Run '
                     'docs/database/historical/program-key-drop-cip.sql.', t;
        RETURN;
      END;
    END IF;
  END LOOP;
END $$;

-- One-off backfill, NOT run by this file: date the programs imported before
-- version_date existed by their import time. `generation` is the import's epoch
-- milliseconds. Run by hand once, if wanted; re-running is harmless (only NULLs change).
--
--   UPDATE programs
--      SET version_date = to_timestamp(generation / 1000.0)::date
--    WHERE version_date IS NULL AND generation > 0;

-- =============================================================================
-- programs_latest — the newest version of each program
--
-- One row per (institution, degree): the institution is the unitid when there is one,
-- else institution_ref (non-US and unresolved schools); the degree is degree_id, or the
-- program_key itself when degree_id is NULL so undated id-less programs are not
-- collapsed into one. Newest = latest version_date (undated rows last), then the most
-- recent import (generation). degree_id spans catalog years, so rows from different
-- years compete too: the winner is the latest version_date, else the latest import --
-- not one row per year, and not necessarily the newest catalog_year when undated.
--
-- security_invoker so the caller's RLS on `programs` applies; a plain view would read
-- as its owner and bypass it.
-- =============================================================================
CREATE OR REPLACE VIEW programs_latest WITH (security_invoker = true) AS
SELECT DISTINCT ON (coalesce(p.unitid::text, p.institution_ref), coalesce(p.degree_id, p.program_key))
       p.*
  FROM programs p
 ORDER BY coalesce(p.unitid::text, p.institution_ref),
          coalesce(p.degree_id, p.program_key),
          p.version_date DESC NULLS LAST,
          p.generation DESC;


ALTER TABLE analysis_course_metrics ENABLE ROW LEVEL SECURITY;
ALTER TABLE analysis_plans          ENABLE ROW LEVEL SECURITY;
ALTER TABLE institutions_intl       ENABLE ROW LEVEL SECURITY;

-- programs
DROP POLICY IF EXISTS "auth read programs"  ON programs;
CREATE POLICY "auth read programs"  ON programs FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write programs" ON programs;
DROP POLICY IF EXISTS "owner write programs" ON programs;
CREATE POLICY "auth write programs" ON programs FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- courses
DROP POLICY IF EXISTS "auth read courses"  ON courses;
CREATE POLICY "auth read courses"  ON courses FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write courses" ON courses;
CREATE POLICY "auth write courses" ON courses FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- program_courses
DROP POLICY IF EXISTS "auth read program_courses"  ON program_courses;
CREATE POLICY "auth read program_courses"  ON program_courses FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write program_courses" ON program_courses;
DROP POLICY IF EXISTS "owner write program_courses" ON program_courses;
CREATE POLICY "auth write program_courses" ON program_courses FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- program_requirements
DROP POLICY IF EXISTS "auth read program_requirements"  ON program_requirements;
CREATE POLICY "auth read program_requirements"  ON program_requirements FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write program_requirements" ON program_requirements;
DROP POLICY IF EXISTS "owner write program_requirements" ON program_requirements;
CREATE POLICY "auth write program_requirements" ON program_requirements FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- degree_types (read-only for clients)
DROP POLICY IF EXISTS "auth read degree_types" ON degree_types;
CREATE POLICY "auth read degree_types" ON degree_types FOR SELECT USING (auth.role() = 'authenticated');

-- analysis_runs
DROP POLICY IF EXISTS "auth read analysis_runs"  ON analysis_runs;
CREATE POLICY "auth read analysis_runs"  ON analysis_runs FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write analysis_runs" ON analysis_runs;
CREATE POLICY "auth write analysis_runs" ON analysis_runs FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- analysis_course_metrics
DROP POLICY IF EXISTS "auth read analysis_course_metrics"  ON analysis_course_metrics;
CREATE POLICY "auth read analysis_course_metrics"  ON analysis_course_metrics FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write analysis_course_metrics" ON analysis_course_metrics;
CREATE POLICY "auth write analysis_course_metrics" ON analysis_course_metrics FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- analysis_plans
DROP POLICY IF EXISTS "auth read analysis_plans"  ON analysis_plans;
CREATE POLICY "auth read analysis_plans"  ON analysis_plans FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write analysis_plans" ON analysis_plans;
CREATE POLICY "auth write analysis_plans" ON analysis_plans FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- program_cips
ALTER TABLE program_cips ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS "auth read program_cips"  ON program_cips;
CREATE POLICY "auth read program_cips"  ON program_cips FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write program_cips" ON program_cips;
CREATE POLICY "auth write program_cips" ON program_cips FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- institutions_intl
DROP POLICY IF EXISTS "auth read institutions_intl"  ON institutions_intl;
CREATE POLICY "auth read institutions_intl"  ON institutions_intl FOR SELECT USING (auth.role() = 'authenticated');
DROP POLICY IF EXISTS "auth write institutions_intl" ON institutions_intl;
CREATE POLICY "auth write institutions_intl" ON institutions_intl FOR ALL USING (auth.role() = 'authenticated') WITH CHECK (auth.role() = 'authenticated');

-- =============================================================================
-- Table access for signed-in users (see the same section in schema.sql)
-- =============================================================================
GRANT SELECT ON degree_types, programs_latest TO authenticated;
GRANT SELECT, INSERT, UPDATE, DELETE ON
    programs, institutions_intl, program_cips, courses, program_courses,
    program_requirements, analysis_runs, analysis_course_metrics, analysis_plans
    TO authenticated;
GRANT USAGE ON SEQUENCE
    programs_id_seq, program_cips_id_seq, courses_id_seq, program_courses_id_seq,
    program_requirements_id_seq, analysis_runs_id_seq, analysis_course_metrics_id_seq,
    analysis_plans_id_seq
    TO authenticated;

-- =============================================================================
-- query_readonly — the backend half of `nuanalytics db query --sql`
-- =============================================================================
-- PostgREST exposes no SQL endpoint, and `db exec-sql` reaches the Supabase
-- Management API, which needs a project ref a self-hosted deployment does not
-- have. This function is how arbitrary SELECTs reach both deployments over the
-- one transport the client already speaks.
--
-- Safety rests on two engine-enforced layers. Both were verified against this
-- deployment; the SQLSTATEs below are the ones actually observed.
--
--   1. STABLE makes PostgREST run the call in a READ ONLY transaction, and
--      Postgres then refuses every write. This is the guarantee. Observed:
--      SELECT nextval(...) through /rest/v1/rpc/ fails 25006 "cannot execute
--      nextval() in a read-only transaction" and the sequence does not move.
--
--      Be precise about why, because the obvious explanation is wrong: plpgsql
--      does run a non-volatile function's dynamic SQL through SPI with
--      read_only = true, but that flag only rejects non-SELECT *commands* — it
--      does NOT stop a volatile function called inside a SELECT from writing.
--      The same query_readonly('SELECT nextval(...)') called over psql, in an
--      ordinary read-write transaction, succeeds and advances the sequence.
--      The read-only-ness therefore comes from the transaction PostgREST opens
--      on the strength of this volatility marker.
--
--      Consequence worth knowing: this function is only read-only when reached
--      through PostgREST. Nothing in NuAnalytics calls it another way — the
--      client speaks nothing but PostgREST — but a direct psql caller gets no
--      such protection.
--
--   2. The wrapping below puts `q` in a scalar subquery position, so it has to
--      be a SELECT. Observed: bare DML is a syntax error (42601) and a
--      data-modifying CTE is refused 0A000 "WITH clause containing a
--      data-modifying statement must be at the top level". This is what
--      catches a write smuggled past a client-side check with a semicolon.
--
-- SECURITY INVOKER with a fixed search_path keeps the caller's own RLS in force
-- and blocks a search-path hijack. It is NOT a write barrier: this schema
-- grants authenticated members FOR ALL on several tables.
--
-- Only a signed-in user may call it, so EXECUTE is revoked from `anon` by name as well as
-- from PUBLIC. Supabase installations created before 2026-12-21 grant EXECUTE on every new
-- function to `anon` directly, and revoking from PUBLIC leaves that in place: anyone with
-- the anon key, which is public, could then run any SELECT. RLS still hid the tables, but
-- not the database's settings, where older self-hosted stacks keep the JWT secret.
--
-- The client-side check in src/core/query/sql.rs is for a clearer message
-- before a round trip. It is not part of the guarantee.
--
-- max_rows bounds the response. The result is a single jsonb value, so
-- PGRST_DB_MAX_ROWS does not apply to it and an unbounded query would return
-- one very large payload rather than being capped.
--
-- statement_timeout stops a runaway scan holding a connection open.
CREATE OR REPLACE FUNCTION public.query_readonly(q text, max_rows integer DEFAULT 1000)
RETURNS jsonb
LANGUAGE plpgsql
STABLE
SECURITY INVOKER
SET search_path = public, pg_temp
SET statement_timeout = '30s'
AS $$
DECLARE
    result jsonb;
BEGIN
    IF max_rows IS NULL OR max_rows < 1 THEN
        RAISE EXCEPTION 'max_rows must be a positive integer, got %', max_rows;
    END IF;
    -- `qr_row.*`, not a bare `qr_row`: a bare name resolves to a *column* first, so a
    -- query returning a column with the alias's name would have every row replaced by
    -- that column's value. `alias.*` can only mean the whole row.
    -- The `\n` before the closing parenthesis keeps a query that ends in a `--` comment
    -- from commenting out the wrapper.
    EXECUTE format(
        E'SELECT coalesce(jsonb_agg(qr_row.*), ''[]''::jsonb) FROM (SELECT * FROM (%s\n) AS inner_q LIMIT %s) AS qr_row',
        q, max_rows
    )
    INTO result;
    RETURN result;
END;
$$;

REVOKE ALL ON FUNCTION public.query_readonly(text, integer) FROM PUBLIC, anon;
GRANT EXECUTE ON FUNCTION public.query_readonly(text, integer) TO authenticated;

-- -----------------------------------------------------------------------------
-- query_readonly_params — the same, with the query's inputs bound, not spliced
-- -----------------------------------------------------------------------------
-- The curated queries compiled into nuanalytics (src/core/query/catalog/*.sql) take
-- inputs — a unitid, a CIP prefix, a year. They are bound here with EXECUTE ... USING:
-- the query reads them from `$1`, the `params` object (`($1->>'unitid')::int`), and
-- no value is ever pasted into the SQL text. So the text that runs is byte-for-byte
-- the compiled-in file, and a value containing a quote is just a value.
--
-- Everything the read-only guarantee rests on is the same as query_readonly above,
-- and must stay the same: STABLE (PostgREST's READ ONLY transaction), the subquery
-- wrapping, SECURITY INVOKER with a fixed search_path, max_rows, statement_timeout.
--
-- A separate name rather than an overload of query_readonly: PostgREST resolves an
-- RPC by name and argument names, and two candidates for one call is PGRST203.
CREATE OR REPLACE FUNCTION public.query_readonly_params(
    q text,
    params jsonb DEFAULT '{}'::jsonb,
    max_rows integer DEFAULT 1000
)
RETURNS jsonb
LANGUAGE plpgsql
STABLE
SECURITY INVOKER
SET search_path = public, pg_temp
SET statement_timeout = '30s'
AS $$
DECLARE
    result jsonb;
BEGIN
    IF max_rows IS NULL OR max_rows < 1 THEN
        RAISE EXCEPTION 'max_rows must be a positive integer, got %', max_rows;
    END IF;
    IF jsonb_typeof(params) IS DISTINCT FROM 'object' THEN
        RAISE EXCEPTION 'params must be a JSON object, got %', jsonb_typeof(params);
    END IF;
    EXECUTE format(
        E'SELECT coalesce(jsonb_agg(qr_row.*), ''[]''::jsonb) FROM (SELECT * FROM (%s\n) AS inner_q LIMIT %s) AS qr_row',
        q, max_rows
    )
    INTO result
    USING params;
    RETURN result;
END;
$$;

REVOKE ALL ON FUNCTION public.query_readonly_params(text, jsonb, integer) FROM PUBLIC, anon;
GRANT EXECUTE ON FUNCTION public.query_readonly_params(text, jsonb, integer) TO authenticated;
