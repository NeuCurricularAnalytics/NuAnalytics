//! The ways to fill one requirement, by what they do for the rest of a path.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use super::credits::Part;
use super::effects::{one_way, Effect, Effects, Scope, Ways};
use super::pool::{is_open, Groups, PoolReader};
use super::requisites::{Needs, Requisites};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementOption, RequirementType};

/// The steps each part of the work may take: a count takes about a second for so many. All but
/// a few of the largest majors need far fewer.
pub(super) const MOST_STEPS: usize = 10_000_000;

/// The most kinds of ways kept apart at once, which bounds the memory.
const MOST_KINDS: usize = 50_000;

/// The most alternatives compared at once, for the same reason.
const MOST_ALTERNATIVES: usize = 500_000;

/// The count would take more steps than it may, or is too large for a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooMany;

/// Which needs of some courses count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Keep {
    All,
    /// All but those that only a course from outside the degree meets.
    WithinDegree,
    Nothing,
}

/// The needs to keep, the most first.
pub(super) const LEVELS: [Keep; 3] = [Keep::All, Keep::WithinDegree, Keep::Nothing];

/// One of the options a requirement leaves a student to choose from.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pick<'a> {
    /// This option of a `select`.
    Option(&'a CourseReference),
    /// This path of a `one_of`.
    Path(usize),
    /// This course of a `{A, B}` in an `all`, by the entry's place.
    Member(usize, &'a str),
}

/// An option to look for a path with, and what taking it does.
#[derive(Debug, Clone, Copy)]
pub(super) struct Focus<'a> {
    pub(super) pick: Pick<'a>,
    pub(super) effects: &'a Effects,
}

/// What paths are looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Look {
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
    pub(super) const fn for_any(relevant: Needs) -> Self {
        Self::ForAny {
            banned: Needs::NONE,
            relevant,
        }
    }
}

/// A list or pool of the degree, read once.
pub(super) struct List {
    /// The entries of the list, or the options of the pool.
    pub(super) options: Vec<CourseReference>,
    /// How many of a pool's options are taken.
    picks: usize,
    /// The groups of a pool that has some.
    pub(super) groups: Option<Groups>,
    /// What its courses can meet, and what they may need.
    scope: Scope,
}

/// Counts paths, within a number of steps.
pub(super) struct Counter<'a> {
    pub(super) requisites: &'a Requisites<'a>,
    /// Every list and pool of the degree, by its place in memory.
    lists: HashMap<*const Requirement, Rc<List>>,
    pub(super) look: Look,
    /// Whether an option may be left out, as a general-education one whose own requisites are
    /// not met is.
    pub(super) is_optional: bool,
    pub(super) steps: usize,
}

impl List {
    fn read(
        reader: &PoolReader<'_>,
        requisites: &Requisites<'_>,
        req: &Requirement,
        limit: f64,
    ) -> Self {
        let (options, picks, groups) = if req.req_type == RequirementType::Select {
            let pool = reader.pool(req, limit);
            let groups = reader.groups(req, &pool);
            (pool.options, pool.picks, groups)
        } else {
            (entries_of(req), 0, None)
        };
        let courses = options.iter().flat_map(CourseReference::courses);
        let scope = courses.fold(Scope::default(), |scope, course| Scope {
            meets: scope.meets | requisites.meets(course),
            asks: scope.asks | requisites.needs(course).open,
        });
        Self {
            options,
            picks,
            groups,
            scope,
        }
    }

    /// How many options are taken of a pool that has no groups.
    pub(super) const fn picks(&self) -> Option<usize> {
        match self.groups {
            None => Some(self.picks),
            Some(_) => None,
        }
    }
}

impl<'a> Counter<'a> {
    pub(super) fn new(
        reader: &PoolReader<'_>,
        requisites: &'a Requisites<'a>,
        parts: &[Part<'_>],
    ) -> Self {
        let mut lists = HashMap::new();
        for part in parts {
            for req in lists_of(part.req) {
                let limit = if std::ptr::eq(req, part.req) {
                    part.limit
                } else {
                    f64::INFINITY
                };
                let list = Rc::new(List::read(reader, requisites, req, limit));
                lists.insert(std::ptr::from_ref(req), list);
            }
        }
        Self {
            requisites,
            lists,
            look: Look::ForAll,
            is_optional: false,
            steps: MOST_STEPS,
        }
    }

    /// A list or pool of the degree.
    pub(super) fn read(&self, req: &Requirement) -> Rc<List> {
        Rc::clone(&self.lists[&std::ptr::from_ref(req)])
    }

    /// The effect of each option of a list or pool, or of each course of a `{A, B}` in it, and
    /// whether enough of them need nothing to fill it with.
    pub(super) fn alternatives_of(&self, req: &Requirement, keep: Keep) -> (Vec<Effect>, bool) {
        let list = self.read(req);
        let mut effects = Vec::new();
        let mut in_need_of_nothing = 0;
        for option in &list.options {
            let each = self
                .option(option, keep)
                .map_or_default(|effects| effects.0);
            in_need_of_nothing += usize::from(each.iter().any(|effect| effect.open.are_none()));
            effects.extend(each);
        }
        let is_plain_pool = req.req_type == RequirementType::Select && list.groups.is_none();
        (effects, is_plain_pool && in_need_of_nothing >= list.picks)
    }

    /// What all the lists and pools in `req` can meet and may need.
    pub(super) fn scope_of(&self, req: &Requirement) -> Scope {
        let lists = lists_of(req).into_iter();
        let scopes = lists.map(|list| self.read(list).scope);
        scopes.fold(Scope::default(), Scope::and)
    }

    /// Everything the degree offers and asks for but the lists in `req`.
    pub(super) fn around(&self, req: &Requirement) -> Scope {
        let own = lists_of(req).into_iter().map(std::ptr::from_ref);
        let own: Vec<*const Requirement> = own.collect();
        let others = self.lists.iter().filter(|(list, _)| !own.contains(list));
        let scopes = others.map(|(_, list)| list.scope);
        scopes.fold(self.needs_of_everyone(|_| true), Scope::and)
    }

    /// The needs of the courses every student takes, of those that `counts`.
    pub(super) fn needs_of_everyone(&self, counts: impl Fn(&str) -> bool) -> Scope {
        let needs = self.requisites.needs_of_everyone().iter();
        let counted = needs.filter(|(course, _)| counts(course));
        Scope {
            meets: Needs::NONE,
            asks: counted.fold(Needs::NONE, |asks, (_, needs)| asks | *needs),
        }
    }

    pub(super) fn spend(&mut self, steps: usize) -> Result<(), TooMany> {
        self.steps = self.steps.checked_sub(steps).ok_or(TooMany)?;
        Ok(())
    }

    /// Add `number` ways with these `effects`.
    pub(super) fn add(
        &mut self,
        ways: &mut Ways,
        effects: Effects,
        number: u128,
    ) -> Result<(), TooMany> {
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
    pub(super) fn merge(&mut self, mut effects: Vec<Effect>) -> Result<Effects, TooMany> {
        effects.sort_unstable();
        effects.dedup();
        self.spend(effects.len().saturating_mul(effects.len()) / 8)?;
        Ok(Effects::of(effects))
    }

    /// Every way of `a` with every way of `b`, for what is still to come in `scope`.
    pub(super) fn join(&mut self, a: &Ways, b: &Ways, scope: Scope) -> Result<Ways, TooMany> {
        let mut joined = Ways::new();
        for (one, number) in a {
            for (other, times) in b {
                let pairs = one.0.len() * other.0.len();
                self.spend(pairs)?;
                if pairs > MOST_ALTERNATIVES {
                    return Err(TooMany);
                }
                let pairs = one
                    .0
                    .iter()
                    .flat_map(|a| other.0.iter().map(|b| a.with(*b)));
                let left: Vec<Effect> = pairs.filter_map(|effect| effect.within(scope)).collect();
                if left.is_empty() {
                    continue;
                }
                if self.look == Look::ForAll {
                    let number = number.checked_mul(*times).ok_or(TooMany)?;
                    self.add(&mut joined, Effects::of(left), number)?;
                } else {
                    let merged = self.merge(left)?;
                    self.add(&mut joined, merged, 1)?;
                }
            }
        }
        Ok(joined)
    }

    /// `ways` for what is still to come in `scope`.
    pub(super) fn narrow(&mut self, ways: &Ways, scope: Scope) -> Result<Ways, TooMany> {
        self.join(ways, &one_way(), scope)
    }

    /// The effect of taking `courses` together. `None` when they need something from outside
    /// the degree and that counts, or where only some paths are looked for, when none of those
    /// takes them.
    pub(super) fn effect(&self, courses: &[&str], keep: Keep) -> Option<Effect> {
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
    pub(super) fn any_of(&self, each: impl Iterator<Item = Option<Effect>>) -> Option<Effects> {
        let unused = self.is_optional.then(Effect::default);
        let effects: Vec<Effect> = each.flatten().chain(unused).collect();
        (!effects.is_empty()).then(|| Effects::of(effects))
    }

    /// The effects of an option of a pool. `None` when it cannot be taken.
    pub(super) fn option(&self, option: &CourseReference, keep: Keep) -> Option<Effects> {
        let courses = option.courses();
        if option.is_equivalent() {
            self.any_of(courses.iter().map(|course| self.effect(&[course], keep)))
        } else {
            self.any_of(std::iter::once(self.effect(&courses, keep)))
        }
    }

    /// The ways to fill `req`, or only those that take the option in `focus`. The rest of the
    /// path has what is `around`.
    pub(super) fn ways(
        &mut self,
        req: &Requirement,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        if is_open(req) {
            return Ok(one_way());
        }
        match req.req_type {
            RequirementType::All => self.list(req, keep, focus, around),
            RequirementType::Select => self.pool(req, keep, focus, around),
            RequirementType::OneOf => self.paths(req, keep, focus, around),
        }
    }

    /// An `all`: every entry, and each course of a `{A, B}` as a way of its own.
    pub(super) fn list(
        &mut self,
        req: &Requirement,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let list = self.read(req);
        let whole = around.and(list.scope);
        let mut ways = one_way();
        for (place, entry) in list.options.iter().enumerate() {
            let mut own = Ways::new();
            match focus {
                Some(Focus {
                    pick: Pick::Member(at, _),
                    effects,
                }) if at == place => self.add(&mut own, effects.clone(), 1)?,
                _ if entry.is_equivalent() => {
                    for course in distinct(entry) {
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
    pub(super) fn paths(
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
    pub(super) fn path(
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
            let own = self.ways(req, keep, None, with(&others))?;
            ways = self.join(&ways, &own, with(&scopes[place + 1..]))?;
        }
        self.narrow(&ways, around)
    }

    /// A `select`: the sets of its options. One that has too few is one way, which takes them
    /// all.
    pub(super) fn pool(
        &mut self,
        req: &Requirement,
        keep: Keep,
        focus: Option<Focus<'_>>,
        around: Scope,
    ) -> Result<Ways, TooMany> {
        let list = self.read(req);
        let focus = match focus {
            Some(Focus {
                pick: Pick::Option(option),
                effects,
            }) => Some((option, effects)),
            _ => None,
        };
        if let Some(groups) = &list.groups {
            if groups.can_be_filled(list.picks) {
                return self.groups(groups, list.picks, keep, focus, around);
            }
            let grouped = groups.options.iter().flatten();
            let every: Vec<&CourseReference> = grouped.chain(&groups.others).collect();
            return self.sets(&every, every.len(), keep, focus, around);
        }
        let options: Vec<&CourseReference> = list.options.iter().collect();
        self.sets(&options, list.picks.min(options.len()), keep, focus, around)
    }

    /// The sets of `picks` options.
    pub(super) fn sets(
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
    pub(super) fn sets_by_number(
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
    pub(super) fn plain_sets(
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
                        let choices = if self.look == Look::ForAll {
                            binomial(*number, more).ok_or(TooMany)?
                        } else {
                            1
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
    pub(super) fn in_order_of_need(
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
    pub(super) fn groups(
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
pub(super) fn lists_of(req: &Requirement) -> Vec<&Requirement> {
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
pub(super) fn distinct(entry: &CourseReference) -> Vec<&str> {
    let mut courses = entry.courses();
    courses.sort_unstable();
    courses.dedup();
    courses
}

/// The ways to take `picks` of `options`. `None` when they are too many for a number.
pub(super) fn binomial(options: usize, picks: usize) -> Option<u128> {
    let mut ways = 1_u128;
    for i in 0..picks.min(options - picks) {
        ways = ways.checked_mul((options - i) as u128)? / (i as u128 + 1);
    }
    Some(ways)
}
