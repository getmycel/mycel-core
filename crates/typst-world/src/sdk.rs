//! The virtual `@mycel/sdk` package.
//!
//! Layout of the virtual file system:
//!
//! | Path                   | Content                                         |
//! |------------------------|-------------------------------------------------|
//! | `/typst.toml`, `/lib.typ` | embedded package source                      |
//! | `/r/<kind>/<hex>`      | JSON status of a resource (`loading`/`ok`/`error`) |
//! | `/r/<kind>-body/<hex>` | raw body bytes of a resolved resource           |
//! | `/ctx/<name>`          | host-provided context (e.g. `page.json`)        |
//!
//! `<hex>` is the hex-encoded JSON descriptor of the request, produced by the
//! Typst side (`_key` in `lib.typ`). Hex keeps it a single valid path segment.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use typst::diag::{FileError, FileResult};
use typst::foundations::Bytes;
use typst::syntax::VirtualPath;
use typst::syntax::package::PackageSpec;

use crate::MycelWorld;

/// `@mycel/sdk:0.1.0`.
#[expect(clippy::expect_used, reason = "the spec is a valid constant")]
pub static SDK_SPEC: LazyLock<PackageSpec> =
    LazyLock::new(|| "@mycel/sdk:0.1.0".parse().expect("valid sdk spec"));

const TYPST_TOML: &str = include_str!("../../../sdk/typst.toml");
const LIB_TYP: &str = include_str!("../../../sdk/lib.typ");

/// Something compilation needed but the world did not have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Request {
    /// A package must be downloaded and added with `add_package_archive`.
    Package {
        /// Package spec, e.g. `@preview/cetz:0.4.0`.
        spec: String,
    },
    /// A resource requested via `@mycel/sdk`, e.g. `kind = "http"`.
    Resource {
        /// Which fetcher handles it, e.g. `http`.
        kind: String,
        /// Opaque cache key to pass back to `resolve_resource`.
        key: String,
        /// The decoded request descriptor, e.g. `{"url": ..., "method": "GET"}`.
        descriptor: Value,
    },
    /// A font family the document names but the world lacks: fetch its files
    /// from the font store and add them with `add_font`. Each family is asked
    /// for once per [`crate::Engine`], so a store without it ends the loop.
    Font {
        /// The family as Typst normalizes it (lowercase), e.g. `tex gyre termes`.
        family: String,
    },
}

/// The host's answer to a [`Request::Resource`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ResourceResponse {
    /// The resource was fetched.
    Ok {
        /// HTTP status code (or 200 for non-HTTP resources).
        code: u16,
        /// MIME type of `body`.
        #[serde(rename = "contentType", default)]
        content_type: String,
        #[serde(with = "body_bytes", default)]
        /// Raw response body.
        body: Vec<u8>,
    },
    /// The resource could not be fetched; the document sees `status: "error"`.
    Error {
        /// Human-readable reason, shown to the document as `error`.
        message: String,
    },
}

/// Bodies cross the wasm boundary as JSON, so encode them as arrays of bytes.
mod body_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        Vec::<u8>::deserialize(d)
    }
}

pub(crate) fn file(world: &MycelWorld, vpath: &VirtualPath) -> FileResult<Bytes> {
    let path = vpath.get_without_slash();
    let not_found = || FileError::NotFound(path.into());
    let segments: Vec<&str> = path.split('/').collect();

    match segments.as_slice() {
        ["typst.toml"] => Ok(Bytes::from_string(TYPST_TOML)),
        ["lib.typ"] => Ok(Bytes::from_string(LIB_TYP)),
        ["ctx", name] => world.context.get(*name).cloned().ok_or_else(not_found),
        ["r", kind, key] => {
            if let Some(kind) = kind.strip_suffix("-body") {
                return match world.resources.get(&(kind.to_string(), key.to_string())) {
                    Some(ResourceResponse::Ok { body, .. }) => Ok(Bytes::new(body.clone())),
                    _ => Ok(Bytes::new(Vec::new())),
                };
            }
            if let Some(response) = world.resources.get(&(kind.to_string(), key.to_string())) {
                return Ok(Bytes::from_string(status_json(response).to_string()));
            }
            let descriptor = decode_key(key).ok_or_else(|| {
                FileError::Other(Some("malformed @mycel/sdk resource key".into()))
            })?;
            world.request(crate::Request::Resource {
                kind: kind.to_string(),
                key: key.to_string(),
                descriptor,
            });
            Ok(Bytes::from_string(json!({ "status": "loading" }).to_string()))
        }
        _ => Err(not_found()),
    }
}

/// The JSON a Typst plugin sees for a resolved resource.
fn status_json(response: &ResourceResponse) -> Value {
    match response {
        ResourceResponse::Ok { code, content_type, body } => {
            let text = std::str::from_utf8(body).ok();
            let parsed = text.and_then(|t| serde_json::from_str::<Value>(t).ok());
            json!({
                "status": "ok",
                "code": code,
                "content-type": content_type,
                "text": text,
                "json": parsed,
            })
        }
        ResourceResponse::Error { message } => json!({ "status": "error", "error": message }),
    }
}

/// Decode a hex key back into the JSON descriptor.
pub(crate) fn decode_key(key: &str) -> Option<Value> {
    if !key.len().is_multiple_of(2) {
        return None;
    }
    // Work on bytes: slicing the `str` could split a multi-byte character.
    let bytes = key
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    serde_json::from_slice(&bytes).ok()
}

/// Encode a descriptor the same way `lib.typ` does. Hosts can use this to
/// pre-populate resources (e.g. from a saved snapshot).
pub fn encode_key(descriptor: &str) -> String {
    use std::fmt::Write;
    descriptor.bytes().fold(String::with_capacity(descriptor.len() * 2), |mut out, b| {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_key_should_invert_encode_key() {
        let descriptor = r#"{"url":"https://example.com/ä?x=1","method":"GET","headers":{}}"#;
        let key = encode_key(descriptor);
        assert_eq!(decode_key(&key).unwrap(), serde_json::from_str::<Value>(descriptor).unwrap());
    }

    #[test]
    fn decode_key_should_reject_non_ascii_without_panicking() {
        assert_eq!(decode_key("ä1"), None);
    }
}
