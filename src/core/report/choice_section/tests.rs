//! The charts on degrees small enough to work out by hand, read back from the page.

use super::charts_of;
use crate::core::degree::document_metrics::{
    ChoiceMethod, DocumentMetrics, DEFAULT_ELECTIVE_MIN_OPTIONS,
};
use crate::core::degree::parse_degree_auto;
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{Body, Chart};
use crate::test_util::assert_empty;

/// Forty 3-credit courses `X1` to `X40`.
fn courses() -> String {
    let course = |n| format!("  X{n}: {{ name: C, prefix: X, number: '{n}', credit_hours: 3 }}\n");
    (1..=40).map(course).collect()
}

/// `X{from}` to `X{to}`, as a YAML list.
fn list(from: usize, to: usize) -> String {
    let names: Vec<_> = (from..=to).map(|n| format!("X{n}")).collect();
    format!("[{}]", names.join(", "))
}

/// A degree with this `total_credits` line and these requirements, and its metrics.
fn degree(total: &str, requirements: &str) -> (DegreeProgram, DocumentMetrics) {
    let text = format!(
        "degree:\n  name: Test\n  degree_type: BS\n  system_type: semester\n{total}requirements:\n{requirements}courses:\n{}",
        courses()
    );
    let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let metrics = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    (program, metrics)
}

/// The cards of that degree.
fn cards(total: &str, requirements: &str) -> String {
    super::cards(&degree(total, requirements).1)
}

/// The charts of that degree.
fn charts(total: &str, requirements: &str) -> Vec<Chart> {
    let (program, metrics) = degree(total, requirements);
    charts_of(&program, &metrics)
}

/// 60 credits required in the major, 1 of 3 courses, 3 of 20, 18 open credits of general
/// education, and free electives stated at 40 credits, of which 30 are needed to reach 120.
fn worked_example() -> String {
    format!(
        "  core: {{ type: all, category: major, courses: {} }}
  small: {{ type: select, category: major, count: 1, from: {{ courses: {} }} }}
  large: {{ type: select, category: major, count: 3, from: {{ courses: {} }} }}
  gen_ed: {{ type: select, category: gen_ed, credits: 18, from: {{ include: ['*:*'] }} }}
  free: {{ type: select, category: elective, credits: 40, from: {{ include: ['*:*'] }}, fills_to_total: true }}
",
        list(1, 20),
        list(21, 23),
        list(21, 40),
    )
}

/// The title and the width of every bar in the page, in order.
fn bars(page: &str) -> Vec<(String, f64)> {
    let marks = page.split("<g><title>").skip(1);
    marks
        .filter_map(|mark| {
            let (title, rest) = mark.split_once("</title><rect ")?;
            let width = rest.split_once(" width=\"")?.1.split_once('"')?.0;
            Some((title.to_string(), width.parse().expect("a number")))
        })
        .collect()
}

/// The rows of a chart's table, their cells joined.
fn rows(chart: &Chart) -> Vec<String> {
    let rows = chart.numbers.rows.iter();
    rows.map(|row| row.join(" | ")).collect()
}

mod composition {
    use super::*;

    #[test]
    fn the_parts_of_the_degree_are_drawn_in_a_fixed_order() {
        let chart = &charts("  total_credits: 120\n", &worked_example())[0];
        assert_eq!(
            chart.title,
            "The major takes 52.5% of the degree for required courses and 7.5% for electives"
        );
        // 60 and 3, then 9, then 18 and 30 credits.
        assert_eq!(
            rows(chart),
            [
                "Major required | 63 | 52.5%",
                "Major elective | 9 | 7.5%",
                "Other elective | 48 | 40.0%",
                "Other required | 0 | 0.0%"
            ]
        );
        let page = chart.render();
        let drawn = bars(&page);
        let says: Vec<&str> = drawn.iter().map(|(says, _)| says.as_str()).collect();
        assert_eq!(
            says,
            [
                "Major required: 63 credits, 52.5%",
                "Major elective: 9 credits, 7.5%",
                "Other elective: 48 credits, 40.0%"
            ]
        );
        // The bar is 860 wide, and 2 of each part is the space after it.
        for ((_, width), all) in drawn.iter().zip([451.5, 64.5, 344.0]) {
            assert!((width - (all - 2.0)).abs() < 0.06, "{drawn:?}");
        }
        assert!(page.contains("Other required: 0.0%"), "the legend has it");
        assert!(!page.contains("Not modeled"));
        assert!(page.contains("Shares are of the 120 credits the degree states."));
        assert!(page.contains("a pool of 5 or more options"));
    }

    #[test]
    fn what_the_document_leaves_out_is_an_empty_part() {
        let core = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            list(1, 30)
        );
        let chart = &charts("  total_credits: 120\n", &core)[0];
        let page = chart.render();
        let drawn = bars(&page);
        assert_eq!(drawn[1].0, "Not modeled: 30 credits, 25.0%");
        assert!((drawn[1].1 - 213.0).abs() < 0.06);
        assert!(page.contains("stroke-dasharray=\"4 3\""), "only its edge");
        assert!(page.contains("The requirements lay out 30 credits less than the degree states."));
        // Without a total there is nothing to fall short of.
        let chart = &charts("", &core)[0];
        assert_eq!(rows(chart)[0], "Major required | 90 | 100.0%");
        let page = chart.render();
        assert!(!page.contains("Not modeled"));
        assert!(page.contains("90 credits the requirements lay out, as the degree states no total"));
    }

    #[test]
    fn a_degree_of_more_credits_than_it_states_is_shared_out_over_all_of_them() {
        let core = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            list(1, 40)
        );
        let chart = &charts("  total_credits: 100\n", &core)[0];
        assert_eq!(rows(chart)[0], "Major required | 120 | 100.0%");
        let said = "120 credits the requirements lay out, which is more than the 100 the degree";
        assert!(chart.render().contains(said));
    }

    #[test]
    fn a_degree_without_a_major_or_without_credits_says_so() {
        let core = format!("  core: {{ type: all, courses: {} }}\n", list(1, 30));
        let chart = &charts("  total_credits: 90\n", &core)[0];
        assert_eq!(chart.title, "How the degree's credits divide");
        assert_eq!(rows(chart)[3], "Other required | 90 | 100.0%");
        assert!(chart
            .render()
            .contains("all of the degree counts as outside the major"));

        let chart = &charts("", "")[0];
        let page = chart.render();
        assert!(page.contains("Not available: the degree states no credits"));
        assert!(!page.contains("<svg"));
    }
}

mod elective {
    use super::*;

    #[test]
    fn the_bar_is_the_whole_degree_by_who_chooses() {
        let chart = &charts("  total_credits: 120\n", &worked_example())[1];
        assert_eq!(
            chart.title,
            "47.5% of the degree is elective, and 12.5% of the major"
        );
        assert_eq!(
            rows(chart),
            [
                "Whole degree | Pool | 9 | 7.5%",
                "Whole degree | Open | 48 | 40.0%",
                "Whole degree | Not elective | 63 | 52.5%",
                "Major only | Pool | 9 | 12.5%",
                "Major only | Open | 0 | 0.0%",
                "Major only | Not elective | 63 | 87.5%"
            ]
        );
        let page = chart.render();
        // The plot is 480 wide.
        let drawn = bars(&page);
        assert_eq!(drawn[0].0, "Pool: 9 credits, 7.5%");
        for ((_, width), all) in drawn.iter().zip([36.0, 192.0, 252.0, 60.0, 420.0]) {
            assert!((width - (all - 2.0)).abs() < 0.1, "{drawn:?}");
        }
        assert!(page.contains(">57 of 120 credits</text>"));
        assert!(page.contains(">9 of 72 credits</text>"));
        assert!(
            page.contains("A pool has 5 or more options, and open credits can be any course.</p>")
        );
        assert!(!page.contains("Not modeled"));
    }

    #[test]
    fn credits_the_document_leaves_out_are_neither_chosen_nor_required() {
        let core = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            list(1, 30)
        );
        let chart = &charts("  total_credits: 120\n", &core)[1];
        assert_eq!(
            chart.title,
            "0.0% of the degree is elective, and 0.0% of the major"
        );
        assert_eq!(
            rows(chart)[2..4],
            [
                "Whole degree | Not elective | 90 | 75.0%",
                "Whole degree | Not modeled | 30 | 25.0%"
            ]
        );
        // More than is stated is all covered, and so is what has no total.
        let page = |total| charts(total, &core)[1].render();
        let more = "The bar covers the 90 credits the requirements lay out, more than the 60 the";
        assert!(page("  total_credits: 60\n").contains(more));
        assert!(page("").contains("The bar covers the 90 credits the requirements lay out.</p>"));
    }

    #[test]
    fn the_bar_of_the_major_has_its_own_open_credits_and_can_be_left_out() {
        let open = "{ type: select, credits: 6, from: { include: ['*:*'] }";
        let requirements = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n  slot: {open}, category: supporting }}\n  free: {open}, category: elective }}\n",
            list(1, 8)
        );
        let chart = &charts("  total_credits: 36\n", &requirements)[1];
        assert_eq!(
            chart.title,
            "33.3% of the degree is elective, and 20.0% of the major"
        );
        assert_eq!(rows(chart)[4], "Major only | Open | 6 | 20.0%");

        let core = format!("  core: {{ type: all, courses: {} }}\n", list(1, 30));
        let chart = &charts("  total_credits: 90\n", &core)[1];
        assert_eq!(chart.title, "0.0% of the degree is elective");
        assert_eq!(rows(chart).len(), 3);
        assert!(chart.render().contains("so there is no bar for the major"));
        assert!(!cards("  total_credits: 90\n", &core).contains("Major"));
    }

    #[test]
    fn a_degree_without_credits_has_no_share() {
        let chart = &charts("", "")[1];
        let page = chart.render();
        assert!(page.contains("Not available: the degree states no credits"));
        assert!(!page.contains("<svg"));
        let card = cards("", "");
        assert!(card.contains("not available") && card.contains("no credits are stated"));
        let card = cards("  total_credits: 120\n", &worked_example());
        assert!(card.contains("Elective share"));
        assert!(
            card.contains(">47.5%<")
                && card.contains(">57 of 120 credits<")
                && card.contains(">Major: 12.5%<")
        );
    }
}

mod free_electives {
    use super::*;

    /// `needed` courses of 3 credits, and a block of free electives with this end.
    fn degree_of(needed: usize, block: &str) -> Vec<Chart> {
        let core = list(1, needed);
        let block = if block.is_empty() {
            String::new()
        } else {
            format!("  free: {{ type: select, category: elective, from: {{ include: ['*:*'] }}, {block} }}\n")
        };
        let core = format!("  core: {{ type: all, category: major, courses: {core} }}\n{block}");
        charts("  total_credits: 60\n", &core)
    }

    #[test]
    fn a_block_that_fits_is_drawn_up_to_the_total() {
        let chart = &degree_of(15, "credits: 15, fills_to_total: true")[3];
        assert_eq!(
            chart.title,
            "Free electives take 15 credits, 25.0% of the degree"
        );
        assert_eq!(
            rows(chart),
            [
                "Other requirements | 45",
                "Free electives | 15",
                "To graduate | 60"
            ]
        );
        let page = chart.render();
        // 710 wide, for an axis up to 60.
        let drawn = bars(&page);
        assert_eq!(drawn[1].0, "Free electives: 15 credits");
        assert!((drawn[0].1 - 530.5).abs() < 0.06 && (drawn[1].1 - 175.5).abs() < 0.06);
        assert!(page.contains("60 to graduate") && page.contains("stroke-dasharray=\"6 4\""));
        assert!(!page.contains("The document states"));
        assert!(!page.contains("count as stated"));
    }

    #[test]
    fn a_block_of_which_less_is_needed_is_drawn_both_ways() {
        let chart = &degree_of(15, "credits: 30, fills_to_total: true")[3];
        assert_eq!(
            rows(chart)[1..3],
            [
                "Free electives | 15",
                "Free electives as the document states | 30"
            ]
        );
        let page = chart.render();
        assert!(page.contains("The document states 30, and 15 are needed to reach 60."));
        let says: Vec<String> = bars(&page).into_iter().map(|(says, _)| says).collect();
        assert_eq!(says[1], "Free electives: 15 credits");
        assert_eq!(says[3], "Free electives: 30 credits");
        assert!(page.contains(">60 credits</text>") && page.contains(">75 credits</text>"));
    }

    #[test]
    fn a_degree_that_is_full_has_no_room() {
        let chart = &degree_of(22, "credits: 9, fills_to_total: true")[3];
        assert_eq!(
            chart.title,
            "No room for free electives: the other requirements already come to 66 of 60"
        );
        assert_eq!(rows(chart)[1], "Free electives | 0");
        let page = chart.render();
        assert!(page.contains("pass the total by 6 credits.") && page.contains("degree audit"));
        // Full to the credit is no mistake.
        let page = degree_of(20, "credits: 9, fills_to_total: true")[3].render();
        assert!(page.contains("already come to 60 of 60") && !page.contains("degree audit"));
    }

    #[test]
    fn a_document_without_a_block_says_what_is_missing() {
        let chart = &degree_of(15, "")[3];
        assert_eq!(
            chart.title,
            "The document has no free electives, and 15 credits are in no requirement"
        );
        assert_eq!(
            rows(chart),
            [
                "Other requirements | 45",
                "Not modeled | 15",
                "To graduate | 60"
            ]
        );
        let chart = &degree_of(20, "")[3];
        assert_eq!(chart.title, "The document has no free electives");
        assert!(charts("", "")[3].render().contains("Not available"));
    }

    #[test]
    fn an_undecided_block_counts_as_it_is_stated() {
        let chart = &degree_of(15, "credits: 18")[3];
        assert_eq!(rows(chart)[1], "Free electives | 18");
        let page = chart.render();
        assert!(page.contains("(fills_to_total), so they count as stated"));
        assert!(page.contains(">63 credits</text>") && !page.contains("The document states"));
        // One credit is one credit, and there need not be a total.
        let one = charts("", "  free: { type: select, category: elective, credits: 1, from: { include: ['*:*'] } }\n");
        assert_eq!(
            one[3].title,
            "Free electives take 1 credit, 100.0% of the degree"
        );
        assert!(!one[3].render().contains("to graduate"));
    }
}

mod effective {
    use super::*;

    /// The degree of issue 26: one course from each of A, B and C, where B1 needs A1, B2 needs
    /// A2 and C1 needs A3.
    fn three_picks(more: &str) -> (DegreeProgram, DocumentMetrics) {
        let pick = |id: &str, count: usize| {
            let names: Vec<_> = (1..=count).map(|n| format!("{id}{n}")).collect();
            format!("  {id}: {{ type: select, category: major, name: Pick {id}, count: 1, from: {{ courses: [{}] }} }}\n", names.join(", "))
        };
        let course = |id: &str, n: usize, needs: &str| {
            format!("  {id}{n}: {{ name: C, prefix: {id}, number: '{n}', credit_hours: 3, prerequisites_raw: '{needs}' }}\n")
        };
        let mut courses = String::new();
        for (id, count) in [("A", 3), ("B", 4), ("C", 5)] {
            for n in 1..=count {
                let needs = match (id, n) {
                    ("B", 1) => "A1",
                    ("B", 2) => "A2",
                    ("C", 1) => "A3",
                    _ => "",
                };
                courses += &course(id, n, needs);
            }
        }
        let text = format!(
            "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 9 }}\nrequirements:\n{}{}{}{more}\ncourses:\n{courses}  R1: {{ name: C, prefix: R, number: '1', credit_hours: 3, prerequisites_raw: 'Z1' }}\n  R2: {{ name: C, prefix: R, number: '2', credit_hours: 3, prerequisites_raw: 'R3' }}\n  R3: {{ name: C, prefix: R, number: '3', credit_hours: 3, prerequisites_raw: 'Z2' }}\n",
            pick("A", 3), pick("B", 4), pick("C", 5)
        );
        let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        let metrics = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        (program, metrics)
    }

    fn chart((program, metrics): &(DegreeProgram, DocumentMetrics)) -> Chart {
        super::super::effective::chart(program, metrics).expect("a chart")
    }

    #[test]
    fn each_requirement_has_its_options_by_whether_they_work() {
        let degree = three_picks("");
        let chart = chart(&degree);
        assert_eq!(chart.title, "34 of 60 ways need no extra course (56.7%)");
        let page = chart.render();
        // The longest first, on one scale: 5 options are 420 wide.
        assert_eq!(
            bars(&page),
            [
                ("Always: 4 options".to_string(), 334.0),
                ("Sometimes: 1 option".to_string(), 82.0),
                ("Always: 2 options".to_string(), 166.0),
                ("Sometimes: 2 options".to_string(), 166.0),
                ("Always: 3 options".to_string(), 250.0),
            ]
        );
        assert!(page.contains("Always: 9</li>") && page.contains("Never: 0</li>"));
        assert!(page.contains("<summary>The options that do not always work (3)</summary>"));
        assert_eq!(
            rows(&chart),
            [
                "Pick C | C1 | sometimes | A3",
                "Pick B | B1 | sometimes | A1",
                "Pick B | B2 | sometimes | A2"
            ]
        );
        let card = super::super::effective::card(&degree.1);
        assert!(card.contains(">34 ways<") && card.contains(">5.1 bits<"));
        assert!(card.contains(">56.7% of the ways on paper<") && !card.contains("extra"));
    }

    #[test]
    fn what_every_student_lacks_is_named() {
        let degree = three_picks(
            "  core: { type: all, category: major, courses: [R1] }\n  odd: { type: select, category: major, name: Odd, count: 1, from: { courses: [R2, R3] } }",
        );
        let chart = chart(&degree);
        // Z1 for R1, and Z2 for whichever of the pick.
        assert!(
            chart
                .title
                .starts_with("Every way needs 2 extra courses, and "),
            "{}",
            chart.title
        );
        let page = chart.render();
        assert!(page.contains(
            "Every student is short of a course: R1 needs Z1, which no requirement offers."
        ));
        assert!(page.contains("Cannot be filled without an extra course: Odd."));
        let rows = rows(&chart);
        assert!(
            rows.contains(&"Odd | R3 | sometimes | Z2, outside the degree".to_string()),
            "{rows:?}"
        );
        assert!(super::super::effective::card(&degree.1).contains(">with 2 extra courses<"));
    }

    #[test]
    fn a_count_can_be_an_estimate_or_unknown() {
        let mut degree = three_picks("");
        degree.1.effective_choice_method = Some(ChoiceMethod::Sampled);
        degree.1.effective_choice_error_bits = Some(0.5);
        let estimated = chart(&degree);
        assert_eq!(
            estimated.title,
            "About 34 of 60 ways need no extra course (56.7%)"
        );
        // 34 over and times the square root of 2.
        assert!(estimated
            .render()
            .contains("most likely between 24 and 48."));

        degree.1.effective_choice_bits = None;
        degree.1.usable_choice_share = None;
        degree.1.effective_choice_error_bits = None;
        degree.1.effective_choice_cut = true;
        let unknown = chart(&degree);
        assert_eq!(
            unknown.title,
            "How many ways need no extra course could not be worked out"
        );
        let page = unknown.render();
        assert_eq!(bars(&page).len(), 5, "the options are there all the same");
        assert!(page.contains("Some of what follows is left out"));
        assert!(super::super::effective::card(&degree.1).contains("too much to work out"));
    }

    #[test]
    fn a_major_that_leaves_nothing_to_choose_is_a_sentence_or_nothing() {
        let core = |courses: &str| {
            let text = format!("degree: {{ name: T, degree_type: BS, system_type: semester }}\nrequirements:\n  core: {{ type: all, category: major, courses: [{courses}] }}\ncourses:\n  R1: {{ name: C, prefix: R, number: '1', credit_hours: 3, prerequisites_raw: 'Z1' }}\n  R2: {{ name: C, prefix: R, number: '2', credit_hours: 3 }}\n");
            let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
            let metrics = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
            (program, metrics)
        };
        let lacking = chart(&core("R1"));
        assert_eq!(lacking.title, "Every student needs 1 extra course");
        let page = lacking.render();
        assert!(
            page.contains("R1 needs Z1, which no requirement offers.") && !page.contains("<svg")
        );
        let (program, metrics) = core("R2");
        assert!(super::super::effective::chart(&program, &metrics).is_none());
    }

    #[test]
    fn each_reason_is_said_in_words() {
        use crate::core::degree::document_metrics::{Because, LimitedOption, Works};
        let said = |because, needs: Option<&str>, outside: &[&str]| {
            super::super::effective::why(&LimitedOption {
                option: "X".to_string(),
                works: Works::No,
                because,
                needs: needs.map(str::to_string),
                outside: outside.iter().map(ToString::to_string).collect(),
            })
        };
        assert_eq!(
            said(Because::OtherChoice, Some("A | (B & C)"), &[]),
            "A or (B and C)"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Z"), &["Z"]),
            "Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("B"), &["Y", "Z"]),
            "B, which takes one or more of Y, Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Z & (A | B)"), &["Z"]),
            "Z and (A or B). Z is outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("B"), &["Z"]),
            "B, which takes Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, None, &["Z"]),
            "Z, outside the degree"
        );
        assert_eq!(
            said(Because::NotTogether, Some("B"), &[]),
            "B, which cannot be taken together with it"
        );
        assert_eq!(
            said(Because::NotTogether, None, &[]),
            "Its requirement has no room for it beside the other picks"
        );
        assert_eq!(
            said(Because::LeavesOutNeeded, Some("B"), &[]),
            "B. With it another course lacks what that needs"
        );
        assert_eq!(
            said(Because::LeavesOutNeeded, None, &[]),
            "With it another course lacks what that needs"
        );
    }
}

mod nominal {
    use super::*;

    #[test]
    fn each_requirement_has_its_ways_and_they_add_up_as_bits() {
        let chart = &charts("  total_credits: 120\n", &worked_example())[4];
        // 1 of 3, and 3 of 20: 3 and 1,140 ways.
        assert_eq!(
            chart.title,
            "The major can be filled in 3,420 ways (11.7 bits)"
        );
        assert_eq!(
            rows(chart),
            [
                "X21 and 19 others | 1,140 | 10.15",
                "X21, X22 or X23 | 3 | 1.58",
                "All together | 3,420 | 11.74"
            ]
        );
        let page = chart.render();
        let drawn = bars(&page);
        assert_eq!(drawn[0], ("10.2 bits, 1,140 ways".to_string(), 418.0));
        // 1.585 of 10.155 bits.
        assert!((drawn[1].1 - 63.55).abs() < 0.1, "{drawn:?}");
        assert!(page.contains("1 requirement offers no choice.</p>"));
        assert!(!page.contains("fewer options"));
        let card = cards("  total_credits: 120\n", &worked_example());
        assert!(card.contains(">3,420 ways<") && card.contains(">11.7 bits<"));
    }

    #[test]
    fn a_list_that_is_too_short_is_marked_and_has_no_bar() {
        let short =
            "  short: { type: select, category: major, count: 3, from: { courses: [X1, X2] } }\n";
        let chart = &charts("", short)[4];
        assert_eq!(chart.title, "The major leaves nothing to choose");
        let page = chart.render();
        assert!(page.contains("It lists fewer options than are to be taken"));
        assert_empty(&bars(&page));
        // Inside a choice of paths the others still count.
        let paths = "  paths: { type: one_of, category: major, options: [{ id: a, name: A, requirements: [{ type: select, count: 3, from: { courses: [X1, X2] } }] }, { id: b, name: B, requirements: [{ type: all, courses: [X3] }] }] }\n";
        let page = charts("", paths)[4].render();
        assert!(page.contains("A list in it has fewer options"));
        assert!(page.contains("2 ways (1.0 bits)"));
    }

    #[test]
    fn a_major_without_a_choice_that_counts_is_a_sentence() {
        let fixed = "  core: { type: all, category: major, courses: [X1, X2] }\n";
        let chart = &charts("", fixed)[4];
        assert_eq!(chart.title, "The major leaves nothing to choose");
        assert_eq!(
            chart.body,
            Body::Sentence("1 requirement offers no choice.".to_string())
        );
        let open = format!("{fixed}  slot: {{ type: select, category: major, credits: 6, from: {{ include: ['*:*'] }} }}\n");
        let chart = &charts("", &open)[4];
        assert_eq!(chart.title, "The major leaves only open credits to choose");
        let page = chart.render();
        assert!(page.contains("1 requirement offers no choice. Any course can fill 6 credits"));
        assert!(!page.contains("<table"));
    }

    #[test]
    fn a_degree_without_a_major_says_why_there_is_no_number() {
        let page = charts("", "  core: { type: all, courses: [X1] }\n")[4].render();
        assert!(page.contains("Not available: no requirement with credits has the category major"));
        let card = cards("", "  core: { type: all, courses: [X1] }\n");
        assert!(card.contains("no requirement is tagged for it"));
    }
}

mod requirements {
    use super::*;

    #[test]
    fn every_requirement_is_a_row_with_its_credits_by_kind() {
        let chart = &charts("  total_credits: 120\n", &worked_example())[2];
        assert_eq!(
            chart.title,
            "60 of 120 credits leave nothing to choose, and 3 a choice from a few"
        );
        // The largest first, in the major and then outside it.
        assert_eq!(
            rows(chart),
            [
                "X1 and 19 others | 60 | 0 | 0 | 0 | 60",
                "X21 and 19 others | 0 | 0 | 9 | 0 | 9",
                "X21, X22 or X23 | 0 | 3 | 0 | 0 | 3",
                "free | 0 | 0 | 0 | 30 | 30",
                "gen ed | 0 | 0 | 0 | 18 | 18",
                "Total | 60 | 3 | 9 | 48 | 120"
            ]
        );
        let page = chart.render();
        // All on the scale of the longest, which is 420 wide.
        let drawn = bars(&page);
        assert_eq!(drawn[2].0, "Either/or: 3");
        for ((_, width), all) in drawn.iter().zip([420.0, 63.0, 21.0, 210.0, 126.0]) {
            assert!((width - (all - 2.0)).abs() < 0.06, "{drawn:?}");
        }
        assert!(
            page.contains("Major: 72 credits") && page.contains("Outside the major: 48 credits")
        );
        assert!(page.contains("The document states 40, and 30 are needed to reach the total"));
        assert!(page.contains("</span>Open: 48</li>"), "the legend adds up");
        assert!(!page.contains("rows</summary>"), "it is open");
    }

    #[test]
    fn a_choice_of_paths_is_one_row_with_the_median_of_each_kind() {
        let path =
            |id: &str, inside: &str| format!("{{ id: {id}, name: P, requirements: [{inside}] }}");
        let requirements = format!(
            "  paths: {{ type: one_of, options: [{}, {}] }}\n",
            path("a", "{ type: all, courses: [X1, X2] }"),
            path("b", "{ type: all, courses: [X3] }, { type: select, credits: 6, from: { include: ['*:*'] } }"),
        );
        let chart = &charts("", &requirements)[2];
        // 6 or 3 credits of courses, and none or 6 open.
        assert_eq!(rows(chart)[0], "X1 or X3 | 0 | 4.5 | 0 | 3 | 7.5");
        // No major, so there is one group.
        assert!(!chart.render().contains("Major: "));
    }

    #[test]
    fn many_requirements_are_closed_at_first_and_none_are_said() {
        let of = |count: usize| {
            let row = |n| format!("  r{n}: {{ type: all, courses: [X{n}] }}\n");
            (1..=count).map(row).collect::<String>()
        };
        let page = |count| charts("", &of(count))[2].render();
        assert!(!page(25).contains("rows</summary>"));
        assert!(page(26).contains("<summary>All 26 rows</summary>"));
        assert!(page(0).contains("the document has no requirements"));
    }
}
