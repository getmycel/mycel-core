//! Mycel plugins: Typst packages with a `[tool.mycel]` section in
//! `typst.toml` that declares what the plugin may fetch and the slash
//! commands it adds:
//!
//! ```toml
//! [tool.mycel]
//! permissions = { http = ["api.github.com"] }
//!
//! [[tool.mycel.commands]]
//! name = "github"            # what the slash menu matches
//! label = "GitHub repo card" # what it shows
//! call = "repo-card"         # the package function a command inserts
//! args = [{ name = "repo", type = "string", positional = true, placeholder = "typst/typst" }]
//! ```
//!
//! Built-in plugins ship inside the engine under the `@mycel` namespace (like
//! `@mycel/sdk`) and are loaded into every [`crate::MycelWorld`].

use serde::{Deserialize, Serialize};
use typst::syntax::package::{PackageManifest, PackageSpec};

use crate::{Engine, Request};

/// The plugins built into the engine: their spec and files.
pub(crate) const BUILTIN: &[(&str, &[(&str, &str)])] = &[(
    "@mycel/github-card:0.1.0",
    &[
        ("/typst.toml", include_str!("../../../plugins/github-card/typst.toml")),
        ("/lib.typ", include_str!("../../../plugins/github-card/lib.typ")),
    ],
)];

/// The specs of the plugins built into the engine (always installed).
#[must_use]
pub fn builtin_plugins() -> Vec<String> {
    BUILTIN.iter().map(|(spec, _)| (*spec).to_owned()).collect()
}

/// What a plugin may do, from `[tool.mycel.permissions]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    /// Hosts the plugin fetches from with `request()` (e.g. `api.github.com`).
    pub http: Vec<String>,
}

/// One argument a command fills in when it inserts its call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandArg {
    /// The parameter's name.
    pub name: String,
    /// `string`, `number`, `bool` or `content`: how the inserted value is written.
    #[serde(rename = "type", default = "string_type")]
    pub kind: String,
    /// Passed by position (`f("x")`) rather than by name (`f(name: "x")`).
    #[serde(default)]
    pub positional: bool,
    /// A value to start with, e.g. `typst/typst`.
    #[serde(default)]
    pub placeholder: Option<String>,
}

fn string_type() -> String {
    "string".to_owned()
}

/// A slash command a plugin adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    /// What the slash menu matches, e.g. `github`.
    pub name: String,
    /// What it shows, e.g. `GitHub repo card`.
    pub label: String,
    /// A short explanation.
    #[serde(default)]
    pub description: Option<String>,
    /// The package function the command inserts a call to.
    pub call: String,
    /// The arguments the inserted call starts with.
    #[serde(default)]
    pub args: Vec<CommandArg>,
}

/// The `[tool.mycel]` section of a package.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct ToolMycel {
    permissions: Permissions,
    commands: Vec<Command>,
}

/// A plugin as its manifest describes it, from [`Engine::plugin_manifest`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    /// The package, e.g. `@mycel/github-card:0.1.0`.
    pub spec: String,
    /// The package's own description.
    pub description: Option<String>,
    /// What the plugin may do, shown for approval when it is installed.
    pub permissions: Permissions,
    /// The slash commands it adds.
    pub commands: Vec<Command>,
    /// Packages to fetch before asking again (the result is empty otherwise).
    pub requests: Vec<Request>,
}

/// Why a package can't be used as a plugin.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginError {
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
    /// The manifest has no `[tool.mycel]` section.
    #[error("package `{0}` is not a Mycel plugin (no [tool.mycel] in typst.toml)")]
    NotAPlugin(String),
}

/// Parses the `[tool.mycel]` section of the manifest `toml` of `spec`.
fn parse_manifest(spec: &str, toml_text: &str) -> Result<PluginManifest, PluginError> {
    let invalid = |reason: String| PluginError::InvalidManifest { spec: spec.to_owned(), reason };
    let manifest: PackageManifest = toml::from_str(toml_text).map_err(|e| invalid(e.to_string()))?;
    let table = manifest.tool.sections.get("mycel").ok_or_else(|| PluginError::NotAPlugin(spec.to_owned()))?;
    // The table is typst-syntax's `toml` version; its error type isn't ours.
    let tool: ToolMycel = table.clone().try_into().map_err(|e| invalid(e.to_string()))?;
    let hosts_ok = tool.permissions.http.iter().all(|host| is_host(host));
    if !hosts_ok {
        return Err(invalid("permissions.http must list host names, like `api.github.com`".into()));
    }
    Ok(PluginManifest {
        spec: spec.to_owned(),
        description: manifest.package.description.map(|d| d.to_string()),
        permissions: tool.permissions,
        commands: tool.commands,
        requests: Vec::new(),
    })
}

/// A bare host name: letters, digits, `-` and `.`, no scheme, port or path.
fn is_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

impl Engine {
    /// The plugin manifest (`[tool.mycel]`) of the package `spec`.
    ///
    /// If the package isn't loaded yet, the result is empty apart from a
    /// [`Request`] for it, as with [`Engine::compile`].
    ///
    /// # Errors
    /// Fails on an invalid spec, a missing or invalid `typst.toml`, or a
    /// package that isn't a plugin.
    pub fn plugin_manifest(&self, spec: &str) -> Result<PluginManifest, PluginError> {
        if spec.parse::<PackageSpec>().is_err() {
            return Err(PluginError::InvalidSpec(spec.to_owned()));
        }
        if !self.world.has_package(spec) {
            return Ok(PluginManifest {
                spec: spec.to_owned(),
                requests: vec![Request::Package { spec: spec.to_owned() }],
                ..PluginManifest::default()
            });
        }
        let invalid = |reason: &str| PluginError::InvalidManifest { spec: spec.to_owned(), reason: reason.to_owned() };
        let bytes = self.world.package_bytes(spec, "/typst.toml").ok_or_else(|| invalid("missing"))?;
        let text = std::str::from_utf8(bytes).map_err(|_| invalid("not UTF-8"))?;
        parse_manifest(spec, text)
    }
}

#[cfg(test)]
mod tests {
    use super::{PluginError, is_host, parse_manifest};

    const PLUGIN: &str = r#"
[package]
name = "cards"
version = "0.1.0"
entrypoint = "lib.typ"
description = "Cards"

[tool.mycel]
permissions = { http = ["api.example.com"] }

[[tool.mycel.commands]]
name = "card"
label = "A card"
call = "card"
args = [{ name = "id", positional = true }, { name = "dark", type = "bool" }]
"#;

    #[test]
    fn parse_manifest_should_read_permissions_and_commands() {
        let manifest = parse_manifest("@local/cards:0.1.0", PLUGIN).unwrap();
        assert_eq!(manifest.permissions.http, ["api.example.com"]);
        assert_eq!(manifest.description.as_deref(), Some("Cards"));
        let command = &manifest.commands[0];
        assert_eq!((command.name.as_str(), command.call.as_str()), ("card", "card"));
        assert_eq!(command.args[0].kind, "string");
        assert!(command.args[0].positional);
        assert_eq!(command.args[1].kind, "bool");
    }

    #[test]
    fn parse_manifest_should_refuse_a_package_without_tool_mycel() {
        let plain = "[package]\nname = \"x\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n";
        assert_eq!(parse_manifest("@local/x:0.1.0", plain).unwrap_err(), PluginError::NotAPlugin("@local/x:0.1.0".into()));
    }

    #[test]
    fn parse_manifest_should_refuse_urls_as_hosts() {
        let bad = PLUGIN.replace("api.example.com", "https://api.example.com/x");
        assert!(matches!(parse_manifest("@local/cards:0.1.0", &bad), Err(PluginError::InvalidManifest { .. })));
    }

    #[test]
    fn is_host_should_accept_names_and_refuse_ports_and_paths() {
        assert!(is_host("api.github.com"));
        assert!(!is_host("api.github.com:443"));
        assert!(!is_host("api.github.com/x"));
        assert!(!is_host(""));
    }

    #[test]
    fn builtin_github_card_should_be_a_valid_plugin() {
        let (spec, files) = super::BUILTIN[0];
        let toml = files.iter().find(|(path, _)| *path == "/typst.toml").unwrap().1;
        let manifest = parse_manifest(spec, toml).unwrap();
        assert_eq!(manifest.permissions.http, ["api.github.com"]);
        assert_eq!(manifest.commands[0].call, "repo-card");
    }
}
