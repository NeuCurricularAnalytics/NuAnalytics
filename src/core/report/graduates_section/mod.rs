//! "Graduates" of the HTML report: who completes the program, compared with the whole school.
//!
//! Only with `--include-demographics`, since it needs the database and changes with every new
//! IPEDS year. The numbers are those of the completion demographics ([`Graduates`]).

mod field_and_school;
mod numbers;
mod parity;
mod uptake;
mod women;

use crate::core::models::degree::is_certificate_level;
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
    let mut charts: Vec<Chart> = field_and_school::chart(graduates).into_iter().collect();
    charts.push(women::chart(graduates));
    charts.extend(parity::chart(graduates));
    charts.push(uptake::chart(graduates));
    charts
}

/// The names of the two groups that every graduate is in one of.
const WOMEN: &str = "Women";
const MEN: &str = "Men";

/// A percentage, as text.
fn percent(share: f64) -> String {
    format!("{share:.1}%")
}

/// A number of people.
#[allow(clippy::cast_precision_loss)] // No school has so many graduates.
fn people(number: i64) -> String {
    charts::amount(number as f64)
}

/// A number of graduates.
fn graduates_in_words(number: i64) -> String {
    let unit = if number == 1 { "graduate" } else { "graduates" };
    format!("{} {unit}", people(number))
}

/// A group's name as it fits beside a chart. The table has all of it.
fn short(group: &str) -> String {
    group.replace("Islander", "Isl.")
}

impl Graduates {
    /// Whether so few graduates of `group` are expected in a year, at the school's rate, that what
    /// is found says little.
    #[allow(clippy::cast_precision_loss)] // The cutoff is a small number.
    fn is_small(&self, year: &GraduateYear, group: &GraduateGroup) -> bool {
        let expected = year.expected(group);
        expected.is_some_and(|expected| expected < self.small_n_cutoff as f64)
    }

    /// What a hollow point means, for a group with this name.
    fn weak_says(&self, group: &str) -> String {
        format!(
            "Fewer than {} {group} expected at the school's rate",
            self.small_n_cutoff
        )
    }

    /// The years from which on the program has another CIP, for a chart over years.
    fn breaks(&self) -> Vec<(i32, String)> {
        let changes = self.cip_changes.iter();
        changes
            .map(|change| (change.from_year, format!("CIP {}", change.to)))
            .collect()
    }

    /// What a change of CIP does to a chart over years. The code before it can be a guess, so
    /// this says how the years were counted, and not what the school did.
    fn about_breaks(&self) -> Option<String> {
        let changes = self.cip_changes.iter().map(|change| {
            format!(
                "from {} on under CIP {}, and before that under {}",
                change.from_year, change.to, change.from
            )
        });
        let changes: Vec<String> = changes.collect();
        (!changes.is_empty()).then(|| {
            format!(
                "The program is counted {}. The years on both sides can be of different \
                 programs, so no line joins them.",
                changes.join("; ")
            )
        })
    }

    /// Whether the field has so few graduates in `year` that one more or less changes much.
    const fn has_few(&self, year: &GraduateYear) -> bool {
        year.total < self.small_n_cutoff
    }
}

/// Who is counted.
fn about(graduates: &Graduates) -> Vec<String> {
    let Some(latest) = graduates.latest() else {
        return Vec::new();
    };
    let field = latest.cip_title.as_deref().unwrap_or("the field");
    let mut notes = vec![format!(
        "{}, {field} (CIP {}), {}, first majors. The school's graduates are those of the same \
         award level in every field. Source: IPEDS completions, whose year {} is the academic year \
         that ended in it.",
        graduates.school.name,
        latest.cip_code,
        award(graduates.award_level),
        latest.year
    )];
    notes.extend(graduates.remarks.iter().cloned());
    if !graduates.is_stored_program {
        notes.push(
            "The database has no such program at this school, so these are the graduates under the \
             CIP code and the award level that the degree's document gives."
                .to_string(),
        );
    } else if !latest.is_confirmed {
        notes.push(
            "The CIP code is not confirmed: it is the one the degree was written down with. If the \
             school files the program under another, these are the graduates of something else."
                .to_string(),
        );
    }
    let others = &graduates.shared_with;
    if !others.is_empty() {
        let unit = if others.len() == 1 {
            "program"
        } else {
            "programs"
        };
        let code = if graduates.cip_changes.is_empty() {
            "this code"
        } else {
            "one of these codes"
        };
        notes.push(format!(
            "IPEDS counts by CIP code and award level, so the numbers are of every program under \
             them. The database has {} other {unit} of this school under {code}: {}.",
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
        level if is_certificate_level(level) => {
            format!("certificates of award level {level}")
        }
        other => format!("award level {other}"),
    }
}

#[cfg(test)]
mod tests;
