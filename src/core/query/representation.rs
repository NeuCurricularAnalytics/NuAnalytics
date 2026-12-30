//! How a group's place in a field compares with its place in the school, from raw counts.
//!
//! The demographics answers round their percentages to two decimals and their ratios are
//! built on those. A figure that multiplies such a ratio multiplies its rounding too: 0.29
//! times 50 is 14.5, where the counts give 14.26. So these start from the counts.
//!
//! They also stay in whole numbers until the last step. In floating point an exact tie such
//! as 14.375 can come out just below itself and round down.

/// The four counts behind every comparison of one group with its school.
#[derive(Debug, Clone, Copy)]
pub(super) struct GroupCounts {
    /// The group's graduates in the field.
    pub group_in_field: i64,
    /// All graduates in the field.
    pub field: i64,
    /// The group's graduates in every field, the school's baseline.
    pub group_in_school: i64,
    /// All graduates in the baseline.
    pub school: i64,
}

impl GroupCounts {
    /// `scale` times the parity: the group's share of the field over its share of the
    /// school. `None` when the field has no graduates or the school graduated none of the
    /// group.
    fn scaled_parity(self, scale: i128) -> Option<f64> {
        rounded(
            scale * times(self.group_in_field, self.school),
            times(self.field, self.group_in_school),
        )
    }

    /// Normalized percentage: 50 times the parity, so 50 means the two shares are equal. An
    /// index, not a share: it passes 100 when the parity passes 2, and the values for women
    /// and men need not add to 100.
    pub(super) fn normalized_pct(self) -> Option<f64> {
        self.scaled_parity(50)
    }

    /// The parity as a representation ratio, 1.0 when the two shares are equal.
    pub(super) fn representation_ratio(self) -> Option<f64> {
        self.scaled_parity(1)
    }

    /// Uptake: the percentage of the group's graduates who took the field. `None` when the
    /// school graduated none of the group.
    pub(super) fn uptake_pct(self) -> Option<f64> {
        rounded(times(100, self.group_in_field), self.group_in_school.into())
    }

    /// This group's uptake over `other`'s. `None` when the school graduated none of this
    /// group, or nobody of `other` took the field.
    pub(super) fn uptake_over(self, other: Self) -> Option<f64> {
        rounded(
            times(self.group_in_field, other.group_in_school),
            times(self.group_in_school, other.group_in_field),
        )
    }

    /// Whether the field would have fewer than `cutoff` of the group's graduates if it had
    /// the school's share of them.
    pub(super) fn expects_fewer_than(self, cutoff: i64) -> bool {
        times(self.field, self.group_in_school) < times(cutoff, self.school)
    }
}

/// `a * b` in 128 bits: counts come from the database, and no two of them can overflow it.
fn times(a: i64, b: i64) -> i128 {
    i128::from(a) * i128::from(b)
}

/// `numerator / denominator` to two decimals, a tie rounding up, as every percentage and
/// ratio of these answers is given. `None` when the denominator is 0.
fn rounded(numerator: i128, denominator: i128) -> Option<f64> {
    if denominator == 0 {
        return None;
    }
    let hundredths = (200 * numerator + denominator).div_euclid(2 * denominator);
    // Exact far beyond any real count: an `f64` holds every whole number up to 2^53.
    #[allow(clippy::cast_precision_loss)]
    Some(hundredths as f64 / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn counts(
        group_in_field: i64,
        field: i64,
        group_in_school: i64,
        school: i64,
    ) -> GroupCounts {
        GroupCounts {
            group_in_field,
            field,
            group_in_school,
            school,
        }
    }

    /// IPEDS bachelor's first majors, CIP 11.0101 and 11.0701, worked out by hand from the
    /// counts: 50 * (in field / field) / (in school / school).
    #[test]
    fn normalized_pct_matches_values_worked_out_from_the_counts() {
        for (name, group, expected) in [
            (
                "Colorado State 2025, women",
                counts(44, 276, 3069, 5492),
                14.26,
            ),
            (
                "Colorado State 2025, men",
                counts(232, 276, 2423, 5492),
                95.26,
            ),
            ("Duke 2025, women", counts(92, 238, 1295, 2258), 33.70),
            (
                "Montana State 2022-2025, women",
                counts(70, 413, 5326, 10_565),
                16.81,
            ),
            (
                "Montana 2022-2025, women",
                counts(16, 71, 2815, 4751),
                19.02,
            ),
            ("the same share in both", counts(3, 6, 50, 100), 50.0),
            ("none in the field", counts(0, 6, 50, 100), 0.0),
            (
                "three times the school's share",
                counts(6, 10, 20, 100),
                150.0,
            ),
        ] {
            assert_eq!(group.normalized_pct(), Some(expected), "{name}");
        }
    }

    #[test]
    fn normalized_pct_is_none_where_there_is_nothing_to_divide_by() {
        for (name, group) in [
            ("no graduates in the field", counts(0, 0, 50, 100)),
            ("none of the group at the school", counts(0, 6, 0, 100)),
            ("an empty baseline", counts(0, 6, 0, 0)),
        ] {
            assert_eq!(group.normalized_pct(), None, "{name}");
        }
    }

    #[test]
    fn a_ratio_is_the_parity_from_the_counts() {
        for (name, group, expected) in [
            (
                "Colorado State 2025, URM",
                counts(39, 276, 909, 5492),
                Some(0.85),
            ),
            ("Duke 2025, URM", counts(45, 238, 437, 2258), Some(0.98)),
            ("a tie, 4.125", counts(2, 3, 80, 495), Some(4.13)),
            (
                "none of the group at the school",
                counts(0, 6, 0, 100),
                None,
            ),
        ] {
            assert_eq!(group.representation_ratio(), expected, "{name}");
        }
    }

    /// IPEDS bachelor's first majors, CIP 11.0101 and 11.0701.
    #[test]
    fn uptake_is_the_part_of_the_group_that_chose_the_field() {
        for (name, group, expected) in [
            (
                "Colorado State 2025, women",
                counts(44, 276, 3069, 5492),
                Some(1.43),
            ),
            (
                "Colorado State 2025, men",
                counts(232, 276, 2423, 5492),
                Some(9.57),
            ),
            (
                "United States 2022, women",
                counts(13_923, 65_915, 1_192_798, 2_036_336),
                Some(1.17),
            ),
            (
                "United States 2022, men",
                counts(51_992, 65_915, 843_538, 2_036_336),
                Some(6.16),
            ),
            (
                "United States 2025, women",
                counts(19_303, 83_867, 1_187_706, 2_041_806),
                Some(1.63),
            ),
            (
                "United States 2025, men",
                counts(64_564, 83_867, 854_100, 2_041_806),
                Some(7.56),
            ),
            ("none in the field", counts(0, 6, 50, 100), Some(0.0)),
            (
                "none of the group at the school",
                counts(0, 6, 0, 100),
                None,
            ),
        ] {
            assert_eq!(group.uptake_pct(), expected, "{name}");
        }
    }

    #[test]
    fn the_uptake_ratio_is_mens_over_womens_from_the_counts() {
        let women = counts(44, 276, 3069, 5492);
        let men = counts(232, 276, 2423, 5492);
        // From the rounded rates it would be 9.57 / 1.43 = 6.69.
        assert_eq!(men.uptake_over(women), Some(6.68));
        assert_eq!(women.uptake_over(men), Some(0.15));
        let no_men = counts(0, 276, 2423, 5492);
        assert_eq!(no_men.uptake_over(women), Some(0.0));
        for (name, men, women) in [
            ("no women in the field", men, counts(0, 276, 3069, 5492)),
            ("no women at the school", men, counts(0, 276, 0, 5492)),
            ("no men at the school", counts(0, 276, 0, 5492), women),
        ] {
            assert_eq!(men.uptake_over(women), None, "{name}");
        }
    }

    #[test]
    fn exact_ties_round_up_in_every_figure() {
        // 14.375, 25.625 and 1.375.
        assert_eq!(counts(23, 30, 160, 200).uptake_pct(), Some(14.38));
        assert_eq!(counts(1, 2, 160, 164).normalized_pct(), Some(25.63));
        let twice = counts(11, 20, 100, 200).uptake_over(counts(8, 20, 100, 200));
        assert_eq!(twice, Some(1.38));
    }

    #[test]
    fn counts_no_school_has_do_not_overflow() {
        // Any member can write counts, and a sum of them can pass what 64 bits hold when
        // multiplied. The same share in both is still a parity of 1.
        let huge = 4_000_000_000;
        let group = counts(huge / 2, huge, huge, 2 * huge);
        assert_eq!(group.representation_ratio(), Some(1.0));
        assert_eq!(group.normalized_pct(), Some(50.0));
        assert_eq!(group.uptake_over(group), Some(1.0));
        assert!(!group.expects_fewer_than(i64::from(i32::MAX) / 2));
    }

    #[test]
    fn small_fields_are_judged_by_the_graduates_expected_not_the_ones_there() {
        // 276 * 909 / 5492 is 45.7 expected; 4 * 38 / 220 is 0.7.
        assert!(!counts(39, 276, 909, 5492).expects_fewer_than(10));
        assert!(counts(2, 4, 38, 220).expects_fewer_than(10));
        // Exactly the cutoff is not fewer, however many there are.
        assert!(!counts(0, 100, 10, 100).expects_fewer_than(10));
        assert!(counts(50, 100, 9, 100).expects_fewer_than(10));
        assert!(!counts(0, 0, 0, 0).expects_fewer_than(0));
    }
}
