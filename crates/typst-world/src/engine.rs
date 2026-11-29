//! A small compile API on top of [`MycelWorld`], shared by the native (Tauri,
//! server) and WebAssembly builds.

use serde::{Deserialize, Serialize};
use typst::WorldExt;
use typst::syntax::VirtualRoot;
use typst::diag::{self, SourceDiagnostic};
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

/// Owns a world and the last successfully compiled document.
#[derive(Default)]
pub struct Engine {
    /// The world being compiled; mutate it to feed files and resources.
    pub world: MycelWorld,
    document: Option<PagedDocument>,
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

    fn diagnostic(&self, diag: &SourceDiagnostic) -> Diagnostic {
        let file = diag.span.id().map(|id| match id.root() {
            VirtualRoot::Project => id.vpath().get_with_slash().to_string(),
            VirtualRoot::Package(spec) => format!("{spec}{}", id.vpath().get_with_slash()),
        });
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
