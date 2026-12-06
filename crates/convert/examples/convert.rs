//! Converts a `.docx` or Markdown file and prints the Typst the page would
//! hold, then what was left out.
//!
//! `cargo run -p mycel-convert --example convert -- report.docx [out-dir]`
//!
//! With `out-dir`, writes `main.typ` and the document's files there, so
//! `typst compile out-dir/main.typ` shows the result.

use std::path::Path;

use anyhow::{Context, bail};
use mycel_convert::{Format, Options, convert};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(input) = args.next() else { bail!("usage: convert <file.docx|file.md> [out-dir]") };
    let format = Format::from_name(&input).context("not a .docx or .md file")?;
    let bytes = std::fs::read(&input).with_context(|| format!("reading {input}"))?;
    let converted = convert(format, &bytes, Options::default())?;
    let source = mycel_doc_model::to_typst(&converted.doc)?.source;
    println!("{source}");
    eprintln!("title: {:?}", converted.title);
    for note in &converted.notes {
        eprintln!("note: {note}");
    }
    if let Some(out) = args.next() {
        let out = Path::new(&out);
        std::fs::create_dir_all(out)?;
        std::fs::write(out.join("main.typ"), &source)?;
        for file in &converted.files {
            let path = out.join(&file.path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &file.data)?;
        }
    }
    Ok(())
}
