//! WebAssembly bindings for [`mycel_convert`]: a `.docx` or Markdown file
//! becomes the Typst source of a page plus the files it uses.
//!
//! Kept apart from the engine's WASM so the engine doesn't grow (it sits
//! just under the 25 MiB Workers file limit) and the converter loads only
//! when someone imports such a file.

use mycel_convert::{Format, Options, convert as convert_bytes};
use wasm_bindgen::prelude::*;

/// A converted document.
#[wasm_bindgen]
pub struct Converted {
    source: String,
    title: Option<String>,
    notes: Vec<String>,
    files: Vec<mycel_convert::File>,
    references: Vec<String>,
}

#[wasm_bindgen]
impl Converted {
    /// The page's Typst source.
    #[wasm_bindgen(getter)]
    pub fn source(&self) -> String {
        self.source.clone()
    }

    /// The document's own title, if it has one.
    #[wasm_bindgen(getter)]
    pub fn title(&self) -> Option<String> {
        self.title.clone()
    }

    /// What wasn't converted, for the user.
    #[wasm_bindgen(getter)]
    pub fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }

    /// Files next to the document that it refers to (a Markdown file's
    /// images), relative to it.
    #[wasm_bindgen(getter)]
    pub fn references(&self) -> Vec<String> {
        self.references.clone()
    }

    /// How many files the document carries.
    #[wasm_bindgen(getter, js_name = fileCount)]
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// The path of file `index`, relative to the page.
    #[wasm_bindgen(js_name = filePath)]
    pub fn file_path(&self, index: usize) -> Option<String> {
        self.files.get(index).map(|f| f.path.clone())
    }

    /// The bytes of file `index`.
    #[wasm_bindgen(js_name = fileData)]
    pub fn file_data(&self, index: usize) -> Option<Vec<u8>> {
        self.files.get(index).map(|f| f.data.clone())
    }
}

/// Whether `name`'s extension is a format [`convert`] reads.
#[wasm_bindgen(js_name = canConvert)]
pub fn can_convert(name: &str) -> bool {
    Format::from_name(name).is_some()
}

/// Converts the file `name` (its extension picks the format) with `bytes`.
/// `present` lists the files that came with it, relative to it; a Markdown
/// image not among them becomes its alt text. Without it, every image stays.
///
/// # Errors
///
/// When the extension isn't a known format or the file isn't valid.
#[wasm_bindgen]
#[expect(clippy::needless_pass_by_value, reason = "wasm-bindgen passes a JS array by value")]
pub fn convert(name: &str, bytes: &[u8], present: Option<Vec<String>>) -> Result<Converted, JsError> {
    let format = Format::from_name(name).ok_or_else(|| JsError::new("not a .docx or Markdown file"))?;
    let options = Options { present: present.as_deref() };
    let converted = convert_bytes(format, bytes, options).map_err(|e| JsError::new(&e.to_string()))?;
    let source = mycel_doc_model::to_typst(&converted.doc).map_err(|e| JsError::new(&e.to_string()))?.source;
    Ok(Converted {
        source,
        title: converted.title,
        notes: converted.notes,
        files: converted.files,
        references: converted.references,
    })
}
