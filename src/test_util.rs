//! Assertion helpers shared by the library's unit tests.

use std::fmt::Debug;

/// Asserts that `items` is empty, printing what it held if it was not.
///
/// A bare `assert!(v.is_empty())` reports only "assertion failed", which says
/// nothing about what was found; `clippy::assert_is_empty` rejects it for that
/// reason. This keeps each call site to one line and still shows the value.
#[track_caller]
pub fn assert_empty<T: Debug>(items: &[T]) {
    assert!(items.is_empty(), "expected nothing, got {items:?}");
}

#[cfg(test)]
mod tests {
    use super::assert_empty;

    /// An empty slice passes, whatever its element type.
    #[test]
    fn assert_empty_accepts_an_empty_slice() {
        assert_empty::<String>(&[]);
        assert_empty(&Vec::<(String, Vec<u8>)>::new());
    }

    /// A non-empty slice fails, and the message shows what it held.
    #[test]
    #[should_panic(expected = "expected nothing, got [\"stray\"]")]
    fn assert_empty_reports_what_it_found() {
        assert_empty(&["stray"]);
    }
}
