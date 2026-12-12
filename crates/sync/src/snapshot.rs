//! Snapshots: one document's full state up to a frontier, so logs can be
//! compacted.

use crate::entry::EntryError;
use crate::{
    AuthorId, DeviceKey, DocId, EntryId, Head, PayloadKind, SIGNATURE_LEN, Vector, WorkspaceId,
};

/// The largest snapshot payload (7 MiB): a snapshot travels in one frame.
pub const MAX_SNAPSHOT_LEN: u32 = 7 * 1024 * 1024;

/// The most authors a frontier may list, so a snapshot's header stays small.
pub const MAX_FRONTIER_AUTHORS: u32 = 4096;

const FIXED_HEADER_LEN: usize = 1 + 32 + 16 + 4 + 32 + 32 + 4 + 1 + 4;
const FRONTIER_ITEM_LEN: usize = 32 + 8 + 32;
const SIGNING_CONTEXT: &[u8] = b"mycel-sync/snapshot/v1\0";
const FORMAT_V1: u8 = 1;

/// The longest wire form a snapshot can have.
pub(crate) const MAX_ENCODED_LEN: usize = FIXED_HEADER_LEN
    + MAX_FRONTIER_AUTHORS as usize * FRONTIER_ITEM_LEN
    + SIGNATURE_LEN
    + MAX_SNAPSHOT_LEN as usize;

/// A verified snapshot of one document.
///
/// A snapshot carries the Yjs state (or ciphertext of it) that results from
/// every entry up to its **frontier**, a [`Vector`]. A node that adopts it
/// drops the entries it covers. There is no ordering authority in a mesh, so
/// two snapshots can be incomparable (each covers entries the other doesn't);
/// a member then merges both states and signs one that covers both.
///
/// # Wire format (version 1)
///
/// `header | signature (64) | payload`, where the header is:
///
/// | Bytes | Field |
/// |---|---|
/// | 1 | format, `1` |
/// | 32 | workspace id |
/// | 16 | doc id |
/// | 4 | key epoch |
/// | 32 | maker |
/// | 32 | BLAKE3 of the payload |
/// | 4 | payload length |
/// | 1 | payload kind |
/// | 4 | frontier count |
/// | 72 each | frontier: author 32, seq `u64`, id 32 |
///
/// The signature is Ed25519 (strict) over `mycel-sync/snapshot/v1\0` and the
/// header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    workspace: WorkspaceId,
    doc: DocId,
    epoch: u32,
    maker: AuthorId,
    frontier: Vector,
    kind: PayloadKind,
    payload: Vec<u8>,
    signature: [u8; SIGNATURE_LEN],
}

impl Snapshot {
    /// Makes and signs a snapshot. `payload` must be the document's state
    /// after exactly the entries `frontier` covers.
    ///
    /// # Errors
    ///
    /// [`EntryError::PayloadTooLarge`] over [`MAX_SNAPSHOT_LEN`] or
    /// [`MAX_FRONTIER_AUTHORS`].
    pub fn sign(
        key: &DeviceKey,
        workspace: WorkspaceId,
        doc: DocId,
        epoch: u32,
        frontier: Vector,
        kind: PayloadKind,
        payload: Vec<u8>,
    ) -> Result<Self, EntryError> {
        if payload.len() > MAX_SNAPSHOT_LEN as usize {
            return Err(EntryError::PayloadTooLarge(payload.len() as u64));
        }
        if frontier.len() > MAX_FRONTIER_AUTHORS as usize {
            return Err(EntryError::PayloadTooLarge(frontier.len() as u64));
        }
        let mut snapshot = Self {
            workspace,
            doc,
            epoch,
            maker: key.author(),
            frontier,
            kind,
            payload,
            signature: [0; SIGNATURE_LEN],
        };
        snapshot.signature = key.sign(&snapshot.signing_message());
        Ok(snapshot)
    }

    /// Reads a snapshot from its wire form and verifies it.
    ///
    /// # Errors
    ///
    /// Any [`EntryError`]; the bytes must hold exactly one snapshot.
    pub fn decode(bytes: &[u8]) -> Result<Self, EntryError> {
        let truncated = |needed| EntryError::Truncated {
            needed,
            have: bytes.len(),
        };
        let (fixed, rest) = bytes
            .split_first_chunk::<FIXED_HEADER_LEN>()
            .ok_or(truncated(FIXED_HEADER_LEN))?;
        let mut r = Reader { bytes: fixed };
        let [format] = r.take::<1>();
        if format != FORMAT_V1 {
            return Err(EntryError::UnsupportedFormat(format));
        }
        let workspace = WorkspaceId::from_bytes(r.take());
        let doc = DocId::from_bytes(r.take());
        let epoch = u32::from_be_bytes(r.take());
        let maker = AuthorId::from_bytes(r.take());
        let payload_hash: [u8; 32] = r.take();
        let payload_len = u32::from_be_bytes(r.take());
        let kind = PayloadKind(r.take::<1>()[0]);
        let count = u32::from_be_bytes(r.take());
        if payload_len > MAX_SNAPSHOT_LEN {
            return Err(EntryError::PayloadTooLarge(payload_len.into()));
        }
        if count > MAX_FRONTIER_AUTHORS {
            return Err(EntryError::PayloadTooLarge(count.into()));
        }
        let frontier_len = count as usize * FRONTIER_ITEM_LEN;
        let needed = FIXED_HEADER_LEN + frontier_len + SIGNATURE_LEN + payload_len as usize;
        if bytes.len() < needed {
            return Err(truncated(needed));
        }
        if bytes.len() > needed {
            return Err(EntryError::Trailing(bytes.len() - needed));
        }
        let (frontier_bytes, rest) = rest.split_at(frontier_len);
        let (signature, payload) = rest.split_at(SIGNATURE_LEN);

        let mut frontier = Vector::new();
        for item in frontier_bytes.as_chunks::<FRONTIER_ITEM_LEN>().0 {
            let mut r = Reader {
                bytes: item.as_slice(),
            };
            let author = AuthorId::from_bytes(r.take());
            let seq = u64::from_be_bytes(r.take());
            let id = EntryId::from_bytes(r.take());
            if seq == 0 || frontier.get(&author).is_some() {
                return Err(EntryError::BadChain { seq });
            }
            frontier.insert(author, Head { seq, id });
        }
        if *blake3::hash(payload).as_bytes() != payload_hash {
            return Err(EntryError::PayloadMismatch);
        }
        let mut signature_bytes = [0; SIGNATURE_LEN];
        signature_bytes.copy_from_slice(signature);
        let snapshot = Self {
            workspace,
            doc,
            epoch,
            maker,
            frontier,
            kind,
            payload: payload.to_vec(),
            signature: signature_bytes,
        };
        let key = ed25519_dalek::VerifyingKey::from_bytes(maker.as_bytes())
            .map_err(|_| EntryError::BadSignature)?;
        key.verify_strict(
            &snapshot.signing_message(),
            &ed25519_dalek::Signature::from_bytes(&signature_bytes),
        )
        .map_err(|_| EntryError::BadSignature)?;
        Ok(snapshot)
    }

    /// The wire form.
    pub fn encode(&self) -> Vec<u8> {
        [&self.header()[..], &self.signature, &self.payload].concat()
    }

    /// The workspace.
    pub fn workspace(&self) -> WorkspaceId {
        self.workspace
    }

    /// The document.
    pub fn doc(&self) -> DocId {
        self.doc
    }

    /// The key epoch the payload was written under.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The device that made and signed the snapshot.
    pub fn maker(&self) -> AuthorId {
        self.maker
    }

    /// The entries the snapshot covers.
    pub fn frontier(&self) -> &Vector {
        &self.frontier
    }

    /// What the payload holds.
    pub fn kind(&self) -> PayloadKind {
        self.kind
    }

    /// The document state.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "`sign` and `decode` keep the payload and frontier within their u32 limits"
    )]
    fn header(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(FIXED_HEADER_LEN + self.frontier.len() * FRONTIER_ITEM_LEN);
        out.push(FORMAT_V1);
        out.extend_from_slice(self.workspace.as_bytes());
        out.extend_from_slice(self.doc.as_bytes());
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(self.maker.as_bytes());
        out.extend_from_slice(blake3::hash(&self.payload).as_bytes());
        out.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.push(self.kind.0);
        out.extend_from_slice(&(self.frontier.len() as u32).to_be_bytes());
        for (author, head) in self.frontier.iter() {
            out.extend_from_slice(author.as_bytes());
            out.extend_from_slice(&head.seq.to_be_bytes());
            out.extend_from_slice(head.id.as_bytes());
        }
        out
    }

    fn signing_message(&self) -> Vec<u8> {
        [SIGNING_CONTEXT, &self.header()].concat()
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    /// Takes `N` bytes. Callers only read within lengths checked beforehand.
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0; N];
        let (head, rest) = self.bytes.split_at(N.min(self.bytes.len()));
        out[..head.len()].copy_from_slice(head);
        self.bytes = rest;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(payload: &[u8]) -> Snapshot {
        let key = DeviceKey::from_seed(&[1; 32]);
        let mut frontier = Vector::new();
        frontier.insert(
            AuthorId::from_bytes([2; 32]),
            Head {
                seq: 4,
                id: EntryId::from_bytes([3; 32]),
            },
        );
        Snapshot::sign(
            &key,
            WorkspaceId::from_bytes([4; 32]),
            DocId::from_bytes([5; 16]),
            0,
            frontier,
            PayloadKind::YJS_UPDATE,
            payload.to_vec(),
        )
        .unwrap()
    }

    #[test]
    fn snapshot_should_round_trip_through_its_wire_form() {
        let snap = snapshot(b"state");
        assert_eq!(Snapshot::decode(&snap.encode()).unwrap(), snap);
    }

    #[test]
    fn decode_should_reject_a_changed_frontier() {
        let mut bytes = snapshot(b"state").encode();
        // The frontier's seq starts after the fixed header and the author.
        bytes[FIXED_HEADER_LEN + 32 + 7] ^= 1;
        assert_eq!(Snapshot::decode(&bytes), Err(EntryError::BadSignature));
    }

    #[test]
    fn decode_should_reject_a_changed_payload_and_bad_lengths() {
        let bytes = snapshot(b"state").encode();
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(Snapshot::decode(&changed), Err(EntryError::PayloadMismatch));
        assert!(matches!(
            Snapshot::decode(&bytes[..bytes.len() - 1]),
            Err(EntryError::Truncated { .. })
        ));
        let mut long = bytes;
        long.push(0);
        assert_eq!(Snapshot::decode(&long), Err(EntryError::Trailing(1)));
    }
}
