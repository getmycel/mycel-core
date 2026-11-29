//! Import `.typ` files and write the block JSON, e.g. as editor test fixtures.
//!
//!     cargo run -p mycel-doc-model --example to_json -- <out-dir> a.typ b.typ ...

use std::path::Path;

use anyhow::{Context, Result};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let out_dir = args.next().context("usage: to_json <out-dir> <files...>")?;
    for input in args {
        let source = std::fs::read_to_string(&input).with_context(|| format!("reading {input}"))?;
        let doc = mycel_doc_model::from_typst(&source);
        let stem = Path::new(&input).file_stem().context("file name")?.to_string_lossy();
        let path = Path::new(&out_dir).join(format!("{stem}.json"));
        std::fs::write(&path, serde_json::to_string_pretty(&doc)?)?;
        println!("{}", path.display());
    }
    Ok(())
}
