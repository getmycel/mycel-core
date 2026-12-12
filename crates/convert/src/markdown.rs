//! Markdown (CommonMark plus GitHub's tables, task lists and strikethrough).

use std::collections::HashSet;

use mycel_doc_model::{Mark, Node, kind, mark};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::Converted;
use crate::inline::{Inlines, link, paragraph, plain};
use crate::table::{Cell, table};

/// Converts Markdown `text`. With `present`, a local image whose file isn't
/// among those paths (relative to the document) becomes its alt text.
pub(crate) fn convert(text: &str, present: Option<&[String]>) -> Converted {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut b = Builder {
        present: present.map(|files| files.iter().map(|f| local_path(f)).collect()),
        ..Builder::default()
    };
    for event in Parser::new_ext(text, options) {
        b.event(event);
    }
    b.finish()
}

/// An open container while walking the events.
#[derive(Debug)]
enum Frame {
    Doc(Vec<Node>),
    /// A paragraph; `implicit` for a tight list item's text, which has no
    /// paragraph events of its own.
    Para { inlines: Inlines, implicit: bool },
    Heading { level: u8, inlines: Inlines },
    Quote(Vec<Node>),
    List { start: Option<u64>, items: Vec<Node>, task: bool },
    Item { blocks: Vec<Node>, checked: Option<bool> },
    Code { language: String, text: String },
    Table { rows: Vec<Vec<Cell>>, head: usize, row: Vec<Cell> },
    Cell(Inlines),
    Image { src: String, alt: Inlines },
    Metadata,
}

#[derive(Debug)]
struct Builder {
    stack: Vec<Frame>,
    marks: Vec<Mark>,
    title: Option<String>,
    remote_images: usize,
    html: usize,
    /// Files that came with the document; `None` when unknown (every local
    /// image is kept).
    present: Option<HashSet<String>>,
    /// Local files the images point at, in order, once each.
    references: Vec<String>,
    /// Images whose file isn't in `present`.
    missing: Vec<String>,
    /// Never read: what [`Builder::inlines`] hands out if the stack had no
    /// inline container, which can't happen.
    scratch: Inlines,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            stack: vec![Frame::Doc(Vec::new())],
            marks: Vec::new(),
            title: None,
            remote_images: 0,
            html: 0,
            present: None,
            references: Vec::new(),
            missing: Vec::new(),
            scratch: Inlines::default(),
        }
    }
}

impl Builder {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(code) => {
                let mut marks = self.marks.clone();
                marks.push(plain(mark::CODE));
                self.inlines().text(&code, &marks);
            }
            Event::SoftBreak => {
                let marks = self.marks.clone();
                self.inlines().text(" ", &marks);
            }
            Event::HardBreak => self.inlines().hard_break(),
            Event::Rule => self.block(Node::new(kind::HORIZONTAL_RULE)),
            Event::TaskListMarker(checked) => {
                for frame in self.stack.iter_mut().rev() {
                    if let Frame::Item { checked: c, .. } = frame {
                        *c = Some(checked);
                        break;
                    }
                }
            }
            Event::InlineHtml(html) => {
                let tag = html.trim().to_ascii_lowercase();
                if matches!(tag.as_str(), "<br>" | "<br/>" | "<br />") {
                    self.inlines().hard_break();
                } else if !tag.starts_with("<!--") {
                    self.html += 1;
                }
            }
            Event::Html(html) if !html.trim().is_empty() && !html.trim_start().starts_with("<!--") => {
                self.html += 1;
            }
            // Footnotes and math aren't enabled; nothing else is emitted.
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => self.open(Frame::Para { inlines: Inlines::default(), implicit: false }),
            Tag::Heading { level, .. } => {
                self.open(Frame::Heading { level: level as u8, inlines: Inlines::default() });
            }
            Tag::BlockQuote(_) => self.open(Frame::Quote(Vec::new())),
            Tag::CodeBlock(info) => {
                let language = match info {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or_default().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.open(Frame::Code { language, text: String::new() });
            }
            Tag::List(start) => self.open(Frame::List { start, items: Vec::new(), task: false }),
            Tag::Item => self.open(Frame::Item { blocks: Vec::new(), checked: None }),
            Tag::Table(_) => self.open(Frame::Table { rows: Vec::new(), head: 0, row: Vec::new() }),
            Tag::TableCell => self.stack.push(Frame::Cell(Inlines::default())),
            Tag::Emphasis => self.marks.push(plain(mark::ITALIC)),
            Tag::Strong => self.marks.push(plain(mark::BOLD)),
            Tag::Strikethrough => self.marks.push(plain(mark::STRIKE)),
            Tag::Link { dest_url, .. } => self.marks.push(link(&dest_url)),
            Tag::Image { dest_url, .. } => {
                self.stack.push(Frame::Image { src: dest_url.to_string(), alt: Inlines::default() });
            }
            Tag::MetadataBlock(_) => self.stack.push(Frame::Metadata),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                self.marks.pop();
            }
            TagEnd::TableHead => {
                if let Some(Frame::Table { rows, head, row }) = self.stack.last_mut() {
                    rows.push(std::mem::take(row));
                    *head = rows.len();
                }
            }
            TagEnd::TableRow => {
                if let Some(Frame::Table { rows, row, .. }) = self.stack.last_mut() {
                    rows.push(std::mem::take(row));
                }
            }
            TagEnd::TableCell => {
                if let Some(Frame::Cell(inlines)) = self.stack.pop() {
                    let blocks = if inlines.is_blank() { Vec::new() } else { vec![paragraph(inlines)] };
                    if let Some(Frame::Table { row, .. }) = self.stack.last_mut() {
                        row.push(Cell { blocks, colspan: 1 });
                    }
                }
            }
            TagEnd::Image => self.end_image(),
            TagEnd::MetadataBlock(_) => {
                self.stack.pop();
            }
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::CodeBlock
            | TagEnd::List(_)
            | TagEnd::Item
            | TagEnd::Table => {
                self.close_implicit();
                if let Some(frame) = self.stack.pop() {
                    self.close(frame);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        match self.stack.last_mut() {
            Some(Frame::Code { text: code, .. }) => code.push_str(text),
            Some(Frame::Metadata) => {
                for line in text.lines() {
                    if let Some(value) = line.strip_prefix("title:") {
                        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
                        if !value.is_empty() {
                            self.title = Some(value.to_string());
                        }
                    }
                }
            }
            _ => {
                let marks = self.marks.clone();
                self.inlines().text(text, &marks);
            }
        }
    }

    /// Pushes a block container, closing a tight item's text first.
    fn open(&mut self, frame: Frame) {
        self.close_implicit();
        self.stack.push(frame);
    }

    /// Closes an implicit paragraph on top of the stack.
    fn close_implicit(&mut self) {
        if matches!(self.stack.last(), Some(Frame::Para { implicit: true, .. }))
            && let Some(frame) = self.stack.pop()
        {
            self.close(frame);
        }
    }

    /// Where inline content goes now, opening a paragraph if needed.
    fn inlines(&mut self) -> &mut Inlines {
        if !matches!(
            self.stack.last(),
            Some(Frame::Para { .. } | Frame::Heading { .. } | Frame::Cell(_) | Frame::Image { .. })
        ) {
            self.stack.push(Frame::Para { inlines: Inlines::default(), implicit: true });
        }
        match self.stack.last_mut() {
            Some(
                Frame::Para { inlines, .. }
                | Frame::Heading { inlines, .. }
                | Frame::Cell(inlines)
                | Frame::Image { alt: inlines, .. },
            ) => inlines,
            // Not reached: a paragraph was pushed just above.
            _ => &mut self.scratch,
        }
    }

    /// Adds a finished block to the innermost block container.
    fn block(&mut self, node: Node) {
        self.close_implicit();
        for frame in self.stack.iter_mut().rev() {
            match frame {
                Frame::Doc(blocks) | Frame::Quote(blocks) | Frame::Item { blocks, .. } => {
                    blocks.push(node);
                    return;
                }
                Frame::List { items, .. } => {
                    items.push(node);
                    return;
                }
                _ => {}
            }
        }
    }

    fn close(&mut self, frame: Frame) {
        match frame {
            Frame::Para { inlines, .. } => {
                if !inlines.is_blank() {
                    self.block(paragraph(inlines));
                }
            }
            Frame::Heading { level, inlines } => {
                self.block(Node::new(kind::HEADING).attr("level", level).with(inlines.finish()));
            }
            Frame::Quote(blocks) => self.block(Node::new(kind::BLOCKQUOTE).with(blocks)),
            Frame::Code { language, text } => {
                let text = text.strip_suffix('\n').unwrap_or(&text);
                let mut node = Node::new(kind::CODE_BLOCK);
                if !language.is_empty() {
                    node = node.attr("language", language);
                }
                if !text.is_empty() {
                    node = node.with(vec![Node::text(text, Vec::new())]);
                }
                self.block(node);
            }
            Frame::Item { blocks, checked } => {
                if checked.is_some() {
                    self.set_task();
                }
                let item = Node::new(kind::LIST_ITEM).attr("checked", checked.unwrap_or(false)).with(blocks);
                self.block(item);
            }
            Frame::List { start, items, task } => self.block(list(start, items, task)),
            Frame::Table { rows, head, .. } => {
                if let Some(node) = table(&rows, head, &[], &[]) {
                    self.block(node);
                }
            }
            Frame::Doc(_) | Frame::Cell(_) | Frame::Image { .. } | Frame::Metadata => {}
        }
    }

    fn set_task(&mut self) {
        if let Some(Frame::List { task, .. }) = self.stack.last_mut() {
            *task = true;
        }
    }

    fn end_image(&mut self) {
        let Some(Frame::Image { src, alt }) = self.stack.pop() else { return };
        let alt_text: String = alt.finish().iter().filter_map(|n| n.text.as_deref()).collect();
        let remote = src.contains("://") || src.starts_with("data:");
        let in_cell = self.stack.iter().any(|f| matches!(f, Frame::Cell(_)));
        if remote || in_cell || src.is_empty() {
            // Typst reads images only from the project's files.
            if remote {
                self.remote_images += 1;
            }
            let label = if alt_text.is_empty() { src.clone() } else { alt_text };
            let mut marks = self.marks.clone();
            if remote {
                marks.push(link(&src));
            }
            self.inlines().text(&label, &marks);
            return;
        }
        let src = local_path(&src);
        if !self.references.contains(&src) {
            self.references.push(src.clone());
        }
        if self.present.as_ref().is_some_and(|present| !present.contains(&src)) {
            // A missing file would stop the whole page from compiling.
            if !self.missing.contains(&src) {
                self.missing.push(src.clone());
            }
            let label = if alt_text.is_empty() { src } else { alt_text };
            let mut marks = self.marks.clone();
            marks.push(plain(mark::ITALIC));
            self.inlines().text(&format!("[{label}]"), &marks);
            return;
        }
        let mut image = Node::new(kind::IMAGE).attr("src", src);
        if !alt_text.is_empty() {
            image = image.attr("alt", alt_text);
        }
        // An image is a block: end the paragraph around it and go on after it.
        let open = match self.stack.last() {
            Some(Frame::Para { implicit, .. }) => Some(*implicit),
            _ => None,
        };
        if let Some(implicit) = open
            && let Some(frame) = self.stack.pop()
        {
            self.close(frame);
            self.block(image);
            self.stack.push(Frame::Para { inlines: Inlines::default(), implicit });
        } else {
            self.block(image);
        }
    }

    fn finish(mut self) -> Converted {
        while self.stack.len() > 1 {
            self.close_implicit();
            if self.stack.len() > 1
                && let Some(frame) = self.stack.pop()
            {
                self.close(frame);
            }
        }
        let blocks = match self.stack.pop() {
            Some(Frame::Doc(blocks)) => blocks,
            _ => Vec::new(),
        };
        let notes = [
            crate::left_out(self.html, "piece of HTML", "pieces of HTML"),
            (self.remote_images > 0).then(|| {
                format!(
                    "{} web image{} kept as links",
                    self.remote_images,
                    if self.remote_images == 1 { "" } else { "s" }
                )
            }),
            match self.missing.len() {
                0 => None,
                1 => Some(format!("image {} wasn't imported with it", self.missing.join(", "))),
                _ => Some(format!("images {} weren't imported with it", self.missing.join(", "))),
            },
        ];
        Converted {
            title: self.title,
            doc: Node::new(kind::DOC).with(blocks),
            files: Vec::new(),
            references: self.references,
            notes: notes.into_iter().flatten().collect(),
        }
    }
}

/// A local image path as a project path: `./` dropped and `%20`-style
/// escapes decoded (when they decode to UTF-8).
fn local_path(src: &str) -> String {
    let src = src.trim().trim_start_matches("./");
    if !src.contains('%') {
        return src.to_string();
    }
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// A list node from its items (`listItem` nodes carrying `checked`).
pub(crate) fn list(start: Option<u64>, items: Vec<Node>, task: bool) -> Node {
    let (list_kind, item_kind) = match (task, start) {
        (true, _) => (kind::TASK_LIST, kind::TASK_ITEM),
        (false, Some(_)) => (kind::ORDERED_LIST, kind::LIST_ITEM),
        (false, None) => (kind::BULLET_LIST, kind::LIST_ITEM),
    };
    let items = items
        .into_iter()
        .map(|mut item| {
            item.kind = item_kind.into();
            if !task {
                item.attrs.remove("checked");
            }
            if item.content.is_empty() {
                item.content.push(Node::new(kind::PARAGRAPH));
            }
            item
        })
        .collect();
    let mut node = Node::new(list_kind).with(items);
    if let (false, Some(start)) = (task, start)
        && start != 1
    {
        node = node.attr("start", start);
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typst(text: &str, present: Option<&[String]>) -> String {
        mycel_doc_model::to_typst(&convert(text, present).doc).map_or_default(|s| s.source)
    }

    #[test]
    fn image_should_become_its_alt_text_when_its_file_was_not_imported() {
        assert_eq!(typst("![The logo](logo.png)\n", Some(&[])), "_\\[The logo\\]_\n");
    }

    #[test]
    fn image_should_stay_when_its_file_was_imported() {
        let present = ["img/a b.png".to_string()];
        assert_eq!(typst("![](./img/a%20b.png)\n", Some(&present)), "#image(\"img/a b.png\")\n");
    }

    #[test]
    fn image_should_stay_when_the_files_are_unknown() {
        assert_eq!(typst("![](logo.png)\n", None), "#image(\"logo.png\")\n");
    }

    #[test]
    fn convert_should_list_the_images_the_document_refers_to() {
        let converted = convert("![](a.png) ![](https://x.org/b.png) ![](a.png)\n", None);
        assert_eq!(converted.references, vec!["a.png".to_string()]);
    }

    #[test]
    fn convert_should_note_an_image_that_was_not_imported() {
        let converted = convert("![](logo.png)\n", Some(&[]));
        assert_eq!(converted.notes, vec!["image logo.png wasn't imported with it".to_string()]);
    }
}
