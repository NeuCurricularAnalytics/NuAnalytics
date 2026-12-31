//! How many courses in a row a degree's prerequisites can ask for.
//!
//! Everything that follows prerequisites does so one call inside another, so a chain of some
//! thousand courses ends the whole process, an MCP server with it. The search here does not,
//! and a degree is refused by it before anything else follows them.

use std::collections::HashMap;

use crate::core::models::{Course, DegreeProgram};
use crate::core::prerequisite_parser::parse_prerequisites;
use crate::core::report::inputs::equivalence_groups;

/// The most courses in a row that can be read. Real degrees have 13 at most.
const MAX_COURSES_IN_A_ROW: usize = 500;

/// # Errors
/// The prerequisites can ask for more than [`MAX_COURSES_IN_A_ROW`].
pub(super) fn check_prerequisite_depth(program: &DegreeProgram) -> Result<(), String> {
    let depth = courses_in_a_row(program);
    if depth > MAX_COURSES_IN_A_ROW {
        return Err(format!(
            "the prerequisites ask for up to {depth} courses in a row, and \
             {MAX_COURSES_IN_A_ROW} is the most that can be read. Check the `prerequisites` of \
             the courses"
        ));
    }
    Ok(())
}

/// Every course that `course` names as one to take before it or with it. A prerequisite is read
/// as for the graph, which takes `[C]CS 4` for the course `CS 4`: read in another way, a chain of
/// such names would pass.
fn needs(course: &Course) -> impl Iterator<Item = String> + '_ {
    let raw = course.prerequisites_raw.as_deref();
    let edges = raw.map(|raw| parse_prerequisites(raw).edges);
    let read = edges.into_iter().flatten().map(|(name, ..)| name);
    let lists = [
        &course.prerequisites,
        &course.corequisites,
        &course.strict_corequisites,
    ];
    read.chain(lists.into_iter().flatten().cloned())
}

/// The most courses on any way through the prerequisites, or somewhat more: of a circle all its
/// courses count, as a way through it can be any of them.
fn courses_in_a_row(program: &DegreeProgram) -> usize {
    let ids = program.courses.keys().map(String::as_str);
    let ids: HashMap<&str, usize> = ids.zip(0..).collect();
    // After the courses, a node for each group of interchangeable ones, and one for each name in
    // a group: a course that needs that name can have any of them. So a group is written once for
    // each of its names, and not for each course that needs one.
    let mut follow: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    let mut named: HashMap<String, usize> = HashMap::new();
    for group in equivalence_groups(&program.requirements) {
        let members = group.iter().filter_map(|course| ids.get(course.as_str()));
        let node = follow.len();
        follow.push(members.copied().collect());
        for course in group {
            let own = ids.get(course.as_str()).copied();
            let name = *named.entry(course).or_insert_with(|| {
                follow.push(own.into_iter().collect());
                follow.len() - 1
            });
            follow[name].push(node);
        }
    }
    for (key, course) in &program.courses {
        for need in needs(course) {
            let need = named.get(&need).or_else(|| ids.get(need.as_str()));
            follow[ids[key.as_str()]].extend(need);
        }
    }
    let circles = circles(&follow);

    let mut circle_of = vec![0; follow.len()];
    for (index, circle) in circles.iter().enumerate() {
        for &node in circle {
            circle_of[node] = index;
        }
    }
    let mut before = vec![0; circles.len()];
    let mut most = 0;
    for (index, circle) in circles.iter().enumerate() {
        let here = before[index] + circle.iter().filter(|&&node| node < ids.len()).count();
        most = most.max(here);
        for &next in circle.iter().flat_map(|&node| &follow[node]) {
            if circle_of[next] != index {
                before[circle_of[next]] = before[circle_of[next]].max(here);
            }
        }
    }
    most
}

/// The nodes by circle, those that every way back leads to together, each circle before the ones
/// it leads to (Kosaraju's algorithm).
fn circles(follow: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut back: Vec<Vec<usize>> = vec![Vec::new(); follow.len()];
    for (from, next) in follow.iter().enumerate() {
        for &to in next {
            back[to].push(from);
        }
    }
    let mut seen = vec![false; follow.len()];
    let mut left_last_first = Vec::new();
    for start in 0..follow.len() {
        left_last_first.extend(left_in_order(start, follow, &mut seen));
    }
    left_last_first.reverse();
    let mut seen = vec![false; follow.len()];
    let circles = left_last_first.into_iter();
    let circles = circles.map(|start| left_in_order(start, &back, &mut seen));
    circles.filter(|circle| !circle.is_empty()).collect()
}

/// The nodes not seen yet that `start` leads to, in the order in which a search leaves them.
fn left_in_order(start: usize, follow: &[Vec<usize>], seen: &mut [bool]) -> Vec<usize> {
    let mut left = Vec::new();
    if std::mem::replace(&mut seen[start], true) {
        return left;
    }
    let mut way = vec![(start, 0)];
    while let Some((node, looked_at)) = way.last_mut() {
        if let Some(&next) = follow[*node].get(*looked_at) {
            *looked_at += 1;
            if !std::mem::replace(&mut seen[next], true) {
                way.push((next, 0));
            }
        } else {
            left.push(*node);
            way.pop();
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::parse_degree_auto;
    use std::fmt::Write;

    /// A degree of these courses, each with what it needs, and these entries in its one list.
    fn degree(entries: &str, courses: &[(String, String)]) -> String {
        let mut yaml = format!(
            "degree: {{id: t, name: T, degree_type: BS, system_type: semester}}\n\
             requirements:\n  core: {{type: all, courses: [{entries}]}}\ncourses:\n"
        );
        for (key, needs) in courses {
            writeln!(
                yaml,
                "  {key}: {{title: C, prefix: C, number: \"1\", credits: 3, {needs}}}"
            )
            .expect("a string takes it");
        }
        yaml
    }

    fn depth(entries: &str, courses: &[(&str, &str)]) -> usize {
        let owned = |(key, needs): &(&str, &str)| ((*key).to_string(), (*needs).to_string());
        let courses: Vec<_> = courses.iter().map(owned).collect();
        let (program, _) = parse_degree_auto(&degree(entries, &courses)).expect("a degree");
        courses_in_a_row(&program)
    }

    #[test]
    fn the_longest_way_is_counted_whatever_joins_it() {
        let after = |needs: &str| {
            let last = format!("prerequisites: \"{needs}\"");
            let courses = [
                ("A1", ""),
                ("A2", "prerequisites: A1"),
                ("A3", "prerequisites: \"A2[C]\""),
                ("B1", "corequisites: [A3]"),
                ("S1", "strict_corequisites: [A3]"),
                ("Z1", last.as_str()),
            ];
            depth("Z1", &courses)
        };
        for (needs, want) in [
            ("GONE", 4),
            ("A3", 4),
            ("B1", 5),
            ("S1", 5),
            ("A1 | B1", 5),
            ("A1 & (A2 | B1[C])", 5),
        ] {
            assert_eq!(after(needs), want, "{needs}");
        }
    }

    /// A program that was not read from a document can have its prerequisites as a list only.
    #[test]
    fn prerequisites_that_are_a_list_count() {
        let courses = [("A1", String::new()), ("A2", String::new())];
        let courses = courses.map(|(key, needs)| (key.to_string(), needs));
        let (mut program, _) = parse_degree_auto(&degree("A2", &courses)).expect("a degree");
        assert_eq!(courses_in_a_row(&program), 1);
        let last = program.courses.get_mut("A2").expect("is there");
        last.prerequisites = vec!["A1".to_string()];
        assert_eq!(courses_in_a_row(&program), 2);
    }

    #[test]
    fn a_circle_counts_with_all_its_courses_once() {
        let courses = [
            ("A1", "prerequisites: A3"),
            ("A2", "prerequisites: A1"),
            ("A3", "prerequisites: \"A2 | B1\""),
            ("B1", ""),
            ("Z1", "prerequisites: A2"),
            ("Z2", "prerequisites: Z2"),
        ];
        assert_eq!(depth("Z1", &courses), 5);
        assert_eq!(depth("Z2", &courses[5..]), 1);
    }

    /// `X1` can stand in for `A1`, so what needs `A1` can need what `X1` needs.
    #[test]
    fn interchangeable_courses_join_two_ways() {
        let courses = [
            ("A1", ""),
            ("A2", "prerequisites: A1"),
            ("X0", ""),
            ("X1", "prerequisites: X0"),
        ];
        assert_eq!(depth("A2, X1", &courses), 2);
        assert_eq!(depth("A2, \"{A1, X1}\"", &courses), 3);
        // Also where the one that is needed is not defined itself.
        assert_eq!(depth("A2, \"{A1, X1}\"", &courses[1..]), 3);
    }

    /// 3,000 courses that each need A1, which is in 3,000 groups: 200 KB. With the groups written
    /// out for every course these are nine million links, twice.
    #[test]
    fn many_groups_and_many_needs_of_one_course_are_not_multiplied() {
        let entries: Vec<String> = (0..3_000).map(|n| format!("\"{{A1, B{n}}}\"")).collect();
        let courses = (0..3_000).map(|n| (format!("C{n}"), "prerequisites: A1".to_string()));
        let courses: Vec<_> = courses.collect();
        let started = std::time::Instant::now();
        let (program, _) =
            parse_degree_auto(&degree(&entries.join(", "), &courses)).expect("reads");
        assert_eq!(courses_in_a_row(&program), 1);
        let took = started.elapsed();
        assert!(took.as_secs() < 5, "{took:?}");
    }

    #[test]
    fn a_chain_longer_than_any_degree_has_is_refused() {
        let chain = |count: usize, step: usize| {
            let needs = |course: usize| {
                let before = course.checked_sub(step);
                before.map_or_else(String::new, |c| format!("prerequisites: C{c}"))
            };
            let courses: Vec<_> = (0..count).map(|c| (format!("C{c}"), needs(c))).collect();
            parse_degree_auto(&degree("C1", &courses)).map(|_| ())
        };
        assert!(chain(MAX_COURSES_IN_A_ROW, 1).is_ok());
        // However the names are written.
        for (key, named) in [
            ("C #", "C #"),
            ("C#", "[C]C#"),
            ("C#", "C[C]#"),
            ("C#", "(C#)"),
        ] {
            let name = |form: &str, course: usize| form.replace('#', &course.to_string());
            let courses = (0..=MAX_COURSES_IN_A_ROW).map(|course| {
                let before = course.checked_sub(1).map(|before| name(named, before));
                let needs = before.map(|before| format!("prerequisites: \"{before}\""));
                (name(key, course), needs.unwrap_or_default())
            });
            let courses: Vec<_> = courses.collect();
            let read = parse_degree_auto(&degree("C1", &courses));
            let error = read.map(|_| ()).expect_err(named).to_string();
            assert!(error.contains("up to 501 courses"), "{named}: {error}");
        }
        assert!(chain(3_000, 10).is_ok(), "ten ways of 300 each");
        let error = chain(20_000, 1).expect_err("too long").to_string();
        assert!(error.contains("up to 20000 courses in a row"), "{error}");
    }
}
