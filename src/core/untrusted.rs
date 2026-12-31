//! What to do with text and paths that someone else may have written: a degree document, a row of
//! a shared database, a folder that was sent.

use std::path::Path;

/// Whether `c` steers what shows it and is no text itself.
///
/// That is a control character, which can move the cursor of a terminal, or a mark that turns the
/// direction of the text after it, which can make a name read as another.
#[must_use]
pub const fn is_steering(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Refuse to write a file through a link. A folder that someone else made can have a link where
/// a result goes, to any file of the user.
///
/// # Errors
/// `path` is a link.
pub fn refuse_link(path: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|file| file.is_symlink()) {
        return Err(std::io::Error::other(format!(
            "{} is a link, and results are not written through one. Remove it, or give another folder",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_steers_is_replaced() {
        let steering = "\u{1b}\u{7}\r\u{9b}\u{202e}\u{2066}\u{200f}";
        assert!(steering.chars().all(is_steering));
        assert!(!"Mānoa Hawaiʻi é 学 – ’ \u{200d}".chars().any(is_steering));
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_refused_whether_it_leads_anywhere_or_not() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("file");
        assert!(refuse_link(&file).is_ok(), "nothing is there yet");
        std::fs::write(&file, "x").expect("writes");
        assert!(refuse_link(&file).is_ok());
        for target in ["file", "nowhere"] {
            let link = dir.path().join(format!("to-{target}"));
            std::os::unix::fs::symlink(dir.path().join(target), &link).expect("links");
            assert!(refuse_link(&link).is_err(), "{target}");
        }
    }
}
