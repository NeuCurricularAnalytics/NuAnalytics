//! A set of needs.

use std::ops::{BitAnd, BitOr};

/// The most different needs a degree can have. Real ones have up to about fifty.
pub(super) const MOST_NEEDS: usize = 256;

/// A set of needs, one bit for each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Needs([u64; MOST_NEEDS / 64]);

impl Needs {
    pub(super) const NONE: Self = Self([0; MOST_NEEDS / 64]);
    pub(super) const ALL: Self = Self([u64::MAX; MOST_NEEDS / 64]);

    /// The need with this number, on its own.
    pub(super) const fn one(number: usize) -> Self {
        let mut needs = Self::NONE;
        needs.0[number / 64] = 1 << (number % 64);
        needs
    }

    pub(super) fn without(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & !others.0[i]))
    }

    /// The numbers of the needs, in order.
    pub(super) fn numbers(self) -> impl Iterator<Item = usize> {
        (0..MOST_NEEDS).filter(move |need| self.0[need / 64] >> (need % 64) & 1 == 1)
    }

    /// How many there are.
    pub(super) fn len(self) -> u32 {
        self.0.iter().map(|some| some.count_ones()).sum()
    }

    pub(super) fn is_empty(self) -> bool {
        self == Self::NONE
    }

    pub(super) fn is_within(self, others: Self) -> bool {
        self.without(others).is_empty()
    }

    /// Whether the two have a need in common.
    pub(super) fn meet(self, others: Self) -> bool {
        !(self & others).is_empty()
    }
}

impl BitOr for Needs {
    type Output = Self;

    fn bitor(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] | others.0[i]))
    }
}

impl BitAnd for Needs {
    type Output = Self;

    fn bitand(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & others.0[i]))
    }
}

impl FromIterator<Self> for Needs {
    fn from_iter<I: IntoIterator<Item = Self>>(each: I) -> Self {
        each.into_iter()
            .fold(Self::NONE, |together, needs| together | needs)
    }
}
