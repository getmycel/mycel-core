//! The node tree, shaped exactly like Tiptap/ProseMirror JSON.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Node type names. They match the Tiptap extension names in `@mycel/editor`.
pub mod kind {
    /// The root node. Attribute `template` holds a [`super::Template`].
    pub const DOC: &str = "doc";
    /// A paragraph of inline content.
    pub const PARAGRAPH: &str = "paragraph";
    /// Inline text; carries `text` and `marks`.
    pub const TEXT: &str = "text";
    /// A heading; attribute `level` (1–6).
    pub const HEADING: &str = "heading";
    /// The document's title as Typst 0.15 prints it: `#title[..]` with its
    /// inline content, or `#title()` (the title `set document(title: ..)`
    /// gives) while it has none.
    pub const TITLE: &str = "title";
    /// A bulleted list of `listItem`s.
    pub const BULLET_LIST: &str = "bulletList";
    /// A numbered list of `listItem`s; attribute `start`.
    pub const ORDERED_LIST: &str = "orderedList";
    /// An item of a bulleted or numbered list.
    pub const LIST_ITEM: &str = "listItem";
    /// A list of `taskItem`s.
    pub const TASK_LIST: &str = "taskList";
    /// A checkbox item; attribute `checked`.
    pub const TASK_ITEM: &str = "taskItem";
    /// A block quote.
    pub const BLOCKQUOTE: &str = "blockquote";
    /// A code block; attribute `language`, text content.
    pub const CODE_BLOCK: &str = "codeBlock";
    /// A horizontal rule.
    pub const HORIZONTAL_RULE: &str = "horizontalRule";
    /// A line break inside a paragraph.
    pub const HARD_BREAK: &str = "hardBreak";
    /// An image; attributes `src`, `alt`, `width`.
    pub const IMAGE: &str = "image";
    /// Display math; attribute `src` holds Typst math.
    pub const MATH_BLOCK: &str = "mathBlock";
    /// Inline math; attribute `src` holds Typst math.
    pub const MATH_INLINE: &str = "mathInline";
    /// Verbatim Typst at block level; attribute `source`.
    pub const RAW_TYPST: &str = "rawTypst";
    /// Verbatim Typst inside a paragraph; attribute `source`.
    pub const RAW_INLINE: &str = "rawInline";
    /// A call to a (package) function, e.g. `#theorem(name: "T")[body]`.
    /// Attributes `name`, `args` ([`super::FnArg`] list) and `hasBody`;
    /// the body is the node's block content.
    pub const FUNCTION_BLOCK: &str = "functionBlock";
    /// A `#table(..)` of [`TABLE_ROW`]s. Attribute `columns`: a count, or an
    /// array of track sizes as Typst code (`["1fr", "auto"]`); attribute
    /// `args`: the call's other named arguments ([`super::FnArg`] list),
    /// verbatim. Leading rows of [`TABLE_HEADER`] cells are its
    /// `table.header(..)`.
    pub const TABLE: &str = "table";
    /// A row of [`TABLE_CELL`]s and [`TABLE_HEADER`]s.
    pub const TABLE_ROW: &str = "tableRow";
    /// A table cell holding paragraphs; attribute `colspan` (default 1).
    pub const TABLE_CELL: &str = "tableCell";
    /// A cell of the table's header rows; attributes as [`TABLE_CELL`].
    pub const TABLE_HEADER: &str = "tableHeader";
}

/// Mark type names.
pub mod mark {
    /// A hyperlink; attribute `href`.
    pub const LINK: &str = "link";
    /// Strong emphasis.
    pub const BOLD: &str = "bold";
    /// Emphasis.
    pub const ITALIC: &str = "italic";
    /// Underline.
    pub const UNDERLINE: &str = "underline";
    /// Strikethrough.
    pub const STRIKE: &str = "strike";
    /// Inline code.
    pub const CODE: &str = "code";
    /// Text colour, `#text(<color>)[..]`; attribute `color` (Typst code, e.g. `purple`).
    pub const COLOR: &str = "color";
    /// `#highlight[..]`; optional attribute `fill` (Typst code).
    pub const HIGHLIGHT: &str = "highlight";
    /// `#smallcaps[..]`.
    pub const SMALLCAPS: &str = "smallcaps";
    /// Subscript, `#sub[..]`.
    pub const SUB: &str = "sub";
    /// Superscript, `#super[..]`.
    pub const SUPER: &str = "super";

    /// Nesting order when serializing: earlier marks wrap later ones.
    pub(crate) const ORDER: [&str; 11] =
        [LINK, BOLD, ITALIC, UNDERLINE, STRIKE, COLOR, HIGHLIGHT, SMALLCAPS, SUB, SUPER, CODE];
}

/// A node of the document tree.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// The node type, see [`kind`].
    #[serde(rename = "type")]
    pub kind: String,
    /// Node attributes.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attrs: Map<String, Value>,
    /// Child nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<Node>,
    /// Text of a `text` node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Marks of a `text` node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

/// A mark (bold, link, …) applied to a text node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// The mark type, see [`mark`].
    #[serde(rename = "type")]
    pub kind: String,
    /// Mark attributes (`href` for links).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attrs: Map<String, Value>,
}

/// The document template: `#import "<package>": <items>` followed by
/// `#show: <name>.with(<args>)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Package spec, e.g. `@preview/charged-ieee:0.1.4`, or a template file
    /// next to the document, e.g. `template.typ`. Empty for a template the
    /// document defines itself (`#let conf(..) = ..` in the `preamble`),
    /// which has no import.
    pub package: String,
    /// Imported names; `["*"]` for a wildcard import. Empty for a module
    /// import (see `module`).
    pub items: Vec<String>,
    /// For a module import (`#import "@x"` or `#import "@x" as t`), the
    /// name it binds, which the show rule and calls go through (`t.ieee`).
    /// The import is written with `as` only when this isn't the name a bare
    /// import binds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// The template function, e.g. `ieee`; for a module import, its path
    /// inside the module (`ieee`, or `styles.ieee`).
    pub name: String,
    /// Arguments of `.with(...)`.
    #[serde(default)]
    pub args: Vec<FnArg>,
    /// Setup statements written around the import, before the `#show:`,
    /// verbatim and in order: other imports, `#let`, `#set`, selector
    /// `#show` rules and comments. An empty string is a blank line. Order
    /// matters: a `#let` can feed the `.with(..)` arguments, and a `#set`
    /// before the show scopes differently from one after it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preamble: Vec<String>,
    /// How many `preamble` statements come before the template's import.
    #[serde(default, rename = "importAt", skip_serializing_if = "is_zero")]
    pub import_at: usize,
    /// For a show rule written as a closure (`#show: doc => conf(.., doc)`),
    /// its parameter and where the body goes among `args`. `None` for
    /// `#show: conf.with(..)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure: Option<Closure>,
    /// Comment lines after the last argument, before the closing `)`.
    #[serde(default, rename = "argsEnd", skip_serializing_if = "Vec::is_empty")]
    pub args_end: Vec<String>,
    /// For a template function that returns the show rule and page
    /// functions (`#let (doc, cover, ..) = documentclass(..)` then
    /// `#show: doc`): the `#let`'s pattern and the show rule. `args` are the
    /// call's arguments then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Class>,
    /// The setup's `#set document(title: [..], author: ..)`: the document's
    /// metadata, which Typst's `title()` and templates read (Typst 0.15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<DocumentSet>,
}

/// A template header's `#set document(..)`, lifted out of its `preamble`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSet {
    /// Its arguments (`title`, `author`, `keywords`, `date`, ..).
    pub args: Vec<FnArg>,
    /// Comment lines after the last argument, before the closing `)`.
    #[serde(default, rename = "argsEnd", skip_serializing_if = "Vec::is_empty")]
    pub args_end: Vec<String>,
    /// How many `preamble` statements come before it. When the template's
    /// import or a class's `#let` is at the same place, it follows them.
    pub at: usize,
    /// Written one argument per line, as it was read.
    #[serde(default)]
    pub multiline: bool,
}

/// The `#let (doc, cover, ..) = documentclass(..)` and `#show: doc` of a
/// template whose function returns functions (the `modern-*-thesis` family).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Class {
    /// The destructuring pattern, verbatim with its comments:
    /// `(doc, cover, ..)`.
    pub pattern: String,
    /// The `#show:` rule's function, verbatim: `doc`, or
    /// `doc.with(fix-cjk: true)`.
    pub show: String,
    /// How many `preamble` statements come before the `#let`; at least
    /// `import_at`, since the `#let` calls what the import brings.
    pub at: usize,
}

/// The closure of `#show: doc => conf(title: [..], doc)`: the template
/// function is called with the body as one positional argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closure {
    /// The parameter name, e.g. `doc` or `it`.
    pub param: String,
    /// The body's index in the call's arguments: 0 puts it first,
    /// `args.len()` last. Clamped when arguments were removed.
    pub at: usize,
}

/// For `skip_serializing_if`.
#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A function argument: `name: value` or a positional `value`.
/// `value` is Typst code, e.g. `[My title]` or `"de"`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FnArg {
    /// Argument name; `None` for positional arguments.
    #[serde(default)]
    pub name: Option<String>,
    /// The argument as Typst code.
    pub value: String,
    /// Comments on their own lines above the argument, verbatim (often
    /// options a starter leaves commented out). Kept in template headers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<String>,
    /// A comment after the argument on its line, with the space before it
    /// (`"  // blind review"`). Kept in template headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl FnArg {
    /// A named argument without comments.
    pub fn named(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: Some(name.into()), value: value.into(), ..Self::default() }
    }

    /// A positional argument without comments.
    pub fn positional(value: impl Into<String>) -> Self {
        Self { value: value.into(), ..Self::default() }
    }
}

impl Node {
    /// A node of the given kind with no attributes or content.
    pub fn new(kind: &str) -> Self {
        Self { kind: kind.into(), ..Self::default() }
    }

    /// A text node.
    pub fn text(text: impl Into<String>, marks: Vec<Mark>) -> Self {
        Self { kind: kind::TEXT.into(), text: Some(text.into()), marks, ..Self::default() }
    }

    /// Builder: set an attribute.
    #[must_use]
    pub fn attr(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.attrs.insert(name.into(), value.into());
        self
    }

    /// Builder: set the content.
    #[must_use]
    pub fn with(mut self, content: Vec<Node>) -> Self {
        self.content = content;
        self
    }

    /// A string attribute.
    pub fn str_attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).and_then(Value::as_str)
    }

    /// An integer attribute.
    pub fn u64_attr(&self, name: &str) -> Option<u64> {
        self.attrs.get(name).and_then(Value::as_u64)
    }

    /// A boolean attribute (missing counts as `false`).
    pub fn bool_attr(&self, name: &str) -> bool {
        self.attrs.get(name).and_then(Value::as_bool).unwrap_or(false)
    }

    /// Whether this is an inline node (text or inline atom).
    pub fn is_inline(&self) -> bool {
        matches!(
            self.kind.as_str(),
            kind::TEXT | kind::HARD_BREAK | kind::MATH_INLINE | kind::RAW_INLINE
        )
    }

    /// Recursively remove `id` attributes (assigned by the editor), e.g. to
    /// compare documents structurally.
    #[must_use]
    pub fn without_ids(mut self) -> Self {
        self.attrs.remove("id");
        self.content = self.content.into_iter().map(Node::without_ids).collect();
        self
    }
}

impl Mark {
    /// A mark without attributes.
    pub fn new(kind: &str) -> Self {
        Self { kind: kind.into(), attrs: Map::new() }
    }

    /// A link mark.
    pub fn link(href: impl Into<String>) -> Self {
        let mut attrs = Map::new();
        attrs.insert("href".into(), Value::String(href.into()));
        Self { kind: mark::LINK.into(), attrs }
    }

    /// A mark with one string attribute (`color` of a colour mark, say).
    pub fn with_attr(kind: &str, key: &str, value: impl Into<String>) -> Self {
        let mut attrs = Map::new();
        attrs.insert(key.into(), Value::String(value.into()));
        Self { kind: kind.into(), attrs }
    }

    /// A string attribute.
    pub fn attr_str(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).and_then(Value::as_str)
    }

    /// The link target, for link marks.
    pub fn href(&self) -> Option<&str> {
        self.attrs.get("href").and_then(Value::as_str)
    }

    /// Position in [`mark::ORDER`]; unknown marks sort last.
    pub(crate) fn rank(&self) -> usize {
        mark::ORDER.iter().position(|k| *k == self.kind).unwrap_or(mark::ORDER.len())
    }
}
