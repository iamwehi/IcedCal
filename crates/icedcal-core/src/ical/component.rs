//! Lossless iCalendar (RFC 5545) content-line model.
//!
//! Everything is kept as parsed: unknown properties, parameters, X- extensions and
//! sub-components survive a parse/serialize round trip. Values are stored raw (still
//! escaped), typed access lives in [`super::value`] and [`crate::model`].

use std::fmt::Write as _;

use super::ParseError;

/// A property parameter such as `TZID=Europe/Berlin` or `MEMBER="a","b"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// Upper-cased parameter name.
    pub name: String,
    /// Decoded values (quotes removed, RFC 6868 caret escapes resolved).
    pub values: Vec<String>,
}

/// One content line: `NAME;PARAM=VALUE:value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// Upper-cased property name.
    pub name: String,
    pub params: Vec<Param>,
    /// The raw value, still escaped as in the file.
    pub value: String,
}

impl Property {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into().to_ascii_uppercase(),
            params: Vec::new(),
            value: value.into(),
        }
    }

    /// A property whose value is TEXT, escaped for you.
    pub fn text(name: impl Into<String>, text: &str) -> Self {
        Self::new(name, escape_text(text))
    }

    pub fn with_param(mut self, name: &str, value: impl Into<String>) -> Self {
        self.set_param(name, value);
        self
    }

    /// The first value of a parameter.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .and_then(|p| p.values.first())
            .map(String::as_str)
    }

    pub fn set_param(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self
            .params
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(name))
        {
            Some(p) => p.values = vec![value],
            None => self.params.push(Param {
                name: name.to_ascii_uppercase(),
                values: vec![value],
            }),
        }
    }

    pub fn remove_param(&mut self, name: &str) {
        self.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
    }

    /// The value decoded as TEXT.
    pub fn text_value(&self) -> String {
        unescape_text(&self.value)
    }

    /// The value split on unescaped commas, each decoded as TEXT (CATEGORIES, RESOURCES).
    pub fn text_list(&self) -> Vec<String> {
        split_unescaped(&self.value, ',')
            .into_iter()
            .map(unescape_text)
            .collect()
    }

    fn write_to(&self, out: &mut String) {
        let mut line = String::with_capacity(self.name.len() + self.value.len() + 16);
        line.push_str(&self.name);
        for p in &self.params {
            line.push(';');
            line.push_str(&p.name);
            line.push('=');
            for (i, v) in p.values.iter().enumerate() {
                if i > 0 {
                    line.push(',');
                }
                write_param_value(&mut line, v);
            }
        }
        line.push(':');
        line.push_str(&self.value);
        fold_into(out, &line);
    }
}

/// A component (`BEGIN:X` … `END:X`) with its properties and sub-components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    /// Upper-cased component name, e.g. `VEVENT`.
    pub name: String,
    pub properties: Vec<Property>,
    pub components: Vec<Component>,
}

impl Component {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into().to_ascii_uppercase(),
            properties: Vec::new(),
            components: Vec::new(),
        }
    }

    /// Parse every top-level component in an iCalendar stream.
    pub fn parse_all(input: &str) -> Result<Vec<Component>, ParseError> {
        parse_components(input)
    }

    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub fn property_mut(&mut self, name: &str) -> Option<&mut Property> {
        self.properties
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub fn properties_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Property> {
        self.properties
            .iter()
            .filter(move |p| p.name.eq_ignore_ascii_case(name))
    }

    /// Replace every property of this name with `prop`, keeping the position of the
    /// first one so diffs stay small.
    pub fn set_property(&mut self, prop: Property) {
        match self
            .properties
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(&prop.name))
        {
            Some(pos) => {
                self.properties[pos] = prop;
                let name = self.properties[pos].name.clone();
                let mut i = 0;
                self.properties.retain(|p| {
                    i += 1;
                    i - 1 == pos || !p.name.eq_ignore_ascii_case(&name)
                });
            }
            None => self.properties.push(prop),
        }
    }

    pub fn add_property(&mut self, prop: Property) {
        self.properties.push(prop);
    }

    pub fn remove_properties(&mut self, name: &str) {
        self.properties
            .retain(|p| !p.name.eq_ignore_ascii_case(name));
    }

    /// Decoded TEXT value of the first property of this name.
    pub fn text(&self, name: &str) -> Option<String> {
        self.property(name).map(Property::text_value)
    }

    /// Set (or with `None`, remove) a TEXT property.
    pub fn set_text(&mut self, name: &str, value: Option<&str>) {
        match value {
            Some(v) => {
                // Keep parameters such as LANGUAGE if the property already exists.
                let mut prop = self
                    .property(name)
                    .cloned()
                    .unwrap_or_else(|| Property::new(name, ""));
                prop.value = escape_text(v);
                self.set_property(prop);
            }
            None => self.remove_properties(name),
        }
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Component> {
        self.components
            .iter()
            .filter(move |c| c.name.eq_ignore_ascii_case(name))
    }

    /// Serialize with CRLF line endings and 75-octet folding.
    pub fn to_ics(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    pub fn write_to(&self, out: &mut String) {
        let _ = write!(out, "BEGIN:{}\r\n", self.name);
        for p in &self.properties {
            p.write_to(out);
        }
        for c in &self.components {
            c.write_to(out);
        }
        let _ = write!(out, "END:{}\r\n", self.name);
    }
}

// ---------------------------------------------------------------------------
// Parsing

fn parse_components(input: &str) -> Result<Vec<Component>, ParseError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut stack: Vec<Component> = Vec::new();
    let mut out = Vec::new();

    for (line_no, line) in unfold(input) {
        if line.trim().is_empty() {
            continue;
        }
        let prop = parse_content_line(&line).map_err(|msg| ParseError { line: line_no, msg })?;
        match prop.name.as_str() {
            "BEGIN" => stack.push(Component::new(prop.value.trim())),
            "END" => {
                let name = prop.value.trim().to_ascii_uppercase();
                let comp = stack.pop().ok_or_else(|| ParseError {
                    line: line_no,
                    msg: format!("END:{name} without BEGIN"),
                })?;
                if comp.name != name {
                    return Err(ParseError {
                        line: line_no,
                        msg: format!("END:{name} does not close BEGIN:{}", comp.name),
                    });
                }
                match stack.last_mut() {
                    Some(parent) => parent.components.push(comp),
                    None => out.push(comp),
                }
            }
            _ => match stack.last_mut() {
                Some(c) => c.properties.push(prop),
                None => {
                    return Err(ParseError {
                        line: line_no,
                        msg: format!("property {} outside of a component", prop.name),
                    });
                }
            },
        }
    }
    if let Some(c) = stack.last() {
        return Err(ParseError {
            line: 0,
            msg: format!("BEGIN:{} is never closed", c.name),
        });
    }
    Ok(out)
}

/// Undo line folding. Yields (1-based line number of the logical line, content).
/// Accepts both CRLF and bare LF.
fn unfold(input: &str) -> Vec<(usize, String)> {
    let mut lines: Vec<(usize, String)> = Vec::new();
    for (i, raw) in input.split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = raw.strip_prefix([' ', '\t'])
            && let Some((_, last)) = lines.last_mut()
        {
            last.push_str(rest);
            continue;
        }
        lines.push((i + 1, raw.to_string()));
    }
    lines
}

fn parse_content_line(line: &str) -> Result<Property, String> {
    let bytes = line.as_bytes();
    let name_end = line
        .find([';', ':'])
        .ok_or_else(|| format!("missing ':' in line {line:?}"))?;
    let name = line[..name_end].trim().to_ascii_uppercase();
    if name.is_empty() {
        return Err("empty property name".into());
    }
    let mut params = Vec::new();
    let mut pos = name_end;

    while bytes[pos] == b';' {
        pos += 1;
        let eq = line[pos..].find(['=', ';', ':']).map(|i| i + pos);
        let Some(eq) = eq else {
            return Err("unterminated parameter".into());
        };
        let pname = line[pos..eq].trim().to_ascii_uppercase();
        if bytes[eq] != b'=' {
            // Valueless parameter (vCard 2.1 style); keep it with no values.
            params.push(Param {
                name: pname,
                values: Vec::new(),
            });
            pos = eq;
            continue;
        }
        pos = eq + 1;
        let mut values = Vec::new();
        loop {
            let (value, next) = if bytes.get(pos) == Some(&b'"') {
                let close = line[pos + 1..]
                    .find('"')
                    .ok_or("unterminated quoted parameter value")?
                    + pos
                    + 1;
                (&line[pos + 1..close], close + 1)
            } else {
                let end = line[pos..]
                    .find([',', ';', ':'])
                    .map(|i| i + pos)
                    .ok_or("unterminated parameter value")?;
                (&line[pos..end], end)
            };
            values.push(decode_param_value(value));
            pos = next;
            match bytes.get(pos) {
                Some(b',') => pos += 1,
                Some(b';') | Some(b':') => break,
                _ => return Err("malformed parameter list".into()),
            }
        }
        params.push(Param {
            name: pname,
            values,
        });
    }
    if bytes.get(pos) != Some(&b':') {
        return Err("missing ':' before value".into());
    }
    Ok(Property {
        name,
        params,
        value: line[pos + 1..].to_string(),
    })
}

/// RFC 6868 caret decoding.
fn decode_param_value(v: &str) -> String {
    if !v.contains('^') {
        return v.to_string();
    }
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' {
            match chars.peek() {
                Some('n') => {
                    out.push('\n');
                    chars.next();
                }
                Some('^') => {
                    out.push('^');
                    chars.next();
                }
                Some('\'') => {
                    out.push('"');
                    chars.next();
                }
                _ => out.push('^'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn write_param_value(out: &mut String, v: &str) {
    let needs_quotes = v.contains([':', ';', ',']);
    if needs_quotes {
        out.push('"');
    }
    for c in v.chars() {
        match c {
            '^' => out.push_str("^^"),
            '\n' => out.push_str("^n"),
            '"' => out.push_str("^'"),
            '\r' => {}
            c => out.push(c),
        }
    }
    if needs_quotes {
        out.push('"');
    }
}

/// Write `line` folded at 75 octets (never splitting a UTF-8 character), plus CRLF.
fn fold_into(out: &mut String, line: &str) {
    const MAX: usize = 75;
    let mut rest = line;
    let mut limit = MAX;
    loop {
        if rest.len() <= limit {
            out.push_str(rest);
            out.push_str("\r\n");
            return;
        }
        let mut cut = limit;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push_str(&rest[..cut]);
        out.push_str("\r\n ");
        rest = &rest[cut..];
        limit = MAX - 1; // the leading space counts
    }
}

// ---------------------------------------------------------------------------
// TEXT escaping

pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Split on `sep` where it is not preceded by a backslash escape.
pub fn split_unescaped(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == sep {
            parts.push(&s[start..i]);
            start = i + c.len_utf8();
        }
    }
    parts.push(&s[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nUID:abc@example.com\r\nDTSTART;TZID=Europe/Berlin:20260105T090000\r\nSUMMARY;LANGUAGE=en:Stand-up\\, daily\r\nDESCRIPTION:Line one\\nLine two with a long text that will need to be fol\r\n ded because it is longer than seventy-five octets\r\nATTENDEE;CN=\"Doe, Jane\";ROLE=REQ-PARTICIPANT:mailto:jane@example.com\r\nX-CUSTOM;X-PARAM=a,b:keep me\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn parses_nested_components_and_params() {
        let comps = Component::parse_all(SAMPLE).unwrap();
        assert_eq!(comps.len(), 1);
        let cal = &comps[0];
        let ev = cal.children_named("VEVENT").next().unwrap();
        assert_eq!(ev.text("SUMMARY").unwrap(), "Stand-up, daily");
        assert_eq!(
            ev.property("SUMMARY").unwrap().param("LANGUAGE"),
            Some("en")
        );
        assert!(ev.text("DESCRIPTION").unwrap().contains("folded because"));
        let att = ev.property("ATTENDEE").unwrap();
        assert_eq!(att.param("CN"), Some("Doe, Jane"));
        assert_eq!(att.value, "mailto:jane@example.com");
        let x = ev.property("X-CUSTOM").unwrap();
        assert_eq!(x.params[0].values, vec!["a", "b"]);
        assert_eq!(ev.components[0].name, "VALARM");
    }

    #[test]
    fn round_trip_is_lossless() {
        let comps = Component::parse_all(SAMPLE).unwrap();
        let out = comps[0].to_ics();
        let again = Component::parse_all(&out).unwrap();
        assert_eq!(comps, again);
        for line in out.split("\r\n") {
            assert!(line.len() <= 75, "line too long: {line}");
        }
    }

    #[test]
    fn folding_respects_utf8_boundaries() {
        let mut c = Component::new("VEVENT");
        let text = "ü".repeat(100);
        c.set_text("SUMMARY", Some(&text));
        let out = c.to_ics();
        let parsed = Component::parse_all(&out).unwrap();
        assert_eq!(parsed[0].text("SUMMARY").unwrap(), text);
    }

    #[test]
    fn lenient_with_lf_and_lowercase() {
        let input = "begin:vcalendar\nversion:2.0\nbegin:vtodo\nuid:1\nsummary:hi\nend:vtodo\nend:vcalendar\n";
        let comps = Component::parse_all(input).unwrap();
        assert_eq!(comps[0].components[0].name, "VTODO");
        assert_eq!(comps[0].components[0].text("SUMMARY").unwrap(), "hi");
    }

    #[test]
    fn caret_encoding_round_trip() {
        let p = Property::new("X-A", "v").with_param("X-NOTE", "say \"hi\"\nnow");
        let mut c = Component::new("X");
        c.add_property(p.clone());
        let parsed = Component::parse_all(&c.to_ics()).unwrap();
        assert_eq!(parsed[0].properties[0], p);
    }

    #[test]
    fn set_text_keeps_params_and_dedups() {
        let mut c = Component::parse_all(SAMPLE)
            .unwrap()
            .remove(0)
            .components
            .remove(0);
        c.add_property(Property::text("SUMMARY", "dup"));
        c.set_text("SUMMARY", Some("New; title"));
        let all: Vec<_> = c.properties_named("SUMMARY").collect();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].param("LANGUAGE"), Some("en"));
        assert_eq!(all[0].value, "New\\; title");
    }

    #[test]
    fn errors_on_mismatched_end() {
        let err = Component::parse_all("BEGIN:A\r\nEND:B\r\n").unwrap_err();
        assert_eq!(err.line, 2);
    }
}
