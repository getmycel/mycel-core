//! Building inline content: text runs with marks, merged when they touch.

use mycel_doc_model::{Mark, Node, kind, mark};
use serde_json::Map;

/// Collects inline nodes, merging neighbouring text with the same marks.
#[derive(Debug, Default)]
pub(crate) struct Inlines {
    nodes: Vec<Node>,
}

impl Inlines {
    /// Appends text with `marks`. Empty text is skipped.
    pub(crate) fn text(&mut self, text: &str, marks: &[Mark]) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.nodes.last_mut()
            && last.kind == kind::TEXT
            && last.marks == marks
            && let Some(existing) = last.text.as_mut()
        {
            existing.push_str(text);
            return;
        }
        self.nodes.push(Node::text(text, marks.to_vec()));
    }

    /// Appends inline Typst code (`#h(1fr)`).
    pub(crate) fn raw(&mut self, source: &str) {
        self.nodes.push(Node::new(kind::RAW_INLINE).attr("source", source));
    }

    /// Drops the inline code at the end that `drop` picks, and the spaces
    /// around it.
    pub(crate) fn trim_trailing_raw(&mut self, drop: impl Fn(&str) -> bool) {
        while let Some(last) = self.nodes.last() {
            let blank = last.kind == kind::TEXT && last.text.as_deref().is_none_or(|t| t.trim().is_empty());
            let dropped = last.kind == kind::RAW_INLINE && last.str_attr("source").is_some_and(&drop);
            if !blank && !dropped {
                break;
            }
            self.nodes.pop();
        }
    }

    /// Appends a line break.
    pub(crate) fn hard_break(&mut self) {
        self.nodes.push(Node::new(kind::HARD_BREAK));
    }

    /// The text as added, untrimmed, with breaks as newlines.
    pub(crate) fn raw_text(&self) -> String {
        self.nodes
            .iter()
            .map(|n| if n.kind == kind::HARD_BREAK { "\n" } else { n.text.as_deref().unwrap_or_default() })
            .collect()
    }

    /// Whether nothing but whitespace was added.
    pub(crate) fn is_blank(&self) -> bool {
        self.nodes
            .iter()
            .all(|n| n.kind == kind::TEXT && n.text.as_deref().is_none_or(|t| t.trim().is_empty()))
    }

    /// The nodes, with leading and trailing breaks and spaces dropped, and
    /// spaces at the edges of marked text moved out of its marks (Word often
    /// italicizes the space after a word: `_word _` isn't valid emphasis).
    pub(crate) fn finish(self) -> Vec<Node> {
        let mut out = Inlines::default();
        for node in self.nodes {
            let splittable = !node.marks.is_empty() && node.marks.iter().all(|m| m.kind != mark::CODE);
            match node.text.as_deref() {
                Some(text) if splittable && node.kind == kind::TEXT => {
                    let body = text.trim();
                    let start = text.len() - text.trim_start().len();
                    out.text(&text[..start], &[]);
                    out.text(body, &node.marks);
                    out.text(&text[start + body.len()..], &[]);
                }
                Some(text) if node.kind == kind::TEXT => out.text(text, &node.marks),
                _ => out.nodes.push(node),
            }
        }
        out.trimmed()
    }

    fn trimmed(mut self) -> Vec<Node> {
        while self.nodes.last().is_some_and(|n| n.kind == kind::HARD_BREAK) {
            self.nodes.pop();
        }
        while self.nodes.first().is_some_and(|n| n.kind == kind::HARD_BREAK) {
            self.nodes.remove(0);
        }
        if let Some(text) = self.nodes.first_mut().and_then(|n| n.text.as_mut()) {
            let trimmed = text.trim_start().len();
            text.drain(..text.len() - trimmed);
        }
        if let Some(text) = self.nodes.last_mut().and_then(|n| n.text.as_mut()) {
            text.truncate(text.trim_end().len());
        }
        self.nodes.retain(|n| n.kind != kind::TEXT || n.text.as_deref().is_some_and(|t| !t.is_empty()));
        self.nodes
    }
}

/// A mark with no attributes.
pub(crate) fn plain(name: &str) -> Mark {
    Mark { kind: name.into(), attrs: Map::new() }
}

/// A link mark to `href`.
pub(crate) fn link(href: &str) -> Mark {
    let mut attrs = Map::new();
    attrs.insert("href".into(), href.into());
    Mark { kind: mark::LINK.into(), attrs }
}

/// A paragraph holding `inlines`.
pub(crate) fn paragraph(inlines: Inlines) -> Node {
    Node::new(kind::PARAGRAPH).with(inlines.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_should_merge_when_marks_match() {
        let mut inlines = Inlines::default();
        inlines.text("Hello ", &[]);
        inlines.text("world", &[]);
        assert_eq!(inlines.finish(), vec![Node::text("Hello world", vec![])]);
    }

    #[test]
    fn finish_should_trim_outer_whitespace_and_breaks() {
        let mut inlines = Inlines::default();
        inlines.hard_break();
        inlines.text("  a ", &[plain(mark::BOLD)]);
        inlines.hard_break();
        assert_eq!(inlines.finish(), vec![Node::text("a", vec![plain(mark::BOLD)])]);
    }

    #[test]
    fn finish_should_move_spaces_out_of_marks() {
        let mut inlines = Inlines::default();
        inlines.text("a", &[]);
        inlines.text(" b ", &[plain(mark::ITALIC)]);
        inlines.text("c", &[]);
        assert_eq!(
            inlines.finish(),
            vec![
                Node::text("a ", vec![]),
                Node::text("b", vec![plain(mark::ITALIC)]),
                Node::text(" c", vec![])
            ]
        );
    }
}
