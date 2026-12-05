//! WebAssembly bindings for the Mycel engine.
//!
//! Exposes the Typst compiler with the Mycel world ([`WasmEngine`]) and the
//! block ↔ Typst conversion ([`blocks_to_typst`], [`typst_to_blocks`]) to
//! JavaScript. Structured values cross the boundary as JSON strings, which
//! keeps the bindings small and the TypeScript side typed by hand
//! (`packages/engine/src/index.ts`).
//!
//! The engine is meant to live in a Web Worker: compilation is synchronous
//! and can take tens of milliseconds for large documents.

use mycel_world::{Engine, ResourceResponse};
use wasm_bindgen::prelude::*;

/// A Typst engine with an in-memory project, packages and resources.
#[wasm_bindgen]
pub struct WasmEngine {
    engine: Engine,
}

#[wasm_bindgen]
impl WasmEngine {
    /// A new engine with the embedded default fonts.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        let mut engine = Engine::new();
        // The JS side (`MycelEngine`) keeps the previous pages' SVGs.
        engine.set_reuse_pages(true);
        Self { engine }
    }

    /// Replace the source of `/main.typ`.
    #[wasm_bindgen(js_name = setMain)]
    pub fn set_main(&mut self, text: &str) {
        self.engine.world.set_main(text);
    }

    /// Add or replace a project file (image, data, other `.typ` files).
    ///
    /// # Errors
    /// Fails on an invalid path or a `.typ` file that is not UTF-8.
    #[wasm_bindgen(js_name = setFile)]
    pub fn set_file(&mut self, path: &str, data: Vec<u8>) -> Result<(), JsError> {
        self.engine.world.set_file(path, data).map_err(js_error)
    }

    /// Remove a project file; returns whether it existed.
    ///
    /// # Errors
    /// Fails on an invalid path.
    #[wasm_bindgen(js_name = removeFile)]
    pub fn remove_file(&mut self, path: &str) -> Result<bool, JsError> {
        self.engine.world.remove_file(path).map_err(js_error)
    }

    /// Register a font file.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&mut self, data: Vec<u8>) -> usize {
        self.engine.world.add_font(data)
    }

    /// Make family `target`'s faces answer to `alias` too; returns how many.
    #[wasm_bindgen(js_name = aliasFamily)]
    pub fn alias_family(&mut self, alias: &str, target: &str) -> usize {
        self.engine.world.alias_family(alias, target)
    }

    /// Add a package from a Typst Universe `.tar.gz` archive.
    ///
    /// # Errors
    /// Fails on an invalid spec or a corrupt archive.
    #[wasm_bindgen(js_name = addPackageArchive)]
    pub fn add_package_archive(&mut self, spec: &str, archive: &[u8]) -> Result<usize, JsError> {
        self.engine.world.add_package_archive(spec, archive).map_err(js_error)
    }

    /// Resolve a resource request. `response` is the JSON form of
    /// `ResourceResponse`: `{"status":"ok","code":200,"contentType":"..","body":[..]}`
    /// or `{"status":"error","message":".."}`.
    ///
    /// # Errors
    /// Fails if `response` is not valid JSON of that shape.
    #[wasm_bindgen(js_name = resolveResource)]
    pub fn resolve_resource(&mut self, kind: &str, key: &str, response: &str) -> Result<(), JsError> {
        let response: ResourceResponse = serde_json::from_str(response).map_err(js_error)?;
        self.engine.world.resolve_resource(kind, key, response);
        Ok(())
    }

    /// Resolve a successful resource with raw bytes (avoids JSON-encoding
    /// large bodies).
    #[wasm_bindgen(js_name = resolveResourceBytes)]
    pub fn resolve_resource_bytes(
        &mut self,
        kind: &str,
        key: &str,
        code: u16,
        content_type: String,
        body: Vec<u8>,
    ) {
        self.engine
            .world
            .resolve_resource(kind, key, ResourceResponse::Ok { code, content_type, body });
    }

    /// Set a context file served at `@mycel/sdk` `/ctx/<name>`.
    #[wasm_bindgen(js_name = setContext)]
    pub fn set_context(&mut self, name: &str, data: Vec<u8>) {
        self.engine.world.set_context(name, data);
    }

    /// Set the date returned by `datetime.today()`.
    #[wasm_bindgen(js_name = setToday)]
    pub fn set_today(&mut self, year: i32, month: u8, day: u8) {
        self.engine.world.set_today(year, month, day);
    }

    /// Compile and return the JSON form of `CompileOutput`
    /// (`{ ok, pages: [svg], pageKeys, diagnostics, requests }`). Pages the
    /// previous successful compile returned are empty strings: reuse the SVG
    /// with the same key.
    pub fn compile(&mut self) -> String {
        serde_json::to_string(&self.engine.compile()).unwrap_or_else(|e| {
            format!(r#"{{"ok":false,"pages":[],"diagnostics":[{{"severity":"error","message":{:?},"hints":[],"file":null,"range":null}}],"requests":[]}}"#, e.to_string())
        })
    }

    /// Map a click on a rendered page (zero-based `page`, `x`/`y` in points
    /// from its top left corner) to the JSON form of `Jump`
    /// (`{"type":"file","file":"/doc.typ","offset":12}`, `{"type":"url",..}`,
    /// `{"type":"position",..}`), or `null` when nothing is there.
    #[wasm_bindgen(js_name = jumpFromClick)]
    pub fn jump_from_click(&self, page: usize, x: f64, y: f64) -> String {
        // `Option<Jump>` holds only strings and numbers, so encoding can't
        // fail; fall back to "no jump" rather than panicking regardless.
        serde_json::to_string(&self.engine.jump_from_click(page, x, y))
            .unwrap_or_else(|_| "null".to_owned())
    }

    /// Where the text at byte `offset` of the project file `path` appears in
    /// the last successfully compiled document: the JSON form of
    /// `[{ page, x, y }]` (zero-based page, points from its top left corner),
    /// empty when it doesn't appear.
    #[wasm_bindgen(js_name = jumpFromCursor)]
    pub fn jump_from_cursor(&self, path: &str, offset: usize) -> String {
        serde_json::to_string(&self.engine.jump_from_cursor(path, offset))
            .unwrap_or_else(|_| "[]".to_owned())
    }

    /// Where each byte range of the project file `path` appears in the last
    /// successful compile: `ranges` is a JSON `[[start, end], …]`, the result
    /// a JSON array (one per range) of `{ page, x, y, width, height }` arrays.
    #[wasm_bindgen]
    pub fn regions(&self, path: &str, ranges: &str, pad: f64) -> String {
        let ranges: Vec<(usize, usize)> = serde_json::from_str(ranges).unwrap_or_default();
        serde_json::to_string(&self.engine.regions(path, &ranges, pad)).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Like `regions`, for the editor's crops: a JSON `{ rects, pages }`,
    /// where `pages` holds `{ page, svg }` for pages to crop from instead of
    /// the preview's (without the boxes around cropped blocks).
    #[wasm_bindgen(js_name = editorRegions)]
    pub fn editor_regions(&self, path: &str, ranges: &str, pad: f64) -> String {
        let ranges: Vec<(usize, usize)> = serde_json::from_str(ranges).unwrap_or_default();
        serde_json::to_string(&self.engine.editor_regions(path, &ranges, pad))
            .unwrap_or_else(|_| r#"{"rects":[],"pages":[]}"#.to_owned())
    }

    /// The packages the last successful compile used, as a JSON array of
    /// specs (`["@preview/charged-ieee:0.1.4"]`): what a `.mycel` file bundles.
    #[wasm_bindgen(js_name = usedPackages)]
    pub fn used_packages(&self) -> String {
        serde_json::to_string(self.engine.used_packages()).unwrap_or_else(|_| "[]".to_owned())
    }

    /// The file paths of loaded package `spec` (`/lib.typ`), as a JSON array (`[]` if not loaded).
    #[wasm_bindgen(js_name = packagePaths)]
    pub fn package_paths(&self, spec: &str) -> String {
        serde_json::to_string(&self.engine.world.package_paths(spec).unwrap_or_default()).unwrap_or_else(|_| "[]".to_owned())
    }

    /// One file of loaded package `spec`, or `undefined`.
    #[wasm_bindgen(js_name = packageFile)]
    pub fn package_file(&self, spec: &str, path: &str) -> Option<Vec<u8>> {
        self.engine.world.package_bytes(spec, path).map(<[u8]>::to_vec)
    }

    /// Render one block on its own (see `Engine::render_snippet`): the JSON
    /// form of its pages, `[{ "svg": "<svg…", "rects": [{ page, x, y, width, height }] }]`,
    /// empty when it doesn't compile.
    #[wasm_bindgen(js_name = renderSnippet)]
    pub fn render_snippet(&mut self, main: &str, path: &str, source: &str, start: usize, end: usize, pad: f64) -> String {
        serde_json::to_string(&self.engine.render_snippet(main, path, source, (start, end), pad))
            .unwrap_or_else(|_| "[]".to_owned())
    }

    /// The document laid out once more from `source` (see
    /// `Engine::layout_regions`): a JSON `{ rects, pages }` like
    /// `editorRegions`, with every page a rectangle is on. `ranges` is a
    /// JSON `[[start, end], …]` into `source`.
    #[wasm_bindgen(js_name = layoutRegions)]
    pub fn layout_regions(&mut self, main: &str, path: &str, source: &str, ranges: &str, pad: f64) -> String {
        let ranges: Vec<(usize, usize)> = serde_json::from_str(ranges).unwrap_or_default();
        serde_json::to_string(&self.engine.layout_regions(main, path, source, &ranges, pad))
            .unwrap_or_else(|_| r#"{"rects":[],"pages":[]}"#.to_owned())
    }

    /// The text each byte range of the project file `path` produced in the
    /// last successful compile: `ranges` is a JSON `[[start, end], …]`, the
    /// result a JSON array of strings, one per range.
    #[wasm_bindgen]
    pub fn texts(&self, path: &str, ranges: &str) -> String {
        let ranges: Vec<(usize, usize)> = serde_json::from_str(ranges).unwrap_or_default();
        serde_json::to_string(&self.engine.texts(path, &ranges)).unwrap_or_else(|_| "[]".to_owned())
    }

    /// The functions the package `spec` exports, as the JSON form of
    /// `PackageFunctions` (`{ functions: [{ name, docs, params }], requests }`).
    /// While `requests` isn't empty, fetch those packages and ask again.
    ///
    /// # Errors
    /// Fails on an invalid spec or a package that can't be imported.
    #[wasm_bindgen(js_name = packageFunctions)]
    pub fn package_functions(&self, spec: &str) -> Result<String, JsError> {
        let found = self.engine.package_functions(spec).map_err(js_error)?;
        serde_json::to_string(&found).map_err(js_error)
    }

    /// The plugin manifest (`[tool.mycel]`) of the package `spec`, as the
    /// JSON form of `PluginManifest` (`{ spec, description, permissions,
    /// commands, requests }`). While `requests` isn't empty, fetch those
    /// packages and ask again.
    ///
    /// # Errors
    /// Fails on an invalid spec or a package that isn't a plugin.
    #[wasm_bindgen(js_name = pluginManifest)]
    pub fn plugin_manifest(&self, spec: &str) -> Result<String, JsError> {
        let found = self.engine.plugin_manifest(spec).map_err(js_error)?;
        serde_json::to_string(&found).map_err(js_error)
    }

    /// The starter of the template package `spec`, as the JSON form of
    /// `TemplateStarter` (`{ entrypoint, source, files, thumbnail, requests }`).
    /// While `requests` isn't empty, fetch those packages and ask again.
    ///
    /// # Errors
    /// Fails on an invalid spec, a package that isn't a template, or a
    /// missing entrypoint.
    /// `entrypoint` picks one of several starters (`starters` in the result).
    #[wasm_bindgen(js_name = templateStarter)]
    #[expect(clippy::needless_pass_by_value, reason = "wasm-bindgen passes an optional string as Option<String>")]
    pub fn template_starter(&self, spec: &str, entrypoint: Option<String>) -> Result<String, JsError> {
        let starter = self.engine.template_starter_for(spec, entrypoint.as_deref()).map_err(js_error)?;
        serde_json::to_string(&starter).map_err(js_error)
    }

    /// A file of a template's starter directory (a path from
    /// `TemplateStarter.files`), or `undefined`.
    #[wasm_bindgen(js_name = templateFile)]
    pub fn template_file(&self, spec: &str, path: &str) -> Option<Vec<u8>> {
        self.engine.template_file(spec, path)
    }

    /// Export the last successful compilation as PDF.
    ///
    /// # Errors
    /// Fails if nothing compiled yet or the export fails.
    pub fn pdf(&self) -> Result<Vec<u8>, JsError> {
        self.engine.pdf().map_err(js_error)
    }

    /// Compile for Typst's HTML target: the JSON form of `HtmlOutput`
    /// (`{"html": "<!DOCTYPE html>…" | null, "diagnostics": [...]}`).
    ///
    /// # Errors
    /// Fails only if the result can't be serialized.
    pub fn html(&mut self) -> Result<String, JsError> {
        serde_json::to_string(&self.engine.html()).map_err(js_error)
    }
}

impl Default for WasmEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Serialize a block document (Tiptap JSON) to Typst. Returns the JSON form
/// of `Serialized` (`{ source, spans }`).
///
/// # Errors
/// Fails on invalid JSON or a document the serializer rejects.
#[wasm_bindgen(js_name = blocksToTypst)]
pub fn blocks_to_typst(doc_json: &str) -> Result<String, JsError> {
    let doc: mycel_doc_model::Node = serde_json::from_str(doc_json).map_err(js_error)?;
    let serialized = mycel_doc_model::to_typst(&doc).map_err(js_error)?;
    serde_json::to_string(&serialized).map_err(js_error)
}

/// Import Typst source into a block document (Tiptap JSON).
///
/// # Errors
/// Fails only if the result cannot be encoded as JSON.
#[wasm_bindgen(js_name = typstToBlocks)]
pub fn typst_to_blocks(source: &str) -> Result<String, JsError> {
    serde_json::to_string(&mycel_doc_model::from_typst(source)).map_err(js_error)
}

/// Typst `source` as highlighted HTML (`<code>` with `typ-…` spans); `math`
/// reads it as the inside of an equation.
#[wasm_bindgen(js_name = highlightTypst)]
#[must_use]
pub fn highlight_typst(source: &str, math: bool) -> String {
    mycel_doc_model::highlight_html(source, math)
}

fn js_error(error: impl std::fmt::Display) -> JsError {
    JsError::new(&error.to_string())
}
