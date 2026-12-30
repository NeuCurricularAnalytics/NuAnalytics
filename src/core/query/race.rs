//! The racial and ethnic groups IPEDS reports, and which of them a pooled row adds up.

use crate::core::json::parse_comma_list;

/// A racial or ethnic group IPEDS reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Race {
    Hispanic,
    Black,
    Asian,
    White,
    AmericanIndian,
    NativeHawaiian,
    TwoOrMore,
    NonresidentAlien,
    Unknown,
}

impl Race {
    /// Every group, in the order the answers list them.
    pub(super) const ALL: [Self; 9] = [
        Self::Hispanic,
        Self::Black,
        Self::Asian,
        Self::White,
        Self::AmericanIndian,
        Self::NativeHawaiian,
        Self::TwoOrMore,
        Self::NonresidentAlien,
        Self::Unknown,
    ];

    /// The name the answers give the group.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Hispanic => "Hispanic/Latino",
            Self::Black => "Black or African American",
            Self::Asian => "Asian",
            Self::White => "White",
            Self::AmericanIndian => "American Indian/Alaska Native",
            Self::NativeHawaiian => "Native Hawaiian/Pacific Islander",
            Self::TwoOrMore => "Two or More Races",
            Self::NonresidentAlien => "Nonresident Alien",
            Self::Unknown => "Unknown Race/Ethnicity",
        }
    }

    /// The short name a request can use: the group's columns in `completions`, without
    /// `_men` and `_women`.
    const fn key(self) -> &'static str {
        match self {
            Self::Hispanic => "hispanic",
            Self::Black => "black",
            Self::Asian => "asian",
            Self::White => "white",
            Self::AmericanIndian => "american_indian",
            Self::NativeHawaiian => "native_hawaiian",
            Self::TwoOrMore => "two_or_more",
            Self::NonresidentAlien => "nonresident_alien",
            Self::Unknown => "unknown_race",
        }
    }

    /// The group with this key or label, in any case.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|race| {
            name.eq_ignore_ascii_case(race.key()) || name.eq_ignore_ascii_case(race.label())
        })
    }
}

/// The groups a pooled row adds up, and when its field is too small to read much into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pooling {
    /// The groups, in the order the answers list them, each once.
    pub groups: Vec<Race>,
    /// A field where fewer than this many of the groups' graduates would be expected, at the
    /// school's rate, is marked `small_n`.
    pub small_n_cutoff: i64,
}

impl Pooling {
    /// Underrepresented minorities as IPEDS data is usually read: some definitions add Two
    /// or More Races, which a request can.
    const URM: [Race; 4] = [
        Race::Hispanic,
        Race::Black,
        Race::AmericanIndian,
        Race::NativeHawaiian,
    ];

    const SMALL_N_CUTOFF: i64 = 10;

    /// The pooling a request asks for: a comma-separated list of groups, each by its key or
    /// its label in any case, and a cutoff.
    ///
    /// # Errors
    /// The names that are no group, with the keys there are.
    pub(super) fn of(groups: Option<&str>, small_n_cutoff: Option<i64>) -> Result<Self, String> {
        let mut asked = Vec::new();
        let mut unknown = Vec::new();
        for name in groups.map_or_default(parse_comma_list) {
            match Race::named(&name) {
                Some(race) => asked.push(race),
                None => unknown.push(name),
            }
        }
        if !unknown.is_empty() {
            return Err(format!(
                "no such URM group: {}. The groups are {}",
                unknown.join(", "),
                Race::ALL.map(Race::key).join(", ")
            ));
        }
        let groups = if asked.is_empty() {
            Self::URM.to_vec()
        } else {
            Race::ALL
                .into_iter()
                .filter(|race| asked.contains(race))
                .collect()
        };
        Ok(Self {
            groups,
            // Far above any field, and low enough to multiply by a count of graduates.
            small_n_cutoff: small_n_cutoff
                .unwrap_or(Self::SMALL_N_CUTOFF)
                .clamp(0, i64::from(i32::MAX)),
        })
    }

    /// The labels of the groups, for an answer to say what its pooled row adds up.
    pub(super) fn labels(&self) -> Vec<&'static str> {
        self.groups.iter().map(|race| race.label()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urm_is_the_four_ipeds_groups_unless_the_request_says_otherwise() {
        let default = [
            Race::Hispanic,
            Race::Black,
            Race::AmericanIndian,
            Race::NativeHawaiian,
        ];
        for unset in [None, Some(""), Some(" , ")] {
            let pooling = Pooling::of(unset, None).unwrap();
            assert_eq!(
                (&pooling.groups[..], pooling.small_n_cutoff),
                (&default[..], 10)
            );
        }
        for (asked, used) in [(25, 25), (-1, 0), (i64::MAX, i64::from(i32::MAX))] {
            assert_eq!(Pooling::of(None, Some(asked)).unwrap().small_n_cutoff, used);
        }
    }

    #[test]
    fn groups_are_named_by_column_or_label_and_counted_once() {
        let named = |list| Pooling::of(Some(list), None).unwrap().groups;
        assert_eq!(named("two_or_more, black"), [Race::Black, Race::TwoOrMore]);
        assert_eq!(named("Hispanic/Latino,HISPANIC"), [Race::Hispanic]);
        for race in Race::ALL {
            assert_eq!(named(race.key()), [race]);
            assert_eq!(named(race.label()), [race]);
        }
    }

    #[test]
    fn a_group_that_does_not_exist_is_refused_with_the_ones_that_do() {
        let refusal = Pooling::of(Some("black,latinx,Women"), None).unwrap_err();
        assert!(refusal.contains("latinx, Women"), "{refusal}");
        for race in Race::ALL {
            assert!(refusal.contains(race.key()), "{refusal}");
        }
    }
}
