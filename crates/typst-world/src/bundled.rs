//! Mycel's plugins (`plugins/`, Typst's `<name>/<version>/` layout) built into
//! the binary, for hosts that ship them instead of fetching them: the desktop
//! app resolves `@mycel/<name>:<version>` here instead of on Typst Universe.
//! Behind the `bundled-plugins` feature, so the WASM engine stays as small as
//! before (the web app serves the plugins as files).

use include_dir::{Dir, include_dir};

static PLUGINS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../plugins");

/// Every plugin version built in, as package specs (`@mycel/callouts:0.1.0`).
#[must_use]
pub fn specs() -> Vec<String> {
    PLUGINS
        .dirs()
        .flat_map(|name| {
            name.dirs().filter_map(move |version| {
                let name = name.path().file_name()?.to_str()?;
                let version = version.path().file_name()?.to_str()?;
                Some(format!("@mycel/{name}:{version}"))
            })
        })
        .collect()
}

/// The files of plugin `spec` (paths relative to the package root, with `/`),
/// or `None` when it isn't a built-in plugin.
#[must_use]
pub fn files(spec: &str) -> Option<Vec<(String, Vec<u8>)>> {
    let rest = spec.strip_prefix("@mycel/")?;
    let (name, version) = rest.split_once(':')?;
    let root = PLUGINS.get_dir(format!("{name}/{version}"))?;
    let mut out = Vec::new();
    collect(root, root.path(), &mut out);
    Some(out)
}

fn collect(dir: &Dir<'_>, root: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
    for file in dir.files() {
        if let Ok(relative) = file.path().strip_prefix(root) {
            out.push((relative.to_string_lossy().replace('\\', "/"), file.contents().to_vec()));
        }
    }
    for sub in dir.dirs() {
        collect(sub, root, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_should_list_every_built_in_plugin_version() {
        let specs = specs();
        assert!(specs.contains(&"@mycel/github-card:0.2.0".to_owned()));
        assert!(specs.contains(&"@mycel/callouts:0.1.0".to_owned()));
    }

    #[test]
    fn files_should_hold_the_manifest_and_entrypoint() {
        let card = files("@mycel/github-card:0.2.0").expect("built in");
        let paths: Vec<&str> = card.iter().map(|(p, _)| p.as_str()).collect();
        assert!(paths.contains(&"typst.toml"));
        assert!(paths.contains(&"lib.typ"));
        assert!(files("@preview/cetz:0.4.0").is_none());
    }
}
