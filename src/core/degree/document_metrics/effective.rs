//! How many ways to fill a major have every prerequisite in them.
//!
//! A **path** is one way to fill every requirement of the major. It is complete when each
//! course in it, and each course every student takes, has its requisites among those courses.
//! Where none is, the paths count that need the fewest courses more: every student has to add
//! that many.
//!
//! There are too many paths to list, so they are counted by what they look like to the rest
//! of the major: which needs their courses meet, and which they leave open. Requirements are
//! added one at a time. A path that leaves a need nothing later can meet is dropped, unless a
//! course may be added for it, and what it meets is forgotten once nothing later can ask for
//! it, which leaves few that differ.
//!
//! Whether there is a path at all is a smaller question, since a way that does as much for the
//! rest as another, and asks for no more, can stand for both. It says how many courses have to
//! be added, and which options work with what else is chosen.
//!
//! The work is limited by a number of steps and never by a time, so that a degree always gives
//! the same answer. Past it, random paths with a fixed seed give an estimate.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fastrand::Rng;
use serde::Serialize;

use super::credits::Part;
use super::effects::{
    after_each, beside_each, one_way, only_way, size_of, Effect, Effects, Scope, Ways,
};
use super::filling::{Counter, Search, TooMany, MOST_KINDS, MOST_STEPS};
use super::lists::{lists_of, Lists};
use super::needs::Needs;
use super::pool::PoolReader;
use super::reach::{each_offer, Reach};
use super::requisites::Requisites;
use super::usable::{SetAside, UsableOptions};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::models::DegreeProgram;
use crate::core::report::inputs::equivalence_groups;

/// The paths drawn for an estimate, and the seed they are drawn with.
const DRAWS: u32 = 100_000;
const SEED: u64 = 26;

/// The steps that drawing may take. They are quicker than those of a count.
const MOST_STEPS_OF_DRAWS: usize = 3 * MOST_STEPS;

/// The steps that looking at the options one by one may take.
const MOST_STEPS_OF_OPTIONS: usize = 3 * MOST_STEPS;

/// The fewest paths that count among those drawn that say anything about their share.
const FEWEST_HITS: u32 = 25;

/// The most courses a path may need more, besides those every student needs. Real degrees need
/// up to four.
const MOST_ADDED: u32 = 64;

/// The most alternatives kept to be used again. What is not kept is worked out again.
const MOST_KEPT: usize = 4 * MOST_KINDS;

/// How a number of ways was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceMethod {
    /// Every path was counted.
    Exact,
    /// Estimated from random paths, for a major too large to count.
    Sampled,
}

/// The ways to fill a major that need no course more, or as few as any.
#[derive(Debug, Clone, Default)]
pub(super) struct EffectiveChoice {
    /// The base-2 logarithm of their number, and how it was found.
    pub bits: Option<(f64, ChoiceMethod)>,
    /// The 95% margin of an estimate, in bits.
    pub error_bits: Option<f64>,
    /// The fewest courses that every way needs more.
    pub courses_to_add: Option<usize>,
    pub set_aside: Vec<SetAside>,
    /// The requirements that cannot be filled without a course more.
    pub incomplete: Vec<String>,
    pub options: Vec<UsableOptions>,
    /// Whether the lists are not complete, or the rest not known, as it is too much work.
    pub is_cut: bool,
}

/// What some ways are of, to keep them by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    /// To fill this requirement.
    One(usize),
    /// Of the requirements that are not the major's, what one selection of them can do.
    Others,
    /// To fill all of the major but this requirement, or all of it.
    AllBut(Option<usize>),
}

/// A major, as its requirements and what the rest of the degree can do for them.
pub(super) struct Major<'a> {
    pub(super) counter: Counter<'a>,
    /// Every requirement of the degree, the major's first.
    pub(super) parts: Vec<&'a Part<'a>>,
    /// How many of them are the major's.
    pub(super) own: usize,
    /// What each requirement can meet and may need.
    pub(super) scopes: Vec<Scope>,
    /// What there is beside each requirement: all the others, and the needs of the courses
    /// every student takes.
    pub(super) around: Vec<Scope>,
    /// The needs of the courses every student takes.
    of_everyone: Needs,
    /// What each option of every list and pool meets, and all that taking it asks for: what it
    /// needs, and in a path what the courses the path names need. Each once.
    offered: Vec<Effect>,
    /// The needs of what every path takes: of the courses every student takes, and of pools
    /// without enough options that need nothing.
    always_asked: Needs,
    /// The most courses a path may add: as few as any path needs, once that is known.
    pub(super) most_added: u32,
    kept: HashMap<(Of, Search), Rc<Ways>>,
    /// How much of [`MOST_KEPT`] is in use.
    in_use: usize,
}

impl<'a> Major<'a> {
    pub(super) fn new(
        requisites: &'a Requisites<'a>,
        lists: &'a Lists,
        of_major: &[&'a Part<'a>],
        others: &[&'a Part<'a>],
    ) -> Result<Self, TooMany> {
        let mut counter = Counter::new(requisites, lists);
        let parts = [of_major, others].concat();
        let needs = requisites.needs_of_everyone().iter();
        let of_everyone: Needs = needs.map(|(_, needs)| *needs).collect();
        let scopes: Vec<Scope> = parts.iter().map(|p| counter.scope_of(p.req)).collect();
        let everyone = Scope {
            meets: Needs::NONE,
            asks: of_everyone,
        };
        let mut always_asked = of_everyone;
        for req in of_major.iter().flat_map(|part| lists_of(part.req)) {
            if !has_enough_free(&mut counter, req)? {
                always_asked = always_asked | counter.scope_of(req).asks;
            }
        }
        let mut offered = Vec::new();
        each_offer(requisites, lists, &parts, &mut |offer| {
            offered.push(Effect {
                open: offer.asks,
                ..offer.effect
            });
        });
        offered.sort_unstable();
        offered.dedup();
        Ok(Self {
            counter,
            own: of_major.len(),
            around: beside_each(&scopes, everyone),
            parts,
            scopes,
            of_everyone,
            offered,
            always_asked,
            most_added: 0,
            kept: HashMap::new(),
            in_use: 0,
        })
    }

    /// The ways `of` something, from `work` the first time.
    fn known(
        &mut self,
        of: Of,
        search: Search,
        work: impl FnOnce(&mut Self) -> Result<Ways, TooMany>,
    ) -> Result<Rc<Ways>, TooMany> {
        self.counter.spend(1)?;
        if let Some(known) = self.kept.get(&(of, search)) {
            return Ok(Rc::clone(known));
        }
        let ways = Rc::new(work(self)?);
        let size = 1 + size_of(&ways);
        if self.in_use + size <= MOST_KEPT {
            self.in_use += size;
            self.kept.insert((of, search), Rc::clone(&ways));
        }
        Ok(ways)
    }

    /// The ways to fill requirement `place`.
    pub(super) fn ways(&mut self, place: usize, search: Search) -> Result<Rc<Ways>, TooMany> {
        self.known(Of::One(place), search, |major| {
            let (req, around) = (major.parts[place].req, major.around[place]);
            major.counter.ways(req, None, around, search)
        })
    }

    /// What the other requirements can do for one path, as the alternatives of one way. None
    /// when they cannot be filled. An option there may be of no use.
    fn others(&mut self, search: Search) -> Result<Rc<Ways>, TooMany> {
        let own = self.scopes[..self.own].iter().copied();
        let of_major = own.fold(Scope::default(), Scope::and).and(Scope {
            meets: Needs::NONE,
            asks: self.of_everyone,
        });
        let relevant = match search.relevant() {
            Some(relevant) => relevant,
            None => self.reached_from(of_major.asks)?,
        };
        let search = search.for_others(relevant);
        self.known(Of::Others, search, |major| {
            let to_come = after_each(&major.scopes[major.own..], of_major);
            let mut together = one_way();
            for (place, after) in (major.own..).zip(to_come) {
                let ways = major.ways(place, search)?;
                together = major.counter.join(&together, &ways, after, search)?;
            }
            Ok(together)
        })
    }

    /// The needs that can matter to whether there is a path, where something in it needs
    /// `asked`.
    ///
    /// A pool that has enough options that need nothing can always be filled with those. One
    /// with needs is worth taking there only when it meets a need that matters, and then what
    /// it needs matters too. So the needs that matter are those of what every path takes, and
    /// of what meets one that matters.
    pub(super) fn relevant(&mut self, asked: Needs) -> Result<Needs, TooMany> {
        self.reached_from(asked | self.always_asked)
    }

    /// `asked`, with what the options that meet one of those ask for, and so on.
    pub(super) fn reached_from(&mut self, asked: Needs) -> Result<Needs, TooMany> {
        let mut reached = asked;
        loop {
            self.counter.spend(1 + self.offered.len() / 8)?;
            let useful = self.offered.iter().filter(|e| e.met.meet(reached));
            let more = useful.map(|effect| effect.open).collect::<Needs>() | reached;
            if more == reached {
                return Ok(reached);
            }
            reached = more;
        }
    }

    /// The ways to fill every requirement but `but`, for what that one can meet and ask for,
    /// or for nothing more. They start with what everyone needs, unless they may be of no use.
    pub(super) fn together(
        &mut self,
        but: Option<usize>,
        search: Search,
    ) -> Result<Rc<Ways>, TooMany> {
        self.known(Of::AllBut(but), search, |major| {
            let others = major.others(search)?;
            let mut each: Vec<Rc<Ways>> = Vec::new();
            for place in (0..major.own).filter(|&place| Some(place) != but) {
                each.push(major.ways(place, search)?);
            }
            each.sort_by_key(|ways| ways.len());
            let last = but.map_or_else(Scope::default, |place| major.scopes[place]);
            let scopes: Vec<Scope> = each.iter().map(|ways| Scope::of(ways.keys())).collect();
            let to_come = after_each(&scopes, last.and(Scope::of(others.keys())));
            let mut ways = only_way(major.at_the_start(search));
            for (own, after) in each.iter().zip(to_come) {
                ways = major.counter.join(&ways, own, after, search)?;
            }
            major.counter.join(&ways, &others, last, search)
        })
    }

    /// A path before anything is chosen: the needs of the courses every student takes, unless
    /// what is taken may be of no use.
    fn at_the_start(&self, search: Search) -> Effects {
        let open = if search.is_optional {
            Needs::NONE
        } else {
            self.of_everyone
        };
        Effects(vec![Effect {
            open,
            ..Effect::default()
        }])
    }

    /// Let paths add as many courses as the one that needs the fewest.
    pub(super) fn allow_the_fewest(&mut self) -> Result<(), TooMany> {
        let relevant = self.relevant(Needs::NONE)?;
        while self
            .together(None, Search::any(relevant, self.most_added))?
            .is_empty()
        {
            self.most_added += 1;
            if self.most_added > MOST_ADDED {
                return Err(TooMany);
            }
        }
        Ok(())
    }

    /// The number of paths that add no more courses than they may.
    fn count(&mut self) -> Result<u128, TooMany> {
        let ways = self.together(None, Search::all(self.most_added))?;
        let mut numbers = ways.values();
        numbers
            .try_fold(0_u128, |sum, n| sum.checked_add(*n))
            .ok_or(TooMany)
    }

    /// Estimate that number from random paths: its base-2 logarithm and the 95% margin of
    /// that. Each requirement is filled in one of the ways that something in the degree can
    /// complete, so that enough of them count. `None` when too few do.
    pub(super) fn estimate(&mut self) -> Result<Option<(f64, f64)>, TooMany> {
        let search = Search::all(self.most_added);
        let mut bits = 0.0;
        let mut sources = Vec::new();
        for place in 0..self.own {
            self.counter.steps = MOST_STEPS / self.own;
            let ways = self.ways(place, search).ok();
            let source = if let Some(source) = ways.and_then(|ways| Source::from_ways(&ways)) {
                source
            } else {
                self.counter.steps = MOST_STEPS / self.own;
                match self.options_to_draw(place, search)? {
                    Some(source) => source,
                    None => return Ok(None),
                }
            };
            bits += source.bits();
            sources.push(source);
        }
        self.counter.steps = MOST_STEPS;
        let others = self.others(search)?;
        let Some(others) = others.keys().next() else {
            return Ok(None);
        };
        let scopes: Vec<Scope> = sources.iter().map(Source::scope).collect();
        let after = after_each(&scopes, Scope::of([others]));
        let sources: Vec<(Source, Scope, Scope)> = sources
            .into_iter()
            .zip(scopes)
            .zip(after)
            .map(|((source, own), after)| (source, after.and(own), after))
            .collect();
        self.counter.steps = MOST_STEPS_OF_DRAWS;
        let mut random = Rng::with_seed(SEED);
        let mut hits = 0_u32;
        for _ in 0..DRAWS {
            hits += u32::from(self.draw(&mut random, &sources, others)?);
        }
        if hits < FEWEST_HITS {
            return Ok(None);
        }
        let share = f64::from(hits) / f64::from(DRAWS);
        let deviation = ((1.0 - share) / f64::from(hits)).sqrt();
        let margin = 1.96 * deviation / std::f64::consts::LN_2;
        Ok(Some((bits + share.log2(), margin)))
    }

    /// Draw a path from `sources`, each with what is still to come from it on and after it, and
    /// say whether it counts.
    fn draw(
        &mut self,
        random: &mut Rng,
        sources: &[(Source, Scope, Scope)],
        others: &Effects,
    ) -> Result<bool, TooMany> {
        let most_added = self.most_added;
        let mut path = self.at_the_start(Search::all(most_added));
        for (source, from_it, after) in sources {
            let drawn = source.draw(random);
            for (place, effects) in drawn.iter().enumerate() {
                let is_last = place + 1 == drawn.len();
                let scope = if is_last { *after } else { *from_it };
                match self.counter.both(&path, effects, scope, most_added)? {
                    Some(longer) => path = longer,
                    None => return Ok(false),
                }
            }
        }
        let nothing = Scope::default();
        let path = self.counter.both(&path, others, nothing, most_added)?;
        Ok(path.is_some())
    }

    /// The options of a pool whose sets are too many to tell apart, without those that nothing
    /// in the degree can complete. `None` for another kind of requirement.
    fn options_to_draw(&mut self, place: usize, search: Search) -> Result<Option<Source>, TooMany> {
        let req = self.parts[place].req;
        if req.req_type != RequirementType::Select {
            return Ok(None);
        }
        let list = self.counter.lists.get(req);
        if list.groups.is_some() {
            return Ok(None);
        }
        let whole = self.around[place].and(self.scopes[place]);
        let mut usable = Vec::new();
        for option in &list.options {
            if let Some(effects) = self.counter.option(option, search)? {
                let alone = Effects::none();
                usable.extend(
                    self.counter
                        .both(&effects, &alone, whole, search.most_added)?,
                );
            }
        }
        let is_enough = usable.len() >= list.picks;
        Ok(is_enough.then_some(Source::Options(usable, list.picks)))
    }
}

/// Whether a list or pool can be filled with options that need nothing.
fn has_enough_free(counter: &mut Counter<'_>, req: &Requirement) -> Result<bool, TooMany> {
    let list = counter.lists.get(req);
    let mut free = 0;
    for option in &list.options {
        let effects = counter.option(option, Search::any(Needs::ALL, 0))?;
        let mut effects = effects.iter().flat_map(|effects| &effects.0);
        free += usize::from(effects.any(|effect| effect.open.is_empty()));
    }
    let is_plain_pool = req.req_type == RequirementType::Select && list.groups.is_none();
    Ok(is_plain_pool && free >= list.picks)
}

/// Where a random way to fill a requirement comes from.
enum Source {
    /// Its ways by kind, with how many there are up to each.
    Ways(Vec<Effects>, Vec<u128>),
    /// So many of these options.
    Options(Vec<Effects>, usize),
}

impl Source {
    /// `None` when they are too many for a number.
    fn from_ways(ways: &Ways) -> Option<Self> {
        let mut sorted: Vec<(&Effects, &u128)> = ways.iter().collect();
        sorted.sort_unstable_by(|(a, _), (b, _)| a.0.cmp(&b.0));
        let mut total = 0_u128;
        let mut up_to = Vec::with_capacity(sorted.len());
        for (_, number) in &sorted {
            total = total.checked_add(**number)?;
            up_to.push(total);
        }
        let effects = sorted.into_iter().map(|(effects, _)| effects.clone());
        Some(Self::Ways(effects.collect(), up_to))
    }

    /// The base-2 logarithm of how many ways there are to draw.
    fn bits(&self) -> f64 {
        match self {
            Self::Ways(_, up_to) => bits_of(up_to.last().copied().unwrap_or_default()),
            Self::Options(options, picks) => super::choice::bits_of_picks(options.len(), *picks),
        }
    }

    /// What its ways can meet and may need.
    fn scope(&self) -> Scope {
        let (Self::Ways(effects, _) | Self::Options(effects, _)) = self;
        Scope::of(effects)
    }

    /// Draw one way, as the effects of all that is in it.
    fn draw(&self, random: &mut Rng) -> Vec<&Effects> {
        match self {
            Self::Ways(effects, up_to) => {
                let drawn = random.u128(0..up_to.last().copied().unwrap_or(1));
                let place = up_to.partition_point(|&sum| sum <= drawn);
                effects.get(place).into_iter().collect()
            }
            Self::Options(options, picks) => {
                let drawn = some_of(random, options.len(), *picks);
                drawn.into_iter().map(|place| &options[place]).collect()
            }
        }
    }
}

/// Draw `picks` different numbers below `number`, in as many steps (Floyd's method). There are
/// at least so many.
pub(super) fn some_of(random: &mut Rng, number: usize, picks: usize) -> Vec<usize> {
    let mut taken = HashSet::with_capacity(picks);
    let drawn = (number - picks..number).map(|last| {
        let place = random.usize(0..=last);
        // Where it was drawn before, `last` was not.
        let place = if taken.contains(&place) { last } else { place };
        taken.insert(place);
        place
    });
    drawn.collect()
}

/// Count the ways to fill the major of `program` that need no course more, or as few as any, of
/// the ways that `nominal_bits` stand for. `of_major` are its requirements and `others` the
/// degree's other ones. With `with_options`, say which options can be used.
pub(super) fn of(
    program: &DegreeProgram,
    reader: &PoolReader<'_>,
    of_major: &[&Part<'_>],
    others: &[&Part<'_>],
    nominal_bits: f64,
    with_options: bool,
) -> EffectiveChoice {
    let mut found = EffectiveChoice {
        is_cut: true,
        ..EffectiveChoice::default()
    };
    let parts = [of_major, others].concat();
    let Some(lists) = Lists::read(reader, &parts) else {
        return found;
    };
    let Some(requisites) = requisites_of(program, reader, &lists, &parts) else {
        return found;
    };
    let requisites = &requisites;
    let Ok(mut major) = Major::new(requisites, &lists, of_major, others) else {
        return found;
    };
    if major.allow_the_fewest().is_err() {
        return found;
    }
    let more = major.most_added as usize;
    found.courses_to_add = Some(requisites.added().len() + more);
    major.counter.steps = MOST_STEPS;
    if requisites.are_none() {
        found.bits = Some((nominal_bits, ChoiceMethod::Exact));
    } else if let Ok(ways) = major.count() {
        found.bits = Some((bits_of(ways), ChoiceMethod::Exact));
    } else if let Ok(Some((bits, margin))) = major.estimate() {
        found.bits = Some((bits, ChoiceMethod::Sampled));
        found.error_bits = Some(margin);
    }
    major.counter.steps = MOST_STEPS;
    let Ok(reach) = Reach::new(&mut major.counter, &major.parts) else {
        return found;
    };
    (found.set_aside, found.is_cut) = major.set_aside(&reach);
    if more > 0 {
        major.counter.steps = MOST_STEPS;
        let incomplete = major.incomplete();
        found.is_cut |= incomplete.is_err();
        found.incomplete = incomplete.unwrap_or_default();
    }
    if with_options {
        major.counter.steps = MOST_STEPS_OF_OPTIONS;
        let (options, is_cut) = major.options(reader, &reach);
        found.options = options;
        found.is_cut |= is_cut;
    }
    found
}

/// The requisites of a degree with these `parts`.
pub(super) fn requisites_of<'a>(
    program: &'a DegreeProgram,
    reader: &PoolReader<'_>,
    lists: &Lists,
    parts: &[&Part<'_>],
) -> Option<Requisites<'a>> {
    let mut everyone = reader.required().clone();
    for part in parts {
        lists.add_always_taken(part.req, &mut everyone);
    }
    let options = lists.iter().flat_map(|(_, list)| &list.options);
    let offered = options.flat_map(CourseReference::courses);
    let offered = offered.map(str::to_string).collect();
    let interchangeable = equivalence_groups(&program.requirements);
    Requisites::new(&program.courses, interchangeable, everyone, offered)
}

/// The base-2 logarithm of a number of ways.
fn bits_of(ways: u128) -> f64 {
    // A logarithm needs no more digits than an f64 has.
    #[allow(clippy::cast_precision_loss)]
    let ways = ways as f64;
    ways.log2()
}
