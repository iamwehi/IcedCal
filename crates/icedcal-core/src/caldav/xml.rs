//! Just enough XML for WebDAV: a namespace-aware element tree, multistatus parsing,
//! and escaping for request bodies.

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

pub const DAV: &str = "DAV:";
pub const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
pub const CALSERVER: &str = "http://calendarserver.org/ns/";
pub const APPLE_ICAL: &str = "http://apple.com/ns/ical/";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    pub ns: String,
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// Concatenated character data directly inside this element.
    pub text: String,
}

impl Element {
    pub fn is(&self, ns: &str, name: &str) -> bool {
        self.ns == ns && self.name == name
    }

    pub fn child(&self, ns: &str, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.is(ns, name))
    }

    pub fn children<'a>(&'a self, ns: &'a str, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.is(ns, name))
    }

    /// Depth-first search for the first descendant with this name.
    pub fn find(&self, ns: &str, name: &str) -> Option<&Element> {
        for c in &self.children {
            if c.is(ns, name) {
                return Some(c);
            }
            if let Some(f) = c.find(ns, name) {
                return Some(f);
            }
        }
        None
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Text content, trimmed. `None` if empty.
    pub fn text_trimmed(&self) -> Option<&str> {
        let t = self.text.trim();
        (!t.is_empty()).then_some(t)
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("malformed XML: {0}")]
pub struct XmlError(pub String);

pub fn parse(input: &str) -> Result<Element, XmlError> {
    let mut reader = NsReader::from_str(input);
    let mut stack: Vec<Element> = Vec::new();
    let err = |e: &dyn std::fmt::Display| XmlError(e.to_string());

    loop {
        let (res, event) = reader.read_resolved_event().map_err(|e| err(&e))?;
        let ns = match res {
            ResolveResult::Bound(ns) => ns.as_ref().to_string(),
            _ => String::new(),
        };
        let (start, empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = start {
            let mut el = Element {
                ns,
                name: e.local_name().as_ref().to_string(),
                ..Default::default()
            };
            for a in e.attributes().flatten() {
                let key = a.key.local_name().as_ref().to_string();
                let val = a
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_default();
                el.attrs.push((key, val));
            }
            stack.push(el);
            if !empty {
                continue;
            }
        }
        match event {
            Event::Start(_) => unreachable!(),
            Event::Empty(_) | Event::End(_) => {
                let el = stack
                    .pop()
                    .ok_or_else(|| XmlError("unbalanced end tag".into()))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => return Ok(el),
                }
            }
            Event::Text(t) => {
                if let Some(el) = stack.last_mut() {
                    el.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(el) = stack.last_mut() {
                    el.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(el) = stack.last_mut() {
                    if let Some(c) = r.resolve_char_ref().map_err(|e| err(&e))? {
                        el.text.push(c);
                    } else {
                        let name = r.xml10_content();
                        el.text.push_str(match name.as_ref() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            other => return Err(XmlError(format!("unknown entity &{other};"))),
                        });
                    }
                }
            }
            Event::Eof => return Err(XmlError("unexpected end of document".into())),
            _ => {}
        }
    }
}

/// Escape text for inclusion in an XML body.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// One `<d:response>` of a multistatus.
#[derive(Clone, Debug)]
pub struct Response {
    pub href: String,
    /// Response-level status (used for deleted members in sync reports).
    pub status: Option<u16>,
    /// `(status, <d:prop>)` pairs.
    pub propstats: Vec<(u16, Element)>,
}

impl Response {
    /// A property from a 2xx propstat.
    pub fn prop(&self, ns: &str, name: &str) -> Option<&Element> {
        self.propstats
            .iter()
            .filter(|(s, _)| (200..300).contains(s))
            .find_map(|(_, p)| p.child(ns, name))
    }

    pub fn prop_text(&self, ns: &str, name: &str) -> Option<String> {
        self.prop(ns, name)
            .and_then(Element::text_trimmed)
            .map(str::to_string)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Multistatus {
    pub responses: Vec<Response>,
    pub sync_token: Option<String>,
}

pub fn parse_multistatus(body: &str) -> Result<Multistatus, XmlError> {
    let root = parse(body)?;
    if !root.is(DAV, "multistatus") {
        return Err(XmlError(format!("expected multistatus, got {}", root.name)));
    }
    let mut ms = Multistatus {
        sync_token: root
            .child(DAV, "sync-token")
            .and_then(Element::text_trimmed)
            .map(str::to_string),
        ..Default::default()
    };
    for r in root.children(DAV, "response") {
        let Some(href) = r.child(DAV, "href").and_then(Element::text_trimmed) else {
            continue;
        };
        let status = r
            .child(DAV, "status")
            .and_then(Element::text_trimmed)
            .and_then(parse_status_line);
        let propstats = r
            .children(DAV, "propstat")
            .filter_map(|ps| {
                let code = ps
                    .child(DAV, "status")
                    .and_then(Element::text_trimmed)
                    .and_then(parse_status_line)
                    .unwrap_or(200);
                ps.child(DAV, "prop").map(|p| (code, p.clone()))
            })
            .collect();
        ms.responses.push(Response {
            href: href.to_string(),
            status,
            propstats,
        });
    }
    Ok(ms)
}

/// `HTTP/1.1 404 Not Found` -> 404
fn parse_status_line(s: &str) -> Option<u16> {
    s.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multistatus_with_prefixes_and_cdata() {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:A="http://apple.com/ns/ical/">
  <response>
    <href>/cal/user/work/</href>
    <propstat>
      <prop>
        <displayname>Work &amp; stuff</displayname>
        <A:calendar-color>#FF0000FF</A:calendar-color>
        <resourcetype><collection/><C:calendar/></resourcetype>
        <C:calendar-data><![CDATA[BEGIN:VCALENDAR
END:VCALENDAR]]></C:calendar-data>
      </prop>
      <status>HTTP/1.1 200 OK</status>
    </propstat>
    <propstat>
      <prop><getctag xmlns="http://calendarserver.org/ns/"/></prop>
      <status>HTTP/1.1 404 Not Found</status>
    </propstat>
  </response>
  <response>
    <href>/cal/user/old.ics</href>
    <status>HTTP/1.1 404 Not Found</status>
  </response>
  <sync-token>http://example.com/sync/42</sync-token>
</multistatus>"#;
        let ms = parse_multistatus(body).unwrap();
        assert_eq!(ms.responses.len(), 2);
        let r = &ms.responses[0];
        assert_eq!(r.prop_text(DAV, "displayname").unwrap(), "Work & stuff");
        assert_eq!(
            r.prop_text(APPLE_ICAL, "calendar-color").unwrap(),
            "#FF0000FF"
        );
        assert!(
            r.prop(DAV, "resourcetype")
                .unwrap()
                .child(CALDAV, "calendar")
                .is_some()
        );
        assert!(
            r.prop_text(CALDAV, "calendar-data")
                .unwrap()
                .starts_with("BEGIN:VCALENDAR\n")
        );
        assert!(
            r.prop(CALSERVER, "getctag").is_none(),
            "404 propstat ignored"
        );
        assert_eq!(ms.responses[1].status, Some(404));
        assert_eq!(ms.sync_token.as_deref(), Some("http://example.com/sync/42"));
    }

    #[test]
    fn escapes() {
        assert_eq!(escape("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
