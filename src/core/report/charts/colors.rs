//! The colors of the charts.

/// A color with a meaning. Neighbors in a bar can be told apart with the common forms of color
/// blindness. In "Choice and Credits" gray is what is required, and a hue is a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    /// Credits with nothing to choose.
    Fixed,
    /// Credits of a choice from a few.
    EitherOr,
    /// Credits chosen from a pool.
    Pool,
    /// Credits any course can fill.
    Open,
    /// What the major requires.
    MajorRequired,
    /// What a student chooses in the major. Also an option that works with every other choice.
    MajorElective,
    /// What is required outside the major.
    OtherRequired,
    /// What a student chooses outside the major. Also an option that works with some choices.
    OtherElective,
    /// Everything beside what a chart is about, required or chosen.
    AllElse,
    /// Delay, or the only series of a chart.
    Delay,
    /// Blocking.
    Blocking,
    /// The whole school, beside a field of it.
    School,
    /// Women.
    Women,
    /// Men.
    Men,
}

/// Text on a light and on a dark background.
const DARK_INK: &str = "#000000";
const LIGHT_INK: &str = "#ffffff";

impl Color {
    /// The color as CSS has it.
    #[must_use]
    pub const fn hex(self) -> &'static str {
        match self {
            Self::Fixed | Self::OtherRequired | Self::School => "#7d8791",
            Self::EitherOr => "#f2a600",
            Self::Pool | Self::Delay => "#257de0",
            Self::Open | Self::Men => "#00b894",
            Self::MajorRequired => "#3f4a54",
            Self::MajorElective => "#1b64be",
            Self::OtherElective => "#84b9f3",
            Self::AllElse => "#c3c9cf",
            Self::Blocking => "#f47230",
            Self::Women => "#6a4ce2",
        }
    }

    /// The text color that is easier to read on it.
    pub(super) fn ink(self) -> &'static str {
        let own = luminance(self.hex());
        let contrast = |ink: &str| {
            let ink = luminance(ink);
            (own.max(ink) + 0.05) / (own.min(ink) + 0.05)
        };
        if contrast(LIGHT_INK) >= contrast(DARK_INK) {
            LIGHT_INK
        } else {
            DARK_INK
        }
    }
}

/// How light a `#rrggbb` color is, from 0 to 1, as WCAG has it.
fn luminance(hex: &str) -> f64 {
    let channel = |at: usize| {
        let value = u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or_default();
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126f64.mul_add(
        channel(1),
        0.7152f64.mul_add(channel(3), 0.0722 * channel(5)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_a_color_can_be_read() {
        let all = [
            Color::Fixed,
            Color::EitherOr,
            Color::Pool,
            Color::Open,
            Color::MajorRequired,
            Color::MajorElective,
            Color::OtherElective,
            Color::Blocking,
            Color::Women,
        ];
        for color in all {
            let (own, ink) = (luminance(color.hex()), luminance(color.ink()));
            let contrast = (own.max(ink) + 0.05) / (own.min(ink) + 0.05);
            // WCAG asks for 4 to 1 or a little more of text that is large or bold.
            assert!(contrast >= 4.0, "{color:?}: {contrast:.2}");
        }
        assert_eq!(Color::MajorRequired.ink(), LIGHT_INK);
        assert_eq!(Color::EitherOr.ink(), DARK_INK);
    }
}
