//! The ways to satisfy one requirement, kept factored instead of multiplied out.
//!
//! A `one_of` option holding several `select` pools has as many combinations as the
//! product of its pools — millions for an ordinary specialization with four of them, more
//! than fits in memory. A [`ChoiceSpace`] stores each pool once and works out combination `i`
//! when it is asked for, so its memory is the *sum* of the pools, not their product.
//!
//! Options come one after another, and within an option the last pool varies fastest. A
//! seeded sample is drawn as indices, so changing this order changes every stored analysis.

use fastrand::Rng;

/// One way to satisfy a requirement: the course references it takes.
pub type Choice = Vec<String>;

/// Which choice of a [`ChoiceSpace`] is meant, one decision at a time.
///
/// A plain index does the same job until the space has more choices than a `usize` can
/// count. It also hides what a sampler needs to see: which option of a `one_of` was taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Selection {
    /// An index into [`ChoiceSpace::Listed`].
    Listed(usize),
    /// An option of [`ChoiceSpace::OneOf`], and what was taken from each of its parts.
    Option {
        /// Position of the option.
        option: usize,
        /// One selection per part of the option.
        parts: Vec<Self>,
    },
}

/// Every way to satisfy one requirement, addressable by index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceSpace {
    /// The choices themselves.
    Listed(Vec<Choice>),
    /// The options of a `one_of`: exactly one is taken.
    OneOf(Vec<ChoiceOption>),
}

/// One option of a `one_of`: a choice from each of its parts, taken together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceOption {
    parts: Vec<ChoiceSpace>,
}

impl ChoiceSpace {
    /// How many choices there are, stopping at `usize::MAX`.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Listed(choices) => choices.len(),
            Self::OneOf(options) => options
                .iter()
                .map(ChoiceOption::len)
                .fold(0, usize::saturating_add),
        }
    }

    /// Whether there is no way to satisfy the requirement.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Listed(choices) => choices.is_empty(),
            Self::OneOf(options) => options.iter().all(ChoiceOption::is_empty),
        }
    }

    /// Choice number `index`, or `None` past the end.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Choice> {
        self.selection(index)
            .map(|selection| self.build(&selection))
    }

    /// The first choice: the first usable option, with the first choice of each of its parts.
    #[must_use]
    pub fn first(&self) -> Option<Choice> {
        self.get(0)
    }

    /// Every choice in index order, each built as it is reached.
    pub fn iter(&self) -> impl Iterator<Item = Choice> + '_ {
        (0..self.len()).map_while(|index| self.get(index))
    }

    /// The decisions that make up choice number `index`, or `None` past the end.
    #[must_use]
    pub fn selection(&self, mut index: usize) -> Option<Selection> {
        match self {
            Self::Listed(choices) => (index < choices.len()).then_some(Selection::Listed(index)),
            Self::OneOf(options) => {
                for (position, option) in options.iter().enumerate() {
                    let len = option.len();
                    if index < len {
                        return option.selection(position, index);
                    }
                    index -= len;
                }
                None
            }
        }
    }

    /// The decisions that make up the last choice, or `None` when there is none. Correct
    /// even when the space is too large for the last index to be a `usize`.
    #[must_use]
    pub(super) fn last_selection(&self) -> Option<Selection> {
        match self {
            Self::Listed(choices) => choices.len().checked_sub(1).map(Selection::Listed),
            Self::OneOf(options) => {
                let (position, option) =
                    options.iter().enumerate().rfind(|(_, o)| !o.is_empty())?;
                Some(Selection::Option {
                    option: position,
                    parts: option
                        .parts
                        .iter()
                        .filter_map(Self::last_selection)
                        .collect(),
                })
            }
        }
    }

    /// A choice drawn uniformly from all of them, or `None` when there is none.
    #[must_use]
    pub(super) fn random_selection(&self, rng: &mut Rng) -> Option<Selection> {
        match self {
            Self::Listed(choices) => {
                (!choices.is_empty()).then(|| Selection::Listed(rng.usize(0..choices.len())))
            }
            Self::OneOf(options) => {
                let mut target = rng.f64() * self.size();
                let mut taken = None;
                for (position, option) in options.iter().enumerate().filter(|(_, o)| !o.is_empty())
                {
                    taken = Some((position, option));
                    target -= option.size();
                    if target < 0.0 {
                        break;
                    }
                }
                taken.map(|(position, option)| option.random_selection(position, rng))
            }
        }
    }

    /// The courses `selection` stands for. Passing a selection made for another space is a
    /// caller's mistake: it panics in a debug build and otherwise yields what it can.
    #[must_use]
    pub fn build(&self, selection: &Selection) -> Choice {
        let mut choice = Vec::new();
        self.append(selection, &mut choice);
        choice
    }

    fn append(&self, selection: &Selection, out: &mut Choice) {
        match (self, selection) {
            (Self::Listed(choices), Selection::Listed(index)) => {
                out.extend(choices.get(*index).into_iter().flatten().cloned());
            }
            (Self::OneOf(options), Selection::Option { option, parts }) => {
                if let Some(option) = options.get(*option) {
                    for (part, taken) in option.parts.iter().zip(parts) {
                        part.append(taken, out);
                    }
                }
            }
            _ => debug_assert!(false, "a selection from a different space"),
        }
    }

    /// [`Self::len`] without its ceiling, as an approximation.
    #[allow(clippy::cast_precision_loss)] // used only as a sampling weight
    fn size(&self) -> f64 {
        match self {
            Self::Listed(choices) => choices.len() as f64,
            Self::OneOf(options) => options.iter().map(ChoiceOption::size).sum(),
        }
    }

    /// The most courses any one choice takes.
    #[must_use]
    pub fn max_courses(&self) -> usize {
        match self {
            Self::Listed(choices) => choices.iter().map(Vec::len).max().unwrap_or(0),
            Self::OneOf(options) => options
                .iter()
                .filter(|option| !option.is_empty())
                .map(ChoiceOption::max_courses)
                .max()
                .unwrap_or(0),
        }
    }

    /// Only the choices whose courses *all* pass `keep`, in the same order.
    ///
    /// Filtering each pool is the same as filtering their product, because a combination
    /// passes exactly when each of its parts does.
    #[must_use]
    pub fn retain_all(&self, keep: &impl Fn(&str) -> bool) -> Self {
        match self {
            Self::Listed(choices) => Self::Listed(
                choices
                    .iter()
                    .filter(|choice| choice.iter().all(|course| keep(course)))
                    .cloned()
                    .collect(),
            ),
            Self::OneOf(options) => Self::OneOf(
                options
                    .iter()
                    .map(|option| ChoiceOption {
                        parts: option.parts.iter().map(|p| p.retain_all(keep)).collect(),
                    })
                    .filter(|option| !option.is_empty())
                    .collect(),
            ),
        }
    }

    /// Without the choices, and the `one_of` options, that take no course.
    ///
    /// An option with several parts that can each take a course is kept whole, including
    /// the combination that takes nothing from any of them.
    #[must_use]
    pub(super) fn retain_non_empty(&self) -> Self {
        match self {
            Self::Listed(choices) => {
                Self::Listed(choices.iter().filter(|c| !c.is_empty()).cloned().collect())
            }
            Self::OneOf(options) => Self::OneOf(
                options
                    .iter()
                    .filter_map(ChoiceOption::retain_non_empty)
                    .collect(),
            ),
        }
    }
}

impl ChoiceOption {
    /// An option taking one choice from each of `parts`. With no parts it is satisfied by
    /// taking nothing.
    #[must_use]
    pub const fn new(parts: Vec<ChoiceSpace>) -> Self {
        Self { parts }
    }

    /// How many combinations the option has, stopping at `usize::MAX`.
    #[must_use]
    pub fn len(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        self.parts
            .iter()
            .map(ChoiceSpace::len)
            .fold(1, usize::saturating_mul)
    }

    /// Whether some part cannot be satisfied, so the option cannot be either.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.iter().any(ChoiceSpace::is_empty)
    }

    /// What the option takes one choice from each of.
    #[must_use]
    pub fn parts(&self) -> &[ChoiceSpace] {
        &self.parts
    }

    /// Combination `index` of this option, which sits at `position` in its `one_of`.
    pub(super) fn selection(&self, position: usize, index: usize) -> Option<Selection> {
        Some(Selection::Option {
            option: position,
            parts: select_from_each(self.parts.iter(), index)?,
        })
    }

    /// A combination of this option drawn uniformly; `position` as in its `one_of`.
    #[must_use]
    pub(super) fn random_selection(&self, position: usize, rng: &mut Rng) -> Selection {
        Selection::Option {
            option: position,
            parts: self
                .parts
                .iter()
                .filter_map(|part| part.random_selection(rng))
                .collect(),
        }
    }

    fn size(&self) -> f64 {
        self.parts.iter().map(ChoiceSpace::size).product()
    }

    /// See [`ChoiceSpace::retain_non_empty`]; `None` when the option never takes a course.
    fn retain_non_empty(&self) -> Option<Self> {
        let mut option = self.clone();
        let mut taking = option.parts.iter_mut().filter(|p| p.max_courses() > 0);
        let only = taking.next()?;
        if taking.next().is_none() {
            *only = only.retain_non_empty();
        }
        Some(option)
    }

    fn max_courses(&self) -> usize {
        self.parts.iter().map(ChoiceSpace::max_courses).sum()
    }
}

/// One selection from each of `spaces`, for `index` read as a mixed-radix number with one
/// digit per space, the last varying fastest. `None` when a space has nothing to select.
pub(super) fn select_from_each<'a>(
    spaces: impl DoubleEndedIterator<Item = &'a ChoiceSpace>,
    mut index: usize,
) -> Option<Vec<Selection>> {
    let mut selections = spaces
        .rev()
        .map(|space| {
            let len = space.len().max(1);
            let digit = index % len;
            index /= len;
            space.selection(digit)
        })
        .collect::<Option<Vec<Selection>>>()?;
    selections.reverse();
    Some(selections)
}

impl From<Vec<Choice>> for ChoiceSpace {
    fn from(choices: Vec<Choice>) -> Self {
        Self::Listed(choices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(choices: &[&[&str]]) -> ChoiceSpace {
        ChoiceSpace::Listed(
            choices
                .iter()
                .map(|c| c.iter().map(ToString::to_string).collect())
                .collect(),
        )
    }

    /// A pool of `size` single-course choices, `{prefix}0`, `{prefix}1`, ….
    fn pool(prefix: &str, size: usize) -> ChoiceSpace {
        ChoiceSpace::Listed((0..size).map(|i| vec![format!("{prefix}{i}")]).collect())
    }

    /// The list a space stands for, multiplied out the way the resolver used to.
    fn multiplied_out(space: &ChoiceSpace) -> Vec<Choice> {
        match space {
            ChoiceSpace::Listed(choices) => choices.clone(),
            ChoiceSpace::OneOf(options) => options
                .iter()
                .flat_map(|option| {
                    option.parts.iter().fold(vec![Vec::new()], |product, part| {
                        let part = multiplied_out(part);
                        product
                            .iter()
                            .flat_map(|taken: &Choice| {
                                part.iter().map(|c| [taken.clone(), c.clone()].concat())
                            })
                            .collect()
                    })
                })
                .collect(),
        }
    }

    /// Options of several pools, of nothing, and of another `one_of`.
    fn mixed_space() -> ChoiceSpace {
        ChoiceSpace::OneOf(vec![
            ChoiceOption::new(vec![
                pool("A", 3),
                listed(&[&["X", "Y"], &[]]),
                pool("B", 4),
            ]),
            ChoiceOption::new(Vec::new()),
            ChoiceOption::new(vec![
                ChoiceSpace::OneOf(vec![
                    ChoiceOption::new(vec![pool("C", 2), pool("D", 2)]),
                    ChoiceOption::new(vec![listed(&[&["X"]])]),
                ]),
                pool("A", 2),
            ]),
        ])
    }

    #[test]
    fn test_choices_match_the_multiplied_out_list_in_order() {
        let space = mixed_space();
        let expected = multiplied_out(&space);
        assert_eq!(expected.len(), 3 * 2 * 4 + 1 + (2 * 2 + 1) * 2);
        assert_eq!(space.len(), expected.len());
        assert_eq!(space.iter().collect::<Vec<_>>(), expected);
        assert_eq!(space.first().as_ref(), expected.first());
        assert_eq!(space.get(expected.len()), None);
        assert_eq!(space.last_selection(), space.selection(expected.len() - 1));
        assert_eq!(
            space.max_courses(),
            expected.iter().map(Vec::len).max().unwrap()
        );
    }

    #[test]
    fn test_filtering_the_pools_equals_filtering_the_list() {
        let space = mixed_space();
        for dropped in [&["X"][..], &["A0", "B3"], &["C0", "C1"], &["A0", "A1"]] {
            let keep = |course: &str| !dropped.contains(&course);
            let mut expected = multiplied_out(&space);
            expected.retain(|choice| choice.iter().all(|c| keep(c)));
            let kept = space.retain_all(&keep);
            assert_eq!(kept.iter().collect::<Vec<_>>(), expected, "{dropped:?}");
            assert_eq!(kept.len(), expected.len(), "{dropped:?}");
        }
        assert!(space.retain_all(&|_| false).retain_non_empty().is_empty());
    }

    #[test]
    fn test_retain_non_empty_drops_the_choices_that_take_nothing() {
        let space = ChoiceSpace::OneOf(vec![
            ChoiceOption::new(vec![listed(&[&[]]), listed(&[&["X"], &[]])]),
            ChoiceOption::new(vec![listed(&[&[], &[]])]),
            ChoiceOption::new(vec![pool("A", 2)]),
        ]);
        assert_eq!(space.max_courses(), 1);
        let kept: Vec<Choice> = space.retain_non_empty().iter().collect();
        assert_eq!(kept, [["X"], ["A0"], ["A1"]]);

        // Two parts that can each take a course: the option stays whole.
        let either = || listed(&[&["X"], &[]]);
        let space = ChoiceSpace::OneOf(vec![
            ChoiceOption::new(vec![listed(&[&[]])]),
            ChoiceOption::new(vec![either(), either()]),
        ]);
        assert_eq!(space.retain_non_empty().len(), 4);
    }

    /// 2,000^30 choices: far past any integer, and every one still reachable.
    #[test]
    fn test_a_space_too_large_to_count_is_not_cut_short() {
        let pools = 30;
        let space = ChoiceSpace::OneOf(vec![ChoiceOption::new(vec![pool("A", 2_000); pools])]);
        assert_eq!(space.len(), usize::MAX);
        let last = space.last_selection().unwrap();
        assert_eq!(space.build(&last), vec!["A1999"; pools]);

        let mut rng = Rng::with_seed(1);
        let first_courses: std::collections::HashSet<String> = (0..50)
            .map(|_| space.build(&space.random_selection(&mut rng).unwrap())[0].clone())
            .collect();
        assert!(
            first_courses.len() > 40,
            "draws reach across the first pool, not just its start: {first_courses:?}"
        );
    }

    #[test]
    fn test_an_option_that_cannot_be_satisfied_is_never_taken() {
        let dead = || ChoiceOption::new(vec![pool("A", 3), pool("Z", 0)]);
        let space = ChoiceSpace::OneOf(vec![dead(), ChoiceOption::new(vec![pool("B", 2)]), dead()]);
        assert_eq!((space.len(), space.is_empty()), (2, false));
        assert_eq!(space.iter().collect::<Vec<_>>(), [["B0"], ["B1"]]);
        assert_eq!(space.last_selection(), space.selection(1));

        let none = ChoiceSpace::OneOf(vec![dead()]);
        assert!(none.is_empty());
        assert_eq!((none.max_courses(), none.first()), (0, None));
        assert_eq!(none.last_selection(), None);
        assert_eq!(none.random_selection(&mut Rng::with_seed(1)), None);
    }

    #[test]
    fn test_random_selection_weighs_options_by_their_combinations() {
        let space = ChoiceSpace::OneOf(vec![
            ChoiceOption::new(vec![pool("A", 10), pool("B", 10)]),
            ChoiceOption::new(vec![pool("C", 300)]),
            ChoiceOption::new(vec![ChoiceSpace::Listed(Vec::new())]),
        ]);
        let mut rng = Rng::with_seed(1);
        let first = (0..4_000)
            .filter(|_| {
                matches!(
                    space.random_selection(&mut rng),
                    Some(Selection::Option { option: 0, .. })
                )
            })
            .count();
        assert!((900..1_100).contains(&first), "a quarter: got {first}");
        assert_eq!(
            ChoiceSpace::OneOf(Vec::new()).random_selection(&mut rng),
            None
        );
    }
}
