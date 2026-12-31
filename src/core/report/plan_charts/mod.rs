//! Charts of the HTML report about the plans that were analyzed.

/// Where the plans of a report come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOrigin<'a> {
    /// They were enumerated for it.
    Fresh,
    /// They were read from the database, which does not keep all there is to a plan.
    Stored {
        /// The version of the analyzer that made the run, where that is recorded.
        version: Option<&'a str>,
    },
}

mod blocking;
mod spread;

pub use blocking::chart as blocking;
pub use spread::chart as spread;
