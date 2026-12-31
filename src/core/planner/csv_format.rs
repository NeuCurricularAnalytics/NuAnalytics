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

/// Whether a spreadsheet takes `value` for a formula and not for text. One that has the mark of
/// text already is counted too, so that a name with that mark reads back with it.
fn is_formula(value: &str) -> bool {
    let value = value.trim_start_matches('\'');
    value.starts_with(['=', '+', '-', '@', '\t']) && value.trim().parse::<f64>().is_err()
}

/// A field as it was before [`quoted`] or [`field`] marked it as text.
pub fn unmarked(field: &str) -> &str {
    match field.strip_prefix('\'') {
        Some(text) if is_formula(text) => text,
        _ => field,
    }
}

/// `value` as a quoted CSV field. One that a spreadsheet would run as a formula gets the `'` that
/// makes it text: the names in a degree are not the user's own.
pub fn quoted(value: &str) -> String {
    let one_line = value.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let mark = if is_formula(&one_line) { "'" } else { "" };
    let one_line = format!("{mark}{one_line}");
    format!("\"{}\"", one_line.replace('"', "\"\""))
}

/// `value` as a CSV field, quoted only when it would otherwise be read back differently.
pub fn field(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) || is_formula(value) {
        quoted(value)
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spreadsheet runs a cell that starts with one of these. What is read back is the name.
    #[test]
    fn a_formula_is_written_as_text_and_read_back_as_it_was() {
        for name in [
            "'=1+1",
            "''@now",
            "=cmd|'/c calc'!A0",
            "+SUM(A1)",
            "-2+3",
            "@now",
            "=\"a\",b",
        ] {
            for written in [quoted(name), field(name)] {
                assert!(written.starts_with("\"'"), "{written}");
                let read = split_line(&written);
                assert_eq!(read.iter().map(|f| unmarked(f)).collect::<Vec<_>>(), [name]);
            }
        }
        for plain in ["-5", "+1.5", "CS 101", "'t Hooft", "", "a=b"] {
            assert_eq!(field(plain), plain);
            assert_eq!(unmarked(plain), plain);
        }
    }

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
                let read = split_line(&format!("1,{written},x"));
                assert_eq!(unmarked(&read[1]), value, "{written}");
            }
        }
        assert_eq!(field("plain"), "plain", "quoted only when it has to be");
        assert_eq!(field("two\r\nlines"), "\"two lines\"");
    }
}
