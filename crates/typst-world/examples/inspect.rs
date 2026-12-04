//! List the functions a Universe package exports, with their parameters, the
//! way the template options form and the slash menu see them.
//!
//!     cargo run -p mycel-world --release --example inspect -- @preview/charged-ieee:0.1.4

use anyhow::{Context, Result, bail};
use mycel_world::{Engine, ParamKind, Request};

/// Upper bound on fetch rounds (the package, then packages it imports).
const MAX_ROUNDS: usize = 10;

fn main() -> Result<()> {
    let spec = std::env::args().nth(1).context("usage: inspect <@namespace/name:version>")?;
    let mut engine = Engine::new();
    // As the app does, for packages that read `datetime.today()`.
    engine.world.set_today(2026, 1, 1);
    for _ in 0..MAX_ROUNDS {
        let found = engine.package_functions(&spec)?;
        if found.requests.is_empty() {
            for f in found.functions {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|p| {
                        let name = p.name.as_deref().unwrap_or("_");
                        match (p.kind, &p.default) {
                            (ParamKind::Variadic, _) => format!("..{name}"),
                            (_, Some(default)) => format!("{name}: {default}"),
                            (_, None) => name.to_owned(),
                        }
                    })
                    .collect();
                println!("{}({})", f.name, params.join(", "));
                if let Some(docs) = f.docs {
                    println!("    /// {}", docs.lines().next().unwrap_or_default());
                }
            }
            return Ok(());
        }
        for request in found.requests {
            let Request::Package { spec } = request else { continue };
            let (ns, rest) = spec.trim_start_matches('@').split_once('/').context("bad spec")?;
            let (name, version) = rest.split_once(':').context("bad spec")?;
            let url = format!("https://packages.typst.org/{ns}/{name}-{version}.tar.gz");
            eprintln!("fetching {spec}");
            let archive = ureq::get(&url).call()?.body_mut().read_to_vec()?;
            engine.world.add_package_archive(&spec, &archive)?;
        }
    }
    bail!("package requests did not settle after {MAX_ROUNDS} rounds")
}
