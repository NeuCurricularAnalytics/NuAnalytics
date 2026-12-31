//! What a choice of courses does for the rest of a path: the needs it meets, and those it
//! leaves open.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher};

use super::needs::Needs;

/// What some courses do for the rest of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Effect {
    /// Needs they meet.
    pub met: Needs,
    /// Needs they have and do not meet.
    pub open: Needs,
    /// Courses that have to be added for them in any case, besides those for `open`.
    pub added: u32,
}

impl Effect {
    pub(super) fn with(self, other: Self) -> Self {
        let met = self.met | other.met;
        Self {
            met,
            open: (self.open | other.open).without(met),
            added: self.added + other.added,
        }
    }

    /// Whether this is at least as good for every path as `other`.
    fn beats(self, other: Self) -> bool {
        other.met.is_within(self.met)
            && self.open.is_within(other.open)
            && self.added <= other.added
    }
}

/// The effect of a way to fill some requirements. It has several, of which a student takes
/// one, where the way leaves something to choose that does not count as another way: which
/// course of a `{A, B}` in a pool, or which general-education courses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Effects(pub Vec<Effect>);

impl Effects {
    pub(super) fn none() -> Self {
        Self(vec![Effect::default()])
    }

    /// `effects`, in order and without those that another beats. It compares each two of them.
    pub(super) fn best_of(mut effects: Vec<Effect>) -> Self {
        effects.sort_unstable();
        effects.dedup();
        if effects.len() > 1 {
            let all = effects.clone();
            effects.retain(|&one| !all.iter().any(|&other| other != one && other.beats(one)));
        }
        Self(effects)
    }
}

/// The ways to fill some requirements, by their effects. They are gone through in the same
/// order in every run, and so take the same steps.
pub(super) type Ways = HashMap<Effects, u128, BuildHasherDefault<DefaultHasher>>;

/// The only way to fill requirements, with these effects.
pub(super) fn only_way(effects: Effects) -> Ways {
    Ways::from_iter([(effects, 1)])
}

/// The one way to fill nothing.
pub(super) fn one_way() -> Ways {
    only_way(Effects::none())
}

/// How many alternatives there are in all, which says what it takes to keep them.
pub(super) fn size_of(ways: &Ways) -> usize {
    ways.keys().map(|effects| effects.0.len()).sum()
}

/// What some requirements can do and may ask for.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Scope {
    /// The needs they can meet.
    pub meets: Needs,
    /// The needs they may have.
    pub asks: Needs,
}

impl Scope {
    pub(super) const EVERYTHING: Self = Self {
        meets: Needs::ALL,
        asks: Needs::ALL,
    };

    pub(super) fn of<'e>(effects: impl IntoIterator<Item = &'e Effects>) -> Self {
        let each = effects.into_iter().flat_map(|effects| &effects.0);
        each.fold(Self::default(), |scope, effect| Self {
            meets: scope.meets | effect.met,
            asks: scope.asks | effect.open,
        })
    }

    pub(super) fn and(self, other: Self) -> Self {
        Self {
            meets: self.meets | other.meets,
            asks: self.asks | other.asks,
        }
    }
}

/// What is still to come after each of `scopes`: those after it, and then `last`.
pub(super) fn after_each(scopes: &[Scope], last: Scope) -> Vec<Scope> {
    let mut after = vec![last; scopes.len()];
    for place in (1..scopes.len()).rev() {
        after[place - 1] = after[place].and(scopes[place]);
    }
    after
}

/// What there is beside each of `scopes`: the others, and `more`.
pub(super) fn beside_each(scopes: &[Scope], more: Scope) -> Vec<Scope> {
    let mut before = more;
    let mut beside = after_each(scopes, more);
    for (scope, beside) in scopes.iter().zip(&mut beside) {
        *beside = beside.and(before);
        before = before.and(*scope);
    }
    beside
}
