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
    /// Packages to fetch before asking again.
    pub requests: Vec<Request>,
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
        let template = manifest.template.ok_or_else(|| TemplateError::NotATemplate(spec.to_owned()))?;

        let dir = format!("/{}/", template.path.trim_matches('/'));
        let entrypoint = template.entrypoint.trim_start_matches('/').to_owned();
        let entry_path = format!("{dir}{entrypoint}");
        let source = self
            .world
            .package_bytes(spec, &entry_path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| TemplateError::MissingEntrypoint { spec: spec.to_owned(), path: entry_path.clone() })?
            .to_owned();
        let files = paths
            .iter()
            .filter(|path| **path != entry_path)
            .filter_map(|path| path.strip_prefix(&dir))
            .map(str::to_owned)
            .collect();
        Ok(TemplateStarter {
            entrypoint,
            source,
            files,
            thumbnail: template.thumbnail.map(|t| t.to_string()),
            requests: Vec::new(),
        })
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
