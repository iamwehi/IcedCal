//! iCalendar (RFC 5545) parsing, serialization and typed values.

mod component;
mod tz;
mod value;

pub use component::{Component, Param, Property, escape_text, split_unescaped, unescape_text};
pub use tz::{resolve_tzid, vtimezone};
pub use value::{IcalDuration, IcalTime, InvalidTime, RecurRule, localize};

/// A syntax error in iCalendar data.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("iCalendar syntax error at line {line}: {msg}")]
pub struct ParseError {
    /// 1-based line number, 0 when the error concerns the end of input.
    pub line: usize,
    pub msg: String,
}
