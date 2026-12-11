//! Blocks → Typst markup.
//!
//! The output is plain Typst that compiles without Mycel. Every block's byte
//! range is recorded in a [`BlockSpan`] so the preview can map a click (via
//! Typst's source positions) back to the block that produced it.

use serde::{Deserialize, Serialize};

use crate::model::{Closure, DocumentSet, FnArg, Mark, Node, Template, kind, mark};

/// The result of [`to_typst`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Serialized {
    /// The Typst source.
    pub source: String,
    /// Byte range of every serialized block, in document order (parents
    /// after their children).
    pub spans: Vec<BlockSpan>,
}

/// Where a block ended up in the Typst source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockSpan {
    /// Child indices from the document root to the block.
    pub path: Vec<usize>,
    /// The block's `id` attribute, if the editor assigned one.
    pub id: Option<String>,
    /// Start byte offset (inclusive).
    pub start: usize,
    /// End byte offset (exclusive).
    pub end: usize,
}

/// Why a document could not be serialized.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SerializeError {
    /// The root node is not a `doc`.
    #[error("expected a `doc` node at the root, found `{0}`")]
    NotADocument(String),
    /// A node type this serializer does not know.
    #[error("unknown node type `{kind}` at {path:?}")]
    UnknownNode {
        /// The node type.
        kind: String,
        /// Child indices from the root.
        path: Vec<usize>,
    },
    /// The `template` attribute of the document is malformed.
    #[error("invalid template attribute: {0}")]
    InvalidTemplate(String),
}

/// Serialize a `doc` node to Typst.
///
/// # Errors
/// Fails if the root is not a `doc`, a node type is unknown, or the template
/// attribute is malformed.
pub fn to_typst(doc: &Node) -> Result<Serialized, SerializeError> {
    if doc.kind != kind::DOC {
        return Err(SerializeError::NotADocument(doc.kind.clone()));
    }
    let mut w = Writer::default();
    if let Some(value) = doc.attrs.get("template").filter(|v| !v.is_null()) {
        let template: Template = serde_json::from_value(value.clone())
            .map_err(|e| SerializeError::InvalidTemplate(e.to_string()))?;
        w.template(&template);
    }
    w.blocks(&doc.content, &mut Vec::new())?;
    if !w.out.ends_with('\n') {
        w.out.push('\n');
    }
    Ok(Serialized { source: w.out, spans: w.spans })
}

/// What the last emitted token was, to avoid accidental continuation of an
/// embedded code expression (`#strong[x].y` would be a field access).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum After {
    #[default]
    Markup,
    /// Code ending in `)` or `]`: a following `(`, `[` or `.` would continue it.
    Code,
    /// Code ending in an identifier character: identifier characters continue it too.
    CodeIdent,
}

#[derive(Default)]
struct Writer {
    out: String,
    indent: usize,
    spans: Vec<BlockSpan>,
    after: After,
    /// Whether the next text starts a line (where `- `, `= `, `1. ` are markers).
    line_start: bool,
}

/// A list's marker style.
#[derive(Clone, Copy)]
enum ListStyle {
    Bullet,
    Ordered(u64),
    Task,
}

impl Writer {
    /// Push text that contains no newlines, verbatim.
    fn raw(&mut self, s: &str) {
        self.out.push_str(s);
        self.after = After::Markup;
        self.line_start = false;
    }

    /// Push code (possibly multi-line, continuation lines get indented).
    fn code(&mut self, s: &str) {
        self.lines(s);
        self.after = match s.chars().last() {
            Some(c) if is_ident_continue(c) => After::CodeIdent,
            Some(_) => After::Code,
            None => self.after,
        };
        self.line_start = false;
    }

    /// Push possibly multi-line text verbatim, indenting continuation lines.
    fn lines(&mut self, s: &str) {
        for (i, line) in s.split('\n').enumerate() {
            if i > 0 {
                self.newline();
            }
            self.out.push_str(line);
        }
        self.after = After::Markup;
    }

    fn newline(&mut self) {
        self.out.push('\n');
        self.out.extend(std::iter::repeat_n(' ', self.indent));
        self.after = After::Markup;
        self.line_start = true;
    }

    fn blank_line(&mut self) {
        self.out.push('\n');
        self.newline();
    }

    /// One verbatim setup statement of the template header, on its own line;
    /// an empty one is a blank line.
    fn preamble_line(&mut self, line: &str) {
        if !line.is_empty() {
            self.code(line);
        }
        self.newline();
    }

    /// Preamble statements `range`, with the header's `#set document(..)`
    /// before the one at its place (then `None`).
    fn preamble_part(&mut self, t: &Template, range: std::ops::Range<usize>, document: &mut Option<&DocumentSet>) {
        for index in range {
            if let Some(set) = document.filter(|set| set.at == index) {
                *document = None;
                self.document_set(set);
            }
            self.preamble_line(&t.preamble[index]);
        }
    }

    /// `#set document(..)`: on one line, or one argument per line as read.
    fn document_set(&mut self, set: &DocumentSet) {
        if set.multiline || !set.args_end.is_empty() || set.args.iter().any(|arg| !arg.comments.is_empty() || arg.note.is_some()) {
            self.code("#set document(");
            self.header_args(set.args.iter(), &set.args_end);
        } else {
            self.code(&format!("#set document({})", format_args(&set.args)));
        }
        self.newline();
    }

    /// `#show: doc => conf(.., doc, ..)`: the body goes back where it was
    /// among the arguments, one argument per line as with `.with(..)`.
    fn closure_show(&mut self, function: &str, t: &Template, closure: &Closure) {
        let param = &closure.param;
        if t.args.is_empty() {
            self.code(&format!("#show: {param} => {function}({param})"));
            return;
        }
        let at = closure.at.min(t.args.len());
        let body = FnArg::positional(param.clone());
        self.code(&format!("#show: {param} => {function}("));
        self.header_args(t.args[..at].iter().chain(std::iter::once(&body)).chain(&t.args[at..]), &t.args_end);
    }

    /// The arguments of a template call, one per line with the comments
    /// around them, then the closing `)`. A value's continuation lines are
    /// written as they came: indenting them would change a multi-line string
    /// and grow with every save.
    fn header_args<'a>(&mut self, args: impl Iterator<Item = &'a FnArg>, end: &[String]) {
        self.indent += 2;
        for arg in args {
            for comment in &arg.comments {
                self.newline();
                self.verbatim(comment);
            }
            self.newline();
            self.verbatim(&format!("{},", format_arg(arg)));
            if let Some(note) = &arg.note {
                self.verbatim(note);
            }
        }
        for comment in end {
            self.newline();
            self.verbatim(comment);
        }
        self.indent -= 2;
        self.newline();
        self.code(")");
    }

    /// Code copied from the source: continuation lines keep their own
    /// indentation.
    fn verbatim(&mut self, s: &str) {
        self.out.push_str(s);
        self.after = After::Code;
        self.line_start = false;
    }

    fn template(&mut self, t: &Template) {
        let package = typst_str(&t.package);
        let (import, function) = match &t.module {
            // Items through a module need `as` (`#import "@x" as t: a`).
            Some(module) if !t.items.is_empty() => (
                format!("#import {package} as {module}: {}", t.items.join(", ")),
                format!("{module}.{}", t.name),
            ),
            // Bare when that binds the same name (Typst's own rule decides).
            Some(module) if bare_import_name(&package).as_deref() == Some(module.as_str()) => {
                (format!("#import {package}"), format!("{module}.{}", t.name))
            }
            Some(module) => (format!("#import {package} as {module}"), format!("{module}.{}", t.name)),
            None => {
                let items = if t.items.is_empty() { t.name.clone() } else { t.items.join(", ") };
                (format!("#import {package}: {items}"), t.name.clone())
            }
        };
        let import_at = t.import_at.min(t.preamble.len());
        let mut document = t.document.as_ref();
        self.preamble_part(t, 0..import_at, &mut document);
        // A template the document defines has no import.
        if !t.package.is_empty() {
            self.code(&import);
            self.newline();
        }
        let class_at = t.class.as_ref().map_or(t.preamble.len(), |class| class.at.clamp(import_at, t.preamble.len()));
        self.preamble_part(t, import_at..class_at, &mut document);
        // Last in the setup: right before the show rule (a class's `#let` first).
        if t.class.is_none()
            && let Some(set) = document.take()
        {
            self.document_set(set);
        }
        if let Some(class) = &t.class {
            self.verbatim(&format!("#let {} = {function}(", class.pattern));
            if t.args.is_empty() && t.args_end.is_empty() {
                self.code(")");
            } else {
                self.header_args(t.args.iter(), &t.args_end);
            }
            self.newline();
            self.preamble_part(t, class_at..t.preamble.len(), &mut document);
            if let Some(set) = document.take() {
                self.document_set(set);
            }
            self.verbatim(&format!("#show: {}", class.show));
        } else if let Some(closure) = &t.closure {
            self.closure_show(&function, t, closure);
        } else if t.args.is_empty() {
            self.code(&format!("#show: {function}"));
        } else {
            self.code(&format!("#show: {function}.with("));
            self.header_args(t.args.iter(), &t.args_end);
        }
        self.out.push('\n');
        self.after = After::Markup;
    }

    fn blocks(&mut self, nodes: &[Node], path: &mut Vec<usize>) -> Result<(), SerializeError> {
        let mut previous: Option<&Node> = None;
        for (i, node) in nodes.iter().enumerate() {
            if is_empty_paragraph(node) {
                continue;
            }
            match previous {
                // Only the template header ends in a bare newline: add a blank line.
                None if self.out.ends_with('\n') => self.out.push('\n'),
                None => {}
                // `tight`: the source had a single newline here, which Typst
                // treats differently from a paragraph break.
                Some(prev) if prev.bool_attr("tight") => self.newline(),
                Some(_) => self.blank_line(),
            }
            previous = Some(node);
            path.push(i);
            self.block(node, path)?;
            path.pop();
        }
        Ok(())
    }

    fn block(&mut self, node: &Node, path: &mut Vec<usize>) -> Result<(), SerializeError> {
        let start = self.out.len();
        self.line_start = true;
        match node.kind.as_str() {
            kind::PARAGRAPH => self.inline(&node.content),
            kind::HEADING => {
                let level = node.u64_attr("level").unwrap_or(1).clamp(1, 6);
                let args = node_args(node);
                if args.is_empty() {
                    self.raw(&"=".repeat(usize::try_from(level).unwrap_or(1)));
                    self.raw(" ");
                    self.line_start = true;
                    self.inline(&node.content);
                } else {
                    // `#heading(numbering: none)[..]`: the level goes in its
                    // `level:` argument, which is added when it isn't 1.
                    let mut args = args;
                    match args.iter_mut().find(|arg| arg.name.as_deref() == Some("level")) {
                        Some(arg) => arg.value = level.to_string(),
                        None if level != 1 => args.insert(0, FnArg::named("level", level.to_string())),
                        None => {}
                    }
                    self.code(&format!("#heading({})[", format_args(&args)));
                    self.line_start = true;
                    self.inline(&node.content);
                    self.code("]");
                }
            }
            // Without text of its own, the title `set document` gives.
            kind::TITLE if node.content.is_empty() => self.code("#title()"),
            kind::TITLE => {
                self.code("#title[");
                self.line_start = true;
                self.inline(&node.content);
                self.code("]");
            }
            kind::BULLET_LIST => self.list(node, ListStyle::Bullet, path)?,
            kind::ORDERED_LIST => {
                self.list(node, ListStyle::Ordered(node.u64_attr("start").unwrap_or(1)), path)?;
            }
            kind::TASK_LIST => self.list(node, ListStyle::Task, path)?,
            kind::BLOCKQUOTE => {
                // Read from `#quote(attribution: ..)[..]`, it keeps its
                // arguments. None (an editor may hold `[]` for "none") is
                // Mycel's own block quote.
                let args = format_args(&node_args(node));
                if args.is_empty() {
                    self.code("#quote(block: true)[");
                } else {
                    self.code(&format!("#quote({args})["));
                }
                self.call_body(node, path)?;
                self.code("]");
            }
            kind::CODE_BLOCK => self.code_block(node),
            // Typst's divider (0.15), which templates style; one read as a
            // full-width line stays one.
            kind::HORIZONTAL_RULE if node.str_attr("form") == Some("line") => self.code("#line(length: 100%)"),
            kind::HORIZONTAL_RULE => self.code("#divider()"),
            kind::IMAGE => self.image(node),
            kind::MATH_BLOCK => {
                let src = node.str_attr("src").unwrap_or_default().trim();
                self.lines(&format!("$ {src} $"));
            }
            kind::RAW_TYPST => self.code(node.str_attr("source").unwrap_or_default()),
            kind::FUNCTION_BLOCK => self.function(node, path)?,
            kind::TABLE => self.table(node, path),
            other => {
                return Err(SerializeError::UnknownNode { kind: other.into(), path: path.clone() });
            }
        }
        if let Some(label) = node.str_attr("label").filter(|l| l.starts_with('<')) {
            self.raw(" ");
            self.raw(label);
        }
        self.spans.push(BlockSpan {
            path: path.clone(),
            id: node.str_attr("id").map(str::to_string),
            start,
            end: self.out.len(),
        });
        Ok(())
    }

    /// Nested block content between `[` and `]`.
    fn body(&mut self, content: &[Node], path: &mut Vec<usize>) -> Result<(), SerializeError> {
        if content.iter().all(is_empty_paragraph) {
            return Ok(());
        }
        self.indent += 2;
        self.newline();
        self.blocks(content, path)?;
        self.indent -= 2;
        self.newline();
        Ok(())
    }

    fn list(
        &mut self,
        node: &Node,
        style: ListStyle,
        path: &mut Vec<usize>,
    ) -> Result<(), SerializeError> {
        for (i, item) in node.content.iter().enumerate() {
            if i > 0 {
                self.newline();
            }
            let marker = match style {
                ListStyle::Bullet => "- ".to_string(),
                ListStyle::Ordered(1) => "+ ".to_string(),
                ListStyle::Ordered(start) => format!("{}. ", start + i as u64),
                ListStyle::Task if item.bool_attr("checked") => "- [x] ".to_string(),
                ListStyle::Task => "- [ ] ".to_string(),
            };
            let start = self.out.len();
            self.raw(&marker);
            path.push(i);
            self.list_item(item, path)?;
            self.spans.push(BlockSpan {
                path: path.clone(),
                id: item.str_attr("id").map(str::to_string),
                start,
                end: self.out.len(),
            });
            path.pop();
        }
        Ok(())
    }

    fn list_item(&mut self, item: &Node, path: &mut Vec<usize>) -> Result<(), SerializeError> {
        self.indent += 2;
        // Whether something has been written after the marker yet.
        let mut wrote = false;
        let mut previous: Option<&Node> = None;
        for (i, child) in item.content.iter().enumerate() {
            if i == 0 && child.kind == kind::PARAGRAPH {
                // The first paragraph sits on the marker line.
                self.line_start = true;
                self.inline(&child.content);
                wrote = !child.content.is_empty();
                previous = Some(child);
                continue;
            }
            if is_empty_paragraph(child) {
                continue;
            }
            let tight = previous.is_some_and(|p| p.bool_attr("tight"));
            if !wrote || is_list(child) || tight {
                self.newline();
            } else {
                self.blank_line();
            }
            wrote = true;
            previous = Some(child);
            path.push(i);
            self.block(child, path)?;
            path.pop();
        }
        self.indent -= 2;
        Ok(())
    }

    fn code_block(&mut self, node: &Node) {
        let text: String = node.content.iter().filter_map(|n| n.text.as_deref()).collect();
        let longest_run = text
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or(0);
        let fence = "`".repeat((longest_run + 1).max(3));
        let lang = node.str_attr("language").unwrap_or_default();
        self.raw(&format!("{fence}{lang}"));
        self.newline();
        self.lines(&text);
        self.newline();
        self.raw(&fence);
    }

    fn image(&mut self, node: &Node) {
        let mut call = format!("#image({}", typst_str(node.str_attr("src").unwrap_or_default()));
        if let Some(alt) = node.str_attr("alt").filter(|a| !a.is_empty()) {
            call.push_str(", alt: ");
            call.push_str(&typst_str(alt));
        }
        if let Some(width) = node.str_attr("width").filter(|w| !w.is_empty()) {
            call.push_str(", width: ");
            call.push_str(width);
        }
        call.push(')');
        self.code(&call);
    }

    fn function(&mut self, node: &Node, path: &mut Vec<usize>) -> Result<(), SerializeError> {
        let name = node.str_attr("name").unwrap_or("none");
        let args = format_args(&node_args(node));
        let has_body = node.bool_attr("hasBody");
        let call = match (args.is_empty(), has_body) {
            (true, true) => format!("#{name}["),
            (_, true) => format!("#{name}({args})["),
            (_, false) => format!("#{name}({args})"),
        };
        self.code(&call);
        if has_body {
            self.call_body(node, path)?;
            self.code("]");
        }
        Ok(())
    }

    /// A call's body between its `[` and `]`.
    fn call_body(&mut self, node: &Node, path: &mut Vec<usize>) -> Result<(), SerializeError> {
        let paragraphs: Vec<&Node> = node.content.iter().filter(|n| !is_empty_paragraph(n)).collect();
        match paragraphs.as_slice() {
            // A one-line body stays on one line: `#align(right)[text]`.
            [] if node.bool_attr("inline") => {}
            [only] if node.bool_attr("inline") && only.kind == kind::PARAGRAPH => {
                self.line_start = true;
                self.inline(&only.content);
            }
            _ => self.body(&node.content, path)?,
        }
        Ok(())
    }

    /// `#table(..)`: `columns`, the other named arguments, the leading header
    /// rows in `table.header(..)`, then one line per row. The column count
    /// comes from the rows, so adding or removing a column keeps the call
    /// valid; listed track sizes are padded with `auto` or cut to fit.
    fn table(&mut self, node: &Node, path: &mut Vec<usize>) {
        let count = node.content.iter().map(row_width).max().unwrap_or(1).max(1);
        let gaps = row_gaps(&node.content, count);
        let columns = match node.attrs.get("columns").and_then(serde_json::Value::as_array) {
            Some(tracks) => {
                let mut tracks: Vec<&str> = tracks.iter().map(|t| t.as_str().unwrap_or("auto")).collect();
                tracks.resize(count, "auto");
                if count == 1 { format!("({},)", tracks[0]) } else { format!("({})", tracks.join(", ")) }
            }
            None => count.to_string(),
        };
        let args: Vec<FnArg> =
            node.attrs.get("args").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        let headers = node
            .content
            .iter()
            .take_while(|row| !row.content.is_empty() && row.content.iter().all(|c| c.kind == kind::TABLE_HEADER))
            .count()
            // A table of only header rows keeps its last row as the body.
            .min(node.content.len().saturating_sub(1));

        self.code("#table(");
        self.indent += 2;
        self.newline();
        self.code(&format!("columns: {columns},"));
        for arg in &args {
            self.newline();
            self.code(&format!("{},", format_arg(arg)));
        }
        if headers > 0 {
            self.newline();
            self.code("table.header(");
            if headers == 1 {
                self.table_row(&node.content[0], path, 0, gaps[0]);
            } else {
                self.indent += 2;
                for (r, row) in node.content[..headers].iter().enumerate() {
                    self.newline();
                    self.table_row(row, path, r, gaps[r]);
                    self.code(",");
                }
                self.indent -= 2;
                self.newline();
            }
            self.code("),");
        }
        for (r, row) in node.content.iter().enumerate().skip(headers) {
            self.newline();
            self.table_row(row, path, r, gaps[r]);
            self.code(",");
        }
        self.indent -= 2;
        self.newline();
        self.code(")");
    }

    /// One row's cells, separated by `, `, with a span for the row, each cell
    /// and each cell paragraph.
    fn table_row(&mut self, row: &Node, path: &mut Vec<usize>, index: usize, gaps: usize) {
        path.push(index);
        let start = self.out.len();
        for (c, cell) in row.content.iter().enumerate() {
            if c > 0 {
                self.raw(", ");
            }
            path.push(c);
            self.table_cell(cell, path);
            path.pop();
        }
        // A short row would let Typst's auto-placement pull the next row's
        // cells up into it.
        for pad in 0..gaps {
            self.raw(if pad == 0 && row.content.is_empty() { "[]" } else { ", []" });
        }
        self.push_span(row, path, start);
        path.pop();
    }

    fn table_cell(&mut self, cell: &Node, path: &mut Vec<usize>) {
        let start = self.out.len();
        let spans: Vec<String> = ["colspan", "rowspan"]
            .into_iter()
            .filter_map(|name| cell.u64_attr(name).filter(|&n| n > 1).map(|n| format!("{name}: {n}")))
            .collect();
        if spans.is_empty() {
            self.code("[");
        } else {
            self.code(&format!("table.cell({})[", spans.join(", ")));
        }
        let mut first = true;
        for (p, paragraph) in cell.content.iter().enumerate() {
            if is_empty_paragraph(paragraph) {
                continue;
            }
            // Paragraphs in a cell are split by a blank line, as anywhere.
            if !first {
                self.blank_line();
            }
            first = false;
            path.push(p);
            let para_start = self.out.len();
            self.line_start = true;
            self.inline(&paragraph.content);
            // A line break ending the cell is written `\`: keep it from
            // escaping the closing `]`.
            if paragraph.content.last().is_some_and(|n| n.kind == kind::HARD_BREAK) {
                self.raw(" ");
            }
            self.push_span(paragraph, path, para_start);
            path.pop();
        }
        self.code("]");
        self.push_span(cell, path, start);
    }

    fn push_span(&mut self, node: &Node, path: &[usize], start: usize) {
        self.spans.push(BlockSpan {
            path: path.to_vec(),
            id: node.str_attr("id").map(str::to_string),
            start,
            end: self.out.len(),
        });
    }

    // ---- inline content -------------------------------------------------

    fn inline(&mut self, nodes: &[Node]) {
        let tree = build_inline_tree(nodes);
        self.inline_items(&tree, None);
    }

    fn inline_items(&mut self, items: &[Inline<'_>], next_outside: Option<char>) {
        for (i, item) in items.iter().enumerate() {
            let next = items.get(i + 1).and_then(Inline::first_char).or(next_outside);
            self.inline_item(item, next);
        }
    }

    fn inline_item(&mut self, item: &Inline<'_>, next: Option<char>) {
        match item {
            Inline::Text(text) => self.text(text, next),
            // A line break ending the paragraph: the block separator supplies
            // the newline.
            Inline::Atom(node) if node.kind == kind::HARD_BREAK && next.is_none() => self.raw("\\"),
            Inline::Atom(node) => self.atom(node),
            Inline::Mark(mark, children) => self.mark(mark, children, next),
        }
    }

    fn atom(&mut self, node: &Node) {
        match node.kind.as_str() {
            kind::HARD_BREAK => {
                self.raw("\\");
                self.newline();
            }
            kind::MATH_INLINE => {
                let src = node.str_attr("src").unwrap_or_default().trim();
                if !src.is_empty() {
                    self.raw(&format!("${src}$"));
                }
            }
            kind::RAW_INLINE => {
                let src = node.str_attr("source").unwrap_or_default();
                self.code(src);
                // A line comment swallows the rest of the line, and statements
                // (`#set`, `#let`, …) must end their line too.
                if src.starts_with("//") || is_statement(src) {
                    self.newline();
                    self.line_start = false;
                }
            }
            _ => {}
        }
    }

    fn mark(&mut self, mark: &Mark, children: &[Inline<'_>], next: Option<char>) {
        match mark.kind.as_str() {
            mark::BOLD | mark::ITALIC => {
                let (delim, func) =
                    if mark.kind == mark::BOLD { ("*", "strong") } else { ("_", "emph") };
                if self.can_delimit(children, next) {
                    self.raw(delim);
                    self.inline_items(children, delim.chars().next());
                    self.raw(delim);
                } else {
                    self.wrap(func, children);
                }
            }
            mark::UNDERLINE => self.wrap("underline", children),
            mark::STRIKE => self.wrap("strike", children),
            mark::COLOR => match mark.attr_str("color") {
                Some(color) => self.wrap_call(&format!("#text({color})["), children),
                None => self.inline_items(children, next),
            },
            mark::HIGHLIGHT => match mark.attr_str("fill") {
                Some(fill) => self.wrap_call(&format!("#highlight(fill: {fill})["), children),
                None => self.wrap("highlight", children),
            },
            mark::SMALLCAPS => self.wrap("smallcaps", children),
            mark::SUB => self.wrap("sub", children),
            mark::SUPER => self.wrap("super", children),
            mark::CODE => {
                let text = plain_text(children);
                if text.is_empty() || text.contains('`') {
                    self.code(&format!("#raw({})", typst_str(&text)));
                } else {
                    self.raw(&format!("`{text}`"));
                }
            }
            mark::LINK => {
                let href = mark.href().unwrap_or_default();
                let bare = plain_text(children) == href
                    && (href.starts_with("http://") || href.starts_with("https://"))
                    && next.is_none_or(char::is_whitespace)
                    && children.iter().all(|c| matches!(c, Inline::Text(_)));
                if bare {
                    self.raw(href);
                } else {
                    self.code(&format!("#link({})[", typst_str(href)));
                    self.line_start = true;
                    self.inline_items(children, Some(']'));
                    self.code("]");
                }
            }
            // Unknown marks are dropped; their content is kept.
            _ => self.inline_items(children, next),
        }
    }

    /// `#func[children]`.
    fn wrap(&mut self, func: &str, children: &[Inline<'_>]) {
        self.wrap_call(&format!("#{func}["), children);
    }

    /// `head` (a call up to its body's `[`), then `children]`.
    fn wrap_call(&mut self, head: &str, children: &[Inline<'_>]) {
        self.code(head);
        // The start of a content block parses like the start of a line.
        self.line_start = true;
        self.inline_items(children, Some(']'));
        self.code("]");
    }

    /// Whether `*..*` / `_.._` work here: the delimiters must not sit inside a
    /// word (see the Typst lexer's `in_word`) and the content must not start or
    /// end with whitespace.
    fn can_delimit(&self, children: &[Inline<'_>], next: Option<char>) -> bool {
        let text = plain_text(children);
        let (Some(first), Some(last)) = (text.chars().next(), text.chars().last()) else {
            return false;
        };
        let prev = self.out.chars().last();
        let opens_in_word = is_wordy(prev) && is_wordy(Some(first));
        let closes_in_word = is_wordy(Some(last)) && is_wordy(next);
        !first.is_whitespace() && !last.is_whitespace() && !opens_in_word && !closes_in_word
    }

    fn text(&mut self, text: &str, next: Option<char>) {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return;
        }
        let escape_dot_at = self.line_start.then(|| numbered_marker_dot(&chars)).flatten();
        let line_marker = self.line_start && is_line_marker(&chars, next);
        for (i, &c) in chars.iter().enumerate() {
            // Prefer Typst's readable shorthands for invisible characters.
            match c {
                '\u{a0}' => {
                    self.out.push('~');
                    continue;
                }
                '\u{ad}' => {
                    self.out.push_str("-?");
                    continue;
                }
                _ => {}
            }
            let c = if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c };
            let after_next = chars.get(i + 1).copied().or(next);
            let mut escape = match c {
                '\\' | '#' | '[' | ']' | '$' | '`' | '*' | '_' | '~' | '<' | '@' => true,
                // `//` and `/*` start comments; `*/` (after a strong
                // delimiter) ends one.
                '/' => matches!(after_next, Some('/' | '*')) || (i == 0 && self.out.ends_with('*')),
                // `--`, `-?` and `-1` are shorthands; `...` is one too.
                '-' => matches!(after_next, Some('-' | '?')) || after_next.is_some_and(|n| n.is_ascii_digit()),
                '.' => chars.get(i + 1) == Some(&'.') && chars.get(i + 2) == Some(&'.'),
                'h' => {
                    let rest: String = chars[i + 1..].iter().take(7).collect();
                    rest.starts_with("ttp://") || rest.starts_with("ttps://")
                }
                _ => false,
            };
            if i == 0 {
                escape |= match self.after {
                    After::Markup => false,
                    After::Code => matches!(c, '(' | '[' | '.'),
                    After::CodeIdent => matches!(c, '(' | '[' | '.') || is_ident_continue(c),
                };
                escape |= line_marker;
            }
            escape |= escape_dot_at == Some(i);
            if escape {
                self.out.push('\\');
            }
            self.out.push(c);
        }
        self.after = After::Markup;
        self.line_start = false;
    }
}

/// Inline content as a tree of mark spans.
enum Inline<'a> {
    Text(&'a str),
    Atom(&'a Node),
    Mark(&'a Mark, Vec<Inline<'a>>),
}

impl Inline<'_> {
    /// The first character this item renders to, for word-boundary checks.
    /// Only text can start with a word character; everything else starts with
    /// a delimiter (`*`, `#`, `$`, `\`, …).
    fn first_char(&self) -> Option<char> {
        match self {
            Inline::Text(t) => t.chars().next(),
            Inline::Atom(_) => Some('#'),
            Inline::Mark(..) => Some('*'),
        }
    }
}

/// Group consecutive inline nodes by their (sorted) marks into a tree.
fn build_inline_tree(nodes: &[Node]) -> Vec<Inline<'_>> {
    fn close<'a>(stack: &mut Vec<(&'a Mark, Vec<Inline<'a>>)>, root: &mut Vec<Inline<'a>>) {
        if let Some((mark, children)) = stack.pop() {
            let item = Inline::Mark(mark, children);
            match stack.last_mut() {
                Some((_, parent)) => parent.push(item),
                None => root.push(item),
            }
        }
    }

    let mut root = Vec::new();
    let mut stack: Vec<(&Mark, Vec<Inline<'_>>)> = Vec::new();
    for node in nodes {
        let mut marks: Vec<&Mark> = node.marks.iter().collect();
        marks.sort_by_key(|m| m.rank());
        let common = stack.iter().zip(&marks).take_while(|((open, _), m)| *open == **m).count();
        while stack.len() > common {
            close(&mut stack, &mut root);
        }
        for mark in &marks[common..] {
            stack.push((mark, Vec::new()));
        }
        let leaf = match &node.text {
            Some(text) if node.kind == kind::TEXT => Inline::Text(text),
            _ => Inline::Atom(node),
        };
        match stack.last_mut() {
            Some((_, children)) => children.push(leaf),
            None => root.push(leaf),
        }
    }
    while !stack.is_empty() {
        close(&mut stack, &mut root);
    }
    root
}

/// The text content of inline items, with atoms approximated as `#`.
fn plain_text(items: &[Inline<'_>]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Inline::Text(t) => out.push_str(t),
            Inline::Atom(_) => out.push('#'),
            Inline::Mark(_, children) => out.push_str(&plain_text(children)),
        }
    }
    out
}

/// Whether `chars` would start a heading, list, enum or term item at the
/// start of a line (`= `, `- `, `+ `, `/ `).
fn is_line_marker(chars: &[char], next: Option<char>) -> bool {
    let at = |i: usize| chars.get(i).copied().or(if i == chars.len() { next } else { None });
    let space_or_end = |c: Option<char>| c.is_none_or(char::is_whitespace);
    match chars.first() {
        Some('=') => {
            let run = chars.iter().take_while(|&&c| c == '=').count();
            space_or_end(at(run))
        }
        Some('-' | '+' | '/') => space_or_end(at(1)),
        _ => false,
    }
}

/// For text like `12. foo` at a line start, the index of the `.` that would
/// make it a numbered list marker.
fn numbered_marker_dot(chars: &[char]) -> Option<usize> {
    let digits = chars.iter().take_while(|c| c.is_ascii_digit()).count();
    (digits > 0
        && chars.get(digits) == Some(&'.')
        && chars.get(digits + 1).is_none_or(|c| c.is_whitespace()))
    .then_some(digits)
}

/// Whether raw inline code is a statement that must end its line.
fn is_statement(src: &str) -> bool {
    ["#set ", "#show", "#let ", "#import ", "#include "].iter().any(|p| src.starts_with(p))
}

fn is_wordy(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// A table cell's `colspan` or `rowspan` (at least 1).
fn cell_span(cell: &Node, name: &str) -> usize {
    cell.u64_attr(name).and_then(|n| usize::try_from(n).ok()).unwrap_or(1).max(1)
}

/// The columns a table row's own cells cover: their `colspan`s added up.
fn row_width(row: &Node) -> usize {
    row.content.iter().map(|cell| cell_span(cell, "colspan")).sum()
}

/// For each row, the empty cells it needs to be full: the columns that
/// neither its cells nor a rowspan from a row above take. Without them,
/// Typst's auto-placement would pull the next row's cells up.
fn row_gaps(rows: &[Node], columns: usize) -> Vec<usize> {
    // Per column: for how many rows, from the current one, a cell above
    // still covers it.
    let mut above = vec![0_usize; columns];
    rows.iter()
        .map(|row| {
            let mut taken: Vec<bool> = above.iter().map(|n| *n > 0).collect();
            for cell in &row.content {
                let Some(start) = taken.iter().position(|t| !t) else { break };
                let end = (start + cell_span(cell, "colspan")).min(columns);
                for c in start..end {
                    taken[c] = true;
                    above[c] = cell_span(cell, "rowspan");
                }
            }
            for n in &mut above {
                *n = n.saturating_sub(1);
            }
            taken.iter().filter(|t| !**t).count()
        })
        .collect()
}

fn is_empty_paragraph(node: &Node) -> bool {
    node.kind == kind::PARAGRAPH && node.content.is_empty()
}

fn is_list(node: &Node) -> bool {
    matches!(node.kind.as_str(), kind::BULLET_LIST | kind::ORDERED_LIST | kind::TASK_LIST)
}

fn format_arg(arg: &FnArg) -> String {
    match &arg.name {
        Some(name) => format!("{name}: {}", arg.value),
        None => arg.value.clone(),
    }
}

/// Arguments on one line, `a, name: b`.
fn format_args(args: &[FnArg]) -> String {
    args.iter().map(format_arg).collect::<Vec<_>>().join(", ")
}

/// A node's `args` attribute ([`FnArg`] list); none when missing.
fn node_args(node: &Node) -> Vec<FnArg> {
    node.attrs.get("args").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// The name `#import <source>` binds without `as` (`source` is a Typst
/// string literal), by Typst's own rule; `None` when a bare import of it is
/// an error.
fn bare_import_name(source: &str) -> Option<String> {
    use typst_syntax::ast::ModuleImport;
    typst_syntax::parse_code(&format!("import {source}"))
        .children()
        .find_map(typst_syntax::SyntaxNode::cast::<ModuleImport>)
        .and_then(|import| import.bare_name().ok())
        .map(|name| name.to_string())
}

/// A Typst string literal.
fn typst_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
