//! Plan generator for enumerating all possible degree plans
//!
//! Generates all valid combinations of course selections that satisfy
//! a degree's requirements, using lazy iteration to handle large plan spaces.
//!
//! The generator separates requirements into two categories:
//! - **Major requirements**: Enumerated to generate all possible plan combinations
//! - **Non-major requirements** (`gen_ed`, supporting, elective): Simplified to first/shortest option
//!
//! This design keeps combinatorial explosion manageable while still capturing
//! the meaningful variations in degree complexity.
//!
//! # Sampling Strategies
//!
//! The generator supports different sampling strategies to control how plans are
//! enumerated:
//!
//! - **Sequential**: Default enumeration order (may bias towards simpler plans first)
//! - **Shuffled**: Randomizes the order of plan generation so a sample spans the whole plan space
//! - **Stratified**: *not yet implemented* — accepted as an alias for Shuffled
//!
//! Shuffled sampling is recommended when computing aggregate statistics to avoid
//! systematic bias in the median/quartile calculations.

use super::choice_space::{Choice, ChoiceSpace, Selection};
use super::course_reference::{courses_named, expand_course_list, reference_credits};
use super::credit_choices::CreditPool;
use super::gen_ed_tracker::GenEdTracker;
use super::placeholder::resized_for;
use super::plan_order::PlanOrder;
use super::plan_variant::PlanVariant;
use super::requirement_resolver::{stated_credits, RequirementResolver, ResolvedRequirement};
use crate::core::models::course::Course;
use crate::core::models::degree::{Requirement, RequirementType};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::marker::PhantomData;

/// Categories whose requirements are enumerated as plan-variation choice points.
///
/// `elective` is included so a "choose k of N" elective pool actually produces
/// plan variety; without it every converted program collapsed to a single plan
/// (`variations_run = 1`). Oversized pools stay memory-safe because the resolver
/// caps how many combinations it materializes (see `MAX_MATERIALIZED_COMBINATIONS`).
/// `gen_ed`/`supporting` are deliberately excluded — they keep their flat,
/// credit-reducing treatment.
const ENUMERABLE_CATEGORIES: [&str; 2] = ["major", "elective"];

/// Check if a course key represents a placeholder course
///
/// Placeholder courses are generated for requirements that use wildcard patterns
/// or when specific courses aren't enumerated. They follow naming conventions like:
/// - `ELEC001`, `ELEC002S` — free electives, from `PlanGenerator::add_elective_placeholders`
/// - `GE01`, `AC01`, `FE01`, `WRTC01` — gen-ed placeholders, from
///   `requirement_resolver`'s `sanitize_placeholder_prefix`
///
/// The discriminator for the second family is the *number*: placeholders are numbered
/// below 100, real catalogue courses are not (`CS101`, `PSY100`, `CT301` are courses).
///
/// This is the single definition of a placeholder's *name* for the crate — plan validation
/// and the per-course metrics filter both depend on it agreeing with the generators above.
/// A real course can be named like one (`ELEC2200`, `CS70`), so a caller with a catalog
/// asks it first.
/// Two earlier private copies disagreed with it in opposite directions: one required an
/// `ELEC_` prefix nothing emits (so every placeholder leaked into `per_course_metrics`),
/// the other accepted any 2-4 letter prefix with up to 3 digits (so `CS101` was treated
/// as a placeholder).
#[must_use]
pub fn is_placeholder_course(course_key: &str) -> bool {
    if course_key.starts_with(crate::core::degree::placeholder::ELECTIVE_PREFIX) {
        return true;
    }

    // Check for 2-4 letter prefix followed by digits
    let prefix_len = course_key
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .count();
    if (2..=4).contains(&prefix_len) {
        let suffix = &course_key[prefix_len..];
        // Placeholder if suffix is just digits, optionally followed by the partial-credit
        // marker: `S` or `S<n>` (see `core::degree::placeholder`).
        if suffix.chars().all(|c| c.is_ascii_digit() || c == 'S') && !suffix.is_empty() {
            // The number is the part before any `S`. Reading every digit instead made
            // `FE99S1` look like course number 991 and escape recognition.
            let digits: String = suffix.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(num) = digits.parse::<u32>() {
                // Real course numbers are typically 3-4 digits (100-9999)
                // Placeholders are typically 1-2 digits (01-99)
                return num < 100;
            }
        }
    }

    false
}

/// Extract gen-ed attribute code from a requirement name
///
/// Looks for patterns like "(FQ)", "(FW)", "(DA/DH/DL)" in requirement names.
/// Returns the first code found in parentheses.
///
/// # Examples
/// - "Quantitative Reasoning (FQ)" → Some("FQ")
/// - "Written Communication (FW)" → Some("FW")
/// - "Arts, Humanities, and Literature (DA/DH/DL)" → Some("DA")
/// - "Core Courses" → None
fn extract_gen_ed_code(name: &str) -> Option<String> {
    // Find text within parentheses at the end of the name
    if let Some(start) = name.rfind('(') {
        if let Some(end) = name.rfind(')') {
            if start < end {
                let code_section = &name[start + 1..end];
                // Handle multiple codes separated by /
                // Return the first one as the primary code
                let first_code = code_section.split('/').next()?;
                let trimmed = first_code.trim();
                if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// Strategy for sampling plans during generation
///
/// Different strategies trade off between performance and statistical accuracy:
/// - Sequential is fastest but may produce biased statistics
/// - Shuffled samples the whole plan space at the cost of pre-computing indices
/// - Stratified is accepted but not yet implemented; it behaves as Shuffled
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SamplingStrategy {
    /// Sequential enumeration (first combinations first)
    /// Fast but may bias statistics towards simpler plans
    Sequential,
    /// Shuffled random order so a sample spans the whole plan space
    /// Recommended for accurate median/quartile computation
    #[default]
    Shuffled,
    /// Stratified sampling across complexity strata.
    ///
    /// **Not implemented.** Accepted for forward compatibility and currently dispatched
    /// to [`Self::Shuffled`] (see `PlanIterator::new`). Do not choose it
    /// expecting stratification.
    /// Ensures good coverage of complexity range
    Stratified,
}

impl SamplingStrategy {
    /// The strategy's name, as configuration, options and reports spell it.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
            Self::Shuffled => "shuffled",
            Self::Stratified => "stratified",
        }
    }
}

impl std::fmt::Display for SamplingStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for SamplingStrategy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "sequential" | "seq" => Ok(Self::Sequential),
            "shuffled" | "shuffle" | "random" => Ok(Self::Shuffled),
            "stratified" | "strat" => Ok(Self::Stratified),
            _ => Err(format!(
                "Unknown sampling strategy '{s}': expected 'sequential', 'shuffled', or 'stratified'"
            )),
        }
    }
}

/// Derive a stable enumeration seed from a degree's canonical text.
///
/// Analysis must be reproducible: the same degree analysed twice has to enumerate the
/// same plans, or two runs of identical inputs disagree and nothing downstream —
/// comparing a metric across analyzer versions, backfilling a metric onto a stored run —
/// can be trusted. Until 2026-09-22 the CLI left the seed unset and took thread-local
/// entropy, so three runs of one degree gave 496, 497 and 493 plans and metric means
/// differing in the third decimal.
///
/// Content-derived rather than random so it needs no storage to reproduce, and so two
/// machines analysing the same degree agree.
#[must_use]
pub fn default_seed_for_document(canonical: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    canonical.hash(&mut hasher);
    hasher.finish()
}

/// The default seed for a degree program, blind to analysis-only metadata.
///
/// [`Requirement::fills_to_total`](crate::core::models::degree::Requirement::fills_to_total)
/// sizes a block's credits *after* enumeration and does not change the plan space, so it is
/// cleared before hashing. Letting it into the seed re-sampled every flagged degree: adding
/// the flag to Colorado State's CS degree left 3 of 10,000 enumerated plans in common with
/// the unflagged run, so its selected plans and metrics moved for reasons unrelated to the
/// flag. Excluded, a flagged degree enumerates exactly the plans it did before and only
/// the free-elective sizing differs.
///
/// For an unflagged program this is identical to hashing its canonical JSON directly,
/// because the flag is omitted when unset — so no stored run's seed changes.
#[must_use]
pub fn default_seed_for_program(program: &crate::core::models::DegreeProgram) -> u64 {
    let canonical = if program
        .requirements
        .values()
        .any(|r| r.fills_to_total.is_some())
    {
        let mut unflagged = program.clone();
        for req in unflagged.requirements.values_mut() {
            req.fills_to_total = None;
        }
        crate::core::degree::serialize_degree_json(&unflagged, false)
    } else {
        crate::core::degree::serialize_degree_json(program, false)
    };
    default_seed_for_document(&canonical.unwrap_or_default())
}

/// Configuration for plan generation
#[derive(Debug, Clone)]
pub struct PlanGeneratorConfig {
    /// Maximum number of plans to generate (safety cap)
    pub max_plans: usize,

    /// Skip plans that are equivalent (same courses, same metrics)
    /// Defaults to true - use `full_run` to disable
    pub ignore_duplicates: bool,

    /// Number of random plans to sample
    pub sample_count: usize,

    /// Target total credits for the degree (adds placeholder electives if needed)
    pub target_credits: Option<u32>,

    /// Sampling strategy for plan enumeration
    /// Defaults to Shuffled so statistics describe the whole plan space
    pub sampling_strategy: SamplingStrategy,

    /// Random seed for reproducible shuffling (None = random)
    pub random_seed: Option<u64>,

    /// Courses to always include in all generated plans
    /// These courses will satisfy requirements if applicable, reducing plan options
    pub include_courses: Vec<String>,

    /// Courses to exclude from plan generation
    /// These courses will be filtered out from all variable requirement choices
    pub exclude_courses: Vec<String>,
}

impl Default for PlanGeneratorConfig {
    fn default() -> Self {
        Self {
            max_plans: 1_000,
            ignore_duplicates: true,
            sample_count: 5,
            target_credits: None,
            sampling_strategy: SamplingStrategy::Shuffled,
            random_seed: None,
            include_courses: Vec::new(),
            exclude_courses: Vec::new(),
        }
    }
}

/// Statistics about plan generation
#[derive(Debug, Clone, Default)]
pub struct PlanGenerationStats {
    /// Combinations of requirement choices: an upper bound on the distinct plans, unless
    /// `pools_sampled`. `usize::MAX` stands for any larger number.
    pub total_possible: usize,

    /// Whether some `select` pool had too many combinations to list and was sampled, which
    /// makes `total_possible` an undercount
    pub pools_sampled: bool,

    /// Number of plans actually generated
    pub plans_generated: usize,

    /// Number of plans skipped due to duplicates
    pub duplicates_skipped: usize,

    /// Number of variable requirements contributing to plan explosion
    pub variable_requirements: usize,

    /// Breakdown of choices per variable requirement
    pub requirement_choices: Vec<(String, usize)>,

    /// Total credits from major requirements
    pub major_credits: f32,

    /// Total credits from non-major requirements (`gen_ed`, supporting, etc.)
    pub non_major_credits: f32,

    /// Credits added from placeholder electives
    pub elective_placeholder_credits: f32,
}

impl PlanGenerationStats {
    /// Whether plan generation left plans out: it stopped short of `total_possible`, or a
    /// sampled pool kept some out of that count.
    #[must_use]
    pub const fn was_truncated(&self) -> bool {
        self.plans_generated < self.total_possible || self.pools_sampled
    }

    /// Whether a run capped at `max_plans` visits every plan there is.
    #[must_use]
    pub const fn fits_within(&self, max_plans: usize) -> bool {
        self.total_possible <= max_plans && !self.pools_sampled
    }
}

/// Generates all possible degree plans from requirements
///
/// The generator separates requirements by category:
/// - Major requirements are enumerated to generate all combinations
/// - Non-major requirements (`gen_ed`, supporting, elective) use simplest option
/// - Gen-ed requirements are reduced/skipped if already satisfied by major courses
/// - Placeholder electives are added to reach target credits if specified
/// - If `include_courses` is specified, those courses are always included and
///   requirements they satisfy are locked to those specific courses
pub struct PlanGenerator<'a> {
    /// Major requirements to enumerate (category = "major")
    major_requirements: Vec<ResolvedRequirement>,

    /// Non-major requirements with fixed (first) choice
    non_major_courses: Vec<String>,

    /// Credits from non-major requirements
    non_major_credits: f32,

    /// Course credit information
    course_credits: HashMap<String, f32>,

    /// Configuration
    config: PlanGeneratorConfig,

    /// Courses that must be included in all plans
    include_courses: HashSet<String>,

    /// Nothing is borrowed from the catalog once the generator is built; this keeps the
    /// lifetime in the type's public signature.
    catalog: PhantomData<&'a HashMap<String, Course>>,
}

impl<'a> PlanGenerator<'a> {
    /// Create a new plan generator
    ///
    /// Separates requirements into major (enumerated) and non-major (simplified).
    /// Tracks gen-ed attributes from major/supporting courses to reduce duplicate credits.
    /// If `include_courses` are specified, requirements they satisfy are locked to those courses.
    ///
    /// # Arguments
    /// * `requirements` - Degree requirements to generate plans from
    /// * `courses` - Available courses for pattern matching and credits
    /// * `config` - Generation configuration
    #[must_use]
    pub fn new(
        requirements: &HashMap<String, Requirement>,
        courses: &'a HashMap<String, Course>,
        config: PlanGeneratorConfig,
    ) -> Self {
        // Build the set of included courses
        let include_set: HashSet<String> = config.include_courses.iter().cloned().collect();

        // Resolve requirements into enumerable choices
        let mut req_resolver = RequirementResolver::new(courses);
        let mut resolved = req_resolver.resolve_all(requirements);

        // If we have include_courses, filter choices to lock in those courses
        if !include_set.is_empty() {
            resolved = Self::apply_include_filter(resolved, &include_set);
        }

        // If we have exclude_courses, filter them out from choices
        let exclude_set: HashSet<String> = config.exclude_courses.iter().cloned().collect();
        if !exclude_set.is_empty() {
            resolved = Self::apply_exclude_filter(resolved, &exclude_set);
        }

        // Build credit lookup
        let course_credits: HashMap<String, f32> = courses
            .iter()
            .map(|(k, c)| (k.clone(), c.credit_hours))
            .collect();

        // Partition into major, supporting, gen_ed, and other requirements
        let (major_requirements, other_requirements): (Vec<_>, Vec<_>) =
            resolved.into_iter().partition(|r| {
                r.category
                    .as_ref()
                    .is_some_and(|cat| ENUMERABLE_CATEGORIES.contains(&cat.as_str()))
            });

        // Further partition non-major requirements
        let (supporting_requirements, remaining_requirements): (Vec<_>, Vec<_>) =
            other_requirements
                .into_iter()
                .partition(|r| r.category.as_ref().is_some_and(|cat| cat == "supporting"));

        let (gen_ed_requirements, elective_requirements): (Vec<_>, Vec<_>) = remaining_requirements
            .into_iter()
            .partition(|r| r.category.as_ref().is_some_and(|cat| cat == "gen_ed"));

        let supporting_courses =
            Self::collect_courses_from_requirements(&supporting_requirements, &course_credits);

        // The gen-ed attributes the rest of the plan already carries: the supporting courses,
        // any included one, and the first choice of each major requirement, standing for
        // whatever a plan takes. Each course once: one listed under two requirements would
        // otherwise count twice.
        let elsewhere: BTreeSet<String> = major_requirements
            .iter()
            .filter_map(|req| req.choices.first())
            .flat_map(|choice| expand_course_list(&choice))
            .chain(supporting_courses.iter().cloned())
            .chain(include_set.iter().cloned())
            .collect();
        let mut carried = GenEdTracker::new();
        for course_key in &elsewhere {
            carried.record_course_by_key(course_key, courses);
        }

        let gen_ed_courses = Self::process_gen_ed_requirements(
            &gen_ed_requirements,
            &carried,
            &course_credits,
            requirements,
        );

        // Collect elective courses
        let elective_courses =
            Self::collect_courses_from_requirements(&elective_requirements, &course_credits);

        // Combine all non-major courses
        let mut non_major_courses = Vec::new();
        non_major_courses.extend(supporting_courses);
        non_major_courses.extend(gen_ed_courses);
        non_major_courses.extend(elective_courses);

        // Sort and dedupe non-major courses
        non_major_courses.sort();
        non_major_courses.dedup();

        // Calculate non-major credits after deduplication
        let non_major_credits: f32 = non_major_courses
            .iter()
            .map(|c| {
                course_credits
                    .get(c)
                    .copied()
                    .unwrap_or_else(|| placeholder_credits(c))
            })
            .sum();

        Self {
            major_requirements,
            non_major_courses,
            non_major_credits,
            course_credits,
            config,
            include_courses: include_set,
            catalog: PhantomData,
        }
    }

    /// Apply include filter to resolved requirements
    ///
    /// For each requirement, if any of the `include_courses` satisfy it,
    /// lock the requirement to only that choice. This reduces combinatorial
    /// explosion and ensures included courses are always selected.
    ///
    /// A choice is only locked in when *all* its courses are included. One that takes some
    /// of them leaves the requirement unlocked, for the plan generator to decide; one that
    /// takes no course at all says nothing about the includes and is never locked in.
    fn apply_include_filter(
        resolved: Vec<ResolvedRequirement>,
        include_set: &HashSet<String>,
    ) -> Vec<ResolvedRequirement> {
        let included = |course: &str| Self::course_ref_matches_set(course, include_set);
        resolved
            .into_iter()
            .map(|mut req| {
                let matching = req.choices.retain_all(&included).retain_non_empty();
                Self::narrow_choices(&mut req, matching);
                req
            })
            .collect()
    }

    /// Replace a requirement's choices with a filtered set, unless the filter left none:
    /// a requirement that cannot honour the filter keeps all its choices.
    fn narrow_choices(req: &mut ResolvedRequirement, narrowed: ChoiceSpace) {
        if !narrowed.is_empty() {
            req.choice_count = narrowed.len();
            req.is_variable = req.choice_count > 1;
            req.choices = narrowed;
        }
    }

    /// Apply exclude filter to resolved requirements
    ///
    /// Removes any choices that contain excluded courses from variable requirements, and
    /// the excluded courses from the pool an `exclude_used` requirement is topped up from.
    /// This prevents courses with conflicting prerequisites from being selected.
    fn apply_exclude_filter(
        resolved: Vec<ResolvedRequirement>,
        exclude_set: &HashSet<String>,
    ) -> Vec<ResolvedRequirement> {
        if exclude_set.is_empty() {
            return resolved;
        }

        let allowed = |course: &str| !Self::course_ref_matches_set(course, exclude_set);
        resolved
            .into_iter()
            .map(|mut req| {
                let remaining = req.choices.retain_all(&allowed);
                if let (false, Some(pool)) = (remaining.is_empty(), &mut req.available_pool) {
                    pool.retain(|course| allowed(course));
                }
                Self::narrow_choices(&mut req, remaining);
                req
            })
            .collect()
    }

    /// Whether `course_ref` names a course in `course_set`: the course itself, or for a
    /// bundle `[A, B]` or an equivalence group `{A, B}`, any course in it.
    fn course_ref_matches_set(course_ref: &str, course_set: &HashSet<String>) -> bool {
        courses_named(course_ref)
            .iter()
            .any(|course| course_set.contains(course))
    }

    /// Collect courses from requirements (first choice, expanded)
    fn collect_courses_from_requirements(
        requirements: &[ResolvedRequirement],
        course_credits: &HashMap<String, f32>,
    ) -> Vec<String> {
        let mut courses = Vec::new();
        for req in requirements {
            if let Some(first_choice) = &req.choices.first() {
                let expanded = expand_course_list(first_choice);
                for course in expanded {
                    // Only add if not a placeholder or if credits are tracked
                    if course_credits.contains_key(&course) || is_placeholder_course(&course) {
                        courses.push(course);
                    }
                }
            }
        }
        courses
    }

    /// The courses the gen-ed requirements add to a plan: each one's first choice, less what
    /// courses taken for other requirements already cover (`carried`).
    fn process_gen_ed_requirements(
        gen_ed_requirements: &[ResolvedRequirement],
        carried: &GenEdTracker,
        course_credits: &HashMap<String, f32>,
        requirements: &HashMap<String, Requirement>,
    ) -> Vec<String> {
        gen_ed_requirements
            .iter()
            .filter_map(|resolved| {
                let choice = expand_course_list(&resolved.choices.first()?);
                let code = requirements.get(&resolved.id).and_then(|req| {
                    let code = extract_gen_ed_code(req.name.as_ref()?)?;
                    carried.has_any_credits(&code).then_some((req, code))
                });
                Some(match code {
                    Some((req, code)) => {
                        Self::still_needed(req, &code, choice, carried, course_credits)
                    }
                    None => choice,
                })
            })
            .flatten()
            .collect()
    }

    /// What a gen-ed requirement still takes of its first `choice` when other courses of the
    /// plan carry its attribute, `code`.
    fn still_needed(
        req: &Requirement,
        code: &str,
        choice: Vec<String>,
        carried: &GenEdTracker,
        course_credits: &HashMap<String, f32>,
    ) -> Vec<String> {
        // It names the courses themselves, not a kind of course another could stand in for.
        if req.req_type == RequirementType::All {
            return choice;
        }
        let covering: HashSet<String> = carried.courses_satisfying(code).into_iter().collect();
        if let Some(count) = req.count {
            let needed = (count as usize).saturating_sub(covering.len());
            let others = choice.into_iter().filter(|c| !covering.contains(c));
            return others.take(needed).collect();
        }
        // Neither a count nor credits to subtract from: one course that carries it will do.
        let Some(stated) = stated_credits(req) else {
            return Vec::new();
        };
        let needed = stated - carried.satisfied_credits(code);
        if needed <= 0.0 {
            return Vec::new();
        }
        if choice.iter().all(|c| !course_credits.contains_key(c)) {
            let names: Vec<&str> = choice.iter().map(String::as_str).collect();
            return resized_for(&names, needed);
        }
        let mut found = 0.0;
        choice
            .into_iter()
            .filter(|c| !covering.contains(c))
            .take_while(|c| {
                let short = found < needed;
                found += course_credits
                    .get(c)
                    .copied()
                    .unwrap_or_else(|| placeholder_credits(c));
                short
            })
            .collect()
    }

    /// Estimate the total number of possible plans (major requirements only)
    #[must_use]
    pub fn estimate_plan_count(&self) -> usize {
        if self.major_requirements.is_empty() {
            return 1; // Single plan with no major choices
        }
        // Saturating product: a capped elective pool can still push the nominal
        // plan space past usize::MAX, and overflow would panic in debug builds.
        self.major_requirements
            .iter()
            .map(|r| r.choice_count.max(1))
            .fold(1usize, usize::saturating_mul)
    }

    /// Get statistics about the plan space
    #[must_use]
    pub fn get_stats(&self) -> PlanGenerationStats {
        let variable_reqs: Vec<_> = self
            .major_requirements
            .iter()
            .filter(|r| r.is_variable)
            .collect();

        PlanGenerationStats {
            total_possible: self.estimate_plan_count(),
            pools_sampled: self.major_requirements.iter().any(|r| r.pool_sampled),
            plans_generated: 0,
            duplicates_skipped: 0,
            variable_requirements: variable_reqs.len(),
            requirement_choices: variable_reqs
                .iter()
                .map(|r| (r.id.clone(), r.choice_count))
                .collect(),
            major_credits: 0.0, // Will be computed during generation
            non_major_credits: self.non_major_credits,
            elective_placeholder_credits: 0.0, // Will be computed during generation
        }
    }

    /// Calculate placeholder elective credits needed to reach target
    #[allow(clippy::cast_precision_loss)] // Safe: credit values are small integers
    fn calculate_elective_placeholders(&self, plan_credits: f32) -> f32 {
        if let Some(target) = self.config.target_credits {
            let target_f32 = target as f32;
            if plan_credits < target_f32 {
                return target_f32 - plan_credits;
            }
        }
        0.0
    }

    /// Generate all plans up to the configured limit
    ///
    /// Returns an iterator over plan variants for memory efficiency.
    #[must_use]
    pub fn generate(&self) -> PlanIterator<'_> {
        PlanIterator::new(self)
    }

    /// Generate all plans and collect into a vector
    ///
    /// Warning: May use significant memory for large plan spaces.
    #[must_use]
    pub fn generate_all(&self) -> (Vec<PlanVariant>, PlanGenerationStats) {
        let mut stats = self.get_stats();
        let mut plans = Vec::new();
        let mut seen_fingerprints = std::collections::HashSet::new();

        for plan in self.generate() {
            if plans.len() >= self.config.max_plans {
                break;
            }

            if self.config.ignore_duplicates {
                let fp = plan.fingerprint();
                if seen_fingerprints.contains(&fp) {
                    stats.duplicates_skipped += 1;
                    continue;
                }
                seen_fingerprints.insert(fp);
            }

            // Track credits for first plan to populate stats
            if plans.is_empty() {
                let major_credits = plan.total_credits - self.non_major_credits;
                stats.major_credits = major_credits;
                stats.elective_placeholder_credits =
                    self.calculate_elective_placeholders(plan.total_credits);
            }

            plans.push(plan);
        }

        stats.plans_generated = plans.len();
        (plans, stats)
    }
}

/// Iterator over generated plans
///
/// Iterates through all combinations of major requirement choices,
/// combining each with fixed non-major courses and placeholder electives.
///
/// Supports different iteration orders via [`SamplingStrategy`]:
/// - Sequential: Standard counter-style iteration (0, 1, 2, ...)
/// - Shuffled: Every plan in random order, or a random sample (see `plan_order`)
/// - Stratified: (future) Ensures coverage across complexity strata
pub struct PlanIterator<'a> {
    /// Reference to the generator
    generator: &'a PlanGenerator<'a>,

    /// Current indices into each major requirement's choices (for sequential)
    indices: Vec<usize>,

    /// Whether we've finished iterating
    done: bool,

    /// Count of plans generated
    count: usize,

    /// The plans to visit, for the shuffled and stratified strategies
    order: Option<PlanOrder>,

    /// Current position in `order`
    position: usize,
}

impl<'a> PlanIterator<'a> {
    /// Create a new plan iterator
    fn new(generator: &'a PlanGenerator<'a>) -> Self {
        let indices = vec![0; generator.major_requirements.len()];
        // Not done when there are no major requirements: one plan (non-major courses
        // only) is still emitted. Done immediately when a requirement exists but has
        // zero choices, since no combination can satisfy it.
        let done = !generator.major_requirements.is_empty()
            && generator
                .major_requirements
                .iter()
                .any(|r| r.choices.is_empty());

        let order = match generator.config.sampling_strategy {
            SamplingStrategy::Shuffled | SamplingStrategy::Stratified if !done => {
                Some(PlanOrder::shuffled(
                    &generator.major_requirements,
                    generator.estimate_plan_count(),
                    generator.config.max_plans,
                    generator.config.random_seed,
                ))
            }
            _ => None,
        };

        Self {
            generator,
            indices,
            done,
            count: 0,
            order,
            position: 0,
        }
    }

    /// What the plan at the current position takes from each major requirement.
    fn current_selections(&self) -> Option<Vec<Selection>> {
        let requirements = &self.generator.major_requirements;
        if let Some(order) = &self.order {
            return order.selections(self.position, requirements);
        }
        requirements
            .iter()
            .zip(&self.indices)
            .map(|(req, &index)| req.choices.selection(index))
            .collect()
    }

    /// Build a plan variant from what it takes from each major requirement
    ///
    /// Combines major requirement choices with fixed non-major courses
    /// and adds placeholder electives to reach target credits.
    /// Respects `exclude_used` constraints by dynamically selecting courses
    /// from the available pool when some are already used.
    /// Expands bundles and equivalents to their component courses.
    /// Adds `include_courses` to ensure they're always in every plan.
    fn build_plan(&self, selections: &[Selection]) -> PlanVariant {
        let mut requirement_choices: HashMap<String, Vec<String>> = HashMap::new();
        // An included course is not used until a requirement takes it. Counting it as used
        // from the start made an `exclude_used` requirement it satisfies pass over it and
        // take another course as well.
        let mut used_courses: HashSet<String> = HashSet::new();
        let is_included = |course: &String| self.generator.include_courses.contains(course);

        // Add include_courses as a special requirement if not empty
        if !self.generator.include_courses.is_empty() {
            let include_list: Vec<String> =
                self.generator.include_courses.iter().cloned().collect();
            requirement_choices.insert("_include".to_string(), include_list);
        }

        // Add major requirement choices; track used courses for exclude_used filtering
        for (req, selection) in self.generator.major_requirements.iter().zip(selections) {
            let base_choice = req.choices.build(selection);
            let raw_chosen = if req.exclude_used {
                // For exclude_used requirements, dynamically select from the pool
                self.select_courses_excluding_used(req, base_choice, &used_courses)
            } else {
                base_choice
            };

            // Expand bundles and equivalents to individual courses
            let chosen_courses = expand_course_list(&raw_chosen);

            used_courses.extend(chosen_courses.iter().cloned());

            // Filter out include_courses that are already added
            let filtered_courses: Vec<String> = chosen_courses
                .into_iter()
                .filter(|c| !is_included(c))
                .collect();
            requirement_choices.insert(req.id.clone(), filtered_courses);
        }

        // Add non-major courses as a fixed "non_major" requirement
        // Filter out any courses already included or used in major requirements
        // Also expand any bundles/equivalents in non-major courses
        if !self.generator.non_major_courses.is_empty() {
            let expanded_non_major = expand_course_list(&self.generator.non_major_courses);
            let non_major: Vec<String> = expanded_non_major
                .iter()
                .filter(|c| !used_courses.contains(*c) && !is_included(c))
                .cloned()
                .collect();

            for course in &non_major {
                used_courses.insert(course.clone());
            }

            requirement_choices.insert("_non_major".to_string(), non_major);
        }

        // Create base plan
        let mut plan = PlanVariant::new(requirement_choices, &self.generator.course_credits);

        // Add placeholder electives if needed to reach target credits
        let elective_credits = self
            .generator
            .calculate_elective_placeholders(plan.total_credits);
        if elective_credits > 0.0 {
            plan = Self::add_elective_placeholders(plan, elective_credits);
        }

        plan
    }

    /// Add placeholder elective courses to reach target credits
    ///
    /// Creates generic 3-credit elective placeholders plus a smaller one
    /// if there's a remainder.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn add_elective_placeholders(mut plan: PlanVariant, credits_needed: f32) -> PlanVariant {
        let elective_courses =
            crate::core::degree::placeholder::elective_placeholders(credits_needed);

        // Add electives to plan
        if !elective_courses.is_empty() {
            let mut new_courses = plan.courses.clone();
            new_courses.extend(elective_courses.clone());
            new_courses.sort();

            // What the placeholders actually carry, not `credits_needed`: the two differed
            // whenever a remainder was rounded, which made this total look exact while the
            // plan recounted from its course names came out a credit higher.
            let total_credits = plan.total_credits
                + elective_courses
                    .iter()
                    .map(|c| crate::core::degree::placeholder::placeholder_credits(c))
                    .sum::<f32>();

            let mut new_choices = plan.requirement_choices.clone();
            new_choices.insert(
                super::plan_variant::ELECTIVE_PLACEHOLDERS_KEY.to_string(),
                elective_courses,
            );

            plan = PlanVariant::from_parts(new_courses, new_choices, total_credits);
        }

        plan
    }

    /// Select courses for an `exclude_used` requirement
    ///
    /// Uses the pre-generated choice as a starting point, but dynamically
    /// adds additional courses from the pool if some were already used.
    fn select_courses_excluding_used(
        &self,
        req: &ResolvedRequirement,
        base_choice: Choice,
        used_courses: &HashSet<String>,
    ) -> Vec<String> {
        if let (Some(credits), Some(pool)) = (req.credits_needed, &req.available_pool) {
            // The unused part of the choice first, then the rest of the pool in order.
            let chosen: HashSet<&String> = base_choice.iter().collect();
            let rest = pool.iter().filter(|c| !chosen.contains(c));
            let candidates: Vec<String> = base_choice
                .iter()
                .chain(rest)
                .filter(|c| !used_courses.contains(*c))
                .cloned()
                .collect();
            let known = |key: &str| self.generator.course_credits.get(key).copied();
            return CreditPool::new(&candidates, credits, |c| reference_credits(c, known))
                .first_choice();
        }

        let needed = req.courses_needed.unwrap_or(base_choice.len());

        // Filter out already used courses
        let mut available: Vec<String> = base_choice
            .into_iter()
            .filter(|c| !used_courses.contains(c))
            .collect();

        // If we have enough courses, return them
        if available.len() >= needed {
            available.truncate(needed);
            return available;
        }

        // Need more courses - get them from the pool
        if let Some(pool) = &req.available_pool {
            // Find courses in pool that aren't used and aren't already selected
            let available_set: HashSet<&str> = available.iter().map(String::as_str).collect();
            let additional: Vec<String> = pool
                .iter()
                .filter(|c| !used_courses.contains(*c) && !available_set.contains(c.as_str()))
                .take(needed - available.len())
                .cloned()
                .collect();

            available.extend(additional);
        }

        available
    }

    /// Advance to the next combination of choices (sequential mode)
    fn advance_sequential(&mut self) {
        if self.generator.major_requirements.is_empty() {
            // Only one plan possible with no major choices
            self.done = true;
            return;
        }

        // Increment indices like a multi-digit counter
        for i in (0..self.indices.len()).rev() {
            self.indices[i] += 1;
            if self.indices[i] < self.generator.major_requirements[i].choices.len() {
                return;
            }
            self.indices[i] = 0;
        }

        // All indices wrapped around - we're done
        self.done = true;
    }
}

impl Iterator for PlanIterator<'_> {
    type Item = PlanVariant;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }

        // Check max plans limit
        if self.count >= self.generator.config.max_plans {
            self.done = true;
            return None;
        }

        let Some(selections) = self.current_selections() else {
            self.done = true;
            return None;
        };
        let plan = self.build_plan(&selections);
        self.count += 1;

        // Advance based on strategy
        if let Some(order) = &self.order {
            self.position += 1;
            self.done = self.position >= order.len();
        } else {
            self.advance_sequential();
        }

        Some(plan)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.done {
            return (0, Some(0));
        }

        let total = self.order.as_ref().map_or_else(
            || {
                self.generator
                    .estimate_plan_count()
                    .saturating_sub(self.count)
            },
            |order| order.len().saturating_sub(self.position),
        );
        let capped = total.min(self.generator.config.max_plans - self.count);
        (capped, Some(capped))
    }
}

/// Calculate credits for a placeholder course based on its key pattern
///
/// Placeholder courses (generated for wildcard requirements) follow naming conventions:
/// - Courses ending in 'S' are "small" courses with 2 credits (remainder courses)
/// - All other placeholder courses default to 3 credits
///
/// This function recognizes placeholder patterns like:
/// - `FE01`, `FE02S` (free electives)
/// - `AC01`, `AW01` (gen ed placeholders)
/// - `ELEC001`, `ELEC002S` (target credit placeholders)
fn placeholder_credits(course_key: &str) -> f32 {
    crate::core::degree::placeholder::placeholder_credits(course_key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::degree::{FromClause, RequirementType};

    fn sample_courses() -> HashMap<String, Course> {
        let mut courses = HashMap::new();
        for (key, credits) in [
            ("CS1000", 4.0),
            ("CS2000", 4.0),
            ("CS3000", 4.0),
            ("CS3500", 4.0),
            ("CS4000", 4.0),
            ("MATH1000", 3.0),
            ("MATH2000", 3.0),
        ] {
            let course = Course {
                credit_hours: credits,
                ..Default::default()
            };
            courses.insert(key.to_string(), course);
        }
        courses
    }

    fn sample_requirements() -> HashMap<String, Requirement> {
        let mut reqs = HashMap::new();

        // Fixed requirement
        reqs.insert(
            "core".to_string(),
            Requirement {
                fills_to_total: None,
                name: Some("Core".to_string()),
                req_type: RequirementType::All,
                tags: None,
                category: Some("major".to_string()),
                courses: Some(vec!["CS1000".to_string(), "CS2000".to_string()]),
                from: None,
                count: None,
                credits: None,
                credit_range: None,
                constraints: None,
                options: None,
                external_requirement: None,
                external_credits: None,
                external_note: None,
            },
        );

        // Variable requirement: pick 1 from 3
        reqs.insert(
            "elective".to_string(),
            Requirement {
                fills_to_total: None,
                name: Some("Elective".to_string()),
                req_type: RequirementType::Select,
                tags: None,
                category: Some("major".to_string()),
                courses: None,
                from: Some(FromClause {
                    courses: Some(vec![
                        "CS3000".to_string(),
                        "CS3500".to_string(),
                        "CS4000".to_string(),
                    ]),
                    pattern: None,
                    include: None,
                    exclude: None,
                    groups: None,
                    groups_required: None,
                    per_group: None,
                }),
                count: Some(1),
                credits: None,
                credit_range: None,
                constraints: None,
                options: None,
                external_requirement: None,
                external_credits: None,
                external_note: None,
            },
        );

        reqs
    }

    #[test]
    fn test_plan_generator_estimate() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig::default();

        let generator = PlanGenerator::new(&reqs, &courses, config);

        // 1 fixed * 3 choices = 3 plans
        assert_eq!(generator.estimate_plan_count(), 3);
    }

    #[test]
    fn test_elective_category_is_enumerated() {
        // Bug B: a `category: "elective"` select must now contribute to the plan
        // space. Previously only "major" was enumerated, collapsing converted
        // programs to a single plan.
        let courses = sample_courses();

        // Baseline (core fixed + a major 1-of-3 select) = 3 plans.
        let base = PlanGenerator::new(
            &sample_requirements(),
            &courses,
            PlanGeneratorConfig::default(),
        );
        assert_eq!(base.estimate_plan_count(), 3);

        // Add an elective-category select (choose 1 of 3): 3 -> 9.
        let mut reqs = sample_requirements();
        reqs.insert(
            "free_choice".to_string(),
            Requirement {
                fills_to_total: None,
                name: Some("Free Choice".to_string()),
                req_type: RequirementType::Select,
                tags: None,
                category: Some("elective".to_string()),
                courses: None,
                from: Some(FromClause {
                    courses: Some(vec![
                        "CS1000".to_string(),
                        "CS2000".to_string(),
                        "CS3000".to_string(),
                    ]),
                    pattern: None,
                    include: None,
                    exclude: None,
                    groups: None,
                    groups_required: None,
                    per_group: None,
                }),
                count: Some(1),
                credits: None,
                credit_range: None,
                constraints: None,
                options: None,
                external_requirement: None,
                external_credits: None,
                external_note: None,
            },
        );
        let generator = PlanGenerator::new(&reqs, &courses, PlanGeneratorConfig::default());
        assert_eq!(
            generator.estimate_plan_count(),
            9,
            "an elective-category select(1 of 3) must multiply the plan space 3 -> 9"
        );
    }

    #[test]
    fn test_plan_generator_generates_all() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig::default();

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, stats) = generator.generate_all();

        assert_eq!(plans.len(), 3);
        assert_eq!(stats.plans_generated, 3);
        assert_eq!(stats.total_possible, 3);
        assert!(!stats.was_truncated());
    }

    #[test]
    fn test_plan_generator_max_plans_limit() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            max_plans: 2,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, stats) = generator.generate_all();

        assert_eq!(plans.len(), 2);
        assert_eq!(stats.plans_generated, 2);
        assert!(stats.was_truncated());
    }

    #[test]
    fn test_plan_generator_iterator() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig::default();

        let generator = PlanGenerator::new(&reqs, &courses, config);

        let mut count = 0;
        for plan in generator.generate() {
            // Each plan should have core courses plus one elective
            assert!(plan.contains_course("CS1000"));
            assert!(plan.contains_course("CS2000"));
            count += 1;
        }

        assert_eq!(count, 3);
    }

    #[test]
    fn test_plan_generator_stats() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig::default();

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let stats = generator.get_stats();

        assert_eq!(stats.variable_requirements, 1);
        assert_eq!(stats.total_possible, 3);
    }

    #[test]
    fn test_plan_unique_courses() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            ignore_duplicates: false, // Need all plans for this test
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // Each plan should have different elective choice
        let electives: Vec<bool> = plans.iter().map(|p| p.contains_course("CS3000")).collect();

        // Exactly one plan should have CS3000
        assert_eq!(electives.iter().filter(|&&x| x).count(), 1);
    }

    #[test]
    fn test_non_major_requirements_simplified() {
        let courses = sample_courses();
        let mut reqs = sample_requirements();

        // Add a non-major (gen_ed) requirement with multiple choices
        reqs.insert(
            "gen_ed".to_string(),
            Requirement {
                fills_to_total: None,
                name: Some("Gen Ed Math".to_string()),
                req_type: RequirementType::Select,
                tags: None,
                category: Some("gen_ed".to_string()),
                courses: None,
                from: Some(FromClause {
                    courses: Some(vec!["MATH1000".to_string(), "MATH2000".to_string()]),
                    pattern: None,
                    include: None,
                    exclude: None,
                    groups: None,
                    groups_required: None,
                    per_group: None,
                }),
                count: Some(1),
                credits: None,
                credit_range: None,
                constraints: None,
                options: None,
                external_requirement: None,
                external_credits: None,
                external_note: None,
            },
        );

        let config = PlanGeneratorConfig {
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, stats) = generator.generate_all();

        // Should still only have 3 plans (gen_ed doesn't contribute to combinations)
        assert_eq!(plans.len(), 3);
        assert_eq!(stats.total_possible, 3);

        // All plans should have the first gen_ed option (MATH1000)
        for plan in &plans {
            assert!(plan.contains_course("MATH1000"));
        }

        // Non-major credits should be tracked
        assert!((stats.non_major_credits - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_elective_placeholders() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            target_credits: Some(30), // Higher than actual course credits
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // All plans should reach target credits
        for plan in &plans {
            assert!(
                plan.total_credits >= 30.0,
                "Plan has {} credits, expected >= 30",
                plan.total_credits
            );
            // Should have elective placeholders
            assert!(plan.contains_course("ELEC001"));
        }
    }

    #[test]
    fn test_sampling_strategy_parse() {
        assert_eq!(
            "sequential".parse::<SamplingStrategy>().unwrap(),
            SamplingStrategy::Sequential
        );
        assert_eq!(
            "shuffled".parse::<SamplingStrategy>().unwrap(),
            SamplingStrategy::Shuffled
        );
        assert_eq!(
            "stratified".parse::<SamplingStrategy>().unwrap(),
            SamplingStrategy::Stratified
        );
        assert_eq!(
            "random".parse::<SamplingStrategy>().unwrap(),
            SamplingStrategy::Shuffled
        );
        assert!("invalid".parse::<SamplingStrategy>().is_err());
    }

    #[test]
    fn test_sampling_strategy_display() {
        assert_eq!(SamplingStrategy::Sequential.to_string(), "sequential");
        assert_eq!(SamplingStrategy::Shuffled.to_string(), "shuffled");
        assert_eq!(SamplingStrategy::Stratified.to_string(), "stratified");
    }

    #[test]
    fn test_shuffled_sampling_generates_all_plans() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Shuffled,
            random_seed: Some(42), // Fixed seed for reproducibility
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // Should still generate all 3 plans
        assert_eq!(plans.len(), 3);

        // All core courses should be present in all plans
        for plan in &plans {
            assert!(plan.contains_course("CS1000"));
            assert!(plan.contains_course("CS2000"));
        }
    }

    #[test]
    fn test_shuffled_sampling_different_order_than_sequential() {
        let courses = sample_courses();
        let reqs = sample_requirements();

        // Sequential config
        let seq_config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Sequential,
            ignore_duplicates: false,
            ..Default::default()
        };

        // Shuffled config with fixed seed
        let shuf_config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Shuffled,
            random_seed: Some(42),
            ignore_duplicates: false,
            ..Default::default()
        };

        let seq_gen = PlanGenerator::new(&reqs, &courses, seq_config);
        let shuf_gen = PlanGenerator::new(&reqs, &courses, shuf_config);

        let seq_plans: Vec<_> = seq_gen.generate().collect();
        let shuf_plans: Vec<_> = shuf_gen.generate().collect();

        // Both should have same number of plans
        assert_eq!(seq_plans.len(), shuf_plans.len());

        // The fingerprints should be the same set (same plans, different order)
        let seq_fps: std::collections::HashSet<_> =
            seq_plans.iter().map(PlanVariant::fingerprint).collect();
        let shuf_fps: std::collections::HashSet<_> =
            shuf_plans.iter().map(PlanVariant::fingerprint).collect();
        assert_eq!(seq_fps, shuf_fps);
    }

    #[test]
    fn test_sequential_strategy_uses_counter_style_iteration() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Sequential,
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);

        // First plan should have first elective choice
        let first_plan = generator.generate().next().unwrap();

        // The iterator uses counter-style: first requirement at index 0 stays 0
        // until second requirement cycles through all its options
        // (depends on requirement order which is non-deterministic in HashMap)
        // Just verify we get a valid plan
        assert!(first_plan.contains_course("CS1000"));
        assert!(first_plan.contains_course("CS2000"));
    }

    #[test]
    fn test_include_courses_always_present() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            include_courses: vec!["CS3500".to_string()],
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // All plans should have the included course
        for plan in &plans {
            assert!(
                plan.contains_course("CS3500"),
                "Plan missing included course CS3500"
            );
        }
    }

    #[test]
    fn test_include_courses_locks_requirement_choices() {
        let courses = sample_courses();
        let reqs = sample_requirements();

        // Without include, we'd have 3 elective choices (CS3000, CS3500, CS4000)
        let config_without = PlanGeneratorConfig {
            ignore_duplicates: false,
            ..Default::default()
        };
        let generator_without = PlanGenerator::new(&reqs, &courses, config_without);
        let (plans_without, _) = generator_without.generate_all();
        assert_eq!(plans_without.len(), 3);

        // With include CS3500, only choices containing CS3500 should remain (just 1)
        let config_with = PlanGeneratorConfig {
            include_courses: vec!["CS3500".to_string()],
            ignore_duplicates: false,
            ..Default::default()
        };
        let generator_with = PlanGenerator::new(&reqs, &courses, config_with);
        let (plans_with, _) = generator_with.generate_all();

        // Should only have 1 plan now (the one with CS3500)
        assert_eq!(plans_with.len(), 1);
        assert!(plans_with[0].contains_course("CS3500"));
    }

    #[test]
    fn test_include_courses_reduces_plan_count() {
        let courses = sample_courses();
        let reqs = sample_requirements();

        // Without include
        let config_without = PlanGeneratorConfig {
            ignore_duplicates: false,
            ..Default::default()
        };
        let generator_without = PlanGenerator::new(&reqs, &courses, config_without);
        let count_without = generator_without.estimate_plan_count();

        // With include that matches one of the elective options
        let config_with = PlanGeneratorConfig {
            include_courses: vec!["CS3000".to_string()],
            ignore_duplicates: false,
            ..Default::default()
        };
        let generator_with = PlanGenerator::new(&reqs, &courses, config_with);
        let count_with = generator_with.estimate_plan_count();

        // Should have fewer plans with include
        assert!(
            count_with <= count_without,
            "Expected include_courses to reduce plan count: {count_with} > {count_without}"
        );
    }

    #[test]
    fn test_include_courses_multiple() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        let config = PlanGeneratorConfig {
            include_courses: vec!["CS3500".to_string(), "MATH1000".to_string()],
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // All plans should have both included courses
        for plan in &plans {
            assert!(
                plan.contains_course("CS3500"),
                "Plan missing included course CS3500"
            );
            assert!(
                plan.contains_course("MATH1000"),
                "Plan missing included course MATH1000"
            );
        }
    }

    #[test]
    fn test_include_never_locks_a_single_course_requirement_to_taking_nothing() {
        let include: HashSet<String> = std::iter::once("X1".to_string()).collect();
        let choices: Vec<Choice> = vec![vec![], vec!["X0".to_string()], vec!["X1".to_string()]];
        let req = ResolvedRequirement::variable("r".into(), "r".into(), None, choices);
        let locked = PlanGenerator::apply_include_filter(vec![req], &include);
        assert_eq!(locked[0].choices.iter().collect::<Vec<_>>(), [["X1"]]);
        assert_eq!((locked[0].choice_count, locked[0].is_variable), (1, false));
    }

    /// CSU's "Technology Focus or Minor": the minor lists no courses, so every include
    /// "satisfied" it, and any `--include` dropped the technology focus from every plan.
    #[test]
    fn test_an_include_does_not_lock_a_one_of_to_an_option_without_courses() {
        let include: HashSet<String> = std::iter::once("X".to_string()).collect();
        let lock = |option: &[&str]| {
            let courses = option.iter().map(ToString::to_string).collect();
            let choices: Vec<Choice> = vec![vec![], courses];
            let req = ResolvedRequirement::variable("r".into(), "r".into(), None, choices);
            PlanGenerator::apply_include_filter(vec![req], &include)[0].choice_count
        };
        assert_eq!(
            lock(&["A", "B"]),
            2,
            "an unrelated include leaves both options"
        );
        assert_eq!(
            lock(&["X", "B"]),
            2,
            "as does one that is only part of an option"
        );
        assert_eq!(lock(&["X"]), 1, "one that completes an option locks it");
    }

    /// The sample requirements plus a second elective over the same three courses.
    fn two_elective_requirements() -> HashMap<String, Requirement> {
        let mut reqs = sample_requirements();
        let second = reqs["elective"].clone();
        reqs.insert("second".to_string(), second);
        reqs
    }

    #[test]
    fn test_exclude_used_replaces_a_course_another_requirement_took() {
        let courses = sample_courses();
        let mut reqs = two_elective_requirements();
        let second = reqs.get_mut("second").unwrap();
        second.count = Some(2);
        second.constraints = Some(serde_json::from_str(r#"{"exclude_used": true}"#).unwrap());
        let generator = PlanGenerator::new(&reqs, &courses, PlanGeneratorConfig::default());
        let plans: Vec<_> = generator.generate().collect();
        assert_eq!(plans.len(), 9);
        for plan in &plans {
            let taken = &plan.requirement_choices["elective"][0];
            let second = &plan.requirement_choices["second"];
            assert_eq!(second.len(), 2, "topped up from the pool");
            assert!(!second.contains(taken), "{taken} taken twice: {second:?}");
        }
    }

    /// A generator for `requirements` over `courses`, both as JSON, and the courses of its
    /// first plan, sorted. No credit total, so no filler.
    fn first_plan(requirements: serde_json::Value, courses: serde_json::Value) -> Vec<String> {
        let requirements = serde_json::from_value(requirements).expect("requirements");
        let courses = serde_json::from_value(courses).expect("courses");
        let config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Sequential,
            ..Default::default()
        };
        let mut plan = PlanGenerator::new(&requirements, &courses, config)
            .generate()
            .next()
            .expect("a plan");
        plan.courses.sort();
        plan.courses
    }

    fn course(prefix: &str, number: &str, credits: f32, gen_ed: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "name": "N", "prefix": prefix, "number": number, "credits": credits,
            "gen_ed_attributes": gen_ed,
        })
    }

    /// A gen-ed requirement that states neither credits nor a count has nothing to subtract
    /// from, which used to read as "nothing needed": its courses were in no plan at all.
    #[test]
    fn test_gen_ed_courses_are_taken_whatever_the_requirement_states() {
        let courses = serde_json::json!({
            "HIST101": course("HIST", "101", 3.0, &[]),
            "ENG101": course("ENG", "101", 3.0, &[]),
            "ENG102": course("ENG", "102", 3.0, &[]),
            "ART101": course("ART", "101", 3.0, &[]),
            "PHIL101": course("PHIL", "101", 3.0, &[]),
            "PHIL102": course("PHIL", "102", 3.0, &[]),
            "SCI101": course("SCI", "101", 4.0, &[]),
            "SCI102": course("SCI", "102", 4.0, &[]),
            "SCI103": course("SCI", "103", 4.0, &[]),
            "SCI104": course("SCI", "104", 4.0, &[]),
        });
        let plan = first_plan(
            serde_json::json!({
                "history": {"type": "all", "category": "gen_ed", "courses": ["HIST101"]},
                "writing": {"type": "all", "category": "gen_ed", "name": "Writing (FW)",
                            "courses": ["ENG101", "ENG102"]},
                "arts": {"type": "one_of", "category": "gen_ed", "options": [
                    {"id": "a", "name": "A", "requirements": [
                        {"type": "all", "courses": ["ART101"]}]}]},
                "thought": {"type": "select", "category": "gen_ed",
                            "credit_range": {"min": 3, "max": 6},
                            "from": {"courses": ["PHIL101", "PHIL102"]}},
                // Counted as courses, not as three credits each, which stopped at three.
                "science": {"type": "select", "category": "gen_ed", "count": 4, "from":
                            {"courses": ["SCI101", "SCI102", "SCI103", "SCI104"]}},
            }),
            courses,
        );
        assert_eq!(
            plan,
            [
                "ART101", "ENG101", "ENG102", "HIST101", "PHIL101", "SCI101", "SCI102", "SCI103",
                "SCI104"
            ]
        );
    }

    /// Courses taken elsewhere count toward a gen-ed requirement for what they carry, and
    /// no more: one 3-credit course used to cancel a requirement of any size.
    #[test]
    fn test_a_gen_ed_requirement_partly_covered_takes_the_rest() {
        let courses = serde_json::json!({
            "CS101": course("CS", "101", 3.0, &["DP"]),
            "BIO1": course("BIO", "1", 4.0, &["DP"]),
            "BIO2": course("BIO", "2", 4.0, &["DP"]),
            "HIST101": course("HIST", "101", 3.0, &["DP"]),
        });
        let with = |science: serde_json::Value| {
            first_plan(
                serde_json::json!({
                    "core": {"type": "all", "category": "major", "courses": ["CS101"]},
                    "science": science,
                }),
                courses.clone(),
            )
        };
        let named = |mut req: serde_json::Value| {
            req["name"] = "Natural Science (DP)".into();
            req["category"] = "gen_ed".into();
            req
        };
        let pool = serde_json::json!({"courses": ["BIO1", "BIO2"]});
        let anything = serde_json::json!({"include": ["*:*"]});

        let select = |credits: u32, from: &serde_json::Value| {
            named(serde_json::json!({"type": "select", "credits": credits, "from": from}))
        };
        assert_eq!(
            with(select(8, &pool)),
            ["BIO1", "BIO2", "CS101"],
            "5 of 8 left"
        );
        assert_eq!(with(select(7, &pool)), ["BIO1", "CS101"], "4 of 7 left");
        assert_eq!(with(select(3, &pool)), ["CS101"], "covered");
        assert_eq!(
            with(select(8, &anything)),
            ["CS101", "SX01", "SX02S"],
            "5 left"
        );

        let count = |n: u32| named(serde_json::json!({"type": "select", "count": n, "from": pool}));
        assert_eq!(with(count(2)), ["BIO1", "CS101"], "one course of two");
        assert_eq!(with(count(1)), ["CS101"]);

        let all = named(serde_json::json!({"type": "all", "courses": ["HIST101"]}));
        assert_eq!(
            with(all),
            ["CS101", "HIST101"],
            "it asks for HIST101 itself"
        );
        let one_of = named(serde_json::json!({"type": "one_of", "options": [
            {"id": "a", "name": "A", "requirements": [{"type": "all", "courses": ["BIO1"]}]}]}));
        assert_eq!(
            with(one_of),
            ["CS101"],
            "any course that carries it will do"
        );
    }

    /// Two requirements whose ids shorten to one prefix each keep their credits.
    #[test]
    fn test_placeholders_of_two_requirements_do_not_share_names() {
        let block = |credits: u32| {
            serde_json::json!({"type": "select", "category": "elective", "credits": credits,
                               "from": {"include": ["*:*"]}})
        };
        let options = |sizes: [u32; 2]| {
            let options: Vec<_> = sizes
                .iter()
                .map(|&n| serde_json::json!({"id": "o", "name": "O", "requirements": [block(n)]}))
                .collect();
            serde_json::json!({"type": "one_of", "category": "major", "options": options})
        };
        let plan = first_plan(
            serde_json::json!({
                "free_electives": block(6),
                "foreign_experience": block(8),
                "minor_a": options([3, 6]),
                "minor_b": options([3, 6]),
            }),
            serde_json::json!({}),
        );
        assert_eq!(
            plan,
            ["FE01", "FE02", "FE03S", "FE04", "FE05", "NX01", "NX03"],
            "foreign_experience comes first; minor_b numbers past both options of minor_a"
        );
    }

    /// Where a used course leaves an `exclude_used` requirement short, it is topped up to
    /// its credits, not to a number of courses.
    #[test]
    fn test_an_exclude_used_requirement_is_topped_up_by_credits() {
        let courses = serde_json::json!({
            "CS1": course("CS", "1", 4.0, &[]),
            "CS2": course("CS", "2", 1.0, &[]),
            "CS3": course("CS", "3", 1.0, &[]),
            "CS4": course("CS", "4", 4.0, &[]),
            "CS5": course("CS", "5", 4.0, &[]),
        });
        let plan = first_plan(
            serde_json::json!({
                "a_pick": {"type": "select", "category": "major", "count": 1,
                           "from": {"courses": ["CS1", "CS4"]}},
                "electives": {"type": "select", "category": "major", "credits": 8,
                              "constraints": {"exclude_used": true},
                              "from": {"courses": ["CS1", "CS2", "CS3", "CS4", "CS5"]}},
            }),
            courses,
        );
        assert_eq!(plan, ["CS1", "CS4", "CS5"], "8 credits besides CS1");
    }

    /// A sampled pool leaves combinations out of `total_possible`, so visiting that many
    /// plans is not visiting them all. `fits_within` has always said so.
    #[test]
    fn test_a_run_over_a_sampled_pool_is_truncated() {
        for pools_sampled in [false, true] {
            let stats = PlanGenerationStats {
                total_possible: 3,
                plans_generated: 3,
                pools_sampled,
                ..Default::default()
            };
            assert_eq!(stats.was_truncated(), pools_sampled);
            assert_eq!(stats.was_truncated(), !stats.fits_within(3));
        }
    }

    /// An `exclude_used` select of one course from CS3000 and CS4000.
    fn pick_one_unused() -> Requirement {
        serde_json::from_value(serde_json::json!({
            "type": "select", "category": "major", "count": 1,
            "from": {"courses": ["CS3000", "CS4000"]},
            "constraints": {"exclude_used": true},
        }))
        .expect("a requirement")
    }

    fn courses_of(reqs: &HashMap<String, Requirement>, config: PlanGeneratorConfig) -> Vec<String> {
        let courses = sample_courses();
        let plan = PlanGenerator::new(reqs, &courses, config)
            .generate()
            .next()
            .expect("a plan");
        let mut taken = plan.courses;
        taken.sort();
        taken
    }

    /// The included course is the one the requirement takes; it is not taken as well as
    /// another. A second requirement over the same pool then has to take the other.
    #[test]
    fn test_an_included_course_satisfies_an_exclude_used_requirement_once() {
        let config = || PlanGeneratorConfig {
            include_courses: vec!["CS4000".to_string()],
            ..Default::default()
        };
        let one = HashMap::from([("a".to_string(), pick_one_unused())]);
        assert_eq!(courses_of(&one, config()), ["CS4000"]);

        let two = HashMap::from(["a", "b"].map(|id| (id.to_string(), pick_one_unused())));
        assert_eq!(courses_of(&two, config()), ["CS3000", "CS4000"]);
    }

    /// The requirement comes up one short when its other course is excluded, rather than
    /// being topped up with it.
    #[test]
    fn test_an_excluded_course_does_not_return_through_the_top_up() {
        let mut required = pick_one_unused();
        required.constraints = None;
        required.from.as_mut().unwrap().courses = Some(vec!["CS3000".to_string()]);
        let reqs = HashMap::from([
            ("a".to_string(), required),
            ("b".to_string(), pick_one_unused()),
        ]);
        assert_eq!(
            courses_of(&reqs, PlanGeneratorConfig::default()),
            ["CS3000", "CS4000"]
        );
        let config = PlanGeneratorConfig {
            exclude_courses: vec!["CS4000".to_string()],
            ..Default::default()
        };
        assert_eq!(courses_of(&reqs, config), ["CS3000"]);
    }

    #[test]
    fn test_sequential_strategy_varies_the_last_requirement_fastest() {
        let courses = sample_courses();
        let reqs = two_elective_requirements();
        let config = PlanGeneratorConfig {
            sampling_strategy: SamplingStrategy::Sequential,
            max_plans: 4,
            ..Default::default()
        };
        let taken: Vec<[String; 2]> = PlanGenerator::new(&reqs, &courses, config)
            .generate()
            .map(|p| ["elective", "second"].map(|id| p.requirement_choices[id][0].clone()))
            .collect();
        assert_eq!(
            taken,
            [
                ["CS3000", "CS3000"],
                ["CS3000", "CS3500"],
                ["CS3000", "CS4000"],
                ["CS3500", "CS3000"]
            ]
        );
    }

    #[test]
    fn test_course_ref_matches_set_bundle_syntax() {
        let include_set: HashSet<String> = std::iter::once("CS1000".to_string()).collect();

        // Bundle containing included course should match
        assert!(PlanGenerator::course_ref_matches_set(
            "[CS1000, CS1001]",
            &include_set
        ));

        // Bundle not containing included course should not match
        assert!(!PlanGenerator::course_ref_matches_set(
            "[CS2000, CS2001]",
            &include_set
        ));

        // A course outside any group matches itself, and only itself
        assert!(PlanGenerator::course_ref_matches_set(
            "CS1000",
            &include_set
        ));
        assert!(!PlanGenerator::course_ref_matches_set("CS10", &include_set));
    }

    #[test]
    fn test_course_ref_matches_set_equivalent_syntax() {
        let include_set: HashSet<String> = std::iter::once("MATH160".to_string()).collect();

        // Equivalent containing included course should match
        assert!(PlanGenerator::course_ref_matches_set(
            "{MATH156, MATH160}",
            &include_set
        ));

        // Equivalent not containing included course should not match
        assert!(!PlanGenerator::course_ref_matches_set(
            "{MATH156, MATH157}",
            &include_set
        ));
    }

    #[test]
    fn test_include_nonexistent_course_still_added() {
        let courses = sample_courses();
        let reqs = sample_requirements();
        // Include a course that doesn't match any requirement option
        let config = PlanGeneratorConfig {
            include_courses: vec!["FAKE999".to_string()],
            ignore_duplicates: false,
            ..Default::default()
        };

        let generator = PlanGenerator::new(&reqs, &courses, config);
        let (plans, _) = generator.generate_all();

        // All plans should still have the included course
        for plan in &plans {
            assert!(
                plan.contains_course("FAKE999"),
                "Plan missing included course FAKE999"
            );
        }
    }
}
