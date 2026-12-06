//! Converts documents from other tools into Mycel blocks.
//!
//! [`convert`] reads a `.docx` (Word, LibreOffice, Google Docs exports) or a
//! Markdown file and returns a block document ([`mycel_doc_model::Node`]) plus
//! the files it uses (images), ready to become a page. What the block model
//! has no node for (tables) is written as raw Typst, so it still renders;
//! what isn't converted at all is listed in [`Converted::notes`].
//!
//! The crate has no Typst compiler in it, so it stays small enough to load on
//! its own in a browser.

mod docx;
mod inline;
mod markdown;
mod table;
mod xml;

use mycel_doc_model::Node;

/// A format [`convert`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Office Open XML word processing (`.docx`).
    Docx,
    /// CommonMark with GitHub's tables, task lists and strikethrough.
    Markdown,
}

impl Format {
    /// The format a file name's extension names, if any.
    pub fn from_name(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        match ext.as_str() {
            "docx" => Some(Self::Docx),
            "md" | "markdown" => Some(Self::Markdown),
            _ => None,
        }
    }
}

/// A file a converted document uses, e.g. an image from a `.docx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Path relative to the document, with `/` separators (`media/image1.png`).
    pub path: String,
    /// The file's bytes.
    pub data: Vec<u8>,
}

/// The result of [`convert`].
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    /// The document's own title (`.docx` properties, a Markdown front-matter
    /// `title:`), if it has one.
    pub title: Option<String>,
    /// The block document (`doc` node).
    pub doc: Node,
    /// Files the document carries (a `.docx`'s images).
    pub files: Vec<File>,
    /// Files next to the document that it refers to, relative to it (a
    /// Markdown file's images), whether or not they were found.
    pub references: Vec<String>,
    /// What wasn't converted, for the user (`"2 footnotes left out"`).
    pub notes: Vec<String>,
}

/// How [`convert`] reads a document.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    /// The files that came with the document, relative to it. An image of a
    /// Markdown file that isn't among them becomes its alt text (and a
    /// note), since a missing file stops the page from compiling. `None`
    /// keeps every image.
    pub present: Option<&'a [String]>,
}

/// Why a file couldn't be converted.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// The file isn't a zip, or an entry couldn't be read.
    #[error("not a valid .docx file: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// A part the format requires is missing.
    #[error("not a valid .docx file: {0} is missing")]
    MissingPart(&'static str),
    /// A part grew past the size limit while unpacking.
    #[error("{0} is too big to import")]
    TooBig(String),
    /// A part isn't well-formed XML.
    #[error("not a valid .docx file: {part}: {message}")]
    Xml {
        /// The part's path inside the zip.
        part: String,
        /// What the parser reported.
        message: String,
    },
    /// The text isn't UTF-8.
    #[error("the file isn't UTF-8 text")]
    NotUtf8,
}

/// Converts `bytes` read as `format`.
///
/// # Errors
///
/// When the bytes aren't a valid file of that format; see [`ConvertError`].
pub fn convert(format: Format, bytes: &[u8], options: Options<'_>) -> Result<Converted, ConvertError> {
    match format {
        Format::Docx => docx::convert(bytes),
        Format::Markdown => {
            let text = std::str::from_utf8(bytes).map_err(|_| ConvertError::NotUtf8)?;
            Ok(markdown::convert(text, options.present))
        }
    }
}

/// Counts left-out items for [`Converted::notes`]: `"2 footnotes left out"`.
pub(crate) fn left_out(count: usize, one: &str, many: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("1 {one} left out")),
        n => Some(format!("{n} {many} left out")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_name_should_ignore_case_when_reading_the_extension() {
        assert_eq!(Format::from_name("Report.DOCX"), Some(Format::Docx));
    }

    #[test]
    fn from_name_should_be_none_when_there_is_no_extension() {
        assert_eq!(Format::from_name("README"), None);
    }
}
