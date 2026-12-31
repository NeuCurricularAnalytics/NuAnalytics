//! What to call the requirements of a degree in a chart.

use std::collections::{HashMap, HashSet};

use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

/// The most characters a label made of options has.
const MOST_LETTERS: usize = 48;

/// The most characters any label has.
const MOST_OF_A_NAME: usize = 400;

/// A label for each requirement of a degree: its name, or what it offers where the name does
/// not tell it from others.
#[derive(Debug, Clone, Default)]
pub struct RequirementLabels(HashMap<String, String>);

impl RequirementLabels {
    /// The labels of a degree's `requirements`.
    #[must_use]
    pub fn of<S: std::hash::BuildHasher>(requirements: &HashMap<String, Requirement, S>) -> Self {
        let mut times: HashMap<String, usize> = HashMap::new();
        for name in requirements.values().filter_map(name_of) {
            *times.entry(name.to_lowercase()).or_default() += 1;
        }
        let labels = requirements.iter().map(|(id, req)| {
            let name = name_of(req).filter(|name| times[&name.to_lowercase()] == 1);
            let label = name.map(str::to_string).or_else(|| offered(req));
            (
                id.clone(),
                cut(&label.unwrap_or_else(|| id.replace('_', " "))),
            )
        });
        let mut labels: HashMap<String, String> = labels.collect();
        let mut times: HashMap<String, usize> = HashMap::new();
        for label in labels.values() {
            *times.entry(label.clone()).or_default() += 1;
        }
        // Two with the same options are told apart by their ids.
        for (id, label) in &mut labels {
            if times[label.as_str()] > 1 {
                *label = cut(&format!("{label} ({})", id.replace('_', " ")));
            }
        }
        Self(labels)
    }

    /// What to call the requirement with this `id`.
    #[must_use]
    pub fn label<'a>(&'a self, id: &'a str) -> &'a str {
        self.0.get(id).map_or(id, String::as_str)
    }
}

/// A label as long as any that says something. It is in a page several times.
fn cut(label: &str) -> String {
    let start: String = label.chars().take(MOST_OF_A_NAME).collect();
    if start.len() < label.len() {
        format!("{}…", start.trim_end())
    } else {
        start
    }
}

/// The part of a requirement's name that says what it is for. "Select one course from the
/// following" only points at a list the chart does not show, and so does "Choose two courses".
/// "Laboratory Science (Complete 8 hours of the following)" says it before that, and "Select one
/// group from the following - Technology Focus" after it.
fn name_of(req: &Requirement) -> Option<&str> {
    let name = req.name.as_deref()?.trim().trim_end_matches(':').trim_end();
    if !points(name) {
        return Some(name).filter(|name| !name.is_empty());
    }
    let parts = name.split(" - ").flat_map(|part| part.split('('));
    // "Core: select one of the following" says it before a colon.
    let parts = parts.flat_map(|part| {
        let is_split = points(part);
        part.split(move |letter| is_split && letter == ':')
    });
    // An instruction, as in "(one course must have a laboratory)", starts with a small letter
    // or a number.
    parts
        .map(|part| part.trim().trim_end_matches(')').trim_end())
        .find(|part| !points(part) && part.starts_with(char::is_uppercase))
}

/// Words that only say how many of a list to take.
const INSTRUCTIONS: [&str; 53] = [
    "select", "choose", "complete", "take", "pick", "a", "an", "any", "one", "two", "three",
    "four", "five", "six", "seven", "eight", "nine", "ten", "or", "and", "of", "from", "in", "the",
    "these", "this", "at", "least", "most", "more", "minimum", "maximum", "up", "to", "total",
    "course", "courses", "class", "classes", "credit", "credits", "cr", "hour", "hours", "unit",
    "units", "option", "options", "group", "groups", "list", "lists", "below",
];

/// Whether `part` of a name only points at a list.
fn points(part: &str) -> bool {
    let part = part.to_lowercase();
    let mut words = part
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let is_instruction = |word: &str| {
        INSTRUCTIONS.contains(&word) || word.chars().all(|letter| letter.is_ascii_digit())
    };
    words.clone().any(|word| word == "following")
        || words.clone().next().is_some() && words.all(is_instruction)
}

/// What a requirement offers: `CS250 or CS270`, `CS414 or 17 others`, `2 of CS441 and 10 others`.
/// `None` when it names no courses.
fn offered(req: &Requirement) -> Option<String> {
    let entries: Vec<&String> = match req.req_type {
        RequirementType::All => req.courses.iter().flatten().collect(),
        RequirementType::Select => {
            let from = req.from.as_ref()?;
            let groups = from
                .groups
                .iter()
                .flatten()
                .flat_map(|group| &group.courses);
            from.courses.iter().flatten().chain(groups).collect()
        }
        RequirementType::OneOf => return paths(req),
    };
    let mut names: Vec<String> = entries.into_iter().map(|entry| written(entry)).collect();
    // How many courses a pattern stands for is not said, only that there are more.
    let from = req.from.as_ref();
    let has_pattern = from.is_some_and(|from| {
        from.pattern.is_some() || from.include.iter().flatten().next().is_some()
    });
    if has_pattern && !names.is_empty() {
        names.truncate(1);
        names.push("others".to_string());
    }
    if req.req_type == RequirementType::All {
        return listed(&names, "and");
    }
    let of = match (req.count, req.credits) {
        (None | Some(1), None) | (Some(1), _) => return listed(&names, "or"),
        (Some(count), _) => format!("{count} of"),
        (None, Some(1)) => "1 credit of".to_string(),
        (None, Some(credits)) => format!("{credits} credits of"),
    };
    let is_choice = names.len() > 1 || has_pattern;
    let names = listed(&names, "and")?;
    Some(if is_choice {
        format!("{of} {names}")
    } else {
        names
    })
}

/// The paths of a `one_of`, by their names or by what they start with.
fn paths(req: &Requirement) -> Option<String> {
    let options = req.options.iter().flatten();
    let names = options.map(|option| {
        let named = option.requirements.iter().filter_map(|nested| {
            let listed = nested.courses.iter().flatten();
            let pool = nested
                .from
                .iter()
                .flat_map(|from| from.courses.iter().flatten());
            listed.chain(pool).next().map(|entry| written(entry))
        });
        named
            .into_iter()
            .next()
            .unwrap_or_else(|| option.name.trim().to_string())
    });
    let mut names: Vec<String> = names.collect();
    let mut seen = HashSet::new();
    if !names.iter().all(|name| seen.insert(name.clone())) {
        // Paths that start with the same course go by their own names.
        let options = req.options.iter().flatten();
        names = options
            .map(|option| option.name.trim().to_string())
            .collect();
    }
    listed(&names, "or")
}

/// An entry of a list, as a reader would write it: `[A, B]` is `A + B`, `{A, B}` is `A/B`.
pub(in crate::core::report) fn written(entry: &str) -> String {
    CourseReference::parse(entry).map_or_else(
        |_| entry.trim().to_string(),
        |entry| {
            let between = if entry.is_equivalent() { "/" } else { " + " };
            entry.courses().join(between)
        },
    )
}

/// `A`, `A and B`, `A, B and C`.
pub(in crate::core::report) fn and(names: &[&str]) -> String {
    match names {
        [others @ .., last] if !others.is_empty() => format!("{} and {last}", others.join(", ")),
        names => names.concat(),
    }
}

/// `names` as a list, or the first of them and how many others there are.
fn listed(names: &[String], last: &str) -> Option<String> {
    let all = match names {
        [] => return None,
        [only] => only.clone(),
        [others @ .., end] => format!("{} {last} {end}", others.join(", ")),
    };
    if names.len() <= 3 && all.chars().count() <= MOST_LETTERS || names.len() == 1 {
        return Some(all);
    }
    let others = names.len() - 1;
    let unit = if others == 1 { "other" } else { "others" };
    Some(format!("{} {last} {others} {unit}", names[0]))
}
