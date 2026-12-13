//! Fixed-size identifiers.

use std::fmt;
use std::str::FromStr;

use thiserror::Error;

/// Why a string isn't an id.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("expected {expected} lowercase or uppercase hex characters")]
pub struct ParseIdError {
    /// How many hex characters the id has.
    pub expected: usize,
}

/// Reads `N` bytes from `2 * N` hex characters.
fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], ParseIdError> {
    let error = ParseIdError { expected: 2 * N };
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return Err(error);
    };
    if pairs.len() != N {
        return Err(error);
    }
    let digit = |c: u8| char::from(c).to_digit(16).ok_or(error);
    let mut out = [0; N];
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        let value = digit(high)? << 4 | digit(low)?;
        *byte = u8::try_from(value).map_err(|_| error)?;
    }
    Ok(out)
}

/// Writes bytes as lowercase hex.
fn write_hex(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    bytes.iter().try_for_each(|b| write!(f, "{b:02x}"))
}

macro_rules! byte_id {
    ($(#[$doc:meta])* $name:ident, $len:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name([u8; $len]);

        impl $name {
            /// The length in bytes.
            pub const LEN: usize = $len;

            /// Wraps raw bytes.
            pub const fn from_bytes(bytes: [u8; $len]) -> Self {
                Self(bytes)
            }

            /// The raw bytes.
            pub const fn as_bytes(&self) -> &[u8; $len] {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write_hex(f, &self.0)
            }
        }

        impl FromStr for $name {
            type Err = ParseIdError;

            /// Reads the hex form [`Display`](fmt::Display) writes.
            fn from_str(text: &str) -> Result<Self, ParseIdError> {
                parse_hex(text).map(Self)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "("))?;
                // A prefix is enough to tell ids apart in logs and test output.
                write_hex(f, &self.0[..8.min($len)])?;
                write!(f, "…)")
            }
        }
    };
}

byte_id!(
    /// A workspace: a BLAKE3 key derivation over its creator's [`AuthorId`]
    /// and a [`WorkspaceNonce`].
    WorkspaceId,
    32
);

byte_id!(
    /// A document inside a workspace (a page, or the workspace index). Opaque
    /// to the protocol; a UUID fits.
    DocId,
    16
);

byte_id!(
    /// An author: the Ed25519 public key of a [`DeviceKey`](crate::DeviceKey).
    AuthorId,
    32
);

byte_id!(
    /// An entry: the BLAKE3 hash of its encoded header and signature. The
    /// payload is covered through the header's payload hash.
    EntryId,
    32
);

byte_id!(
    /// Random bytes a creator picks for each new workspace, so one device can
    /// create many. Take them from a secure random source. Only the creator
    /// needs to keep them: it sends them once, in the handshake, to prove it
    /// made the workspace.
    WorkspaceNonce,
    16
);

byte_id!(
    /// A blob (an image, a font, any file a document refers to): the SHA-256
    /// of its bytes, as stored. Content-addressed, so a blob never changes
    /// and any node holding it can serve it.
    BlobId,
    32
);

impl BlobId {
    /// The id of `data`.
    #[must_use]
    pub fn of(data: &[u8]) -> Self {
        use sha2::Digest as _;
        Self(sha2::Sha256::digest(data).into())
    }
}

/// BLAKE3 context for [`WorkspaceId::new`]. Never change it: it would change
/// every workspace id.
const WORKSPACE_CONTEXT: &str = "mycel-sync 2026-12-12 workspace id";

impl WorkspaceId {
    /// The id of the workspace `creator` made with `nonce`. Anyone holding
    /// the creator's public key and the nonce can check it, so a workspace
    /// can't be claimed by another key.
    #[must_use]
    pub fn new(creator: &AuthorId, nonce: &WorkspaceNonce) -> Self {
        let mut input = [0; AuthorId::LEN + WorkspaceNonce::LEN];
        input[..AuthorId::LEN].copy_from_slice(creator.as_bytes());
        input[AuthorId::LEN..].copy_from_slice(nonce.as_bytes());
        Self(blake3::derive_key(WORKSPACE_CONTEXT, &input))
    }

    /// Whether `creator` made this workspace with `nonce`.
    #[must_use]
    pub fn is_created_by(&self, creator: &AuthorId, nonce: &WorkspaceNonce) -> bool {
        *self == Self::new(creator, nonce)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_id_should_differ_when_creator_or_nonce_differs() {
        let one = AuthorId::from_bytes([1; 32]);
        let nonce = WorkspaceNonce::from_bytes([7; 16]);
        let a = WorkspaceId::new(&one, &nonce);
        assert_ne!(a, WorkspaceId::new(&AuthorId::from_bytes([2; 32]), &nonce));
        assert_ne!(
            a,
            WorkspaceId::new(&one, &WorkspaceNonce::from_bytes([8; 16]))
        );
        assert!(a.is_created_by(&one, &nonce));
        assert!(!a.is_created_by(&AuthorId::from_bytes([2; 32]), &nonce));
    }

    #[test]
    fn blob_id_should_be_the_sha256_of_the_bytes() {
        assert_eq!(
            BlobId::of(b"abc").to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn from_str_should_read_what_display_writes() {
        let id = WorkspaceId::from_bytes([0x3c; 32]);
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!(id.to_string().to_uppercase().parse(), Ok(id));
        assert_eq!("abc".parse::<DocId>(), Err(ParseIdError { expected: 32 }));
        assert_eq!(
            "zz".repeat(16).parse::<DocId>(),
            Err(ParseIdError { expected: 32 })
        );
    }

    #[test]
    fn display_should_print_full_hex_and_debug_a_prefix() {
        let id = DocId::from_bytes([0xab; 16]);
        assert_eq!(id.to_string(), "ab".repeat(16));
        assert_eq!(format!("{id:?}"), format!("DocId({}…)", "ab".repeat(8)));
    }
}
