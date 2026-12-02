//! A minimal, bounded XML tree on top of `quick-xml`, plus an escaping
//! writer. `content.xml` is small and nested shallowly, so a tree keeps the
//! song reader a direct port of TuxGuitar's DOM-based reader.

use std::borrow::Cow;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::TgError;

const MAX_DEPTH: usize = 64;
const MAX_ELEMENTS: usize = 4_000_000;

#[derive(Debug, Default)]
pub(crate) struct Element {
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// Concatenated direct text and CDATA content.
    text: String,
}

impl Element {
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn has_child(&self, name: &str) -> bool {
        self.child(name).is_some()
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

fn xml_err(e: impl std::fmt::Display, pos: u64) -> TgError {
    TgError::Xml(format!("{e} (at byte {pos})"))
}

fn element(start: &BytesStart, pos: u64) -> Result<Element, TgError> {
    let name = start.name().as_ref().to_owned();
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| xml_err(e, pos))?;
        let key = attr.key.as_ref().to_owned();
        let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|e| xml_err(e, pos))?;
        attrs.push((key, value.into_owned()));
    }
    Ok(Element { name, attrs, children: Vec::new(), text: String::new() })
}

fn predefined_entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "apos" => '\'',
        "quot" => '"',
        _ => return None,
    })
}

/// Parse a document and return its root element.
pub(crate) fn parse(xml: &str) -> Result<Element, TgError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;
    // Stack of open elements; index 0 is a synthetic document node.
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut count = 0usize;
    loop {
        let pos = reader.buffer_position();
        let event = reader.read_event().map_err(|e| xml_err(e, pos))?;
        match event {
            Event::Start(ref s) | Event::Empty(ref s) => {
                count += 1;
                if count > MAX_ELEMENTS {
                    return Err(TgError::TooLarge("XML element count"));
                }
                if stack.len() == 1 && !stack[0].children.is_empty() {
                    return Err(TgError::Xml("more than one root element".into()));
                }
                let el = element(s, pos)?;
                if matches!(event, Event::Start(_)) {
                    if stack.len() > MAX_DEPTH {
                        return Err(TgError::TooLarge("XML nesting depth"));
                    }
                    stack.push(el);
                } else {
                    stack.last_mut().expect("document node").children.push(el);
                }
            }
            Event::End(_) => {
                if stack.len() < 2 {
                    return Err(xml_err("unexpected end tag", pos));
                }
                let el = stack.pop().expect("checked length");
                stack.last_mut().expect("document node").children.push(el);
            }
            Event::Text(t) => {
                if stack.len() > 1 {
                    stack.last_mut().expect("open element").text.push_str(&t.xml10_content());
                } else if !t.xml10_content().trim().is_empty() {
                    return Err(xml_err("text outside the root element", pos));
                }
            }
            Event::CData(c) => {
                if stack.len() > 1 {
                    stack.last_mut().expect("open element").text.push_str(&c.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                let ch = match r.resolve_char_ref().map_err(|e| xml_err(e, pos))? {
                    Some(ch) => ch,
                    None => predefined_entity(&r).ok_or_else(|| xml_err(format!("unknown entity &{};", &*r), pos))?,
                };
                if stack.len() > 1 {
                    stack.last_mut().expect("open element").text.push(ch);
                }
            }
            // DOCTYPE is refused like TuxGuitar does (CVE-2020-14940).
            Event::DocType(_) => return Err(xml_err("DOCTYPE is not allowed", pos)),
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
    }
    if stack.len() != 1 {
        return Err(TgError::Xml("unexpected end of document".into()));
    }
    stack.pop().and_then(|doc| doc.children.into_iter().next()).ok_or_else(|| TgError::Xml("empty document".into()))
}

/// Escape character data. `\r` is written as a reference so it survives
/// end-of-line normalisation; characters illegal in XML 1.0 are dropped.
fn escape_text(s: &str, attribute: bool) -> Cow<'_, str> {
    let needs =
        s.chars().any(|c| matches!(c, '&' | '<' | '>' | '"' | '\r') || (c < ' ' && (attribute || c != '\n' && c != '\t')) || is_illegal(c));
    if !needs {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\t' if attribute => out.push_str("&#9;"),
            c if is_illegal(c) || (c < ' ' && c != '\n' && c != '\t') => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

fn is_illegal(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}

/// Append-only XML writer.
pub(crate) struct XmlWriter {
    buf: String,
}

impl XmlWriter {
    pub fn new() -> Self {
        let mut buf = String::with_capacity(64 * 1024);
        buf.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>"#);
        XmlWriter { buf }
    }

    fn tag(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.buf.push('<');
        self.buf.push_str(name);
        for (k, v) in attrs {
            self.buf.push(' ');
            self.buf.push_str(k);
            self.buf.push_str("=\"");
            self.buf.push_str(&escape_text(v, true));
            self.buf.push('"');
        }
    }

    pub fn open(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.tag(name, attrs);
        self.buf.push('>');
    }

    pub fn close(&mut self, name: &str) {
        self.buf.push_str("</");
        self.buf.push_str(name);
        self.buf.push('>');
    }

    /// `<name attrs>text</name>`, or `<name attrs/>` when `text` is empty.
    pub fn leaf(&mut self, name: &str, attrs: &[(&str, &str)], text: &str) {
        self.tag(name, attrs);
        if text.is_empty() {
            self.buf.push_str("/>");
        } else {
            self.buf.push('>');
            self.buf.push_str(&escape_text(text, false));
            self.close(name);
        }
    }

    pub fn finish(self) -> String {
        self.buf
    }
}
