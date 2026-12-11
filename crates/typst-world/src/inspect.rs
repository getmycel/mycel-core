//! Package introspection: the functions a package exports, with their
//! parameters and documentation, for the template options form and the slash
//! menu.

use serde::{Deserialize, Serialize};
use typst::WorldExt;
use typst::foundations::{Func, ParamInfo, Repr, Value};
use typst::syntax::ast::{self, AstNode};
use typst::syntax::{LinkedNode, Source, Span, SyntaxKind, VirtualRoot};

use crate::{Engine, Request};

/// What [`Engine::package_functions`] found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageFunctions {
    /// The exported functions, sorted by name. Empty while `requests` isn't.
    pub functions: Vec<FunctionInfo>,
    /// Packages to fetch before asking again (the package itself or one it
    /// imports).
    pub requests: Vec<Request>,
}

/// An exported function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionInfo {
    /// The name it is exported under (which may differ from its definition).
    pub name: String,
    /// The `///` comment above its definition, without the slashes.
    pub docs: Option<String>,
    /// Its parameters, in order.
    pub params: Vec<ParamDoc>,
    /// It is defined elsewhere and only passed on: a package the package
    /// imports with `*` (fontawesome's thousands of `fa-*` icons), or one of
    /// Typst's own functions. Menus offering the package's functions leave
    /// these out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reexported: bool,
}

impl FunctionInfo {
    /// Whether the function takes positional arguments, such as a content
    /// body (`#theorem[...]`).
    pub fn takes_positional(&self) -> bool {
        self.params.iter().any(|p| p.kind != ParamKind::Named)
    }
}

/// A parameter of an exported function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamDoc {
    /// Its name; `None` for a destructuring pattern or an anonymous sink.
    pub name: Option<String>,
    /// How it is passed.
    pub kind: ParamKind,
    /// The default value as Typst code, e.g. `[Paper Title]` or `"en"`, as
    /// written in the source when available.
    pub default: Option<String>,
}

/// How a parameter is passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParamKind {
    /// `f(value)`.
    Positional,
    /// `f(name: value)`.
    Named,
    /// `f(..values)`: any number of positional (and named) arguments.
    Variadic,
}

/// Why a package couldn't be inspected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InspectError {
    /// The spec isn't of the form `@namespace/name:version`.
    #[error("invalid package spec `{0}`")]
    InvalidSpec(String),
    /// The package is available but importing it failed.
    #[error("package `{0}` could not be imported")]
    ImportFailed(String),
}

impl Engine {
    /// The functions exported by the package `spec` (`@preview/foo:1.0.0`),
    /// or by a project file imported as the document imports it
    /// (`template.typ`, relative to `/doc.typ`, which sits at the root).
    ///
    /// If the package, or a package it imports, isn't loaded yet, the result
    /// has no functions and lists the [`Request`]s to resolve first, as
    /// [`Engine::compile`] does.
    ///
    /// # Errors
    /// Fails on an invalid spec, or when the package is loaded but can't be
    /// imported (for example because of an error in its source).
    pub fn package_functions(&self, spec: &str) -> Result<PackageFunctions, InspectError> {
        let is_package = spec.parse::<typst::syntax::package::PackageSpec>().is_ok();
        if !is_package && !is_project_typ(spec) {
            return Err(InspectError::InvalidSpec(spec.to_owned()));
        }
        // Earlier requests belong to the host's compile loop, not to us.
        let earlier = self.world.take_requests();
        let module = import_module(self, spec);
        let requests = self.world.take_requests();
        for request in earlier {
            self.world.request(request);
        }
        if !requests.is_empty() {
            return Ok(PackageFunctions { functions: Vec::new(), requests });
        }
        let module = module.ok_or_else(|| InspectError::ImportFailed(spec.to_owned()))?;

        // Defined in the package itself (or, for a project file, in the
        // project), or passed on from elsewhere (`FunctionInfo::reexported`).
        // Those stay listed: a thin template may pass on its template
        // function, and the options form needs its signature.
        let package = spec.parse::<typst::syntax::package::PackageSpec>().ok();
        let defined_here = |func: &Func| {
            // Built-ins carry the span of the line that re-exports them.
            func.def_site().is_none()
                && func.span().id().is_some_and(|id| match (id.root(), &package) {
                    (VirtualRoot::Package(found), Some(package)) => found == package,
                    (VirtualRoot::Project, None) => true,
                    _ => false,
                })
        };
        let mut functions: Vec<FunctionInfo> = module
            .scope()
            .iter()
            .filter_map(|(name, binding)| match binding.read() {
                Value::Func(func) => Some(FunctionInfo { reexported: !defined_here(func), ..self.function_info(name, func) }),
                _ => None,
            })
            .collect();
        functions.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(PackageFunctions { functions, requests: Vec::new() })
    }

    fn function_info(&self, name: &str, func: &Func) -> FunctionInfo {
        FunctionInfo {
            name: name.to_owned(),
            docs: func.docs().map(str::to_owned).or_else(|| self.doc_comment(func.span())),
            params: func.params().map(|param| self.param_doc(&param)).collect(),
            reexported: false,
        }
    }

    fn param_doc(&self, param: &ParamInfo) -> ParamDoc {
        let kind = if param.variadic() {
            ParamKind::Variadic
        } else if param.named() && !param.positional() {
            ParamKind::Named
        } else {
            ParamKind::Positional
        };
        let default = match param {
            ParamInfo::Closure(info) => self.named_default_source(info.span),
            _ => None,
        }
        .or_else(|| param.default().map(|value| value.repr().to_string()));
        ParamDoc { name: param.name().map(str::to_owned), kind, default }
    }

    /// The source text of a named parameter's default (`title: [Paper]` →
    /// `[Paper]`), which keeps markup that a value's `repr` would lose.
    fn named_default_source(&self, span: Span) -> Option<String> {
        let source = self.world_source(span)?;
        let node = source.find(span)?;
        let named = node.cast::<ast::Named>()?;
        let range = self.world.range(named.expr().span())?;
        Some(source.text().get(range)?.trim().to_owned())
    }

    /// The `///` lines right above the `let` that defines the closure at
    /// `span`, joined with newlines.
    fn doc_comment(&self, span: Span) -> Option<String> {
        let source = self.world_source(span)?;
        let node = source.find(span)?;
        let start = definition_start(&node);
        let before = source.text().get(..start)?;
        let mut lines: Vec<&str> = before
            .lines()
            .rev()
            // The `let` line itself may start with `#` after a newline.
            .skip_while(|line| line.trim().is_empty() || line.trim() == "#")
            .map_while(|line| line.trim_start().strip_prefix("///"))
            .collect();
        if lines.is_empty() {
            return None;
        }
        lines.reverse();
        let text = lines.iter().map(|l| l.strip_prefix(' ').unwrap_or(l)).collect::<Vec<_>>().join("\n");
        Some(text.trim().to_owned()).filter(|t| !t.is_empty())
    }

    fn world_source(&self, span: Span) -> Option<Source> {
        typst::World::source(&self.world, span.id()?).ok()
    }
}

/// Offset where the definition of the closure at `node` starts: its `let`
/// binding (including a leading `#` in markup), or the closure itself.
fn definition_start(node: &LinkedNode) -> usize {
    let mut current = node.clone();
    while let Some(parent) = current.parent() {
        match parent.kind() {
            SyntaxKind::LetBinding => return parent.offset(),
            SyntaxKind::Closure | SyntaxKind::Code | SyntaxKind::CodeBlock => current = parent.clone(),
            _ => break,
        }
    }
    node.offset()
}

/// Whether `spec` is a project `.typ` file path (not a package, not a URL).
/// The functions that Typst markup `code` defines with `#let name(..) = ..`,
/// read from the syntax alone: the signature of a template a document
/// defines in its own preamble (`#let conf(title: none, doc) = ..`), which
/// no package can be asked for. Defaults are their source text, `docs` the
/// `///` lines right above the definition. Later definitions of a name win.
pub fn defined_functions(code: &str) -> Vec<FunctionInfo> {
    let root = typst::syntax::parse(code);
    let mut found: Vec<FunctionInfo> = Vec::new();
    let mut docs: Vec<String> = Vec::new();
    for node in root.children() {
        match node.kind() {
            SyntaxKind::LineComment => match node.leaf_text().strip_prefix("///") {
                Some(line) => docs.push(line.strip_prefix(' ').unwrap_or(line).to_owned()),
                None => docs.clear(),
            },
            SyntaxKind::Space if node.leaf_text().matches('\n').count() < 2 => {}
            SyntaxKind::Hash => {}
            SyntaxKind::LetBinding => {
                if let Some(info) = node.cast::<ast::LetBinding>().and_then(|binding| let_function(binding, &docs)) {
                    found.retain(|f| f.name != info.name);
                    found.push(info);
                }
                docs.clear();
            }
            _ => docs.clear(),
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// `let name(..) = ..` as a [`FunctionInfo`].
fn let_function(binding: ast::LetBinding<'_>, docs: &[String]) -> Option<FunctionInfo> {
    let ast::LetBindingKind::Closure(name) = binding.kind() else { return None };
    let Some(ast::Expr::Closure(closure)) = binding.init() else { return None };
    let params = closure
        .params()
        .children()
        .map(|param| match param {
            ast::Param::Pos(ast::Pattern::Normal(ast::Expr::Ident(ident))) => {
                ParamDoc { name: Some(ident.get().to_string()), kind: ParamKind::Positional, default: None }
            }
            ast::Param::Pos(_) => ParamDoc { name: None, kind: ParamKind::Positional, default: None },
            ast::Param::Named(named) => ParamDoc {
                name: Some(named.name().get().to_string()),
                kind: ParamKind::Named,
                default: Some(named.expr().to_untyped().full_text().trim().to_owned()),
            },
            ast::Param::Spread(spread) => ParamDoc {
                name: spread.sink_ident().map(|ident| ident.get().to_string()),
                kind: ParamKind::Variadic,
                default: None,
            },
        })
        .collect();
    let docs = docs.join("\n");
    Some(FunctionInfo {
        name: name.get().to_string(),
        docs: Some(docs.trim().to_owned()).filter(|d| !d.is_empty()),
        params,
        reexported: false,
    })
}

fn is_project_typ(spec: &str) -> bool {
    let is_typ = std::path::Path::new(spec).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("typ"));
    !spec.starts_with('@') && !spec.contains("://") && !spec.contains("..") && is_typ
}

/// Import the package or project file with `typst-ide`, as `#import "<spec>"`
/// in `/doc.typ` would.
fn import_module(engine: &Engine, spec: &str) -> Option<typst::foundations::Module> {
    // A project path resolves against the importing file, so the import is
    // made from `/doc.typ`'s place; a package doesn't care.
    let text = format!("#import {}", typst_str(spec));
    let source = match crate::project_id("/doc.typ") {
        Ok(id) if is_project_typ(spec) => Source::new(id, text),
        _ => Source::detached(text),
    };
    let root = LinkedNode::new(source.root());
    let literal = find_kind(&root, SyntaxKind::Str)?;
    match typst_ide::analyze_import(&engine.world, &literal)? {
        Value::Module(module) => Some(module),
        _ => None,
    }
}

fn find_kind<'a>(node: &LinkedNode<'a>, kind: SyntaxKind) -> Option<LinkedNode<'a>> {
    if node.kind() == kind {
        return Some(node.clone());
    }
    node.children().find_map(|child| find_kind(&child, kind))
}

/// A Typst string literal.
fn typst_str(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
