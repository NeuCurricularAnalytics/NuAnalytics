//! The lists and pools of a degree, each read once.

use std::collections::{HashMap, HashSet};

use super::credits::Part;
use super::pool::{is_open, Groups, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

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
    pub(super) fn read<'a>(
        reader: &PoolReader<'_>,
        parts: impl IntoIterator<Item = &'a Part<'a>>,
    ) -> Self {
        let mut lists = HashMap::new();
        for part in parts {
            for req in lists_of(part.req) {
                let is_whole = std::ptr::eq(req, part.req);
                let limit = if is_whole { part.limit } else { f64::INFINITY };
                lists.insert(std::ptr::from_ref(req), List::read(reader, req, limit));
            }
        }
        Self(lists)
    }

    /// One of [`lists_of`] a requirement of the degree.
    pub(super) fn get(&self, req: &Requirement) -> &List {
        &self.0[&std::ptr::from_ref(req)]
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&*const Requirement, &List)> {
        self.0.iter()
    }

    /// The courses that every student takes for `req`, where that is a pool without a choice.
    pub(super) fn always_taken(&self, req: &Requirement) -> impl Iterator<Item = &str> {
        let is_pool = req.req_type == RequirementType::Select && !is_open(req);
        let list = is_pool
            .then(|| self.get(req))
            .filter(|list| list.takes_all());
        let options = list.into_iter().flat_map(|list| &list.options);
        options
            .filter(|option| !option.is_equivalent())
            .flat_map(CourseReference::courses)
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
