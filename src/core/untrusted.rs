//! What to do with text and paths that someone else may have written: a degree document, a row of
//! a shared database, a folder that was sent.

use std::path::{Component, Path, PathBuf};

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

/// Write a result to `path`, making its folder, and never through a link: see [`refuse_link`].
///
/// # Errors
/// `path` is a link, or the folder or the file cannot be written.
pub fn write_result(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    refuse_link(path)?;
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, contents)
}

/// Whether two paths lead to one file, however they are written: `a.yaml` and `./a.yaml` do, and
/// `new/../a.yaml` does although there is no `new` yet, since [`write_result`] makes it.
#[must_use]
pub fn is_same_file(one: &Path, other: &Path) -> bool {
    one == other || matches!((destination(one), destination(other)), (Ok(a), Ok(b)) if a == b)
}

/// Where `path` leads once the folders on its way are made: links followed, and `..` taken from
/// the folder that is really there.
fn destination(path: &Path) -> std::io::Result<PathBuf> {
    let mut real = if path.is_relative() {
        std::env::current_dir()?.canonicalize()?
    } else {
        PathBuf::new()
    };
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                real.push(component);
                // What is not there yet is made as it is written.
                real = real.canonicalize().unwrap_or(real);
            }
        }
    }
    Ok(real)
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
            assert!(write_result(&link, "y").is_err(), "{target}");
        }
        assert_eq!(std::fs::read_to_string(&file).expect("reads"), "x");
        let nested = dir.path().join("new/folder/file");
        write_result(&nested, "z").expect("makes the folder");
        assert!(is_same_file(&nested, &dir.path().join("new/./folder/file")));
        assert!(!is_same_file(&nested, &file));
    }

    #[test]
    fn a_way_through_folders_that_are_not_there_leads_to_the_same_file() {
        let dir = tempfile::tempdir().expect("a folder");
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir(at("real")).expect("a folder");
        std::fs::write(at("a.yaml"), "x").expect("writes");
        for same in [
            "new/../a.yaml",
            "real/../a.yaml",
            "new/two/../../a.yaml",
            "./a.yaml",
        ] {
            assert!(is_same_file(&at("a.yaml"), &at(same)), "{same}");
        }
        for other in ["new/a.yaml", "real/a.yaml", "new/../b.yaml"] {
            assert!(!is_same_file(&at("a.yaml"), &at(other)), "{other}");
        }
        // `..` after a link is the folder of what it leads to.
        #[cfg(unix)]
        {
            std::fs::create_dir(at("real/deep")).expect("a folder");
            std::os::unix::fs::symlink(at("real/deep"), at("link")).expect("links");
            std::fs::write(at("real/a.yaml"), "y").expect("writes");
            assert!(is_same_file(&at("real/a.yaml"), &at("link/../a.yaml")));
            assert!(!is_same_file(&at("a.yaml"), &at("link/../a.yaml")));
        }
    }
}
