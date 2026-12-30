//! How a group's share of a field compares with its share of the school, from raw counts.
//!
//! The demographics answers round their percentages to two decimals and their ratios are
//! built on those. A figure that multiplies such a ratio multiplies its rounding too: 0.29
//! times 50 is 14.5, where the counts give 14.26. So these start from the counts.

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
    /// The group's share of the field over its share of the school, not rounded. `None`
    /// when the field has no graduates or the school graduated none of the group.
    fn parity(self) -> Option<f64> {
        if self.field == 0 || self.group_in_school == 0 {
            return None;
        }
        Some(share(self.group_in_field, self.field) / share(self.group_in_school, self.school))
    }

    /// Normalized percentage: 50 times the parity, so 50 means the two shares are equal. An
    /// index, not a share: it passes 100 when the parity passes 2, and the values for women
    /// and men need not add to 100.
    pub(super) fn normalized_pct(self) -> Option<f64> {
        self.parity().map(|parity| round2(50.0 * parity))
    }
}

/// `part` of `whole`, for counts of graduates, which are far below the 2^53 an `f64` holds.
#[allow(clippy::cast_precision_loss)]
pub(super) fn share(part: i64, whole: i64) -> f64 {
    part as f64 / whole as f64
}

/// Two decimals, as every percentage and ratio of these answers is given.
pub(super) fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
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
}
