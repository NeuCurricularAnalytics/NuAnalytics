//! Which plans a shuffled run visits, and in what order.
//!
//! A plan space no larger than the cap is visited whole. A larger one is sampled: its two
//! ends, then combinations drawn uniformly — except that no option of a `one_of` may be
//! crowded out.
//! Left alone, a specialization with 2,000 combinations beside two with millions gets one
//! plan in ten thousand, and the degree's shortest path or typical complexity is then
//! reported without it. So each option is topped up to a tenth of an equal share, or to
//! everything it has when that is less. (That counts combinations: two that come to the same
//! set of courses are one plan, and the analysis drops the second.) A sample already meeting that is not touched.
//!
//! Memory grows with the number of plans visited, never with the size of the space.

use super::choice_space::{select_from_each, ChoiceOption, ChoiceSpace, Selection};
use super::requirement_resolver::ResolvedRequirement;
use fastrand::Rng;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

/// An option is guaranteed one `n`th of an equal split between its `one_of`'s options.
/// At 1 every sampled `one_of` would be split evenly; the larger this is, the closer the
/// sample stays to "every combination equally likely".
const EQUAL_SHARE_DIVISOR: usize = 10;

/// The first plans of a sample are the two ends of the space — every requirement's first
/// choice, and every requirement's last. They are visited first and never replaced. A space
/// visited whole keeps its first two plans in place instead.
const EXTREMES: usize = 2;

/// Draws made to turn one plan into a new one, before trying another plan instead.
const MAX_DRAWS: usize = 40;

/// Plans tried in a row without finding a new one before an option is taken to be used up.
const MAX_FRUITLESS_PLANS: usize = 200;

/// Kept apart from the seed the sample itself is drawn with, so topping up an option does
/// not reuse the numbers that chose the plans.
const TOP_UP_SEED: u64 = 0x0070_1C5E_ED00;

/// What one plan takes from each requirement, in requirement order.
type Plan = Vec<Selection>;

/// The plans to visit, in order.
#[derive(Debug)]
pub(super) enum PlanOrder {
    /// Positions in the plan space, counted with the last requirement varying fastest.
    Numbered(Vec<usize>),
    /// The plans themselves: a sample whose `one_of` options had to be looked at, or one
    /// from a space too large to number.
    Explicit(Vec<Plan>),
}

impl PlanOrder {
    /// Up to `max_plans` of the `total` plans `requirements` allow (`usize::MAX` standing
    /// for any larger total), shuffled. The same seed always gives the same order.
    pub(super) fn shuffled(
        requirements: &[ResolvedRequirement],
        total: usize,
        max_plans: usize,
        seed: Option<u64>,
    ) -> Self {
        if total <= max_plans {
            return Self::Numbered(shuffle_after_extremes((0..total).collect(), seed));
        }
        let mut plans = if total == usize::MAX {
            sample_unnumbered(requirements, max_plans, seed)
        } else {
            let numbers = shuffle_after_extremes(sample_numbers(total, max_plans, seed), seed);
            if one_ofs(requirements).is_empty() {
                return Self::Numbered(numbers);
            }
            numbers
                .into_iter()
                .filter_map(|number| plan_at(number, requirements))
                .collect()
        };
        represent_every_option(&mut plans, requirements, seed);
        Self::Explicit(plans)
    }

    /// How many plans will be visited.
    pub(super) const fn len(&self) -> usize {
        match self {
            Self::Numbered(numbers) => numbers.len(),
            Self::Explicit(plans) => plans.len(),
        }
    }

    /// What the plan at `position` takes from each requirement, or `None` past the end.
    pub(super) fn selections(
        &self,
        position: usize,
        requirements: &[ResolvedRequirement],
    ) -> Option<Plan> {
        match self {
            Self::Numbered(numbers) => plan_at(*numbers.get(position)?, requirements),
            Self::Explicit(plans) => plans.get(position).cloned(),
        }
    }
}

/// Plan `number`, counted with the last requirement varying fastest.
fn plan_at(number: usize, requirements: &[ResolvedRequirement]) -> Option<Plan> {
    select_from_each(requirements.iter().map(|req| &req.choices), number)
}

fn rng_for(seed: Option<u64>) -> Rng {
    seed.map_or_else(Rng::new, Rng::with_seed)
}

/// `count` of the numbers below `total`: both ends first, then a random sample in
/// ascending order.
fn sample_numbers(total: usize, count: usize, seed: Option<u64>) -> Vec<usize> {
    let (low, high) = (0, total.saturating_sub(1));
    let mut numbers = vec![low];
    if high != low {
        numbers.push(high);
    }
    numbers.extend(
        sample_indices(total, count.saturating_sub(EXTREMES), seed)
            .into_iter()
            .filter(|&n| n != low && n != high),
    );
    numbers.truncate(count);
    numbers
}

/// `count` plans from a space with more plans than a `usize` can number. Such a space is
/// never within reach of being exhausted, so the draws are independent.
fn sample_unnumbered(
    requirements: &[ResolvedRequirement],
    count: usize,
    seed: Option<u64>,
) -> Vec<Plan> {
    let mut rng = rng_for(seed);
    let first = requirements.iter().map(|r| r.choices.selection(0));
    let last = requirements.iter().map(|r| r.choices.last_selection());
    [first.collect(), last.collect()]
        .into_iter()
        .chain(std::iter::repeat_with(|| {
            let draw = |r: &ResolvedRequirement| r.choices.random_selection(&mut rng);
            requirements.iter().map(draw).collect::<Option<Plan>>()
        }))
        .take(count)
        .flatten()
        .collect()
}

/// Shuffle everything but the first [`EXTREMES`].
fn shuffle_after_extremes(mut order: Vec<usize>, seed: Option<u64>) -> Vec<usize> {
    if order.len() > EXTREMES {
        let mut rng = rng_for(seed);
        fisher_yates_shuffle(&mut order[EXTREMES..], &mut rng);
    }
    order
}

/// Fisher-Yates, from the end down. Not `Rng::shuffle`, which goes up: the same seed would
/// then visit different plans, and no stored run could be reproduced.
fn fisher_yates_shuffle(vec: &mut [usize], rng: &mut Rng) {
    for i in (1..vec.len()).rev() {
        let j = rng.usize(0..=i);
        vec.swap(i, j);
    }
}

/// Sample `count` unique indices from range [0, total) without replacement
fn sample_indices(total: usize, count: usize, seed: Option<u64>) -> Vec<usize> {
    let mut rng = rng_for(seed);

    // Floyd's algorithm
    let mut selected = HashSet::with_capacity(count);
    for j in (total - count)..total {
        let t = rng.usize(0..=j);
        if selected.contains(&t) {
            selected.insert(j);
        } else {
            selected.insert(t);
        }
    }
    // Sorted: the set is fixed by the seed, but a `HashSet`'s iteration order is not,
    // and the shuffle that follows permutes this list — so an unsorted collect made the
    // same seed visit the same plans in a different order in every process, and every
    // order-dependent choice downstream (tie-breaks, the random samples) with it.
    let mut indices: Vec<usize> = selected.into_iter().collect();
    indices.sort_unstable();
    indices
}

/// A `one_of` with a real choice in it, and how to find what a plan took from it.
struct OneOf<'a> {
    /// Which requirement it is, or is nested in.
    requirement: usize,
    /// The `(option, part)` steps down to it from that requirement; empty at the top.
    path: Vec<(usize, usize)>,
    /// How many ways there are to fill the parts beside that path (`usize::MAX` for more).
    beside: usize,
    options: &'a [ChoiceOption],
}

impl OneOf<'_> {
    /// What `plan` took here, or `None` when it took an option that does not lead here.
    fn taken<'p>(&self, plan: &'p mut Plan) -> Option<&'p mut Selection> {
        let mut current = plan.get_mut(self.requirement)?;
        for &(wanted, part) in &self.path {
            match current {
                Selection::Option { option, parts } if *option == wanted => {
                    current = parts.get_mut(part)?;
                }
                _ => return None,
            }
        }
        Some(current)
    }
}

/// Every `one_of` with two or more usable options, an outer one before those inside it.
fn one_ofs(requirements: &[ResolvedRequirement]) -> Vec<OneOf<'_>> {
    fn collect<'a>(
        space: &'a ChoiceSpace,
        requirement: usize,
        path: &[(usize, usize)],
        outer: usize,
        found: &mut Vec<OneOf<'a>>,
    ) {
        let ChoiceSpace::OneOf(options) = space else {
            return;
        };
        if options.iter().filter(|o| !o.is_empty()).count() > 1 {
            found.push(OneOf {
                requirement,
                path: path.to_vec(),
                beside: outer,
                options,
            });
        }
        for (position, option) in options.iter().enumerate() {
            for (part, space) in option.parts().iter().enumerate() {
                let path = [path, &[(position, part)]].concat();
                let beside = ways_beside(part, option.parts().iter().map(ChoiceSpace::len));
                collect(
                    space,
                    requirement,
                    &path,
                    beside.saturating_mul(outer),
                    found,
                );
            }
        }
    }

    let mut found = Vec::new();
    for (requirement, req) in requirements.iter().enumerate() {
        let beside = ways_beside(requirement, requirements.iter().map(|r| r.choices.len()));
        collect(&req.choices, requirement, &[], beside, &mut found);
    }
    found
}

/// The product of `sizes` without the one at `skipped`, stopping at `usize::MAX`.
fn ways_beside(skipped: usize, sizes: impl Iterator<Item = usize>) -> usize {
    sizes
        .enumerate()
        .filter(|(i, _)| *i != skipped)
        .map(|(_, size)| size)
        .fold(1, usize::saturating_mul)
}

/// Give every option of every `one_of` its guaranteed share of a sample, replacing plans
/// of the best-represented option.
fn represent_every_option(
    plans: &mut [Plan],
    requirements: &[ResolvedRequirement],
    seed: Option<u64>,
) {
    let mut top_up = TopUp {
        requirements,
        seen: plans.iter().map(fingerprint).collect(),
        rng: rng_for(seed.map(|s| s ^ TOP_UP_SEED)),
    };
    for one_of in one_ofs(requirements) {
        // Replacements are made from the end of the order. Left there, a run its time limit
        // stops early would never reach them, and the next `one_of` would replace the same
        // plans, so that small options only ever occurred together.
        if top_up.balance(plans, &one_of) {
            top_up.rng.shuffle(&mut plans[EXTREMES..]);
        }
    }
}

fn fingerprint(plan: &Plan) -> u64 {
    let mut hasher = DefaultHasher::new();
    plan.hash(&mut hasher);
    hasher.finish()
}

/// State shared by the replacements [`represent_every_option`] makes.
struct TopUp<'a> {
    requirements: &'a [ResolvedRequirement],
    /// Fingerprints of the plans in the sample, so a replacement is always a new plan.
    seen: HashSet<u64>,
    rng: Rng,
}

impl TopUp<'_> {
    /// Bring each option of `one_of` up to its guaranteed share of the plans that reach it.
    /// True when that replaced any plan.
    fn balance(&mut self, plans: &mut [Plan], one_of: &OneOf<'_>) -> bool {
        let mut by_option: Vec<Vec<usize>> = vec![Vec::new(); one_of.options.len()];
        for (position, plan) in plans.iter_mut().enumerate() {
            if let Some(Selection::Option { option, .. }) = one_of.taken(plan) {
                by_option[*option].push(position);
            }
        }
        let shares = guaranteed_shares(one_of, by_option.iter().map(Vec::len).sum());
        let mut changed = false;
        for starved in 0..one_of.options.len() {
            changed |= self.top_up(plans, one_of, starved, &mut by_option, &shares);
        }
        changed
    }

    /// Move plans to option `starved` until it has its share. A plan that cannot become a
    /// new one there is passed over: its other choices may just be used up with that option.
    fn top_up(
        &mut self,
        plans: &mut [Plan],
        one_of: &OneOf<'_>,
        starved: usize,
        by_option: &mut [Vec<usize>],
        shares: &[usize],
    ) -> bool {
        let mut passed_over: Vec<(usize, usize)> = Vec::new();
        let (mut fruitless, mut changed) = (0, false);
        while by_option[starved].len() < shares[starved] && fruitless < MAX_FRUITLESS_PLANS {
            let Some(donor) = best_donor(by_option, shares) else {
                break;
            };
            let Some(position) = by_option[donor].pop() else {
                break;
            };
            if let Some(replacement) = self.move_to(&plans[position], one_of, starved) {
                self.seen.remove(&fingerprint(&plans[position]));
                self.seen.insert(fingerprint(&replacement));
                plans[position] = replacement;
                by_option[starved].push(position);
                (fruitless, changed) = (0, true);
            } else {
                passed_over.push((donor, position));
                fruitless += 1;
            }
        }
        for (donor, position) in passed_over {
            by_option[donor].push(position);
        }
        changed
    }

    /// `plan` with a random combination of option `option` at `one_of`, everything else
    /// kept — unless that keeps finding plans the sample has, when the plan's plain selects
    /// are redrawn too, and last the option's combinations are gone through in order.
    /// `None` when no new plan turns up.
    ///
    /// Other `one_of`s are left alone throughout, so balancing one never undoes another.
    fn move_to(&mut self, plan: &Plan, one_of: &OneOf<'_>, option: usize) -> Option<Plan> {
        let taken = &one_of.options[option];
        for draw in 0..MAX_DRAWS {
            let mut candidate = plan.clone();
            if draw >= MAX_DRAWS / 2 {
                for (taken, req) in candidate.iter_mut().zip(self.requirements) {
                    redraw_selects(taken, &req.choices, &mut self.rng);
                }
            }
            *one_of.taken(&mut candidate)? = taken.random_selection(option, &mut self.rng);
            if !self.seen.contains(&fingerprint(&candidate)) {
                return Some(candidate);
            }
        }
        // Only a small option gets here: one with more combinations than the sample has
        // plans cannot have run out.
        let mut candidate = plan.clone();
        (0..taken.len().min(self.seen.len())).find_map(|index| {
            *one_of.taken(&mut candidate)? = taken.selection(option, index)?;
            (!self.seen.contains(&fingerprint(&candidate))).then(|| candidate.clone())
        })
    }
}

/// The fewest plans each option should have when `reached` plans get to the `one_of`.
fn guaranteed_shares(one_of: &OneOf<'_>, reached: usize) -> Vec<usize> {
    let usable = one_of.options.iter().filter(|o| !o.is_empty()).count();
    let share = (reached / (usable.max(1) * EQUAL_SHARE_DIVISOR)).max(1);
    one_of
        .options
        .iter()
        .map(|option| share.min(option.len().saturating_mul(one_of.beside)))
        .collect()
}

/// Draw every plain select in `taken` again, keeping the `one_of` options it is under.
fn redraw_selects(taken: &mut Selection, space: &ChoiceSpace, rng: &mut Rng) {
    match (taken, space) {
        (Selection::Listed(index), ChoiceSpace::Listed(choices)) if !choices.is_empty() => {
            *index = rng.usize(0..choices.len());
        }
        (Selection::Option { option, parts }, ChoiceSpace::OneOf(options)) => {
            for (taken, space) in parts.iter_mut().zip(options[*option].parts()) {
                redraw_selects(taken, space, rng);
            }
        }
        _ => {}
    }
}

/// The option with the most plans that can spare one: above its own share, with a plan
/// that is not one of the extremes. Those are always first in the list, so the last tells.
fn best_donor(by_option: &[Vec<usize>], shares: &[usize]) -> Option<usize> {
    by_option
        .iter()
        .zip(shares)
        .enumerate()
        .filter(|(_, (plans, share))| {
            plans.len() > **share && plans.last().is_some_and(|&p| p >= EXTREMES)
        })
        .max_by_key(|(option, (plans, _))| (plans.len(), std::cmp::Reverse(*option)))
        .map(|(option, _)| option)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn pool(size: usize) -> ChoiceSpace {
        ChoiceSpace::Listed((0..size).map(|i| vec![format!("C{i}")]).collect())
    }

    /// A `one_of` with one option per entry, each option one pool of each listed size.
    fn one_of(options: &[&[usize]]) -> ChoiceSpace {
        ChoiceSpace::OneOf(
            options
                .iter()
                .map(|pools| ChoiceOption::new(pools.iter().map(|&size| pool(size)).collect()))
                .collect(),
        )
    }

    fn requirement(choices: ChoiceSpace) -> ResolvedRequirement {
        ResolvedRequirement::variable("r".into(), "r".into(), None, choices)
    }

    fn plans(requirements: &[ResolvedRequirement], max_plans: usize, seed: u64) -> Vec<Plan> {
        let total = requirements
            .iter()
            .map(|r| r.choices.len())
            .fold(1, usize::saturating_mul);
        let order = PlanOrder::shuffled(requirements, total, max_plans, Some(seed));
        (0..order.len())
            .map(|i| order.selections(i, requirements).unwrap())
            .collect()
    }

    /// How many plans took each option of the `one_of` at `requirement`.
    fn option_counts(plans: &[Plan], requirement: usize) -> HashMap<usize, usize> {
        let mut counts = HashMap::new();
        for plan in plans {
            if let Selection::Option { option, .. } = plan[requirement] {
                *counts.entry(option).or_insert(0) += 1;
            }
        }
        counts
    }

    #[test]
    fn test_sample_indices_are_sorted_and_repeat_for_a_seed() {
        let a = sample_indices(10_000, 300, Some(7));
        assert_eq!(a.len(), 300);
        assert!(a.windows(2).all(|w| w[0] < w[1]), "sorted and distinct");
        // Fresh `HashSet`s hash differently, so an unsorted collect would differ here.
        for _ in 0..20 {
            assert_eq!(sample_indices(10_000, 300, Some(7)), a);
        }
        assert_ne!(sample_indices(10_000, 300, Some(8)), a, "the seed matters");
    }

    #[test]
    fn test_a_space_within_the_cap_is_visited_whole() {
        let requirements = [requirement(one_of(&[&[1], &[4, 5]])), requirement(pool(3))];
        let visited = plans(&requirements, 63, 1);
        let distinct: HashSet<&Plan> = visited.iter().collect();
        assert_eq!((visited.len(), distinct.len()), (63, 63));
    }

    /// Stored analyses came from the plain sample, so one that starves nobody must be it.
    #[test]
    fn test_a_sample_that_starves_no_option_is_left_as_drawn() {
        let requirements = [
            requirement(one_of(&[&[50, 40], &[30, 30]])),
            requirement(pool(9)),
        ];
        let total = (50 * 40 + 30 * 30) * 9;
        let drawn: Vec<Plan> = shuffle_after_extremes(sample_numbers(total, 500, Some(3)), Some(3))
            .into_iter()
            .map(|n| plan_at(n, &requirements).unwrap())
            .collect();
        assert_eq!(plans(&requirements, 500, 3), drawn);
    }

    #[test]
    fn test_small_options_are_topped_up_with_distinct_plans() {
        // The second requirement gives even the one-combination option 40 distinct plans.
        let requirements = [
            requirement(one_of(&[&[2_000, 2_000], &[1], &[300], &[900, 900]])),
            requirement(pool(40)),
        ];
        let visited = plans(&requirements, 1_000, 5);
        assert_eq!(visited.len(), 1_000);
        let distinct: HashSet<&Plan> = visited.iter().collect();
        assert_eq!(distinct.len(), 1_000);

        let counts = option_counts(&visited, 0);
        let share = 1_000 / (4 * EQUAL_SHARE_DIVISOR);
        assert!((0..4).all(|o| counts[&o] >= share), "{counts:?}");
        assert!(
            counts[&0] > counts[&3],
            "still weighted by size: {counts:?}"
        );

        // Draws come from the whole of a pool, not its start.
        let highest = visited
            .iter()
            .filter_map(|plan| match &plan[0] {
                Selection::Option { option: 2, parts } => Some(&parts[0]),
                _ => None,
            })
            .filter_map(|part| match part {
                Selection::Listed(index) => Some(*index),
                Selection::Option { .. } => None,
            })
            .max();
        assert!(highest > Some(150), "{highest:?}");

        assert_eq!(
            visited,
            plans(&requirements, 1_000, 5),
            "same seed, same plans"
        );
        assert_ne!(visited, plans(&requirements, 1_000, 6), "the seed matters");
    }

    #[test]
    fn test_an_option_smaller_than_its_share_gives_all_it_has() {
        let requirements = [requirement(one_of(&[&[2_000, 2_000], &[3]]))];
        let visited = plans(&requirements, 1_000, 5);
        assert_eq!(option_counts(&visited, 0)[&1], 3);
        assert_eq!(visited.iter().collect::<HashSet<_>>().len(), 1_000);
    }

    /// Another `one_of` holds most of what makes the small option's plans distinct, so most
    /// plans tried cannot become a new one. That must not end the search.
    #[test]
    fn test_a_plan_that_cannot_move_does_not_end_the_top_up() {
        let requirements = [
            requirement(one_of(&[&[2_000, 2_000], &[1]])),
            requirement(one_of(&[&[1][..]; 30])),
        ];
        for seed in 0..5 {
            let visited = plans(&requirements, 1_000, seed);
            assert_eq!(option_counts(&visited, 0)[&1], 30, "seed {seed}");
        }
    }

    #[test]
    fn test_the_last_combinations_of_a_small_option_are_found() {
        let requirements = [requirement(one_of(&[&[2_000, 2_000], &[200]]))];
        for seed in 0..5 {
            let visited = plans(&requirements, 10_000, seed);
            assert_eq!(option_counts(&visited, 0)[&1], 200, "seed {seed}");
        }
    }

    /// A time limit cuts the order short, so the plans added must not all be at its end.
    #[test]
    fn test_topped_up_plans_are_spread_through_the_order() {
        let requirements = [requirement(one_of(&[&[2_000, 2_000], &[300]]))];
        let visited = plans(&requirements, 2_000, 5);
        assert_eq!(option_counts(&visited, 0)[&1], 100);
        let first_half = option_counts(&visited[..1_000], 0)[&1];
        assert!((30..=70).contains(&first_half), "{first_half} of 100");
    }

    /// Both small options are topped up, and not by putting them in the same plans.
    #[test]
    fn test_every_one_of_gets_its_small_option_topped_up() {
        for small in [&[1][..], &[2, 3]] {
            let requirements = [
                requirement(one_of(&[&[2_000, 2_000], small])),
                requirement(one_of(&[&[2_000, 2_000], small])),
            ];
            let visited = plans(&requirements, 1_000, 5);
            let share = visited.len() / (2 * EQUAL_SHARE_DIVISOR);
            let is_small =
                |plan: &Plan, at: usize| matches!(plan[at], Selection::Option { option: 1, .. });
            for at in 0..2 {
                let counts = option_counts(&visited, at);
                assert!(counts[&1] >= share, "{small:?}, one_of {at}: {counts:?}");
            }
            let both = visited.iter().filter(|p| is_small(p, 0) && is_small(p, 1));
            assert!(both.count() < share / 2, "{small:?}: mostly apart");
        }
    }

    /// The order is what a stored analysis is reproduced from, so it is pinned.
    #[test]
    fn test_a_seed_always_visits_the_same_plan_numbers() {
        let sample = shuffle_after_extremes(sample_numbers(1_000, 12, Some(7)), Some(7));
        assert_eq!(
            sample,
            [0, 999, 115, 766, 220, 478, 789, 92, 164, 444, 138, 713]
        );
        assert_eq!(
            shuffle_after_extremes((0..8).collect(), Some(7)),
            [0, 1, 5, 2, 7, 4, 3, 6]
        );
    }

    #[test]
    fn test_a_sample_without_a_one_of_is_numbered_and_keeps_both_ends() {
        let requirements = [
            requirement(pool(50)),
            requirement(pool(40)),
            requirement(pool(9)),
        ];
        let plan = |digits: [usize; 3]| digits.map(Selection::Listed).to_vec();
        assert_eq!(plan_at(10, &requirements), Some(plan([0, 1, 1])));
        let order = PlanOrder::shuffled(&requirements, 50 * 40 * 9, 100, Some(5));
        assert!(matches!(order, PlanOrder::Numbered(_)));
        let visited = plans(&requirements, 100, 5);
        assert_eq!(visited[0], plan([0, 0, 0]));
        assert_eq!(visited[1], plan([49, 39, 8]));
        assert_eq!(visited.iter().collect::<HashSet<_>>().len(), 100);
    }

    #[test]
    fn test_a_sample_too_small_to_share_still_gives_every_option_a_plan() {
        let requirements = [requirement(one_of(&[
            &[2_000, 2_000],
            &[1],
            &[2_000, 2_000],
        ]))];
        assert_eq!(option_counts(&plans(&requirements, 20, 5), 0)[&1], 1);
    }

    #[test]
    fn test_best_donor_spares_shares_and_extremes() {
        let donor = |by_option: &[Vec<usize>], shares: &[usize]| best_donor(by_option, shares);
        assert_eq!(
            donor(&[vec![0, 2, 3], vec![4], vec![1, 5, 6]], &[1; 3]),
            Some(0)
        );
        assert_eq!(
            donor(&[vec![2, 3], vec![4]], &[2, 1]),
            None,
            "none to spare"
        );
        assert_eq!(donor(&[vec![0, 1], vec![]], &[1, 1]), None, "only extremes");
    }

    #[test]
    fn test_the_extremes_come_first_and_survive_a_top_up() {
        let requirements = [requirement(one_of(&[
            &[2_000, 2_000],
            &[1],
            &[2_000, 2_000],
        ]))];
        let visited = plans(&requirements, 50, 5);
        assert_eq!(visited[0], [requirements[0].choices.selection(0).unwrap()]);
        assert_eq!(
            visited[1],
            [requirements[0].choices.last_selection().unwrap()]
        );
    }

    #[test]
    fn test_a_nested_one_of_has_its_options_represented() {
        let inner = one_of(&[&[1_000, 1_000], &[1]]);
        let outer = ChoiceSpace::OneOf(vec![
            ChoiceOption::new(vec![pool(20), inner]),
            ChoiceOption::new(vec![pool(2_000), pool(2_000)]),
        ]);
        let visited = plans(&[requirement(outer)], 1_000, 5);
        let inner_small = visited
            .iter()
            .filter(|plan| {
                matches!(&plan[0], Selection::Option { option: 0, parts }
                    if matches!(parts[1], Selection::Option { option: 1, .. }))
            })
            .count();
        // It has 20 plans in all; the outer option's own share is far larger.
        assert_eq!(inner_small, 20);
    }

    /// 2,000^8 per option is past `usize`: flat numbering would freeze the first pools.
    #[test]
    fn test_a_space_too_large_to_number_is_sampled_across_every_pool() {
        let requirements = [
            requirement(one_of(&[&[2_000; 8], &[2_000; 8], &[5]])),
            requirement(pool(100)),
        ];
        let visited = plans(&requirements, 300, 5);
        assert_eq!(visited.len(), 300);
        assert_eq!(visited, plans(&requirements, 300, 5));
        let first = Selection::Option {
            option: 0,
            parts: vec![Selection::Listed(0); 8],
        };
        let last = Selection::Option {
            option: 2,
            parts: vec![Selection::Listed(4)],
        };
        assert_eq!(visited[0], [first, Selection::Listed(0)]);
        assert_eq!(visited[1], [last, Selection::Listed(99)]);
        let counts = option_counts(&visited, 0);
        assert!(counts[&0] > 90 && counts[&1] > 90, "{counts:?}");
        assert_eq!(counts[&2], 300 / (3 * EQUAL_SHARE_DIVISOR));

        for part in 0..8 {
            let distinct: HashSet<&Selection> = visited
                .iter()
                .filter_map(|plan| match &plan[0] {
                    Selection::Option { option: 0, parts } => Some(&parts[part]),
                    _ => None,
                })
                .collect();
            assert!(
                distinct.len() > 80,
                "pool {part} varies: {}",
                distinct.len()
            );
        }
    }

    #[test]
    fn test_a_cap_below_the_number_of_options_is_respected() {
        let requirements = [requirement(one_of(&[&[100, 100][..]; 6]))];
        for cap in 0..5 {
            assert_eq!(plans(&requirements, cap, 5).len(), cap);
        }
    }
}
