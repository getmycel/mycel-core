//! "New from template": the starter files of a Universe template package
//! (its `[template]` section in `typst.toml`).

use serde::{Deserialize, Serialize};
use typst::syntax::package::{PackageManifest, PackageSpec};

use crate::{Engine, Request};

/// The starter of a template package, from [`Engine::template_starter`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateStarter {
    /// The starter's main file, e.g. `main.typ`, relative to the template
    /// directory. Empty while `requests` isn't.
    pub entrypoint: String,
    /// Its source.
    pub source: String,
    /// The template directory's other files (bibliographies, images,
    /// included chapters), relative to it, e.g. `refs.bib`. Copy them into
    /// the project with [`Engine::template_file`] so the starter compiles.
    pub files: Vec<String>,
    /// The package's path of the thumbnail, if it has one.
    pub thumbnail: Option<String>,
    /// The package's starters when it has more than one (a thesis and a
    /// report, say), so the user can pick; empty for the usual single one.
    pub starters: Vec<TemplateChoice>,
    /// Packages to fetch before asking again.
    pub requests: Vec<Request>,
}

/// One of a template package's starters (see [`TemplateStarter::starters`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateChoice {
    /// What to call it, e.g. `Long report`.
    pub name: String,
    /// Its main file, relative to the template directory.
    pub entrypoint: String,
    /// The package's path of its thumbnail, if it has its own.
    pub thumbnail: Option<String>,
}

/// `[tool.mycel] templates`: a package's starters, when it has several.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ToolTemplates {
    templates: Vec<ListedTemplate>,
}

#[derive(Debug, Deserialize)]
struct ListedTemplate {
    name: String,
    entrypoint: String,
    #[serde(default)]
    thumbnail: Option<String>,
}

/// The function a starter applies with `#show: <function>.with(..)` (or
/// `#show: <function>`), if the file imports package `name`.
fn starter_function(source: &str, name: &str) -> Option<String> {
    let imports_it = source.contains(&format!("/{name}:"));
    if !imports_it {
        return None;
    }
    source.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("#show:")?.trim_start();
        let function: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
        (!function.is_empty() && rest[function.len()..].trim_start().chars().next().is_none_or(|c| c == '.')).then_some(function)
    })
}

/// Whether `path` names a Typst source file.
fn is_typ(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
}

/// `long-report` → `Long report`.
fn title_case(function: &str) -> String {
    let words = function.replace(['-', '_'], " ");
    let mut chars = words.chars();
    chars.next().map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// Why a template's starter couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    /// The spec isn't of the form `@namespace/name:version`.
    #[error("invalid package spec `{0}`")]
    InvalidSpec(String),
    /// The package has no readable `typst.toml`.
    #[error("package `{spec}` has an invalid manifest: {reason}")]
    InvalidManifest {
        /// The package.
        spec: String,
        /// What went wrong.
        reason: String,
    },
    /// The manifest has no `[template]` section.
    #[error("package `{0}` is not a template")]
    NotATemplate(String),
    /// The `[template]` entrypoint is missing or not UTF-8.
    #[error("template entrypoint `{path}` of `{spec}` is missing or not UTF-8")]
    MissingEntrypoint {
        /// The package.
        spec: String,
        /// The entrypoint's path in the package.
        path: String,
    },
}

impl Engine {
    /// The starter files of the template package `spec`.
    ///
    /// If the package isn't loaded yet, the result is empty apart from a
    /// [`Request`] for it, as with [`Engine::compile`].
    ///
    /// # Errors
    /// Fails on an invalid spec, a missing or invalid `typst.toml`, a package
    /// without a `[template]` section, or a missing entrypoint.
    pub fn template_starter(&self, spec: &str) -> Result<TemplateStarter, TemplateError> {
        self.template_starter_for(spec, None)
    }

    /// Like [`Engine::template_starter`], for one of the package's starters:
    /// `entrypoint` names it (relative to the template directory, as
    /// [`TemplateStarter::starters`] lists them); `None` is the
    /// `[template]` entrypoint. The other starters' main files are left out
    /// of [`TemplateStarter::files`], unless this one names them.
    ///
    /// # Errors
    /// As [`Engine::template_starter`], and when `entrypoint` isn't a
    /// `.typ` file in the template directory.
    pub fn template_starter_for(&self, spec: &str, entrypoint: Option<&str>) -> Result<TemplateStarter, TemplateError> {
        if spec.parse::<PackageSpec>().is_err() {
            return Err(TemplateError::InvalidSpec(spec.to_owned()));
        }
        let Some(paths) = self.world.package_paths(spec) else {
            return Ok(TemplateStarter {
                requests: vec![Request::Package { spec: spec.to_owned() }],
                ..TemplateStarter::default()
            });
        };
        let invalid = |reason: String| TemplateError::InvalidManifest { spec: spec.to_owned(), reason };
        let manifest = self.world.package_bytes(spec, "/typst.toml").ok_or_else(|| invalid("missing".into()))?;
        let manifest = std::str::from_utf8(manifest).map_err(|e| invalid(e.to_string()))?;
        let manifest: PackageManifest = toml::from_str(manifest).map_err(|e| invalid(e.to_string()))?;
        let template = manifest.template.clone().ok_or_else(|| TemplateError::NotATemplate(spec.to_owned()))?;

        let dir = format!("/{}/", template.path.trim_matches('/'));
        let starters = self.starters(spec, &manifest, &dir, &paths);
        let entrypoint = entrypoint.map_or_else(
            || template.entrypoint.trim_start_matches('/').to_owned(),
            |e| e.trim_start_matches('/').to_owned(),
        );
        if entrypoint.split('/').any(|part| part == "..") || !is_typ(&entrypoint) {
            return Err(TemplateError::MissingEntrypoint { spec: spec.to_owned(), path: entrypoint });
        }
        let entry_path = format!("{dir}{entrypoint}");
        let source = self
            .world
            .package_bytes(spec, &entry_path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| TemplateError::MissingEntrypoint { spec: spec.to_owned(), path: entry_path.clone() })?
            .to_owned();
        // Other starters' main files are left out, unless a kept file names
        // them: a starter `#include`s a sibling that also applies the
        // template (vienna-tech's `sections.typ`), which may include another
        // (tlacuache's `capitulo1.typ` → `seccion1.typ`).
        let mut others: Vec<String> = starters
            .iter()
            .filter(|s| s.entrypoint != entrypoint)
            .map(|s| format!("{dir}{}", s.entrypoint))
            .collect();
        let mut named: Vec<String> = paths
            .iter()
            .filter(|path| is_typ(path) && !others.contains(path))
            .chain(std::iter::once(&entry_path))
            .filter_map(|path| self.world.package_bytes(spec, path))
            .filter_map(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
            .collect();
        while let Some(text) = named.pop() {
            others.retain(|other| {
                let name = other.strip_prefix(&dir).unwrap_or(other);
                if !text.contains(name) {
                    return true;
                }
                if let Some(kept) = self.world.package_bytes(spec, other).and_then(|bytes| std::str::from_utf8(bytes).ok()) {
                    named.push(kept.to_owned());
                }
                false
            });
        }
        // The entrypoint becomes the page's main file under another name. A
        // starter that names its own file (min-manual's `read("manual.typ")`)
        // keeps a copy of it under that name, which later edits don't follow.
        let names_itself = source.contains(&format!("\"{entrypoint}\""));
        let files = paths
            .iter()
            .filter(|path| (**path != entry_path || names_itself) && !others.contains(path))
            .filter_map(|path| path.strip_prefix(&dir))
            .map(str::to_owned)
            .collect();
        let thumbnail = starters
            .iter()
            .find(|s| s.entrypoint == entrypoint)
            .and_then(|s| s.thumbnail.clone())
            .or_else(|| template.thumbnail.map(|t| t.to_string()));
        Ok(TemplateStarter { entrypoint, source, files, thumbnail, starters, requests: Vec::new() })
    }

    /// The starters of a template package: `[tool.mycel] templates` when
    /// the manifest lists them; otherwise the `.typ` files at the top of the
    /// template directory that import this package and apply one of its
    /// functions with `#show:` (the `[template]` entrypoint first). One
    /// starter (or none found) means just `[template]`.
    fn starters(&self, spec: &str, manifest: &PackageManifest, dir: &str, paths: &[String]) -> Vec<TemplateChoice> {
        if let Some(listed) = manifest
            .tool
            .sections
            .get("mycel")
            .and_then(|table| table.clone().try_into::<ToolTemplates>().ok())
            .filter(|tool| !tool.templates.is_empty())
        {
            return listed
                .templates
                .into_iter()
                .map(|t| TemplateChoice { name: t.name, entrypoint: t.entrypoint.trim_start_matches('/').to_owned(), thumbnail: t.thumbnail })
                .collect();
        }
        let main = manifest.template.as_ref().map_or_default(|t| t.entrypoint.trim_start_matches('/').to_owned());
        let name = &manifest.package.name;
        let mut found: Vec<TemplateChoice> = paths
            .iter()
            .filter_map(|path| path.strip_prefix(dir))
            .filter(|rel| !rel.contains('/') && is_typ(rel))
            .filter_map(|rel| {
                let source = std::str::from_utf8(self.world.package_bytes(spec, &format!("{dir}{rel}"))?).ok()?;
                let function = starter_function(source, name)?;
                Some(TemplateChoice { name: title_case(&function), entrypoint: rel.to_owned(), thumbnail: None })
            })
            .collect();
        found.sort_by_key(|choice| (choice.entrypoint != main, choice.entrypoint.clone()));
        if found.len() < 2 { Vec::new() } else { found }
    }

    /// A file of a template's starter directory, by its path relative to it
    /// (as [`TemplateStarter::files`] lists it). `None` if the package isn't
    /// loaded, isn't a template or lacks the file.
    pub fn template_file(&self, spec: &str, path: &str) -> Option<Vec<u8>> {
        let manifest = std::str::from_utf8(self.world.package_bytes(spec, "/typst.toml")?).ok()?;
        let template = toml::from_str::<PackageManifest>(manifest).ok()?.template?;
        let dir = template.path.trim_matches('/');
        let path = path.trim_start_matches('/');
        // Keep reads inside the template directory.
        if path.split('/').any(|part| part == "..") {
            return None;
        }
        self.world.package_bytes(spec, &format!("/{dir}/{path}")).map(<[u8]>::to_vec)
    }
}
