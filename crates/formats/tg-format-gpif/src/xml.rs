//! A tiny owned DOM built with quick-xml, plus the lookup helpers the GPIF
//! reader needs (TuxGuitar's `getChildNode*` family).
//!
//! DTDs are skipped and never expanded (no XXE / entity bombs); only the five
//! predefined entities and character references are resolved. Nesting depth
//! is capped so neither building nor dropping the tree can overflow the stack.

use quick_xml::XmlVersion;
use quick_xml::events::Event;

use crate::error::GpifError;

/// GPIF is about 8 levels deep; anything near this is garbage.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// Direct text and CDATA content.
    pub text: String,
}

impl Element {
    fn new(name: &str) -> Self {
        Element { name: name.to_string(), ..Default::default() }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// First direct child with the given name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// All direct children with the given name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Children named `item` of the first child named `list`
    /// (e.g. `<Tracks><Track/>...</Tracks>`).
    pub fn list<'a>(&'a self, list: &'a str, item: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.child(list).into_iter().flat_map(move |l| l.children_named(item))
    }

    /// Concatenated text of this element and its descendants (DOM `textContent`).
    pub fn text_content(&self) -> String {
        let mut s = String::new();
        self.collect_text(&mut s);
        s
    }

    fn collect_text(&self, out: &mut String) {
        out.push_str(&self.text);
        for c in &self.children {
            c.collect_text(out);
        }
    }

    /// Text content of the first child with the given name.
    pub fn child_text(&self, name: &str) -> Option<String> {
        self.child(name).map(Element::text_content)
    }
}

/// Parse a whole document and return its root element.
pub fn parse(xml: &str) -> Result<Element, GpifError> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let err = |e: &dyn std::fmt::Display, pos: u64| GpifError::Xml(format!("{e} at byte {pos}"));

    loop {
        let pos = reader.buffer_position();
        let event = reader.read_event().map_err(|e| err(&e, pos))?;
        match event {
            Event::Start(e) => {
                if root.is_some() {
                    return Err(GpifError::Xml("content after the root element".into()));
                }
                if stack.len() >= MAX_DEPTH {
                    return Err(GpifError::Xml("elements nested too deeply".into()));
                }
                stack.push(start_element(&e));
            }
            Event::Empty(e) => {
                let el = start_element(&e);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None if root.is_none() => root = Some(el),
                    None => return Err(GpifError::Xml("content after the root element".into())),
                }
            }
            Event::End(_) => {
                // quick-xml already checks that end names match.
                let Some(el) = stack.pop() else {
                    return Err(GpifError::Xml("unmatched end tag".into()));
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(top) = stack.last_mut() {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        top.text.push(c);
                    } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&r) {
                        top.text.push_str(s);
                    }
                    // Unknown entities are dropped: DTDs are never expanded.
                }
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err(GpifError::Xml("unexpected end of document".into()));
    }
    root.ok_or_else(|| GpifError::Xml("no root element".into()))
}

fn start_element(e: &quick_xml::events::BytesStart<'_>) -> Element {
    let mut el = Element::new(e.name().as_ref());
    for attr in e.attributes().flatten() {
        if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
            el.attrs.push((attr.key.as_ref().to_string(), v.into_owned()));
        }
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_cdata_entities_and_attrs() {
        let root = parse("<?xml version=\"1.0\"?><!DOCTYPE x><GPIF a=\"1 &amp; 2\"><T><![CDATA[ Hi ]]>&lt;&#65;</T><E/></GPIF>").unwrap();
        assert_eq!(root.name, "GPIF");
        assert_eq!(root.attr("a"), Some("1 & 2"));
        assert_eq!(root.child_text("T").as_deref(), Some(" Hi <A"));
        assert!(root.child("E").is_some());
    }

    #[test]
    fn rejects_broken_documents() {
        assert!(parse("<GPIF><A></GPIF>").is_err());
        assert!(parse("<GPIF><A>").is_err());
        assert!(parse("").is_err());
        assert!(parse("just text").is_err());
        let deep = "<a>".repeat(10_000);
        assert!(parse(&deep).is_err());
    }
}
