//! What each course of a degree needs before or with it, as far as not everyone has it.
//!
//! A course's prerequisites and corequisites are read as a list of needs that must all be met,
//! each by any one of some courses: "A and (B or C)" is the needs A, and B or C. A course that
//! no requirement offers can meet a need too, once it is added to the degree's courses.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::effects::Effect;
use super::needs::{Needs, MOST_NEEDS};
use crate::core::models::course::Course;
use crate::core::prerequisite_parser::{parse_to_ast, PrereqExpr};

/// The most needs one course's requisites may come to: "(A and B) or (C and D)" is four, and
/// every further alternative multiplies them.
const MOST_NEEDS_OF_ONE: usize = 1_000;

/// How many courses may be compared to read one degree's needs, which keeps a made-up one
/// short. Real ones take some thousands.
const MOST_COMPARISONS: usize = 10_000_000;

/// How many comparisons it is worth to write down one course.
const TO_WRITE_ONE: usize = 10;

/// One need: the courses that meet it, any one of which will do.
type AnyOf = BTreeSet<String>;

/// The requisites of a degree's courses.
pub(super) struct Requisites<'a> {
    courses: &'a HashMap<String, Course>,
    /// The groups of interchangeable courses, and those each course is in.
    interchangeable: Vec<BTreeSet<String>>,
    groups_of: HashMap<String, Vec<usize>>,
    /// Courses every student takes for a requirement.
    everyone: HashSet<String>,
    /// Courses that some requirement offers or asks for.
    offered: HashSet<String>,
    /// Courses that no requirement offers and that every student needs, whatever they choose.
    added: BTreeSet<String>,
    /// The needs of each course that not every student takes.
    needs: HashMap<String, Needs>,
    /// The needs each course meets.
    meets: HashMap<String, Needs>,
    /// The courses every student takes with a need that not every student has met, in name
    /// order.
    needs_of_everyone: Vec<(String, Needs)>,
    /// The needs, by number.
    numbered: Vec<AnyOf>,
}

impl<'a> Requisites<'a> {
    /// Read the requisites of a degree with these `courses`, which every student takes some of
    /// (`everyone`) and whose requirements offer others. `None` when they are too many or too
    /// tangled to keep apart.
    pub(super) fn new(
        courses: &'a HashMap<String, Course>,
        interchangeable: Vec<HashSet<String>>,
        everyone: HashSet<String>,
        offered: HashSet<String>,
    ) -> Option<Self> {
        // Each group once, and not once for each of its courses.
        let groups = interchangeable.into_iter().map(BTreeSet::from_iter);
        let groups: BTreeSet<BTreeSet<String>> = groups.collect();
        let interchangeable: Vec<BTreeSet<String>> = groups.into_iter().collect();
        let mut groups_of: HashMap<String, Vec<usize>> = HashMap::new();
        for (number, group) in interchangeable.iter().enumerate() {
            for course in group {
                groups_of.entry(course.clone()).or_default().push(number);
            }
        }
        let mut read = Self {
            courses,
            interchangeable,
            groups_of,
            everyone,
            offered,
            added: BTreeSet::new(),
            needs: HashMap::new(),
            meets: HashMap::new(),
            needs_of_everyone: Vec::new(),
            numbered: Vec::new(),
        };
        read.number_needs()?;
        Some(read)
    }

    /// Give every need a number, in an order that does not change from run to run.
    fn number_needs(&mut self) -> Option<()> {
        let mut left = MOST_COMPARISONS;
        let concerned: BTreeSet<&String> = self.offered.union(&self.everyone).collect();
        let mut needs: Vec<(String, Vec<AnyOf>)> = Vec::new();
        for course in concerned {
            needs.push((course.clone(), self.needs_stated(course, &mut left)?));
        }

        // What everyone needs and no requirement offers is added whatever a student chooses. One
        // course is as good as taken. Of several, any will do, and that need is met.
        let of_everyone = needs.iter().filter(|(c, _)| self.everyone.contains(c));
        let is_offered = |need: &AnyOf| need.iter().any(|c| self.is_in_degree(c));
        let not_offered =
            of_everyone.flat_map(|(_, needs)| needs.iter().filter(|n| !is_offered(n)));
        let (one, several): (Vec<&AnyOf>, Vec<&AnyOf>) = not_offered.partition(|n| n.len() == 1);
        let several: HashSet<AnyOf> = several.into_iter().cloned().collect();
        let added = one.into_iter().flatten().cloned().collect();
        self.added = added;

        let mut numbers: HashMap<AnyOf, usize> = HashMap::new();
        for (course, mut unmet) in needs {
            unmet.retain(|need| !need.iter().any(|c| self.everyone_has(c)));
            left =
                left.checked_sub(unmet.iter().map(BTreeSet::len).sum::<usize>() * several.len())?;
            // What everyone has to meet in any case costs a course that needs it nothing more.
            let is_theirs = self.everyone.contains(&course);
            unmet.retain(|need| {
                let mut theirs = several.iter().filter(|s| s.is_subset(need));
                !theirs.any(|s| !is_theirs || s != need)
            });
            let mut own = Needs::NONE;
            for need in unmet {
                let next = numbers.len();
                let number = *numbers.entry(need).or_insert(next);
                if number >= MOST_NEEDS {
                    return None;
                }
                own = own | Needs::one(number);
            }
            if !is_theirs {
                self.needs.insert(course, own);
            } else if !own.is_empty() {
                self.needs_of_everyone.push((course, own));
            }
        }
        self.numbered = vec![AnyOf::new(); numbers.len()];
        for (need, number) in numbers {
            for course in &need {
                let meets = self.meets.entry(course.clone()).or_default();
                *meets = *meets | Needs::one(number);
            }
            self.numbered[number] = need;
        }
        Some(())
    }

    /// The needs a course states. `None` when it takes more comparisons than are `left`.
    fn needs_stated(&self, course: &str, left: &mut usize) -> Option<Vec<AnyOf>> {
        let mut needs = Vec::new();
        for expression in self.expressions(course) {
            needs.extend(self.all_of(&expression, course, left)?);
        }
        smallest(needs, left)
    }

    /// What a course states it needs before or with it.
    pub(super) fn expressions(&self, course: &str) -> Vec<PrereqExpr> {
        let Some(course) = self.courses.get(course) else {
            return Vec::new();
        };
        let before = course.prerequisites_raw.iter();
        let with = course
            .corequisites
            .iter()
            .chain(&course.strict_corequisites);
        before
            .chain(with)
            .filter_map(|raw| parse_to_ast(raw))
            .collect()
    }

    /// `expression` as needs that must all be met. An equivalent of a course does as well as
    /// the course, but `dependent`, whose requisite it is, never meets its own.
    fn all_of(
        &self,
        expression: &PrereqExpr,
        dependent: &str,
        left: &mut usize,
    ) -> Option<Vec<AnyOf>> {
        match expression {
            PrereqExpr::Course(course) if course == dependent => Some(Vec::new()),
            PrereqExpr::Course(course) => {
                let number = 1 + self.equivalents_of(course).count();
                *left = left.checked_sub(number.saturating_mul(TO_WRITE_ONE))?;
                let mut any: AnyOf = self.equivalents_of(course).map(str::to_string).collect();
                any.insert(course.clone());
                any.remove(dependent);
                Some(vec![any])
            }
            PrereqExpr::All(parts) => {
                let mut needs = Vec::new();
                for part in parts {
                    needs.extend(self.all_of(part, dependent, left)?);
                }
                smallest(needs, left)
            }
            PrereqExpr::Any(parts) => {
                let mut needs = vec![AnyOf::new()];
                for part in parts {
                    let others = self.all_of(part, dependent, left)?;
                    if needs.len().saturating_mul(others.len()) > MOST_NEEDS_OF_ONE {
                        return None;
                    }
                    let either = needs
                        .iter()
                        .flat_map(|need| others.iter().map(move |o| need | o));
                    needs = smallest(either.collect(), left)?;
                }
                Some(needs)
            }
        }
    }

    /// The courses interchangeable with `course`, itself among them. One can come twice.
    pub(super) fn equivalents_of(&self, course: &str) -> impl Iterator<Item = &str> {
        let groups = self.groups_of.get(course).into_iter().flatten();
        let courses = groups.flat_map(|&group| &self.interchangeable[group]);
        courses.map(String::as_str)
    }

    /// Whether no course needs anything that not every student has.
    pub(super) const fn are_none(&self) -> bool {
        self.numbered.is_empty()
    }

    /// What taking `courses` together does: the needs they meet, and those they have. A course
    /// every student takes has none here, as those are in [`Self::needs_of_everyone`].
    pub(super) fn effect_of(&self, courses: &[&str]) -> Effect {
        let met = courses.iter().map(|course| self.meets(course)).collect();
        let needs: Needs = courses.iter().map(|course| self.needs(course)).collect();
        Effect {
            met,
            open: needs.without(met),
            added: 0,
        }
    }

    /// What a course needs that not every student has. Nothing for one every student takes.
    pub(super) fn needs(&self, course: &str) -> Needs {
        self.needs.get(course).copied().unwrap_or_default()
    }

    /// The needs a course meets.
    pub(super) fn meets(&self, course: &str) -> Needs {
        self.meets.get(course).copied().unwrap_or_default()
    }

    /// The courses that meet a need, by its number.
    pub(super) fn courses_for(&self, need: usize) -> &BTreeSet<String> {
        &self.numbered[need]
    }

    /// How many different needs there are.
    pub(super) const fn len(&self) -> usize {
        self.numbered.len()
    }

    /// Whether every student takes the course for a requirement.
    pub(super) fn is_everyones(&self, course: &str) -> bool {
        self.everyone.contains(course)
    }

    /// Whether every student takes the course, or has to add it.
    pub(super) fn everyone_has(&self, course: &str) -> bool {
        self.everyone.contains(course) || self.added.contains(course)
    }

    /// Whether some requirement offers the course or asks for it.
    pub(super) fn is_in_degree(&self, course: &str) -> bool {
        self.offered.contains(course) || self.everyone.contains(course)
    }

    /// The courses every student takes, in name order.
    pub(super) fn everyones(&self) -> BTreeSet<&str> {
        self.everyone.iter().map(String::as_str).collect()
    }

    /// The courses every student has to add, whatever they choose.
    pub(super) const fn added(&self) -> &BTreeSet<String> {
        &self.added
    }

    /// The courses every student takes with a need that not every student has met, in name
    /// order.
    pub(super) fn needs_of_everyone(&self) -> &[(String, Needs)] {
        &self.needs_of_everyone
    }
}

/// `needs` without those that another one implies: who has B has "A or B". `None` when it
/// takes more comparisons of courses than are `left`.
fn smallest(mut needs: Vec<AnyOf>, left: &mut usize) -> Option<Vec<AnyOf>> {
    let courses: usize = needs.iter().map(BTreeSet::len).sum();
    *left = left.checked_sub(needs.len().saturating_mul(courses))?;
    needs.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    let mut kept: Vec<AnyOf> = Vec::new();
    for need in needs {
        if !kept.iter().any(|smaller| smaller.is_subset(&need)) {
            kept.push(need);
        }
    }
    Some(kept)
}
