//! Compile a `.typ` file the way a Mycel host does: compile, fetch whatever
//! the world requested (Universe packages, `@mycel/sdk` HTTP resources),
//! resolve, recompile until nothing is pending, then write a PDF.
//!
//!     cargo run -p mycel-world --release --example compile -- doc.typ out.pdf

use std::time::Instant;

use anyhow::{Context, Result, bail};
use mycel_world::{Engine, Request, ResourceResponse};

/// Upper bound on compile passes; each pass resolves at least one request.
const MAX_PASSES: usize = 20;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = args.next().context("usage: compile <input.typ> [output.pdf]")?;
    let output = args.next().unwrap_or_else(|| "out.pdf".into());

    let mut engine = Engine::new();
    engine.world.set_main(&std::fs::read_to_string(&input).context("reading input")?);

    for pass in 1..=MAX_PASSES {
        let t = Instant::now();
        let out = engine.compile();
        eprintln!(
            "pass {pass}: {:?}, ok={}, pages={}, requests={}",
            t.elapsed(),
            out.ok,
            out.pages.len(),
            out.requests.len()
        );
        for d in &out.diagnostics {
            eprintln!("  {:?} {} ({:?} {:?})", d.severity, d.message, d.file, d.range);
        }
        if out.requests.is_empty() {
            if !out.ok {
                bail!("compilation failed");
            }
            if std::path::Path::new(&output).extension().is_some_and(|e| e.eq_ignore_ascii_case("html")) {
                let html = engine.html();
                for d in &html.diagnostics {
                    eprintln!("html: {:?} {}", d.severity, d.message);
                }
                std::fs::write(&output, html.html.context("HTML export failed")?).context("writing html")?;
            } else {
                std::fs::write(&output, engine.pdf()?).context("writing pdf")?;
            }
            eprintln!("wrote {output}");
            return Ok(());
        }
        for request in out.requests {
            fetch(&mut engine, request)?;
        }
    }
    bail!("requests did not settle after {MAX_PASSES} passes")
}

fn fetch(engine: &mut Engine, request: Request) -> Result<()> {
    match request {
        Request::Package { spec } => {
            // "@preview/name:1.2.3" → https://packages.typst.org/preview/name-1.2.3.tar.gz
            let (ns, rest) = spec.trim_start_matches('@').split_once('/').context("bad spec")?;
            let (name, version) = rest.split_once(':').context("bad spec")?;
            let url = format!("https://packages.typst.org/{ns}/{name}-{version}.tar.gz");
            eprintln!("  fetching package {spec}");
            let archive = ureq::get(&url).call()?.body_mut().read_to_vec()?;
            engine.world.add_package_archive(&spec, &archive)?;
        }
        Request::Resource { kind, key, descriptor } => {
            let url = descriptor["url"].as_str().unwrap_or_default();
            eprintln!("  fetching {kind} {url}");
            let response = match ureq::get(url).header("User-Agent", "mycel-example").call() {
                Ok(mut resp) => ResourceResponse::Ok {
                    code: resp.status().as_u16(),
                    content_type: resp
                        .headers()
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .into(),
                    body: resp.body_mut().read_to_vec().unwrap_or_default(),
                },
                Err(e) => ResourceResponse::Error { message: e.to_string() },
            };
            engine.world.resolve_resource(&kind, &key, response);
        }
        // The example has no font store; the family stays missing (a warning).
        Request::Font { family } => eprintln!("  no font store for {family}"),
    }
    Ok(())
}
