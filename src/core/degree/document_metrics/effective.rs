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

use std::collections::HashMap;

use fastrand::Rng;
use serde::Serialize;

use super::credits::Part;
use super::effects::{one_way, Effect, Effects, Scope, Ways};
use super::filling::{lists_of, Counter, Keep, Look, TooMany, LEVELS, MOST_STEPS};
use super::pool::PoolReader;
use super::requisites::{Needs, Requisites};
use super::usable::{SetAside, UsableOptions};
use crate::core::models::degree::{Requirement, RequirementType};

/// The paths drawn for an estimate, and the seed they are drawn with.
const DRAWS: u32 = 100_000;
const SEED: u64 = 26;

/// The fewest complete paths among those drawn that say anything about their share.
const FEWEST_HITS: u32 = 25;

/// How a number of ways was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceMethod {
    /// Every path was counted.
    Exact,
    /// Estimated from random paths, for a major too large to count.
    Sampled,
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
pub(super) struct Kept<'a> {
    /// For each requirement of the major.
    pub(super) requirements: Vec<Keep>,
    /// The courses every student takes whose needs are set aside.
    pub(super) without: Vec<&'a str>,
}

/// A major, as its requirements and what the rest of the degree can do for them.
pub(super) struct Major<'a> {
    pub(super) counter: Counter<'a>,
    pub(super) parts: Vec<&'a Part<'a>>,
    /// The degree's other requirements.
    others: Vec<&'a Part<'a>>,
    /// The ways to fill each requirement, once worked out, or that they are too many.
    ways: HashMap<(usize, Keep, Look), Result<Ways, TooMany>>,
    /// What one selection of the other requirements can do.
    by_others: HashMap<Look, Effects>,
}

impl<'a> Major<'a> {
    pub(super) fn new(
        reader: &PoolReader<'_>,
        requisites: &'a Requisites<'a>,
        all: &'a [Part<'a>],
        is_major: impl Fn(&Requirement) -> bool,
    ) -> Self {
        let (parts, others) = all.iter().partition(|part| is_major(part.req));
        Self {
            counter: Counter::new(reader, requisites, all),
            parts,
            others,
            ways: HashMap::new(),
            by_others: HashMap::new(),
        }
    }

    /// The ways to fill requirement `place`, worked out the first time.
    pub(super) fn ways(&mut self, place: usize, keep: Keep, look: Look) -> Result<&Ways, TooMany> {
        let part = self.parts[place];
        let counter = &mut self.counter;
        let known = self.ways.entry((place, keep, look)).or_insert_with(|| {
            let around = counter.around(part.req);
            counter.look = look;
            counter.ways(part.req, keep, None, around)
        });
        known.as_ref().map_err(|too_many| *too_many)
    }

    /// What the other requirements can do, worked out the first time. An option there is of
    /// use when its own needs are met, whatever else is chosen.
    fn others(&mut self, look: Look) -> Result<Effects, TooMany> {
        let look = match look {
            Look::ForAll => Look::for_any(Needs::ALL),
            Look::ForAny { .. } => look,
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
    pub(super) fn relevant(&mut self, kept: &Kept<'_>, asked: Needs) -> Result<Needs, TooMany> {
        self.counter.look = Look::for_any(Needs::ALL);
        let mut relevant = asked | Scope::of([&self.at_the_start(kept)]).asks;
        let mut offered: Vec<Effect> = Vec::new();
        for (part, &keep) in self.parts.iter().zip(&kept.requirements) {
            for list in lists_of(part.req) {
                let (effects, has_enough) = self.counter.alternatives_of(list, keep);
                if !has_enough {
                    relevant = effects
                        .iter()
                        .fold(relevant, |all, effect| all | effect.open);
                }
                offered.extend(effects);
            }
        }
        for list in self.others.iter().flat_map(|part| lists_of(part.req)) {
            let (effects, _) = self.counter.alternatives_of(list, Keep::All);
            offered.extend(effects);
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
            let ways = self.counter.ways(part.req, Keep::All, None, around)?;
            let scope = to_come.pop().unwrap_or(major);
            together = self.counter.join(&together, &ways, scope)?;
        }
        Ok(together.into_keys().next().unwrap_or_else(Effects::none))
    }

    /// A path before anything is chosen: the needs of the courses every student takes.
    fn at_the_start(&self, kept: &Kept<'_>) -> Effects {
        let counts = |course: &str| !kept.without.contains(&course);
        Effects(vec![Effect {
            met: Needs::NONE,
            open: self.counter.needs_of_everyone(counts).asks,
        }])
    }

    /// The ways to fill every requirement but `but`, for what that one can meet and ask for,
    /// or for nothing more.
    pub(super) fn together(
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
        self.counter.look = look;
        let mut ways = Ways::from([(self.at_the_start(kept), 1)]);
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
    pub(super) fn what_to_keep(&mut self) -> Result<Kept<'a>, TooMany> {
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
        let with_needs = requisites.needs_of_everyone().iter();
        let with_needs: Vec<&'a str> = with_needs.map(|(course, _)| course.as_str()).collect();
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
    pub(super) fn estimate(&mut self, kept: &Kept<'_>) -> Result<Option<(f64, f64)>, TooMany> {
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
        let start = self.at_the_start(kept);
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
        let pool = self.counter.read(part.req);
        let picks = pool.picks()?;
        let whole = self.counter.around(part.req);
        let whole = whole.and(self.counter.scope_of(part.req));
        self.counter.look = Look::ForAll;
        let options = pool.options.iter();
        let effects = options.filter_map(|option| self.counter.option(option, keep));
        let usable: Vec<Effects> = effects
            .filter(|effects| effects.0.iter().any(|e| e.within(whole).is_some()))
            .collect();
        (usable.len() >= picks).then_some(Source::Options(usable, picks))
    }
}

/// Where a random way to fill a requirement comes from.
pub(super) enum Source {
    /// Its ways by kind, with how many there are up to each.
    Ways(Vec<Effects>, Vec<u128>),
    /// So many of these options.
    Options(Vec<Effects>, usize),
}

impl Source {
    pub(super) fn from_ways(ways: &Ways) -> Result<Self, TooMany> {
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
    pub(super) fn bits(&self) -> f64 {
        match self {
            Self::Ways(_, up_to) => bits_of(up_to.last().copied().unwrap_or_default()),
            Self::Options(options, picks) => super::choice::bits_of_picks(options.len(), *picks),
        }
    }

    /// Draw one way, and give the effects of all that is in it to `take`.
    pub(super) fn draw(&self, random: &mut Rng, mut take: impl FnMut(&Effects)) {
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

/// Count the ways to fill the major that have every requisite in them, of the ways that
/// `nominal_bits` stand for, and with `with_options`, say which options can be used.
pub(super) fn of(
    reader: &PoolReader<'_>,
    requisites: &Requisites<'_>,
    all: &[Part<'_>],
    is_major: impl Fn(&Requirement) -> bool,
    nominal_bits: Option<f64>,
    with_options: bool,
) -> EffectiveChoice {
    let mut found = EffectiveChoice::default();
    let mut major = Major::new(reader, requisites, all, is_major);
    if major.parts.is_empty() {
        return found;
    }
    let Ok(kept) = major.what_to_keep() else {
        return found;
    };
    major.counter.steps = MOST_STEPS;
    if let Some(bits) = nominal_bits.filter(|_| requisites.are_none()) {
        found.bits = Some((bits, ChoiceMethod::Exact));
    } else if let Ok(ways) = major.count(&kept) {
        found.bits = Some((bits_of(ways), ChoiceMethod::Exact));
    } else if let Ok(Some((bits, margin))) = major.estimate(&kept) {
        found.bits = Some((bits, ChoiceMethod::Sampled));
        found.error_bits = Some(margin);
    }
    found.set_aside = major.set_aside(&kept);
    if with_options {
        major.counter.steps = MOST_STEPS;
        found.options = major.options(reader, &kept);
    }
    found
}

/// The base-2 logarithm of a number of ways.
fn bits_of(ways: u128) -> f64 {
    // A logarithm needs no more digits than an f64 has.
    #[allow(clippy::cast_precision_loss)]
    let ways = ways as f64;
    ways.log2()
}
