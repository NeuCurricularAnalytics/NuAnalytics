//! The numbers the section shows. `core::query::graduates` fills them from the database.

use serde::{Deserialize, Serialize};

/// A school of the IPEDS list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchoolFound {
    /// Its IPEDS code.
    pub unitid: i32,
    /// Its name there.
    pub name: String,
}

/// What a report says of a degree's graduates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GraduatesAnswer {
    /// There are some.
    Known(Graduates),
    /// Why there are none to show, as a sentence.
    Unknown(String),
}

/// The graduates of a degree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graduates {
    /// The school they are counted at.
    pub school: SchoolFound,
    /// Whether they were counted for the program in the database. Otherwise the CIP and the
    /// award level are those of the degree's document.
    pub is_stored_program: bool,
    /// The IPEDS award level, 5 for a bachelor's degree.
    pub award_level: i32,
    /// Every year on file, oldest first, those without graduates included.
    pub years: Vec<GraduateYear>,
    /// Where the program was filed under another CIP than the year before.
    pub cip_changes: Vec<CipChange>,
    /// The names of the school's other programs that the database has under the same code.
    pub shared_with: Vec<String>,
    /// What else there is to know of who is counted, as sentences.
    #[serde(default)]
    pub remarks: Vec<String>,
    /// The groups that the group `URM` adds up.
    pub urm_groups: Vec<String>,
    /// Where fewer than this many graduates are expected, a ratio says little.
    pub small_n_cutoff: i64,
}

/// One year's graduates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraduateYear {
    /// The IPEDS year, in which the academic year ends.
    pub year: i32,
    /// The CIP they are counted under.
    pub cip_code: String,
    /// What that is called.
    pub cip_title: Option<String>,
    /// Whether the CIP is known to be the program's, and not a guess.
    pub is_confirmed: bool,
    /// How many there are.
    pub total: i64,
    /// How many graduates the school has in all fields at this award level.
    pub school_total: i64,
    /// Women and men, then the races and ethnicities, then the pooled `URM`.
    pub groups: Vec<GraduateGroup>,
}

/// A group among a year's graduates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraduateGroup {
    /// Its name.
    pub group: String,
    /// How many graduates of the field it has.
    pub count: i64,
    /// Its share of them, in percent.
    pub share: f64,
    /// Its share of all graduates of the school, in percent.
    pub school_share: Option<f64>,
    /// How many graduates of the school it has.
    pub school_count: Option<i64>,
    /// The one share over the other.
    pub ratio: Option<f64>,
    /// The part of its graduates that chose the field, in percent.
    pub uptake: Option<f64>,
    /// For women and men: 50 where they are as common in the field as in the school.
    pub normalized: Option<f64>,
    /// Whether it adds up other groups.
    pub is_pooled: bool,
}

/// A year in which the program was filed under another CIP than before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CipChange {
    /// The first year under the new one.
    pub from_year: i32,
    /// The old one.
    pub from: String,
    /// The new one.
    pub to: String,
}

impl GraduateYear {
    /// The group with this name.
    #[must_use]
    pub fn group(&self, name: &str) -> Option<&GraduateGroup> {
        self.groups.iter().find(|group| group.group == name)
    }

    /// The rate at which men choose the field over that of women. `None` when no woman did, or
    /// when the school has no men.
    #[must_use]
    pub fn uptake_men_over_women(&self) -> Option<f64> {
        let uptake = |name: &str| self.group(name)?.uptake;
        let women = uptake("Women").filter(|rate| *rate > 0.0)?;
        Some(uptake("Men")? / women)
    }

    /// How many of the graduates would be of `group` at the school's rate.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // No school has so many graduates.
    pub fn expected(&self, group: &GraduateGroup) -> Option<f64> {
        let of_school = group.school_count? as f64;
        (self.school_total > 0).then(|| self.total as f64 * of_school / self.school_total as f64)
    }
}

impl Graduates {
    /// The newest year with graduates.
    #[must_use]
    pub fn latest(&self) -> Option<&GraduateYear> {
        self.years.iter().rev().find(|year| year.total > 0)
    }
}
