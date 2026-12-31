//! How many ways to fill a major have every prerequisite in them.
//!
//! A **path** is one way to fill every requirement of the major. It is complete when each
//! course in it, and each course every student takes, has its requisites among those courses.
//! There are too many paths to list, so they are counted by what they look like to the rest
//! of the major: which needs their courses meet, and which they leave open. Requirements are
//! added one at a time. A path that leaves a need nothing later can meet is dropped, and what
//! it meets is forgotten once nothing later can ask for it, which leaves few that differ.
//!
//! Whether there is a complete path at all is a smaller question, since a way that does as
//! much for the rest as another, and asks for no more, can stand for both. It says which needs
//! no path can meet, and which options work with what else is chosen.
//!
//! The work is limited by a number of steps and never by a time, so that a degree always gives
//! the same answer. Past it, random paths with a fixed seed give an estimate.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fastrand::Rng;
use serde::Serialize;

use super::credits::Part;
use super::pool::{is_open, Groups, PoolReader};
use super::requisites::{joined, Needs, Requisites};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementOption, RequirementType};
use crate::core::prerequisite_parser::PrereqExpr;

/// The steps each part of the work may take: a count takes about a second for so many. All but
/// a few of the largest majors need far fewer.
const MOST_STEPS: usize = 10_000_000;

/// The most kinds of ways kept apart at once, which bounds the memory.
const MOST_KINDS: usize = 50_000;

/// The paths drawn for an estimate, and the seed they are drawn with.
const DRAWS: u32 = 100_000;
const SEED: u64 = 26;

/// The fewest complete paths among those drawn that say anything about their share.
const FEWEST_HITS: u32 = 25;

/// The count would take more steps than it may, or is too large for a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooMany;

/// What some courses do for the rest of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Effect {
    /// Needs they meet.
    met: Needs,
    /// Needs they have and do not meet.
    open: Needs,
}

impl Effect {
    fn with(self, other: Self) -> Self {
        let met = self.met | other.met;
        Self {
            met,
            open: (self.open | other.open).without(met),
        }
    }

    /// This for what is still to come in `scope`: `None` when it leaves a need open that
    /// nothing there can meet.
    fn within(self, scope: Scope) -> Option<Self> {
        self.open.are_within(scope.meets).then(|| Self {
            met: self.met & scope.asks,
            open: self.open,
        })
    }

    /// Whether this is at least as good for every path as `other`.
    fn beats(self, other: Self) -> bool {
        other.met.are_within(self.met) && self.open.are_within(other.open)
    }
}

/// The effect of a way to fill some requirements. It has several, of which a student takes
/// one, where the way leaves something to choose that does not count as another way: which
/// course of a `{A, B}` in a pool, or which general-education courses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Effects(Vec<Effect>);

impl Effects {
    fn none() -> Self {
        Self(vec![Effect::default()])
    }

    /// These and `others` together.
    fn with(&self, others: &Self) -> Self {
        let pairs = self
            .0
            .iter()
            .flat_map(|a| others.0.iter().map(|b| a.with(*b)));
        Self::of(pairs.collect())
    }

    /// `effects`, in order and without those that another beats.
    fn of(mut effects: Vec<Effect>) -> Self {
        if effects.len() > 1 {
            effects.sort_unstable();
            effects.dedup();
            let all = effects.clone();
            effects.retain(|&one| !all.iter().any(|&other| other != one && other.beats(one)));
        }
        Self(effects)
    }
}

/// The ways to fill some requirements, by their effects.
type Ways = HashMap<Effects, u128>;

fn one_way() -> Ways {
    HashMap::from([(Effects::none(), 1)])
}

/// What the requirements still to come can do and may ask for.
#[derive(Debug, Clone, Copy, Default)]
struct Scope {
    /// The needs they can meet.
    meets: Needs,
    /// The needs they may have.
    asks: Needs,
}

impl Scope {
    fn of<'e>(effects: impl IntoIterator<Item = &'e Effects>) -> Self {
        let each = effects.into_iter().flat_map(|effects| &effects.0);
        each.fold(Self::default(), |scope, effect| Self {
            meets: scope.meets | effect.met,
            asks: scope.asks | effect.open,
        })
    }

    fn and(self, other: Self) -> Self {
        Self {
            meets: self.meets | other.meets,
            asks: self.asks | other.asks,
        }
    }
}

/// Which needs of some courses count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Keep {
    All,
    /// All but those that only a course from outside the degree meets.
    WithinDegree,
    Nothing,
}

/// The needs to keep, the most first.
const LEVELS: [Keep; 3] = [Keep::All, Keep::WithinDegree, Keep::Nothing];

/// One of the options a requirement leaves a student to choose from.
#[derive(Debug, Clone, Copy)]
enum Pick<'a> {
    /// This option of a `select`.
    Option(&'a CourseReference),
    /// This path of a `one_of`.
    Path(usize),
    /// This course of a `{A, B}` in an `all`, by the entry's place.
    Member(usize, &'a str),
}

/// An option to look for a path with, and what taking it does.
#[derive(Debug, Clone, Copy)]
struct Focus<'a> {
    pick: Pick<'a>,
    effects: &'a Effects,
}

/// What paths are looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Look {
    /// All of them, to count them.
    ForAll,
    /// Any one. The ways to fill something are then alternatives, of which a student takes the
    /// best, and not counted.
    ForAny {
        /// Without the courses that meet one of these.
        banned: Needs,
        /// The needs that can matter ([`Major::relevant`]). An option with others is left out,
        /// as another does as well.
        relevant: Needs,
    },
}

impl Look {
    const fn for_any(relevant: Needs) -> Self {
        Self::ForAny {
            banned: Needs::NONE,
            relevant,
        }
    }
}

/// Counts paths, within a number of steps.
struct Counter<'a> {
    reader: &'a PoolReader<'a>,
    requisites: &'a Requisites<'a>,
    /// What each list or pool of the degree can do for the others, by its place in memory.
    lists: Vec<(*const Requirement, Scope)>,
    look: Look,
    /// Whether an option may be left out, as a general-education one whose own requisites are
    /// not met is.
    is_optional: bool,
    steps: usize,
}

impl<'a> Counter<'a> {
    fn new(reader: &'a PoolReader<'a>, requisites: &'a Requisites<'a>, parts: &[Part<'_>]) -> Self {
        let mut counter = Self {
            reader,
            requisites,
            lists: Vec::new(),
            look: Look::ForAll,
            is_optional: false,
            steps: MOST_STEPS,
        };
        for part in parts {
            for list in lists_of(part.req) {
                let scope = counter.scope_of_list(list);
                counter.lists.push((std::ptr::from_ref(list), scope));
            }
        }
        counter
    }

    /// The courses a list or pool names or offers.
    fn courses_of(&self, list: &Requirement) -> Vec<String> {
        let options = match list.req_type {
            RequirementType::Select => self.reader.pool(list, f64::INFINITY).options,
            _ => entries_of(list),
        };
        let courses = options.iter().flat_map(CourseReference::courses);
        courses.map(str::to_string).collect()
    }

    /// The effect of each option of a list or pool, or of each course of a `{A, B}` in it, and
    /// whether enough of them need nothing to fill it with.
    fn alternatives_of(&self, list: &Requirement, limit: f64, keep: Keep) -> (Vec<Effect>, bool) {
        let is_pool = list.req_type == RequirementType::Select;
        let pool = is_pool.then(|| self.reader.pool(list, limit));
        let has_groups = pool
            .as_ref()
            .is_some_and(|pool| self.reader.groups(list, pool).is_some());
        let picks = pool.as_ref().map_or(0, |pool| pool.picks);
        let options = pool.map_or_else(|| entries_of(list), |pool| pool.options);
        let mut effects = Vec::new();
        let mut in_need_of_nothing = 0;
        for option in &options {
            let each = self
                .option(option, keep)
                .map(|effects| effects.0)
                .unwrap_or_default();
            in_need_of_nothing += usize::from(each.iter().any(|effect| effect.open.are_none()));
            effects.extend(each);
        }
        (
            effects,
            is_pool && !has_groups && in_need_of_nothing >= picks,
        )
    }

    /// What the courses of one list or pool can meet, and what they may need.
    fn scope_of_list(&self, list: &Requirement) -> Scope {
        let courses = self.courses_of(list).into_iter();
        courses.fold(Scope::default(), |scope, course| Scope {
            meets: scope.meets | self.requisites.meets(&course),
            asks: scope.asks | self.requisites.needs(&course).open,
        })
    }

    /// What all the lists and pools in `req` can meet and may need.
    fn scope_of(&self, req: &Requirement) -> Scope {
        let lists = lists_of(req).into_iter();
        lists.fold(Scope::default(), |scope, list| {
            scope.and(self.scope_of_list(list))
        })
    }

    /// Everything the degree offers and asks for but the lists in `req`.
    fn around(&self, req: &Requirement) -> Scope {
        let own: Vec<*const Requirement> =
            lists_of(req).into_iter().map(std::ptr::from_ref).collect();
        let others = self.lists.iter().filter(|(list, _)| !own.contains(list));
        others.fold(self.needs_of_everyone(|_| true), |scope, (_, other)| {
            scope.and(*other)
        })
    }

    /// The needs of the courses every student takes, of those that `counts`.
    fn needs_of_everyone(&self, counts: impl Fn(&str) -> bool) -> Scope {
        let courses = self.requisites.everyones().into_iter();
        let needs = courses.filter(|course| counts(course));
        Scope {
            meets: Needs::default(),
            asks: needs.fold(Needs::default(), |asks, course| {
                asks | self.requisites.needs(course).open
            }),
        }
    }

    fn spend(&mut self, steps: usize) -> Result<(), TooMany> {
        self.steps = self.steps.checked_sub(steps).ok_or(TooMany)?;
        Ok(())
    }

    /// Add `number` ways with these `effects`.
    fn add(&mut self, ways: &mut Ways, effects: Effects, number: u128) -> Result<(), TooMany> {
        if self.look != Look::ForAll {
            let known = ways.drain().flat_map(|(effects, _)| effects.0);
            let all: Vec<Effect> = known.chain(effects.0).collect();
            let merged = self.merge(all)?;
            ways.insert(merged, 1);
            return Ok(());
        }
        let sum = ways.entry(effects).or_default();
        *sum = sum.checked_add(number).ok_or(TooMany)?;
        if ways.len() > MOST_KINDS {
            return Err(TooMany);
        }
        Ok(())
    }

    /// Alternatives without those that another beats.
    fn merge(&mut self, mut effects: Vec<Effect>) -> Result<Effects, TooMany> {
        effects.sort_unstable();
        effects.dedup();
        self.spend(effects.len().saturating_mul(effects.len()) / 8)?;
        Ok(Effects::of(effects))
    }

    /// Every way of `a` with every way of `b`, for what is still to come in `scope`.
    fn join(&mut self, a: &Ways, b: &Ways, scope: Scope) -> Result<Ways, TooMany> {
        let mut joined = Ways::new();
        for (one, number) in a {
            for (other, times) in b {
                self.spend(one.0.len() * other.0.len())?;
                let pairs = one
                    .0
                    .iter()
                    .flat_map(|a| other.0.iter().map(|b| a.with(*b)));
                let left: Vec<Effect> = pairs.filter_map(|effect| effect.within(scope)).collect();
                if left.is_empty() {
                    continue;
                }
                if self.look != Look::ForAll {
                    let merged = self.merge(left)?;
                    self.add(&mut joined, merged, 1)?;
                } else {
                    let number = number.checked_mul(*times).ok_or(TooMany)?;
                    self.add(&mut joined, Effects::of(left), number)?;
                }
            }
        }
        Ok(joined)
    }

    /// `ways` for what is still to come in `scope`.
    fn narrow(&mut self, ways: &Ways, scope: Scope) -> Result<Ways, TooMany> {
        self.join(ways, &one_way(), scope)
    }

    /// The effect of taking `courses` together. `None` when they need something from outside
    /// the degree and that counts, or where only some paths are looked for, when none of those
    /// takes them.
    fn effect(&self, courses: &[&str], keep: Keep) -> Option<Effect> {
        let mut effect = Effect::default();
        for course in courses {
            effect.met = effect.met | self.requisites.meets(course);
            if self.requisites.is_everyones(course) || keep == Keep::Nothing {
                continue;
            }
            let needs = self.requisites.needs(course);
            if needs.outside && keep == Keep::All {
                return None;
            }
            effect.open = effect.open | needs.open;
        }
        effect.open = effect.open.without(effect.met);
        if let Look::ForAny { banned, relevant } = self.look {
            if !(effect.met & banned).are_none() || !effect.open.are_within(relevant) {
                return None;
            }
            effect.met = effect.met & relevant;
        }
        Some(effect)
    }

    /// The effects of one way, of which a student takes one of `each`.
    fn any_of(&self, each: impl Iterator<Item = Option<Effect>>) -> Option<Effects> {
        let unused = self.is_optional.then(Effect::default);
        let effects: Vec<Effect> = each.flatten().chain(unused).collect();
        (!effects.is_empty()).then(|| Effects::of(effects))
    }

    /// The effects of an option of a pool. `None` when it cannot be taken.
    fn option(&self, option: &CourseReference, keep: Keep) -> Option<Effects> {
        let courses = option.courses();
        if option.is_equivalent() {
            self.any_of(courses.iter().map(|course| self.effect(&[course], keep)))
        } else {
            self.any_of(std::iter::once(self.effect(&courses, keep)))
        }
    }

    /// The ways to fill `req` with at most `limit` credits, or only those that take the option
    /// in `focus`. The rest of the path has what is `around`.
    fn ways(
        &mut self,
        req: &Requirement,
        limit: f64,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        if is_open(req) {
            return Ok(one_way());
        }
        match req.req_type {
            RequirementType::All => self.list(req, keep, focus, around),
            RequirementType::Select => self.pool(req, limit, keep, focus, around),
            RequirementType::OneOf => self.paths(req, keep, focus, around),
        }
    }

    /// An `all`: every entry, and each course of a `{A, B}` as a way of its own.
    fn list(
        &mut self,
        req: &Requirement,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let whole = around.and(self.scope_of_list(req));
        let mut ways = one_way();
        for (place, entry) in entries_of(req).into_iter().enumerate() {
            let mut own = Ways::new();
            match focus {
                Some(Focus {
                    pick: Pick::Member(at, _),
                    effects,
                }) if at == place => self.add(&mut own, effects.clone(), 1)?,
                _ if entry.is_equivalent() => {
                    for course in distinct(&entry) {
                        let effect = self.effect(&[course], keep);
                        if let Some(effects) = self.any_of(std::iter::once(effect)) {
                            self.add(&mut own, effects, 1)?;
                        }
                    }
                }
                _ => {
                    let effect = self.effect(&entry.courses(), keep);
                    if let Some(effects) = self.any_of(std::iter::once(effect)) {
                        self.add(&mut own, effects, 1)?;
                    }
                }
            }
            ways = self.join(&ways, &own, whole)?;
        }
        self.narrow(&ways, around)
    }

    /// A `one_of`: the ways of each option, added up.
    fn paths(
        &mut self,
        req: &Requirement,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let options = req.options.as_deref().unwrap_or_default();
        if options.is_empty() {
            return Ok(one_way());
        }
        if let Some(Focus {
            pick: Pick::Path(_),
            effects,
        }) = focus
        {
            return self.narrow(&Ways::from([(effects.clone(), 1)]), around);
        }
        let mut all = Ways::new();
        for option in options {
            for (effects, number) in self.path(option, keep, around)? {
                self.add(&mut all, effects, number)?;
            }
        }
        Ok(all)
    }

    /// The ways to fill everything in one option of a `one_of`.
    fn path(
        &mut self,
        option: &RequirementOption,
        keep: Keep,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let nested = &option.requirements;
        let scopes: Vec<Scope> = nested.iter().map(|req| self.scope_of(req)).collect();
        let with = |scopes: &[Scope]| scopes.iter().fold(around, |all, scope| all.and(*scope));
        let mut ways = one_way();
        for (place, req) in nested.iter().enumerate() {
            let others = [&scopes[..place], &scopes[place + 1..]].concat();
            let own = self.ways(req, f64::INFINITY, keep, None, with(&others))?;
            ways = self.join(&ways, &own, with(&scopes[place + 1..]))?;
        }
        self.narrow(&ways, around)
    }

    /// A `select`: the sets of its options. One that has too few is one way, which takes them
    /// all.
    fn pool(
        &mut self,
        req: &Requirement,
        limit: f64,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let pool = self.reader.pool(req, limit);
        let focus = match focus {
            Some(Focus {
                pick: Pick::Option(option),
                effects,
            }) => Some((option, effects)),
            _ => None,
        };
        if let Some(groups) = self.reader.groups(req, &pool) {
            if groups.can_be_filled(pool.picks) {
                return self.groups(&groups, pool.picks, keep, focus, around);
            }
            let grouped = groups.options.iter().flatten();
            let every: Vec<&CourseReference> = grouped.chain(&groups.others).collect();
            return self.sets(&every, every.len(), keep, focus, around);
        }
        let options: Vec<&CourseReference> = pool.options.iter().collect();
        self.sets(&options, pool.picks.min(options.len()), keep, focus, around)
    }

    /// The sets of `picks` options.
    fn sets(
        &mut self,
        options: &[&CourseReference],
        picks: usize,
        keep: Keep,
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let by_number = self.sets_by_number(options, picks, picks, keep, focus, around)?;
        Ok(by_number.into_iter().nth(picks).unwrap_or_default())
    }

    /// The sets of 0, 1, 2 and up to `most` options, of which only those of at least `least`
    /// are sure to be there. With a `focus`, the sets that hold it.
    fn sets_by_number(
        &mut self,
        options: &[&CourseReference],
        least: usize,
        most: usize,
        keep: Keep,
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
    ) -> Result<Vec<Ways>, TooMany> {
        let Some((option, effects)) = focus else {
            return self.plain_sets(options, least, most, keep, around);
        };
        let (Some(place), Some(others_taken)) = (
            options.iter().position(|other| *other == option),
            most.checked_sub(1),
        ) else {
            return Ok(vec![Ways::new(); most + 1]);
        };
        let others = [&options[..place], &options[place + 1..]].concat();
        let scope = around.and(Scope::of([effects]));
        let least = least.saturating_sub(1);
        let sets = self.plain_sets(&others, least, others_taken, keep, scope)?;
        let own = Ways::from([(effects.clone(), 1)]);
        let mut with_it = vec![Ways::new()];
        for ways in &sets {
            with_it.push(self.join(ways, &own, around)?);
        }
        Ok(with_it)
    }

    /// [`Self::sets_by_number`] without a focus. Options with the same effect are counted
    /// together, and those that others in the pool need come first: a set without them is
    /// then dropped as soon as one that needs them is added.
    fn plain_sets(
        &mut self,
        options: &[&CourseReference],
        least: usize,
        most: usize,
        keep: Keep,
        around: Scope,
    ) -> Result<Vec<Ways>, TooMany> {
        let mut alike: HashMap<Effects, usize> = HashMap::new();
        for effects in options.iter().filter_map(|o| self.option(o, keep)) {
            *alike.entry(effects).or_default() += 1;
        }
        let kinds = self.in_order_of_need(alike, around)?;
        // What is still to come from each kind on, that one included, and how many options.
        let mut to_come = vec![(around, 0)];
        for (effects, number) in kinds.iter().rev() {
            let (scope, options) = to_come[to_come.len() - 1];
            to_come.push((scope.and(Scope::of([effects])), options + number));
        }
        to_come.reverse();

        let mut sets = vec![Ways::new(); most + 1];
        sets[0] = one_way();
        for (place, (effects, number)) in kinds.iter().enumerate() {
            let (with_these, (after, options)) = (to_come[place].0, to_come[place + 1]);
            let own = Ways::from([(effects.clone(), 1)]);
            self.spend(most)?;
            let mut next = vec![Ways::new(); most + 1];
            for (taken, before) in sets.into_iter().enumerate() {
                let mut ways = before;
                for more in 0..=(*number).min(most - taken) {
                    if ways.is_empty() {
                        break;
                    }
                    if more > 0 {
                        ways = self.join(&ways, &own, with_these)?;
                    }
                    if taken + more + options >= least {
                        let choices = if self.look != Look::ForAll {
                            1
                        } else {
                            binomial(*number, more).ok_or(TooMany)?
                        };
                        for (effects, ways) in self.narrow(&ways, after)? {
                            let ways = ways.checked_mul(choices).ok_or(TooMany)?;
                            self.add(&mut next[taken + more], effects, ways)?;
                        }
                    }
                }
            }
            sets = next;
        }
        Ok(sets)
    }

    /// Kinds of options with those that others need before them, and those nothing needs last.
    fn in_order_of_need(
        &mut self,
        alike: HashMap<Effects, usize>,
        around: Scope,
    ) -> Result<Vec<(Effects, usize)>, TooMany> {
        let mut left: Vec<(Effects, usize)> = alike.into_iter().collect();
        left.sort_unstable_by(|(a, _), (b, _)| a.0.cmp(&b.0));
        let asks = around
            .and(Scope::of(left.iter().map(|(effects, _)| effects)))
            .asks;
        let is_useful =
            |(effects, _): &(Effects, usize)| !(Scope::of([effects]).meets & asks).are_none();
        let (mut left, useless): (Vec<_>, Vec<_>) = left.into_iter().partition(is_useful);
        let mut ordered = Vec::new();
        while !left.is_empty() {
            self.spend(left.len())?;
            let meets = Scope::of(left.iter().map(|(effects, _)| effects)).meets;
            let is_ready =
                |(effects, _): &(Effects, usize)| (Scope::of([effects]).asks & meets).are_none();
            let (ready, waiting): (Vec<_>, Vec<_>) = left.into_iter().partition(is_ready);
            // Courses that need one another are never ready.
            let is_circle = ready.is_empty();
            ordered.extend(ready);
            left = if is_circle {
                ordered.extend(waiting);
                Vec::new()
            } else {
                waiting
            };
        }
        ordered.extend(useless);
        Ok(ordered)
    }

    /// The sets of `picks` options with enough from enough groups.
    fn groups(
        &mut self,
        groups: &Groups,
        picks: usize,
        keep: Keep,
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let lists: Vec<(Vec<&CourseReference>, bool)> = groups
            .options
            .iter()
            .map(|options| (options.iter().collect(), true))
            .chain([(groups.others.iter().collect(), false)])
            .collect();
        let options = lists.iter().flat_map(|(options, _)| options);
        let effects: Vec<Effects> = options
            .filter_map(|option| self.option(option, Keep::WithinDegree))
            .chain(focus.map(|(_, effects)| effects.clone()))
            .collect();
        let whole = around.and(Scope::of(&effects));
        // An option can be in more than one group, and be taken for any of them.
        let places: Vec<Option<usize>> = match focus {
            None => vec![None],
            Some((option, _)) => (0..lists.len())
                .filter(|&place| lists[place].0.contains(&option))
                .map(Some)
                .collect(),
        };
        let mut all = Ways::new();
        for at in places {
            // The ways to have done with so many groups and taken so many options. In order,
            // since what it takes to merge ways depends on it.
            let mut ways = BTreeMap::from([((0, 0), one_way())]);
            for (place, (options, is_group)) in lists.iter().enumerate() {
                let most = options.len().min(picks);
                let focus = focus.filter(|_| at == Some(place));
                let own = self.sets_by_number(options, 0, most, keep, focus, whole)?;
                let mut next: BTreeMap<(usize, usize), Ways> = BTreeMap::new();
                for ((done, taken), before) in ways {
                    for (more, own) in own.iter().enumerate().take(picks - taken + 1) {
                        let is_done = *is_group && more >= groups.per_group;
                        let done = groups.required.min(done + usize::from(is_done));
                        for (effects, number) in self.join(&before, own, whole)? {
                            let slot = next.entry((done, taken + more)).or_default();
                            self.add(slot, effects, number)?;
                        }
                    }
                }
                ways = next;
            }
            let found = ways.remove(&(groups.required, picks)).unwrap_or_default();
            for (effects, number) in self.narrow(&found, around)? {
                self.add(&mut all, effects, number)?;
            }
        }
        Ok(all)
    }
}

/// The lists and pools in `req`: itself, or those in the options of a `one_of`.
fn lists_of(req: &Requirement) -> Vec<&Requirement> {
    if req.req_type != RequirementType::OneOf {
        return if is_open(req) { Vec::new() } else { vec![req] };
    }
    let options = req.options.iter().flatten();
    options
        .flat_map(|option| option.requirements.iter().flat_map(lists_of))
        .collect()
}

/// The entries of an `all`, one written twice being one.
fn entries_of(req: &Requirement) -> Vec<CourseReference> {
    let mut seen = std::collections::HashSet::new();
    let entries = req.courses.iter().flatten();
    entries
        .filter_map(|entry| CourseReference::parse(entry).ok())
        .filter(|entry| seen.insert(entry.clone()))
        .collect()
}

/// The courses of an entry, each once, in name order.
fn distinct(entry: &CourseReference) -> Vec<&str> {
    let mut courses = entry.courses();
    courses.sort_unstable();
    courses.dedup();
    courses
}

/// The ways to take `picks` of `options`. `None` when they are too many for a number.
fn binomial(options: usize, picks: usize) -> Option<u128> {
    let mut ways = 1_u128;
    for i in 0..picks.min(options - picks) {
        ways = ways.checked_mul((options - i) as u128)? / (i as u128 + 1);
    }
    Some(ways)
}

/// How a number of ways was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceMethod {
    /// Every path was counted.
    Exact,
    /// Estimated from random paths, for a major too large to count.
    Sampled,
}

/// Whether an option of the major can be taken without a course outside the major's plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Works {
    /// Whatever else is chosen.
    Every,
    /// With some of the other choices.
    Some,
    /// With none of them.
    No,
}

/// The options of one requirement of the major by whether they work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsableOptions {
    /// The requirement's id.
    pub id: String,
    /// Its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many options work whatever else is chosen.
    pub every: usize,
    /// How many work with some of the other choices.
    pub some: usize,
    /// How many work with none of them.
    pub no: usize,
    /// Each option that does not always work, and why.
    pub limited: Vec<LimitedOption>,
}

/// An option that does not work whatever else is chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LimitedOption {
    /// The option as the requirement writes it, or the name of a path.
    pub option: String,
    /// `some` or `no`.
    pub works: Works,
    /// What it needs that not every student takes, such as `MATH256 | MATH261`. `None` for a
    /// path with choices of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// Whether some of that is not offered anywhere in the degree. An option that works with
    /// no other choice and needs nothing from outside competes with what it needs for the
    /// same pick.
    pub outside_degree: bool,
}

/// Needs that no way to fill the major meets, so that every student pays for them. They are
/// set aside in the count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetAside {
    /// The course every student takes, or the id of the requirement, whose needs they are.
    pub of: String,
    /// What is needed.
    pub needs: Vec<String>,
    /// Whether all of it is from outside the degree. Otherwise the degree offers it, but not
    /// together with the rest.
    pub outside_degree: bool,
}

/// The ways to fill a major that have every requisite in them.
#[derive(Debug, Clone, Default)]
pub(super) struct EffectiveChoice {
    /// The base-2 logarithm of their number, and how it was found.
    pub bits: Option<(f64, ChoiceMethod)>,
    /// The 95% margin of an estimate, in bits.
    pub error_bits: Option<f64>,
    pub set_aside: Vec<SetAside>,
    pub options: Vec<UsableOptions>,
}

/// Which needs are counted: all but those set aside.
#[derive(Debug, Clone)]
struct Kept<'a> {
    /// For each requirement of the major.
    requirements: Vec<Keep>,
    /// The courses every student takes whose needs are set aside.
    without: Vec<&'a str>,
}

/// A major, as its requirements and what the rest of the degree can do for them.
struct Major<'a> {
    counter: Counter<'a>,
    parts: Vec<&'a Part<'a>>,
    /// The degree's other requirements.
    others: Vec<&'a Part<'a>>,
    /// The ways to fill each requirement, once worked out, or that they are too many.
    ways: HashMap<(usize, Keep, Look), Result<Ways, TooMany>>,
    /// What one selection of the other requirements can do.
    by_others: HashMap<Look, Effects>,
}

impl<'a> Major<'a> {
    /// The ways to fill requirement `place`, worked out the first time.
    fn ways(&mut self, place: usize, keep: Keep, look: Look) -> Result<&Ways, TooMany> {
        let part = self.parts[place];
        let counter = &mut self.counter;
        let known = self.ways.entry((place, keep, look)).or_insert_with(|| {
            let around = counter.around(part.req);
            counter.look = look;
            counter.ways(part.req, part.limit, keep, None, around)
        });
        known.as_ref().map_err(|too_many| *too_many)
    }

    /// What the other requirements can do, worked out the first time. An option there is of use when its own needs are met, whatever else is chosen.
    fn others(&mut self, look: Look) -> Result<Effects, TooMany> {
        let look = match look {
            Look::ForAll => Look::for_any(Needs::ALL),
            look => look,
        };
        if let Some(known) = self.by_others.get(&look) {
            return Ok(known.clone());
        }
        self.counter.look = look;
        self.counter.is_optional = true;
        let found = self.what_others_do();
        self.counter.is_optional = false;
        let found = found?;
        self.by_others.insert(look, found.clone());
        Ok(found)
    }

    /// The needs that can matter to whether there is a complete path, where something in it
    /// needs `asked`.
    ///
    /// A pool that has enough options that need nothing can always be filled with those. One
    /// with needs is worth taking there only when it meets a need that matters, and then what
    /// it needs matters too. So the needs that matter are those of what every path takes, and
    /// of what meets one that matters.
    fn relevant(&mut self, kept: &Kept<'_>, asked: Needs) -> Result<Needs, TooMany> {
        self.counter.look = Look::for_any(Needs::ALL);
        let everyones = self
            .counter
            .needs_of_everyone(|course| !kept.without.contains(&course));
        let mut relevant = asked | everyones.asks;
        let mut offered: Vec<Effect> = Vec::new();
        for (part, &keep) in self.parts.iter().zip(&kept.requirements) {
            for list in lists_of(part.req) {
                let limit = if std::ptr::eq(list, part.req) {
                    part.limit
                } else {
                    f64::INFINITY
                };
                let (effects, has_enough) = self.counter.alternatives_of(list, limit, keep);
                if !has_enough {
                    relevant = effects
                        .iter()
                        .fold(relevant, |all, effect| all | effect.open);
                }
                offered.extend(effects);
            }
        }
        for list in self.others.iter().flat_map(|part| lists_of(part.req)) {
            offered.extend(
                self.counter
                    .alternatives_of(list, f64::INFINITY, Keep::All)
                    .0,
            );
        }
        loop {
            self.counter.spend(offered.len())?;
            let before = relevant;
            offered.retain(|effect| {
                let matters = !(effect.met & relevant).are_none();
                if matters {
                    relevant = relevant | effect.open;
                }
                !matters
            });
            if relevant == before {
                return Ok(relevant);
            }
        }
    }

    fn what_others_do(&mut self) -> Result<Effects, TooMany> {
        let own = self
            .parts
            .iter()
            .map(|part| self.counter.scope_of(part.req));
        let major = own.fold(self.counter.needs_of_everyone(|_| true), Scope::and);
        let mut to_come: Vec<Scope> = vec![major];
        for part in self.others.iter().skip(1).rev() {
            to_come.push(to_come[to_come.len() - 1].and(self.counter.scope_of(part.req)));
        }
        let mut together = one_way();
        for part in &self.others {
            let around = self.counter.around(part.req);
            let ways = self
                .counter
                .ways(part.req, part.limit, Keep::All, None, around)?;
            let scope = to_come.pop().unwrap_or(major);
            together = self.counter.join(&together, &ways, scope)?;
        }
        Ok(together.into_keys().next().unwrap_or_else(Effects::none))
    }

    /// The ways to fill every requirement but `but`, for what that one can meet and ask for,
    /// or for nothing more.
    fn together(
        &mut self,
        kept: &Kept<'_>,
        but: Option<usize>,
        look: Look,
    ) -> Result<Ways, TooMany> {
        let places = (0..self.parts.len()).filter(|&i| Some(i) != but);
        let others = self.others(look)?;
        let mut each: Vec<Ways> = Vec::new();
        for place in places {
            each.push(self.ways(place, kept.requirements[place], look)?.clone());
        }
        each.sort_by_key(Ways::len);
        let last = but.map_or_else(Scope::default, |place| {
            self.counter.scope_of(self.parts[place].req)
        });
        // What is still to come after each requirement.
        let mut to_come = vec![last.and(Scope::of([&others]))];
        for ways in each.iter().skip(1).rev() {
            to_come.push(to_come[to_come.len() - 1].and(Scope::of(ways.keys())));
        }
        let start = self
            .counter
            .needs_of_everyone(|course| !kept.without.contains(&course));
        let start = Effect {
            met: Needs::default(),
            open: start.asks,
        };
        self.counter.look = look;
        let mut ways = Ways::from([(Effects(vec![start]), 1)]);
        for own in &each {
            let scope = to_come.pop().unwrap_or(last);
            ways = self.counter.join(&ways, own, scope)?;
        }
        self.counter.join(&ways, &Ways::from([(others, 1)]), last)
    }

    /// The number of complete paths.
    fn count(&mut self, kept: &Kept<'_>) -> Result<u128, TooMany> {
        let ways = self.together(kept, None, Look::ForAll)?;
        let mut numbers = ways.values();
        numbers
            .try_fold(0_u128, |sum, n| sum.checked_add(*n))
            .ok_or(TooMany)
    }

    /// Whether there is a complete path.
    fn is_possible(&mut self, kept: &Kept<'_>) -> Result<bool, TooMany> {
        let relevant = self.relevant(kept, Needs::NONE)?;
        let ways = self.together(kept, None, Look::for_any(relevant))?;
        Ok(!ways.is_empty())
    }

    /// The needs to count, which are all of them where some path is complete. Else needs are
    /// set aside, as few as possible: those of each course every student takes and of each
    /// requirement are counted again in turn, as far as that leaves a complete path.
    fn what_to_keep(&mut self) -> Result<Kept<'a>, TooMany> {
        // Where every way to fill a requirement needs something from outside the degree, or
        // that nothing else can meet, there is no path with all its needs.
        let mut most = Kept {
            requirements: vec![Keep::All; self.parts.len()],
            without: Vec::new(),
        };
        for place in 0..self.parts.len() {
            for keep in LEVELS {
                most.requirements[place] = keep;
                let look = Look::for_any(self.relevant(&most, Needs::NONE)?);
                if keep == Keep::Nothing || !self.ways(place, keep, look)?.is_empty() {
                    break;
                }
            }
        }
        if self.is_possible(&most)? {
            return Ok(most);
        }
        let requisites = self.counter.requisites;
        let everyones = requisites.everyones().into_iter();
        let with_needs: Vec<&'a str> = everyones
            .filter(|course| !requisites.needs(course).open.are_none())
            .collect();
        let mut kept = Kept {
            requirements: vec![Keep::Nothing; self.parts.len()],
            without: with_needs.clone(),
        };
        for course in with_needs {
            let without = kept.without.clone();
            kept.without.retain(|other| *other != course);
            if !self.is_possible(&kept)? {
                kept.without = without;
            }
        }
        for (place, most) in most.requirements.into_iter().enumerate() {
            for keep in LEVELS.into_iter().skip_while(|&keep| keep != most) {
                kept.requirements[place] = keep;
                if keep == Keep::Nothing || self.is_possible(&kept)? {
                    break;
                }
            }
        }
        Ok(kept)
    }

    /// Estimate the complete paths from random ones: their base-2 logarithm and its 95%
    /// margin. Each requirement is filled in one of the ways that something in the degree can
    /// complete, so that enough of them are.
    fn estimate(&mut self, kept: &Kept<'_>) -> Result<Option<(f64, f64)>, TooMany> {
        let mut bits = 0.0;
        let mut sources = Vec::new();
        for (place, &keep) in kept.requirements.iter().enumerate() {
            self.counter.steps = MOST_STEPS;
            let source = match self.ways(place, keep, Look::ForAll) {
                Ok(ways) => Source::from_ways(ways)?,
                Err(TooMany) => match self.usable_options(place, keep) {
                    Some(source) => source,
                    None => return Ok(None),
                },
            };
            bits += source.bits();
            sources.push(source);
        }
        let others = self.others(Look::ForAll)?;
        let start = self
            .counter
            .needs_of_everyone(|course| !kept.without.contains(&course));
        let start = Effects(vec![Effect {
            met: Needs::default(),
            open: start.asks,
        }]);
        let mut random = Rng::with_seed(SEED);
        let mut hits = 0_u32;
        for _ in 0..DRAWS {
            let mut path = start.clone();
            for source in &sources {
                source.draw(&mut random, |effects| path = path.with(effects));
            }
            hits += u32::from(path.with(&others).0.iter().any(|end| end.open.are_none()));
        }
        if hits < FEWEST_HITS {
            return Ok(None);
        }
        let share = f64::from(hits) / f64::from(DRAWS);
        let deviation = ((1.0 - share) / f64::from(hits)).sqrt();
        let margin = 1.96 * deviation / std::f64::consts::LN_2;
        Ok(Some((bits + share.log2(), margin)))
    }

    /// The options of a pool whose sets are too many to tell apart, without those that nothing
    /// in the degree can complete. `None` for another kind of requirement.
    fn usable_options(&mut self, place: usize, keep: Keep) -> Option<Source> {
        let part = self.parts[place];
        if part.req.req_type != RequirementType::Select {
            return None;
        }
        let reader = self.counter.reader;
        let pool = reader.pool(part.req, part.limit);
        if reader.groups(part.req, &pool).is_some() {
            return None;
        }
        let whole = self.counter.around(part.req);
        let whole = whole.and(self.counter.scope_of_list(part.req));
        self.counter.look = Look::ForAll;
        let options = pool.options.iter();
        let effects = options.filter_map(|option| self.counter.option(option, keep));
        let usable: Vec<Effects> = effects
            .filter(|effects| effects.0.iter().any(|e| e.within(whole).is_some()))
            .collect();
        (usable.len() >= pool.picks).then_some(Source::Options(usable, pool.picks))
    }
}

/// Where a random way to fill a requirement comes from.
enum Source {
    /// Its ways by kind, with how many there are up to each.
    Ways(Vec<Effects>, Vec<u128>),
    /// So many of these options.
    Options(Vec<Effects>, usize),
}

impl Source {
    fn from_ways(ways: &Ways) -> Result<Self, TooMany> {
        let mut sorted: Vec<(&Effects, &u128)> = ways.iter().collect();
        sorted.sort_unstable_by(|(a, _), (b, _)| a.0.cmp(&b.0));
        let mut total = 0_u128;
        let mut up_to = Vec::with_capacity(sorted.len());
        for (_, number) in &sorted {
            total = total.checked_add(**number).ok_or(TooMany)?;
            up_to.push(total);
        }
        let effects = sorted.into_iter().map(|(effects, _)| effects.clone());
        Ok(Self::Ways(effects.collect(), up_to))
    }

    /// The base-2 logarithm of how many ways there are to draw.
    fn bits(&self) -> f64 {
        match self {
            Self::Ways(_, up_to) => bits_of(up_to.last().copied().unwrap_or_default()),
            Self::Options(options, picks) => super::choice::bits_of_picks(options.len(), *picks),
        }
    }

    /// Draw one way, and give the effects of all that is in it to `take`.
    fn draw(&self, random: &mut Rng, mut take: impl FnMut(&Effects)) {
        match self {
            Self::Ways(effects, up_to) => {
                let drawn = random.u128(0..up_to.last().copied().unwrap_or(1));
                take(&effects[up_to.partition_point(|&sum| sum <= drawn)]);
            }
            Self::Options(options, picks) => {
                random
                    .choose_multiple(options, *picks)
                    .into_iter()
                    .for_each(take);
            }
        }
    }
}

/// Count the ways to fill the major that have every requisite in them.
pub(super) fn of(
    reader: &PoolReader<'_>,
    requisites: &Requisites<'_>,
    all: &[Part<'_>],
    is_major: impl Fn(&Requirement) -> bool,
) -> EffectiveChoice {
    let (parts, others): (Vec<&Part>, Vec<&Part>) = all.iter().partition(|part| is_major(part.req));
    let mut found = EffectiveChoice::default();
    if parts.is_empty() {
        return found;
    }
    let mut major = Major {
        counter: Counter::new(reader, requisites, all),
        parts,
        others,
        ways: HashMap::new(),
        by_others: HashMap::new(),
    };
    let Ok(kept) = major.what_to_keep() else {
        return found;
    };
    major.counter.steps = MOST_STEPS;
    if let Ok(ways) = major.count(&kept) {
        found.bits = Some((bits_of(ways), ChoiceMethod::Exact));
    } else if let Ok(Some((bits, margin))) = major.estimate(&kept) {
        found.bits = Some((bits, ChoiceMethod::Sampled));
        found.error_bits = Some(margin);
    }
    found.set_aside = major.set_aside(&kept);
    major.counter.steps = MOST_STEPS;
    found.options = major.options(&kept);
    found
}

impl Major<'_> {
    /// The needs that no path meets, by whose they are.
    fn set_aside(&self, kept: &Kept<'_>) -> Vec<SetAside> {
        let requisites = self.counter.requisites;
        let mut found = Vec::new();
        for course in requisites.everyones() {
            let needed = requisites.what_is_needed(&[course]).into_iter();
            let (mut offered, outside): (Vec<PrereqExpr>, Vec<PrereqExpr>) =
                needed.partition(|need| requisites.can_be_met(need));
            if !kept.without.contains(&course) {
                offered.clear();
            }
            for (needs, outside_degree) in [(outside, true), (offered, false)] {
                if !needs.is_empty() {
                    found.push(SetAside {
                        of: course.to_string(),
                        needs: needs.iter().map(PrereqExpr::to_expression_string).collect(),
                        outside_degree,
                    });
                }
            }
        }
        for (part, keep) in self.parts.iter().zip(&kept.requirements) {
            if *keep != Keep::All {
                let outside_degree = *keep == Keep::WithinDegree;
                found.push(SetAside {
                    of: part.id.to_string(),
                    needs: self.needs_within(part.req, outside_degree),
                    outside_degree,
                });
            }
        }
        found
    }

    /// What the courses in `req` need, or only what comes from outside the degree.
    fn needs_within(&self, req: &Requirement, only_outside: bool) -> Vec<String> {
        let requisites = self.counter.requisites;
        let lists = lists_of(req).into_iter();
        let mut found: Vec<String> = Vec::new();
        for course in lists.flat_map(|list| self.counter.courses_of(list)) {
            if requisites.is_everyones(&course) {
                continue;
            }
            for need in requisites.what_is_needed(&[course.as_str()]) {
                let text = need.to_expression_string();
                if !(only_outside && requisites.can_be_met(&need)) && !found.contains(&text) {
                    found.push(text);
                }
            }
        }
        found
    }

    /// The options of each requirement that leaves a choice, by whether they work. Left out
    /// from where it would take too many steps.
    fn options(&mut self, kept: &Kept<'_>) -> Vec<UsableOptions> {
        let mut found = Vec::new();
        for place in 0..self.parts.len() {
            let part = self.parts[place];
            let reader = self.counter.reader;
            if super::choice::of_requirement(reader, part.req, part.limit).bits > 0.0 {
                let Ok(options) = self.options_of(place, kept) else {
                    break;
                };
                found.push(options);
            }
        }
        found
    }

    fn options_of(&mut self, place: usize, kept: &Kept<'_>) -> Result<UsableOptions, TooMany> {
        let part = self.parts[place];
        let mut found = UsableOptions {
            id: part.id.to_string(),
            name: part.req.name.clone(),
            every: 0,
            some: 0,
            no: 0,
            limited: Vec::new(),
        };
        let pool = match part.req.req_type {
            RequirementType::Select => self.counter.reader.pool(part.req, part.limit).options,
            _ => entries_of(part.req),
        };
        // The rest of a path, by what it is looked for.
        let mut rests: HashMap<Look, Ways> = HashMap::new();
        // Options that do the same for the rest work alike, where they have the same place.
        let mut known: HashMap<(usize, Option<Effects>), Works> = HashMap::new();
        let has_groups = part
            .req
            .from
            .as_ref()
            .is_some_and(|from| from.groups.is_some());
        for (place_in_pool, choice) in choices_of(part.req, &pool).into_iter().enumerate() {
            let effects = self.effects_of(place, kept, choice.pick)?;
            let same_place = match choice.pick {
                Pick::Member(entry, _) => entry,
                _ if has_groups => place_in_pool,
                _ => 0,
            };
            let key = (same_place, effects);
            let works = match (known.get(&key), &key.1) {
                (Some(works), _) => *works,
                (None, None) => Works::No,
                (None, Some(effects)) => {
                    self.works(place, kept, choice.pick, effects, &mut rests)?
                }
            };
            known.insert(key, works);
            match works {
                Works::Every => found.every += 1,
                Works::Some => found.some += 1,
                Works::No => found.no += 1,
            }
            if works != Works::Every {
                found.limited.push(self.limited(&choice, works));
            }
        }
        Ok(found)
    }

    /// What taking one option does: the best of the ways to fill it. `None` when there is none
    /// without a course from outside the degree.
    fn effects_of(
        &mut self,
        place: usize,
        kept: &Kept<'_>,
        pick: Pick<'_>,
    ) -> Result<Option<Effects>, TooMany> {
        let keep = kept.requirements[place];
        self.counter.look = Look::for_any(Needs::ALL);
        Ok(match pick {
            Pick::Option(option) => self.counter.option(option, keep),
            Pick::Member(_, course) => {
                let effect = self.counter.effect(&[course], keep);
                effect.map(|effect| Effects(vec![effect]))
            }
            Pick::Path(path) => {
                let req = self.parts[place].req;
                self.counter.look = Look::for_any(self.relevant(kept, Needs::NONE)?);
                let around = self.counter.around(req);
                let option = req.options.iter().flatten().nth(path);
                let ways = option.map(|option| self.counter.path(option, keep, around));
                ways.transpose()?.and_then(|ways| ways.into_keys().next())
            }
        })
    }

    /// Whether an option works: with none of the other choices, when no complete path has it;
    /// whatever else is chosen, when the rest cannot be chosen without what it needs.
    fn works(
        &mut self,
        place: usize,
        kept: &Kept<'_>,
        pick: Pick<'_>,
        effects: &Effects,
        rests: &mut HashMap<Look, Ways>,
    ) -> Result<Works, TooMany> {
        if !self.is_possible_with(place, kept, Focus { pick, effects }, rests)? {
            return Ok(Works::No);
        }
        // It fails when each of its alternatives lacks something.
        let mut lacking: BTreeSet<Needs> = BTreeSet::from([Needs::NONE]);
        for effect in &effects.0 {
            let mut each = BTreeSet::new();
            for so_far in lacking {
                if (so_far & effect.open).are_none() {
                    each.extend(effect.open.each().map(|need| so_far | need));
                } else {
                    each.insert(so_far);
                }
            }
            self.counter.spend(each.len())?;
            lacking = each;
        }
        for needs in lacking {
            if self.can_do_without(needs, place, pick)? {
                return Ok(Works::Some);
            }
        }
        Ok(Works::Every)
    }

    /// Whether there is a complete path that takes the option in `focus` for requirement
    /// `place`.
    fn is_possible_with(
        &mut self,
        place: usize,
        kept: &Kept<'_>,
        focus: Focus<'_>,
        rests: &mut HashMap<Look, Ways>,
    ) -> Result<bool, TooMany> {
        let asked = Scope::of([focus.effects]).asks;
        let look = Look::for_any(self.relevant(kept, asked)?);
        if !rests.contains_key(&look) {
            let rest = self.together(kept, Some(place), look)?;
            rests.insert(look, rest);
        }
        let part = self.parts[place];
        let around = self.counter.around(part.req);
        let keep = kept.requirements[place];
        self.counter.look = look;
        let own = (self.counter).ways(part.req, part.limit, keep, Some(focus), around)?;
        let joined = (self.counter).join(&rests[&look], &own, Scope::default())?;
        Ok(!joined.is_empty())
    }

    /// Whether every requirement can be filled without a course that meets a `banned` need,
    /// taking the option `pick` for requirement `place`. Whether those courses have their own
    /// requisites does not matter: it is what a student could choose.
    fn can_do_without(
        &mut self,
        banned: Needs,
        place: usize,
        pick: Pick<'_>,
    ) -> Result<bool, TooMany> {
        // Only whether there is a way counts, and not what it does.
        let look = Look::ForAny {
            banned,
            relevant: Needs::NONE,
        };
        let effects = &Effects::none();
        for other in 0..self.parts.len() {
            let is_none = if other == place {
                let part = self.parts[place];
                let (focus, around) = (Focus { pick, effects }, Scope::default());
                self.counter.look = look;
                let ways = &mut self.counter;
                ways.ways(part.req, part.limit, Keep::Nothing, Some(focus), around)?
                    .is_empty()
            } else {
                self.ways(other, Keep::Nothing, look)?.is_empty()
            };
            if is_none {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Why an option does not always work.
    fn limited(&self, choice: &Choice<'_>, works: Works) -> LimitedOption {
        let requisites = self.counter.requisites;
        // Of alternatives a student takes one, so what each needs is an alternative too.
        let each: Vec<Vec<PrereqExpr>> = choice
            .taken
            .iter()
            .map(|courses| requisites.what_is_needed(courses))
            .collect();
        let is_outside = |needs: &Vec<PrereqExpr>| !needs.iter().all(|n| requisites.can_be_met(n));
        let outside_degree = !each.is_empty() && each.iter().all(is_outside);
        let needs: Vec<PrereqExpr> = each
            .into_iter()
            .filter(|needs| !needs.is_empty())
            .map(|needs| joined(needs, PrereqExpr::All))
            .collect();
        LimitedOption {
            option: choice.text.clone(),
            works,
            needs: (!needs.is_empty())
                .then(|| joined(needs, PrereqExpr::Any).to_expression_string()),
            outside_degree,
        }
    }
}

/// One of the options a requirement leaves a student to choose from, to report.
struct Choice<'a> {
    pick: Pick<'a>,
    text: String,
    /// The courses it takes, for each of its alternatives. None for a path of a `one_of` with
    /// choices of its own.
    taken: Vec<Vec<&'a str>>,
}

/// The options of a requirement: those of its `pool`, the courses of each `{A, B}` in a list,
/// or the paths of a `one_of`.
fn choices_of<'a>(req: &'a Requirement, pool: &'a [CourseReference]) -> Vec<Choice<'a>> {
    match req.req_type {
        RequirementType::Select => pool
            .iter()
            .map(|option| Choice {
                pick: Pick::Option(option),
                text: as_written(option),
                taken: if option.is_equivalent() {
                    let courses = option.courses().into_iter();
                    courses.map(|course| vec![course]).collect()
                } else {
                    vec![option.courses()]
                },
            })
            .collect(),
        RequirementType::All => pool
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_equivalent() && distinct(entry).len() > 1)
            .flat_map(|(place, entry)| {
                distinct(entry).into_iter().map(move |course| Choice {
                    pick: Pick::Member(place, course),
                    text: course.to_string(),
                    taken: vec![vec![course]],
                })
            })
            .collect(),
        RequirementType::OneOf => req
            .options
            .iter()
            .flatten()
            .enumerate()
            .map(|(place, option)| Choice {
                pick: Pick::Path(place),
                text: option.name.clone(),
                taken: named_only(&option.requirements).into_iter().collect(),
            })
            .collect(),
    }
}

/// The courses of `requirements` when they name them all and leave nothing to choose.
fn named_only(requirements: &[Requirement]) -> Option<Vec<&str>> {
    let mut courses = Vec::new();
    for req in requirements {
        if req.req_type != RequirementType::All {
            return None;
        }
        for entry in req.courses.iter().flatten() {
            if entry.trim_start().starts_with(['{', '[']) {
                return None;
            }
            courses.push(entry.trim());
        }
    }
    Some(courses)
}

/// An option as a requirement writes it.
fn as_written(option: &CourseReference) -> String {
    let courses = option.courses().join(", ");
    match option {
        CourseReference::Single(_) => courses,
        CourseReference::Bundle(_) => format!("[{courses}]"),
        CourseReference::Equivalent(_) => format!("{{{courses}}}"),
    }
}

/// The base-2 logarithm of a number of ways.
fn bits_of(ways: u128) -> f64 {
    // A logarithm needs no more digits than an f64 has.
    #[allow(clippy::cast_precision_loss)]
    let ways = ways as f64;
    ways.log2()
}
