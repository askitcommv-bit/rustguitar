//! A small indenting XML writer.
//!
//! MusicXML is written as plain text (no DOM): the exporter walks the song
//! once and appends elements in document order, so a 2000-bar song costs a
//! single pass and one growing `String`. Every piece of text and every
//! attribute value goes through [`escape_into`], which also drops the
//! characters XML 1.0 forbids (stray control bytes do occur in old Guitar
//! Pro strings), so the output always parses.

use std::fmt::{self, Display, Write};

/// Attribute list: `(name, value)` pairs, values formatted with `Display`.
pub(crate) type Attrs<'a> = &'a [(&'a str, &'a dyn Display)];

pub(crate) struct Xml {
    out: String,
    depth: usize,
}

impl Xml {
    pub fn with_capacity(capacity: usize) -> Self {
        Xml { out: String::with_capacity(capacity), depth: 0 }
    }

    /// Append text verbatim (prolog and doctype only).
    pub fn raw(&mut self, s: &str) {
        self.out.push_str(s);
    }

    pub fn finish(self) -> String {
        self.out
    }

    fn indent(&mut self) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
    }

    fn open_tag(&mut self, tag: &str, attrs: Attrs) {
        self.indent();
        self.out.push('<');
        self.out.push_str(tag);
        for (name, value) in attrs {
            self.out.push(' ');
            self.out.push_str(name);
            self.out.push_str("=\"");
            let _ = write!(Escaper(&mut self.out), "{value}");
            self.out.push('"');
        }
    }

    /// `<tag attrs>` on its own line; children follow one level deeper.
    pub fn start(&mut self, tag: &str, attrs: Attrs) {
        self.open_tag(tag, attrs);
        self.out.push_str(">\n");
        self.depth += 1;
    }

    pub fn end(&mut self, tag: &str) {
        self.depth = self.depth.saturating_sub(1);
        self.indent();
        self.out.push_str("</");
        self.out.push_str(tag);
        self.out.push_str(">\n");
    }

    /// `<tag attrs/>`.
    pub fn empty(&mut self, tag: &str, attrs: Attrs) {
        self.open_tag(tag, attrs);
        self.out.push_str("/>\n");
    }

    /// `<tag attrs>text</tag>`.
    pub fn leaf(&mut self, tag: &str, attrs: Attrs, text: impl Display) {
        self.open_tag(tag, attrs);
        self.out.push('>');
        let _ = write!(Escaper(&mut self.out), "{text}");
        self.out.push_str("</");
        self.out.push_str(tag);
        self.out.push_str(">\n");
    }
}

/// `fmt::Write` adapter that escapes everything written through it.
struct Escaper<'a>(&'a mut String);

impl Write for Escaper<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        escape_into(self.0, s);
        Ok(())
    }
}

/// Append `s` escaped for use in XML text or a double-quoted attribute.
/// Characters that are not allowed in an XML 1.0 document at all (C0
/// controls other than tab/newline/return, U+FFFE, U+FFFF) are dropped.
pub(crate) fn escape_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

/// A decimal number printed with at most two decimals and no trailing
/// zeros (`120`, `62.5`, `-1.25`). Non-finite values print as `0` so a
/// corrupt tempo can never produce an invalid document.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dec(pub f64);

impl Display for Dec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = if self.0.is_finite() { (self.0 * 100.0).round() / 100.0 } else { 0.0 };
        if v.fract() == 0.0 {
            write!(f, "{}", v as i64)
        } else {
            let s = format!("{v:.2}");
            f.write_str(s.trim_end_matches('0'))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_drops_invalid_characters() {
        let mut s = String::new();
        escape_into(&mut s, "a<b>&\"c'\u{1}\u{FFFF}\tz");
        assert_eq!(s, "a&lt;b&gt;&amp;&quot;c&apos;\tz");
    }

    #[test]
    fn writer_nests_and_escapes_attributes() {
        let mut x = Xml::with_capacity(64);
        x.start("a", &[("k", &"x&y")]);
        x.leaf("b", &[], 3);
        x.empty("c", &[("n", &1)]);
        x.end("a");
        assert_eq!(x.finish(), "<a k=\"x&amp;y\">\n  <b>3</b>\n  <c n=\"1\"/>\n</a>\n");
    }

    #[test]
    fn decimals() {
        assert_eq!(Dec(120.0).to_string(), "120");
        assert_eq!(Dec(62.5).to_string(), "62.5");
        assert_eq!(Dec(-1.25).to_string(), "-1.25");
        assert_eq!(Dec(1.0 / 3.0).to_string(), "0.33");
        assert_eq!(Dec(f64::NAN).to_string(), "0");
        assert_eq!(Dec(-0.0).to_string(), "0");
    }
}
