//! What a choice of courses does for the rest of a path: the needs it meets, and those it
//! leaves open.

use std::collections::HashMap;

use super::requisites::Needs;

/// What some courses do for the rest of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Effect {
    /// Needs they meet.
    pub(super) met: Needs,
    /// Needs they have and do not meet.
    pub(super) open: Needs,
}

impl Effect {
    pub(super) fn with(self, other: Self) -> Self {
        let met = self.met | other.met;
        Self {
            met,
            open: (self.open | other.open).without(met),
        }
    }

    /// This for what is still to come in `scope`: `None` when it leaves a need open that
    /// nothing there can meet.
    pub(super) fn within(self, scope: Scope) -> Option<Self> {
        self.open.are_within(scope.meets).then(|| Self {
            met: self.met & scope.asks,
            open: self.open,
        })
    }

    /// Whether this is at least as good for every path as `other`.
    pub(super) fn beats(self, other: Self) -> bool {
        other.met.are_within(self.met) && self.open.are_within(other.open)
    }
}

/// The effect of a way to fill some requirements. It has several, of which a student takes
/// one, where the way leaves something to choose that does not count as another way: which
/// course of a `{A, B}` in a pool, or which general-education courses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Effects(pub(super) Vec<Effect>);

impl Effects {
    pub(super) fn none() -> Self {
        Self(vec![Effect::default()])
    }

    /// These and `others` together.
    pub(super) fn with(&self, others: &Self) -> Self {
        let pairs = self
            .0
            .iter()
            .flat_map(|a| others.0.iter().map(|b| a.with(*b)));
        Self::of(pairs.collect())
    }

    /// `effects`, in order and without those that another beats.
    pub(super) fn of(mut effects: Vec<Effect>) -> Self {
        if effects.len() > 1 {
            effects.sort_unstable();
            effects.dedup();
            let all = effects.clone();
            effects.retain(|&one| !all.iter().any(|&other| other != one && other.beats(one)));
        }
        Self(effects)
    }
}

/// The ways to fill some requirements, by their effects.
pub(super) type Ways = HashMap<Effects, u128>;

pub(super) fn one_way() -> Ways {
    HashMap::from([(Effects::none(), 1)])
}

/// What the requirements still to come can do and may ask for.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Scope {
    /// The needs they can meet.
    pub(super) meets: Needs,
    /// The needs they may have.
    pub(super) asks: Needs,
}

impl Scope {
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
