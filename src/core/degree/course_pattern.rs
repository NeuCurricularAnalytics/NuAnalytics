//! Course patterns in a `select` pool: `CS:300+`, `MATH:100-299`, `CS:*`, `*:100+`.
//!
//! The resolver, validation and `degree trim` each read patterns, and must agree on which
//! courses one matches: when they each had a matcher of their own, a pool of `*:300+`
//! analyzed correctly, failed validation, and lost all its courses to a trim.

use crate::core::models::course::Course;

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

/// A pattern read once, to compare with many courses.
#[derive(Debug, Clone)]
pub struct StatedPattern<'a> {
    /// `None` for `*`.
    subject: Option<String>,
    level: &'a str,
    exact: ExactNumber,
}

impl<'a> StatedPattern<'a> {
    /// `None` for a text that is no pattern, a course key among them.
    pub fn new(pattern: &'a str, exact: ExactNumber) -> Option<Self> {
        let (subject, level) = pattern.split_once(':')?;
        Some(Self {
            subject: (subject != "*").then(|| plain_subject(subject)),
            level,
            exact,
        })
    }

    pub fn matches(&self, course: &StatedCourse) -> bool {
        self.subject
            .as_ref()
            .is_none_or(|subject| *subject == course.subject)
            && course
                .number
                .is_some_and(|number| level_matches(self.level, number, self.exact))
    }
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

/// Whether a course `number` is at `level`.
fn level_matches(level: &str, number: u32, exact: ExactNumber) -> bool {
    if level == "*" {
        return true;
    }
    if let Some(min) = level.strip_suffix('+') {
        return min.parse::<u32>().is_ok_and(|min| number >= min);
    }
    if let Some((min, max)) = level.split_once('-') {
        return min.parse::<u32>().is_ok_and(|min| number >= min)
            && max.parse::<u32>().is_ok_and(|max| number <= max);
    }
    level.parse::<u32>().is_ok_and(|n| match exact {
        ExactNumber::Thousand => number / 1000 == n / 1000,
        ExactNumber::Course => number == n,
    })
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
            let found = StatedPattern::new(pattern, ExactNumber::Course)
                .is_some_and(|pattern| pattern.matches(&course));
            assert_eq!(found, expected, "{pattern} on {key}");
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
