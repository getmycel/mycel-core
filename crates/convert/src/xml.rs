//! A small XML tree, enough for the parts of a `.docx`.
//!
//! Names are kept without their namespace prefix (`w:p` → `p`): Office files
//! use fixed prefixes, and no two names this crate reads differ only by
//! namespace.

use quick_xml::{Reader, XmlVersion};
use quick_xml::events::{BytesStart, Event};

/// An element with its attributes and children.
#[derive(Debug, Default, Clone)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<Child>,
}

/// An element's child.
#[derive(Debug, Clone)]
pub(crate) enum Child {
    Element(Element),
    Text(String),
}

impl Element {
    /// The value of attribute `name` (without its prefix).
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Child elements.
    pub(crate) fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|c| match c {
            Child::Element(e) => Some(e),
            Child::Text(_) => None,
        })
    }

    /// The first child element called `name`.
    pub(crate) fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// The first element called `name` anywhere below this one.
    pub(crate) fn find(&self, name: &str) -> Option<&Element> {
        self.elements().find_map(|e| if e.name == name { Some(e) } else { e.find(name) })
    }

    /// All text below this element, concatenated.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Child::Text(t) => out.push_str(t),
                Child::Element(e) => e.collect_text(out),
            }
        }
    }
}

/// Parses `source` into its root element.
///
/// # Errors
///
/// A message when the XML isn't well-formed.
pub(crate) fn parse(source: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(source);
    reader.config_mut().trim_text(false);
    // The bottom of the stack collects the root.
    let mut stack = vec![Element::default()];
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        match event {
            Event::Start(start) => stack.push(element(&start)?),
            Event::Empty(start) => {
                let el = element(&start)?;
                push(&mut stack, Child::Element(el));
            }
            Event::End(_) => {
                let done = stack.pop().ok_or("unbalanced end tag")?;
                if stack.is_empty() {
                    return Err("unbalanced end tag".into());
                }
                push(&mut stack, Child::Element(done));
            }
            Event::Text(text) => {
                let text = text.xml10_content();
                push_text(&mut stack, &text);
            }
            Event::CData(data) => {
                let text: &str = &data;
                push_text(&mut stack, text);
            }
            Event::GeneralRef(reference) => {
                let resolved = if reference.is_char_ref() {
                    reference.resolve_char_ref().map_err(|e| e.to_string())?.map(String::from)
                } else {
                    let name: &str = &reference;
                    predefined(name).map(String::from)
                };
                if let Some(text) = resolved {
                    push_text(&mut stack, &text);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let top = stack.pop().ok_or("empty document")?;
    if !stack.is_empty() {
        return Err("unclosed element".into());
    }
    top.children
        .into_iter()
        .find_map(|child| match child {
            Child::Element(root) => Some(root),
            Child::Text(_) => None,
        })
        .ok_or_else(|| "no root element".into())
}

/// An element from a start tag, without children yet.
fn element(start: &BytesStart<'_>) -> Result<Element, String> {
    let name = local(start.name().as_ref());
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| e.to_string())?;
        let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|e| e.to_string())?;
        attrs.push((local(attr.key.as_ref()), value.into_owned()));
    }
    Ok(Element { name, attrs, children: Vec::new() })
}

/// A qualified name without its prefix.
fn local(name: &str) -> String {
    name.rsplit_once(':').map_or(name, |(_, l)| l).to_string()
}

fn push(stack: &mut [Element], child: Child) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(child);
    }
}

fn push_text(stack: &mut [Element], text: &str) {
    let Some(parent) = stack.last_mut() else { return };
    if let Some(Child::Text(last)) = parent.children.last_mut() {
        last.push_str(text);
    } else {
        parent.children.push(Child::Text(text.to_string()));
    }
}

/// XML's five predefined entities.
fn predefined(name: &str) -> Option<&'static str> {
    match name {
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        "quot" => Some("\""),
        "apos" => Some("'"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_should_resolve_entities_in_text() {
        let root = parse(r#"<w:t xml:space="preserve">a &amp; b &#169;</w:t>"#).unwrap();
        assert_eq!(root.text(), "a & b ©");
    }

    #[test]
    fn parse_should_strip_prefixes_from_names() {
        let root = parse(r#"<w:p><w:pStyle w:val="Heading1"/></w:p>"#).unwrap();
        assert_eq!(root.child("pStyle").and_then(|e| e.attr("val")), Some("Heading1"));
    }

    #[test]
    fn parse_should_fail_when_a_tag_is_unclosed() {
        assert!(parse("<a><b></a>").is_err());
    }
}
