//! Signed entries: the unit every node stores and forwards.

use thiserror::Error;

use crate::{AuthorId, DeviceKey, DocId, EntryId, WorkspaceId};

/// The header format this crate writes and reads.
pub const FORMAT_V1: u8 = 1;

/// Length of an encoded [`Header`].
pub const HEADER_LEN: usize = 1 + 32 + 16 + 4 + 32 + 8 + 32 + 32 + 4 + 1;

/// Length of an Ed25519 signature.
pub const SIGNATURE_LEN: usize = 64;

/// The largest payload an entry may carry (4 MiB). Every node enforces it, so
/// a peer can't make another buffer an unbounded entry.
pub const MAX_PAYLOAD_LEN: u32 = 4 * 1024 * 1024;

/// Domain separation for entry signatures, so a signature over an entry can
/// never be replayed as a signature over anything else.
const SIGNING_CONTEXT: &[u8] = b"mycel-sync/entry/v1\0";

/// What an entry's payload holds. Nodes forward kinds they don't know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PayloadKind(pub u8);

impl PayloadKind {
    /// A Yjs update (v1 encoding), in plaintext.
    pub const YJS_UPDATE: Self = Self(0);
    /// A sealed (encrypted) payload; only members holding the epoch key can
    /// open it.
    pub const SEALED: Self = Self(1);
}

/// The signed part of an entry.
///
/// # Wire format (version 1)
///
/// An entry is `header (162 bytes) | signature (64) | payload`. The header is
/// fixed-size and big-endian:
///
/// | Bytes | Field |
/// |---|---|
/// | 1 | format, `1` |
/// | 32 | workspace id |
/// | 16 | doc id |
/// | 4 | key epoch |
/// | 32 | author |
/// | 8 | seq, from 1 |
/// | 32 | previous entry id, zero for seq 1 |
/// | 32 | BLAKE3 of the payload |
/// | 4 | payload length |
/// | 1 | payload kind |
///
/// The signature is Ed25519 (strict verification) over the bytes
/// `mycel-sync/entry/v1\0` followed by the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// The workspace the entry belongs to.
    pub workspace: WorkspaceId,
    /// The document the entry changes.
    pub doc: DocId,
    /// The workspace key epoch the payload was written under.
    pub epoch: u32,
    /// The device that wrote and signed the entry.
    pub author: AuthorId,
    /// The entry's place in its author's chain for this document, from 1.
    pub seq: u64,
    /// The author's previous entry for this document; `None` exactly when
    /// `seq` is 1.
    pub prev: Option<EntryId>,
    /// BLAKE3 hash of the payload.
    pub payload_hash: [u8; 32],
    /// Length of the payload in bytes.
    pub payload_len: u32,
    /// What the payload holds.
    pub kind: PayloadKind,
}

/// Why an entry couldn't be made or read.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EntryError {
    /// The bytes end before the header, signature or payload does.
    #[error("entry is truncated: need {needed} bytes, have {have}")]
    Truncated {
        /// Bytes the entry needs.
        needed: usize,
        /// Bytes given.
        have: usize,
    },
    /// Bytes follow the payload.
    #[error("{0} trailing bytes after the entry")]
    Trailing(usize),
    /// The header's format isn't one this crate reads.
    #[error("unsupported entry format {0}")]
    UnsupportedFormat(u8),
    /// The payload is over [`MAX_PAYLOAD_LEN`].
    #[error("payload of {0} bytes is over the limit")]
    PayloadTooLarge(u64),
    /// `seq` is 0, or `prev` is missing for a later entry or present for the
    /// first.
    #[error("seq {seq} doesn't match the previous entry field")]
    BadChain {
        /// The header's seq.
        seq: u64,
    },
    /// The payload doesn't match the header's length or hash.
    #[error("payload doesn't match its header")]
    PayloadMismatch,
    /// The author isn't a valid public key, or the signature doesn't verify.
    #[error("bad signature")]
    BadSignature,
}

impl Header {
    /// Encodes the header in the version 1 layout.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        let mut w = Writer {
            out: &mut out,
            at: 0,
        };
        w.put(&[FORMAT_V1]);
        w.put(self.workspace.as_bytes());
        w.put(self.doc.as_bytes());
        w.put(&self.epoch.to_be_bytes());
        w.put(self.author.as_bytes());
        w.put(&self.seq.to_be_bytes());
        w.put(
            self.prev
                .map_or([0; 32], |prev| *prev.as_bytes())
                .as_slice(),
        );
        w.put(&self.payload_hash);
        w.put(&self.payload_len.to_be_bytes());
        w.put(&[self.kind.0]);
        out
    }

    /// Decodes a version 1 header and checks the fields that don't need the
    /// payload or signature.
    ///
    /// # Errors
    ///
    /// [`EntryError::UnsupportedFormat`] for another format,
    /// [`EntryError::PayloadTooLarge`] and [`EntryError::BadChain`] for
    /// invalid fields.
    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<Self, EntryError> {
        let mut r = Reader { bytes, at: 0 };
        let [format] = r.take::<1>();
        if format != FORMAT_V1 {
            return Err(EntryError::UnsupportedFormat(format));
        }
        let header = Self {
            workspace: WorkspaceId::from_bytes(r.take()),
            doc: DocId::from_bytes(r.take()),
            epoch: u32::from_be_bytes(r.take()),
            author: AuthorId::from_bytes(r.take()),
            seq: u64::from_be_bytes(r.take()),
            prev: Some(r.take::<32>())
                .filter(|prev| *prev != [0; 32])
                .map(EntryId::from_bytes),
            payload_hash: r.take(),
            payload_len: u32::from_be_bytes(r.take()),
            kind: PayloadKind(r.take::<1>()[0]),
        };
        header.check()?;
        Ok(header)
    }

    fn check(&self) -> Result<(), EntryError> {
        if self.payload_len > MAX_PAYLOAD_LEN {
            return Err(EntryError::PayloadTooLarge(self.payload_len.into()));
        }
        let first = self.seq == 1;
        if self.seq == 0 || first != self.prev.is_none() {
            return Err(EntryError::BadChain { seq: self.seq });
        }
        Ok(())
    }

    fn signing_message(&self) -> Vec<u8> {
        [SIGNING_CONTEXT, &self.encode()].concat()
    }
}

/// A verified entry. On the wire it is the encoded [`Header`]
/// ([`HEADER_LEN`] bytes), the signature ([`SIGNATURE_LEN`]) and the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    header: Header,
    signature: [u8; SIGNATURE_LEN],
    payload: Vec<u8>,
    id: EntryId,
}

impl Entry {
    /// Writes and signs a new entry. The author is `key`'s.
    ///
    /// # Errors
    ///
    /// [`EntryError::PayloadTooLarge`] if `payload` is over
    /// [`MAX_PAYLOAD_LEN`], and [`EntryError::BadChain`] if `seq` and `prev`
    /// disagree (`prev` must be `None` exactly when `seq` is 1).
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is one header field; a builder would only move them"
    )]
    pub fn sign(
        key: &DeviceKey,
        workspace: WorkspaceId,
        doc: DocId,
        epoch: u32,
        seq: u64,
        prev: Option<EntryId>,
        kind: PayloadKind,
        payload: Vec<u8>,
    ) -> Result<Self, EntryError> {
        let payload_len = u32::try_from(payload.len())
            .ok()
            .filter(|len| *len <= MAX_PAYLOAD_LEN)
            .ok_or(EntryError::PayloadTooLarge(payload.len() as u64))?;
        let header = Header {
            workspace,
            doc,
            epoch,
            author: key.author(),
            seq,
            prev,
            payload_hash: *blake3::hash(&payload).as_bytes(),
            payload_len,
            kind,
        };
        header.check()?;
        let signature = key.sign(&header.signing_message());
        let id = entry_id(&header.encode(), &signature);
        Ok(Self {
            header,
            signature,
            payload,
            id,
        })
    }

    /// Reads an entry from its wire form and verifies it: header fields,
    /// payload length and hash, and signature.
    ///
    /// # Errors
    ///
    /// Any [`EntryError`]; the bytes must hold exactly one entry.
    pub fn decode(bytes: &[u8]) -> Result<Self, EntryError> {
        const FIXED: usize = HEADER_LEN + SIGNATURE_LEN;
        let truncated = |needed| EntryError::Truncated {
            needed,
            have: bytes.len(),
        };
        let (head, rest) = bytes
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(truncated(FIXED))?;
        let (signature, payload) = rest
            .split_first_chunk::<SIGNATURE_LEN>()
            .ok_or(truncated(FIXED))?;
        let header = Header::decode(head)?;
        let payload_len = header.payload_len as usize;
        match payload.len().cmp(&payload_len) {
            std::cmp::Ordering::Less => return Err(truncated(FIXED + payload_len)),
            std::cmp::Ordering::Greater => {
                return Err(EntryError::Trailing(payload.len() - payload_len));
            }
            std::cmp::Ordering::Equal => {}
        }
        if *blake3::hash(payload).as_bytes() != header.payload_hash {
            return Err(EntryError::PayloadMismatch);
        }
        let key = ed25519_dalek::VerifyingKey::from_bytes(header.author.as_bytes())
            .map_err(|_| EntryError::BadSignature)?;
        key.verify_strict(
            &header.signing_message(),
            &ed25519_dalek::Signature::from_bytes(signature),
        )
        .map_err(|_| EntryError::BadSignature)?;
        Ok(Self {
            id: entry_id(head, signature),
            header,
            signature: *signature,
            payload: payload.to_vec(),
        })
    }

    /// The wire form: header, signature, payload.
    pub fn encode(&self) -> Vec<u8> {
        [&self.header.encode()[..], &self.signature, &self.payload].concat()
    }

    /// The entry's id.
    pub fn id(&self) -> EntryId {
        self.id
    }

    /// The signed header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The payload.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

fn entry_id(header: &[u8; HEADER_LEN], signature: &[u8; SIGNATURE_LEN]) -> EntryId {
    let mut hasher = blake3::Hasher::new();
    hasher.update(header);
    hasher.update(signature);
    EntryId::from_bytes(*hasher.finalize().as_bytes())
}

/// Writes fields into a fixed buffer; the layout's total is [`HEADER_LEN`].
struct Writer<'a> {
    out: &'a mut [u8; HEADER_LEN],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.out[self.at..self.at + bytes.len()].copy_from_slice(bytes);
        self.at += bytes.len();
    }
}

/// Reads fields from a fixed buffer; the layout's total is [`HEADER_LEN`].
struct Reader<'a> {
    bytes: &'a [u8; HEADER_LEN],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        out.copy_from_slice(&self.bytes[self.at..self.at + N]);
        self.at += N;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> DeviceKey {
        DeviceKey::from_seed(&[1; 32])
    }

    fn first(payload: &[u8]) -> Entry {
        Entry::sign(
            &key(),
            WorkspaceId::new(&key().author(), &crate::WorkspaceNonce::from_bytes([0; 16])),
            DocId::from_bytes([9; 16]),
            0,
            1,
            None,
            PayloadKind::YJS_UPDATE,
            payload.to_vec(),
        )
        .unwrap()
    }

    #[test]
    fn entry_should_round_trip_through_its_wire_form() {
        let entry = first(b"update");
        let bytes = entry.encode();
        assert_eq!(bytes.len(), HEADER_LEN + SIGNATURE_LEN + 6);
        assert_eq!(Entry::decode(&bytes).unwrap(), entry);
    }

    #[test]
    fn decode_should_reject_a_changed_payload() {
        let mut bytes = first(b"update").encode();
        *bytes.last_mut().unwrap() ^= 1;
        assert_eq!(Entry::decode(&bytes), Err(EntryError::PayloadMismatch));
    }

    #[test]
    fn decode_should_reject_a_changed_header() {
        let mut bytes = first(b"update").encode();
        bytes[50] ^= 1; // inside the epoch field
        assert_eq!(Entry::decode(&bytes), Err(EntryError::BadSignature));
    }

    #[test]
    fn decode_should_reject_another_authors_signature() {
        let mut bytes = first(b"update").encode();
        let other = DeviceKey::from_seed(&[2; 32]).author();
        bytes[53..85].copy_from_slice(other.as_bytes());
        assert_eq!(Entry::decode(&bytes), Err(EntryError::BadSignature));
    }

    #[test]
    fn decode_should_reject_truncated_and_trailing_bytes() {
        let bytes = first(b"update").encode();
        assert!(matches!(
            Entry::decode(&bytes[..bytes.len() - 1]),
            Err(EntryError::Truncated { .. })
        ));
        assert!(matches!(
            Entry::decode(&bytes[..10]),
            Err(EntryError::Truncated { .. })
        ));
        let mut long = bytes;
        long.push(0);
        assert_eq!(Entry::decode(&long), Err(EntryError::Trailing(1)));
    }

    #[test]
    fn decode_should_reject_an_unknown_format() {
        let mut bytes = first(b"update").encode();
        bytes[0] = 2;
        assert_eq!(Entry::decode(&bytes), Err(EntryError::UnsupportedFormat(2)));
    }

    #[test]
    fn sign_should_reject_a_chain_that_contradicts_seq() {
        let make = |seq, prev| {
            Entry::sign(
                &key(),
                WorkspaceId::from_bytes([0; 32]),
                DocId::from_bytes([0; 16]),
                0,
                seq,
                prev,
                PayloadKind::YJS_UPDATE,
                Vec::new(),
            )
        };
        let some = Some(EntryId::from_bytes([3; 32]));
        assert_eq!(make(0, None), Err(EntryError::BadChain { seq: 0 }));
        assert_eq!(make(1, some), Err(EntryError::BadChain { seq: 1 }));
        assert_eq!(make(2, None), Err(EntryError::BadChain { seq: 2 }));
        assert!(make(2, some).is_ok());
    }

    #[test]
    fn sign_should_reject_a_payload_over_the_limit() {
        let result = Entry::sign(
            &key(),
            WorkspaceId::from_bytes([0; 32]),
            DocId::from_bytes([0; 16]),
            0,
            1,
            None,
            PayloadKind::YJS_UPDATE,
            vec![0; MAX_PAYLOAD_LEN as usize + 1],
        );
        assert_eq!(
            result,
            Err(EntryError::PayloadTooLarge(u64::from(MAX_PAYLOAD_LEN) + 1))
        );
    }

    #[test]
    fn id_should_change_when_the_signature_input_changes() {
        assert_ne!(first(b"a").id(), first(b"b").id());
        assert_eq!(first(b"a").id(), first(b"a").id());
    }
}
