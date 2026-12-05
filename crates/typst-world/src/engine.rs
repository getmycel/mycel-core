//! A small compile API on top of [`MycelWorld`], shared by the native (Tauri,
//! server) and WebAssembly builds.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;

use typst::WorldExt;
use typst::diag::{self, SourceDiagnostic};
use typst::foundations::NativeElement;
use typst::introspection::{Introspector, PagedPosition};
use typst::model::{CiteElem, HeadingElem, RefElem};
use typst::layout::{Abs, Point};
use typst::syntax::{FileId, LinkedNode, Side, Source, SyntaxKind, VirtualRoot};
use typst_html::HtmlDocument;
use typst_layout::PagedDocument;

use crate::{MycelWorld, Request};

/// Errors from exporting a compiled document.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// `compile` has not produced a document yet.
    #[error("nothing has been compiled successfully yet")]
    NothingCompiled,
    /// Typst's PDF exporter reported errors.
    #[error("PDF export failed: {}", .0.join("; "))]
    Pdf(Vec<String>),
}

/// Result of exporting the project as HTML.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlOutput {
    /// The HTML page, or `None` if the HTML compile or export failed.
    pub html: Option<String>,
    /// Errors and warnings, e.g. what HTML export ignored (page setup,
    /// placement); the same shape as a compile's.
    pub diagnostics: Vec<Diagnostic>,
}

/// One page of a [`Engine::render_snippet`] result: the page's SVG and
/// where the snippet's block ended up on it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPage {
    /// The page's SVG.
    pub svg: String,
    /// The block's areas on this page, in points (the same as `regions`).
    pub rects: Vec<crate::PageRect>,
}

/// Result of one compilation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileOutput {
    /// Whether a document was produced (errors may still be reported as
    /// warnings were, but `false` means the previous preview should be kept).
    pub ok: bool,
    /// One SVG string per page. Empty if compilation failed.
    ///
    /// With [`Engine::set_reuse_pages`] on, a page that the previous
    /// successful compile already rendered is an empty string instead: reuse
    /// the SVG that came with the same key in [`CompileOutput::page_keys`].
    pub pages: Vec<String>,
    /// A key per page that changes whenever the page's content does, so a
    /// preview can leave unchanged pages alone.
    #[serde(default)]
    pub page_keys: Vec<String>,
    /// Errors and warnings, with file and byte range when known.
    pub diagnostics: Vec<Diagnostic>,
    /// Things the host should fetch before compiling again.
    pub requests: Vec<Request>,
    /// The project files this compile read, as absolute paths
    /// (`/assets/photo.png`), sorted; `/main.typ` is left out. A project
    /// file missing here isn't used by the document.
    #[serde(default)]
    pub files_read: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Severity of a [`Diagnostic`].
pub enum Severity {
    /// Compilation failed.
    Error,
    /// Compilation succeeded with a problem worth showing.
    Warning,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A compiler error or warning, mapped to a file and byte range.
pub struct Diagnostic {
    /// Error or warning.
    pub severity: Severity,
    /// The main message.
    pub message: String,
    /// Extra hints from the compiler.
    pub hints: Vec<String>,
    /// The file the diagnostic points into, e.g. `/main.typ` or
    /// `@preview/foo:0.1.0/lib.typ`.
    pub file: Option<String>,
    /// Byte range in that file.
    pub range: Option<(usize, usize)>,
}

/// Where a click in the rendered document leads, from [`Engine::jump_from_click`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Jump {
    /// A position in a source file.
    #[serde(rename_all = "camelCase")]
    File {
        /// The file, named like [`Diagnostic::file`] (`/doc.typ`).
        file: String,
        /// Byte offset in that file.
        offset: usize,
    },
    /// An external link.
    Url {
        /// The link target.
        url: String,
    },
    /// An internal link to a point in the document.
    #[serde(rename_all = "camelCase")]
    Position {
        /// Zero-based page index.
        page: usize,
        /// Horizontal position in points from the page's left edge.
        x: f64,
        /// Vertical position in points from the page's top edge.
        y: f64,
    },
}

/// A point on a page of the compiled document.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PagePoint {
    /// Zero-based page index.
    pub page: usize,
    /// Horizontal position in points from the page's left edge.
    pub x: f64,
    /// Vertical position in points from the page's top edge.
    pub y: f64,
}

/// How many syntax leaves [`Engine::jump_from_cursor`] looks past the cursor,
/// each way, for text that ended up in the document.
const CURSOR_SEARCH_LEAVES: usize = 32;

/// The start of Typst's warning for a font family no font provides.
const UNKNOWN_FONT: &str = "unknown font family: ";

/// Owns a world and the last successfully compiled document.
#[derive(Default)]
pub struct Engine {
    /// The world being compiled; mutate it to feed files and resources.
    pub world: MycelWorld,
    document: Option<PagedDocument>,
    /// The project's sources as `document` was compiled from them: spans in
    /// the document point into these, not into later edits.
    document_sources: HashMap<FileId, Source>,
    /// Whether unchanged pages are left out of [`CompileOutput::pages`].
    reuse_pages: bool,
    /// Keys of the pages the last successful compile returned.
    page_keys: HashSet<u128>,
    /// Font families already requested, so a missing one is asked for once.
    requested_fonts: HashSet<String>,
    /// Packages the last successful compile used (see [`Engine::used_packages`]).
    used_packages: Vec<String>,
}

impl Engine {
    /// An engine with a fresh [`MycelWorld`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Leave pages that the previous successful compile returned out of
    /// later outputs (as empty strings), so hosts that keep the previous SVGs
    /// skip rendering and transferring them again. Off by default.
    pub fn set_reuse_pages(&mut self, reuse: bool) {
        self.reuse_pages = reuse;
    }

    /// Compile `/main.typ` and render every page to SVG (see
    /// [`Engine::set_reuse_pages`] for leaving unchanged pages out).
    pub fn compile(&mut self) -> CompileOutput {
        self.world.take_requests();
        self.world.take_read_files();
        let result = typst::compile::<PagedDocument>(&self.world);
        let mut diagnostics: Vec<Diagnostic> =
            result.warnings.iter().map(|d| self.diagnostic(d)).collect();

        let mut output = CompileOutput::default();
        match result.output {
            Ok(document) => {
                let opts = typst_svg::SvgOptions::default();
                let keys: Vec<u128> = document.pages().iter().map(typst::utils::hash128).collect();
                output.pages = document
                    .pages()
                    .iter()
                    .zip(&keys)
                    .map(|(page, key)| {
                        if self.reuse_pages && self.page_keys.contains(key) {
                            String::new()
                        } else {
                            typst_svg::svg(page, &opts)
                        }
                    })
                    .collect();
                output.page_keys = keys.iter().map(|key| format!("{key:032x}")).collect();
                output.ok = true;
                self.page_keys = keys.into_iter().collect();
                self.document = Some(document);
                self.document_sources =
                    self.world.project_sources().map(|source| (source.id(), source.clone())).collect();
            }
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|d| self.diagnostic(d)));
            }
        }

        output.files_read = self.world.take_read_files();
        let used = self.world.take_used_packages();
        if output.ok {
            self.used_packages = used;
        }
        output.requests = self.world.take_requests();
        // Unknown font families become requests for the font store; their
        // warnings are hidden while the font may still arrive.
        let mut fetching = HashSet::new();
        for d in &diagnostics {
            if let Some(family) = d.message.strip_prefix(UNKNOWN_FONT)
                && self.requested_fonts.insert(family.to_owned())
            {
                output.requests.push(Request::Font { family: family.to_owned() });
                fetching.insert(family.to_owned());
            }
        }
        diagnostics.retain(|d| d.message.strip_prefix(UNKNOWN_FONT).is_none_or(|f| !fetching.contains(f)));
        // Errors caused only by a package that is still downloading are
        // expected and will disappear after the next compile; hide them.
        if output.requests.iter().any(|r| matches!(r, Request::Package { .. })) {
            diagnostics.retain(|d| !d.message.contains("package is being downloaded"));
        }
        output.diagnostics = diagnostics;
        output
    }

    /// Export the last successfully compiled document as PDF.
    ///
    /// # Errors
    /// Fails if nothing compiled successfully yet or PDF export reports errors.
    pub fn pdf(&self) -> Result<Vec<u8>, ExportError> {
        let document = self.document.as_ref().ok_or(ExportError::NothingCompiled)?;
        typst_pdf::pdf(document, &typst_pdf::PdfOptions::default()).map_err(|errors| {
            ExportError::Pdf(errors.iter().map(|e| e.message.to_string()).collect())
        })
    }

    /// Compile the project for Typst's HTML target and export it as one page.
    ///
    /// This is a separate compile of the current sources (Typst's HTML export
    /// is experimental and its output may change between versions). Requests
    /// it raises are dropped: the paged compile already asked for everything
    /// the document needs.
    pub fn html(&mut self) -> HtmlOutput {
        self.world.take_requests();
        let result = typst::compile::<HtmlDocument>(&self.world);
        let mut diagnostics: Vec<Diagnostic> = result.warnings.iter().map(|d| self.diagnostic(d)).collect();
        let html = match result.output.and_then(|document| typst_html::html(&document, &typst_html::HtmlOptions::default())) {
            Ok(html) => Some(html),
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|d| self.diagnostic(d)));
                None
            }
        };
        self.world.take_requests();
        self.world.take_read_files();
        HtmlOutput { html, diagnostics }
    }

    /// Render one block without compiling the whole page: `main` (the
    /// page's main file with its `#include` pointing at `path`) is compiled
    /// with `source` (the template preamble plus the block) as the project
    /// file `path`, and the pages the byte `range` of `source` ended up on
    /// come back with its areas. The block looks as it does in the full
    /// document, except for what depends on the rest of it (equation
    /// numbers, definitions further up).
    ///
    /// The last full compile is left alone (its document, sources and page
    /// keys), so jumps and reused pages still refer to it; the main file is
    /// put back. Empty when the snippet doesn't compile or draws nothing.
    pub fn render_snippet(&mut self, main: &str, path: &str, source: &str, range: (usize, usize), pad: f64) -> Vec<SnippetPage> {
        let Ok(id) = crate::project_id(path) else { return Vec::new() };
        let previous_main = self.world.main_text().to_owned();
        if self.world.set_file(path, source.as_bytes().to_vec()).is_err() {
            return Vec::new();
        }
        self.world.set_main(main);
        let result = typst::compile::<PagedDocument>(&self.world);
        let snippet = typst::World::source(&self.world, id).ok();
        // The full compile fetches whatever is missing; drop what this asked for.
        self.world.take_requests();
        self.world.take_read_files();
        self.world.set_main(&previous_main);
        let _ = self.world.remove_file(path);

        let (Ok(document), Some(snippet)) = (result.output, snippet) else { return Vec::new() };
        let rects = crate::regions::regions(document.pages(), &snippet, &[range], pad).into_iter().next().unwrap_or_default();
        let mut by_page: Vec<(usize, Vec<crate::PageRect>)> = Vec::new();
        for rect in rects {
            match by_page.iter_mut().find(|(page, _)| *page == rect.page) {
                Some((_, list)) => list.push(rect),
                None => by_page.push((rect.page, vec![rect])),
            }
        }
        let opts = typst_svg::SvgOptions::default();
        by_page
            .into_iter()
            .filter_map(|(page, rects)| {
                let svg = typst_svg::svg(document.pages().get(page)?, &opts);
                // Each result is a page of its own: rects refer to page 0 of it.
                let rects = rects.into_iter().map(|r| crate::PageRect { page: 0, ..r }).collect();
                Some(SnippetPage { svg, rects })
            })
            .collect()
    }

    /// Lays the document out once more as `source` at the project path
    /// `path`, included by `main` instead of the document (the caller adds a
    /// `#set page(columns: 1)` after the template header, say), and gives
    /// [`Engine::editor_regions`] for `ranges` (byte ranges into `source`) in
    /// that layout. Unlike there, `pages` holds every page a rectangle is
    /// on, since the preview has none of them.
    ///
    /// The whole document is laid out, so numbering (equations, figures)
    /// matches the preview. The last full compile is left alone as with
    /// [`Engine::render_snippet`]. Empty rectangles when it doesn't compile.
    pub fn layout_regions(&mut self, main: &str, path: &str, source: &str, ranges: &[(usize, usize)], pad: f64) -> crate::EditorRegions {
        let empty = || crate::EditorRegions { rects: vec![Vec::new(); ranges.len()], pages: Vec::new(), text_area: None };
        let Ok(id) = crate::project_id(path) else { return empty() };
        let previous_main = self.world.main_text().to_owned();
        if self.world.set_file(path, source.as_bytes().to_vec()).is_err() {
            return empty();
        }
        self.world.set_main(main);
        let result = typst::compile::<PagedDocument>(&self.world);
        let laid_out = typst::World::source(&self.world, id).ok();
        self.world.take_requests();
        self.world.take_read_files();
        self.world.set_main(&previous_main);
        let _ = self.world.remove_file(path);

        let (Ok(document), Some(laid_out)) = (result.output, laid_out) else { return empty() };
        let crate::regions::Found { rects, plain, text_area } = crate::regions::editor_regions(document.pages(), &laid_out, ranges, pad);
        let mut used: Vec<usize> = rects.iter().flatten().map(|rect| rect.page).collect();
        used.sort_unstable();
        used.dedup();
        let opts = typst_svg::SvgOptions::default();
        let pages = used
            .into_iter()
            .filter_map(|page| {
                let svg = match plain.iter().find(|(number, _)| *number == page) {
                    Some((_, plain)) => typst_svg::svg(plain, &opts),
                    None => typst_svg::svg(document.pages().get(page)?, &opts),
                };
                Some(crate::PlainPage { page, svg })
            })
            .collect();
        crate::EditorRegions { rects, pages, text_area }
    }

    /// The packages the last successful compile used (`@preview/charged-ieee:0.1.4`,
    /// `@local/thesis:1.0.0`), `@mycel/sdk` left out: what a `.mycel` file bundles.
    pub fn used_packages(&self) -> &[String] {
        &self.used_packages
    }

    /// The last successfully compiled document.
    pub fn document(&self) -> Option<&PagedDocument> {
        self.document.as_ref()
    }

    /// Map a click on a rendered page of the last successfully compiled
    /// document to what it shows: the source position of the clicked text
    /// or element, or a link's target. `page` is zero-based and `x`/`y` are
    /// points from the page's top left corner, the units of the SVG's
    /// `viewBox`.
    ///
    /// Returns `None` when nothing was compiled yet, the page doesn't exist,
    /// or nothing at that point comes from a source file. Positions resolve
    /// against the world's *current* sources, so call this before changing
    /// them, or accept that offsets may be stale after an edit.
    pub fn jump_from_click(&self, page: usize, x: f64, y: f64) -> Option<Jump> {
        let document = self.document.as_ref()?;
        let position = PagedPosition {
            page: NonZeroUsize::new(page.checked_add(1)?)?,
            point: Point::new(Abs::pt(x), Abs::pt(y)),
        };
        Some(match typst_ide::jump_from_click(&self.world, document, &position)? {
            typst_ide::Jump::File(id, offset) => Jump::File { file: file_name(id), offset },
            typst_ide::Jump::Url(url) => Jump::Url { url: url.to_string() },
            typst_ide::Jump::Position(target) => Jump::Position {
                page: target.page.get() - 1,
                x: target.point.x.to_pt(),
                y: target.point.y.to_pt(),
            },
        })
    }

    /// Where the text at byte `offset` of the project file `path` (e.g.
    /// `/doc.typ`) appears in the last successfully compiled document, for
    /// scrolling a preview to the editor's cursor. Offsets are into the file
    /// as it was for that compile.
    ///
    /// Only text maps to the document, so when the cursor isn't in text the
    /// nearest text after it is used (or before it, failing that). Returns
    /// every place the text appears, usually one; empty when nothing was
    /// compiled yet, the file isn't part of that compile or nothing near the
    /// cursor shows up in the document.
    pub fn jump_from_cursor(&self, path: &str, offset: usize) -> Vec<PagePoint> {
        let (Some(document), Ok(id)) = (self.document.as_ref(), crate::project_id(path)) else {
            return Vec::new();
        };
        let Some(source) = self.document_sources.get(&id) else { return Vec::new() };
        let root = LinkedNode::new(source.root());
        let Some(start) = root
            .leaf_at(offset.min(source.text().len()), Side::Before)
            .or_else(|| root.leaf_at(offset, Side::After))
        else {
            return Vec::new();
        };
        let is_text = |node: &LinkedNode| matches!(node.kind(), SyntaxKind::Text | SyntaxKind::MathText);
        let after = std::iter::successors(Some(start.clone()), LinkedNode::next_leaf);
        let before = std::iter::successors(start.prev_leaf(), LinkedNode::prev_leaf);
        after
            .take(CURSOR_SEARCH_LEAVES)
            .chain(before.take(CURSOR_SEARCH_LEAVES))
            .filter(is_text)
            .map(|leaf| {
                // Inside the leaf, so `jump_from_cursor` finds this one.
                let cursor = if leaf.range().contains(&offset) { offset } else { leaf.offset() + 1 };
                typst_ide::jump_from_cursor(document, source, cursor)
            })
            .find(|positions| !positions.is_empty())
            .unwrap_or_default()
            .into_iter()
            .map(|position| PagePoint {
                page: position.page.get() - 1,
                x: position.point.x.to_pt(),
                y: position.point.y.to_pt(),
            })
            .collect()
    }

    /// Where each of `ranges` (byte ranges into the project file `path`, as
    /// it was for the last successful compile) appears in that compile's
    /// document: at most one rectangle per page, widened to the page's drawn
    /// area and padded by `pad` points vertically. A range that produced
    /// nothing visible gets no rectangles; all are empty when nothing was
    /// compiled yet or the file wasn't part of that compile.
    pub fn regions(&self, path: &str, ranges: &[(usize, usize)], pad: f64) -> Vec<Vec<crate::PageRect>> {
        let found = self.document.as_ref().zip(
            crate::project_id(path).ok().and_then(|id| self.document_sources.get(&id)),
        );
        match found {
            Some((document, source)) => crate::regions::regions(document.pages(), source, ranges, pad),
            None => vec![Vec::new(); ranges.len()],
        }
    }

    /// [`Engine::regions`] for the editor's crops, plus the pages to crop
    /// them from where the preview's page won't do: a block in a call's body
    /// (`#theorem[$ x $]`) sits in the box the call draws, and the editor
    /// shows that box itself, so its fill and border are left out of those
    /// pages (see [`crate::EditorRegions`]).
    pub fn editor_regions(&self, path: &str, ranges: &[(usize, usize)], pad: f64) -> crate::EditorRegions {
        let found = self.document.as_ref().zip(
            crate::project_id(path).ok().and_then(|id| self.document_sources.get(&id)),
        );
        let Some((document, source)) = found else {
            return crate::EditorRegions { rects: vec![Vec::new(); ranges.len()], pages: Vec::new(), text_area: None };
        };
        let crate::regions::Found { rects, plain, text_area } = crate::regions::editor_regions(document.pages(), source, ranges, pad);
        let opts = typst_svg::SvgOptions::default();
        let pages = plain
            .into_iter()
            .map(|(page, plain)| crate::PlainPage { page, svg: typst_svg::svg(&plain, &opts) })
            .collect();
        crate::EditorRegions { rects, pages, text_area }
    }

    /// The text each of `ranges` (byte ranges into the project file `path`,
    /// as it was for the last successful compile) produced in that compile's
    /// document, with the style of its main run: a citation as the
    /// bibliography style formats it, a heading with its number and font.
    /// Empty for a range that showed no text, and all empty when nothing was
    /// compiled yet.
    pub fn texts(&self, path: &str, ranges: &[(usize, usize)]) -> Vec<crate::RangeText> {
        let found = self.document.as_ref().zip(
            crate::project_id(path).ok().and_then(|id| self.document_sources.get(&id)),
        );
        let Some((document, source)) = found else {
            return vec![crate::RangeText::default(); ranges.len()];
        };
        // Where the headings and references themselves were laid out, so
        // copies (a table of contents, running headers) don't count.
        let introspector = document.introspector();
        let mut placed: Vec<(std::ops::Range<usize>, crate::regions::Anchor)> = Vec::new();
        for elem in [HeadingElem::ELEM, RefElem::ELEM, CiteElem::ELEM] {
            for content in introspector.query(&elem.select()) {
                let (Some(location), Some(range)) = (content.location(), source.find(content.span()).map(|n| n.range())) else {
                    continue;
                };
                if content.span().id() != Some(source.id()) {
                    continue;
                }
                if let Some(position) = introspector.position(location) {
                    let anchor = crate::regions::Anchor {
                        page: position.page.get() - 1,
                        x: position.point.x,
                        y: position.point.y,
                        heading: elem == HeadingElem::ELEM,
                    };
                    placed.push((range, anchor));
                }
            }
        }
        let anchors: Vec<Option<crate::regions::Anchor>> = ranges
            .iter()
            .map(|&(start, end)| {
                placed.iter().find(|(range, _)| range.start >= start && range.end <= end).map(|(_, anchor)| *anchor)
            })
            .collect();
        crate::regions::texts(document.pages(), source, ranges, &anchors)
    }

    fn diagnostic(&self, diag: &SourceDiagnostic) -> Diagnostic {
        let file = diag.span.id().map(file_name);
        let range = self.world.range(diag.span).map(|r| (r.start, r.end));
        Diagnostic {
            severity: match diag.severity {
                diag::Severity::Error => Severity::Error,
                diag::Severity::Warning => Severity::Warning,
            },
            message: diag.message.to_string(),
            hints: diag.hints.iter().map(|h| h.v.to_string()).collect(),
            file,
            range,
        }
    }
}

/// A file's name as shown to the host: `/main.typ` in the project, or
/// `@preview/foo:0.1.0/lib.typ` in a package.
fn file_name(id: FileId) -> String {
    match id.root() {
        VirtualRoot::Project => id.vpath().get_with_slash().to_string(),
        VirtualRoot::Package(spec) => format!("{spec}{}", id.vpath().get_with_slash()),
    }
}
