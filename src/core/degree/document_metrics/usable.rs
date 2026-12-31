//! Which options of a major can be used, and what every student needs that no choice gives
//! them.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use super::effective::Major;
use super::effects::{Effects, Scope};
use super::filling::{Focus, Pick, Search, TooMany};
use super::lists::{distinct, Lists};
use super::needs::Needs;
use super::pool::PoolReader;
use super::reach::{named_in, Reach};
use super::wording::Wording;
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

/// The most that may be written about the options of one degree, and about the courses that
/// needs lead to outside it, in characters. Real ones take up to about 20,000.
const MOST_TEXT: usize = 500_000;

/// The room each option and each course named for it takes in a report, besides its text.
const ROOM_FOR_ONE: usize = 100;

/// Whether an option of the major can be taken with what else is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Works {
    /// What it needs is there whatever else is chosen.
    Every,
    /// With some of the other choices.
    Some,
    /// With none of them.
    No,
}

/// Why an option does not work with every other choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Because {
    /// It needs a course from outside the degree, itself or by way of a course it needs.
    OutsideDegree,
    /// It needs a course that a student has with some of the other choices.
    OtherChoice,
    /// It cannot be taken with all it needs, as when both are in the same pick of one.
    NotTogether,
    /// With it, another course lacks what that needs: it, or what it needs, takes the place of
    /// a course the rest of the major needs.
    LeavesOutNeeded,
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
    /// The option, a `[A, B]` or `{A, B}` with its courses in name order, or the name of a path.
    pub option: String,
    /// `some` or `no`.
    pub works: Works,
    /// Why not always.
    pub because: Because,
    /// What it needs that not every student has, such as `MATH256 | MATH261`. Of a path, what
    /// the courses it names need.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// For one that needs something from outside the degree: the courses that would do, of
    /// which it needs one or more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<String>,
}

/// Needs of a course every student takes that are not met whatever is chosen, or not on some
/// of the ways that count. A course can have both kinds, in two of these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetAside {
    /// The course.
    pub of: String,
    /// What it needs, all of it.
    pub needs: Vec<String>,
    /// Whether no requirement offers it. Otherwise the degree does, but not every way that
    /// counts has it.
    pub outside_degree: bool,
    /// Where the degree offers it but not what that needs in turn: the courses from outside
    /// that would do, of which it takes one or more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<String>,
}

/// How an option fails to work with every other choice. `None` when it does work.
type Fails = Option<(Works, Because)>;

/// What was said of options before, since the same ones are often in more than one pool.
#[derive(Default)]
struct Said<'a> {
    /// What each needs, by its alternatives.
    needs: HashMap<Vec<Vec<&'a str>>, Option<String>>,
    /// The courses from outside the degree for some needs.
    outside: HashMap<Needs, Vec<String>>,
    /// The length of it all in a report.
    length: usize,
}

impl<'a> Major<'a> {
    /// The needs of the courses every student takes that the count is without, and whether
    /// some are missing as it takes too many steps.
    pub(super) fn set_aside(&mut self, reach: &Reach) -> (Vec<SetAside>, bool) {
        let requisites = self.counter.requisites;
        let wording = Wording(requisites);
        let not_offered = requisites.everyones().into_iter().map(|course| SetAside {
            of: course.to_string(),
            needs: wording.not_offered_to(course),
            outside_degree: true,
            outside: Vec::new(),
        });
        let mut found: Vec<SetAside> = not_offered.collect();
        let mut is_cut = false;
        let mut room = MOST_TEXT;
        if self.most_added > 0 {
            for (course, needs) in requisites.needs_of_everyone() {
                let stated = wording.stated_by(course);
                let mut unmet = Vec::new();
                let mut open = Needs::NONE;
                for need in needs.numbers() {
                    let mut courses = requisites.courses_for(need).iter();
                    if !courses.any(|course| requisites.is_in_degree(course)) {
                        continue;
                    }
                    match self.can_be_left(need) {
                        Ok(true) => {
                            unmet.push(wording.need_of(&stated, need));
                            open = open | Needs::one(need);
                        }
                        Ok(false) => {}
                        Err(TooMany) => is_cut = true,
                    }
                }
                unmet.sort_unstable();
                let outside = reach.outside(open, &mut self.counter);
                let outside = outside.ok().filter(|outside| {
                    let size = outside.iter().map(|course| course.len() + ROOM_FOR_ONE);
                    let left = room.checked_sub(size.sum());
                    room = left.unwrap_or(room);
                    left.is_some()
                });
                is_cut |= outside.is_none();
                found.push(SetAside {
                    of: course.clone(),
                    needs: unmet,
                    outside_degree: false,
                    outside: outside.unwrap_or_default(),
                });
            }
        }
        found.retain(|aside| !aside.needs.is_empty());
        found.sort_by(|a, b| {
            let by_course = a.of.cmp(&b.of);
            by_course.then(b.outside_degree.cmp(&a.outside_degree))
        });
        (found, is_cut)
    }

    /// The ids of the requirements that cannot be filled with all they need, whatever is chosen
    /// for the others and whatever those need.
    pub(super) fn incomplete(&mut self) -> Result<Vec<String>, TooMany> {
        let mut found = Vec::new();
        for place in 0..self.own {
            let (req, around) = (self.parts[place].req, self.around[place]);
            let relevant = self.reached_from(self.scopes[place].asks)?;
            let search = Search::any(relevant, 0);
            let own = self.counter.ways(req, None, around, search)?;
            let rest = self.together(Some(place), search.optional())?;
            let both = self.counter.join(&rest, &own, Scope::default(), search)?;
            if both.is_empty() {
                found.push(self.parts[place].id.to_string());
            }
        }
        Ok(found)
    }

    /// Whether some path that counts has no course that meets `need`.
    fn can_be_left(&mut self, need: usize) -> Result<bool, TooMany> {
        let search = Search::any(self.relevant(Needs::NONE)?, self.most_added);
        let search = search.without(Needs::one(need));
        Ok(!self.together(None, search)?.is_empty())
    }

    /// The options of each requirement that leaves a choice, by whether they work, and whether
    /// that is not all of them because it takes too many steps or too much text.
    pub(super) fn options(
        &mut self,
        reader: &PoolReader<'_>,
        reach: &Reach,
    ) -> (Vec<UsableOptions>, bool) {
        let mut found = Vec::new();
        let mut said = Said::default();
        for place in 0..self.own {
            let part = self.parts[place];
            if super::choice::of_requirement(reader, part.req, part.limit).bits > 0.0 {
                let Ok(options) = self.options_of(place, reach, &mut said) else {
                    return (found, true);
                };
                found.push(options);
            }
        }
        (found, false)
    }

    fn options_of(
        &mut self,
        place: usize,
        reach: &Reach,
        said: &mut Said<'a>,
    ) -> Result<UsableOptions, TooMany> {
        let part = self.parts[place];
        let lists = self.counter.lists;
        let mut found = UsableOptions {
            id: part.id.to_string(),
            name: part.req.name.clone(),
            every: 0,
            some: 0,
            no: 0,
            limited: Vec::new(),
        };
        // Options that do the same for the rest work alike, where they have the same place.
        let mut known: HashMap<(usize, Option<Effects>), Fails> = HashMap::new();
        let has_groups =
            part.req.req_type == RequirementType::Select && lists.get(part.req).groups.is_some();
        for (number, choice) in choices_of(part.req, lists).into_iter().enumerate() {
            let effects = self.effects_of(place, choice.pick)?;
            let same_place = match choice.pick {
                Pick::Member(entry, _) => entry,
                Pick::Path(path) => path,
                Pick::Option(_) if has_groups => number,
                Pick::Option(_) => 0,
            };
            let fails = match known.entry((same_place, effects)) {
                Entry::Occupied(known) => *known.get(),
                Entry::Vacant(new) => {
                    let effects = new.key().1.as_ref();
                    let works = self.works(place, choice.pick, effects)?;
                    let fails = (works != Works::Every)
                        .then(|| self.because(place, choice.pick, effects, works, reach));
                    let fails = fails.transpose()?.map(|because| (works, because));
                    *new.insert(fails)
                }
            };
            match fails {
                None => found.every += 1,
                Some((Works::No, _)) => found.no += 1,
                Some(_) => found.some += 1,
            }
            if let Some((works, because)) = fails {
                let limited = self.limited(place, choice, works, because, reach, said)?;
                found.limited.push(limited);
            }
        }
        Ok(found)
    }

    /// Put into words why an option does not always work.
    fn limited(
        &mut self,
        place: usize,
        choice: Choice<'a>,
        works: Works,
        because: Because,
        reach: &Reach,
        said: &mut Said<'a>,
    ) -> Result<LimitedOption, TooMany> {
        let outside = if because == Because::OutsideDegree {
            match said
                .outside
                .entry(self.needs_blocked(place, &choice, reach))
            {
                Entry::Occupied(known) => known.get().clone(),
                Entry::Vacant(new) => {
                    let outside = reach.outside(*new.key(), &mut self.counter)?;
                    new.insert(outside).clone()
                }
            }
        } else {
            Vec::new()
        };
        let wording = Wording(self.counter.requisites);
        let needs = match said.needs.entry(choice.alternatives) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(new) => {
                let needs = wording.needs_of(new.key(), reach);
                new.insert(needs).clone()
            }
        };
        let limited = LimitedOption {
            option: choice.text,
            works,
            because,
            needs,
            outside,
        };
        let own = std::iter::once(&limited.option).chain(&limited.needs);
        let written = own.chain(&limited.outside);
        said.length += written.map(|text| text.len() + ROOM_FOR_ONE).sum::<usize>();
        if said.length > MOST_TEXT {
            return Err(TooMany);
        }
        Ok(limited)
    }

    /// What taking one option does: the best of the ways to fill it. `None` when there is none
    /// that could count.
    fn effects_of(&mut self, place: usize, pick: Pick<'_>) -> Result<Option<Effects>, TooMany> {
        let relevant = match pick {
            Pick::Path(_) => self.relevant(Needs::NONE)?,
            _ => Needs::ALL,
        };
        let search = Search::any(relevant, self.most_added);
        let around = self.around[place];
        let Some(mut effects) = self.effects_with(place, pick, search, around)? else {
            return Ok(None);
        };
        // What nothing on a path with it can ask for makes no difference.
        let relevant = self.relevant(Scope::of([&effects]).asks)?;
        for effect in &mut effects.0 {
            effect.met = effect.met & relevant;
        }
        Ok(Some(Effects::best_of(effects.0)))
    }

    /// [`Self::effects_of`] in a `search`, beside what is `around`.
    fn effects_with(
        &mut self,
        place: usize,
        pick: Pick<'_>,
        search: Search,
        around: Scope,
    ) -> Result<Option<Effects>, TooMany> {
        match pick {
            Pick::Option(option) => self.counter.option(option, search),
            Pick::Member(_, course) => self.counter.member(course, search),
            Pick::Path(path) => {
                let req = self.parts[place].req;
                let option = req.options.iter().flatten().nth(path);
                let ways = option.map(|option| self.counter.path(option, around, search));
                Ok(ways.transpose()?.and_then(|ways| ways.into_keys().next()))
            }
        }
    }

    /// Whether an option works: with none of the other choices, when it is on no path that
    /// counts; whatever else is chosen, when the rest cannot be chosen without what it needs.
    fn works(
        &mut self,
        place: usize,
        pick: Pick<'_>,
        effects: Option<&Effects>,
    ) -> Result<Works, TooMany> {
        let Some(effects) = effects else {
            return Ok(Works::No);
        };
        let focus = Focus { pick, effects };
        let relevant = self.relevant(Scope::of([effects]).asks)?;
        if !self.is_possible_with(place, focus, Search::any(relevant, self.most_added))? {
            return Ok(Works::No);
        }
        // It fails when each of its alternatives lacks something. One that has a course added
        // lacks that in any case.
        let mut lacking: BTreeSet<Needs> = BTreeSet::from([Needs::NONE]);
        for effect in effects.0.iter().filter(|effect| effect.added == 0) {
            let each_open = effect.open.len() as usize;
            self.counter
                .spend(lacking.len().saturating_mul(each_open))?;
            let mut each = BTreeSet::new();
            for so_far in lacking {
                if so_far.meet(effect.open) {
                    each.insert(so_far);
                } else {
                    let needs = effect.open.numbers().map(Needs::one);
                    each.extend(needs.map(|need| so_far | need));
                }
            }
            lacking = each;
        }
        for needs in lacking {
            if self.can_do_without(needs, place, pick)? {
                return Ok(Works::Some);
            }
        }
        Ok(Works::Every)
    }

    /// Whether a `search` finds a path that takes the option in `focus` for requirement
    /// `place`.
    fn is_possible_with(
        &mut self,
        place: usize,
        focus: Focus<'_>,
        search: Search,
    ) -> Result<bool, TooMany> {
        let rest = self.together(Some(place), search)?;
        let (req, around) = (self.parts[place].req, self.around[place]);
        let own = self.counter.ways(req, Some(focus), around, search)?;
        let nothing = Scope::default();
        let joined = self.counter.join(&rest, &own, nothing, search)?;
        Ok(!joined.is_empty())
    }

    /// Whether every requirement of the degree can be filled without a course that meets a
    /// `banned` need, taking the option `pick` for requirement `place`. Whether those courses
    /// have their own requisites does not matter: it is what a student could choose.
    fn can_do_without(
        &mut self,
        banned: Needs,
        place: usize,
        pick: Pick<'_>,
    ) -> Result<bool, TooMany> {
        let search = Search::any(Needs::NONE, 0).optional().without(banned);
        for other in 0..self.parts.len() {
            let is_none = if other == place {
                let focus = Focus {
                    pick,
                    effects: &Effects::none(),
                };
                let req = self.parts[place].req;
                let nothing = Scope::default();
                let ways = self.counter.ways(req, Some(focus), nothing, search)?;
                ways.is_empty()
            } else {
                self.ways(other, search)?.is_empty()
            };
            if is_none {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Why an option does not work with every other choice.
    fn because(
        &mut self,
        place: usize,
        pick: Pick<'_>,
        effects: Option<&Effects>,
        works: Works,
        reach: &Reach,
    ) -> Result<Because, TooMany> {
        let within = Search::any(Needs::ALL.without(reach.blocked()), 0);
        let from_degree = self.effects_with(place, pick, within, Scope::EVERYTHING)?;
        if from_degree.is_none() {
            return Ok(Because::OutsideDegree);
        }
        let Some(effects) = effects else {
            return Ok(Because::NotTogether);
        };
        // With all it needs, whatever the rest needs.
        let relevant = self.reached_from(Scope::of([effects]).asks)?;
        let search = Search::any(relevant, 0).optional();
        let focus = Focus { pick, effects };
        if !self.is_possible_with(place, focus, search)? {
            return Ok(Because::NotTogether);
        }
        Ok(if works == Works::No {
            Because::LeavesOutNeeded
        } else {
            Because::OtherChoice
        })
    }

    /// The needs of an option that can only be met with a course from outside the degree.
    fn needs_blocked(&self, place: usize, choice: &Choice<'_>, reach: &Reach) -> Needs {
        let requisites = self.counter.requisites;
        let named = choice.alternatives.iter();
        let needs: Needs = named.map(|one| requisites.effect_of(one).open).collect();
        let needs = needs & reach.blocked();
        if let (true, Pick::Path(path)) = (needs.is_empty(), choice.pick) {
            // What it leaves to choose is what needs something.
            let path = self.parts[place].req.options.iter().flatten().nth(path);
            let nested = path.into_iter().flat_map(|path| &path.requirements);
            let asks = nested.map(|req| self.counter.scope_of(req).asks);
            return asks.collect::<Needs>() & reach.blocked();
        }
        needs
    }
}

/// One of the options a requirement leaves a student to choose from, to report.
struct Choice<'a> {
    pick: Pick<'a>,
    text: String,
    /// The courses it takes, for each of its alternatives. Of a path of a `one_of`, those it
    /// names.
    alternatives: Vec<Vec<&'a str>>,
}

/// The options of a requirement: those of a pool, the courses of each `{A, B}` in a list, or
/// the paths of a `one_of`.
fn choices_of<'a>(req: &Requirement, lists: &'a Lists) -> Vec<Choice<'a>> {
    match req.req_type {
        RequirementType::Select => {
            let options = lists.get(req).options.iter();
            let choices = options.map(|option| Choice {
                pick: Pick::Option(option),
                text: as_written(option),
                alternatives: if option.is_equivalent() {
                    let courses = option.courses().into_iter();
                    courses.map(|course| vec![course]).collect()
                } else {
                    vec![option.courses()]
                },
            });
            choices.collect()
        }
        RequirementType::All => {
            let entries = lists.get(req).options.iter().enumerate();
            let entries = entries.filter(|(_, entry)| entry.is_equivalent());
            let choices = entries
                .map(|(place, entry)| (place, distinct(entry)))
                .filter(|(_, courses)| courses.len() > 1)
                .flat_map(|(place, courses)| {
                    courses.into_iter().map(move |course| Choice {
                        pick: Pick::Member(place, course),
                        text: course.to_string(),
                        alternatives: vec![vec![course]],
                    })
                });
            choices.collect()
        }
        RequirementType::OneOf => {
            let paths = req.options.iter().flatten().enumerate();
            let choices = paths.map(|(place, path)| {
                let named = named_in(lists, &path.requirements).into_iter();
                let named = named.filter(|entry| !entry.is_equivalent());
                Choice {
                    pick: Pick::Path(place),
                    text: path.name.clone(),
                    alternatives: vec![named.flat_map(CourseReference::courses).collect()],
                }
            });
            choices.collect()
        }
    }
}

/// An option as [`LimitedOption::option`] has it.
fn as_written(option: &CourseReference) -> String {
    let courses = option.courses().join(", ");
    match option {
        CourseReference::Single(_) => courses,
        CourseReference::Bundle(_) => format!("[{courses}]"),
        CourseReference::Equivalent(_) => format!("{{{courses}}}"),
    }
}
