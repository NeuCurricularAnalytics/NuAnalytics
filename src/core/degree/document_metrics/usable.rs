//! Which options of a major can be used, and which needs none of them meets.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use serde::Serialize;

use super::effective::{Kept, Major};
use super::effects::{Effects, Scope, Ways};
use super::filling::{distinct, lists_of, Focus, Keep, List, Look, Pick, TooMany};
use super::pool::PoolReader;
use super::requisites::{joined, Needs};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::prerequisite_parser::PrereqExpr;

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

impl Major<'_> {
    /// The needs that no path meets, by whose they are.
    pub(super) fn set_aside(&self, kept: &Kept<'_>) -> Vec<SetAside> {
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
        let mut found: Vec<String> = Vec::new();
        let lists: Vec<Rc<List>> = lists_of(req)
            .iter()
            .map(|req| self.counter.read(req))
            .collect();
        let options = lists.iter().flat_map(|list| &list.options);
        for course in options.flat_map(CourseReference::courses) {
            if requisites.is_everyones(course) {
                continue;
            }
            for need in requisites.what_is_needed(&[course]) {
                let text = need.to_expression_string();
                let counts = !only_outside || !requisites.can_be_met(&need);
                if counts && !found.contains(&text) {
                    found.push(text);
                }
            }
        }
        found
    }

    /// The options of each requirement that leaves a choice, by whether they work. Left out
    /// from where it would take too many steps.
    pub(super) fn options(
        &mut self,
        reader: &PoolReader<'_>,
        kept: &Kept<'_>,
    ) -> Vec<UsableOptions> {
        let mut found = Vec::new();
        for place in 0..self.parts.len() {
            let part = self.parts[place];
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
        let entries = match part.req.req_type {
            RequirementType::OneOf => Vec::new(),
            _ => self.counter.read(part.req).options.clone(),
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
        for (place_in_pool, choice) in choices_of(part.req, &entries).into_iter().enumerate() {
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
        let rest = match rests.entry(look) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert(self.together(kept, Some(place), look)?),
        };
        let part = self.parts[place];
        let around = self.counter.around(part.req);
        let keep = kept.requirements[place];
        self.counter.look = look;
        let own = (self.counter).ways(part.req, keep, Some(focus), around)?;
        let joined = (self.counter).join(rest, &own, Scope::default())?;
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
                ways.ways(part.req, Keep::Nothing, Some(focus), around)?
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
