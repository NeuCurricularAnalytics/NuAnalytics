//! Requirement resolver for expanding degree requirements into course choices
//!
//! Converts degree requirements into concrete sets of course options that can
//! be combined to generate all possible degree plans.

use super::choice_space::{ChoiceOption, ChoiceSpace};
use super::course_pattern::{self, extract_subject, ExactNumber};
use super::course_reference::{expand_course_list, reference_credits};
use super::credit_choices::CreditPool;
use super::placeholder::PlaceholderSize;
use super::pool_groups::{Budget, GroupRule};
use crate::core::models::course::Course;
use crate::core::models::degree::{FromClause, Requirement, RequirementType};
use fastrand::Rng;
use std::collections::{HashMap, HashSet};

/// Upper bound on the number of `select` combinations materialized for a single
/// requirement. A pool whose full `C(n, k)` exceeds this (e.g. "choose 15 of 42"
/// ≈ 10¹¹) is down-sampled to this many distinct combinations instead of being
/// fully enumerated. Plan-level sampling (capped by `max_plans`) then explores
/// across requirements, so losing exhaustiveness on one oversized pool is
/// acceptable — and it prevents the multi-gigabyte allocation that previously
/// OOM-killed full-catalog runs.
const MAX_MATERIALIZED_COMBINATIONS: usize = 2_000;

/// The most courses that the listed combinations of all requirements name together. 50 pools of
/// "300 of 600" name 30 million, which took 1.7 GB for a file of 38 KB. A real degree stays far
/// below: with 32 pools of "13 of many" it names 832,000.
const MAX_LISTED_COURSES: usize = 3_000_000;

/// Represents the possible choices for a single requirement
#[derive(Debug, Clone)]
pub struct ResolvedRequirement {
    /// Requirement identifier
    pub id: String,

    /// Human-readable name
    pub name: String,

    /// Category (major, supporting, elective, etc.)
    pub category: Option<String>,

    /// The ways to satisfy this requirement
    pub choices: ChoiceSpace,

    /// Whether this requirement contributes to plan explosion
    /// (has multiple choices that affect metrics)
    pub is_variable: bool,

    /// Estimated contribution to total plan count (`usize::MAX` when it is larger)
    pub choice_count: usize,

    /// Whether a `select` pool here had too many combinations to list, so `choices` holds
    /// only a sample of them and `choice_count` undercounts
    pub pool_sampled: bool,

    /// Whether to exclude courses already used in prior requirements
    pub exclude_used: bool,

    /// For `exclude_used` requirements: the full pool of available courses
    /// Used to dynamically select courses when some are already used
    pub available_pool: Option<Vec<String>>,

    /// For `exclude_used` requirements: the number of courses needed
    pub courses_needed: Option<usize>,

    /// For `exclude_used` requirements whose choices take different numbers of courses: the
    /// credits needed, in place of `courses_needed`
    pub credits_needed: Option<f32>,

    /// For `exclude_used` requirements: the groups of the pool that a choice has to cover
    pub groups: Option<GroupRule>,
}

impl ResolvedRequirement {
    /// Create a fixed requirement with exactly one choice
    #[must_use]
    pub fn fixed(id: String, name: String, category: Option<String>, courses: Vec<String>) -> Self {
        Self {
            id,
            name,
            category,
            choices: vec![courses].into(),
            is_variable: false,
            choice_count: 1,
            pool_sampled: false,
            exclude_used: false,
            available_pool: None,
            courses_needed: None,
            credits_needed: None,
            groups: None,
        }
    }

    /// Create a variable requirement with multiple choices
    #[must_use]
    pub fn variable(
        id: String,
        name: String,
        category: Option<String>,
        choices: impl Into<ChoiceSpace>,
    ) -> Self {
        let choices = choices.into();
        let choice_count = choices.len();
        Self {
            id,
            name,
            category,
            choices,
            is_variable: choice_count > 1,
            choice_count,
            pool_sampled: false,
            exclude_used: false,
            available_pool: None,
            courses_needed: None,
            credits_needed: None,
            groups: None,
        }
    }

    /// Set whether this requirement should exclude courses used in prior requirements
    #[must_use]
    pub const fn with_exclude_used(mut self, exclude: bool) -> Self {
        self.exclude_used = exclude;
        self
    }

    /// Set the available pool, and the groups of it to cover, for dynamic selection when
    /// `exclude_used` is true
    #[must_use]
    pub fn with_available_pool(
        mut self,
        pool: Vec<String>,
        count: usize,
        groups: Option<GroupRule>,
    ) -> Self {
        self.available_pool = Some(pool);
        self.courses_needed = Some(count);
        self.groups = groups;
        self
    }
}

/// Resolves degree requirements into enumerable course choices
pub struct RequirementResolver<'a> {
    /// Available courses for pattern matching
    courses: &'a HashMap<String, Course>,

    /// Cache of pattern match results
    pattern_cache: HashMap<String, Vec<String>>,

    /// Courses from fixed (type: all) requirements that should be excluded
    /// from select requirements with `exclude_used`
    fixed_courses: HashSet<String>,

    /// The next number for a placeholder, by prefix. `free_electives` and
    /// `foreign_experience` both make `FE…`, and a plan holds each name once, so two
    /// requirements that numbered from 1 lost the credits of the names they shared.
    next_placeholder: HashMap<String, u32>,

    /// The credits of a full placeholder in this degree.
    placeholder_size: PlaceholderSize,

    /// How many courses the combinations still to come may name: see [`MAX_LISTED_COURSES`].
    to_list: usize,

    /// What the pools with groups may still cost.
    group_budget: Budget,
}

impl<'a> RequirementResolver<'a> {
    /// Create a new requirement resolver
    #[must_use]
    pub fn new(courses: &'a HashMap<String, Course>) -> Self {
        Self {
            courses,
            pattern_cache: HashMap::new(),
            fixed_courses: HashSet::new(),
            next_placeholder: HashMap::new(),
            placeholder_size: PlaceholderSize::of(courses),
            to_list: MAX_LISTED_COURSES,
            group_budget: Budget::default(),
        }
    }

    /// How many combinations of `size` courses may be listed.
    fn most_combinations(&self, size: usize) -> usize {
        (self.to_list / size.max(1)).clamp(1, MAX_MATERIALIZED_COMBINATIONS)
    }

    /// Takes what `combinations` name off what may still be listed.
    fn count_listed(&mut self, combinations: &[Vec<String>]) {
        let named = combinations.iter().map(Vec::len).sum();
        self.to_list = self.to_list.saturating_sub(named);
    }

    /// Resolve all requirements in a degree program
    ///
    /// Requirements are processed in dependency order:
    /// 1. Requirements without `exclude_used` constraint come first
    /// 2. Requirements with `exclude_used` come later (they depend on prior selections)
    ///
    /// # Arguments
    /// * `requirements` - Map of requirement ID to requirement definition
    ///
    /// # Returns
    /// Vector of resolved requirements with all possible course choices
    pub fn resolve_all(
        &mut self,
        requirements: &HashMap<String, Requirement>,
    ) -> Vec<ResolvedRequirement> {
        // Nothing carries over from any previous resolution
        self.fixed_courses.clear();
        self.next_placeholder.clear();

        // Sort requirements: fixed (type: all) first, then non-exclude_used, then exclude_used
        // This ensures we know which courses are fixed before processing select requirements
        let mut sorted_reqs: Vec<_> = requirements.iter().collect();
        sorted_reqs.sort_by(|(id_a, req_a), (id_b, req_b)| {
            // Fixed requirements (type: all) come first
            let a_is_fixed = req_a.req_type == RequirementType::All;
            let b_is_fixed = req_b.req_type == RequirementType::All;

            if a_is_fixed != b_is_fixed {
                return if a_is_fixed {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }

            // Then those that depend on the choices of the others (false < true), and by id
            let excludes = (req_a.excludes_used(), req_b.excludes_used());
            excludes.0.cmp(&excludes.1).then_with(|| id_a.cmp(id_b))
        });

        sorted_reqs
            .into_iter()
            .map(|(id, req)| self.resolve_requirement(id, req))
            .collect()
    }

    /// Resolve a single requirement into course choices
    pub fn resolve_requirement(&mut self, id: &str, req: &Requirement) -> ResolvedRequirement {
        let name = req.name.clone().unwrap_or_else(|| id.to_string());
        let category = req.category.clone();

        match req.req_type {
            RequirementType::All => self.resolve_all_requirement(id, &name, category, req),
            RequirementType::Select => self.resolve_select_requirement(id, &name, category, req),
            RequirementType::OneOf => self.resolve_oneof_requirement(id, &name, category, req),
        }
    }

    /// Resolve an "all" requirement (fixed courses)
    ///
    /// Also tracks the courses in `fixed_courses` so that select requirements
    /// with `exclude_used` can filter them out of their choice pools.
    fn resolve_all_requirement(
        &mut self,
        id: &str,
        name: &str,
        category: Option<String>,
        req: &Requirement,
    ) -> ResolvedRequirement {
        let courses = req.courses.clone().unwrap_or_default();
        // Expand any bundles/equivalents in the course list
        let expanded = expand_course_list(&courses);

        // Track these as fixed courses for exclude_used filtering
        for course in &expanded {
            self.fixed_courses.insert(course.clone());
        }

        let exclude_used = req.excludes_used();
        ResolvedRequirement::fixed(id.to_string(), name.to_string(), category, expanded)
            .with_exclude_used(exclude_used)
    }

    /// Resolve a "select" requirement (choose N from options)
    ///
    /// When `exclude_used` is true, filters out courses from fixed requirements
    /// before generating combinations to avoid overlap.
    fn resolve_select_requirement(
        &mut self,
        id: &str,
        name: &str,
        category: Option<String>,
        req: &Requirement,
    ) -> ResolvedRequirement {
        let exclude_used = req.excludes_used();

        // Check if this is a pure wildcard requirement that should use placeholders
        // Pure wildcards are patterns like "*:*" with no explicit course list
        if self.is_pure_wildcard_requirement(req) {
            let placeholder_courses = self.generate_placeholder_courses(id, req);
            if !placeholder_courses.is_empty() {
                return ResolvedRequirement::fixed(
                    id.to_string(),
                    name.to_string(),
                    category,
                    placeholder_courses,
                )
                .with_exclude_used(exclude_used);
            }
        }

        // Get the pool of courses to select from
        let mut pool = self.get_selection_pool(req.from.as_ref());

        // If exclude_used is true, filter out courses from fixed requirements
        // This prevents generating combinations that include courses already required elsewhere
        if exclude_used && !self.fixed_courses.is_empty() {
            pool.retain(|c| !self.fixed_courses.contains(c));
        }

        // If pool is empty but credits are specified, generate placeholder courses
        if pool.is_empty() {
            let placeholder_courses = self.generate_placeholder_courses(id, req);
            if !placeholder_courses.is_empty() {
                return ResolvedRequirement::fixed(
                    id.to_string(),
                    name.to_string(),
                    category,
                    placeholder_courses,
                )
                .with_exclude_used(exclude_used);
            }
            return ResolvedRequirement::fixed(
                id.to_string(),
                name.to_string(),
                category,
                Vec::new(),
            )
            .with_exclude_used(exclude_used);
        }

        let groups = req.from.as_ref().and_then(GroupRule::of);
        let wanted = if req.count.is_some() {
            None
        } else {
            stated_credits(req)
        };
        if let Some(target) = wanted {
            let credits = CreditPool::new(&pool, target, |item| self.item_credits(item));
            if credits.fixed_count().is_none() {
                let most = self.most_combinations(credits.first_choice().len());
                let (choices, sampled) =
                    credits.choices(most, groups.as_ref(), &mut self.group_budget);
                self.count_listed(&choices);
                let mut resolved = ResolvedRequirement::variable(
                    id.to_string(),
                    name.to_string(),
                    category,
                    choices,
                )
                .with_exclude_used(exclude_used);
                resolved.pool_sampled = sampled;
                if exclude_used {
                    resolved.credits_needed = Some(target);
                    resolved.available_pool = Some(pool);
                    resolved.groups = groups;
                }
                return resolved;
            }
        }

        // Determine how many to select
        let count = self.determine_selection_count(req, &pool, groups.as_ref());

        if count == 0 || count >= pool.len() {
            // Select all - single choice
            return ResolvedRequirement::fixed(id.to_string(), name.to_string(), category, pool)
                .with_exclude_used(exclude_used);
        }

        // Generate combinations of size `count`, bounding the materialized set so
        // an oversized pool can't exhaust memory (see MAX_MATERIALIZED_COMBINATIONS).
        let most = self.most_combinations(count);
        // A count too small for the groups contradicts them, and is the one that is kept.
        let groups = groups.filter(|groups| groups.least() <= count);
        let (combinations, pool_sampled) = if let Some(groups) = &groups {
            groups.choices(&pool, count, most, &mut self.group_budget)
        } else {
            let sampled = Self::combinations_exceed(pool.len(), count, most);
            (self.bounded_combinations(&pool, count, most), sampled)
        };
        self.count_listed(&combinations);

        // For exclude_used requirements, also track the pool and count for dynamic selection
        let mut resolved =
            ResolvedRequirement::variable(id.to_string(), name.to_string(), category, combinations)
                .with_exclude_used(exclude_used);
        resolved.pool_sampled = pool_sampled;

        // If exclude_used is true, store the pool for dynamic selection during plan building
        if exclude_used {
            resolved = resolved.with_available_pool(pool, count, groups);
        }

        resolved
    }

    /// Check if a requirement uses only wildcard patterns (no explicit courses)
    ///
    /// Pure wildcard requirements should generate placeholder courses since
    /// we can't meaningfully enumerate all possible courses from a wildcard.
    #[allow(clippy::unused_self)]
    fn is_pure_wildcard_requirement(&self, req: &Requirement) -> bool {
        // Must have credits specified (not count)
        if req.count.is_some() || (req.credits.is_none() && req.credit_range.is_none()) {
            return false;
        }

        // Check the from clause
        let Some(from) = &req.from else {
            return false;
        };

        // If there are explicit courses, it's not pure wildcard
        if from.courses.is_some() || from.groups.is_some() {
            return false;
        }

        // Check if pattern is a wildcard
        if let Some(pattern) = &from.pattern {
            if pattern.contains('*') || pattern == "*:*" {
                return true;
            }
        }

        // Check include patterns
        if let Some(includes) = &from.include {
            if includes.iter().any(|p| p.contains('*')) {
                return true;
            }
        }

        false
    }

    /// Generate placeholder courses for requirements with wildcard patterns
    ///
    /// When a requirement specifies credits but uses a wildcard pattern (like "*:*")
    /// that doesn't match any defined courses, we create placeholder courses to
    /// represent those credits in the plan.
    fn generate_placeholder_courses(&mut self, req_id: &str, req: &Requirement) -> Vec<String> {
        let Some(credits) = req.stated_credits() else {
            return Vec::new();
        };

        // Exact: a remainder of 1 is a 1-credit placeholder. It used to be written as the
        // 2-credit short form, so a block stating 10 credits counted as 11.
        let prefix = sanitize_placeholder_prefix(req_id);
        let next = self.next_placeholder.entry(prefix.clone()).or_insert(1);
        #[allow(clippy::cast_precision_loss)] // at most `MAX_STATED_CREDITS`
        let names = self
            .placeholder_size
            .names(&prefix, *next, credits as f32, 2);
        *next += u32::try_from(names.len()).unwrap_or(0);
        names
    }

    /// Resolve a `one_of` requirement (mutually exclusive paths)
    ///
    /// The nested pools stay factored: see [`super::choice_space`].
    fn resolve_oneof_requirement(
        &mut self,
        id: &str,
        name: &str,
        category: Option<String>,
        req: &Requirement,
    ) -> ResolvedRequirement {
        let mut pool_sampled = false;
        // A plan takes one option, so each numbers its placeholders from the same place:
        // two options of 6 free credits stay the same choice. What follows numbers past
        // them all.
        let before = self.next_placeholder.clone();
        let mut after = before.clone();
        let mut options = Vec::new();
        for option in req.options.iter().flatten() {
            self.next_placeholder.clone_from(&before);
            let parts = self.resolve_option(&option.requirements);
            pool_sampled |= parts.iter().any(|part| part.pool_sampled);
            options.push(ChoiceOption::new(
                parts.into_iter().map(|part| part.choices).collect(),
            ));
            for (prefix, next) in &self.next_placeholder {
                let furthest = after.entry(prefix.clone()).or_insert(1);
                *furthest = (*furthest).max(*next);
            }
        }
        self.next_placeholder = after;
        let choices = ChoiceSpace::OneOf(options);

        let (id, name) = (id.to_string(), name.to_string());
        if choices.len() <= 1 {
            ResolvedRequirement::fixed(id, name, category, choices.first().unwrap_or_default())
        } else {
            let mut resolved = ResolvedRequirement::variable(id, name, category, choices);
            resolved.pool_sampled = pool_sampled;
            resolved
        }
    }

    /// Resolve the requirements inside one option of a `one_of`
    fn resolve_option(&mut self, requirements: &[Requirement]) -> Vec<ResolvedRequirement> {
        requirements
            .iter()
            .enumerate()
            .map(|(i, req)| self.resolve_requirement(&format!("nested_{i}"), req))
            .collect()
    }

    /// The courses that satisfy a [`FromClause`], for tools that show how many there are.
    pub fn resolve_pool(&mut self, from: &FromClause) -> Vec<String> {
        self.get_selection_pool(Some(from))
    }

    /// The pool of a `select`, the preferred courses first: those without prerequisites, then those
    /// of a computing subject, then by key. A bundle or a choice is one item.
    fn get_selection_pool(&mut self, from: Option<&FromClause>) -> Vec<String> {
        let Some(from) = from else {
            return Vec::new();
        };

        let mut pool: HashSet<String> = HashSet::new();

        // Add explicit course list - keep bundles as-is, don't expand them
        // This allows credit-based selection to work correctly with bundles
        if let Some(courses) = &from.courses {
            for course_ref in courses {
                pool.insert(course_ref.clone());
            }
        }

        // Add pattern matches (these are always individual courses)
        if let Some(pattern) = &from.pattern {
            for course in self.match_pattern(pattern) {
                pool.insert(course);
            }
        }

        // Add include patterns
        if let Some(includes) = &from.include {
            for pattern in includes {
                for course in self.match_pattern(pattern) {
                    pool.insert(course);
                }
            }
        }

        // Add courses from groups
        if let Some(groups) = &from.groups {
            for group in groups {
                for course in &group.courses {
                    pool.insert(course.clone());
                }
            }
        }

        // Remove excluded courses
        if let Some(excludes) = &from.exclude {
            for exclude in excludes {
                pool.remove(exclude);
            }
        }

        // Sort by preference: courses with fewer prerequisites first, then CS courses, then alphabetical
        let mut result: Vec<String> = pool.into_iter().collect();
        result.sort_by(|a, b| {
            // First: prefer items with known credits (not bundles without course data)
            let a_known = self.item_credits(a) > 0.0;
            let b_known = self.item_credits(b) > 0.0;
            if a_known != b_known {
                return b_known.cmp(&a_known); // known > unknown
            }

            // Second: a course before a bundle or a choice, which the rules below say nothing of.
            // Left to the alphabet, a small letter comes after `[` and a capital before it, and
            // with the rules below that is no order at all.
            let a_is_bundle = a.starts_with('[') || a.starts_with('{');
            let b_is_bundle = b.starts_with('[') || b.starts_with('{');
            if a_is_bundle != b_is_bundle {
                return a_is_bundle.cmp(&b_is_bundle);
            }

            // Third: for courses, prefer those with no prerequisites
            if !a_is_bundle {
                let a_has_prereqs = self
                    .courses
                    .get(a)
                    .is_some_and(|c| c.prerequisites_raw.is_some() || !c.prerequisites.is_empty());
                let b_has_prereqs = self
                    .courses
                    .get(b)
                    .is_some_and(|c| c.prerequisites_raw.is_some() || !c.prerequisites.is_empty());
                if a_has_prereqs != b_has_prereqs {
                    return a_has_prereqs.cmp(&b_has_prereqs); // false < true (no prereqs first)
                }

                // Fourth: prefer major subjects (CS, CT, DSCI) for CS degrees
                let a_is_major = is_major_subject(a);
                let b_is_major = is_major_subject(b);
                if a_is_major != b_is_major {
                    return b_is_major.cmp(&a_is_major); // true > false
                }
            }

            // Finally: alphabetical
            a.cmp(b)
        });
        result
    }

    /// Determine how many courses/bundles to select
    ///
    /// For credit-based requirements, calculates based on actual course credits
    /// rather than assuming a fixed credit value. This handles bundles correctly.
    fn determine_selection_count(
        &self,
        req: &Requirement,
        pool: &[String],
        groups: Option<&GroupRule>,
    ) -> usize {
        // Priority: count > credits-based > what the groups ask for > all
        if let Some(count) = req.count {
            return count as usize;
        }

        if let Some(target) = stated_credits(req) {
            // The same number whichever are taken: the caller handles a pool where it is not.
            return CreditPool::new(pool, target, |item| self.item_credits(item))
                .fixed_count()
                .unwrap_or(1);
        }

        groups.map_or(pool.len(), GroupRule::least)
    }

    /// Credits of a pool item: see [`reference_credits`].
    fn item_credits(&self, item: &str) -> f32 {
        reference_credits(item, |key| self.courses.get(key).map(|c| c.credit_hours))
    }

    /// Match a pattern against available courses
    fn match_pattern(&mut self, pattern: &str) -> Vec<String> {
        // Check cache first
        if let Some(cached) = self.pattern_cache.get(pattern) {
            return cached.clone();
        }

        let mut matches: Vec<String> = self
            .courses
            .keys()
            .filter(|key| course_pattern::matches(pattern, key, ExactNumber::Thousand))
            .cloned()
            .collect();
        matches.sort();
        self.pattern_cache
            .insert(pattern.to_string(), matches.clone());
        matches
    }

    /// Generate size-`k` combinations from `pool`, fully when `C(n, k)` is small
    /// and as a bounded random sample when it would exceed `most`.
    #[allow(clippy::unused_self)] // Keep as method for API consistency
    fn bounded_combinations(&self, pool: &[String], k: usize, most: usize) -> Vec<Vec<String>> {
        if Self::combinations_exceed(pool.len(), k, most) {
            Self::sample_combinations(pool, k, most)
        } else {
            self.generate_combinations(pool, k)
        }
    }

    /// Whether `C(n, k)` strictly exceeds `cap`, computed without overflowing:
    /// the running value never grows past `cap * n` before the early return.
    fn combinations_exceed(n: usize, k: usize, cap: usize) -> bool {
        if k > n {
            return false;
        }
        let k = k.min(n - k); // C(n, k) == C(n, n - k); use the smaller factor count
        let cap = cap as u128;
        let mut result: u128 = 1;
        for i in 0..k as u128 {
            result = result * (n as u128 - i) / (i + 1);
            if result > cap {
                return true;
            }
        }
        false
    }

    /// Draw up to `cap` distinct size-`k` combinations from `pool`. Deterministic
    /// (fixed seed derived from the pool shape) so analysis output is reproducible.
    fn sample_combinations(pool: &[String], k: usize, cap: usize) -> Vec<Vec<String>> {
        let n = pool.len();
        if k == 0 || k > n {
            return vec![Vec::new()];
        }
        let mut rng = Rng::with_seed(0x5EED_0000 ^ ((n as u64) << 16) ^ k as u64);
        let mut seen: HashSet<Vec<usize>> = HashSet::with_capacity(cap);
        let mut out: Vec<Vec<String>> = Vec::with_capacity(cap);
        // Bound attempts so we can't spin forever if cap approaches C(n, k).
        let max_attempts = cap.saturating_mul(20).max(cap + 1);
        let mut attempts = 0;
        let mut is_drawn = vec![false; n];
        while out.len() < cap && attempts < max_attempts {
            attempts += 1;
            let mut idx: Vec<usize> = Vec::with_capacity(k);
            while idx.len() < k {
                let c = rng.usize(0..n);
                if !std::mem::replace(&mut is_drawn[c], true) {
                    idx.push(c);
                }
            }
            for &drawn in &idx {
                is_drawn[drawn] = false;
            }
            idx.sort_unstable();
            if seen.insert(idx.clone()) {
                out.push(idx.iter().map(|&i| pool[i].clone()).collect());
            }
        }
        out
    }

    /// Generate all combinations of size k from a pool
    #[allow(clippy::unused_self)] // Keep as method for API consistency
    fn generate_combinations(&self, pool: &[String], k: usize) -> Vec<Vec<String>> {
        if k == 0 || k > pool.len() {
            return vec![Vec::new()];
        }

        let mut result = Vec::new();
        let mut indices = (0..k).collect::<Vec<usize>>();

        loop {
            // Add current combination
            let combo: Vec<String> = indices.iter().map(|&i| pool[i].clone()).collect();
            result.push(combo);

            // Find rightmost index that can be incremented
            let mut i = k;
            while i > 0 {
                i -= 1;
                if indices[i] < pool.len() - k + i {
                    break;
                }
            }

            if i == 0 && indices[0] >= pool.len() - k {
                break;
            }

            // Increment and reset subsequent indices
            indices[i] += 1;
            for j in (i + 1)..k {
                indices[j] = indices[j - 1] + 1;
            }
        }

        result
    }
}

/// [`Requirement::stated_credits`], to compare with the credits of courses.
#[allow(clippy::cast_precision_loss)] // Credits are small integers
pub(super) fn stated_credits(req: &Requirement) -> Option<f32> {
    req.stated_credits().map(|credits| credits as f32)
}

/// Sanitize a requirement ID to create a placeholder course prefix
///
/// Converts requirement IDs like `writing_composition` to "WRTC" (up to 4 chars, uppercase)
fn sanitize_placeholder_prefix(req_id: &str) -> String {
    // First letter of each snake_case word, up to 4 chars.
    //
    // Only *alphabetic* initials count. Ids like `nested_1` (see
    // `resolve_option`) would otherwise yield the prefix "N1" and a
    // placeholder named `N101` — indistinguishable from a real 100-level course, and
    // missed by `is_placeholder_course`, so it leaked into per-course metrics as if it
    // were a catalogue course.
    let prefix: String = req_id
        .split('_')
        .filter_map(|part| part.chars().next())
        .filter(char::is_ascii_alphabetic)
        .take(4)
        .collect::<String>()
        .to_uppercase();

    // Pad to at least 2 chars: a one-character prefix is also outside the shape
    // `is_placeholder_course` recognises. An id with no alphabetic initials at all
    // (`"1_2_3"`) pads from empty, so one `X` is not enough.
    let mut prefix = prefix;
    while prefix.len() < 2 {
        prefix.push('X');
    }
    prefix
}

/// Check if a course key belongs to a major CS subject
///
/// Major subjects for CS degrees include: CS, CT, DSCI, ECE, MATH, STAT
/// These are preferred when selecting electives for shortest path plans.
fn is_major_subject(key: &str) -> bool {
    let subject = extract_subject(key);
    subject.is_some_and(|s| {
        matches!(
            s.to_uppercase().as_str(),
            "CS" | "CT" | "DSCI" | "ECE" | "MATH" | "STAT"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_courses() -> HashMap<String, Course> {
        let mut courses = HashMap::new();
        for (key, credits) in [
            ("CS1000", 4.0),
            ("CS2000", 4.0),
            ("CS2500", 4.0),
            ("CS3000", 4.0),
            ("CS3500", 4.0),
            ("CS4000", 4.0),
            ("MATH1000", 3.0),
            ("MATH2000", 3.0),
        ] {
            let course = Course {
                prefix: extract_subject(key).unwrap_or_default(),
                number: key.chars().skip_while(|c| c.is_alphabetic()).collect(),
                credit_hours: credits,
                ..Default::default()
            };
            courses.insert(key.to_string(), course);
        }
        courses
    }

    /// The draws are those of a list that is searched: stored runs depend on them.
    #[test]
    fn a_sample_is_the_one_it_always_was() {
        let searched = |n: usize, k: usize, cap: usize| {
            let mut rng = Rng::with_seed(0x5EED_0000 ^ ((n as u64) << 16) ^ k as u64);
            let mut found: Vec<Vec<usize>> = Vec::new();
            for _ in 0..cap * 20 {
                let mut drawn: Vec<usize> = Vec::new();
                while drawn.len() < k {
                    let one = rng.usize(0..n);
                    if !drawn.contains(&one) {
                        drawn.push(one);
                    }
                }
                drawn.sort_unstable();
                if found.len() < cap && !found.contains(&drawn) {
                    found.push(drawn);
                }
            }
            found
        };
        for (n, k) in [(42, 15), (30, 5), (20, 19), (12, 6)] {
            let pool: Vec<String> = (0..n).map(|course| format!("C{course}")).collect();
            let names = |choice: Vec<usize>| -> Vec<String> {
                choice.into_iter().map(|at| pool[at].clone()).collect()
            };
            let want: Vec<Vec<String>> = searched(n, k, 100).into_iter().map(names).collect();
            assert_eq!(
                RequirementResolver::sample_combinations(&pool, k, 100),
                want,
                "{k} of {n}"
            );
        }
    }

    /// Fifty pools of "300 of 600" may not name thirty million courses.
    #[test]
    fn the_combinations_of_all_requirements_share_one_limit() {
        let courses = HashMap::new();
        let mut resolver = RequirementResolver::new(&courses);
        assert_eq!(
            resolver.most_combinations(13),
            MAX_MATERIALIZED_COMBINATIONS
        );
        assert_eq!(resolver.most_combinations(3_000), 1_000);
        let pool: Vec<String> = (0..600).map(|course| format!("C{course}")).collect();
        let mut listed = 0;
        for _ in 0..50 {
            let most = resolver.most_combinations(300);
            let combinations = resolver.bounded_combinations(&pool, 300, most);
            assert_ne!(combinations.len(), 0);
            listed += combinations.len() * 300;
            resolver.count_listed(&combinations);
        }
        assert!(listed <= MAX_LISTED_COURSES + 50 * 300, "{listed}");
    }

    /// Whatever its keys are, a pool has one order, and it does not depend on where they start.
    #[test]
    fn a_pool_with_small_letters_and_bundles_has_one_order() {
        let names = [
            "cs101",
            "CHEM100",
            "[CHEM1, CHEM2]",
            "{a1, b1}",
            "zoo1",
            "CS2",
            "\u{e9}a3",
            "[b, c]",
        ];
        let entries: Vec<String> = (0..4)
            .flat_map(|n| names.map(|name| name.replace('1', &n.to_string())))
            .collect();
        let mut courses = HashMap::new();
        for key in entries
            .iter()
            .filter(|entry| !entry.starts_with(['[', '{']))
        {
            let mut course = Course::new(key.clone(), key.clone(), "1".to_string(), 3.0);
            course.prerequisites_raw = key.contains('2').then(|| "CS2".to_string());
            courses.insert(key.clone(), course);
        }
        let order = |entries: Vec<String>| {
            let from = serde_json::json!({ "courses": entries });
            let from: FromClause = serde_json::from_value(from).expect("a pool");
            RequirementResolver::new(&courses).get_selection_pool(Some(&from))
        };
        let first = order(entries.clone());
        for turn in 1..entries.len() {
            let mut turned = entries.clone();
            turned.rotate_left(turn);
            assert_eq!(order(turned), first);
        }
        let last_course = first
            .iter()
            .rposition(|entry| !entry.starts_with(['[', '{']));
        let known = |entry: &String| entry.starts_with(['[', '{']);
        assert!(
            first
                .iter()
                .take(last_course.unwrap_or(0))
                .all(|entry| !known(entry)),
            "{first:?}"
        );
    }

    #[test]
    fn test_resolve_all_requirement() {
        let courses = sample_courses();
        let mut req_resolver = RequirementResolver::new(&courses);

        let req = Requirement {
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
        };

        let result = req_resolver.resolve_requirement("core", &req);

        assert_eq!(result.id, "core");
        assert!(!result.is_variable);
        assert_eq!(result.choice_count, 1);
        assert_eq!(result.choices.get(0).unwrap(), ["CS1000", "CS2000"]);
    }

    #[test]
    fn test_resolve_select_requirement() {
        let courses = sample_courses();
        let mut req_resolver = RequirementResolver::new(&courses);

        let req = Requirement {
            fills_to_total: None,
            name: Some("Electives".to_string()),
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
            count: Some(2),
            credits: None,
            credit_range: None,
            constraints: None,
            options: None,
            external_requirement: None,
            external_credits: None,
            external_note: None,
        };

        let result = req_resolver.resolve_requirement("electives", &req);

        assert_eq!(result.id, "electives");
        assert!(result.is_variable);
        // C(3,2) = 3 combinations
        assert_eq!(result.choice_count, 3);
        assert_eq!(result.choices.len(), 3);
    }

    /// 6 credits of 4- and 3-credit courses take two courses whichever they are, as before;
    /// 7 take two only when one of them carries 4.
    #[test]
    fn test_select_by_credits_takes_no_more_courses_than_it_needs() {
        let courses = sample_courses();
        let choices = |credits: u32, pool: &[&str]| {
            let req = serde_json::json!({
                "type": "select", "category": "major", "credits": credits,
                "from": {"courses": pool},
            });
            RequirementResolver::new(&courses)
                .resolve_requirement("r", &serde_json::from_value(req).unwrap())
        };
        let pool = ["CS3000", "CS3500", "MATH1000", "MATH2000"];
        assert_eq!(choices(6, &pool).choice_count, 6);

        let seven = choices(7, &pool);
        assert_eq!(
            seven.choice_count,
            5,
            "{:?}",
            seven.choices.iter().collect::<Vec<_>>()
        );
        assert!(!seven
            .choices
            .iter()
            .any(|c| c.iter().all(|course| course.starts_with("MATH"))));
        assert!(seven.choices.iter().all(|c| c.len() == 2));
    }

    #[test]
    fn test_a_one_of_with_nothing_to_choose_is_fixed() {
        let courses = sample_courses();
        let mut resolver = RequirementResolver::new(&courses);
        let one = r#"[{"id": "a", "name": "a", "requirements": [{"type": "all", "courses": ["CS1000"]}]}]"#;
        for (options, want) in [("null", vec![]), ("[]", vec![]), (one, vec!["CS1000"])] {
            let text = format!(r#"{{"type": "one_of", "options": {options}}}"#);
            let req: Requirement = serde_json::from_str(&text).unwrap();
            let path = resolver.resolve_requirement("path", &req);
            assert_eq!(path.choices.iter().collect::<Vec<_>>(), [want], "{options}");
            assert_eq!((path.choice_count, path.is_variable), (1, false));
        }
    }

    #[test]
    fn test_generate_combinations() {
        let courses = sample_courses();
        let combo_resolver = RequirementResolver::new(&courses);

        let pool = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let combos = combo_resolver.generate_combinations(&pool, 2);

        assert_eq!(combos.len(), 3);
        assert!(combos.contains(&vec!["A".to_string(), "B".to_string()]));
        assert!(combos.contains(&vec!["A".to_string(), "C".to_string()]));
        assert!(combos.contains(&vec!["B".to_string(), "C".to_string()]));
    }

    #[test]
    fn test_combinations_exceed_matches_binomial() {
        // Exact boundary cases around the cap.
        assert!(!RequirementResolver::combinations_exceed(5, 2, 10)); // C(5,2)=10, not >10
        assert!(RequirementResolver::combinations_exceed(5, 2, 9)); // 10 > 9
        assert!(!RequirementResolver::combinations_exceed(
            42,
            15,
            usize::MAX
        )); // huge but not > MAX-ish cap
            // The pathological pool that used to OOM must be flagged as oversized.
        assert!(RequirementResolver::combinations_exceed(42, 15, 2_000));
        assert!(RequirementResolver::combinations_exceed(16_000, 6, 2_000));
        // k > n is zero combinations, never exceeds.
        assert!(!RequirementResolver::combinations_exceed(3, 5, 1));
    }

    #[test]
    fn test_sample_combinations_bounded_distinct_and_valid() {
        let pool: Vec<String> = (0..42).map(|i| format!("C{i}")).collect();
        let cap = 2_000;
        let sample = RequirementResolver::sample_combinations(&pool, 15, cap);

        assert!(sample.len() <= cap, "must not exceed the cap");
        assert!(
            sample.len() > 1,
            "should produce many distinct combinations"
        );
        // Every combination has the right size and only real pool courses.
        for combo in &sample {
            assert_eq!(combo.len(), 15);
            assert!(combo.iter().all(|c| pool.contains(c)));
            let mut uniq = combo.clone();
            uniq.sort();
            uniq.dedup();
            assert_eq!(uniq.len(), 15, "courses within a combination are distinct");
        }
        // Distinct combinations (no duplicates in the sampled set).
        let mut keys: Vec<Vec<String>> = sample.clone();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), sample.len(), "combinations are distinct");
    }

    #[test]
    fn test_sample_combinations_is_deterministic() {
        let pool: Vec<String> = (0..30).map(|i| format!("C{i}")).collect();
        let a = RequirementResolver::sample_combinations(&pool, 10, 500);
        let b = RequirementResolver::sample_combinations(&pool, 10, 500);
        assert_eq!(a, b, "fixed seed must yield reproducible output");
    }

    #[test]
    fn test_bounded_combinations_caps_huge_pool_but_enumerates_small() {
        let courses = sample_courses();
        let resolver = RequirementResolver::new(&courses);

        // Small pool: fully enumerated (C(5,2)=10).
        let small: Vec<String> = (0..5).map(|i| format!("S{i}")).collect();
        assert_eq!(
            resolver
                .bounded_combinations(&small, 2, MAX_MATERIALIZED_COMBINATIONS)
                .len(),
            10
        );

        // Huge pool: capped at MAX_MATERIALIZED_COMBINATIONS instead of C(42,15).
        let big: Vec<String> = (0..42).map(|i| format!("B{i}")).collect();
        assert_eq!(
            resolver
                .bounded_combinations(&big, 15, MAX_MATERIALIZED_COMBINATIONS)
                .len(),
            MAX_MATERIALIZED_COMBINATIONS
        );
    }

    #[test]
    fn test_bounded_combinations_k_zero_and_k_equals_n() {
        let courses = sample_courses();
        let resolver = RequirementResolver::new(&courses);
        let pool: Vec<String> = (0..5).map(|i| format!("C{i}")).collect();

        // k == 0 -> the single empty combination.
        let zero = resolver.bounded_combinations(&pool, 0, 10);
        assert_eq!(zero, vec![Vec::<String>::new()]);

        // k == n -> exactly one combination containing all courses.
        let all = resolver.bounded_combinations(&pool, 5, 10);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].len(), 5);
    }

    #[test]
    fn test_pattern_matching() {
        let courses = sample_courses();
        let mut resolver = RequirementResolver::new(&courses);

        // Test "CS:*" - all CS courses
        let all_cs = resolver.match_pattern("CS:*");
        assert_eq!(all_cs.len(), 6);

        // Test "CS:3000+" - CS courses 3000 and above
        let upper_cs = resolver.match_pattern("CS:3000+");
        assert!(upper_cs.contains(&"CS3000".to_string()));
        assert!(upper_cs.contains(&"CS4000".to_string()));
        assert!(!upper_cs.contains(&"CS2000".to_string()));
    }

    #[test]
    fn test_sanitize_placeholder_prefix_yields_only_alphabetic_recognisable_prefixes() {
        // (req_id, expected prefix)
        for (id, want) in [
            ("natural_sciences", "NS"),
            ("writing_composition", "WC"),
            ("arts_humanities_cultural", "AHC"),
            ("free_elective", "FE"),
            ("electives", "EX"), // single word -> padded
            ("nested_1", "NX"),  // digit initial dropped, then padded
            ("nested_12", "NX"),
            ("group_2_extra", "GE"), // digit initial skipped, not counted
            ("1_2_3", "XX"),         // no alphabetic initials at all
        ] {
            assert_eq!(
                sanitize_placeholder_prefix(id),
                want,
                "prefix for req_id {id:?}"
            );
        }
    }

    #[test]
    fn test_generated_placeholders_are_recognised_as_placeholders() {
        // Regression: `nested_1` used to produce the prefix "N1" and hence the
        // placeholder `N101`, which is shaped exactly like a real 100-level course and
        // so escaped `is_placeholder_course` — leaking into per-course metrics.
        for id in [
            "nested_1",
            "nested_0",
            "natural_sciences",
            "electives",
            "1_2_3",
        ] {
            let prefix = sanitize_placeholder_prefix(id);
            let placeholder = format!("{prefix}{:02}", 1);
            assert!(
                crate::core::degree::is_placeholder_course(&placeholder),
                "placeholder {placeholder} generated from req_id {id:?} must be \
                 recognisable as a placeholder"
            );
        }
    }
}
