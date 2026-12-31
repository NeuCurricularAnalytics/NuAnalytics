//! The charts on degrees small enough to work out by hand, read back from the page.

use super::{charts_of, Facts};
use crate::core::degree::document_metrics::{
    ChoiceMethod, DocumentMetrics, SetAside, DEFAULT_ELECTIVE_MIN_OPTIONS,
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

/// The color of the bar with this title, or none for one that is only an edge.
fn color(page: &str, title: &str) -> Option<String> {
    let bar = page.split(&format!("<title>{title}")).nth(1).expect(title);
    let bar = bar.split_once("/>").expect("a mark").0;
    let fill = bar.split_once("fill=\"").expect("a fill").1;
    let fill = fill.split_once('"').expect("a value").0;
    (fill != "none").then(|| fill.to_string())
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
            "The major takes 52.5% of the degree for required courses and small choices, and 7.5% for \
             electives"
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
        let colors = drawn.iter().map(|(says, _)| color(&page, says));
        let colors: Vec<_> = colors.flatten().collect();
        assert_eq!(colors, ["#3f4a54", "#1b64be", "#84b9f3"]);
        assert!(!page.contains("Not modeled"));
        assert!(page.contains("Shares are of the 120 credits the degree states."));
        assert!(page.contains("what a student picks from 5 or more options"));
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
        assert!(page.contains("the requirements come to 30 credits less than the degree states."));
        // Without a total there is nothing to fall short of.
        let chart = &charts("", &core)[0];
        assert_eq!(rows(chart)[0], "Major required | 90 | 100.0%");
        let page = chart.render();
        assert!(!page.contains("Not modeled"));
        assert!(page.contains("90 credits of all the requirements, as the degree states no total"));
    }

    #[test]
    fn a_degree_of_more_credits_than_it_states_is_shared_out_over_all_of_them() {
        let core = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            list(1, 40)
        );
        let chart = &charts("  total_credits: 100\n", &core)[0];
        assert_eq!(rows(chart)[0], "Major required | 120 | 100.0%");
        let said = "120 credits of all the requirements, which is more than the 100 the degree";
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
                "Whole degree | Required or a small choice | 63 | 52.5%",
                "Major only | Pool | 9 | 12.5%",
                "Major only | Open | 0 | 0.0%",
                "Major only | Required or a small choice | 63 | 87.5%"
            ]
        );
        let page = chart.render();
        // The plot is 480 wide.
        let drawn = bars(&page);
        assert_eq!(drawn[0].0, "Pool: 9 credits, 7.5%");
        for ((_, width), all) in drawn.iter().zip([36.0, 192.0, 252.0, 60.0, 420.0]) {
            assert!((width - (all - 2.0)).abs() < 0.1, "{drawn:?}");
        }
        assert_eq!(color(&page, "Pool: 9").as_deref(), Some("#257de0"));
        assert_eq!(color(&page, "Open: 48").as_deref(), Some("#00b894"));
        assert_eq!(color(&page, "Required or").as_deref(), Some("#7d8791"));
        assert!(page.contains(">57 of 120 credits</text>"));
        assert!(page.contains(">9 of 72 credits</text>"));
        assert!(
            page.contains("A pool has 5 or more options. Open credits are those the requirements list no courses for")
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
                "Whole degree | Required or a small choice | 90 | 75.0%",
                "Whole degree | Not modeled | 30 | 25.0%"
            ]
        );
        let page = chart.render();
        assert!(
            page.contains("30 credits of the degree are in no requirement, and could be elective")
        );
        // With some electives the share is only the least there can be.
        let pool = format!(
            "{core}  pool: {{ type: select, category: major, count: 1, from: {{ courses: {} }} }}\n",
            list(31, 40)
        );
        let title = |total: &str| charts(total, &pool)[1].title.clone();
        assert!(title("  total_credits: 120\n").starts_with("At least 2.5% of the degree"));
        assert!(title("  total_credits: 94\n").starts_with("3.2% of the degree"));
        // More than is stated is all covered, and so is what has no total.
        let page = |total| charts(total, &core)[1].render();
        let more = "The bar covers the 90 credits of all the requirements, more than the 60 the";
        assert!(page("  total_credits: 60\n").contains(more));
        assert!(page("").contains("The bar covers the 90 credits of all the requirements.</p>"));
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
    fn a_little_that_is_missing_is_missing_in_every_chart() {
        // 119.95 of 120 credits, and 119.99, which is what rounding leaves.
        let page = |credits: &str| {
            let text = format!("degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 120 }}\nrequirements:\n  core: {{ type: all, category: major, courses: [Y1] }}\ncourses:\n  Y1: {{ name: C, prefix: Y, number: '1', credit_hours: {credits} }}\n");
            let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
            let metrics = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
            let charts = charts_of(&program, &metrics);
            [0, 1, 3].map(|chart| charts[chart].render().contains("Not modeled"))
        };
        assert_eq!(page("119.95"), [true; 3]);
        assert_eq!(page("119.99"), [false; 3]);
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
                "Everything else, choices included | 45",
                "Free electives | 15",
                "To graduate | 60"
            ]
        );
        let page = chart.render();
        // 710 wide, for an axis up to 60.
        let drawn = bars(&page);
        assert_eq!(drawn[1].0, "Free electives: 15 credits");
        assert!((drawn[0].1 - 530.5).abs() < 0.06 && (drawn[1].1 - 175.5).abs() < 0.06);
        // The line is where the free electives end, and 2 less is the space after them.
        assert!(page.contains("<line x1=\"710\" y1=\"38\" x2=\"710\""));
        assert!(page.contains("60 to graduate") && page.contains("stroke-dasharray=\"6 4\""));
        assert_eq!(color(&page, "Everything else").as_deref(), Some("#c3c9cf"));
        assert!(!page.contains("The degree states"));
        assert!(!page.contains("count as stated"));
    }

    #[test]
    fn a_block_of_which_less_is_needed_is_drawn_both_ways() {
        let chart = &degree_of(15, "credits: 30, fills_to_total: true")[3];
        assert_eq!(
            rows(chart)[1..3],
            ["Free electives | 15", "Free electives as stated | 30"]
        );
        let page = chart.render();
        assert!(page.contains("The degree states 30 credits of free electives, and 15 of them are needed to reach 60."));
        let says: Vec<String> = bars(&page).into_iter().map(|(says, _)| says).collect();
        assert_eq!(says[1], "Free electives: 15 credits");
        assert_eq!(says[3], "Free electives: 30 credits");
        assert!(page.contains(">60 credits</text>") && page.contains(">75 credits</text>"));
        // Both on an axis that holds the longer one: 480 for 80.
        let widths: Vec<f64> = bars(&page).into_iter().map(|(_, width)| width).collect();
        assert_eq!(widths, [268.0, 88.0, 268.0, 178.0]);
    }

    #[test]
    fn several_blocks_are_named_and_one_credit_is_one() {
        let block = |id: &str, credits: usize| {
            format!("  {id}: {{ type: select, category: elective, credits: {credits}, from: {{ include: ['*:*'] }}, fills_to_total: true }}\n")
        };
        let core = format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            list(1, 19)
        );
        let chart = &charts(
            "  total_credits: 58\n",
            &format!("{core}{}{}", block("free", 3), block("minor", 9)),
        )[3];
        assert_eq!(
            chart.title,
            "Free electives take 1 credit, 1.7% of the degree"
        );
        let page = chart.render();
        assert!(page.contains("They are: free; minor."));
        assert!(page.contains(
            "The degree states 12 credits of free electives, and 1 of them is needed to reach 58."
        ));
        // None of the second block is needed.
        let page = charts(
            "  total_credits: 58\n",
            &format!("{core}{}{}", block("free", 3), block("minor", 9)),
        )[2]
        .render();
        assert!(page.contains("Stated as 9 credits, of which none is needed to reach the total"));
        let chart = &charts("  total_credits: 58\n", &core)[3];
        assert_eq!(
            chart.title,
            "No requirement is for free electives alone, and 1 credit is in no requirement"
        );
    }

    #[test]
    fn a_degree_that_is_full_has_no_room() {
        let chart = &degree_of(22, "credits: 9, fills_to_total: true")[3];
        assert_eq!(
            chart.title,
            "No room for free electives: the other requirements already come to 66 of 60 credits"
        );
        assert_eq!(rows(chart)[1], "Free electives | 0");
        let page = chart.render();
        assert!(page.contains("pass the total by 6 credits.") && page.contains("degree audit"));
        // Full to the credit is no mistake.
        // As much as a choice can be counted wrong by is no proof.
        let title = &charts("  total_credits: 64\n", &format!("  core: {{ type: all, courses: {} }}\n  free: {{ type: select, category: elective, credits: 9, from: {{ include: ['*:*'] }}, fills_to_total: true }}\n", list(1, 22)))[3].title;
        assert!(
            title.starts_with("Little or no room for free electives: the other"),
            "{title}"
        );
        let page = degree_of(20, "credits: 9, fills_to_total: true")[3].render();
        assert!(
            page.contains("Little or no room")
                && page.contains("come to 60 of 60 credits")
                && !page.contains("degree audit")
        );
    }

    #[test]
    fn a_document_without_a_block_says_what_is_missing() {
        let chart = &degree_of(15, "")[3];
        assert_eq!(
            chart.title,
            "No requirement is for free electives alone, and 15 credits are in no requirement"
        );
        assert_eq!(
            rows(chart),
            [
                "Everything else, choices included | 45",
                "Not modeled | 15",
                "To graduate | 60"
            ]
        );
        let chart = &degree_of(20, "")[3];
        assert_eq!(chart.title, "No requirement is for free electives alone");
        assert!(
            !chart.render().contains("<svg"),
            "there is nothing to compare"
        );
        assert!(charts("", "")[3].render().contains("Not available"));
    }

    #[test]
    fn an_undecided_block_counts_as_it_is_stated() {
        let chart = &degree_of(15, "credits: 18")[3];
        assert_eq!(rows(chart)[1], "Free electives | 18");
        let page = chart.render();
        assert!(page.contains("They count as stated, since the entry does not say"));
        assert!(page.contains(">63 credits</text>") && !page.contains("The degree states"));
        // One credit is one credit, and there need not be a total.
        let one = charts("", "  free: { type: select, category: elective, credits: 1, from: { include: ['*:*'] } }\n");
        assert_eq!(
            one[3].title,
            "Free electives take 1 credit, 100.0% of the degree"
        );
        assert!(!one[3].render().contains("to graduate"));
        // Of two blocks, only the one that is undecided is said to be.
        let block = |id: &str, more: &str| {
            format!("  {id}: {{ type: select, category: elective, credits: 6, from: {{ include: ['*:*'] }}{more} }}\n")
        };
        let two = [block("free", ", fills_to_total: true"), block("minor", "")].concat();
        let page = charts("  total_credits: 60\n", &two)[3].render();
        assert!(page.contains("minor counts as stated, since"), "{page}");
        // One of 0 credits is not a degree without room.
        let none = "  free: { type: select, category: elective, credits: 0, from: { include: ['*:*'] } }\n";
        let title = |total: &str| {
            charts(
                total,
                &format!("  core: {{ type: all, courses: [X1] }}\n{none}"),
            )[3]
            .title
            .clone()
        };
        assert_eq!(
            title("  total_credits: 60\n"),
            "Free electives are entered with 0 credits, and 57 credits are in no requirement"
        );
        assert_eq!(title(""), "Free electives are entered with 0 credits");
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
            "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 9 }}\nrequirements:\n{}{}{}{more}\ncourses:\n{courses}  R1: {{ name: C, prefix: R, number: '1', credit_hours: 3, prerequisites_raw: 'Z1' }}\n  R2: {{ name: C, prefix: R, number: '2', credit_hours: 3, prerequisites_raw: 'R3' }}\n  R3: {{ name: C, prefix: R, number: '3', credit_hours: 3, prerequisites_raw: 'Z2' }}\n  R4: {{ name: C, prefix: R, number: '4', credit_hours: 3, prerequisites_raw: 'Z1' }}\n",
            pick("A", 3), pick("B", 4), pick("C", 5)
        );
        let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        let metrics = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        (program, metrics)
    }

    fn chart((program, metrics): &(DegreeProgram, DocumentMetrics)) -> Chart {
        super::super::effective::chart(&Facts::of(program, metrics)).expect("a chart")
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
        assert_eq!(color(&page, "Always").as_deref(), Some("#1b64be"));
        assert_eq!(color(&page, "Sometimes").as_deref(), Some("#84b9f3"));
        assert!(page.contains(">The options that do not always work (3)</summary>"));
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
        assert!(page.contains("Needed by what every student takes: Z1, for R1."));
        assert!(page.contains("No option does without an extra course in: Odd."));
        // Nor are whole paths judged by what is inside them.
        assert!(!page.contains("whole paths"));
        assert!(page.contains("or is one of the extra courses that every way needs"));
        let rows = rows(&chart);
        assert!(
            rows.contains(&"Odd | R3 | sometimes | Z2, outside the degree".to_string()),
            "{rows:?}"
        );
        assert!(super::super::effective::card(&degree.1).contains(">with 2 extra courses<"));
    }

    #[test]
    fn a_course_that_several_need_is_named_once_and_paths_are_marked() {
        let degree = three_picks(
            "  core: { type: all, category: major, courses: [R1, R4] }\n  way: { type: one_of, category: major, name: Way, options: [{ id: a, name: First, requirements: [{ type: all, courses: [A1] }] }, { id: b, name: Second, requirements: [{ type: select, count: 1, from: { courses: [A2, A3] } }] }] }\n  other: { type: one_of, category: major, name: Other, options: [{ id: a, name: First, requirements: [{ type: all, courses: [B3] }] }, { id: b, name: Second, requirements: [{ type: all, courses: [B4] }] }] }",
        );
        let page = chart(&degree).render();
        assert!(page.contains("Needed by what every student takes: Z1, for R1 and R4."));
        assert!(page.contains("Way<span class=\"remark\">Its options are whole paths."));
        assert!(
            page.contains("Other</th>"),
            "nothing to choose in its paths"
        );
    }

    #[test]
    fn an_option_that_never_works_is_only_an_edge() {
        let page = chart(&three_picks(
            "  odd: { type: select, category: major, name: Odd, count: 1, from: { courses: [A1, R1] } }",
        ))
        .render();
        assert_eq!(color(&page, "Never: 1 option"), None);
    }

    #[test]
    fn five_courses_that_are_left_out_are_named_and_the_rest_counted() {
        let page = |count: usize| {
            let mut degree = three_picks("");
            degree.1.courses_to_add = Some(count);
            degree.1.needs_set_aside = (1..=count)
                .map(|n| SetAside {
                    of: format!("X{n}"),
                    needs: vec![format!("Z{n}")],
                    outside_degree: true,
                    outside: Vec::new(),
                })
                .collect();
            chart(&degree).render()
        };
        let six = page(6);
        assert!(six.contains("Z5, for X5. There is 1 more of these.") && !six.contains("Z6"));
        assert!(page(7).contains("There are 2 more of these."));
        assert!(page(5).contains("Z5, for X5.") && !page(5).contains("more of these"));
        assert!(page(1).contains("from a placement test"));
        assert!(!page(1).contains("cannot be taken together"));
        // Nothing is left out, and still every way needs one more.
        let mut degree = three_picks("");
        degree.1.courses_to_add = Some(1);
        let page = chart(&degree).render();
        assert!(page.contains("Some requirements need courses that cannot be taken together."));
    }

    #[test]
    fn a_major_that_is_too_much_to_work_out_says_so() {
        let mut degree = three_picks("");
        degree.1.effective_choice_bits = None;
        degree.1.courses_to_add = None;
        if let Some(by) = &mut degree.1.by_requirement {
            by.usable_options.clear();
        }
        let chart = chart(&degree);
        assert_eq!(
            chart.title,
            "How many ways need no extra course could not be worked out"
        );
        assert!(chart
            .render()
            .contains("Not available: it is too much to work out."));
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
        assert_eq!(
            lacking.title,
            "The degree leaves out 1 course that others in it need"
        );
        let page = lacking.render();
        assert!(page.contains("Z1, for R1.") && !page.contains("<svg"));
        let (program, metrics) = core("R2");
        assert!(super::super::effective::chart(&Facts::of(&program, &metrics)).is_none());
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
        // What binds tighter has to show without the signs.
        assert_eq!(
            said(Because::OtherChoice, Some("A & B | C"), &[]),
            "(A and B) or C"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Z"), &["Z"]),
            "Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("B"), &["Y", "Z"]),
            "B, which in turn needs one or more of Y, Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Z & (A | B)"), &["Z"]),
            "Z and (A or B). Outside the degree: Z"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("B"), &["Z"]),
            "B, which in turn needs Z, outside the degree"
        );
        // Which of them are named already makes a difference.
        assert_eq!(
            said(Because::OutsideDegree, Some("Y & Z"), &["Y", "Z"]),
            "Y and Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Y | Z"), &["Y", "Z"]),
            "Y or Z, outside the degree"
        );
        assert_eq!(
            said(Because::OutsideDegree, Some("Y & B"), &["Y", "Z"]),
            "Y and B. Outside the degree: Y, Z"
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

        let page = chart.render();
        let drawn = bars(&page);
        // Their logarithms are 10.155 and 1.585.
        for cells in [
            "3 of X21 and 19 others</th><td class=\"amount\">1,140</td><td class=\"amount\">10.2</td>",
            "X21, X22 or X23</th><td class=\"amount\">3</td><td class=\"amount\">1.6</td>",
            "All together</th><td class=\"amount\">3,420</td><td class=\"amount\">11.7</td>",
        ] {
            assert!(page.contains(cells), "{cells}");
        }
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
        // It is in the table, so it is not one of those without a choice.
        assert!(!page.contains("no choice"));
        assert_empty(&bars(&page));
        // Inside a choice of paths the others still count.
        let paths = "  paths: { type: one_of, category: major, options: [{ id: a, name: A, requirements: [{ type: select, count: 3, from: { courses: [X1, X2] } }] }, { id: b, name: B, requirements: [{ type: all, courses: [X3] }] }] }\n";
        let page = charts("", paths)[4].render();
        assert!(page.contains("A list in it has fewer options"));
        assert!(!page.contains("It lists fewer"));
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
        assert!(page
            .contains("1 requirement offers no choice. The major has 6 credits of open credits"));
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
                "3 of X21 and 19 others | 0 | 0 | 9 | 0 | 9",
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
        for (kind, own) in [
            ("Fixed", "#7d8791"),
            ("Either/or", "#f2a600"),
            ("Pool", "#257de0"),
            ("Open", "#00b894"),
        ] {
            assert_eq!(color(&page, &format!("{kind}: ")).as_deref(), Some(own));
        }
        for ((_, width), all) in drawn.iter().zip([420.0, 63.0, 21.0, 210.0, 126.0]) {
            assert!((width - (all - 2.0)).abs() < 0.06, "{drawn:?}");
        }
        assert!(
            page.contains("Major: 72 credits") && page.contains("Outside the major: 48 credits")
        );
        assert!(page.contains("Stated as 40 credits, of which 30 are needed to reach the total"));
        assert!(page.contains("</span>Open: 48</li>"), "the legend adds up");
        // The kind is there in words too.
        assert!(page.contains("<td class=\"amount\">60</td><td class=\"amount\">Fixed</td>"));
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
        assert!(chart
            .render()
            .contains("<td class=\"amount\">Either/or + Open</td>"));
        // No major, so there is one group.
        assert!(!chart.render().contains("Major: "));
    }

    #[test]
    fn a_list_without_more_courses_than_are_taken_is_fixed_and_says_so() {
        let list = "  two: { type: select, category: major, name: Pair, count: 2, from: { courses: [X1, X2] } }\n";
        let chart = &charts("", list)[2];
        assert_eq!(rows(chart)[0], "Pair | 6 | 0 | 0 | 0 | 6");
        assert_eq!(chart.title, "6 of 6 credits leave nothing to choose");
        assert!(chart
            .render()
            .contains("It lists no more courses than are to be taken"));
        let page = charts(
            "",
            "  two: { type: all, category: major, courses: [X1, X2] }\n",
        )[2]
        .render();
        assert!(!page.contains("It lists no more"));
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
