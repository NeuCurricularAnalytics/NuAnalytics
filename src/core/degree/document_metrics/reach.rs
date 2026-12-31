//! What can be had without a course from outside the degree.

use std::collections::{BTreeSet, HashSet};

use super::credits::Part;
use super::effects::Effect;
use super::filling::{Counter, TooMany};
use super::lists::Lists;
use super::needs::Needs;
use super::pool::is_open;
use super::requisites::Requisites;
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

/// Which needs the courses the degree offers can meet.
pub(super) struct Reach {
    /// What comes with a course where a requirement offers it. Each effect once.
    offers: Vec<Effect>,
    /// The needs that can only be met with a course from outside the degree, for them or for
    /// all that meets them.
    blocked: Needs,
    /// The offered courses that need nothing from outside, nor what comes with them.
    within: HashSet<String>,
}

impl Reach {
    pub(super) fn new(counter: &mut Counter<'_>, parts: &[&Part<'_>]) -> Result<Self, TooMany> {
        let (requisites, lists) = (counter.requisites, counter.lists);
        let mut offers = Vec::new();
        each_offer(requisites, lists, parts, &mut |offer| {
            offers.push(offer.effect);
        });
        offers.sort_unstable();
        offers.dedup();
        let all: Needs = (0..requisites.len()).map(Needs::one).collect();
        let mut blocked = Needs::NONE;
        loop {
            counter.spend(1 + offers.len() / 8)?;
            let free = offers.iter().filter(|offer| !offer.open.meet(blocked));
            let met: Needs = free.map(|offer| offer.met).collect();
            let before = std::mem::replace(&mut blocked, all.without(met));
            if blocked == before {
                break;
            }
        }
        let mut within = HashSet::new();
        each_offer(requisites, lists, parts, &mut |offer| {
            if !offer.effect.open.meet(blocked) {
                within.extend(offer.courses.iter().map(|course| (*course).to_string()));
            }
        });
        Ok(Self {
            offers,
            blocked,
            within,
        })
    }

    pub(super) const fn blocked(&self) -> Needs {
        self.blocked
    }

    /// Whether the degree offers the course with all it needs.
    pub(super) fn is_within(&self, course: &str) -> bool {
        self.within.contains(course)
    }

    /// The courses from outside the degree that `needs` could be met with, themselves or by way
    /// of a course that the degree offers, in name order.
    pub(super) fn outside(
        &self,
        needs: Needs,
        counter: &mut Counter<'_>,
    ) -> Result<Vec<String>, TooMany> {
        let requisites = counter.requisites;
        let mut found: BTreeSet<&String> = BTreeSet::new();
        let mut seen = Needs::NONE;
        let mut next = needs & self.blocked;
        while !next.is_empty() {
            counter.spend(1 + self.offers.len() / 8)?;
            seen = seen | next;
            let courses = next.numbers().flat_map(|need| requisites.courses_for(need));
            found.extend(courses.filter(|course| !requisites.is_in_degree(course)));
            let offers = self.offers.iter().filter(|offer| offer.met.meet(next));
            let further: Needs = offers.map(|offer| offer.open & self.blocked).collect();
            next = further.without(seen);
        }
        Ok(found.into_iter().cloned().collect())
    }
}

/// Some courses that a requirement offers together: an option of a pool, or the courses a path
/// of a `one_of` names. What a path offers comes with those.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Offer<'c> {
    pub courses: &'c [&'c str],
    /// What taking them does, with all that comes with them.
    pub effect: Effect,
    /// All that those need, what they meet among themselves included.
    pub asks: Needs,
}

/// Go through what the requirements of a degree offer.
pub(super) fn each_offer(
    requisites: &Requisites<'_>,
    lists: &Lists,
    parts: &[&Part<'_>],
    take: &mut impl FnMut(Offer<'_>),
) {
    for part in parts {
        offers_of(requisites, lists, part.req, Offer::default(), take);
    }
}

/// Go through what `req` offers, together `with` what comes with all of it.
fn offers_of(
    requisites: &Requisites<'_>,
    lists: &Lists,
    req: &Requirement,
    with: Offer<'_>,
    take: &mut impl FnMut(Offer<'_>),
) {
    if is_open(req) {
        return;
    }
    if req.req_type != RequirementType::OneOf {
        for option in &lists.get(req).options {
            offer_option(requisites, option, with, take);
        }
        return;
    }
    for path in req.options.iter().flatten() {
        let named = named_in(lists, &path.requirements);
        let (either, fixed): (Vec<_>, Vec<_>) = named.into_iter().partition(|e| e.is_equivalent());
        let fixed: Vec<&str> = fixed
            .into_iter()
            .flat_map(CourseReference::courses)
            .collect();
        let mut with = together(requisites, &fixed, with);
        // One course of each `{A, B}` comes too, and what it needs may be needed.
        let either_asks = either.iter().flat_map(|option| option.courses());
        let either_asks: Needs = either_asks.map(|course| requisites.needs(course)).collect();
        with.asks = with.asks | either_asks;
        take(with);
        for option in either {
            offer_option(requisites, option, with, take);
        }
        let others = path.requirements.iter();
        for nested in others.filter(|req| req.req_type != RequirementType::All) {
            offers_of(requisites, lists, nested, with, take);
        }
    }
}

/// Offer an option `with` what comes with it: each course of a `{A, B}` on its own.
fn offer_option(
    requisites: &Requisites<'_>,
    option: &CourseReference,
    with: Offer<'_>,
    take: &mut impl FnMut(Offer<'_>),
) {
    let courses = option.courses();
    let number = if option.is_equivalent() {
        1
    } else {
        courses.len().max(1)
    };
    for courses in courses.chunks(number) {
        take(together(requisites, courses, with));
    }
}

/// `courses` together `with` what comes with them.
fn together<'c>(requisites: &Requisites<'_>, courses: &'c [&'c str], with: Offer<'_>) -> Offer<'c> {
    let needs: Needs = courses
        .iter()
        .map(|course| requisites.needs(course))
        .collect();
    Offer {
        courses,
        effect: with.effect.with(requisites.effect_of(courses)),
        asks: with.asks | needs,
    }
}

/// The entries of the lists among `requirements`, which a path of a `one_of` names.
pub(super) fn named_in<'a>(
    lists: &'a Lists,
    requirements: &[Requirement],
) -> Vec<&'a CourseReference> {
    let named = requirements
        .iter()
        .filter(|req| req.req_type == RequirementType::All && !is_open(req));
    named.flat_map(|req| &lists.get(req).options).collect()
}
