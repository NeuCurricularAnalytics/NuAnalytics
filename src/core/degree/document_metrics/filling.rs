//! The ways to fill one requirement, by what they do for the rest of a path.

use std::collections::{BTreeMap, HashMap};

use super::effects::{after_each, beside_each, one_way, only_way, Effect, Effects, Scope, Ways};
use super::lists::{distinct, lists_of, Lists};
use super::needs::Needs;
use super::pool::{is_open, Groups};
use super::requisites::Requisites;
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementOption, RequirementType};

/// The steps each part of the work may take, which is a few seconds for so many. All but a few
/// of the largest majors need far fewer.
pub(super) const MOST_STEPS: usize = 10_000_000;

/// The steps that putting two tables of ways together takes besides those for each pair.
const TO_JOIN: usize = 4;

/// The most kinds of ways one table may keep apart, which bounds the memory.
pub(super) const MOST_KINDS: usize = 100_000;

/// The most alternatives compared or remembered at once, for the same reason.
const MOST_ALTERNATIVES: usize = 500_000;

/// The work would take more steps than it may, or a number is too large to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooMany;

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
    pub pick: Pick<'a>,
    pub effects: &'a Effects,
}

/// Which paths are looked for, and what for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Search {
    /// All of them, to count them. Else any one will do: the ways to fill something are then
    /// alternatives, of which a student takes the best, and not counted.
    is_count: bool,
    /// Without the courses that meet one of these.
    banned: Needs,
    /// The needs that can matter. An option with others is left out, as another does as well.
    relevant: Needs,
    /// Whether what is taken may be of no use: then it meets nothing, and what it needs does
    /// not matter.
    pub is_optional: bool,
    /// The most courses a path may add.
    pub most_added: u32,
}

impl Search {
    /// For every path that adds no more than so many courses.
    pub(super) const fn all(most_added: u32) -> Self {
        Self {
            is_count: true,
            ..Self::any(Needs::ALL, most_added)
        }
    }

    /// For any such path, where only the `relevant` needs matter.
    pub(super) const fn any(relevant: Needs, most_added: u32) -> Self {
        Self {
            is_count: false,
            banned: Needs::NONE,
            relevant,
            is_optional: false,
            most_added,
        }
    }

    /// The same, where what is taken may be of no use.
    pub(super) const fn optional(self) -> Self {
        Self {
            is_optional: true,
            ..self
        }
    }

    /// The same, without the courses that meet a `banned` need.
    pub(super) const fn without(self, banned: Needs) -> Self {
        Self { banned, ..self }
    }

    /// The same for what is not counted itself, where only the `relevant` needs matter.
    pub(super) const fn for_others(self, relevant: Needs) -> Self {
        Self {
            is_count: false,
            relevant,
            is_optional: true,
            ..self
        }
    }

    /// The needs that can matter, or none for a count, where all do.
    pub(super) fn relevant(self) -> Option<Needs> {
        (!self.is_count).then_some(self.relevant)
    }
}

/// Counts ways to fill requirements, within a number of steps.
pub(super) struct Counter<'a> {
    pub(super) requisites: &'a Requisites<'a>,
    pub(super) lists: &'a Lists,
    /// What the courses of each list can meet, and what they may need.
    scopes: HashMap<*const Requirement, Scope>,
    /// For each need, the needs that adding one of the courses for it meets.
    by_adding: Vec<Vec<Needs>>,
    /// The fewest courses to add for some needs, once worked out, and whether it is known to be
    /// that many and not more.
    fewest: HashMap<Needs, (u32, bool)>,
    pub(super) steps: usize,
}

impl<'a> Counter<'a> {
    pub(super) fn new(requisites: &'a Requisites<'a>, lists: &'a Lists) -> Self {
        let scope_of = |options: &[CourseReference]| {
            let courses = options.iter().flat_map(CourseReference::courses);
            courses.fold(Scope::default(), |scope, course| Scope {
                meets: scope.meets | requisites.meets(course),
                asks: scope.asks | requisites.needs(course),
            })
        };
        let scopes = lists.iter();
        let scopes = scopes.map(|(req, list)| (*req, scope_of(&list.options)));
        let by_adding = (0..requisites.len()).map(|need| {
            let courses = requisites.courses_for(need).iter();
            let mut each: Vec<Needs> = courses.map(|course| requisites.meets(course)).collect();
            each.sort_unstable();
            each.dedup();
            each
        });
        Self {
            requisites,
            lists,
            scopes: scopes.collect(),
            by_adding: by_adding.collect(),
            fewest: HashMap::new(),
            steps: MOST_STEPS,
        }
    }

    /// What all the lists and pools in `req` can meet and may need.
    pub(super) fn scope_of(&self, req: &Requirement) -> Scope {
        let lists = lists_of(req).into_iter().map(std::ptr::from_ref);
        lists
            .map(|list| self.scopes[&list])
            .fold(Scope::default(), Scope::and)
    }

    pub(super) fn spend(&mut self, steps: usize) -> Result<(), TooMany> {
        self.steps = self.steps.checked_sub(steps).ok_or(TooMany)?;
        Ok(())
    }

    /// The fewest courses that have to be added to meet `needs`, or more than `most` when that
    /// is not enough.
    fn fewest_added(&mut self, needs: Needs, most: u32) -> Result<u32, TooMany> {
        let Some(need) = needs.numbers().next() else {
            return Ok(0);
        };
        if most == 0 {
            return Ok(1);
        }
        if let Some(&(known, is_exact)) = self.fewest.get(&needs) {
            if is_exact || known > most {
                return Ok(known);
            }
        }
        // One of the courses for a need is added in any case, and one will not do better than
        // another unless what is left takes at least two fewer than the best so far.
        let mut fewest = most + 1;
        for place in 0..self.by_adding[need].len() {
            let Some(better) = fewest.checked_sub(2) else {
                break;
            };
            self.spend(1)?;
            let left = needs.without(self.by_adding[need][place]);
            fewest = fewest.min(self.fewest_added(left, better)? + 1);
        }
        if self.fewest.len() < MOST_ALTERNATIVES {
            self.fewest.insert(needs, (fewest, fewest <= most));
        }
        Ok(fewest)
    }

    /// `effect` for what is still to come in `scope`. `None` when it leaves needs that nothing
    /// there meets, and more courses would have to be added for them than may be.
    fn settled(
        &mut self,
        effect: Effect,
        scope: Scope,
        most_added: u32,
    ) -> Result<Option<Effect>, TooMany> {
        let mut settled = Effect {
            met: effect.met & scope.asks,
            ..effect
        };
        let Some(most) = most_added.checked_sub(effect.added) else {
            return Ok(None);
        };
        let unmet = effect.open.without(scope.meets);
        if unmet.is_empty() {
            return Ok(Some(settled));
        }
        if self.fewest_added(unmet, most)? > most {
            return Ok(None);
        }
        // Which needs were left does not matter once no other can be met with the same course.
        let others = scope.asks | effect.open.without(unmet);
        let done = self.apart_from(unmet, others)?;
        settled.open = effect.open.without(done);
        settled.added += self.fewest_added(done, most)?;
        Ok(Some(settled))
    }

    /// Those of `needs` that no added course can meet together with one of `others`, by way of
    /// the rest of `needs` neither.
    fn apart_from(&mut self, needs: Needs, others: Needs) -> Result<Needs, TooMany> {
        let mut apart = needs;
        let mut reached = others;
        loop {
            let courses = apart.numbers().map(|need| self.by_adding[need].len());
            self.spend(courses.sum::<usize>() / 8)?;
            let near = |need: &usize| self.by_adding[*need].iter().any(|n| n.meet(reached));
            let connected: Needs = apart.numbers().filter(near).map(Needs::one).collect();
            if connected.is_empty() {
                return Ok(apart);
            }
            apart = apart.without(connected);
            reached = connected;
        }
    }

    /// Two ways together, for what is still to come in `scope`. `None` when no path has both.
    pub(super) fn both(
        &mut self,
        one: &Effects,
        other: &Effects,
        scope: Scope,
        most_added: u32,
    ) -> Result<Option<Effects>, TooMany> {
        let pairs = one.0.len() * other.0.len();
        self.spend(pairs)?;
        if pairs > MOST_ALTERNATIVES {
            return Err(TooMany);
        }
        let mut left = Vec::new();
        for a in &one.0 {
            for b in &other.0 {
                left.extend(self.settled(a.with(*b), scope, most_added)?);
            }
        }
        if left.is_empty() {
            return Ok(None);
        }
        self.best_of(left).map(Some)
    }

    /// Alternatives without those that another beats.
    fn best_of(&mut self, effects: Vec<Effect>) -> Result<Effects, TooMany> {
        // Comparing two is quick.
        self.spend(effects.len().saturating_mul(effects.len()) / 8)?;
        Ok(Effects::best_of(effects))
    }

    /// Add `number` ways with these `effects`.
    fn add(
        &mut self,
        ways: &mut Ways,
        effects: Effects,
        number: u128,
        search: Search,
    ) -> Result<(), TooMany> {
        if !search.is_count {
            let known = ways.drain().flat_map(|(effects, _)| effects.0);
            let all: Vec<Effect> = known.chain(effects.0).collect();
            let best = self.best_of(all)?;
            ways.insert(best, 1);
            return Ok(());
        }
        let sum = ways.entry(effects).or_default();
        *sum = sum.checked_add(number).ok_or(TooMany)?;
        if ways.len() > MOST_KINDS {
            return Err(TooMany);
        }
        Ok(())
    }

    /// Every way of `a` with every way of `b`, for what is still to come in `scope`.
    pub(super) fn join(
        &mut self,
        a: &Ways,
        b: &Ways,
        scope: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        self.spend(TO_JOIN)?;
        let mut joined = Ways::default();
        for (one, number) in a {
            for (other, times) in b {
                if let Some(both) = self.both(one, other, scope, search.most_added)? {
                    let number = number.checked_mul(*times).ok_or(TooMany)?;
                    self.add(&mut joined, both, number, search)?;
                }
            }
        }
        Ok(joined)
    }

    /// `ways` for what is still to come in `scope`.
    fn narrow(&mut self, ways: &Ways, scope: Scope, search: Search) -> Result<Ways, TooMany> {
        self.join(ways, &one_way(), scope, search)
    }

    /// The effects of one way, where a student takes one of `alternatives`: some courses
    /// together. `None` when none of them can be taken.
    fn any_of(
        &mut self,
        alternatives: &[Vec<&str>],
        search: Search,
    ) -> Result<Option<Effects>, TooMany> {
        let mut effects = Vec::new();
        for courses in alternatives {
            self.spend(courses.len())?;
            let effect = self.requisites.effect_of(courses);
            if effect.met.meet(search.banned) {
                continue;
            }
            if search.is_optional {
                effects.push(Effect::default());
            }
            if effect.open.is_within(search.relevant) {
                effects.push(Effect {
                    met: effect.met & search.relevant,
                    ..effect
                });
            }
        }
        if effects.is_empty() {
            return Ok(None);
        }
        self.best_of(effects).map(Some)
    }

    /// The effects of an option of a pool. `None` when it cannot be taken.
    pub(super) fn option(
        &mut self,
        option: &CourseReference,
        search: Search,
    ) -> Result<Option<Effects>, TooMany> {
        let courses = option.courses();
        if option.is_equivalent() {
            let each: Vec<Vec<&str>> = courses.into_iter().map(|course| vec![course]).collect();
            self.any_of(&each, search)
        } else {
            self.any_of(&[courses], search)
        }
    }

    /// The effects of one course of a `{A, B}`. `None` when it cannot be taken.
    pub(super) fn member(
        &mut self,
        course: &str,
        search: Search,
    ) -> Result<Option<Effects>, TooMany> {
        self.any_of(&[vec![course]], search)
    }

    /// The ways to fill `req`, or only those that take the option in `focus`. The rest of the
    /// path has what is `around`.
    pub(super) fn ways(
        &mut self,
        req: &Requirement,
        focus: Option<Focus<'_>>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        if is_open(req) {
            return Ok(one_way());
        }
        match req.req_type {
            RequirementType::All => self.list(req, focus, around, search),
            RequirementType::Select => self.pool(req, focus, around, search),
            RequirementType::OneOf => self.paths(req, focus, around, search),
        }
    }

    /// An `all`: every entry, and each course of a `{A, B}` as a way of its own.
    fn list(
        &mut self,
        req: &Requirement,
        focus: Option<Focus<'_>>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let entries = &self.lists.get(req).options;
        let whole = around.and(self.scope_of(req));
        let mut ways = one_way();
        for (place, entry) in entries.iter().enumerate() {
            let mut own = Ways::default();
            match focus {
                Some(Focus {
                    pick: Pick::Member(at, _),
                    effects,
                }) if at == place => self.add(&mut own, effects.clone(), 1, search)?,
                _ if entry.is_equivalent() => {
                    for course in distinct(entry) {
                        if let Some(effects) = self.member(course, search)? {
                            self.add(&mut own, effects, 1, search)?;
                        }
                    }
                }
                _ => {
                    if let Some(effects) = self.option(entry, search)? {
                        self.add(&mut own, effects, 1, search)?;
                    }
                }
            }
            ways = self.join(&ways, &own, whole, search)?;
        }
        self.narrow(&ways, around, search)
    }

    /// A `one_of`: the ways of each option, added up.
    fn paths(
        &mut self,
        req: &Requirement,
        focus: Option<Focus<'_>>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let options = req.options.as_deref().unwrap_or_default();
        if options.is_empty() {
            return Ok(one_way());
        }
        if let Some(Focus { effects, .. }) = focus {
            return self.narrow(&only_way(effects.clone()), around, search);
        }
        let mut all = Ways::default();
        for option in options {
            for (effects, number) in self.path(option, around, search)? {
                self.add(&mut all, effects, number, search)?;
            }
        }
        Ok(all)
    }

    /// The ways to fill everything in one option of a `one_of`.
    pub(super) fn path(
        &mut self,
        option: &RequirementOption,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let is_list = |req: &&Requirement| req.req_type == RequirementType::All && !is_open(req);
        let (lists, others): (Vec<&Requirement>, Vec<&Requirement>) =
            option.requirements.iter().partition(is_list);
        let in_order: Vec<&Requirement> = lists.iter().chain(&others).copied().collect();
        let scopes: Vec<Scope> = in_order.iter().map(|req| self.scope_of(req)).collect();
        let (beside, after) = (beside_each(&scopes, around), after_each(&scopes, around));
        let mut ways = one_way();
        let mut can_be_taken = true;
        for (place, req) in in_order.iter().enumerate() {
            // What a path offers comes with all the courses it names, so those are not optional
            // on their own.
            let is_listed = place < lists.len();
            let own = Search {
                is_optional: search.is_optional && !is_listed,
                ..search
            };
            let own = self.ways(req, None, beside[place], own)?;
            can_be_taken &= if search.is_optional && is_listed {
                !self.list(req, None, Scope::EVERYTHING, search)?.is_empty()
            } else {
                !own.is_empty()
            };
            ways = self.join(&ways, &own, after[place], search)?;
        }
        let mut ways = self.narrow(&ways, around, search)?;
        if search.is_optional && can_be_taken {
            self.add(&mut ways, Effects::none(), 1, search)?;
        }
        Ok(ways)
    }

    /// A `select`: the sets of its options. One that has too few is one way, which takes them
    /// all.
    fn pool(
        &mut self,
        req: &Requirement,
        focus: Option<Focus<'_>>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let list = self.lists.get(req);
        let focus = match focus {
            Some(Focus {
                pick: Pick::Option(option),
                effects,
            }) => Some((option, effects)),
            _ => None,
        };
        if let Some(groups) = &list.groups {
            if groups.can_be_filled(list.picks) {
                return self.groups(groups, list.picks, focus, around, search);
            }
            let grouped = groups.options.iter().flatten();
            let every: Vec<&CourseReference> = grouped.chain(&groups.others).collect();
            return self.sets(&every, every.len(), focus, around, search);
        }
        let options: Vec<&CourseReference> = list.options.iter().collect();
        self.sets(
            &options,
            list.picks.min(options.len()),
            focus,
            around,
            search,
        )
    }

    /// The sets of `picks` options.
    fn sets(
        &mut self,
        options: &[&CourseReference],
        picks: usize,
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let by_number = self.sets_by_number(options, picks, picks, focus, around, search)?;
        Ok(by_number.into_iter().nth(picks).unwrap_or_default())
    }

    /// The sets of 0, 1, 2 and up to `most` options, of which only those of at least `least`
    /// are sure to be there. With a `focus`, the sets that hold it.
    fn sets_by_number(
        &mut self,
        options: &[&CourseReference],
        least: usize,
        most: usize,
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
        search: Search,
    ) -> Result<Vec<Ways>, TooMany> {
        let Some((option, effects)) = focus else {
            return self.plain_sets(options, least, most, around, search);
        };
        let (Some(place), Some(others_taken)) = (
            options.iter().position(|other| *other == option),
            most.checked_sub(1),
        ) else {
            return Ok(vec![Ways::default(); most + 1]);
        };
        let others = [&options[..place], &options[place + 1..]].concat();
        let scope = around.and(Scope::of([effects]));
        let least = least.saturating_sub(1);
        let sets = self.plain_sets(&others, least, others_taken, scope, search)?;
        let own = only_way(effects.clone());
        let mut with_it = vec![Ways::default()];
        for ways in &sets {
            with_it.push(self.join(ways, &own, around, search)?);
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
        around: Scope,
        search: Search,
    ) -> Result<Vec<Ways>, TooMany> {
        let mut alike: HashMap<Effects, usize> = HashMap::new();
        for option in options {
            if let Some(effects) = self.option(option, search)? {
                *alike.entry(effects).or_default() += 1;
            }
        }
        let kinds = self.in_order_of_need(alike, around)?;
        // What is still to come from each kind on, that one included, and how many options.
        let mut to_come = vec![(around, 0)];
        for (effects, number) in kinds.iter().rev() {
            let (scope, options) = to_come[to_come.len() - 1];
            to_come.push((scope.and(Scope::of([effects])), options + number));
        }
        to_come.reverse();

        let mut sets = vec![Ways::default(); most + 1];
        sets[0] = one_way();
        for (place, (effects, number)) in kinds.iter().enumerate() {
            let (with_these, (after, options)) = (to_come[place].0, to_come[place + 1]);
            let own = only_way(effects.clone());
            self.spend(most)?;
            let mut next = vec![Ways::default(); most + 1];
            let mut different = 0;
            for (taken, before) in sets.into_iter().enumerate() {
                let mut ways = before;
                for more in 0..=(*number).min(most - taken) {
                    if ways.is_empty() {
                        break;
                    }
                    if more > 0 {
                        ways = self.join(&ways, &own, with_these, search)?;
                    }
                    if taken + more + options >= least {
                        let choices = if search.is_count {
                            binomial(*number, more).ok_or(TooMany)?
                        } else {
                            1
                        };
                        let sum = &mut next[taken + more];
                        different -= sum.len();
                        for (effects, ways) in self.narrow(&ways, after, search)? {
                            let ways = ways.checked_mul(choices).ok_or(TooMany)?;
                            self.add(sum, effects, ways, search)?;
                        }
                        different += sum.len();
                        if different > MOST_KINDS {
                            return Err(TooMany);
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
        let is_useful = |(effects, _): &(Effects, usize)| Scope::of([effects]).meets.meet(asks);
        let (mut left, useless): (Vec<_>, Vec<_>) = left.into_iter().partition(is_useful);
        let mut ordered = Vec::new();
        while !left.is_empty() {
            self.spend(left.len())?;
            let meets = Scope::of(left.iter().map(|(effects, _)| effects)).meets;
            let is_ready = |(effects, _): &(Effects, usize)| !Scope::of([effects]).asks.meet(meets);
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
        focus: Option<(&CourseReference, &Effects)>,
        around: Scope,
        search: Search,
    ) -> Result<Ways, TooMany> {
        let lists: Vec<(Vec<&CourseReference>, bool)> = groups
            .options
            .iter()
            .map(|options| (options.iter().collect(), true))
            .chain([(groups.others.iter().collect(), false)])
            .collect();
        let mut whole = focus.map_or(around, |(_, effects)| around.and(Scope::of([effects])));
        for option in lists.iter().flat_map(|(options, _)| options) {
            let effects = self.option(option, search)?;
            whole = whole.and(Scope::of(&effects));
        }
        // An option can be in more than one group, and be taken for any of them.
        let places: Vec<Option<usize>> = match focus {
            None => vec![None],
            Some((option, _)) => (0..lists.len())
                .filter(|&place| lists[place].0.contains(&option))
                .map(Some)
                .collect(),
        };
        let mut all = Ways::default();
        for at in places {
            // The ways to have done with so many groups and taken so many options. In order,
            // since what it takes to merge ways depends on it.
            let mut ways = BTreeMap::from([((0, 0), one_way())]);
            for (place, (options, is_group)) in lists.iter().enumerate() {
                let most = options.len().min(picks);
                let focus = focus.filter(|_| at == Some(place));
                let own = self.sets_by_number(options, 0, most, focus, whole, search)?;
                let mut next: BTreeMap<(usize, usize), Ways> = BTreeMap::new();
                let mut different = 0;
                for ((done, taken), before) in ways {
                    for (more, own) in own.iter().enumerate().take(picks - taken + 1) {
                        let is_done = *is_group && more >= groups.per_group;
                        let done = groups.required.min(done + usize::from(is_done));
                        let sum = next.entry((done, taken + more)).or_default();
                        different -= sum.len();
                        for (effects, number) in self.join(&before, own, whole, search)? {
                            self.add(sum, effects, number, search)?;
                        }
                        different += sum.len();
                        if different > MOST_KINDS {
                            return Err(TooMany);
                        }
                    }
                }
                ways = next;
            }
            let found = ways.remove(&(groups.required, picks)).unwrap_or_default();
            for (effects, number) in self.narrow(&found, around, search)? {
                self.add(&mut all, effects, number, search)?;
            }
        }
        Ok(all)
    }
}

/// The ways to take `picks` of `options`. `None` when they are too many for a number.
fn binomial(options: usize, picks: usize) -> Option<u128> {
    let mut ways = 1_u128;
    for i in 0..picks.min(options - picks) {
        ways = ways.checked_mul((options - i) as u128)? / (i as u128 + 1);
    }
    Some(ways)
}
