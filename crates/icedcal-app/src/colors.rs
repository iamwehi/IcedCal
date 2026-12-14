//! Calendar colours: one of the design's six, which every theme tunes, or any colour,
//! whose event fill is worked out for the theme in use.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::style::is_light;
use crate::theme::{CalColor, Palette, Rgba};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Named(CalColor),
    Rgb(Rgba),
}

/// The colours offered in the picker beyond the six named ones: Everforest's orange
/// and aqua, which have no calendar role in the design, and a few more.
pub const EXTRA: [&str; 6] = [
    "#e69875", "#83c092", "#7fa4e6", "#c49ae6", "#b5a07a", "#e6c34f",
];

impl Tint {
    pub const NAMED: [Tint; 6] = [
        Tint::Named(CalColor::Green),
        Tint::Named(CalColor::Blue),
        Tint::Named(CalColor::Purple),
        Tint::Named(CalColor::Red),
        Tint::Named(CalColor::Yellow),
        Tint::Named(CalColor::Grey),
    ];

    /// (fill, mark). A custom colour is the mark itself, and its fill is the colour
    /// mixed into the ground about as far as the design's own fills are.
    pub fn colors(self, p: &Palette) -> (Rgba, Rgba) {
        match self {
            Tint::Named(c) => p.cal(c),
            Tint::Rgb(c) => {
                let t = if is_light(p) { 0.13 } else { 0.18 };
                (mix(p.surface, c, t), Rgba { a: 1.0, ..c })
            }
        }
    }

    pub fn mark(self, p: &Palette) -> Rgba {
        self.colors(p).1
    }

    /// Grey fills sit too close to the ground, so the design outlines them.
    pub fn is_grey(self) -> bool {
        self == Tint::Named(CalColor::Grey)
    }

    pub fn parse(s: &str) -> Option<Tint> {
        let s = s.trim();
        Some(match s.to_ascii_lowercase().as_str() {
            "red" => Tint::Named(CalColor::Red),
            "yellow" => Tint::Named(CalColor::Yellow),
            "green" => Tint::Named(CalColor::Green),
            "blue" => Tint::Named(CalColor::Blue),
            "purple" => Tint::Named(CalColor::Purple),
            "grey" | "gray" => Tint::Named(CalColor::Grey),
            _ => Tint::Rgb(parse_hex(s)?),
        })
    }

    /// The name, or `#rrggbb`.
    pub fn label(self) -> String {
        match self {
            Tint::Named(c) => match c {
                CalColor::Red => "red",
                CalColor::Yellow => "yellow",
                CalColor::Green => "green",
                CalColor::Blue => "blue",
                CalColor::Purple => "purple",
                CalColor::Grey => "grey",
            }
            .to_string(),
            Tint::Rgb(c) => hex(c),
        }
    }

    /// For a calendar from a server: its colour, or `fallback` if it sent none.
    pub fn from_server(color: Option<&str>, fallback: Tint) -> Tint {
        color.and_then(parse_hex).map(Tint::Rgb).unwrap_or(fallback)
    }
}

impl fmt::Display for Tint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

impl Serialize for Tint {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.label())
    }
}

impl<'de> Deserialize<'de> for Tint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Tint, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Tint::parse(&s).unwrap_or(Tint::Named(CalColor::Grey)))
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` (the `#` may be left out).
pub fn parse_hex(s: &str) -> Option<Rgba> {
    let h = s.trim().trim_start_matches('#');
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    match h.len() {
        3 => {
            let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
            Some(Rgba::new(d(0)?, d(1)?, d(2)?, 1.0))
        }
        6 => Some(Rgba::new(byte(0)?, byte(2)?, byte(4)?, 1.0)),
        8 => Some(Rgba::new(
            byte(0)?,
            byte(2)?,
            byte(4)?,
            byte(6)? as f32 / 255.0,
        )),
        _ => None,
    }
}

pub fn hex(c: Rgba) -> String {
    if c.a >= 1.0 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            c.r,
            c.g,
            c.b,
            (c.a * 255.0).round() as u8
        )
    }
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgba::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b), 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    #[test]
    fn parses_names_and_hex() {
        assert_eq!(Tint::parse("Blue"), Some(Tint::Named(CalColor::Blue)));
        assert_eq!(
            Tint::parse("#E69875"),
            Some(Tint::Rgb(Rgba::new(230, 152, 117, 1.0)))
        );
        assert_eq!(
            Tint::parse("f80"),
            Some(Tint::Rgb(Rgba::new(255, 136, 0, 1.0)))
        );
        assert_eq!(Tint::parse("#12345"), None);
        assert_eq!(
            Tint::parse("#e6987580").map(|t| t.label()),
            Some("#e6987580".into())
        );
    }

    /// A custom colour's fill lands near the design's own: the named red, given as
    /// hex, gets a fill within a few steps of the tuned one in every theme.
    #[test]
    fn custom_fill_is_close_to_tuned() {
        for t in ThemeId::ALL {
            let p = t.palette();
            let (tuned, mark) = p.cal(CalColor::Red);
            let (fill, _) = Tint::Rgb(mark).colors(p);
            let d = |a: u8, b: u8| (a as i32 - b as i32).abs();
            let worst = d(fill.r, tuned.r)
                .max(d(fill.g, tuned.g))
                .max(d(fill.b, tuned.b));
            assert!(worst <= 16, "{t:?}: {fill:?} vs {tuned:?}");
        }
    }
}
