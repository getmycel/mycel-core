//! A small compile API on top of [`MycelWorld`], shared by the native (Tauri,
//! server) and WebAssembly builds.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::num::NonZeroUsize;

use typst::WorldExt;
use typst::diag::{self, SourceDiagnostic};
use typst::introspection::PagedPosition;
use typst::layout::{Abs, Point};
use typst::syntax::{FileId, VirtualRoot};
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

/// Result of one compilation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileOutput {
    /// Whether a document was produced (errors may still be reported as
    /// warnings were, but `false` means the previous preview should be kept).
    pub ok: bool,
    /// One SVG string per page. Empty if compilation failed.
    pub pages: Vec<String>,
    /// Errors and warnings, with file and byte range when known.
    pub diagnostics: Vec<Diagnostic>,
    /// Things the host should fetch before compiling again.
    pub requests: Vec<Request>,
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

/// The start of Typst's warning for a font family no font provides.
const UNKNOWN_FONT: &str = "unknown font family: ";

/// Owns a world and the last successfully compiled document.
#[derive(Default)]
pub struct Engine {
    /// The world being compiled; mutate it to feed files and resources.
    pub world: MycelWorld,
    document: Option<PagedDocument>,
    /// Font families already requested, so a missing one is asked for once.
    requested_fonts: HashSet<String>,
}

impl Engine {
    /// An engine with a fresh [`MycelWorld`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Compile `/main.typ` and render every page to SVG.
    pub fn compile(&mut self) -> CompileOutput {
        self.world.take_requests();
        let result = typst::compile::<PagedDocument>(&self.world);
        let mut diagnostics: Vec<Diagnostic> =
            result.warnings.iter().map(|d| self.diagnostic(d)).collect();

        let mut output = CompileOutput::default();
        match result.output {
            Ok(document) => {
                let opts = typst_svg::SvgOptions::default();
                output.pages = document.pages().iter().map(|p| typst_svg::svg(p, &opts)).collect();
                output.ok = true;
                self.document = Some(document);
            }
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|d| self.diagnostic(d)));
            }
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
