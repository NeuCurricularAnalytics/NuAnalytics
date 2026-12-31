//! The ways to take courses from a pool that is divided into groups.
//!
//! "One course from each of two of these areas" is met by courses that cover two areas, and
//! not by any two courses of the pool. A course that is in two areas counts for one of them,
//! whichever serves.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use fastrand::Rng;

use super::FromClause;

/// The most steps taken to list every choice of a pool. Groups that share courses give one
/// choice in many ways, so a document can ask for far more steps than it has choices.
const MOST_STEPS: usize = 100_000;

/// The largest choice that is listed and not drawn: listing goes one call deeper for each
/// course. Real requirements take ten or fewer.
const MOST_LISTED_SIZE: usize = 100;

/// How many orders of the groups are tried to cover as many as are asked for.
const MOST_ORDERS: usize = 50;

/// How many courses may still be looked at to list and to draw choices: one amount for all the
/// pools of a degree, which can be many.
#[derive(Debug)]
pub(super) struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(20_000_000)
    }
}

impl Budget {
    /// Takes `courses` off, and says whether there were as many.
    pub(super) const fn spend(&mut self, courses: usize) -> bool {
        let is_enough = self.0 >= courses;
        self.0 = self.0.saturating_sub(courses);
        is_enough
    }
}

/// How many of a pool's groups a choice has to cover, and with how many courses each.
#[derive(Debug, Clone)]
pub struct GroupRule {
    groups: Vec<Vec<String>>,
    required: usize,
    per_group: usize,
}

impl GroupRule {
    /// The rule of a pool, when it has groups.
    pub(super) fn of(from: &FromClause) -> Option<Self> {
        let (required, per_group) = from.groups_asked()?;
        let groups = from.groups.iter().flatten();
        Some(Self {
            groups: groups.map(|group| group.courses.clone()).collect(),
            required,
            per_group,
        })
    }

    /// The fewest courses that cover the groups.
    pub(super) const fn least(&self) -> usize {
        self.required.saturating_mul(self.per_group)
    }

    /// The rule for the items of a pool, by their places in it.
    pub(super) fn placed<'a>(&self, pool: impl ExactSizeIterator<Item = &'a String>) -> Placed {
        let count = pool.len();
        let at: HashMap<&String, usize> = pool.enumerate().map(|(i, item)| (item, i)).collect();
        let members_of = |group: &Vec<String>| {
            let places = group.iter().filter_map(|course| at.get(course).copied());
            let mut members: Vec<usize> = places.collect();
            members.sort_unstable();
            members.dedup();
            members
        };
        Placed {
            members: self.groups.iter().map(members_of).collect(),
            required: self.required,
            per_group: self.per_group,
            count,
        }
    }

    /// A choice of `size` courses that has those of `kept` it can, and others of `pool` for the
    /// groups they do not cover.
    pub(super) fn complete(&self, kept: &[String], pool: &[&String], size: usize) -> Vec<String> {
        let others = pool.iter().copied().filter(|item| !kept.contains(item));
        let items: Vec<&String> = kept.iter().chain(others).collect();
        let placed = self.placed(items.iter().copied());
        let in_order: Vec<usize> = (0..items.len()).collect();
        // The kept courses are the first items.
        let groups = placed.groups_by_first(kept.len());
        let (mut taken, _) = placed.cover(&groups, &in_order, size);
        fill(&mut taken, &in_order, size);
        taken.into_iter().map(|item| items[item].clone()).collect()
    }

    /// The choices of `size` courses, the preferred one first, and whether there were more than
    /// `cap` so that these are a sample. `pool` is in order of preference.
    pub(super) fn choices(
        &self,
        pool: &[String],
        size: usize,
        cap: usize,
        budget: &mut Budget,
    ) -> (Vec<Vec<String>>, bool) {
        let placed = self.placed(pool.iter());
        let mut groups: Vec<usize> = (0..placed.members.len()).collect();
        let mut items: Vec<usize> = (0..pool.len()).collect();
        let draw = |groups: &[usize], items: &[usize]| {
            let (mut taken, _) = placed.cover(groups, items, size);
            fill(&mut taken, items, size);
            taken
        };
        let preferred = draw(&groups, &items);

        let mut listing = Listing {
            placed: &placed,
            pool: &items,
            size,
            cap,
            steps: 0,
            found: Found::with(preferred.clone()),
        };
        let all_listed = size <= MOST_LISTED_SIZE && listing.list();
        let mut has_budget = budget.spend(listing.steps.saturating_mul(size));
        let mut found = listing.found;
        if !all_listed {
            found = Found::with(preferred);
            // Seeded from the pool's shape, so a degree is analyzed the same way every time.
            let mut rng = Rng::with_seed(0x6EED_0000 ^ ((pool.len() as u64) << 16) ^ size as u64);
            // Bounded: a few choices can be far likelier than the rest.
            for _ in 0..cap.saturating_mul(20) {
                has_budget = has_budget && budget.spend(placed.a_draw());
                if found.choices.len() >= cap || !has_budget {
                    break;
                }
                rng.shuffle(&mut groups);
                rng.shuffle(&mut items);
                found.add(draw(&groups, &items));
            }
        }
        let named = |choice: Vec<usize>| choice.into_iter().map(|i| pool[i].clone()).collect();
        let choices = found.choices.into_iter().map(named).collect();
        (choices, !all_listed)
    }
}

/// Adds the first of `items` that are not taken, up to `size` courses.
fn fill(taken: &mut Vec<usize>, items: &[usize], size: usize) {
    let has: HashSet<usize> = taken.iter().copied().collect();
    let rest = items.iter().copied().filter(|item| !has.contains(item));
    taken.extend(rest.take(size.saturating_sub(has.len())));
}

/// A [`GroupRule`] for the items of one pool, which are numbers here.
#[derive(Debug)]
pub(super) struct Placed {
    /// The items of each group, in order.
    members: Vec<Vec<usize>>,
    required: usize,
    per_group: usize,
    /// How many items the pool has.
    count: usize,
}

impl Placed {
    /// The most courses that covering the groups once looks at, about.
    pub(super) fn a_draw(&self) -> usize {
        self.count + self.members.iter().map(Vec::len).sum::<usize>()
    }

    /// The groups, those with the most of the first `first` items at the front.
    pub(super) fn groups_by_first(&self, first: usize) -> Vec<usize> {
        let has = |group: &usize| self.members[*group].iter().filter(|&&i| i < first).count();
        let mut groups: Vec<usize> = (0..self.members.len()).collect();
        groups.sort_by_cached_key(|group| std::cmp::Reverse(has(group)));
        groups
    }

    /// Whether a choice covers the groups.
    pub(super) fn is_met_by(&self, choice: &[usize]) -> bool {
        let groups: Vec<usize> = (0..self.members.len()).collect();
        self.cover(&groups, choice, choice.len()).1 >= self.required
    }

    /// Courses that cover the required groups, or as many of them as `items` and `size` allow,
    /// and how many that is. Groups are tried in the order `groups`, and the first of `items` are
    /// taken first.
    pub(super) fn cover(
        &self,
        groups: &[usize],
        items: &[usize],
        size: usize,
    ) -> (Vec<usize>, usize) {
        let mut best = self.cover_in_order(groups.iter().copied(), items, size);
        // In any order one course for each group is found where there is one. With more, a group
        // that was taken can be in the way of two others.
        let has_other_ways = self.per_group > 1 && self.required < groups.len();
        for start in 1..groups.len().min(MOST_ORDERS) {
            if best.1 >= self.required || !has_other_ways {
                break;
            }
            let from_there = groups[start..].iter().chain(&groups[..start]).copied();
            let other = self.cover_in_order(from_there, items, size);
            if other.1 > best.1 {
                best = other;
            }
        }
        best
    }

    fn cover_in_order(
        &self,
        groups: impl Iterator<Item = usize>,
        items: &[usize],
        size: usize,
    ) -> (Vec<usize>, usize) {
        let mut rank = vec![None; self.count];
        for (place, &item) in items.iter().enumerate() {
            rank[item] = Some(place);
        }
        let mut matching = Matching {
            members: vec![Vec::new(); self.members.len()],
            taken_for: vec![None; self.count],
        };
        let mut covered = Vec::new();
        for group in groups {
            let needed = (covered.len() + 1).saturating_mul(self.per_group);
            if covered.len() == self.required || needed > size {
                break;
            }
            let of_group = self.members[group].iter().copied();
            let mut members: Vec<usize> = of_group.filter(|&item| rank[item].is_some()).collect();
            members.sort_unstable_by_key(|&item| rank[item]);
            matching.members[group] = members;
            if matching.take(group, self.per_group) {
                covered.push(group);
            }
        }
        let taken = covered.iter().flat_map(|group| {
            let members = matching.members[*group].iter().copied();
            members.filter(|&item| matching.taken_for[item] == Some(*group))
        });
        (taken.collect(), covered.len())
    }
}

/// Which group each course is taken for.
struct Matching {
    /// The courses of each group, those to take first at the front.
    members: Vec<Vec<usize>>,
    taken_for: Vec<Option<usize>>,
}

impl Matching {
    /// Take `count` courses for a group, moving other groups to others of their courses where
    /// that is needed. Without as many, it takes none.
    fn take(&mut self, group: usize, count: usize) -> bool {
        let is_taken = (0..count).all(|_| self.take_one(group));
        if !is_taken {
            for owner in &mut self.taken_for {
                if *owner == Some(group) {
                    *owner = None;
                }
            }
        }
        is_taken
    }

    /// Take one more course for `group`: a free one, or one of another group that has a free one
    /// for itself, and so on.
    fn take_one(&mut self, group: usize) -> bool {
        // For each other group that was asked: the course it would give up, and to which group.
        let mut asked: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut waiting = VecDeque::from([group]);
        while let Some(mut taker) = waiting.pop_front() {
            let members = &self.members[taker];
            if let Some(&free) = members.iter().find(|&&item| self.taken_for[item].is_none()) {
                self.taken_for[free] = Some(taker);
                while let Some(&(given, next)) = asked.get(&taker) {
                    self.taken_for[given] = Some(next);
                    taker = next;
                }
                return true;
            }
            for &item in members {
                if let Some(owner) = self.taken_for[item].filter(|&owner| owner != group) {
                    if let Entry::Vacant(first) = asked.entry(owner) {
                        first.insert((item, taker));
                        waiting.push_back(owner);
                    }
                }
            }
        }
        false
    }
}

/// Different choices, in the order they were found. Each is in the order of the pool.
struct Found {
    choices: Vec<Vec<usize>>,
    seen: HashSet<Vec<usize>>,
}

impl Found {
    fn with(first: Vec<usize>) -> Self {
        let (choices, seen) = (Vec::new(), HashSet::new());
        let mut found = Self { choices, seen };
        found.add(first);
        found
    }

    fn add(&mut self, mut choice: Vec<usize>) {
        choice.sort_unstable();
        if self.seen.insert(choice.clone()) {
            self.choices.push(choice);
        }
    }
}

/// The search for every choice.
struct Listing<'a> {
    placed: &'a Placed,
    /// The whole pool.
    pool: &'a [usize],
    size: usize,
    cap: usize,
    steps: usize,
    found: Found,
}

impl Listing<'_> {
    /// Whether every choice was found: there were not too many, and it did not take too long.
    fn list(&mut self) -> bool {
        self.cover(0, 0, &mut Vec::new());
        !self.is_over()
    }

    const fn is_over(&self) -> bool {
        self.steps >= MOST_STEPS || self.found.choices.len() > self.cap
    }

    /// Cover the groups that are still required, from the group `from` on, and fill up.
    fn cover(&mut self, from: usize, covered: usize, taken: &mut Vec<usize>) {
        if covered == self.placed.required {
            self.pick(None, 0, self.size - taken.len(), covered, taken);
            return;
        }
        for group in from..self.placed.members.len() {
            self.pick(Some(group), 0, self.placed.per_group, covered, taken);
        }
    }

    /// Take `left` more courses of a group, or of the whole pool for `None`, from the one at
    /// `from` on.
    fn pick(
        &mut self,
        group: Option<usize>,
        from: usize,
        left: usize,
        covered: usize,
        taken: &mut Vec<usize>,
    ) {
        self.steps += 1;
        if self.is_over() {
            return;
        }
        if left == 0 {
            match group {
                Some(group) => self.cover(group + 1, covered + 1, taken),
                None => self.found.add(taken.clone()),
            }
            return;
        }
        let source = group.map_or(self.pool, |group| &self.placed.members[group]);
        for (at, &item) in source.iter().enumerate().skip(from) {
            if !taken.contains(&item) {
                taken.push(item);
                self.pick(group, at + 1, left - 1, covered, taken);
                taken.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::CourseGroup;

    /// A rule over groups written `"A1 A2 | B1 B2"`, and its pool.
    fn rule(
        groups: &str,
        required: Option<u32>,
        per_group: Option<u32>,
    ) -> (GroupRule, Vec<String>) {
        let groups: Vec<CourseGroup> = groups
            .split('|')
            .map(|group| CourseGroup {
                id: String::new(),
                name: None,
                courses: group.split_whitespace().map(str::to_string).collect(),
            })
            .collect();
        let mut pool: Vec<String> = groups.iter().flat_map(|g| g.courses.clone()).collect();
        pool.sort();
        pool.dedup();
        let from = FromClause {
            courses: None,
            pattern: None,
            include: None,
            exclude: None,
            groups: Some(groups),
            groups_required: required,
            per_group,
        };
        (GroupRule::of(&from).expect("it has groups"), pool)
    }

    fn joined(choices: &[Vec<String>]) -> Vec<String> {
        choices.iter().map(|choice| choice.join(" ")).collect()
    }

    #[test]
    fn a_choice_covers_the_groups() {
        let (rule, pool) = rule("A1 A2 | B1 B2 | C1", Some(2), Some(1));
        assert_eq!(rule.least(), 2);
        let (choices, sampled) = rule.choices(&pool, 2, 100, &mut Budget::default());
        assert!(!sampled);
        assert_eq!(
            joined(&choices),
            ["A1 B1", "A1 B2", "A1 C1", "A2 B1", "A2 B2", "A2 C1", "B1 C1", "B2 C1"]
        );
    }

    #[test]
    fn every_group_and_one_course_when_the_document_does_not_say() {
        let (rule, pool) = rule("A1 A2 | B1 | C1", None, None);
        assert_eq!(rule.least(), 3);
        let (choices, _) = rule.choices(&pool, 3, 100, &mut Budget::default());
        assert_eq!(joined(&choices), ["A1 B1 C1", "A2 B1 C1"]);
    }

    #[test]
    fn more_courses_than_the_groups_need_come_from_anywhere_and_once_each() {
        let (rule, pool) = rule("A1 A2 | B1 B2", Some(2), Some(1));
        let (choices, _) = rule.choices(&pool, 3, 100, &mut Budget::default());
        assert_eq!(
            joined(&choices),
            ["A1 A2 B1", "A1 B1 B2", "A1 A2 B2", "A2 B1 B2"]
        );
    }

    #[test]
    fn a_course_of_two_groups_covers_one_of_them() {
        let (rule, pool) = rule("X A1 | X B1 | C1 C2", Some(3), Some(1));
        let (choices, _) = rule.choices(&pool, 3, 100, &mut Budget::default());
        assert!(!joined(&choices).contains(&"C1 C2 X".to_string()));
        assert_eq!(choices.len(), 6, "{choices:?}");
    }

    #[test]
    fn too_many_to_list_are_drawn_and_all_cover_the_groups() {
        let area = |name: char| {
            (1..=12)
                .map(|n| format!("{name}{n:02}"))
                .collect::<Vec<_>>()
        };
        let groups: Vec<String> = "ABCDE".chars().map(|name| area(name).join(" ")).collect();
        let (rule, pool) = rule(&groups.join(" | "), Some(5), Some(1));
        let (choices, sampled) = rule.choices(&pool, 5, 200, &mut Budget::default());
        assert!(sampled);
        assert_eq!(choices.len(), 200);
        for choice in &choices {
            let areas: HashSet<&str> = choice.iter().map(|course| &course[..1]).collect();
            assert_eq!(areas.len(), 5, "{choice:?}");
        }
        assert_eq!(joined(&choices[..1]), ["A01 B01 C01 D01 E01"]);
        assert_eq!(
            rule.choices(&pool, 5, 200, &mut Budget::default()).0,
            choices,
            "the same every time"
        );
    }

    #[test]
    fn groups_that_cannot_be_covered_give_one_choice_of_the_right_size() {
        let (rule, pool) = rule("A1 A2 A3 | B1", Some(2), Some(2));
        let (choices, sampled) = rule.choices(&pool, 4, 100, &mut Budget::default());
        assert_eq!(
            (joined(&choices), sampled),
            (vec!["A1 A2 A3 B1".into()], false)
        );
    }

    #[test]
    fn a_course_that_is_taken_is_replaced_from_its_own_group() {
        let (rule, pool) = rule("A1 A2 | B1 B2 | C1", Some(2), Some(1));
        let unused: Vec<&String> = pool.iter().filter(|course| *course != "B1").collect();
        let chosen = rule.complete(&["A2".to_string()], &unused, 2);
        assert_eq!(chosen, ["A2", "B2"]);
        assert!(covers(&chosen, &rule));
        assert!(!covers(&["A1".to_string(), "A2".to_string()], &rule));
    }

    /// Whether `choice` has different courses for enough of the groups, by trying everything.
    fn covers(choice: &[String], rule: &GroupRule) -> bool {
        fn place(slots: &[&Vec<String>], choice: &[String], used: &mut Vec<bool>) -> bool {
            let Some((group, rest)) = slots.split_first() else {
                return true;
            };
            (0..choice.len()).any(|i| {
                let is_free = !used[i] && group.contains(&choice[i]);
                if is_free {
                    used[i] = true;
                }
                let is_placed = is_free && place(rest, choice, used);
                if is_free {
                    used[i] = false;
                }
                is_placed
            })
        }
        (0..1_u32 << rule.groups.len()).any(|set| {
            let taken = (0..rule.groups.len()).filter(|g| set & (1 << g) != 0);
            let slots = taken.flat_map(|g| vec![&rule.groups[g]; rule.per_group]);
            let slots: Vec<_> = slots.collect();
            set.count_ones() as usize == rule.required
                && place(&slots, choice, &mut vec![false; choice.len()])
        })
    }

    /// Three groups have to take another of their courses before the fourth can have its only one.
    #[test]
    fn groups_make_room_for_one_another() {
        let (of_five, pool) = rule("A B | B C | C Z | A | E F", Some(5), Some(1));
        let (choices, _) = of_five.choices(&pool, 5, 100, &mut Budget::default());
        assert_eq!(joined(&choices), ["A B C E Z", "A B C F Z"]);
        // With two courses each, the first group is in the way of the only two that fit together.
        let (rule, pool) = rule("A C | A B | C Z | E", Some(2), Some(2));
        let (choices, _) = rule.choices(&pool, 4, 100, &mut Budget::default());
        assert_eq!(joined(&choices), ["A B C Z"]);
    }

    /// Small pools at random, their groups sharing courses, against every subset of the pool.
    #[test]
    fn the_choices_are_those_of_a_count_of_everything() {
        let mut rng = Rng::with_seed(11);
        let (mut with_choices, mut without) = (0, 0);
        for _ in 0..400 {
            let area = |rng: &mut Rng| {
                let names = (0..rng.usize(1..=4)).map(|_| format!("C{}", rng.u8(0..7)));
                names.collect::<Vec<_>>().join(" ")
            };
            let count = rng.usize(1..=4);
            let groups: Vec<String> = (0..count).map(|_| area(&mut rng)).collect();
            let groups = groups.join(" | ");
            let required = rng.u32(1..=u32::try_from(count).unwrap());
            let (rule, mut pool) = rule(&groups, Some(required), Some(rng.u32(1..=2)));
            rng.shuffle(&mut pool);
            let size = (rule.least() + rng.usize(0..=1)).min(pool.len());
            let named = |set: u32| {
                let taken = (0..pool.len()).filter(move |i| set & (1 << i) != 0);
                taken.map(|i| pool[i].clone()).collect::<Vec<_>>()
            };
            let sets = (0..1_u32 << pool.len()).filter(|set| set.count_ones() as usize == size);
            let expected: HashSet<Vec<String>> = sets
                .map(named)
                .filter(|choice| covers(choice, &rule))
                .collect();
            let (choices, sampled) = rule.choices(&pool, size, 5_000, &mut Budget::default());
            assert!(!sampled);
            if expected.is_empty() {
                without += 1;
                assert_eq!(choices.len(), 1, "{groups} {required}");
                continue;
            }
            with_choices += 1;
            let found: HashSet<Vec<String>> = choices.iter().cloned().collect();
            assert_eq!(
                found, expected,
                "{groups}, {required} of {}",
                rule.per_group
            );
            // Drawn ones too, and those made from a part of another choice.
            let (drawn, _) = rule.choices(&pool, size, 1, &mut Budget::default());
            let kept = &drawn[0][..rng.usize(0..=size)];
            let others: Vec<&String> = pool.iter().filter(|c| !kept.contains(c)).collect();
            for choice in drawn.iter().chain([&rule.complete(kept, &others, size)]) {
                assert!(covers(choice, &rule), "{groups}, {required}: {choice:?}");
            }
        }
        assert!(
            with_choices > 200 && without > 20,
            "{with_choices} {without}"
        );
    }

    /// The plans of a degree with one requirement of `groups` and one that can take its courses.
    fn plans(size: &str, constraints: &str, category: &str, groups: &str) -> Vec<Vec<String>> {
        let groups: Vec<String> = groups
            .split('|')
            .enumerate()
            .map(|(at, group)| {
                let courses: Vec<&str> = group.split_whitespace().collect();
                format!(r#"{{"id": "g{at}", "courses": {courses:?}}}"#)
            })
            .collect();
        let courses: Vec<String> = ["A1", "A2", "A3", "B1", "B2", "B3", "C1", "C2"]
            .iter()
            .enumerate()
            .map(|(at, key)| {
                let credits = [3, 4][at % 2];
                format!(
                    r#""{key}": {{"name": "{key}", "prefix": "{}", "number": "{}", "credit_hours": {credits}}}"#,
                    &key[..1],
                    &key[1..]
                )
            })
            .collect();
        let text = format!(
            r#"{{"degree": {{"id": "t", "name": "T", "degree_type": "BS", "institution": "X"}},
                "requirements": {{
                  "areas": {{"type": "select", "category": "{category}", {size} "constraints": {{{constraints}}},
                             "from": {{"groups": [{}], "groups_required": 2, "per_group": 1}}}},
                  "own": {{"type": "select", "category": "major", "count": 1,
                           "from": {{"courses": ["A1", "B1"]}}}}}},
                "courses": {{{}}}}}"#,
            groups.join(", "),
            courses.join(", ")
        );
        let program = crate::core::degree::parse_degree_json(&text).expect("a degree");
        let config = crate::core::degree::PlanGeneratorConfig {
            max_plans: 10_000,
            ..Default::default()
        };
        let generator = crate::core::degree::PlanGenerator::new(
            &program.requirements,
            &program.courses,
            config,
        );
        let plans = generator.generate_all();
        plans.into_iter().map(|plan| plan.courses).collect()
    }

    #[test]
    fn every_plan_of_a_degree_covers_the_groups() {
        let used = r#""exclude_used": true"#;
        for groups in ["A1 A2 A3 | B1 B2 B3 | C1 C2", "A1 | A1 A2 | B1 B2 | A2 C1"] {
            let (rule, _) = rule(groups, Some(2), Some(1));
            for (size, constraints, category) in [
                ("", "", "major"),
                ("", "", "gen_ed"),
                ("", used, "major"),
                (r#""count": 3,"#, "", "major"),
                (r#""count": 2,"#, used, "major"),
                (r#""credits": 7,"#, "", "major"),
                (r#""credits": 6,"#, "", "gen_ed"),
                (r#""credits": 7,"#, used, "major"),
            ] {
                let plans = plans(size, constraints, category, groups);
                let label = format!("{groups}: {size} {constraints} {category}");
                assert!(!plans.is_empty(), "{label}");
                for plan in &plans {
                    // The course of the other requirement does not count where it is excluded.
                    let without = |own: &str| -> Vec<String> {
                        plan.iter().filter(|c| *c != own).cloned().collect()
                    };
                    let has = |own: &&str| plan.iter().any(|c| c == own);
                    let is_covered = if constraints.is_empty() {
                        covers(plan, &rule)
                    } else {
                        let mut own = ["A1", "B1"].into_iter().filter(has);
                        own.any(|own| covers(&without(own), &rule))
                    };
                    assert!(is_covered, "{label}: {plan:?}");
                    assert!(plan.len() <= 5, "{label}: {plan:?}");
                }
            }
        }
    }

    /// Many pools of a degree share one budget.
    #[test]
    fn many_pools_take_no_longer_than_a_few() {
        let courses: Vec<String> = (0..60).map(|n| format!("C{n:02}")).collect();
        let groups = vec![courses.join(" "); 30].join(" | ");
        let (rule, pool) = rule(&groups, Some(5), Some(2));
        let mut budget = Budget::default();
        for _ in 0..200 {
            let (choices, _) = rule.choices(&pool, 10, 2_000, &mut budget);
            let courses: HashSet<&String> = choices[0].iter().collect();
            assert_eq!(courses.len(), 10, "{:?}", choices[0]);
        }
        assert_eq!(budget.0, 0);
    }

    /// A document can hold thousands of groups that share their courses.
    #[test]
    fn a_made_up_document_does_not_take_forever() {
        let courses: Vec<String> = (0..200).map(|n| format!("C{n:03}")).collect();
        let groups = vec![courses.join(" "); 100].join(" | ");
        let started = std::time::Instant::now();
        for (required, per_group) in [(100, 2), (20, 2), (3, 1)] {
            let (rule, pool) = rule(&groups, Some(required), Some(per_group));
            let (choices, _) = rule.choices(&pool, rule.least(), 2000, &mut Budget::default());
            assert!((1..=2000).contains(&choices.len()));
        }
        assert!(started.elapsed().as_secs() < 30);
    }
}
