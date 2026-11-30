//! Template compatibility check (milestone 0, spike b).
//!
//! For each Typst Universe template: load its starter document, import it into
//! Mycel blocks, serialize back to Typst, and check both render identically.
//!
//!     cargo run -p mycel-doc-model --release --example templates -- charged-ieee ilm ...

use std::collections::HashMap;
use std::io::Read;

use anyhow::{Context, Result, bail};
use mycel_doc_model::{from_typst, kind, to_typst};
use mycel_world::{Engine, Request, ResourceResponse};

fn main() -> Result<()> {
    let names: Vec<String> = std::env::args().skip(1).collect();
    let index: Vec<serde_json::Value> = serde_json::from_slice(
        &ureq::get("https://packages.typst.org/preview/index.json")
            .call()?
            .body_mut()
            .with_config()
            .limit(50 << 20)
            .read_to_vec()?,
    )?;
    let mut packages: HashMap<String, Vec<u8>> = HashMap::new();
    let (mut passed, mut failed) = (0, 0);

    for name in &names {
        let version = index
            .iter()
            .filter(|p| p["name"] == name.as_str())
            .filter_map(|p| p["version"].as_str())
            .next_back()
            .context("unknown package")?
            .to_string();
        match check(name, &version, &mut packages) {
            Ok(summary) => {
                passed += 1;
                println!("PASS {name}:{version} — {summary}");
            }
            Err(e) => {
                failed += 1;
                println!("FAIL {name}:{version} — {e:#}");
            }
        }
    }
    println!("\n{passed} passed, {failed} failed");
    Ok(())
}

fn download(spec: &str, cache: &mut HashMap<String, Vec<u8>>) -> Result<Vec<u8>> {
    if let Some(bytes) = cache.get(spec) {
        return Ok(bytes.clone());
    }
    let (ns, rest) = spec.trim_start_matches('@').split_once('/').context("spec")?;
    let (name, version) = rest.split_once(':').context("spec")?;
    let url = format!("https://packages.typst.org/{ns}/{name}-{version}.tar.gz");
    let bytes = ureq::get(&url).call()?.body_mut().with_config().limit(50 << 20).read_to_vec()?;
    cache.insert(spec.to_string(), bytes.clone());
    Ok(bytes)
}

/// All files in a package archive: path → bytes.
fn unpack(archive: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut files = HashMap::new();
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() {
            let path = entry.path()?.to_string_lossy().trim_start_matches("./").to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            files.insert(path, data);
        }
    }
    Ok(files)
}

fn check(name: &str, version: &str, cache: &mut HashMap<String, Vec<u8>>) -> Result<String> {
    let spec = format!("@preview/{name}:{version}");
    let files = unpack(&download(&spec, cache)?)?;
    let manifest: toml::Table = toml::from_str(std::str::from_utf8(&files["typst.toml"])?)?;
    let template = manifest.get("template").and_then(|t| t.as_table()).context("not a template")?;
    let dir = template["path"].as_str().context("template.path")?.trim_matches('/');
    let entry = template["entrypoint"].as_str().context("template.entrypoint")?;
    let main = String::from_utf8(files[&format!("{dir}/{entry}")].clone())?;

    // Starter files import the package by its published spec.
    std::fs::write(std::env::temp_dir().join(format!("mycel-{name}.orig.typ")), &main)?;
    let original = render(&main, dir, &files, cache).context("original")?;
    let blocks = from_typst(&main);
    let serialized = to_typst(&blocks)?.source;
    let path = std::env::temp_dir().join(format!("mycel-{name}.typ"));
    std::fs::write(&path, &serialized)?;
    let round_tripped = render(&serialized, dir, &files, cache).context("round-tripped")?;
    if original != round_tripped {
        bail!("rendering differs (serialized source in {})", path.display());
    }

    let count = |k: &str| blocks.content.iter().filter(|n| n.kind == k).count();
    let raw = count(kind::RAW_TYPST);
    let total = blocks.content.len();
    Ok(format!(
        "{} pages identical; template={}; {total} blocks ({raw} raw Typst, {} function blocks)",
        original.len(),
        blocks.attrs.contains_key("template"),
        count(kind::FUNCTION_BLOCK),
    ))
}

/// Compile `main` with the template's other files available, fetching
/// packages until done. Returns the SVG pages.
fn render(
    main: &str,
    dir: &str,
    files: &HashMap<String, Vec<u8>>,
    cache: &mut HashMap<String, Vec<u8>>,
) -> Result<Vec<String>> {
    let mut engine = Engine::new();
    engine.world.set_today(2026, 11, 29);
    for (path, data) in files {
        if let Some(rel) = path.strip_prefix(&format!("{dir}/")) {
            engine.world.set_file(&format!("/{rel}"), data.clone())?;
        }
    }
    engine.world.set_main(main);
    for _ in 0..20 {
        let out = engine.compile();
        if out.requests.is_empty() {
            if !out.ok {
                let msgs: Vec<_> = out
                    .diagnostics
                    .iter()
                    .filter(|d| d.severity == mycel_world::Severity::Error)
                    .map(|d| d.message.clone())
                    .collect();
                bail!("does not compile: {}", msgs.join("; "));
            }
            return Ok(out.pages);
        }
        for request in out.requests {
            match request {
                Request::Package { spec } => {
                    let archive = download(&spec, cache)?;
                    engine.world.add_package_archive(&spec, &archive)?;
                }
                Request::Resource { kind, key, .. } => engine.world.resolve_resource(
                    &kind,
                    &key,
                    ResourceResponse::Error { message: "offline".into() },
                ),
                // Both renders of a template miss the same fonts, so the
                // comparison stays fair without a font store.
                Request::Font { .. } => {}
            }
        }
    }
    bail!("requests did not settle")
}
