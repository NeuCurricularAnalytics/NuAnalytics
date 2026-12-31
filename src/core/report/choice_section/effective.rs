//! How much of the choice of a major can be used, and which options are lost.

use std::cmp::Reverse;

use super::nominal::ways;
use super::MOST_ROWS;
use crate::core::degree::document_metrics::{
    ways_in_words, Because, ChoiceMethod, DocumentMetrics, LimitedOption, UsableOptions, Works,
};
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{
    percent, stat_card, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow, LegendEntry,
    RequirementLabels, Segment, Table,
};

/// The most needs of required courses to name one by one.
const MOST_NEEDS: usize = 5;

/// How an option works, with its look.
const KINDS: [(&str, Fill); 3] = [
    ("Always", Fill::Solid(Color::MajorElective)),
    ("Sometimes", Fill::Solid(Color::OtherElective)),
    ("Never", Fill::Outline),
];

/// `1 extra course`, `3 extra courses`.
fn extra(courses: usize) -> String {
    let unit = if courses == 1 { "course" } else { "courses" };
    format!("{courses} extra {unit}")
}

/// The ways that can be used, as text: an estimate says that it is one.
fn usable_ways(metrics: &DocumentMetrics, bits: f64) -> String {
    let text = ways(bits);
    if metrics.effective_choice_method == Some(ChoiceMethod::Sampled) && !text.starts_with("about")
    {
        return format!("about {text}");
    }
    text
}

/// The card for "Degree Statistics". Nothing where the choice on paper is not known either.
pub fn card(metrics: &DocumentMetrics) -> String {
    if metrics.nominal_choice_bits.is_none() {
        return String::new();
    }
    let found = metrics
        .effective_choice_bits
        .zip(metrics.usable_choice_share);
    let Some((bits, share)) = found else {
        let why = "too much to work out".to_string();
        return stat_card("Usable choice", "not available", &[why]);
    };
    let mut details = vec![
        format!("{bits:.1} bits"),
        format!("{} of the ways on paper", percent(share)),
    ];
    if let Some(courses) = metrics.courses_to_add.filter(|courses| *courses > 0) {
        details.push(format!("with {}", extra(courses)));
    }
    stat_card("Usable choice", &usable_ways(metrics, bits), &details)
}

/// The options of each requirement by whether they work, with why the others do not. `None`
/// for a major that leaves nothing to choose and has all it needs.
pub fn chart(program: &DegreeProgram, metrics: &DocumentMetrics) -> Option<Chart> {
    let by_requirement = metrics.by_requirement.as_ref();
    let options = by_requirement.map_or(&[][..], |by| &by.usable_options);
    let labels = RequirementLabels::of(&program.requirements);
    let notes = notes(metrics, &labels);
    if options.is_empty() {
        let courses = metrics.courses_to_add.filter(|courses| *courses > 0)?;
        let title = format!("Every student needs {}", extra(courses));
        return Some(Chart::new(title, Body::Sentence(notes.join(" "))));
    }
    // The longest bar first.
    let mut options: Vec<&UsableOptions> = options.iter().collect();
    options.sort_by_cached_key(|of| {
        let label = labels.label(&of.id).to_string();
        (Reverse(of.every + of.some + of.no), label, of.id.clone())
    });
    let mut counts = [0; 3];
    let rows = options.iter().map(|of| {
        let own = [of.every, of.some, of.no];
        for (sum, count) in counts.iter_mut().zip(own) {
            *sum += count;
        }
        row(of, own, &labels)
    });
    let rows = rows.collect();
    let ledger = Ledger {
        columns: ["Requirement", "Always", "Sometimes", "Never", "Options"]
            .map(str::to_string)
            .to_vec(),
        groups: vec![LedgerGroup {
            name: String::new(),
            rows,
        }],
        most_open: MOST_ROWS,
    };
    let mut chart = Chart::new(title(metrics), ledger.draw());
    chart.notes = notes;
    let meaning = "An option works when what it needs is in the degree too: always, sometimes \
                   (it depends on the other choices) or never. An extra course is one that no \
                   requirement offers, or that the student has no room for.";
    chart.notes.insert(0, meaning.to_string());
    let legend = KINDS.iter().zip(counts);
    chart.legend = legend
        .map(|((name, fill), count)| LegendEntry::new(*fill, format!("{name}: {count}")))
        .collect();
    chart.numbers = lost(&options, &labels);
    Some(chart)
}

/// How many of the ways on paper can be used.
fn title(metrics: &DocumentMetrics) -> String {
    let found = metrics
        .effective_choice_bits
        .zip(metrics.usable_choice_share)
        .zip(metrics.nominal_choice_bits);
    let Some(((bits, share), nominal)) = found else {
        return "How many ways need no extra course could not be worked out".to_string();
    };
    let all = ways(nominal);
    let usable = usable_ways(metrics, bits);
    let usable = usable.trim_end_matches(" ways").trim_end_matches(" way");
    // "About 6.1 million of 64 million ways".
    let all = if usable.starts_with("about") {
        all.trim_start_matches("about ")
    } else {
        &all
    };
    let share = percent(share);
    let one = usable == "1";
    match metrics.courses_to_add.unwrap_or(0) {
        0 => {
            let verb = if one { "needs" } else { "need" };
            let sentence = format!("{usable} of {all} {verb} no extra course ({share})");
            capitalized(&sentence)
        }
        courses => {
            let verb = if one { "needs" } else { "need" };
            format!(
                "Every way needs {}, and {usable} of {all} {verb} no more ({share})",
                extra(courses)
            )
        }
    }
}

fn capitalized(sentence: &str) -> String {
    let mut letters = sentence.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What the counts mean, how sure they are, and what every student lacks.
fn notes(metrics: &DocumentMetrics, labels: &RequirementLabels) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some((bits, margin)) = metrics
        .effective_choice_bits
        .zip(metrics.effective_choice_error_bits)
    {
        notes.push(format!(
            "The number of ways is an estimate from a random sample: the true one is most likely \
             between {} and {}.",
            ways_in_words(bits - margin),
            ways_in_words(bits + margin)
        ));
    }
    let lacking = metrics.needs_set_aside.iter();
    let mut lacking: Vec<String> = lacking
        .take(MOST_NEEDS)
        .map(|aside| format!("{}.", in_words(&aside.in_words())))
        .collect();
    let more = metrics.needs_set_aside.len().saturating_sub(MOST_NEEDS);
    if more > 0 {
        lacking.push(format!("There are {more} more of these."));
    }
    if !lacking.is_empty() {
        notes.push(format!(
            "Every student is short of a course: {}",
            lacking.join(" ")
        ));
    }
    if !metrics.incomplete_requirements.is_empty() {
        let names = metrics.incomplete_requirements.iter();
        let names: Vec<&str> = names.map(|id| labels.label(id)).collect();
        notes.push(format!(
            "Cannot be filled without an extra course: {}.",
            names.join("; ")
        ));
    } else if metrics.courses_to_add > Some(0) && metrics.needs_set_aside.is_empty() {
        notes.push("Some requirements need courses that cannot be taken together.".to_string());
    }
    if metrics.effective_choice_cut {
        notes.push("Some of what follows is left out, as it would be too long.".to_string());
    }
    notes
}

fn row(of: &UsableOptions, own: [usize; 3], labels: &RequirementLabels) -> LedgerRow {
    let parts = KINDS.iter().zip(own).map(|((name, fill), count)| {
        let unit = if count == 1 { "option" } else { "options" };
        #[allow(clippy::cast_precision_loss)] // No list has so many.
        Segment {
            value: count as f64,
            fill: *fill,
            label: String::new(),
            says: format!("{name}: {count} {unit}"),
        }
    });
    LedgerRow {
        name: labels.label(&of.id).to_string(),
        remark: String::new(),
        amounts: own.map(|count| count.to_string()).to_vec(),
        parts: parts.collect(),
    }
}

/// Each option that does not always work, and why.
fn lost(options: &[&UsableOptions], labels: &RequirementLabels) -> Table {
    let mut table = Table::new(&["Requirement", "Option", "Works", "Needs"]);
    let limited = options.iter().flat_map(|of| {
        let name = labels.label(&of.id);
        of.limited.iter().map(move |option| (name, option))
    });
    table.rows = limited
        .map(|(name, option)| {
            let works = match option.works {
                Works::Every => "always",
                Works::Some => "sometimes",
                Works::No => "never",
            };
            let option_name = in_words(&option.option);
            vec![
                name.to_string(),
                option_name,
                works.to_string(),
                why(option),
            ]
        })
        .collect();
    table.name = format!("The options that do not always work ({})", table.rows.len());
    table
}

/// What an option needs, and why it does not always have it.
pub(super) fn why(option: &LimitedOption) -> String {
    let needs = option.needs.as_deref().map(in_words);
    match (option.because, needs) {
        (Because::OtherChoice, Some(needs)) => needs,
        (Because::OtherChoice, None) => "A course from another requirement".to_string(),
        (Because::OutsideDegree, needs) => outside_degree(needs, &option.outside),
        (Because::NotTogether, Some(needs)) => {
            format!("{needs}, which cannot be taken together with it")
        }
        (Because::NotTogether, None) => {
            "Its requirement has no room for it beside the other picks".to_string()
        }
        (Because::LeavesOutNeeded, Some(needs)) => {
            format!("{needs}. With it another course lacks what that needs")
        }
        (Because::LeavesOutNeeded, None) => {
            "With it another course lacks what that needs".to_string()
        }
    }
}

/// What an option needs of which the `outside` courses are not in the degree: those would do, one
/// or more of them.
fn outside_degree(needs: Option<String>, outside: &[String]) -> String {
    let all = outside.join(", ");
    let Some(needs) = needs.filter(|needs| *needs != all) else {
        return format!("{all}, outside the degree");
    };
    let mut named = needs.split(|c: char| !c.is_alphanumeric());
    match outside {
        [] => format!("{needs}, outside the degree"),
        [one] if named.any(|word| word == one) => {
            format!("{needs}. {one} is outside the degree")
        }
        [one] => format!("{needs}, which takes {one}, outside the degree"),
        _ => format!("{needs}, which takes one or more of {all}, outside the degree"),
    }
}

/// An expression as a reader would write it: `A | (B & C)` is `A or (B and C)`.
fn in_words(expression: &str) -> String {
    expression.replace(" | ", " or ").replace(" & ", " and ")
}
