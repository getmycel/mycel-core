//! Fixed-size identifiers.

use std::fmt;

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
    /// A workspace: a BLAKE3 key derivation over its creator's [`AuthorId`].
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

/// BLAKE3 context for [`WorkspaceId::from_creator`]. Never change it: it
/// would change every workspace id.
const WORKSPACE_CONTEXT: &str = "mycel-sync 2026-12-12 workspace id";

impl WorkspaceId {
    /// The id of a workspace created by `creator`. Anyone holding the
    /// creator's public key can check it, so a workspace can't be claimed by
    /// someone else.
    pub fn from_creator(creator: &AuthorId) -> Self {
        Self(blake3::derive_key(WORKSPACE_CONTEXT, creator.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_id_should_differ_when_creator_differs() {
        let a = WorkspaceId::from_creator(&AuthorId::from_bytes([1; 32]));
        let b = WorkspaceId::from_creator(&AuthorId::from_bytes([2; 32]));
        assert_ne!(a, b);
        assert_eq!(a, WorkspaceId::from_creator(&AuthorId::from_bytes([1; 32])));
    }

    #[test]
    fn display_should_print_full_hex_and_debug_a_prefix() {
        let id = DocId::from_bytes([0xab; 16]);
        assert_eq!(id.to_string(), "ab".repeat(16));
        assert_eq!(format!("{id:?}"), format!("DocId({}…)", "ab".repeat(8)));
    }
}
