//! Putting values into HTML.
//!
//! A degree can come from anyone who can write to the shared database, and its names and
//! course ids go into reports that are opened in a browser. Every value goes through
//! [`escape_html`] on its way into markup, and through [`script_json`] on its way into a
//! `<script>`.

use serde::Serialize;

/// Escape `s` for use in HTML text or a quoted attribute, or in XML.
///
/// `pub` rather than `pub(crate)` so the binary crate can reach it: the OAuth callback
/// page in `cli::commands::db` renders provider-supplied text and must escape it.
#[must_use]
pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// `value` as JSON that can stand inside a `<script>`.
///
/// The browser looks for `</script>` before it reads any JavaScript, inside a string
/// literal too, so every `<` is written as an escape.
pub(super) fn script_json<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".to_string())
        .replace('<', "\\u003c")
}

/// `template` with each `{{name}}` replaced by its value; a name not in `values` stays.
///
/// One pass, so a placeholder written inside a value is text. Replacing them one after
/// another expanded it, and what one place escapes for is not what another needs.
pub(super) fn fill_template(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once("{{") {
        out.push_str(before);
        let filled = after.split_once("}}").and_then(|(name, tail)| {
            let (_, value) = values.iter().find(|(known, _)| *known == name)?;
            Some((value, tail))
        });
        if let Some((value, tail)) = filled {
            out.push_str(value);
            rest = tail;
        } else {
            out.push_str("{{");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// What someone who can write a degree might call it, for tests of whole reports.
#[cfg(test)]
pub(super) const HOSTILE: &str = "</script><img src=x onerror=1>";

/// Assert that nothing in `html` lets [`HOSTILE`] be read as markup.
#[cfg(test)]
#[track_caller]
pub(super) fn assert_hostile_is_escaped(html: &str) {
    assert!(html.contains("&lt;/script&gt;&lt;img"), "not in the report");
    let read_as_markup = html
        .split_once("<img")
        .and_then(|(before, _)| before.lines().last());
    assert_eq!(read_as_markup, None, "unescaped after this");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_html_covers_text_and_both_kinds_of_attribute() {
        assert_eq!(escape_html("plain"), "plain");
        assert_eq!(
            escape_html(r#"<a href="x" title='y'>&</a>"#),
            "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;"
        );
    }

    #[test]
    fn test_script_json_cannot_close_the_script() {
        let json = script_json(&["</script><!--"]);
        assert_eq!(json, r#"["\u003c/script>\u003c!--"]"#);
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&json).expect("still JSON"),
            ["</script><!--"]
        );
    }

    #[test]
    fn test_fill_template_leaves_a_placeholder_inside_a_value_alone() {
        let values = [("a", "{{b}}".to_string()), ("b", "B".to_string())];
        assert_eq!(
            fill_template("{{a}} {{b}} {{c}} {{", &values),
            "{{b}} B {{c}} {{"
        );
    }
}
