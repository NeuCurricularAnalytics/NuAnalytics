//! The ways to take a number of credits from a pool of courses.
//!
//! "8 credits from this list" is met by courses that reach 8 and would not without any one
//! of them. Where the courses carry different credits, those choices differ in size: three
//! 1-credit and five 4-credit courses give the ten pairs of 4-credit ones, not five courses
//! of any kind.

use std::collections::HashSet;

use fastrand::Rng;

use super::pool_groups::{Budget, GroupRule, Placed};

/// How many orders of a pool are tried to find a choice that covers its groups.
const MOST_TRIES: usize = 100;

/// Fractions of a credit told apart: twelfths, so halves, thirds and quarters are exact.
const UNITS_PER_CREDIT: f32 = 12.0;

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Credits are small and positive
fn units(credits: f32) -> u32 {
    (credits.max(0.0) * UNITS_PER_CREDIT).round() as u32
}

/// A pool to take `target` credits from. Its items are courses, bundles or equivalence
/// groups, in order of preference.
pub(super) struct CreditPool<'a> {
    items: &'a [String],
    /// What each item carries.
    units: Vec<u32>,
    target: u32,
}

impl<'a> CreditPool<'a> {
    pub(super) fn new(items: &'a [String], target: f32, credits_of: impl Fn(&str) -> f32) -> Self {
        Self {
            items,
            units: items.iter().map(|item| units(credits_of(item))).collect(),
            target: units(target),
        }
    }

    /// How many items every choice takes, when that does not depend on which: enough of the
    /// smallest reach the target, and one fewer of the largest do not.
    ///
    /// All of them when even together they fall short, and one when no credits are asked for.
    pub(super) fn fixed_count(&self) -> Option<usize> {
        if self.target == 0 {
            return Some(1);
        }
        let mut sorted = self.units.clone();
        sorted.sort_unstable();
        if sorted.iter().sum::<u32>() < self.target {
            return Some(sorted.len());
        }
        let mut total = 0;
        let count = 1 + sorted
            .iter()
            .take_while(|&&u| {
                total += u;
                total < self.target
            })
            .count();
        let largest: u32 = sorted.iter().rev().take(count - 1).sum();
        (largest < self.target).then_some(count)
    }

    /// The choices, the preferred one first, and whether there were more than `cap` so that
    /// these are a sample.
    ///
    /// A sample is drawn as a student might choose: courses at random until the credits are
    /// met, leaving out any that turn out not to be needed. Weighing every combination the
    /// same would fill it with handfuls of 1-credit courses, which combine in the most ways.
    ///
    /// With `groups` they are those that also cover the groups. Where the credits are too few for
    /// that they come first, and the groups are left aside.
    pub(super) fn choices(
        &self,
        cap: usize,
        groups: Option<&GroupRule>,
        budget: &mut Budget,
    ) -> (Vec<Vec<String>>, bool) {
        let mut found = Vec::new();
        self.enumerate(cap, &mut found);
        let mut sampled = found.len() > cap;
        let mut preferred = self.take_until_met(0..self.items.len());
        let covering = groups.map(|rule| {
            let groups = rule.placed(self.items.iter());
            if sampled {
                return self.sample_covering(cap, &groups, budget);
            }
            let mut covering = Vec::new();
            for choice in &found {
                // One is looked for below when there is no budget at all.
                if !budget.spend(groups.a_draw()) {
                    sampled = true;
                    break;
                }
                if groups.is_met_by(choice) {
                    covering.push(choice.clone());
                }
            }
            if sampled && covering.is_empty() {
                covering.extend(self.take_covering(&groups, 0));
            }
            covering.sort_unstable();
            covering
        });
        match covering.filter(|covering| !covering.is_empty()) {
            Some(covering) => {
                if !covering.contains(&preferred) {
                    preferred.clone_from(&covering[0]);
                }
                found = covering;
            }
            None if sampled => found = self.sample(cap, &preferred),
            None => found.sort_unstable(),
        }
        let rest = found.into_iter().filter(|choice| *choice != preferred);
        let choices = std::iter::once(preferred.clone())
            .chain(rest)
            .map(|choice| choice.iter().map(|&i| self.items[i].clone()).collect())
            .collect();
        (choices, sampled)
    }

    /// The first items that meet the target, less any the others make unnecessary; all of
    /// them when they do not reach it.
    pub(super) fn first_choice(&self) -> Vec<String> {
        self.take_until_met(0..self.items.len())
            .iter()
            .map(|&i| self.items[i].clone())
            .collect()
    }

    /// Items that meet the target and cover `groups`, those of the first `kept` items before
    /// others, or `None` when the credits seem too few for the groups.
    pub(super) fn first_covering(&self, groups: &GroupRule, kept: usize) -> Option<Vec<String>> {
        let choice = self.take_covering(&groups.placed(self.items.iter()), kept)?;
        Some(choice.iter().map(|&i| self.items[i].clone()).collect())
    }

    /// [`Self::cover_and_meet`] in the order of the pool, or in the first of some orders at random
    /// that gives a choice.
    fn take_covering(&self, groups: &Placed, kept: usize) -> Option<Vec<usize>> {
        let mut items: Vec<usize> = (0..self.items.len()).collect();
        let mut order = groups.groups_by_first(kept);
        let mut rng = self.rng(0x6EED_0000);
        (0..MOST_TRIES).find_map(|_| {
            let choice = self.cover_and_meet(groups, &order, &items);
            rng.shuffle(&mut order);
            rng.shuffle(&mut items);
            choice
        })
    }

    /// Take items that cover `groups`, more in the order `items` until the target is met, and
    /// then drop those that neither needs. `None` when an item is there for the groups alone: the
    /// target is met without it. In pool order.
    fn cover_and_meet(
        &self,
        groups: &Placed,
        order: &[usize],
        items: &[usize],
    ) -> Option<Vec<usize>> {
        let (mut taken, _) = groups.cover(order, items, items.len());
        if !groups.is_met_by(&taken) {
            return None;
        }
        let mut total: u32 = taken.iter().map(|&i| self.units[i]).sum();
        let has: HashSet<usize> = taken.iter().copied().collect();
        for &item in items.iter().filter(|item| !has.contains(item)) {
            if total >= self.target {
                break;
            }
            total += self.units[item];
            taken.push(item);
        }
        for item in self.smallest_first(&taken) {
            if total - self.units[item] >= self.target {
                taken.retain(|&i| i != item);
                if !groups.is_met_by(&taken) {
                    return None;
                }
                total -= self.units[item];
            }
        }
        taken.sort_unstable();
        Some(taken)
    }

    /// Up to `cap` different choices at random that cover `groups`, the preferred one first. None
    /// when the credits seem too few for them.
    fn sample_covering(&self, cap: usize, groups: &Placed, budget: &mut Budget) -> Vec<Vec<usize>> {
        let mut found: Vec<Vec<usize>> = self.take_covering(groups, 0).into_iter().collect();
        let mut seen: HashSet<Vec<usize>> = found.iter().cloned().collect();
        let mut items: Vec<usize> = (0..self.items.len()).collect();
        let mut order = groups.groups_by_first(0);
        let mut rng = self.rng(0x6EED_0000);
        // Bounded: a few choices can be far likelier than the rest.
        for _ in 0..cap.saturating_mul(20) {
            if found.is_empty() || found.len() >= cap || !budget.spend(groups.a_draw()) {
                break;
            }
            rng.shuffle(&mut order);
            rng.shuffle(&mut items);
            let choice = self.cover_and_meet(groups, &order, &items);
            if let Some(choice) = choice.filter(|choice| seen.insert(choice.clone())) {
                found.push(choice);
            }
        }
        found
    }

    /// Seeded from the pool's shape, so a degree is analyzed the same way every time.
    fn rng(&self, seed: u64) -> Rng {
        Rng::with_seed(seed ^ ((self.items.len() as u64) << 16) ^ u64::from(self.target))
    }

    /// The items by their credits, and of the same credits the last of the pool first.
    fn smallest_first(&self, items: &[usize]) -> Vec<usize> {
        let mut sorted = items.to_vec();
        sorted.sort_by_key(|&i| (self.units[i], std::cmp::Reverse(i)));
        sorted
    }

    /// Take items in `order` until the target is met, then drop those it is met without,
    /// smallest first. In pool order.
    fn take_until_met(&self, order: impl Iterator<Item = usize>) -> Vec<usize> {
        let mut total = 0;
        let mut taken = Vec::new();
        for item in order {
            if total >= self.target {
                break;
            }
            total += self.units[item];
            taken.push(item);
        }
        for item in self.smallest_first(&taken) {
            if total - self.units[item] >= self.target {
                total -= self.units[item];
                taken.retain(|&i| i != item);
            }
        }
        taken.sort_unstable();
        taken
    }

    /// Every choice, or `cap + 1` of them when there are more.
    fn enumerate(&self, cap: usize, found: &mut Vec<Vec<usize>>) {
        // Largest first: the item that reaches the target is then the smallest taken, so
        // the target is met without none of the others either, and each choice comes up once.
        let mut order: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.units[i] > 0)
            .collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(self.units[i]), i));
        let mut available_from = vec![0; order.len() + 1];
        for (at, &item) in order.iter().enumerate().rev() {
            available_from[at] = available_from[at + 1] + self.units[item];
        }
        self.extend(
            0,
            self.target,
            &order,
            &available_from,
            cap,
            &mut Vec::new(),
            found,
        );
    }

    #[allow(clippy::too_many_arguments)] // The state of one depth-first search
    fn extend(
        &self,
        from: usize,
        needed: u32,
        order: &[usize],
        available_from: &[u32],
        cap: usize,
        taken: &mut Vec<usize>,
        found: &mut Vec<Vec<usize>>,
    ) {
        for at in from..order.len() {
            // What is left cannot reach the target, here or further on.
            if found.len() > cap || available_from[at] < needed {
                return;
            }
            let item = order[at];
            taken.push(item);
            if self.units[item] >= needed {
                let mut choice = taken.clone();
                choice.sort_unstable();
                found.push(choice);
            } else {
                let still = needed - self.units[item];
                self.extend(at + 1, still, order, available_from, cap, taken, found);
            }
            taken.pop();
        }
    }

    /// Up to `cap` different choices at random, `preferred` among them.
    fn sample(&self, cap: usize, preferred: &[usize]) -> Vec<Vec<usize>> {
        let n = self.items.len();
        let mut rng = self.rng(0x5EED_0000);
        let mut order: Vec<usize> = (0..n).collect();
        let mut seen: HashSet<Vec<usize>> = HashSet::from([preferred.to_vec()]);
        let mut out = vec![preferred.to_vec()];
        // Bounded: a few choices can be far likelier than the rest.
        for _ in 0..cap.saturating_mul(20) {
            if out.len() == cap {
                break;
            }
            let drawn = (0..n).map(|at| {
                order.swap(at, rng.usize(at..n));
                order[at]
            });
            let choice = self.take_until_met(drawn);
            if seen.insert(choice.clone()) {
                out.push(choice);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool written as `A4 B4 C1`: a name and its credits.
    fn pool(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    fn credits_of(item: &str) -> f32 {
        item[1..].parse().expect("credits after a one-letter name")
    }

    fn total(choice: &[String]) -> f32 {
        choice.iter().map(|c| credits_of(c)).sum()
    }

    fn choices(items: &[String], target: f32) -> Vec<String> {
        CreditPool::new(items, target, credits_of)
            .choices(2_000, None, &mut Budget::default())
            .0
            .iter()
            .map(|c| c.join(" "))
            .collect()
    }

    #[test]
    fn courses_of_one_size_always_take_the_same_number() {
        let fixed = |text, target| CreditPool::new(&pool(text), target, credits_of).fixed_count();
        assert_eq!(fixed("A3 B3 C3 D3", 6.0), Some(2));
        assert_eq!(fixed("A3 B3 C3 D3", 7.0), Some(3));
        assert_eq!(
            fixed("A3 B4 C3 D4", 6.0),
            Some(2),
            "sizes differ, the count does not"
        );
        assert_eq!(fixed("A3 B3", 9.0), Some(2), "all there are");
        assert_eq!(fixed("A3 B3", 0.0), Some(1));
        assert_eq!(fixed("A1 B1 C1 D4 E4", 8.0), None);
        assert_eq!(
            fixed("A0 B3 C3", 3.0),
            None,
            "a course of no credits is never needed"
        );
        assert_eq!(
            fixed("A0.5 B0.5 C0.5", 1.0),
            Some(2),
            "half credits count as halves"
        );
    }

    #[test]
    fn a_choice_reaches_the_credits_and_needs_every_course_in_it() {
        let items = pool("A1 B1 C1 D4 E4 F4 G4 H4");
        let found = choices(&items, 8.0);
        assert_eq!(found.len(), 10, "pairs of 4-credit courses: {found:?}");
        assert!(found.iter().all(|c| !c.contains('1')), "{found:?}");

        // 5 credits: a 4 and a 1, or two 4s where neither can be left out.
        let found = choices(&items, 5.0);
        assert_eq!(found.len(), 5 * 3 + 10);
        for choice in &found {
            let choice = pool(choice);
            assert!(total(&choice) >= 5.0, "{choice:?}");
            for course in &choice {
                assert!(total(&choice) - credits_of(course) < 5.0, "{choice:?}");
            }
        }
        assert_eq!(found.iter().collect::<HashSet<_>>().len(), found.len());
    }

    #[test]
    fn the_preferred_choice_comes_first() {
        assert_eq!(choices(&pool("A4 B1 C4 D4"), 5.0)[0], "A4 B1");
        assert_eq!(
            choices(&pool("A1 B4 C4 D4"), 8.0)[0],
            "B4 C4",
            "A1 is not needed once B4 and C4 are taken"
        );
    }

    #[test]
    fn a_pool_with_too_many_choices_is_sampled_without_piling_up_small_courses() {
        let text: String = ('A'..='Z')
            .flat_map(|c| {
                [
                    format!("{c}3 "),
                    format!("{} 1 ", c.to_lowercase()).replace(' ', ""),
                ]
            })
            .collect::<Vec<_>>()
            .join(" ");
        let items = pool(&text);
        let run =
            || CreditPool::new(&items, 12.0, credits_of).choices(500, None, &mut Budget::default());
        let (found, sampled) = run();
        assert!(sampled);
        assert_eq!(found.len(), 500);
        assert_eq!(run().0, found, "the same every time");
        assert_eq!(found.iter().collect::<HashSet<_>>().len(), 500);
        assert!(found.iter().all(|c| (12.0..15.0).contains(&total(c))));
        let mean = found.iter().map(Vec::len).sum::<usize>() / found.len();
        assert!(mean <= 7, "{mean} courses for 12 credits");
    }
}
