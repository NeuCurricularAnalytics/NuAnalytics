//! How much of the choice of a major can be used, and which options are lost.

use std::cmp::Reverse;

use super::nominal::ways;
use super::{Facts, MOST_ROWS};
use crate::core::degree::document_metrics::{
    ways_in_words, Because, ChoiceMethod, DocumentMetrics, LimitedOption, UsableOptions, Works,
};
use crate::core::models::degree::RequirementType;

use crate::core::prerequisite_parser::{parse_to_ast, PrereqExpr};
use crate::core::report::charts::{
    percent, stat_card, written, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow,
    LegendEntry, RequirementLabels, Segment, Table,
};

/// The most needs of required courses to name one by one.
const MOST_NEEDS: usize = 5;

/// The remark on a requirement whose options are more than courses.
const WHOLE_PATHS: &str =
    "Its options are whole paths. Courses to choose inside one are not judged here";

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
pub(super) fn chart(facts: &Facts<'_>) -> Option<Chart> {
    let Facts {
        metrics, labels, ..
    } = facts;
    let by_requirement = metrics.by_requirement.as_ref();
    let options = by_requirement.map_or(&[][..], |by| &by.usable_options);
    let notes = notes(metrics, labels);
    if options.is_empty() {
        if metrics.nominal_choice_bits.is_some_and(|bits| bits > 0.0) {
            let why = "Not available: it is too much to work out.".to_string();
            return Some(Chart::new(title(metrics), Body::Sentence(why)));
        }
        let courses = metrics.courses_to_add.filter(|courses| *courses > 0)?;
        let title = if courses == 1 {
            "The degree leaves out 1 course that others in it need".to_string()
        } else {
            format!("The degree leaves out {courses} courses that others in it need")
        };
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
        let is_paths = has_choice_inside(facts, &of.id);
        let own = [of.every, of.some, of.no];
        for (sum, count) in counts.iter_mut().zip(own) {
            *sum += count;
        }
        row(of, own, labels, is_paths)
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
    let needs_more = metrics.courses_to_add > Some(0);
    let meaning = if needs_more {
        "An option works when what it needs is in the degree too, or is one of the extra courses \
         that every way needs: always, sometimes (it depends on what else is chosen, and which \
         extra course is taken) or never."
    } else {
        "An option works when what it needs is in the degree too: always, sometimes (it depends on \
         what else is chosen) or never. An extra course is one that no requirement offers, or that \
         the student has no room for."
    };
    chart.notes.insert(0, meaning.to_string());
    let legend = KINDS.iter().zip(counts);
    chart.legend = legend
        .map(|((name, fill), count)| LegendEntry::new(*fill, format!("{name}: {count}")))
        .collect();
    chart.numbers = lost(&options, labels);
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

/// How sure the counts are, and what every way lacks.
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
    if metrics.courses_to_add > Some(0) {
        notes.push(
            "A student may have an extra course already, from a placement test or, for a minor or \
             certificate, from their major. It can also be one that was left out when the degree \
             was entered."
                .to_string(),
        );
        notes.push(lacking(metrics, labels));
    }
    if metrics.effective_choice_cut {
        notes.push("Some of what follows is left out, as it would be too long.".to_string());
    }
    notes
}

/// What the extra courses of every way are for.
fn lacking(metrics: &DocumentMetrics, labels: &RequirementLabels) -> String {
    // Each course that no requirement offers, with those that need it.
    let mut needed: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut others = Vec::new();
    for aside in &metrics.needs_set_aside {
        if !aside.outside_degree {
            let sentence = aside.in_words();
            others.push(format!(
                "{}.",
                sentence.replace(" | ", " or ").replace(" & ", " and ")
            ));
            continue;
        }
        for need in &aside.needs {
            match needed.iter_mut().find(|(own, _)| own == need) {
                Some((_, by)) => by.push(&aside.of),
                None => needed.push((need, vec![&aside.of])),
            }
        }
    }
    let mut said: Vec<String> = needed
        .iter()
        .map(|(need, by)| format!("{}, for {}.", in_words(need), and(by)))
        .chain(others)
        .collect();
    let more = said.len().saturating_sub(MOST_NEEDS);
    said.truncate(MOST_NEEDS);
    if more > 0 {
        let verb = if more == 1 { "is" } else { "are" };
        said.push(format!("There {verb} {more} more of these."));
    }
    let mut parts = Vec::new();
    if !said.is_empty() {
        parts.push(format!(
            "Needed by what every student takes: {}",
            said.join(" ")
        ));
    }
    if !metrics.incomplete_requirements.is_empty() {
        let names = metrics.incomplete_requirements.iter();
        let names: Vec<&str> = names.map(|id| labels.label(id)).collect();
        parts.push(format!(
            "No option does without an extra course in: {}.",
            names.join("; ")
        ));
    }
    if parts.is_empty() {
        parts.push("Some requirements need courses that cannot be taken together.".to_string());
    }
    parts.join(" ")
}

/// `A`, `A and B`, `A, B and C`.
fn and(names: &[&str]) -> String {
    match names {
        [others @ .., last] if !others.is_empty() => format!("{} and {last}", others.join(", ")),
        names => names.concat(),
    }
}

/// Whether the options of a requirement are paths with something to choose inside, as there are
/// more ways to fill it than options.
fn has_choice_inside(facts: &Facts<'_>, id: &str) -> bool {
    let paths = facts.program.requirements.get(id);
    let paths = paths.filter(|req| req.req_type == RequirementType::OneOf);
    let choices = facts.metrics.by_requirement.as_ref();
    let choices = choices.map_or(&[][..], |by| &by.nominal_choice_by_requirement);
    let bits = choices.iter().find(|of| of.id == id).map(|of| of.bits);
    paths.zip(bits).is_some_and(|(req, bits)| {
        let paths = u32::try_from(req.options.iter().flatten().count()).unwrap_or(u32::MAX);
        bits.exp2() > f64::from(paths) + 0.5
    })
}

fn row(
    of: &UsableOptions,
    own: [usize; 3],
    labels: &RequirementLabels,
    is_paths: bool,
) -> LedgerRow {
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
        remark: if is_paths { WHOLE_PATHS } else { "" }.to_string(),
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
            vec![
                name.to_string(),
                written(&option.option),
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

/// What an option needs, and which `outside` courses would do that no requirement offers: one or
/// more of them.
fn outside_degree(needs: Option<String>, outside: &[String]) -> String {
    let all = outside.join(", ");
    let Some(needs) = needs else {
        return format!("{all}, outside the degree");
    };
    let words = || {
        let words = needs.split(|c: char| !c.is_alphanumeric());
        words.filter(|word| !matches!(*word, "" | "and" | "or"))
    };
    let is_outside = |word: &str| outside.iter().any(|course| course == word);
    if outside.is_empty() || words().all(is_outside) {
        format!("{needs}, outside the degree")
    } else if words().any(is_outside) {
        format!("{needs}. Outside the degree: {all}")
    } else if let [one] = outside {
        format!("{needs}, which in turn needs {one}, outside the degree")
    } else {
        format!("{needs}, which in turn needs one or more of {all}, outside the degree")
    }
}

/// An expression as a reader would write it: `(A & B) | C` is `(A and B) or C`.
fn in_words(expression: &str) -> String {
    fn joined(parts: &[PrereqExpr], word: &str) -> String {
        let parts = parts.iter().map(|part| match part {
            PrereqExpr::Course(course) => course.clone(),
            group => format!("({})", said(group)),
        });
        parts.collect::<Vec<_>>().join(word)
    }
    fn said(expression: &PrereqExpr) -> String {
        match expression {
            PrereqExpr::Course(course) => course.clone(),
            PrereqExpr::All(parts) => joined(parts, " and "),
            PrereqExpr::Any(parts) => joined(parts, " or "),
        }
    }
    parse_to_ast(expression).map_or_else(|| expression.to_string(), |read| said(&read))
}
