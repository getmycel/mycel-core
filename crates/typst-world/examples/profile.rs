//! Where a warm compile of a long page spends its time, the way the app
//! compiles it: Mycel's default template and the checkbox rules around
//! `/doc.typ`, a one-word edit in the middle, then `compile` (Typst + SVG of
//! changed pages), `regions` (block crops) and `texts` (headings) as the
//! engine host asks for them after every compile.
//!
//! It reads the app's template and font store, so run it from the app's
//! `core/` submodule, or set `MYCEL_APP` to the app checkout.
//!
//!     cargo run -p mycel-world --release --example profile -- [blocks] [runs]
//!     (add `--features system-fonts` to register the system fonts like the desktop app)
//!
//! Prints the timings and Typst's own phase breakdown (from `typst-timing`),
//! and writes the full trace to `target/profile-trace.json` (open it in
//! `chrome://tracing` or Perfetto).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Instant;

use anyhow::{Context, Result};
use mycel_world::Engine;

const WORDS: [&str; 12] =
    ["lorem", "ipsum", "dolor", "sit", "amet", "consectetur", "adipiscing", "elit", "sed", "do", "eiusmod", "tempor"];

/// Byte ranges of blocks in the generated source.
type Ranges = Vec<(usize, usize)>;

/// One Chrome-trace event of `typst-timing`.
#[derive(serde::Deserialize)]
struct Event {
    name: String,
    ph: String,
    ts: f64,
}

/// A page of `n` blocks like the app's benchmark: a heading every 20 blocks,
/// a display equation every 100, paragraphs otherwise. Returns the source and
/// the byte ranges of the headings and the equations.
fn generate(n: usize) -> (String, Ranges, Ranges) {
    let (mut source, mut headings, mut maths) = (String::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let start = source.len();
        if i % 20 == 0 {
            let _ = write!(source, "== Section {}", i / 20 + 1);
            headings.push((start, source.len()));
        } else if i % 100 == 50 {
            let _ = write!(source, "$ sum_(k=1)^{i} k = ({i} ({i} + 1)) / 2 $");
            maths.push((start, source.len()));
        } else {
            let text: Vec<&str> = (0..12).map(|j| WORDS[(i + j) % WORDS.len()]).collect();
            let _ = write!(source, "Paragraph {i}: {}.", text.join(" "));
        }
        source.push_str("\n\n");
    }
    (source, headings, maths)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let blocks: usize = args.next().map_or(Ok(5000), |a| a.parse()).context("blocks")?;
    let runs: usize = args.next().map_or(Ok(7), |a| a.parse()).context("runs")?;

    let mut engine = Engine::new();
    // As the app's engines do: unchanged pages aren't exported again.
    engine.set_reuse_pages(true);
    // The template, checkbox rules and font store are the app's: read them from
    // the app checkout this repository is the `core/` submodule of, or `MYCEL_APP`.
    let app = std::env::var_os("MYCEL_APP").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
        std::path::PathBuf::from,
    );
    let read = |path: &str| {
        let path = app.join(path);
        std::fs::read_to_string(&path)
            .with_context(|| format!("{} (set MYCEL_APP to the app checkout)", path.display()))
    };
    let template = read("apps/web/src/default-template.typ")?;
    let checkboxes = read("apps/web/src/preview-checkboxes.typ")?;
    for entry in std::fs::read_dir(app.join("apps/web/public/fonts/store")).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "otf" || e == "ttf") {
            engine.world.add_font(std::fs::read(entry.path())?);
        }
    }
    // As the desktop app does: `--features system-fonts` adds the machine's fonts.
    #[cfg(feature = "system-fonts")]
    {
        let t = Instant::now();
        let system = mycel_world::system_fonts();
        println!("system font scan: {} faces in {:.0} ms", system.len(), ms(t));
        engine.world.add_font_files(&system);
    }
    let (source, headings, maths) = generate(blocks);
    let main = format!("{template}\n#show: mycel-default\n{checkboxes}\n#include \"/doc.typ\"\n");
    engine.world.set_file("/doc.typ", source.clone().into_bytes())?;
    engine.world.set_main(&main);

    let t = Instant::now();
    let cold = engine.compile();
    anyhow::ensure!(cold.ok, "cold compile failed: {:?}", cold.diagnostics.first());
    println!("{blocks} blocks, {} pages; cold compile {:.0} ms", cold.pages.len(), ms(t));

    // A one-word edit in the middle, alternating, so every run has a change.
    let middle = source.find(&format!("Paragraph {}:", blocks / 2 + 1)).context("middle paragraph")?;
    let edited = |k: usize| {
        let mut s = source.clone();
        s.insert_str(middle, if k.is_multiple_of(2) { "Edited " } else { "Changed " });
        s
    };
    let ranges_for_texts: Vec<(usize, usize)> = headings.clone();
    let (mut compile, mut svg_pages, mut regions, mut texts, mut main_reset) = (vec![], vec![], vec![], vec![], vec![]);
    for k in 0..runs {
        engine.world.set_file("/doc.typ", edited(k).into_bytes())?;
        let t = Instant::now();
        // The host sets main.typ before every render too (it also retries failed resources).
        engine.world.set_main(&main);
        main_reset.push(ms(t));
        let t = Instant::now();
        let out = engine.compile();
        compile.push(ms(t));
        svg_pages.push(out.pages.iter().filter(|p| !p.is_empty()).count());
        let t = Instant::now();
        let _ = engine.regions("/doc.typ", &maths, 3.0);
        regions.push(ms(t));
        let t = Instant::now();
        let _ = engine.texts("/doc.typ", &ranges_for_texts);
        texts.push(ms(t));
    }
    println!("warm, median of {runs} one-word edits:");
    println!("  set main.typ        {:>7.1} ms", median(main_reset));
    println!("  compile (+ SVG)     {:>7.1} ms  ({} changed pages re-rendered)", median(compile), {
        svg_pages.sort_unstable();
        svg_pages[svg_pages.len() / 2]
    });
    println!("  regions ({} maths)  {:>7.1} ms", maths.len(), median(regions));
    println!("  texts ({} headings) {:>7.1} ms", headings.len(), median(texts));

    // Typst's phases for one more warm edit.
    engine.world.set_file("/doc.typ", edited(runs).into_bytes())?;
    engine.world.set_main(&main);
    typst_timing::enable();
    let _ = engine.compile();
    typst_timing::disable();
    let mut trace = Vec::new();
    typst_timing::export_json(&mut trace, |_| (String::new(), 0)).map_err(anyhow::Error::msg)?;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/profile-trace.json");
    std::fs::write(path, &trace)?;
    print_phases(&trace)
}

/// Prints the total time per event name of a `typst-timing` trace, counting
/// only the outermost of nested same-name events.
fn print_phases(trace: &[u8]) -> Result<()> {
    let events: Vec<Event> = serde_json::from_slice(trace)?;
    let (mut open, mut depth, mut total) =
        (HashMap::<String, f64>::new(), HashMap::<String, usize>::new(), HashMap::<String, f64>::new());
    for e in &events {
        let d = depth.entry(e.name.clone()).or_default();
        if e.ph == "B" {
            if *d == 0 {
                open.insert(e.name.clone(), e.ts);
            }
            *d += 1;
        } else {
            *d = d.saturating_sub(1);
            if *d == 0
                && let Some(start) = open.remove(&e.name)
            {
                *total.entry(e.name.clone()).or_default() += (e.ts - start) / 1000.0;
            }
        }
    }
    let mut phases: Vec<_> = total.into_iter().collect();
    phases.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!("Typst phases of one warm compile (inclusive, ms; trace in target/profile-trace.json):");
    for (name, time) in phases.iter().take(14) {
        println!("  {name:<28} {time:>7.1}");
    }
    Ok(())
}
