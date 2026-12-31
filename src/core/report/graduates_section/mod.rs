//! "Graduates" of the HTML report: who completes the program, compared with the whole school.
//!
//! Only with `--include-demographics`, since it needs the database and changes with every new
//! IPEDS year. The numbers are those of the completion demographics ([`Graduates`]).

mod field_and_school;
mod numbers;

use crate::core::report::charts::{self, Chart};
pub use numbers::{
    CipChange, GraduateGroup, GraduateYear, Graduates, GraduatesAnswer, SchoolFound,
};

/// The section, or why it has nothing to show.
#[must_use]
pub fn render(answer: &GraduatesAnswer) -> String {
    match answer {
        GraduatesAnswer::Unknown(why) => {
            charts::section("Graduates", std::slice::from_ref(why), &[])
        }
        GraduatesAnswer::Known(graduates) => {
            charts::section("Graduates", &about(graduates), &charts_of(graduates))
        }
    }
}

/// The charts of the section, in order.
fn charts_of(graduates: &Graduates) -> Vec<Chart> {
    field_and_school::chart(graduates).into_iter().collect()
}

/// Who is counted.
fn about(graduates: &Graduates) -> Vec<String> {
    let Some(latest) = graduates.latest() else {
        return Vec::new();
    };
    let field = latest.cip_title.as_deref().unwrap_or("the field");
    let mut notes = vec![format!(
        "{}, {field} (CIP {}), {}, first majors. Source: IPEDS completions, whose year {} is the \
         academic year that ended in it.",
        graduates.school.name,
        latest.cip_code,
        award(graduates.award_level),
        latest.year
    )];
    if !graduates.is_stored_program {
        notes.push(
            "The database has no such program at this school, so these are the graduates under the \
             CIP code and the award level that the degree's document gives."
                .to_string(),
        );
    } else if !latest.is_confirmed {
        notes.push(
            "The CIP code is the one stored with the program and is not confirmed. If the school \
             files the program under another, these are the graduates of something else."
                .to_string(),
        );
    }
    let others = &graduates.shared_with;
    if !others.is_empty() {
        let (unit, verb) = if others.len() == 1 {
            ("program", "is")
        } else {
            ("programs", "are")
        };
        notes.push(format!(
            "IPEDS counts by CIP code and award level, so {} other {unit} of this school {verb} in \
             the same numbers: {}.",
            others.len(),
            others.join("; ")
        ));
    }
    notes
}

/// What an award level is called.
fn award(level: i32) -> String {
    match level {
        3 => "associate's degrees".to_string(),
        5 => "bachelor's degrees".to_string(),
        7 => "master's degrees".to_string(),
        17..=19 => "doctoral degrees".to_string(),
        other => format!("award level {other}"),
    }
}

#[cfg(test)]
mod tests;
