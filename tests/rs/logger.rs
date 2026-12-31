//! Integration tests for logger behavior.
//!
//! The logger was briefly a standalone crate (`8991591`) and is now the internal
//! `nu_analytics::logger` module; the macros are `#[macro_export]`ed at the crate root.

use nu_analytics::logger::{set_level, Level};
use nu_analytics::{debug, error, info, warn};

#[test]
fn logs_do_not_panic() {
    set_level(Level::Debug);
    info!("info integration");
    warn!("warn integration");
    error!("error integration");
    debug!("debug integration");
}
