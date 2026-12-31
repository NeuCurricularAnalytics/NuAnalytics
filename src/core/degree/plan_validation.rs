//! A check of a finished plan: what should be in it and is not.

use std::collections::{BTreeMap, HashSet};

use super::placeholder::is_placeholder_course;
use super::plan_dag::equivalent_in_plan;
use super::plan_variant::PlanVariant;
use crate::core::models::course_graph::CourseNode;
use crate::core::models::{CourseGraph, DegreeProgram};
use crate::core::report::inputs::Equivalences;

/// How far a plan's credits may be under the degree's, and twice that over: a course that does not
/// fit exactly is no mistake.
const CREDIT_TOLERANCE: f32 = 3.0;

/// What a plan holds, and what is wrong with it.
#[derive(Debug, Clone, Default)]
pub struct PlanCheck {
    /// Courses in the plan, placeholders included.
    pub courses: usize,
    /// The credits they carry.
    pub credits: f32,
    /// Placeholders among the courses.
    pub placeholders: usize,
    /// Each problem as a sentence. None for a sound plan.
    pub problems: Vec<String>,
}

/// Check that a plan of `program` has only courses the document defines, what each of them needs,
/// and about the credits the degree asks for.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Credits are small integers
pub fn check_plan(
    plan: &PlanVariant,
    program: &DegreeProgram,
    graph: &CourseGraph,
    equivalences: &Equivalences,
) -> PlanCheck {
    let in_plan: HashSet<&str> = plan.courses.iter().map(String::as_str).collect();
    let mut check = PlanCheck {
        courses: plan.courses.len(),
        credits: plan.total_credits,
        ..PlanCheck::default()
    };
    for course in &plan.courses {
        if !program.courses.contains_key(course) {
            if is_placeholder_course(course) {
                check.placeholders += 1;
            } else {
                let problem = format!("{course} is not defined under courses");
                check.problems.push(problem);
            }
        }
        let has = |needed: &str| {
            in_plan.contains(needed)
                || equivalent_in_plan(needed, course, equivalences, &in_plan).is_some()
        };
        let lacks = graph.get(course).map_or_default(|node| lacking(node, &has));
        check
            .problems
            .extend(lacks.iter().map(|need| format!("{course} needs {need}")));
    }
    if let Some(stated) = program.degree.total_credits.map(|credits| credits as f32) {
        let over = plan.total_credits - stated;
        if over < -CREDIT_TOLERANCE || over > 2.0 * CREDIT_TOLERANCE {
            let problem = format!(
                "{} credits where the degree asks for {stated}",
                plan.total_credits
            );
            check.problems.push(problem);
        }
    }
    check
}

/// The prerequisites of a course that a plan does not meet: each one it requires, and each choice
/// of which the plan `has` no whole alternative.
fn lacking(node: &CourseNode, has: &impl Fn(&str) -> bool) -> Vec<String> {
    let required = node.required_prerequisites().into_iter();
    let mut lacks: Vec<String> = required.filter(|c| !has(c)).map(str::to_string).collect();

    let mut choices: BTreeMap<usize, Vec<Vec<&str>>> = BTreeMap::new();
    for edge in &node.prerequisites {
        if let Some(group) = edge.or_group {
            let alternatives = choices.entry(group).or_default();
            alternatives.push(vec![edge.prerequisite.as_str()]);
        }
    }
    for (group, branches) in &node.or_branches {
        let branches = branches
            .iter()
            .map(|b| b.iter().map(String::as_str).collect());
        choices.insert(*group, branches.collect());
    }
    for alternatives in choices.values() {
        if !alternatives
            .iter()
            .any(|courses| courses.iter().all(|c| has(c)))
        {
            let named: Vec<String> = alternatives.iter().map(|c| c.join(" & ")).collect();
            lacks.push(format!("one of {}", named.join(", ")));
        }
    }
    lacks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::report::inputs::build_equivalence_map;
    use std::collections::HashMap;

    /// The problems of a plan with `courses`, in a degree of 12 credits.
    fn problems(courses: &[&str]) -> (PlanCheck, Vec<String>) {
        let yaml = r#"
degree: {id: t, institution: T, program: T, total_credits: 12, gpa_minimum: 2.0}
requirements:
  core: {name: Core, type: all, category: major, courses: [CS200, "{MATH1, MATH2}"]}
courses:
  CS100: {title: A, prefix: CS, number: "100", credits: 3}
  CS200: {title: B, prefix: CS, number: "200", credits: 3, prerequisites_raw: "CS100 & MATH1"}
  CS300: {title: C, prefix: CS, number: "300", credits: 3, prerequisites_raw: "(CS100 & CS200) | STAT1"}
  MATH1: {title: D, prefix: MATH, number: "1", credits: 3}
  MATH2: {title: E, prefix: MATH, number: "2", credits: 3}
  STAT1: {title: F, prefix: STAT, number: "1", credits: 3}
"#;
        let (program, _) = crate::core::degree::parse_degree_auto(yaml).expect("parses");
        let graph = CourseGraph::from_degree_program(&program).graph;
        let equivalences = build_equivalence_map(&program.requirements);
        let choices = courses.iter().map(|course| (*course).to_string()).collect();
        let credits = program.courses.iter();
        let credits = credits.map(|(key, course)| (key.clone(), course.credit_hours));
        let plan = PlanVariant::new(
            HashMap::from([("all".to_string(), choices)]),
            &credits.collect(),
        );
        let check = check_plan(&plan, &program, &graph, &equivalences);
        let problems = check.problems.clone();
        (check, problems)
    }

    #[test]
    fn a_sound_plan_has_no_problems() {
        let (check, found) = problems(&["CS100", "CS200", "MATH1", "FE01"]);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!((check.courses, check.placeholders), (4, 1));
        assert!((check.credits - 12.0).abs() < f32::EPSILON);

        let (_, found) = problems(&["CS100", "CS200", "MATH2", "FE01"]);
        assert!(found.is_empty(), "MATH2 stands in for MATH1: {found:?}");
    }

    #[test]
    fn what_a_course_needs_is_named() {
        for (courses, expected) in [
            (["CS200", "MATH1", "FE01", "FE02"], "CS200 needs CS100"),
            (
                ["CS300", "CS100", "FE01", "FE02"],
                "CS300 needs one of CS100 & CS200, STAT1",
            ),
            (
                ["CS100", "BIO500", "FE01", "FE02"],
                "BIO500 is not defined under courses",
            ),
        ] {
            assert_eq!(problems(&courses).1, [expected]);
        }
        let (_, found) = problems(&["CS100"]);
        assert_eq!(found, ["3 credits where the degree asks for 12"]);
    }
}
