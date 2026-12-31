//! Splitting and quoting the lines of a curriculum CSV.
//!
//! The planner reads the plan CSVs `degree analyze` writes, so the reader and every writer
//! have to agree on what a comma inside a field looks like. A file is read one line at a
//! time, so a field never holds a line break.

/// Split a CSV line at its commas, except those inside a quoted field, and take the quotes
/// off (`"Say ""hi"", then"` is `Say "hi", then`).
///
/// A quote only opens a field; one further in is text (`5" disk`). A line whose quotes do
/// not close is split at every comma instead, and the stray quotes dropped: read as one
/// long field, it would lose its remaining columns.
pub fn split_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if clean(&field).is_empty() => {
                field.clear();
                quoted = true;
            }
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    if quoted {
        return line
            .split(',')
            .map(|field| clean(field).trim_matches('"').to_string())
            .collect();
    }
    fields.push(field);
    fields
}

/// `field` without surrounding whitespace or the invisible marks spreadsheets leave (a byte
/// order mark, a zero-width space).
pub fn clean(field: &str) -> &str {
    field.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\u{200b}')
}

/// `value` as a quoted CSV field.
pub fn quoted(value: &str) -> String {
    let one_line = value.replace("\r\n", " ").replace(['\r', '\n'], " ");
    format!("\"{}\"", one_line.replace('"', "\"\""))
}

/// `value` as a CSV field, quoted only when it would otherwise be read back differently.
pub fn field(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) {
        quoted(value)
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_line_keeps_a_quoted_comma_in_its_field() {
        for (line, fields) in [
            (
                r#"1,"Mind, Brain","PSY",,3"#,
                &["1", "Mind, Brain", "PSY", "", "3"][..],
            ),
            (
                r#"1, "Say ""hi"", then" ,x"#,
                &["1", r#"Say "hi", then "#, "x"],
            ),
            (r#"5" disk, 3" disk"#, &[r#"5" disk"#, r#" 3" disk"#]),
            ("", &[""]),
            ("a,", &["a", ""]),
            // Never closed
            (r#"1,"Intro,CS,101"#, &["1", "Intro", "CS", "101"]),
        ] {
            assert_eq!(split_line(line), fields, "{line}");
        }
    }

    /// Whatever is written reads back, on one line.
    #[test]
    fn test_a_written_field_reads_back() {
        for value in [
            "plain",
            "Mind, Brain",
            r#"The "C" Language"#,
            "",
            "=1+1",
            "-3",
        ] {
            for written in [field(value), quoted(value)] {
                assert_eq!(split_line(&format!("1,{written},x"))[1], value, "{written}");
            }
        }
        assert_eq!(field("plain"), "plain", "quoted only when it has to be");
        assert_eq!(field("two\r\nlines"), "\"two lines\"");
    }
}
