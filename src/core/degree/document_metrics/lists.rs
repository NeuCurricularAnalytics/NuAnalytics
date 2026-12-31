//! The lists and pools of a degree, each read once.

use std::collections::{HashMap, HashSet};

use super::credits::Part;
use super::pool::{is_open, Groups, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

/// The most options all the lists of a degree may have together, which bounds the memory. Real
/// degrees have up to a few thousand.
const MOST_OPTIONS: usize = 200_000;

/// An `all` or a `select`.
pub(super) struct List {
    /// The entries of an `all`, or the options of a pool.
    pub options: Vec<CourseReference>,
    /// How many of a pool's options are taken.
    pub picks: usize,
    /// The groups of a pool that has some.
    pub groups: Option<Groups>,
}

impl List {
    fn read(reader: &PoolReader<'_>, req: &Requirement, limit: f64) -> Self {
        if req.req_type == RequirementType::Select {
            let pool = reader.pool(req, limit);
            let groups = reader.groups(req, &pool);
            return Self {
                options: pool.options,
                picks: pool.picks,
                groups,
            };
        }
        // An entry written twice is one.
        let mut seen = HashSet::new();
        let entries = req.courses.iter().flatten();
        let entries = entries.filter_map(|entry| CourseReference::parse(entry).ok());
        Self {
            options: entries.filter(|entry| seen.insert(entry.clone())).collect(),
            picks: 0,
            groups: None,
        }
    }

    /// Whether a student takes all the options of this pool, because there are no more than are
    /// asked for or because its groups cannot be filled.
    fn takes_all(&self) -> bool {
        let Some(groups) = &self.groups else {
            return self.options.len() <= self.picks;
        };
        let grouped: usize = groups.options.iter().map(Vec::len).sum();
        !groups.can_be_filled(self.picks) || grouped + groups.others.len() <= self.picks
    }
}

/// The lists and pools of a degree, by the requirement they are in.
pub(super) struct Lists(HashMap<*const Requirement, List>);

impl Lists {
    /// `None` when they have too many options to keep.
    pub(super) fn read(reader: &PoolReader<'_>, parts: &[&Part<'_>]) -> Option<Self> {
        let mut lists = HashMap::new();
        let mut left = MOST_OPTIONS;
        for part in parts {
            for req in lists_of(part.req) {
                let is_whole = std::ptr::eq(req, part.req);
                let limit = if is_whole { part.limit } else { f64::INFINITY };
                let list = List::read(reader, req, limit);
                left = left.checked_sub(list.options.len())?;
                lists.insert(std::ptr::from_ref(req), list);
            }
        }
        Some(Self(lists))
    }

    /// One of [`lists_of`] a requirement of the degree.
    pub(super) fn get(&self, req: &Requirement) -> &List {
        &self.0[&std::ptr::from_ref(req)]
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&*const Requirement, &List)> {
        self.0.iter()
    }

    /// Add the courses that every student takes for `req` to `taken`: what a list names, a pool
    /// without a choice, and both in a `one_of` with a single path.
    pub(super) fn add_always_taken(&self, req: &Requirement, taken: &mut HashSet<String>) {
        if is_open(req) {
            return;
        }
        if req.req_type == RequirementType::OneOf {
            if let Some([only]) = req.options.as_deref() {
                for nested in &only.requirements {
                    self.add_always_taken(nested, taken);
                }
            }
            return;
        }
        let list = self.get(req);
        if req.req_type == RequirementType::All || list.takes_all() {
            let options = list.options.iter().filter(|o| !o.is_equivalent());
            let courses = options.flat_map(CourseReference::courses);
            taken.extend(courses.map(str::to_string));
        }
    }
}

/// The lists and pools in `req`: itself, or those in the options of a `one_of`. An open slot
/// has none.
pub(super) fn lists_of(req: &Requirement) -> Vec<&Requirement> {
    if req.req_type != RequirementType::OneOf {
        return if is_open(req) { Vec::new() } else { vec![req] };
    }
    let options = req.options.iter().flatten();
    options
        .flat_map(|option| option.requirements.iter().flat_map(lists_of))
        .collect()
}

/// The courses of an entry, each once, in name order.
pub(super) fn distinct(entry: &CourseReference) -> Vec<&str> {
    let mut courses = entry.courses();
    courses.sort_unstable();
    courses.dedup();
    courses
}
