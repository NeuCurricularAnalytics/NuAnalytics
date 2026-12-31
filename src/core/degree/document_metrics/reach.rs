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
    /// What comes with a course where a requirement offers it: an option of a pool, or that and
    /// all the courses its path of a `one_of` names. Each effect once.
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
        let mut offer = |effect: Effect, _: &[&str]| offers.push(effect);
        for part in parts {
            each_offer(requisites, lists, part.req, Effect::default(), &mut offer);
        }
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
        let mut offer = |effect: Effect, courses: &[&str]| {
            if !effect.open.meet(blocked) {
                within.extend(courses.iter().map(|course| (*course).to_string()));
            }
        };
        for part in parts {
            each_offer(requisites, lists, part.req, Effect::default(), &mut offer);
        }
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

/// Go through what `req` offers, `with` what comes with all of it: each time some courses and
/// what taking them does.
fn each_offer(
    requisites: &Requisites<'_>,
    lists: &Lists,
    req: &Requirement,
    with: Effect,
    offer: &mut impl FnMut(Effect, &[&str]),
) {
    if is_open(req) {
        return;
    }
    if req.req_type != RequirementType::OneOf {
        for option in &lists.get(req).options {
            offer_option(requisites, option, with, offer);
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
        let with = with.with(effect_of(requisites, &fixed));
        offer(with, &fixed);
        for option in either {
            offer_option(requisites, option, with, offer);
        }
        let others = path.requirements.iter();
        for nested in others.filter(|req| req.req_type != RequirementType::All) {
            each_offer(requisites, lists, nested, with, offer);
        }
    }
}

/// Offer an option `with` what comes with it: each course of a `{A, B}` on its own.
fn offer_option(
    requisites: &Requisites<'_>,
    option: &CourseReference,
    with: Effect,
    offer: &mut impl FnMut(Effect, &[&str]),
) {
    let courses = option.courses();
    let together = if option.is_equivalent() {
        1
    } else {
        courses.len()
    };
    for courses in courses.chunks(together.max(1)) {
        offer(with.with(effect_of(requisites, courses)), courses);
    }
}

/// What taking `courses` does.
fn effect_of(requisites: &Requisites<'_>, courses: &[&str]) -> Effect {
    let met: Needs = courses.iter().map(|c| requisites.meets(c)).collect();
    let others = courses.iter().filter(|c| !requisites.is_everyones(c));
    let needs: Needs = others.map(|c| requisites.needs(c)).collect();
    Effect {
        met,
        open: needs.without(met),
        added: 0,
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
