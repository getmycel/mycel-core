//! Typst markup → blocks.
//!
//! Recognized constructs become regular blocks. Everything else is kept
//! verbatim as `rawTypst` / `rawInline` nodes, so importing is lossless in
//! meaning: serializing the result compiles to the same document.

use serde_json::Value;
use typst_syntax::ast::{self, AstNode};
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::model::{Class, Closure, DocumentSet, FnArg, Mark, Node, Template, kind, mark};

mod table;

/// Parse Typst source into a `doc` node.
///
/// Never fails: unparseable or unsupported syntax is preserved as raw Typst.
pub fn from_typst(source: &str) -> Node {
    let root = typst_syntax::parse(source);
    let children: Vec<&SyntaxNode> = root.children().collect();
    let mut doc = Node::new(kind::DOC);
    match detect_template(&children) {
        Some(found) => {
            if let Ok(value) = serde_json::to_value(found.template) {
                doc.attrs.insert("template".into(), value);
            }
            doc.content = blocks(&children[found.rest..], false);
        }
        None => doc.content = blocks(&children, false),
    }
    doc
}

/// The full source text of a syntax node.
fn src(node: &SyntaxNode) -> String {
    node.full_text().to_string()
}

fn is_trivia(node: &SyntaxNode) -> bool {
    matches!(node.kind(), SyntaxKind::Space | SyntaxKind::Parbreak)
}

/// A template header found by [`detect_template`].
struct TemplateHeader {
    template: Template,
    /// Index of the first body node.
    rest: usize,
}

/// One statement of the setup before a template's `#show:`.
enum Setup {
    /// A blank line.
    Blank,
    /// Kept verbatim: `#let`, `#set`, a selector `#show`, an import that
    /// isn't a template import, a comment.
    Text(String),
    /// An import the template function can come from, and its source.
    /// `module` is the name a module import binds (no `items` then).
    Import { package: String, items: Vec<String>, module: Option<String>, text: String },
}

/// Recognize the template header at the top: `#import "<pkg>": items`
/// and `#show: name.with(..)`, with setup statements before and between them
/// (more imports, `#let`, `#set`, selector `#show` rules, comments, such as
/// a starter's note on how to compile it), which the template keeps in
/// order as its `preamble`.
///
/// When several `#show:` rules apply imported functions, the first one with
/// arguments is the template; failing that, the last one.
fn detect_template(nodes: &[&SyntaxNode]) -> Option<TemplateHeader> {
    let mut i = nodes.iter().position(|n| !is_trivia(n))?;

    let mut setup: Vec<Setup> = Vec::new();
    // The header so far: (setup statements before the show, show, end index).
    let mut found: Option<(usize, TemplateShow, usize)> = None;
    // Whether the last statement's line is still open (a comment after it
    // stays on its line).
    let mut same_line = false;
    while let Some(node) = nodes.get(i) {
        match node.kind() {
            SyntaxKind::Space => {
                let breaks = src(node).matches('\n').count();
                if breaks > 0 {
                    same_line = false;
                }
                if breaks > 1 {
                    setup.push(Setup::Blank);
                }
                i += 1;
            }
            SyntaxKind::Parbreak => {
                same_line = false;
                setup.push(Setup::Blank);
                i += 1;
            }
            SyntaxKind::LineComment | SyntaxKind::BlockComment => {
                let comment = src(node);
                match setup.last_mut() {
                    Some(Setup::Text(text)) if same_line => {
                        let gap = nodes
                            .get(i - 1)
                            .filter(|n| n.kind() == SyntaxKind::Space)
                            .map_or(String::new(), |n| src(n));
                        text.push_str(&gap);
                        text.push_str(&comment);
                    }
                    _ => setup.push(Setup::Text(comment)),
                }
                i += 1;
            }
            SyntaxKind::Hash => {
                let Some(expr) = nodes.get(i + 1) else { break };
                // `#expr;` ends the statement with a semicolon.
                let semi = usize::from(nodes.get(i + 2).is_some_and(|n| n.kind() == SyntaxKind::Semicolon));
                let text = format!("#{}{}", src(expr), if semi == 1 { ";" } else { "" });
                let statement = if let Some(import) = expr.cast::<ast::ModuleImport>() {
                    match template_import(import) {
                        Some(TemplateImport { package, items, module }) => {
                            Setup::Import { package, items, module, text }
                        }
                        None => Setup::Text(text),
                    }
                } else if expr.cast::<ast::LetBinding>().is_some() || expr.cast::<ast::SetRule>().is_some() {
                    Setup::Text(text)
                } else if let Some(show) = expr.cast::<ast::ShowRule>() {
                    if let Some(candidate) = template_show(show)
                        .filter(|show| resolve(&setup, &show.name).is_some() || defines(&setup, &show.name).is_some())
                    {
                        let has_args = !candidate.args.is_empty();
                        found = Some((setup.len(), candidate, i + 2 + semi));
                        if has_args {
                            break;
                        }
                    } else if let Some(candidate) = class_show(show, &setup) {
                        // The class's own show rule is the template, even
                        // without arguments; later ones (`#show: mainmatter`)
                        // are the body's.
                        found = Some((setup.len(), candidate, i + 2 + semi));
                        break;
                    }
                    Setup::Text(text)
                } else {
                    break;
                };
                setup.push(statement);
                same_line = true;
                i += 2 + semi;
            }
            _ => break,
        }
    }

    let (before_show, show, rest) = found?;
    let template = header_template(&setup[..before_show], show)?;
    Some(TemplateHeader { template, rest })
}

/// The template of a header: the setup before its `#show:` and the show.
fn header_template(setup: &[Setup], show: TemplateShow) -> Option<Template> {
    // A class's function is resolved before its `#let`.
    let let_index = show.class.as_ref().map(|(index, _)| *index);
    let Some(at) = resolve(&setup[..let_index.unwrap_or(setup.len())], &show.name) else {
        // A template the document defines: its `#let` stays in the preamble.
        defines(setup, &show.name)?;
        let mut preamble = setup_lines(setup, None, None).0;
        let document = lift_document(&mut preamble, &mut []);
        return Some(Template {
            package: String::new(),
            items: Vec::new(),
            module: None,
            name: show.name,
            args: show.args,
            preamble,
            import_at: 0,
            closure: show.closure,
            args_end: show.end,
            class: None,
            document,
        });
    };
    let Setup::Import { package, items, module, .. } = &setup[at] else { return None };
    // Through a module, the template is its path inside it (`t.ieee` → `ieee`).
    let name = match module {
        Some(_) => show.name.split_once('.').map(|(_, rest)| rest.to_owned())?,
        None => show.name,
    };
    let (mut preamble, mut import_at, mut class_at) = setup_lines(setup, Some(at), let_index);
    let document = lift_document(&mut preamble, &mut [&mut import_at, &mut class_at]);
    Some(Template {
        package: package.clone(),
        items: items.clone(),
        module: module.clone(),
        name,
        args: show.args,
        preamble,
        import_at,
        closure: show.closure,
        args_end: show.end,
        class: show.class.map(|(_, class)| Class { at: class_at, ..class }),
        document,
    })
}

/// Takes the first plain `#set document(..)` out of `preamble` (no
/// condition, nothing else on its line), moving the `places` after it (how
/// many statements come before the import, a class's `#let`) up by one.
fn lift_document(preamble: &mut Vec<String>, places: &mut [&mut usize]) -> Option<DocumentSet> {
    let (index, args, args_end) = preamble.iter().enumerate().find_map(|(index, line)| {
        let code = typst_syntax::parse_code(line.strip_prefix("#")?);
        let mut nodes = code.children().filter(|node| !is_trivia(node));
        let (Some(rule), None) = (nodes.next().and_then(SyntaxNode::cast::<ast::SetRule>), nodes.next()) else {
            return None;
        };
        let target = matches!(rule.target(), ast::Expr::Ident(ident) if ident.get() == "document");
        if !target || rule.condition().is_some() {
            return None;
        }
        let CallArgs { list, end, trailing } = fn_args(rule.args())?;
        trailing.is_empty().then_some((index, list, end))
    })?;
    let line = preamble.remove(index);
    for place in places.iter_mut() {
        if **place > index {
            **place -= 1;
        }
    }
    Some(DocumentSet { args, args_end, at: index, multiline: line.contains('\n') })
}

/// The setup as preamble lines, leaving out the template's import (`at`) and
/// a class's `#let` (`class`), with how many lines come before each.
fn setup_lines(setup: &[Setup], at: Option<usize>, class: Option<usize>) -> (Vec<String>, usize, usize) {
    let mut preamble = Vec::new();
    let mut import_at = 0;
    let mut class_at = 0;
    for (index, statement) in setup.iter().enumerate() {
        if Some(index) == at {
            import_at = preamble.len();
            continue;
        }
        if Some(index) == class {
            class_at = preamble.len();
            continue;
        }
        preamble.push(match statement {
            Setup::Blank => String::new(),
            Setup::Text(text) | Setup::Import { text, .. } => text.clone(),
        });
    }
    (preamble, import_at, class_at)
}

/// Which setup statement defines `name` as a function (`#let conf(..) = ..`),
/// the template of a document that brings its own, as in Typst's tutorial.
/// The last binding counts: one that rebinds the name to a value doesn't.
fn defines(setup: &[Setup], name: &str) -> Option<usize> {
    if name.contains('.') {
        return None;
    }
    setup.iter().enumerate().rev().find_map(|(index, statement)| {
        let Setup::Text(text) = statement else { return None };
        let code = typst_syntax::parse_code(text.trim_start_matches('#'));
        let binding = code
            .children()
            .filter_map(SyntaxNode::cast::<ast::LetBinding>)
            .find(|binding| binding.kind().bindings().iter().any(|ident| ident.get() == name))?;
        Some(matches!(binding.kind(), ast::LetBindingKind::Closure(_)).then_some(index))
    })?
}

/// A `#show: name`, `#show: name.with(..)` or `#show: doc => name(.., doc)`
/// rule.
struct TemplateShow {
    name: String,
    args: Vec<FnArg>,
    /// Comment lines after the last argument.
    end: Vec<String>,
    closure: Option<Closure>,
    /// For `#let (doc, ..) = documentclass(..)` then `#show: doc`, which
    /// setup statement is the `#let`, and its pattern and the show rule.
    class: Option<(usize, Class)>,
}

/// `#show: doc` or `#show: doc.with(..)` where `doc` comes from a setup
/// `#let (doc, ..) = name(..)` and `name` from a template import before it:
/// the template is `name`, with that call's arguments.
fn class_show(show: ast::ShowRule<'_>, setup: &[Setup]) -> Option<TemplateShow> {
    if show.selector().is_some() {
        return None;
    }
    let head = match show.transform() {
        ast::Expr::Ident(ident) => ident,
        ast::Expr::FuncCall(call) => match call.callee() {
            ast::Expr::FieldAccess(access) if access.field().get() == "with" => match access.target() {
                ast::Expr::Ident(ident) => ident,
                _ => return None,
            },
            _ => return None,
        },
        _ => return None,
    };
    // The last `#let` binding the name; a later plain `#let` rebinding it
    // stops this, as the name then isn't the call's result.
    let (index, text) = setup.iter().enumerate().rev().find_map(|(index, statement)| match statement {
        Setup::Text(text) => {
            let binds = typst_syntax::parse_code(text.trim_start_matches('#'))
                .children()
                .filter_map(SyntaxNode::cast::<ast::LetBinding>)
                .any(|binding| binding.kind().bindings().iter().any(|ident| ident.get() == head.get()));
            binds.then_some((index, text))
        }
        _ => None,
    })?;
    let code = typst_syntax::parse_code(text.strip_prefix('#')?);
    // Exactly one `#let`, nothing else (a comment after it would be lost).
    let mut children = code.children().filter(|node| !is_trivia(node));
    let (Some(binding), None) = (children.next().and_then(SyntaxNode::cast::<ast::LetBinding>), children.next()) else {
        return None;
    };
    let ast::LetBindingKind::Normal(pattern @ ast::Pattern::Destructuring(_)) = binding.kind() else { return None };
    let Some(ast::Expr::FuncCall(call)) = binding.init() else { return None };
    let name = ident_path(call.callee())?;
    resolve(&setup[..index], &name)?;
    let CallArgs { list, end, trailing } = fn_args(call.args())?;
    if !trailing.is_empty() {
        return None;
    }
    let class = Class { pattern: src(pattern.to_untyped()), show: src(show.transform().to_untyped()), at: 0 };
    Some(TemplateShow { name, args: list, end, closure: None, class: Some((index, class)) })
}

/// The template function and arguments of a `#show:` everything-rule.
fn template_show(show: ast::ShowRule<'_>) -> Option<TemplateShow> {
    if show.selector().is_some() {
        return None;
    }
    match show.transform() {
        ast::Expr::FuncCall(call) => {
            let ast::Expr::FieldAccess(access) = call.callee() else { return None };
            if access.field().get() != "with" {
                return None;
            }
            let CallArgs { list, end, .. } = fn_args(call.args())?;
            Some(TemplateShow { name: ident_path(access.target())?, args: list, end, closure: None, class: None })
        }
        ast::Expr::Closure(closure) => template_closure(closure),
        transform => {
            Some(TemplateShow { name: ident_path(transform)?, args: Vec::new(), end: Vec::new(), closure: None, class: None })
        }
    }
}

/// `doc => name(.., doc, ..)`: one plain parameter, passed once, as a
/// positional argument of a call to the template function. Its other
/// arguments are the template's; the body's place among them is kept.
fn template_closure(closure: ast::Closure<'_>) -> Option<TemplateShow> {
    let mut params = closure.params().children();
    let (Some(ast::Param::Pos(ast::Pattern::Normal(ast::Expr::Ident(param)))), None) = (params.next(), params.next())
    else {
        return None;
    };
    let param = param.get().to_string();
    let ast::Expr::FuncCall(call) = closure.body() else { return None };
    let name = ident_path(call.callee())?;
    if name.split('.').next() == Some(param.as_str()) {
        return None;
    }
    let CallArgs { list: mut args, mut end, trailing } = fn_args(call.args())?;
    if !trailing.is_empty() || ident_uses(call.args().to_untyped(), &param) != 1 {
        return None;
    }
    let at = args.iter().position(|arg| arg.name.is_none() && arg.value == param)?;
    // The body's comments stay where they were, above what follows it.
    let body = args.remove(at);
    let mut comments = body.comments;
    comments.extend(body.note.map(|note| note.trim_start().to_owned()));
    match args.get_mut(at) {
        Some(next) => next.comments.splice(0..0, comments).for_each(drop),
        None => end.splice(0..0, comments).for_each(drop),
    }
    Some(TemplateShow { name, args, end, closure: Some(Closure { param, at }), class: None })
}

/// How often identifier `name` appears in `node` (in code or math).
fn ident_uses(node: &SyntaxNode, name: &str) -> usize {
    let own = usize::from(matches!(node.kind(), SyntaxKind::Ident | SyntaxKind::MathIdent) && src(node) == name);
    own + node.children().map(|child| ident_uses(child, name)).sum::<usize>()
}

/// `a` or `a.b.c` for an identifier or a chain of field accesses on one.
fn ident_path(expr: ast::Expr<'_>) -> Option<String> {
    match expr {
        ast::Expr::Ident(ident) => Some(ident.get().to_string()),
        ast::Expr::FieldAccess(access) => Some(format!("{}.{}", ident_path(access.target())?, access.field().get())),
        _ => None,
    }
}

/// An import a template can come from (see [`template_import`]).
struct TemplateImport {
    package: String,
    items: Vec<String>,
    module: Option<String>,
}

/// The package (`@preview/x:1.0.0`) or template file next to the document,
/// and the imported names, of an import a template can come from. A module
/// import (`#import "@x"`, `#import "@x" as t`) also has the name it binds,
/// and items only when written with both (`as t: a`).
fn template_import(import: ast::ModuleImport<'_>) -> Option<TemplateImport> {
    let ast::Expr::Str(package) = import.source() else { return None };
    let package = package.get().to_string();
    let is_typ = std::path::Path::new(&package).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("typ"));
    let local_file = !package.starts_with('@') && is_typ && !package.contains("://");
    if !(package.starts_with('@') || local_file) {
        return None;
    }
    let items = match import.imports() {
        None => Vec::new(),
        Some(ast::Imports::Wildcard) => vec!["*".to_string()],
        Some(ast::Imports::Items(items)) => items
            .iter()
            .map(|item| match item {
                ast::ImportItem::Simple(path) => Some(src(path.to_untyped())),
                ast::ImportItem::Renamed(_) => None,
            })
            .collect::<Option<Vec<_>>>()?,
    };
    let module = match (import.new_name(), items.is_empty()) {
        (Some(alias), _) => Some(alias.get().to_string()),
        (None, true) => Some(import.bare_name().ok()?.to_string()),
        (None, false) => None,
    };
    Some(TemplateImport { package, items, module })
}

/// Which setup import `name` (an identifier or a path like `t.ieee`) comes
/// from, by its first segment: the last module import binding it or the last
/// import naming it, else (for a plain identifier) the last wildcard import.
/// An import with a module counts only through it. `None` when a `#let`
/// binds it (or nothing imports it).
fn resolve(setup: &[Setup], name: &str) -> Option<usize> {
    let head = name.split_once('.').map_or(name, |(head, _)| head);
    let bound_by_let = setup.iter().any(|statement| match statement {
        Setup::Text(text) => typst_syntax::parse_code(text.trim_start_matches('#'))
            .children()
            .filter_map(SyntaxNode::cast::<ast::LetBinding>)
            .any(|binding| binding.kind().bindings().iter().any(|ident| ident.get() == head)),
        _ => false,
    });
    if bound_by_let {
        return None;
    }
    let imports = || {
        setup.iter().enumerate().rev().filter_map(|(index, statement)| match statement {
            Setup::Import { items, module, .. } => Some((index, items, module)),
            _ => None,
        })
    };
    // A module import is reached only through a path (`t.ieee`, not `t`).
    let named = imports().find(|(_, items, module)| match module {
        Some(module) => module == head && head != name,
        None => items.iter().any(|item| item == head),
    });
    if named.is_none() && BUILTIN_TRANSFORMS.contains(&head) {
        return None;
    }
    // A path's first segment must be bound by name: a wildcard import of one
    // package says nothing about a module `hm` another import binds.
    if named.is_none() && head != name {
        return None;
    }
    named
        .or_else(|| imports().find(|(_, items, module)| module.is_none() && items.iter().any(|item| item == "*")))
        .map(|(index, ..)| index)
}

/// Standard-library functions a `#show:` rule applies directly, which a
/// wildcard import doesn't make a template (`#show: columns.with(2)`).
const BUILTIN_TRANSFORMS: &[&str] = &[
    "align", "block", "box", "columns", "emph", "lower", "pad", "par", "place", "rotate", "scale", "smallcaps",
    "strong", "text", "underline", "upper",
];

/// The arguments of a call, see [`fn_args`].
struct CallArgs<'a> {
    /// Positional and named arguments, with the comments around them.
    list: Vec<FnArg>,
    /// Comment lines after the last argument, before `)`.
    end: Vec<String>,
    /// Content blocks after `)` (`f(..)[a][b]`).
    trailing: Vec<ast::ContentBlock<'a>>,
}

impl<'a> CallArgs<'a> {
    /// The arguments without their comments, and the trailing content
    /// blocks. Function blocks and marks don't keep comments (yet).
    fn plain(self) -> (Vec<FnArg>, Vec<ast::ContentBlock<'a>>) {
        let list = self.list.into_iter().map(|arg| FnArg { name: arg.name, value: arg.value, ..FnArg::default() });
        (list.collect(), self.trailing)
    }
}

/// Positional/named arguments plus trailing content blocks (`f(..)[a][b]`).
/// A comment on its own line goes with the argument below it, one after an
/// argument on its line is that argument's `note`. Returns `None` for
/// argument spreads, which the block model cannot hold.
fn fn_args(args: ast::Args<'_>) -> Option<CallArgs<'_>> {
    let mut list: Vec<FnArg> = Vec::new();
    let mut trailing = Vec::new();
    let mut pending = Vec::new();
    let mut end = Vec::new();
    let mut in_parens = false;
    // Whether a comment here would sit on the last argument's line, and the
    // space before it.
    let mut same_line = false;
    let mut gap = String::new();
    for child in args.to_untyped().children() {
        match child.kind() {
            SyntaxKind::LeftParen => in_parens = true,
            SyntaxKind::RightParen => {
                in_parens = false;
                end.append(&mut pending);
            }
            // Content blocks after `)` (or without parentheses) are bodies.
            SyntaxKind::ContentBlock if !in_parens => trailing.push(child.cast()?),
            SyntaxKind::Spread => return None,
            SyntaxKind::Space => {
                gap = src(child);
                if gap.contains('\n') {
                    same_line = false;
                    gap.clear();
                }
            }
            SyntaxKind::LineComment | SyntaxKind::BlockComment => {
                let comment = src(child);
                match list.last_mut() {
                    Some(previous) if same_line && previous.note.is_none() => previous.note = Some(format!("{gap}{comment}")),
                    _ => pending.push(comment),
                }
                gap.clear();
            }
            SyntaxKind::Named => {
                let named = child.cast::<ast::Named>()?;
                list.push(FnArg {
                    comments: std::mem::take(&mut pending),
                    ..FnArg::named(named.name().get(), src(named.expr().to_untyped()))
                });
                same_line = true;
            }
            _ => {
                if child.cast::<ast::Expr>().is_some() {
                    list.push(FnArg { comments: std::mem::take(&mut pending), ..FnArg::positional(src(child)) });
                    same_line = true;
                }
            }
        }
    }
    Some(CallArgs { list, end, trailing })
}

// ---- blocks -----------------------------------------------------------------

/// What separated the last block from what follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sep {
    /// Nothing yet (or only spaces on the same line).
    None,
    /// A single newline: the blocks share a paragraph context in Typst, so
    /// the previous block is marked `tight` to keep it that way.
    Newline,
    /// A blank line.
    Parbreak,
}

/// Accumulates blocks while walking a markup sequence.
struct Blocks<'a> {
    out: Vec<Node>,
    para: Vec<&'a SyntaxNode>,
    sep: Sep,
    /// When the last block is a raw statement that a following raw statement
    /// on the next line may be merged into: whether it is only comments.
    /// Comments join comments and code joins code, so a note above a
    /// statement stays a block of its own (and shows as a comment).
    joinable: Option<bool>,
    /// Whether these blocks are the body of a list item.
    list_item: bool,
}

impl Blocks<'_> {
    fn new(list_item: bool) -> Self {
        Self { out: Vec::new(), para: Vec::new(), sep: Sep::None, joinable: None, list_item }
    }

    /// Push a finished block, recording how it is separated from the previous one.
    fn push(&mut self, block: Node) {
        let is_raw = block.kind == kind::RAW_TYPST;
        let comment = is_raw && comments_only(block.str_attr("source").unwrap_or_default());
        if is_raw
            && self.joinable == Some(comment)
            && self.sep == Sep::Newline
            && let Some(last) = self.out.last_mut()
            && last.kind == kind::RAW_TYPST
        {
            let merged = format!(
                "{}\n{}",
                last.str_attr("source").unwrap_or_default(),
                block.str_attr("source").unwrap_or_default()
            );
            last.attrs.insert("source".into(), Value::String(merged));
        } else {
            // Inside list items, nested lists always follow on the next
            // line (the serializer does the same), so they need no flag.
            let breaks_anyway = self.list_item
                && matches!(
                    block.kind.as_str(),
                    kind::BULLET_LIST | kind::ORDERED_LIST | kind::TASK_LIST
                );
            if self.sep == Sep::Newline
                && !breaks_anyway
                && let Some(last) = self.out.last_mut()
            {
                last.attrs.insert("tight".into(), Value::Bool(true));
            }
            self.out.push(block);
        }
        self.joinable = is_raw.then_some(comment);
        self.sep = Sep::None;
    }

    /// Turn the paragraph buffer into a paragraph block.
    fn flush(&mut self) {
        let mut trailing_newline = false;
        while let Some(last) = self.para.last().filter(|n| n.kind() == SyntaxKind::Space) {
            trailing_newline |= last.leaf_text().contains('\n');
            self.para.pop();
        }
        if !self.para.is_empty() {
            let content = inline(&self.para, &[]);
            self.para.clear();
            if !content.is_empty() {
                self.push(Node::new(kind::PARAGRAPH).with(content));
                if trailing_newline {
                    self.sep = Sep::Newline;
                }
            }
        }
    }

    /// Flush the paragraph, then push a block.
    fn block(&mut self, block: Node) {
        self.flush();
        self.push(block);
    }
}

/// Convert a markup node sequence into blocks.
///
/// With `list_item`, the nodes are a list item body: content on the first
/// line stays inline even if it is a lone `#call(..)` (`- #lorem(10)`).
fn blocks(nodes: &[&SyntaxNode], list_item: bool) -> Vec<Node> {
    let mut b = Blocks::new(list_item);
    let mut i = 0;
    while i < nodes.len() {
        let node = nodes[i];
        match node.kind() {
            SyntaxKind::Parbreak => {
                b.flush();
                b.sep = Sep::Parbreak;
            }
            SyntaxKind::Space if b.para.is_empty() => {
                if node.leaf_text().contains('\n') && b.sep != Sep::Parbreak {
                    b.sep = Sep::Newline;
                }
            }
            // A label right after a block (same line) labels that block.
            SyntaxKind::Label
                if b.para.is_empty()
                    && b.sep == Sep::None
                    && b.out.last().is_some_and(|n| !n.attrs.contains_key("label")) =>
            {
                if let Some(last) = b.out.last_mut() {
                    last.attrs.insert("label".into(), Value::String(src(node)));
                }
            }
            SyntaxKind::Shebang => b.block(raw_block(&src(node))),
            SyntaxKind::Heading => b.block(heading(node)),
            SyntaxKind::ListItem | SyntaxKind::EnumItem => {
                b.flush();
                push_list_item(&mut b, node);
            }
            SyntaxKind::Raw if node.cast::<ast::Raw>().is_some_and(ast::Raw::block) => {
                b.block(code_block(node));
            }
            SyntaxKind::Equation if node.cast::<ast::Equation>().is_some_and(ast::Equation::block) => {
                b.block(Node::new(kind::MATH_BLOCK).attr("src", math_src(node)));
            }
            SyntaxKind::Hash => {
                let end = expr_end(nodes, i);
                let first_line = list_item && b.out.is_empty();
                // `#figure(..) <label>`: a call labelled on its own line is still a block.
                let label = trailing_label(nodes, end);
                let block_end = label.map_or(end, |(_, after)| after);
                if b.para.is_empty() && !first_line && at_line_end(nodes, block_end) {
                    let source = src_range(&nodes[i..end]);
                    let mut block = nodes
                        .get(i + 1)
                        .map_or_else(|| raw_block(&source), |expr| code_expr_block(expr, &source));
                    if let Some((label, _)) = label {
                        block.attrs.insert("label".into(), Value::String(src(label)));
                    }
                    b.block(block);
                    i = block_end;
                    continue;
                }
                b.para.extend_from_slice(&nodes[i..end]);
                i = end;
                continue;
            }
            SyntaxKind::LineComment | SyntaxKind::BlockComment | SyntaxKind::TermItem
                if b.para.is_empty() && at_line_end(nodes, i + 1) =>
            {
                b.block(raw_block(&src(node)));
            }
            _ => b.para.push(node),
        }
        i += 1;
    }
    b.flush();
    b.out
}

/// Index after the embedded expression starting with `#` at `i`, including a
/// trailing semicolon and a trailing `// comment` on the same line.
fn expr_end(nodes: &[&SyntaxNode], i: usize) -> usize {
    let mut end = (i + 2).min(nodes.len());
    if nodes.get(end).is_some_and(|n| n.kind() == SyntaxKind::Semicolon) {
        end += 1;
    }
    let same_line_space =
        |n: &&SyntaxNode| n.kind() == SyntaxKind::Space && !n.leaf_text().contains('\n');
    if nodes.get(end).is_some_and(same_line_space)
        && nodes.get(end + 1).is_some_and(|n| n.kind() == SyntaxKind::LineComment)
    {
        end += 2;
    }
    end
}

/// A label at `i` (after an optional same-line space) and the index after it.
fn trailing_label<'a>(nodes: &[&'a SyntaxNode], i: usize) -> Option<(&'a SyntaxNode, usize)> {
    let same_line_space = |n: &&SyntaxNode| n.kind() == SyntaxKind::Space && !n.leaf_text().contains('\n');
    let at = if nodes.get(i).is_some_and(same_line_space) { i + 1 } else { i };
    nodes.get(at).filter(|n| n.kind() == SyntaxKind::Label).map(|label| (*label, at + 1))
}

/// Whether position `i` is the end of a line (or of the markup).
fn at_line_end(nodes: &[&SyntaxNode], i: usize) -> bool {
    match nodes.get(i) {
        None => true,
        Some(n) => {
            n.kind() == SyntaxKind::Parbreak
                || (n.kind() == SyntaxKind::Space && n.leaf_text().contains('\n'))
        }
    }
}

fn src_range(nodes: &[&SyntaxNode]) -> String {
    nodes.iter().map(|n| src(n)).collect()
}

/// Whether markup `source` is nothing but comments (and whitespace).
fn comments_only(source: &str) -> bool {
    let root = typst_syntax::parse(source);
    let mut any = false;
    for node in root.children() {
        match node.kind() {
            SyntaxKind::LineComment | SyntaxKind::BlockComment => any = true,
            SyntaxKind::Space | SyntaxKind::Parbreak => {}
            _ => return false,
        }
    }
    any
}

fn raw_block(source: &str) -> Node {
    Node::new(kind::RAW_TYPST).attr("source", source)
}

fn heading(node: &SyntaxNode) -> Node {
    let Some(heading) = node.cast::<ast::Heading>() else { return raw_block(&src(node)) };
    let body: Vec<&SyntaxNode> = heading.body().to_untyped().children().collect();
    Node::new(kind::HEADING)
        .attr("level", heading.depth().get())
        .with(inline(&trim_spaces(&body), &[]))
}

fn trim_spaces<'a>(nodes: &[&'a SyntaxNode]) -> Vec<&'a SyntaxNode> {
    let start = nodes.iter().position(|n| n.kind() != SyntaxKind::Space).unwrap_or(nodes.len());
    let end = nodes.iter().rposition(|n| n.kind() != SyntaxKind::Space).map_or(start, |e| e + 1);
    nodes[start..end].to_vec()
}

fn push_list_item(b: &mut Blocks<'_>, node: &SyntaxNode) {
    let (list_kind, number, body) = if let Some(item) = node.cast::<ast::ListItem>() {
        (kind::BULLET_LIST, None, item.body())
    } else if let Some(item) = node.cast::<ast::EnumItem>() {
        (kind::ORDERED_LIST, item.number(), item.body())
    } else {
        b.push(raw_block(&src(node)));
        return;
    };

    let children: Vec<&SyntaxNode> = body.to_untyped().children().collect();
    let mut content = blocks(&children, true);
    if content.first().is_none_or(|n| n.kind != kind::PARAGRAPH) {
        content.insert(0, Node::new(kind::PARAGRAPH));
    }

    let (list_kind, item) = match (list_kind, strip_task_marker(&mut content[0])) {
        (kind::BULLET_LIST, Some(checked)) => (
            kind::TASK_LIST,
            Node::new(kind::TASK_ITEM).attr("checked", checked).with(content),
        ),
        (list_kind, _) => (list_kind, Node::new(kind::LIST_ITEM).with(content)),
    };

    // Consecutive items form one list (Typst joins them even across blank
    // lines; a blank line only makes the list non-tight).
    if b.para.is_empty()
        && let Some(list) = b.out.last_mut().filter(|l| l.kind == list_kind)
    {
        list.content.push(item);
        b.sep = Sep::None;
        return;
    }
    let mut list = Node::new(list_kind).with(vec![item]);
    if list_kind == kind::ORDERED_LIST {
        list = list.attr("start", number.unwrap_or(1));
    }
    b.push(list);
}

/// If a paragraph starts with `[ ] ` or `[x] `, remove it and return the
/// checked state.
fn strip_task_marker(paragraph: &mut Node) -> Option<bool> {
    let first = paragraph.content.first_mut()?;
    if first.kind != kind::TEXT || !first.marks.is_empty() {
        return None;
    }
    let text = first.text.as_deref()?;
    let (checked, rest) = ["[ ]", "[x]", "[X]"].iter().find_map(|marker| {
        let rest = text.strip_prefix(marker)?;
        (rest.is_empty() || rest.starts_with(' ')).then(|| (*marker != "[ ]", rest))
    })?;
    let rest = rest.strip_prefix(' ').unwrap_or(rest).to_string();
    if rest.is_empty() {
        paragraph.content.remove(0);
    } else {
        first.text = Some(rest);
    }
    Some(checked)
}

fn code_block(node: &SyntaxNode) -> Node {
    let Some(raw) = node.cast::<ast::Raw>() else { return raw_block(&src(node)) };
    let text = raw.lines().map(|line| line.get().to_string()).collect::<Vec<_>>().join("\n");
    let mut block = Node::new(kind::CODE_BLOCK)
        .attr("language", raw.lang().map_or(Value::Null, |l| Value::String(l.get().to_string())));
    if !text.is_empty() {
        block.content.push(Node::text(text, Vec::new()));
    }
    block
}

fn math_src(node: &SyntaxNode) -> String {
    node.children()
        .find(|c| c.kind() == SyntaxKind::Math)
        .map_or_default(|m| src(m).trim().to_string())
}

/// A standalone `#expr` on its own line.
fn code_expr_block(expr: &SyntaxNode, source: &str) -> Node {
    // `#strong[..]`, `#link(..)[..]` etc. alone on a line are still inline
    // content: a paragraph, not a function block.
    let mut content = Vec::new();
    if inline_call(expr, &[], &mut content) {
        return Node::new(kind::PARAGRAPH).with(content);
    }
    let Some(call) = expr.cast::<ast::FuncCall>() else { return raw_block(source) };
    let callee = call.callee();
    // `f` or `pkg.f`, not a method on a value (`counter(heading).update(0)`).
    let is_name = ident_path(callee).is_some();
    let Some((args, trailing)) = fn_args(call.args()).filter(|_| is_name).map(CallArgs::plain) else {
        return raw_block(source);
    };
    let name = src(callee.to_untyped());
    if name == "table"
        && let Some(table) = table::table(call.args())
    {
        return table;
    }

    match (name.as_str(), args.as_slice(), trailing.as_slice()) {
        ("line", [FnArg { name: Some(n), value, .. }], []) if n == "length" && value == "100%" => {
            Node::new(kind::HORIZONTAL_RULE).attr("form", "line")
        }
        ("divider", [], []) => Node::new(kind::HORIZONTAL_RULE),
        ("quote", [FnArg { name: Some(n), value, .. }], [body]) if n == "block" && value == "true" => {
            Node::new(kind::BLOCKQUOTE).with(body_blocks(*body))
        }
        // `#quote(attribution: [..])[..]`, block or not (`#set quote(block: true)`
        // above it makes it one): its arguments go back as they were.
        // (A bare `#quote[..]` stays a call: a quote without arguments is
        // written as Mycel's `#quote(block: true)[..]`.)
        ("quote", [_, ..], [body]) => {
            let quote = Node::new(kind::BLOCKQUOTE).attr("args", fn_args_value(&args)).with(body_blocks(*body));
            if src(body.to_untyped()).contains('\n') { quote } else { quote.attr("inline", true) }
        }
        ("heading", _, [body]) => function_heading(&args, *body).unwrap_or_else(|| body_call(&name, &args, *body)),
        // Typst 0.15's `#title()` (the document's title) and `#title[..]`
        // with a one-line body of its own. Anything else stays a call.
        ("title", [], []) => Node::new(kind::TITLE),
        ("title", [], [body]) => function_title(*body).unwrap_or_else(|| body_call(&name, &args, *body)),
        ("image", _, []) => image(&args).unwrap_or_else(|| raw_block(source)),
        (_, _, []) => function_block(&name, &args, None),
        (_, _, [body]) => body_call(&name, &args, *body),
        _ => raw_block(source),
    }
}

/// A function block with a body.
fn body_call(name: &str, args: &[FnArg], body: ast::ContentBlock<'_>) -> Node {
    let block = function_block(name, args, Some(body_blocks(body)));
    // `#align(right)[text]` on one line: keep the body inline, since
    // the whitespace a multi-line body adds can change the result.
    if src(body.to_untyped()).contains('\n') { block } else { block.attr("inline", true) }
}

/// `#heading(numbering: none)[Abstract]` as a heading, its other arguments
/// in `args` (`level:` among them, if given). Only a one-line body and a
/// literal level: anything else stays a function block.
fn function_heading(args: &[FnArg], body: ast::ContentBlock<'_>) -> Option<Node> {
    if src(body.to_untyped()).contains('\n') || args.iter().any(|arg| arg.name.is_none()) {
        return None;
    }
    let level = match args.iter().find(|arg| arg.name.as_deref() == Some("level")) {
        Some(arg) => arg.value.trim().parse::<u64>().ok().filter(|level| (1..=6).contains(level))?,
        None => 1,
    };
    let children: Vec<&SyntaxNode> = body.body().to_untyped().children().collect();
    let content = inline(&trim_spaces(&children), &[]);
    Some(Node::new(kind::HEADING).attr("level", level).attr("args", fn_args_value(args)).with(content))
}

/// `#title[A paper]` as a title block: a body on one line with some
/// content (`#title[]` would read back as `#title()`).
fn function_title(body: ast::ContentBlock<'_>) -> Option<Node> {
    if src(body.to_untyped()).contains('\n') {
        return None;
    }
    let children: Vec<&SyntaxNode> = body.body().to_untyped().children().collect();
    let content = inline(&trim_spaces(&children), &[]);
    (!content.is_empty()).then(|| Node::new(kind::TITLE).with(content))
}

/// Arguments as an attribute value.
fn fn_args_value(args: &[FnArg]) -> Value {
    serde_json::to_value(args).unwrap_or(Value::Null)
}

fn body_blocks(body: ast::ContentBlock<'_>) -> Vec<Node> {
    let children: Vec<&SyntaxNode> = body.body().to_untyped().children().collect();
    blocks(&children, false)
}

fn function_block(name: &str, args: &[FnArg], body: Option<Vec<Node>>) -> Node {
    let node = Node::new(kind::FUNCTION_BLOCK)
        .attr("name", name)
        .attr("args", serde_json::to_value(args).unwrap_or(Value::Null))
        .attr("hasBody", body.is_some());
    match body {
        Some(content) => node.with(content),
        None => node,
    }
}

/// `#image("src", alt: "...", width: ...)`, if it only uses those arguments.
fn image(args: &[FnArg]) -> Option<Node> {
    let mut node = Node::new(kind::IMAGE);
    for arg in args {
        match arg.name.as_deref() {
            None if node.str_attr("src").is_none() => {
                node = node.attr("src", parse_str(&arg.value)?);
            }
            Some("alt") => node = node.attr("alt", parse_str(&arg.value)?),
            Some("width") => node = node.attr("width", arg.value.clone()),
            _ => return None,
        }
    }
    node.str_attr("src").is_some().then_some(node)
}

/// The value of a Typst string literal.
fn parse_str(code: &str) -> Option<String> {
    let root = typst_syntax::parse_code(code);
    let expr = root.children().find_map(SyntaxNode::cast::<ast::Str>)?;
    (src(expr.to_untyped()) == code.trim()).then(|| expr.get().to_string())
}

// ---- inline -----------------------------------------------------------------

/// Convert inline markup nodes into text/atom nodes with `marks` applied.
fn inline(nodes: &[&SyntaxNode], marks: &[Mark]) -> Vec<Node> {
    let mut out = Vec::new();
    inline_into(nodes, marks, &mut out);
    out
}

fn inline_into(nodes: &[&SyntaxNode], marks: &[Mark], out: &mut Vec<Node>) {
    let mut i = 0;
    while i < nodes.len() {
        let node = nodes[i];
        match node.kind() {
            SyntaxKind::Text | SyntaxKind::SmartQuote | SyntaxKind::Colon => {
                push_text(out, node.leaf_text(), marks);
            }
            // `~`, `--`, `...` stand for characters (no-break space, en dash,
            // ellipsis): import what they mean.
            SyntaxKind::Shorthand => match node.cast::<ast::Shorthand>() {
                Some(shorthand) => push_text(out, &shorthand.get().to_string(), marks),
                None => push_text(out, node.leaf_text(), marks),
            },
            // Spaces right after a line break are not rendered.
            SyntaxKind::Space if out.last().is_some_and(|n| n.kind == kind::HARD_BREAK) => {}
            SyntaxKind::Space => push_text(out, " ", marks),
            SyntaxKind::Escape => push_text(out, &unescape(node.leaf_text()), marks),
            SyntaxKind::Linebreak => out.push(atom(Node::new(kind::HARD_BREAK), marks)),
            SyntaxKind::Strong | SyntaxKind::Emph => {
                let mark_kind = if node.kind() == SyntaxKind::Strong { mark::BOLD } else { mark::ITALIC };
                if let Some(body) = node.children().find(|c| c.kind() == SyntaxKind::Markup) {
                    let children: Vec<&SyntaxNode> = body.children().collect();
                    inline_into(&children, &with_mark(marks, Mark::new(mark_kind)), out);
                }
            }
            SyntaxKind::Raw => match inline_code(node) {
                Some(text) => push_text(out, &text, &with_mark(marks, Mark::new(mark::CODE))),
                None => out.push(atom(raw_inline(&src(node)), marks)),
            },
            SyntaxKind::Link => {
                let url = node.leaf_text().to_string();
                push_text(out, &url, &with_mark(marks, Mark::link(url.clone())));
            }
            SyntaxKind::Equation => {
                out.push(atom(Node::new(kind::MATH_INLINE).attr("src", math_src(node)), marks));
            }
            SyntaxKind::Hash => {
                let end = expr_end(nodes, i);
                let handled = nodes
                    .get(i + 1)
                    .is_some_and(|expr| inline_call(expr, marks, out));
                if !handled {
                    out.push(atom(raw_inline(&src_range(&nodes[i..end])), marks));
                }
                i = end;
                continue;
            }
            _ => out.push(atom(raw_inline(&src(node)), marks)),
        }
        i += 1;
    }
}

/// Typst's named colours.
const COLOR_NAMES: [&str; 18] = [
    "black", "gray", "silver", "white", "navy", "blue", "aqua", "teal", "eastern", "purple", "fuchsia", "maroon", "red",
    "orange", "yellow", "olive", "green", "lime",
];

/// Whether `code` is a colour: a named colour, a colour constructor
/// (`rgb(..)`, `luma(..)`, …) or a method on a colour (`purple.darken(20%)`).
/// `#text(..)` also takes sizes and fonts positionally, so only these count.
fn is_color(code: &str) -> bool {
    let root = typst_syntax::parse_code(code);
    let Some(expr) = root.children().find_map(SyntaxNode::cast::<ast::Expr>) else { return false };
    if src(expr.to_untyped()).trim() != code.trim() {
        return false;
    }
    colorish(expr)
}

/** A named colour, a colour constructor call, or a method call on either. */
fn colorish(expr: ast::Expr<'_>) -> bool {
    match expr {
        ast::Expr::Ident(ident) => COLOR_NAMES.contains(&ident.as_str()),
        ast::Expr::FuncCall(call) => match call.callee() {
            ast::Expr::Ident(ident) => matches!(ident.as_str(), "rgb" | "luma" | "cmyk" | "oklab" | "oklch"),
            ast::Expr::FieldAccess(access) => {
                colorish(access.target()) || matches!(access.target(), ast::Expr::Ident(ident) if ident.as_str() == "color")
            }
            _ => false,
        },
        _ => false,
    }
}

/// `#strong[..]`, `#emph[..]`, `#underline[..]`, `#strike[..]`,
/// `#link("..")[..]`, `#raw("..")`, a coloured `#text(..)[..]`,
/// `#highlight[..]`, `#smallcaps[..]`, `#sub[..]` and `#super[..]` become marks.
fn inline_call(expr: &SyntaxNode, marks: &[Mark], out: &mut Vec<Node>) -> bool {
    let Some(call) = expr.cast::<ast::FuncCall>() else { return false };
    let ast::Expr::Ident(callee) = call.callee() else { return false };
    let Some((args, trailing)) = fn_args(call.args()).map(CallArgs::plain) else { return false };
    let mark = match (callee.as_str(), args.as_slice(), trailing.as_slice()) {
        ("strong", [], [_]) => Mark::new(mark::BOLD),
        ("emph", [], [_]) => Mark::new(mark::ITALIC),
        ("underline", [], [_]) => Mark::new(mark::UNDERLINE),
        ("strike", [], [_]) => Mark::new(mark::STRIKE),
        ("text", [FnArg { name, value, .. }], [_]) if name.as_deref().is_none_or(|n| n == "fill") && is_color(value) => {
            Mark::with_attr(mark::COLOR, "color", value.trim())
        }
        ("highlight", [], [_]) => Mark::new(mark::HIGHLIGHT),
        ("highlight", [FnArg { name: Some(name), value, .. }], [_]) if name == "fill" => {
            Mark::with_attr(mark::HIGHLIGHT, "fill", value.trim())
        }
        ("smallcaps", [], [_]) => Mark::new(mark::SMALLCAPS),
        ("sub", [], [_]) => Mark::new(mark::SUB),
        ("super", [], [_]) => Mark::new(mark::SUPER),
        ("link", [FnArg { name: None, value, .. }], [_]) => match parse_str(value) {
            Some(href) => Mark::link(href),
            None => return false,
        },
        // `#link("https://..")` shows its URL. Not `mailto:` or `tel:`,
        // whose prefix Typst leaves out of the text.
        ("link", [FnArg { name: None, value, .. }], []) => {
            let Some(href) = parse_str(value).filter(|h| h.starts_with("http://") || h.starts_with("https://"))
            else {
                return false;
            };
            push_text(out, &href, &with_mark(marks, Mark::link(href.clone())));
            return true;
        }
        ("raw", [FnArg { name: None, value, .. }], []) => {
            let Some(text) = parse_str(value) else { return false };
            push_text(out, &text, &with_mark(marks, Mark::new(mark::CODE)));
            return true;
        }
        _ => return false,
    };
    let Some(block) = trailing.first() else { return false };
    let children: Vec<&SyntaxNode> = block.body().to_untyped().children().collect();
    inline_into(&children, &with_mark(marks, mark), out);
    true
}

/// The text of single-backtick inline raw (`` `code` ``), if it is that.
fn inline_code(node: &SyntaxNode) -> Option<String> {
    let raw = node.cast::<ast::Raw>()?;
    let delim = node.children().next()?;
    if raw.block() || raw.lang().is_some() || delim.leaf_text() != "`" {
        return None;
    }
    Some(raw.lines().map(|l| l.get().to_string()).collect::<Vec<_>>().join("\n"))
}

/// An inline atom carrying the surrounding marks.
fn atom(mut node: Node, marks: &[Mark]) -> Node {
    node.marks = marks.to_vec();
    node
}

fn raw_inline(source: &str) -> Node {
    Node::new(kind::RAW_INLINE).attr("source", source)
}

/// `marks` plus `mark`, in canonical order.
fn with_mark(marks: &[Mark], mark: Mark) -> Vec<Mark> {
    let mut marks = marks.to_vec();
    if !marks.contains(&mark) {
        marks.push(mark);
        marks.sort_by_key(Mark::rank);
    }
    marks
}

/// Append text, merging with the previous text node if the marks match.
fn push_text(out: &mut Vec<Node>, text: &str, marks: &[Mark]) {
    if let Some(last) = out.last_mut()
        && last.kind == kind::TEXT
        && last.marks == marks
        && let Some(existing) = last.text.as_mut()
    {
        existing.push_str(text);
        return;
    }
    out.push(Node::text(text, marks.to_vec()));
}

/// `\x` → `x`, `\u{1F600}` → 😀.
fn unescape(escape: &str) -> String {
    let body = escape.strip_prefix('\\').unwrap_or(escape);
    if let Some(hex) = body.strip_prefix("u{").and_then(|h| h.strip_suffix('}')) {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map_or_else(|| escape.to_string(), String::from);
    }
    body.to_string()
}
