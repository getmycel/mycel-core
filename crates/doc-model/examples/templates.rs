//! Template compatibility check (milestone 0, spike b).
//!
//! For each Typst Universe template: load its starter document, import it into
//! Mycel blocks, serialize back to Typst, and check both render identically.
//!
//!     cargo run -p mycel-doc-model --release --example templates -- charged-ieee ilm ...
//!
//! Sweep mode checks every template package (newest version) and writes one
//! JSON line per template: compile status, round trip, block census, what the
//! raw Typst blocks start with, and fonts the starter asks for. Templates
//! already in the output file are skipped, so a stopped sweep resumes.
//!
//!     cargo run -p mycel-doc-model --release --example templates -- --all --json out.jsonl [--limit N]
//!
//! Package archives are cached on disk in `~/.cache/mycel-sweep/packages`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use mycel_doc_model::{Node, from_typst, kind, to_typst};
use mycel_world::{Engine, Request, ResourceResponse};
use serde_json::{Value, json};

struct Args {
    names: Vec<String>,
    all: bool,
    json: Option<PathBuf>,
    limit: Option<usize>,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        names: Vec::new(),
        all: false,
        json: None,
        limit: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--all" => args.all = true,
            "--json" => args.json = Some(it.next().context("--json needs a path")?.into()),
            "--limit" => args.limit = Some(it.next().context("--limit needs a number")?.parse()?),
            _ => args.names.push(arg),
        }
    }
    Ok(args)
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let index: Vec<Value> = serde_json::from_slice(
        &ureq::get("https://packages.typst.org/preview/index.json")
            .call()?
            .body_mut()
            .with_config()
            .limit(50 << 20)
            .read_to_vec()?,
    )?;
    let latest = latest_versions(&index);
    let mut names = args.names.clone();
    if args.all {
        names.extend(
            index
                .iter()
                .filter(|p| p.get("template").is_some())
                .filter_map(|p| p["name"].as_str().map(str::to_owned)),
        );
        names.sort();
        names.dedup();
    }
    let done = match &args.json {
        Some(path) => already_done(path),
        None => HashSet::new(),
    };
    names.retain(|n| !done.contains(n));
    if let Some(limit) = args.limit {
        names.truncate(limit);
    }
    let mut out = match &args.json {
        Some(path) => Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?,
        ),
        None => None,
    };

    let (mut passed, mut failed) = (0, 0);
    let total = names.len();
    for (i, name) in names.iter().enumerate() {
        let version = latest.get(name.as_str()).context("unknown package")?;
        let started = Instant::now();
        let mut report = Report::new(name, version);
        let outcome = catch_unwind(AssertUnwindSafe(|| check(name, version, &mut report)))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("panicked")));
        report.millis = started.elapsed().as_millis();
        match outcome {
            Ok(()) => {
                passed += 1;
                println!(
                    "[{}/{total}] PASS {name}:{version} — {}",
                    i + 1,
                    report.summary()
                );
            }
            Err(e) => {
                failed += 1;
                report.error = Some(format!("{e:#}"));
                println!("[{}/{total}] FAIL {name}:{version} — {e:#}", i + 1);
            }
        }
        if let Some(file) = out.as_mut() {
            writeln!(file, "{}", report.to_json())?;
        }
    }
    println!("\n{passed} passed, {failed} failed");
    Ok(())
}

/// Newest version of each package, by numeric comparison.
fn latest_versions(index: &[Value]) -> HashMap<&str, String> {
    let parse = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let mut latest: HashMap<&str, String> = HashMap::new();
    for p in index {
        let (Some(name), Some(version)) = (p["name"].as_str(), p["version"].as_str()) else {
            continue;
        };
        let newer = latest
            .get(name)
            .is_none_or(|old| parse(version) > parse(old));
        if newer {
            latest.insert(name, version.to_owned());
        }
    }
    latest
}

/// Names already in a sweep output file.
fn already_done(path: &PathBuf) -> HashSet<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["name"].as_str().map(str::to_owned))
        .collect()
}

/// What one template check found.
#[derive(Default)]
struct Report {
    name: String,
    version: String,
    /// The unmodified starter compiles.
    compiles: Option<bool>,
    /// Import → serialize renders the same pages.
    identical: Option<bool>,
    /// First page that differs after the round trip.
    first_diff_page: Option<usize>,
    pages: usize,
    has_template_header: bool,
    /// Node kind → count, over the whole tree.
    kinds: BTreeMap<String, usize>,
    /// Top-level blocks: total, raw Typst, function blocks.
    top_blocks: usize,
    top_raw: usize,
    top_function: usize,
    /// What raw Typst blocks (and inline raw) start with → count.
    raw_heads: BTreeMap<String, usize>,
    /// Function block names → count.
    functions: BTreeMap<String, usize>,
    /// Share of the starter's source bytes that sits in raw Typst.
    raw_source_bytes: usize,
    source_bytes: usize,
    fonts: BTreeSet<String>,
    compile_errors: Vec<String>,
    error: Option<String>,
    millis: u128,
    /// Most compile passes a render needed before its requests settled.
    passes: usize,
}

impl Report {
    fn new(name: &str, version: &str) -> Self {
        Self {
            name: name.to_owned(),
            version: version.to_owned(),
            ..Self::default()
        }
    }

    fn summary(&self) -> String {
        format!(
            "{} pages identical; template={}; {} blocks ({} raw Typst, {} function blocks)",
            self.pages, self.has_template_header, self.top_blocks, self.top_raw, self.top_function,
        )
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "version": self.version,
            "compiles": self.compiles,
            "identical": self.identical,
            "first_diff_page": self.first_diff_page,
            "pages": self.pages,
            "has_template_header": self.has_template_header,
            "top_blocks": self.top_blocks,
            "top_raw": self.top_raw,
            "top_function": self.top_function,
            "raw_source_bytes": self.raw_source_bytes,
            "source_bytes": self.source_bytes,
            "kinds": self.kinds,
            "raw_heads": self.raw_heads,
            "functions": self.functions,
            "fonts": self.fonts,
            "compile_errors": self.compile_errors,
            "error": self.error,
            "millis": self.millis,
            "passes": self.passes,
        })
    }

    fn census(&mut self, node: &Node) {
        *self.kinds.entry(node.kind.clone()).or_default() += 1;
        if node.kind == kind::RAW_TYPST || node.kind == kind::RAW_INLINE {
            let source = node.str_attr("source").unwrap_or_default();
            self.raw_source_bytes += source.len();
            let place = if node.kind == kind::RAW_INLINE {
                "inline"
            } else {
                "block"
            };
            *self
                .raw_heads
                .entry(format!("{place} {}", raw_head(source)))
                .or_default() += 1;
        }
        if node.kind == kind::FUNCTION_BLOCK {
            let name = node.str_attr("name").unwrap_or("?").to_owned();
            *self.functions.entry(name).or_default() += 1;
        }
        for child in &node.content {
            self.census(child);
        }
    }
}

/// What a raw Typst snippet starts with: `#grid`, `#set text`, `#show heading`,
/// `#let`, `<comment>`, `<markup>`…
fn raw_head(source: &str) -> String {
    let s = source.trim_start();
    if s.starts_with("//") || s.starts_with("/*") {
        return "<comment>".into();
    }
    let Some(code) = s.strip_prefix('#') else {
        return match s.chars().next() {
            Some('$') => "<math>",
            Some('@') => "<ref>",
            Some('<') => "<label>",
            Some('\\') => "<escape>",
            _ => "<markup>",
        }
        .into();
    };
    let ident = |t: &str| -> String {
        t.chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect::<String>()
    };
    let head = ident(code);
    match head.as_str() {
        "set" | "show" => {
            let rest = code[head.len()..].trim_start();
            let target = ident(rest);
            if target.is_empty() {
                format!("#{head} {}", rest.chars().next().unwrap_or(' '))
            } else {
                format!("#{head} {target}")
            }
        }
        "" => format!("#{}", code.chars().next().unwrap_or(' ')),
        _ => format!("#{}", head.trim_end_matches('.')),
    }
}

/// A local disk cache for package archives, keyed by spec.
fn cache_path(spec: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let file = spec.trim_start_matches('@').replace(['/', ':'], "_");
    Some(
        PathBuf::from(home)
            .join(".cache/mycel-sweep/packages")
            .join(format!("{file}.tar.gz")),
    )
}

fn download(spec: &str) -> Result<Vec<u8>> {
    let cached = cache_path(spec);
    if let Some(bytes) = cached.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Ok(bytes);
    }
    let (ns, rest) = spec
        .trim_start_matches('@')
        .split_once('/')
        .context("spec")?;
    let (name, version) = rest.split_once(':').context("spec")?;
    let url = format!("https://packages.typst.org/{ns}/{name}-{version}.tar.gz");
    let bytes = ureq::get(&url)
        .call()?
        .body_mut()
        .with_config()
        .limit(50 << 20)
        .read_to_vec()?;
    if let Some(path) = cached {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, &bytes)?;
    }
    Ok(bytes)
}

/// All files in a package archive: path → bytes.
fn unpack(archive: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut files = HashMap::new();
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() {
            let path = entry
                .path()?
                .to_string_lossy()
                .trim_start_matches("./")
                .to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            files.insert(path, data);
        }
    }
    Ok(files)
}

fn check(name: &str, version: &str, report: &mut Report) -> Result<()> {
    let spec = format!("@preview/{name}:{version}");
    let files = unpack(&download(&spec)?)?;
    let manifest: toml::Table = toml::from_str(std::str::from_utf8(
        files.get("typst.toml").context("no typst.toml")?,
    )?)?;
    let template = manifest
        .get("template")
        .and_then(|t| t.as_table())
        .context("not a template")?;
    let dir = template
        .get("path")
        .and_then(|v| v.as_str())
        .context("template.path")?
        .trim_matches('/');
    let entry = template
        .get("entrypoint")
        .and_then(|v| v.as_str())
        .context("template.entrypoint")?;
    let main = String::from_utf8(
        files
            .get(&format!("{dir}/{entry}"))
            .context("entrypoint missing")?
            .clone(),
    )?;

    // The census doesn't need a compile, so it's there even when rendering fails.
    let blocks = from_typst(&main);
    report.source_bytes = main.len();
    report.has_template_header = blocks.attrs.contains_key("template");
    report.top_blocks = blocks.content.len();
    report.top_raw = blocks
        .content
        .iter()
        .filter(|n| n.kind == kind::RAW_TYPST)
        .count();
    report.top_function = blocks
        .content
        .iter()
        .filter(|n| n.kind == kind::FUNCTION_BLOCK)
        .count();
    for node in &blocks.content {
        report.census(node);
    }

    // Starter files import the package by its published spec.
    std::fs::write(
        std::env::temp_dir().join(format!("mycel-{name}.orig.typ")),
        &main,
    )?;
    let original = match render(&main, dir, &files, report) {
        Ok(pages) => pages,
        Err(e) => {
            report.compiles = Some(false);
            return Err(e.context("original"));
        }
    };
    report.compiles = Some(true);
    report.pages = original.len();
    let serialized = to_typst(&blocks)?.source;
    let path = std::env::temp_dir().join(format!("mycel-{name}.typ"));
    std::fs::write(&path, &serialized)?;
    let round_tripped = render(&serialized, dir, &files, report).context("round-tripped")?;
    if original != round_tripped {
        report.identical = Some(false);
        report.first_diff_page = original
            .iter()
            .zip(&round_tripped)
            .position(|(a, b)| a != b)
            .or(Some(original.len().min(round_tripped.len())));
        bail!(
            "rendering differs (serialized source in {})",
            path.display()
        );
    }
    report.identical = Some(true);
    Ok(())
}

/// Compile `main` with the template's other files available, fetching
/// packages until done. Returns the SVG pages.
fn render(
    main: &str,
    dir: &str,
    files: &HashMap<String, Vec<u8>>,
    report: &mut Report,
) -> Result<Vec<String>> {
    let mut engine = Engine::new();
    engine.world.set_today(2026, 11, 29);
    for (path, data) in files {
        if let Some(rel) = path.strip_prefix(&format!("{dir}/")) {
            engine.world.set_file(&format!("/{rel}"), data.clone())?;
        }
    }
    engine.world.set_main(main);
    for pass in 1..=20 {
        report.passes = report.passes.max(pass);
        let out = engine.compile();
        if out.requests.is_empty() {
            if !out.ok {
                let msgs: Vec<_> = out
                    .diagnostics
                    .iter()
                    .filter(|d| d.severity == mycel_world::Severity::Error)
                    .map(|d| d.message.clone())
                    .collect();
                report.compile_errors.clone_from(&msgs);
                bail!("does not compile: {}", msgs.join("; "));
            }
            return Ok(out.pages);
        }
        for request in out.requests {
            match request {
                Request::Package { spec } => {
                    let archive = download(&spec)?;
                    engine.world.add_package_archive(&spec, &archive)?;
                }
                Request::Resource { kind, key, .. } => engine.world.resolve_resource(
                    &kind,
                    &key,
                    ResourceResponse::Error {
                        message: "offline".into(),
                    },
                ),
                // Both renders of a template miss the same fonts, so the
                // comparison stays fair without a font store.
                Request::Font { family } => {
                    report.fonts.insert(family);
                }
            }
        }
    }
    bail!("requests did not settle")
}
