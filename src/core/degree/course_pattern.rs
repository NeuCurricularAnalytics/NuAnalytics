//! Course patterns in a `select` pool: `CS:300+`, `MATH:100-299`, `CS:*`, `*:100+`.
//!
//! The resolver, validation and `degree trim` each read patterns, and must agree on which
//! courses one matches: when they each had a matcher of their own, a pool of `*:300+`
//! analyzed correctly, failed validation, and lost all its courses to a trim.

use std::collections::HashMap;

use crate::core::models::course::Course;
use crate::core::models::DegreeProgram;

/// What a pattern whose level is one number, such as `CS:3000`, matches. The callers differ
/// on this, and on whether a course is read by its key or by what it states
/// ([`StatedCourse`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactNumber {
    /// The thousand it falls in: `CS:3000` is CS3000 to CS3999.
    Thousand,
    /// The course with exactly that number.
    Course,
}

/// Whether the course `key` matches `pattern`, `SUBJECT:LEVEL`.
///
/// `SUBJECT` is a subject code, compared as written, or `*` for every subject. `LEVEL` is
/// `*`, `N+`, `N-M` or one number, compared with the digits that follow the key's subject;
/// a key with no number matches nothing. Neither does a malformed pattern.
pub fn matches(pattern: &str, key: &str, exact: ExactNumber) -> bool {
    let mut parts = pattern.split(':');
    let (Some(subject), Some(level), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    (subject == "*" || extract_subject(key).as_deref() == Some(subject))
        && extract_number(key).is_some_and(|number| level_matches(level, number, exact))
}

/// A course as it states itself: its subject and number, or its key's where it states none.
///
/// A key can run a school or campus code into the subject: `METCS422` has the prefix `CS`,
/// and `EN601433` the prefix `EN.601` and the number `433`. [`matches`] sees only the key and
/// misses both. The document metrics read courses this way; plan generation, validation and
/// trim still read the key alone, because reading more would change the pools of degrees
/// already analyzed.
#[derive(Debug, Clone)]
pub struct StatedCourse {
    subject: String,
    number: Option<u32>,
}

impl StatedCourse {
    pub fn new(key: &str, course: &Course) -> Self {
        let stated = plain_subject(&course.prefix);
        if stated.is_empty() {
            Self {
                subject: extract_subject(key).unwrap_or_default().to_uppercase(),
                number: extract_number(key),
            }
        } else {
            Self {
                subject: stated,
                number: first_number(&course.number).or_else(|| first_number(key)),
            }
        }
    }
}

impl DegreeProgram {
    /// Whether the course `key` is of the major: one of the degree's `major_subjects` is the
    /// prefix it states, or that of its key. `None` when the degree names no subjects.
    #[must_use]
    pub fn is_of_major(&self, key: &str) -> Option<bool> {
        let subjects = self.degree.major_subjects.as_ref()?;
        let own = extract_subject(key).unwrap_or_default().to_uppercase();
        let stated = self
            .courses
            .get(key)
            .map(|course| plain_subject(&course.prefix));
        let is_own = |subject: String| subject == own || Some(&subject) == stated.as_ref();
        (!subjects.is_empty()).then(|| subjects.iter().any(|s| is_own(plain_subject(s))))
    }
}

/// Several patterns, each read once, to compare with any number of courses.
///
/// Levels are kept as ranges of numbers, sorted and merged for each subject, so the work grows
/// with the patterns plus the courses and not with one times the other: a document can hold
/// tens of thousands of both.
#[derive(Debug, Clone, Default)]
pub struct PatternSet {
    any_subject: Vec<(u32, u32)>,
    by_subject: HashMap<String, Vec<(u32, u32)>>,
}

impl PatternSet {
    /// A text that is no pattern, a course key among them, is left out.
    pub fn new<'a>(patterns: impl IntoIterator<Item = &'a str>, exact: ExactNumber) -> Self {
        let mut set = Self::default();
        for pattern in patterns {
            let Some((subject, level)) = pattern.split_once(':') else {
                continue;
            };
            let Some(range) = level_range(level, exact) else {
                continue;
            };
            let ranges = if subject == "*" {
                &mut set.any_subject
            } else {
                set.by_subject.entry(plain_subject(subject)).or_default()
            };
            ranges.push(range);
        }
        merge(&mut set.any_subject);
        set.by_subject.values_mut().for_each(merge);
        set
    }

    pub fn matches(&self, course: &StatedCourse) -> bool {
        let Some(number) = course.number else {
            return false;
        };
        let own = self.by_subject.get(&course.subject);
        holds(&self.any_subject, number) || own.is_some_and(|ranges| holds(ranges, number))
    }
}

/// Sort ranges and join those that overlap or touch.
fn merge(ranges: &mut Vec<(u32, u32)>) {
    ranges.sort_unstable();
    ranges.dedup_by(|next, kept| {
        let joins = next.0 <= kept.1.saturating_add(1);
        if joins {
            kept.1 = kept.1.max(next.1);
        }
        joins
    });
}

/// Whether one of the merged `ranges` holds `number`.
fn holds(ranges: &[(u32, u32)], number: u32) -> bool {
    let after = ranges.partition_point(|&(first, _)| first <= number);
    after > 0 && ranges[after - 1].1 >= number
}

/// A subject code without the spaces and punctuation catalogs write differently: `EN.601`,
/// `COMP SCI` and `CPT_S` are `EN601`, `COMPSCI` and `CPTS`.
fn plain_subject(subject: &str) -> String {
    let kept = subject.chars().filter(|c| c.is_alphanumeric());
    kept.flat_map(char::to_uppercase).collect()
}

/// The first run of digits in `text`: 3134 of `W3134`.
fn first_number(text: &str) -> Option<u32> {
    let digits = text.chars().skip_while(|c| !c.is_ascii_digit());
    let digits: String = digits.take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Whether `pattern` is `*:*`, any course at all: the pool of a free-elective block.
///
/// It matches the whole catalog, but it is not a statement about any course in it. Asking
/// which courses a degree names, count it as naming none, or one such block makes every
/// course look required.
pub fn is_unrestricted(pattern: &str) -> bool {
    pattern.trim() == "*:*"
}

/// Whether `level` is one that a pattern can have: `300+`, `300-399`, `310` or `*`.
pub fn is_level(level: &str) -> bool {
    level_range(level, ExactNumber::Course).is_some()
}

/// Whether a course `number` is at `level`.
fn level_matches(level: &str, number: u32, exact: ExactNumber) -> bool {
    level_range(level, exact).is_some_and(|(first, last)| (first..=last).contains(&number))
}

/// The first and last number at `level`. `None` when it is no level, or holds no number.
fn level_range(level: &str, exact: ExactNumber) -> Option<(u32, u32)> {
    let (first, last) = if level == "*" {
        (0, u32::MAX)
    } else if let Some(min) = level.strip_suffix('+') {
        (min.parse().ok()?, u32::MAX)
    } else if let Some((min, max)) = level.split_once('-') {
        (min.parse().ok()?, max.parse().ok()?)
    } else {
        let number: u32 = level.parse().ok()?;
        match exact {
            ExactNumber::Thousand => {
                let first = number / 1000 * 1000;
                (first, first.saturating_add(999))
            }
            ExactNumber::Course => (number, number),
        }
    };
    (first <= last).then_some((first, last))
}

/// The subject code of a course key: `CS` of `CS3000`.
pub fn extract_subject(key: &str) -> Option<String> {
    let subject: String = key.chars().take_while(|c| c.is_alphabetic()).collect();
    (!subject.is_empty()).then_some(subject)
}

/// The number of a course key, without what follows it: 3000 of `CS3000`, 310 of `CS310H`.
fn extract_number(key: &str) -> Option<u32> {
    let digits: String = key
        .chars()
        .skip_while(|c| c.is_alphabetic())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYS: [&str; 6] = ["CS101", "CS300", "CS310H", "CS3000", "HIST310", "CSX"];

    fn matched(pattern: &str, exact: ExactNumber) -> Vec<&'static str> {
        KEYS.into_iter()
            .filter(|key| matches(pattern, key, exact))
            .collect()
    }

    /// The forms every caller reads the same way.
    #[test]
    fn test_wildcards_floors_and_ranges() {
        for exact in [ExactNumber::Thousand, ExactNumber::Course] {
            for (pattern, expected) in [
                ("CS:*", &["CS101", "CS300", "CS310H", "CS3000"][..]),
                ("CS:300+", &["CS300", "CS310H", "CS3000"]),
                ("*:300+", &["CS300", "CS310H", "CS3000", "HIST310"]),
                ("*:300-399", &["CS300", "CS310H", "HIST310"]),
                ("*:*", &["CS101", "CS300", "CS310H", "CS3000", "HIST310"]),
            ] {
                assert_eq!(matched(pattern, exact), expected, "{pattern}");
            }
        }
    }

    /// Keys, prefixes and numbers as real documents write them.
    #[test]
    fn test_a_course_matches_by_the_subject_and_number_it_states() {
        let course = |prefix: &str, number: &str| {
            Course::new(String::new(), prefix.into(), number.into(), 3.0)
        };
        for (pattern, key, prefix, number, expected) in [
            ("CS:301-599", "METCS422", "CS", "422", true),
            ("CS:301-599", "METCS201", "CS", "201", false),
            ("COMS:3000+", "COMSW3134", "COMS", "W3134", true),
            ("EN601:300-799", "EN601433", "EN.601", "433", true),
            ("COMP SCI:400+", "COMPSCI407", "COMP SCI", "407", true),
            ("CS:300+", "CS310", "CS", "310", true),
            ("CS:300+", "MATH310", "MATH", "310", false),
            ("CS", "CS310", "CS", "310", false),
            ("*:300-799", "EN601433", "EN.601", "433", true),
            // By its key this is number 601; it states 433.
            ("*:600+", "EN601433", "EN.601", "433", false),
            ("CS:300+", "CS310", "", "", true),
        ] {
            let course = StatedCourse::new(key, &course(prefix, number));
            let found = PatternSet::new([pattern], ExactNumber::Course).matches(&course);
            assert_eq!(found, expected, "{pattern} on {key}");
        }
    }

    /// A set answers as its patterns do one at a time, however they overlap.
    #[test]
    fn test_a_set_matches_what_any_of_its_patterns_matches() {
        let patterns = [
            "CS:100-199",
            "CS:150-250",
            "CS:251",
            "CS:400+",
            "CS:300-200",
            "CS:255-260",
            "MATH:*",
            "*:900-950",
            "*:20-30",
            "CS:abc",
            "CS101",
            "BIO:7",
        ];
        for exact in [ExactNumber::Thousand, ExactNumber::Course] {
            let set = PatternSet::new(patterns, exact);
            for subject in ["CS", "MATH", "BIO", "ART"] {
                for number in 0..1200 {
                    let key = format!("{subject}{number}");
                    let course =
                        Course::new(String::new(), subject.into(), number.to_string(), 3.0);
                    let one_by_one = patterns.iter().any(|p| matches(p, &key, exact));
                    let together = set.matches(&StatedCourse::new(&key, &course));
                    assert_eq!(together, one_by_one, "{key} {exact:?}");
                }
            }
        }
    }

    /// One number means a different thing to analysis than to validation and trimming.
    #[test]
    fn test_one_number_is_read_as_the_caller_asks() {
        assert_eq!(matched("CS:3000", ExactNumber::Thousand), ["CS3000"]);
        assert_eq!(
            matched("CS:300", ExactNumber::Thousand),
            ["CS101", "CS300", "CS310H"]
        );
        assert_eq!(matched("CS:300", ExactNumber::Course), ["CS300"]);
        // The thousand of the largest number there is has no end to compare with.
        assert!(!matches("CS:4294967295", "CS101", ExactNumber::Thousand));
    }

    #[test]
    fn test_a_malformed_pattern_matches_nothing() {
        for pattern in [
            "CS",
            "CS:",
            ":300+",
            "CS:abc",
            "CS:1-2-3",
            "CS:300:400",
            "cs:*",
        ] {
            crate::test_util::assert_empty(&matched(pattern, ExactNumber::Thousand));
        }
    }
}
