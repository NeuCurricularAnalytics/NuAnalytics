//! Placeholder course names and the credits they stand for.
//!
//! A placeholder is a synthetic course standing in for credits no specific course was
//! chosen for: `ELEC001` from the generic filler, `FE01` from a wildcard requirement such
//! as free electives. It has no catalog entry, so **its name is the only record of its
//! credits**, and this module is the single place that turns credits into names and names
//! into credits.
//!
//! | name | credits | |
//! |---|---|---|
//! | `FE03`, `ELEC001` | 3 | a full placeholder |
//! | `FE07S`, `ELEC002S` | 2 | the original short form; still written for 2 |
//! | `FE05S1`, `ELEC004S0.5`, `FE01S100` | 1, 0.5, 100 | any other amount |
//!
//! Before this module the rule was "ends in `S` → 2, otherwise 3", re-implemented in seven
//! places that had already drifted (one also accepted an `SM` suffix nothing produced).
//! Worse, with no way to say 1 credit, every remainder of 1 was written as a 2-credit `S`:
//! a wildcard block stating 10 credits counted as 11, and 687 such blocks in the stored
//! corpus each over-counted by one credit in every plan that contained them.

use std::collections::HashMap;

use crate::core::models::Course;
use crate::core::statistics::median;

/// Prefix of the generic free-elective filler, `ELEC001`, `ELEC002S`, …
///
/// Also a real subject at some schools (electrical engineering), so the prefix alone does
/// not make a course filler: see [`is_elective_filler`].
pub const ELECTIVE_PREFIX: &str = "ELEC";

/// Whether `key` is the generic filler: named like it, and no course of the catalog.
///
/// Told by the prefix alone, a required `ELEC2200` was removed from every plan and replaced
/// with filler.
#[must_use]
pub fn is_elective_filler(key: &str, in_catalog: impl Fn(&str) -> bool) -> bool {
    key.starts_with(ELECTIVE_PREFIX) && !in_catalog(key)
}

/// Whether a course key is named like a placeholder: the elective filler, or two to four letters
/// and a number below 100, as `FE01`, `WRTC01` or `FE05S1`. Real courses are numbered from 100.
///
/// Judges the name alone. A real course can have such a name (`ELEC2200`, `CS70`), so a caller
/// with a catalog asks it first.
#[must_use]
pub fn is_placeholder_course(key: &str) -> bool {
    if key.starts_with(ELECTIVE_PREFIX) {
        return true;
    }
    let rest = key.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let letters = key.len() - rest.len();
    // What follows the `S` is credits: `FE99S1` is number 99.
    let (number, credits) = rest.split_once('S').unwrap_or((rest, ""));
    (2..=4).contains(&letters)
        && credits.chars().all(is_of_a_number)
        && number.chars().all(|c| c.is_ascii_digit())
        && number.parse::<u32>().is_ok_and(|number| number < 100)
}

/// Credits of the usual course at most schools, and of a placeholder without a marker.
pub const FULL_PLACEHOLDER_CREDITS: f32 = 3.0;

/// Credits of the historical short form, `…S`.
pub const SHORT_PLACEHOLDER_CREDITS: f32 = 2.0;

/// Usual course credits that a placeholder of 3 stands for well enough.
const ABOUT_THREE: std::ops::RangeInclusive<f64> = 2.0..=5.0;

/// Credits a placeholder name stands for.
///
/// Parsed by structure — letters (the prefix), an optional `_`, digits (the number), then
/// the credit marker: nothing for 3, `S` for 2, `S<n>` for `n`. Only meaningful for names
/// that are placeholders; a real course's credits come from the catalog.
///
/// The marker is found *after the number*, never by searching for the last `S`: many
/// prefixes end in one (`NS` for natural sciences, `PSS`, `GES`). The last-`S` reading
/// credited `NS04` with 4, and a course key that missed the catalog, such as `METCS201`,
/// with 201 — which is how whole plans reached the thousands.
#[must_use]
pub fn placeholder_credits(name: &str) -> f32 {
    let after_prefix = name.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let after_prefix = after_prefix.strip_prefix('_').unwrap_or(after_prefix);
    let marker = after_prefix.trim_start_matches(|c: char| c.is_ascii_digit());
    match marker.strip_prefix('S') {
        Some("") => SHORT_PLACEHOLDER_CREDITS,
        Some(n) if n.chars().all(is_of_a_number) => n.parse().unwrap_or(FULL_PLACEHOLDER_CREDITS),
        _ => FULL_PLACEHOLDER_CREDITS,
    }
}

const fn is_of_a_number(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

/// Credits of the median course of a degree. `None` when none carries any.
#[must_use]
pub fn usual_credits<S: std::hash::BuildHasher>(
    courses: &HashMap<String, Course, S>,
) -> Option<f64> {
    let credits = courses
        .values()
        .map(|course| f64::from(course.actual_credits()));
    let carrying: Vec<f64> = credits
        .filter(|credits| credits.is_finite() && *credits > 0.0)
        .map(|credits| (credits * 1e4).round() / 1e4)
        .collect();
    median(&carrying)
}

/// The credits of a full placeholder in one degree: about those of its usual course.
///
/// 3 where the usual course carries 2 to 5, which is most schools. Where it carries 100 units,
/// 12, or 1, a placeholder does too. Of 3 everywhere, a plan of 4,200 units held 837 of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaceholderSize(f32);

impl Default for PlaceholderSize {
    fn default() -> Self {
        Self(FULL_PLACEHOLDER_CREDITS)
    }
}

impl PlaceholderSize {
    /// The size for a degree with these courses.
    #[must_use]
    pub fn of<S: std::hash::BuildHasher>(courses: &HashMap<String, Course, S>) -> Self {
        usual_credits(courses).map_or_else(Self::default, Self::for_usual)
    }

    /// The size where the usual course carries `usual` credits.
    #[must_use]
    pub fn for_usual(usual: f64) -> Self {
        if ABOUT_THREE.contains(&usual) {
            return Self::default();
        }
        #[allow(clippy::cast_possible_truncation)] // credits are small
        let credits = usual.max(1.0) as f32;
        Self(credits)
    }

    /// The credits of a full placeholder.
    #[must_use]
    pub const fn credits(self) -> f32 {
        self.0
    }

    /// How many times the usual 3 credits a course carries here.
    #[must_use]
    pub fn scale(self) -> f32 {
        self.0 / FULL_PLACEHOLDER_CREDITS
    }

    /// Names covering exactly `credits`: full placeholders, and one for what is left, so that
    /// filler never takes a plan past the credits it is there to reach. 8 credits are 3, 3
    /// and 2.
    ///
    /// Numbered from `first` with `width` digits (`FE01`, `ELEC001`): two requirements of one
    /// plan can share a prefix, and a plan holds each name once. Credits count to the
    /// hundredth; less is noise of the arithmetic.
    #[must_use]
    pub fn names(self, prefix: &str, first: u32, credits: f32, width: usize) -> Vec<String> {
        let (whole, size) = (hundredths(credits), hundredths(self.0).max(1));
        let full = u32::try_from(whole / size).unwrap_or(u32::MAX);
        let sizes = std::iter::repeat_n(size, full as usize);
        let rest = Some(whole % size).filter(|&rest| rest > 0);
        (first..)
            .zip(sizes.chain(rest))
            .map(|(number, credits)| format!("{prefix}{number:0width$}{}", marker(credits)))
            .collect()
    }

    /// The placeholders of one requirement, rebuilt to cover `credits` instead: the prefix, the
    /// numbering and the width stay those of the first.
    #[must_use]
    pub(crate) fn resized(self, names: &[&str], credits: f32) -> Vec<String> {
        let Some(name) = names.first() else {
            return Vec::new();
        };
        let number = name.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let prefix = &name[..name.len() - number.len()];
        let digits: String = number.chars().take_while(char::is_ascii_digit).collect();
        let first = digits.parse().unwrap_or(1);
        self.names(prefix, first, credits, digits.len().max(1))
    }

    /// The generic free-elective filler, `ELEC001`…, for `credits`.
    #[must_use]
    pub fn electives(self, credits: f32) -> Vec<String> {
        self.names(ELECTIVE_PREFIX, 1, credits, 3)
    }
}

/// `credits` in whole hundredths, 0 for less than none.
fn hundredths(credits: f32) -> u64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // saturates
    let whole = (f64::from(credits) * 100.0).round() as u64;
    whole
}

/// What a name ends in when it stands for these credits.
fn marker(hundredths: u64) -> String {
    match hundredths {
        300 => String::new(),
        200 => "S".to_string(),
        #[allow(clippy::cast_precision_loss)] // small
        other => format!("S{}", other as f64 / 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_are_read_from_every_name_form() {
        for (name, want) in [
            ("FE03", 3.0),
            ("ELEC001", 3.0),
            ("FE07S", 2.0),
            ("ELEC002S", 2.0),
            ("FE05S1", 1.0),
            ("ELEC004S1", 1.0),
            ("FE05S2", 2.0),
            // Numbered 99 must not merge into 991 — the recogniser had that bug.
            ("FE99S1", 1.0),
            // Prefixes ending in S: the marker comes after the number, not at the last S.
            ("NS04", 3.0),
            ("PSS01", 3.0),
            ("PSS02S1", 1.0),
            ("GES03S", 2.0),
            ("HSSI04", 3.0),
            ("WS12", 3.0),
            ("S01", 3.0),
            // Any other amount, parts of a credit too.
            ("FE01S100", 100.0),
            ("ELEC004S0.5", 0.5),
            // The drifted MCP form, still readable.
            ("ELEC_03S", 2.0),
            ("ELEC_01", 3.0),
        ] {
            assert!(
                (placeholder_credits(name) - want).abs() < f32::EPSILON,
                "{name}: {}",
                placeholder_credits(name)
            );
        }
    }

    #[test]
    fn a_catalog_course_is_not_filler_whatever_its_subject() {
        let catalog = |key: &str| key == "ELEC2200";
        assert!(!is_elective_filler("ELEC2200", catalog));
        assert!(is_elective_filler("ELEC001", catalog));
        assert!(!is_elective_filler("FE01", catalog));
    }

    #[test]
    fn a_name_is_judged_with_its_credits() {
        for name in [
            "FE01",
            "WRTC07S",
            "FE05S1",
            "FE01S100",
            "FE02S0.5",
            "ELEC001S12",
        ] {
            assert!(is_placeholder_course(name), "{name}");
        }
        for name in ["CS101", "MATH1.5", "F1", "FE01SX", "FE.5", "FES", "CS100S1"] {
            assert!(!is_placeholder_course(name), "{name}");
        }
    }

    fn total(names: &[String]) -> f32 {
        names.iter().map(|name| placeholder_credits(name)).sum()
    }

    #[test]
    fn a_resized_block_keeps_its_place_in_the_numbering() {
        let size = PlaceholderSize::default();
        assert_eq!(
            size.resized(&["FE04", "FE05", "FE06S"], 4.0),
            ["FE04", "FE05S1"]
        );
        assert_eq!(size.resized(&["ELEC001"], 6.0), ["ELEC001", "ELEC002"]);
        assert_eq!(
            PlaceholderSize::for_usual(100.0).resized(&["FE04S100"], 250.0),
            ["FE04S100", "FE05S100", "FE06S50"]
        );
        crate::test_util::assert_empty(&size.resized(&["FE04"], 0.0));
        crate::test_util::assert_empty(&size.resized(&[], 3.0));
    }

    #[test]
    fn the_last_one_takes_what_is_left() {
        let names = |credits| PlaceholderSize::default().names("FE", 1, credits, 2);
        // Stored runs carry the names of whole threes and of a remainder of 2.
        assert_eq!(names(8.0), ["FE01", "FE02", "FE03S"]);
        assert_eq!(names(9.0), ["FE01", "FE02", "FE03"]);
        // 10 used to become 3+3+3+2.
        assert_eq!(names(10.0), ["FE01", "FE02", "FE03", "FE04S1"]);
        assert_eq!(names(7.5), ["FE01", "FE02", "FE03S1.5"]);
    }

    #[test]
    fn a_placeholder_is_about_the_size_of_the_schools_courses() {
        for usual in [2.0, 3.0, 3.5, 4.0, 5.0] {
            assert_eq!(
                PlaceholderSize::for_usual(usual),
                PlaceholderSize::default(),
                "{usual}"
            );
        }
        let names = |usual, credits| PlaceholderSize::for_usual(usual).names("FE", 1, credits, 2);
        assert_eq!(names(100.0, 250.0), ["FE01S100", "FE02S100", "FE03S50"]);
        assert_eq!(names(12.0, 27.0), ["FE01S12", "FE02S12", "FE03"]);
        assert_eq!(names(1.0, 2.5), ["FE01S1", "FE02S1", "FE03S0.5"]);
    }

    #[test]
    fn the_usual_course_is_the_median_of_those_with_credits() {
        let courses = |credits: &[f32]| -> HashMap<String, Course> {
            let course = |(i, &credits): (usize, &f32)| {
                let number = i.to_string();
                let course = Course::new(String::new(), "CS".to_string(), number.clone(), credits);
                (number, course)
            };
            credits.iter().enumerate().map(course).collect()
        };
        assert_eq!(
            usual_credits(&courses(&[100.0, 0.0, 100.0, 50.0])),
            Some(100.0)
        );
        assert_eq!(usual_credits(&courses(&[0.0])), None);
        assert_eq!(
            PlaceholderSize::of(&courses(&[])),
            PlaceholderSize::default()
        );
    }

    #[test]
    fn every_amount_round_trips_exactly_for_every_prefix_shape() {
        // Prefix shapes the requirement resolver and the `ELEC` filler produce — including
        // the ones ending in S that a last-S parser misread — plus a bare `S` as an edge
        // case. A single `FE` here is what let that bug through.
        for prefix in ["FE", "NS", "PSS", "GES", "HSSI", "S", "SS", ELECTIVE_PREFIX] {
            for usual in [1.0, 3.0, 9.0, 12.0, 100.0] {
                for quarters in 0..=240_u16 {
                    let credits = f32::from(quarters) / 4.0;
                    let names = PlaceholderSize::for_usual(usual).names(prefix, 1, credits, 2);
                    let covered = total(&names);
                    assert!(
                        (covered - credits).abs() < 1e-3,
                        "{prefix} {credits}: {covered}"
                    );
                }
            }
        }
    }

    #[test]
    fn filler_reaches_a_need_and_never_goes_past_it() {
        let electives = |credits| PlaceholderSize::default().electives(credits);
        crate::test_util::assert_empty(&electives(0.0));
        crate::test_util::assert_empty(&electives(-3.0));
        crate::test_util::assert_empty(&electives(0.0005));
        assert_eq!(electives(0.5), ["ELEC001S0.5"]);
        assert_eq!(electives(4.0), ["ELEC001", "ELEC002S1"]);
        // 0.1 + 0.2 and the like.
        assert_eq!(electives(120.3 - 118.0), ["ELEC001S2.3"]);
    }
}
