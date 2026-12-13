//! Messages between two nodes, and their wire form.

use thiserror::Error;

use crate::{
    AuthorId, BlobId, DocId, Entry, EntryError, EntryId, HEADER_LEN, Head, MAX_PAYLOAD_LEN,
    SIGNATURE_LEN, Snapshot, Vector, VectorDigest, WorkspaceId,
};

/// The frame version this crate writes and reads.
pub const FRAME_V1: u8 = 1;

/// The protocol version a node announces in [`Message::Hello`].
///
/// - 1: entries, snapshots and awareness.
/// - 2: blobs ([`Message::BlobHave`], [`Message::BlobWant`],
///   [`Message::BlobPart`]).
/// - 3: blob uses ([`Message::BlobUses`]), so a server can drop blobs no
///   document uses.
pub const PROTOCOL_VERSION: u16 = 3;

/// Length of a frame's header (version, kind, body length).
pub const FRAME_HEADER_LEN: usize = 6;

/// The largest frame body a node accepts (8 MiB). It holds one entry or one
/// snapshot of the largest size; senders split longer batches
/// ([`Message::entries_batches`]).
pub const MAX_FRAME_BODY: u32 = 8 * 1024 * 1024;

/// The largest awareness blob (64 KiB). Presence is small; a bigger one is
/// someone abusing it.
pub const MAX_AWARENESS_LEN: u32 = 64 * 1024;

/// The most data one [`Message::BlobPart`] carries (1 MiB).
pub const BLOB_PART_LEN: usize = 1024 * 1024;

/// The largest blob nodes exchange (64 MiB). A bigger file doesn't sync.
pub const MAX_BLOB_LEN: u64 = 64 * 1024 * 1024;

/// One message between two nodes.
///
/// # Frame
///
/// Every message travels in a frame: `version (1) | kind (1) | length (4,
/// big-endian) | body`. The frame never changes, so a node can skip a kind it
/// doesn't know ([`Message::decode`] returns `None`) instead of dropping the
/// connection. A transport that already delimits messages (a WebSocket binary
/// message) still carries the whole frame.
///
/// # Bodies
///
/// Integers are big-endian; lists are a `u32` count followed by the items.
///
/// | Kind | Message | Body |
/// |---|---|---|
/// | 1 | [`Message::Hello`] | protocol `u16`, schema `u32`, workspace 32, node 32 |
/// | 2 | [`Message::Summary`] | list of (doc 16, digest 8) |
/// | 3 | [`Message::Want`] | doc 16, list of (author 32, seq `u64`, id 32) |
/// | 4 | [`Message::Entries`] | list of (length `u32`, entry) |
/// | 5 | [`Message::Awareness`] | doc 16, hops `u8`, length `u32`, data |
/// | 6 | [`Message::Snapshot`] | the snapshot's wire form |
/// | 7 | [`Message::BlobHave`] | list of blob 32 |
/// | 8 | [`Message::BlobWant`] | list of blob 32 |
/// | 9 | [`Message::BlobPart`] | blob 32, total `u64`, offset `u64`, length `u32`, data |
/// | 10 | [`Message::BlobUses`] | last `u8` (0 or 1), list of blob 32 |
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The first message each side sends.
    Hello {
        /// The sender's [`PROTOCOL_VERSION`].
        protocol: u16,
        /// The newest document schema the sender's app understands, so a peer
        /// can tell what an older client can't show.
        schema: u32,
        /// The workspace this connection syncs.
        workspace: WorkspaceId,
        /// The sender's device key. The transport must have authenticated the
        /// peer as this key.
        node: AuthorId,
    },
    /// The digest of every document the sender holds. A peer asks with
    /// [`Message::Want`] for each document whose digest differs from its own.
    Summary(Vec<(DocId, VectorDigest)>),
    /// "This is what I hold of `doc`; send what I lack."
    Want {
        /// The document.
        doc: DocId,
        /// The sender's vector for it (empty if it holds nothing).
        vector: Vector,
    },
    /// Entries, for any documents, each chain in order.
    Entries(Vec<Entry>),
    /// Ephemeral presence (cursors, selections) for a document. Never stored.
    Awareness {
        /// The document.
        doc: DocId,
        /// How many more nodes may forward it.
        hops: u8,
        /// The awareness update, opaque to the protocol.
        data: Vec<u8>,
    },
    /// A document's state up to a frontier. Sent before entries when the
    /// peer is behind it, and when a node compacts.
    Snapshot(Snapshot),
    /// "I hold these blobs." A peer that lacks one it needs asks for it with
    /// [`Message::BlobWant`].
    BlobHave(Vec<BlobId>),
    /// "Send me these blobs." The peer sends each it holds as
    /// [`Message::BlobPart`]s, and skips the rest.
    BlobWant(Vec<BlobId>),
    /// A piece of a blob. A blob's parts go out in order, back to back, each
    /// [`BLOB_PART_LEN`] long but the last.
    BlobPart {
        /// The blob.
        id: BlobId,
        /// The blob's whole length, at most [`MAX_BLOB_LEN`].
        total: u64,
        /// Where `data` starts in the blob.
        offset: u64,
        /// At most [`BLOB_PART_LEN`] bytes.
        data: Vec<u8>,
    },
    /// "My documents use these blobs, and no others." The set replaces the
    /// one the sender declared before. A long set spans several messages,
    /// the final one marked `last`
    /// ([`BlobTransfer::uses`](crate::BlobTransfer::uses)). A server keeps
    /// a blob while any member's set names it.
    BlobUses {
        /// Whether this message ends the set.
        last: bool,
        /// Part of the set.
        ids: Vec<BlobId>,
    },
}

/// Why bytes couldn't be read as a message.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WireError {
    /// The bytes end before the frame or a field does.
    #[error("message is truncated")]
    Truncated,
    /// Bytes follow the frame or the body's last field.
    #[error("trailing bytes after the message")]
    Trailing,
    /// A field holds a value it can't have.
    #[error("malformed field")]
    Malformed,
    /// The frame version isn't one this crate reads.
    #[error("unsupported frame version {0}")]
    UnsupportedFrame(u8),
    /// The body is over [`MAX_FRAME_BODY`], awareness data over
    /// [`MAX_AWARENESS_LEN`], blob data over [`BLOB_PART_LEN`] or a blob
    /// over [`MAX_BLOB_LEN`].
    #[error("message of {0} bytes is over the limit")]
    TooLarge(u64),
    /// An entry inside the message is invalid.
    #[error("invalid entry: {0}")]
    Entry(#[from] EntryError),
}

impl Message {
    fn kind(&self) -> u8 {
        match self {
            Self::Hello { .. } => 1,
            Self::Summary(_) => 2,
            Self::Want { .. } => 3,
            Self::Entries(_) => 4,
            Self::Awareness { .. } => 5,
            Self::Snapshot(_) => 6,
            Self::BlobHave(_) => 7,
            Self::BlobWant(_) => 8,
            Self::BlobPart { .. } => 9,
            Self::BlobUses { .. } => 10,
        }
    }

    /// The message's frame.
    ///
    /// # Errors
    ///
    /// [`WireError::TooLarge`] if the body would be over [`MAX_FRAME_BODY`]
    /// or awareness data over [`MAX_AWARENESS_LEN`]. Split entries with
    /// [`Message::entries_batches`].
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut body = Vec::new();
        match self {
            Self::Hello {
                protocol,
                schema,
                workspace,
                node,
            } => {
                body.extend_from_slice(&protocol.to_be_bytes());
                body.extend_from_slice(&schema.to_be_bytes());
                body.extend_from_slice(workspace.as_bytes());
                body.extend_from_slice(node.as_bytes());
            }
            Self::Summary(docs) => {
                put_count(&mut body, docs.len())?;
                for (doc, digest) in docs {
                    body.extend_from_slice(doc.as_bytes());
                    body.extend_from_slice(&digest.0);
                }
            }
            Self::Want { doc, vector } => {
                body.extend_from_slice(doc.as_bytes());
                put_count(&mut body, vector.len())?;
                for (author, head) in vector.iter() {
                    body.extend_from_slice(author.as_bytes());
                    body.extend_from_slice(&head.seq.to_be_bytes());
                    body.extend_from_slice(head.id.as_bytes());
                }
            }
            Self::Entries(entries) => {
                put_count(&mut body, entries.len())?;
                for entry in entries {
                    let bytes = entry.encode();
                    put_count(&mut body, bytes.len())?;
                    body.extend_from_slice(&bytes);
                }
            }
            Self::Awareness { doc, hops, data } => {
                if data.len() > MAX_AWARENESS_LEN as usize {
                    return Err(WireError::TooLarge(data.len() as u64));
                }
                body.extend_from_slice(doc.as_bytes());
                body.push(*hops);
                put_count(&mut body, data.len())?;
                body.extend_from_slice(data);
            }
            Self::Snapshot(snapshot) => body = snapshot.encode(),
            Self::BlobHave(ids) | Self::BlobWant(ids) => {
                put_count(&mut body, ids.len())?;
                for id in ids {
                    body.extend_from_slice(id.as_bytes());
                }
            }
            Self::BlobPart {
                id,
                total,
                offset,
                data,
            } => {
                check_part(*total, data.len())?;
                body.extend_from_slice(id.as_bytes());
                body.extend_from_slice(&total.to_be_bytes());
                body.extend_from_slice(&offset.to_be_bytes());
                put_count(&mut body, data.len())?;
                body.extend_from_slice(data);
            }
            Self::BlobUses { last, ids } => {
                body.push(u8::from(*last));
                put_count(&mut body, ids.len())?;
                for id in ids {
                    body.extend_from_slice(id.as_bytes());
                }
            }
        }
        let len = u32::try_from(body.len())
            .ok()
            .filter(|len| *len <= MAX_FRAME_BODY)
            .ok_or(WireError::TooLarge(body.len() as u64))?;
        let mut frame = Vec::with_capacity(FRAME_HEADER_LEN + body.len());
        frame.push(FRAME_V1);
        frame.push(self.kind());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&body);
        Ok(frame)
    }

    /// Reads one frame. Returns `None` for a message kind this crate doesn't
    /// know, which the caller should skip. Every entry is verified.
    ///
    /// # Errors
    ///
    /// Any [`WireError`]; `frame` must hold exactly one frame.
    pub fn decode(frame: &[u8]) -> Result<Option<Self>, WireError> {
        let (head, body) = frame
            .split_first_chunk::<FRAME_HEADER_LEN>()
            .ok_or(WireError::Truncated)?;
        let [version, kind, len @ ..] = *head;
        if version != FRAME_V1 {
            return Err(WireError::UnsupportedFrame(version));
        }
        let len = u32::from_be_bytes(len);
        if len > MAX_FRAME_BODY {
            return Err(WireError::TooLarge(len.into()));
        }
        match body.len().cmp(&(len as usize)) {
            std::cmp::Ordering::Less => return Err(WireError::Truncated),
            std::cmp::Ordering::Greater => return Err(WireError::Trailing),
            std::cmp::Ordering::Equal => {}
        }
        let mut r = Reader { bytes: body };
        let message = match kind {
            1 => Self::Hello {
                protocol: u16::from_be_bytes(r.take()?),
                schema: u32::from_be_bytes(r.take()?),
                workspace: WorkspaceId::from_bytes(r.take()?),
                node: AuthorId::from_bytes(r.take()?),
            },
            2 => {
                let count = r.count(DocId::LEN + 8)?;
                let mut docs = Vec::with_capacity(count);
                for _ in 0..count {
                    docs.push((DocId::from_bytes(r.take()?), VectorDigest(r.take()?)));
                }
                Self::Summary(docs)
            }
            3 => {
                let doc = DocId::from_bytes(r.take()?);
                let count = r.count(AuthorId::LEN + 8 + EntryId::LEN)?;
                let mut vector = Vector::new();
                for _ in 0..count {
                    let author = AuthorId::from_bytes(r.take()?);
                    let seq = u64::from_be_bytes(r.take()?);
                    let id = EntryId::from_bytes(r.take()?);
                    vector.insert(author, Head { seq, id });
                }
                Self::Want { doc, vector }
            }
            4 => {
                let count = r.count(4 + HEADER_LEN + SIGNATURE_LEN)?;
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let len = r.count(1)?;
                    entries.push(Entry::decode(r.bytes(len)?)?);
                }
                Self::Entries(entries)
            }
            5 => {
                let doc = DocId::from_bytes(r.take()?);
                let [hops] = r.take()?;
                let len = r.count(1)?;
                if len > MAX_AWARENESS_LEN as usize {
                    return Err(WireError::TooLarge(len as u64));
                }
                let data = r.bytes(len)?.to_vec();
                Self::Awareness { doc, hops, data }
            }
            6 => Self::Snapshot(Snapshot::decode(r.bytes(body.len())?)?),
            kind => match Self::decode_blob(kind, &mut r)? {
                Some(message) => message,
                None => return Ok(None),
            },
        };
        if r.bytes.is_empty() {
            Ok(Some(message))
        } else {
            Err(WireError::Trailing)
        }
    }

    /// Reads the body of a blob message (kinds 7 to 10); `None` for a kind
    /// this crate doesn't know.
    fn decode_blob(kind: u8, r: &mut Reader<'_>) -> Result<Option<Self>, WireError> {
        Ok(Some(match kind {
            7 | 8 => {
                let ids = read_blob_ids(r)?;
                if kind == 7 {
                    Self::BlobHave(ids)
                } else {
                    Self::BlobWant(ids)
                }
            }
            9 => {
                let id = BlobId::from_bytes(r.take()?);
                let total = u64::from_be_bytes(r.take()?);
                let offset = u64::from_be_bytes(r.take()?);
                let len = r.count(1)?;
                check_part(total, len)?;
                let data = r.bytes(len)?.to_vec();
                Self::BlobPart {
                    id,
                    total,
                    offset,
                    data,
                }
            }
            10 => {
                let last = match r.take()? {
                    [0] => false,
                    [1] => true,
                    [_] => return Err(WireError::Malformed),
                };
                let ids = read_blob_ids(r)?;
                Self::BlobUses { last, ids }
            }
            _ => return Ok(None),
        }))
    }

    /// Splits entries into [`Message::Entries`] messages whose frames each
    /// fit in [`MAX_FRAME_BODY`], keeping their order.
    pub fn entries_batches(entries: Vec<Entry>) -> Vec<Self> {
        // An entry costs its length prefix plus its encoded size; the count
        // takes 4 bytes. One entry always fits: MAX_PAYLOAD_LEN is half the
        // frame limit.
        const _: () = assert!(
            4 + 4 + HEADER_LEN + SIGNATURE_LEN + (MAX_PAYLOAD_LEN as usize)
                <= MAX_FRAME_BODY as usize
        );
        // The largest snapshot (header with the most frontier authors,
        // signature, payload) fits a frame too.
        const _: () = assert!(crate::snapshot::MAX_ENCODED_LEN <= MAX_FRAME_BODY as usize);
        let mut batches = Vec::new();
        let mut batch = Vec::new();
        let mut size = 4;
        for entry in entries {
            let cost = 4 + HEADER_LEN + SIGNATURE_LEN + entry.payload().len();
            if !batch.is_empty() && size + cost > MAX_FRAME_BODY as usize {
                batches.push(Self::Entries(std::mem::take(&mut batch)));
                size = 4;
            }
            size += cost;
            batch.push(entry);
        }
        if !batch.is_empty() {
            batches.push(Self::Entries(batch));
        }
        batches
    }
}

/// Reads a list of blob ids.
fn read_blob_ids(r: &mut Reader<'_>) -> Result<Vec<BlobId>, WireError> {
    let count = r.count(BlobId::LEN)?;
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(BlobId::from_bytes(r.take()?));
    }
    Ok(ids)
}

/// Refuses a blob over [`MAX_BLOB_LEN`] or a part over [`BLOB_PART_LEN`].
fn check_part(total: u64, len: usize) -> Result<(), WireError> {
    if total > MAX_BLOB_LEN {
        return Err(WireError::TooLarge(total));
    }
    if len > BLOB_PART_LEN {
        return Err(WireError::TooLarge(len as u64));
    }
    Ok(())
}

fn put_count(body: &mut Vec<u8>, count: usize) -> Result<(), WireError> {
    let count = u32::try_from(count).map_err(|_| WireError::TooLarge(count as u64))?;
    body.extend_from_slice(&count.to_be_bytes());
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, rest) = self
            .bytes
            .split_first_chunk::<N>()
            .ok_or(WireError::Truncated)?;
        self.bytes = rest;
        Ok(*head)
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8], WireError> {
        let (head, rest) = self
            .bytes
            .split_at_checked(len)
            .ok_or(WireError::Truncated)?;
        self.bytes = rest;
        Ok(head)
    }

    /// Reads a `u32` count and checks that `count` items of at least
    /// `min_item` bytes fit in what's left, so a forged count can't make the
    /// reader allocate more than the frame holds.
    fn count(&mut self, min_item: usize) -> Result<usize, WireError> {
        let count = u32::from_be_bytes(self.take()?) as usize;
        if count.saturating_mul(min_item) > self.bytes.len() {
            return Err(WireError::Truncated);
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceKey, PayloadKind};

    fn entry(seq: u64, prev: Option<EntryId>, payload: Vec<u8>) -> Entry {
        let key = DeviceKey::from_seed(&[1; 32]);
        Entry::sign(
            &key,
            WorkspaceId::new(&key.author(), &crate::WorkspaceNonce::from_bytes([0; 16])),
            DocId::from_bytes([2; 16]),
            0,
            seq,
            prev,
            PayloadKind::YJS_UPDATE,
            payload,
        )
        .unwrap()
    }

    fn round_trip(message: &Message) {
        let frame = message.encode().unwrap();
        assert_eq!(Message::decode(&frame).unwrap().as_ref(), Some(message));
    }

    #[test]
    fn every_message_should_round_trip_through_its_frame() {
        let first = entry(1, None, b"one".to_vec());
        let second = entry(2, Some(first.id()), b"two".to_vec());
        let mut vector = Vector::new();
        vector.insert(
            AuthorId::from_bytes([3; 32]),
            Head {
                seq: 7,
                id: second.id(),
            },
        );
        round_trip(&Message::Hello {
            protocol: PROTOCOL_VERSION,
            schema: 3,
            workspace: WorkspaceId::from_bytes([4; 32]),
            node: AuthorId::from_bytes([5; 32]),
        });
        round_trip(&Message::Summary(vec![(
            DocId::from_bytes([6; 16]),
            VectorDigest([7; 8]),
        )]));
        round_trip(&Message::Summary(Vec::new()));
        round_trip(&Message::Want {
            doc: DocId::from_bytes([8; 16]),
            vector,
        });
        round_trip(&Message::Entries(vec![first, second]));
        round_trip(&Message::Awareness {
            doc: DocId::from_bytes([9; 16]),
            hops: 2,
            data: b"cursor".to_vec(),
        });
        let key = DeviceKey::from_seed(&[1; 32]);
        round_trip(&Message::Snapshot(
            Snapshot::sign(
                &key,
                WorkspaceId::new(&key.author(), &crate::WorkspaceNonce::from_bytes([0; 16])),
                DocId::from_bytes([2; 16]),
                0,
                Vector::new(),
                PayloadKind::YJS_UPDATE,
                b"state".to_vec(),
            )
            .unwrap(),
        ));
        let blob = BlobId::of(b"png");
        round_trip(&Message::BlobHave(vec![blob, BlobId::from_bytes([1; 32])]));
        round_trip(&Message::BlobWant(vec![blob]));
        round_trip(&Message::BlobWant(Vec::new()));
        round_trip(&Message::BlobPart {
            id: blob,
            total: 3,
            offset: 0,
            data: b"png".to_vec(),
        });
        round_trip(&Message::BlobUses {
            last: false,
            ids: vec![blob],
        });
        round_trip(&Message::BlobUses {
            last: true,
            ids: Vec::new(),
        });
    }

    #[test]
    fn blob_uses_should_refuse_a_last_flag_other_than_0_or_1() {
        let mut frame = Message::BlobUses {
            last: true,
            ids: Vec::new(),
        }
        .encode()
        .unwrap();
        frame[FRAME_HEADER_LEN] = 2;
        assert_eq!(Message::decode(&frame), Err(WireError::Malformed));
    }

    #[test]
    fn blob_parts_over_the_limits_should_not_encode_or_decode() {
        let part = |total, len| Message::BlobPart {
            id: BlobId::from_bytes([1; 32]),
            total,
            offset: 0,
            data: vec![0; len],
        };
        assert_eq!(
            part(MAX_BLOB_LEN + 1, 1).encode(),
            Err(WireError::TooLarge(MAX_BLOB_LEN + 1))
        );
        assert!(part(MAX_BLOB_LEN, BLOB_PART_LEN + 1).encode().is_err());
        let mut frame = part(1, 1).encode().unwrap();
        // The total sits right after the frame header and the id.
        let at = FRAME_HEADER_LEN + BlobId::LEN;
        frame[at..at + 8].copy_from_slice(&(MAX_BLOB_LEN + 1).to_be_bytes());
        assert_eq!(
            Message::decode(&frame),
            Err(WireError::TooLarge(MAX_BLOB_LEN + 1))
        );
    }

    #[test]
    fn decode_should_skip_an_unknown_kind() {
        let frame = [FRAME_V1, 200, 0, 0, 0, 2, 0xaa, 0xbb];
        assert_eq!(Message::decode(&frame), Ok(None));
    }

    #[test]
    fn decode_should_reject_bad_frames() {
        let frame = Message::Summary(Vec::new()).encode().unwrap();
        assert_eq!(Message::decode(&frame[..3]), Err(WireError::Truncated));
        let mut long = frame.clone();
        long.push(0);
        assert_eq!(Message::decode(&long), Err(WireError::Trailing));
        let mut other = frame;
        other[0] = 9;
        assert_eq!(Message::decode(&other), Err(WireError::UnsupportedFrame(9)));
        let huge = [FRAME_V1, 2, 0xff, 0xff, 0xff, 0xff];
        assert!(matches!(
            Message::decode(&huge),
            Err(WireError::TooLarge(_))
        ));
    }

    #[test]
    fn decode_should_refuse_a_count_the_body_cannot_hold() {
        // A Summary claiming four billion docs in a four-byte body.
        let frame = [FRAME_V1, 2, 0, 0, 0, 4, 0xff, 0xff, 0xff, 0xff];
        assert_eq!(Message::decode(&frame), Err(WireError::Truncated));
    }

    #[test]
    fn decode_should_reject_a_tampered_entry() {
        let mut frame = Message::Entries(vec![entry(1, None, b"one".to_vec())])
            .encode()
            .unwrap();
        *frame.last_mut().unwrap() ^= 1;
        assert_eq!(
            Message::decode(&frame),
            Err(WireError::Entry(EntryError::PayloadMismatch))
        );
    }

    #[test]
    fn entries_batches_should_split_to_fit_frames_and_keep_order() {
        let big = MAX_PAYLOAD_LEN as usize;
        let a = entry(1, None, vec![1; big]);
        let b = entry(2, Some(a.id()), vec![2; big]);
        let c = entry(3, Some(b.id()), vec![3; 10]);
        let ids = [a.id(), b.id(), c.id()];
        let batches = Message::entries_batches(vec![a, b, c]);
        assert_eq!(batches.len(), 2);
        let mut seen = Vec::new();
        for batch in &batches {
            assert!(batch.encode().is_ok());
            if let Message::Entries(entries) = batch {
                seen.extend(entries.iter().map(Entry::id));
            }
        }
        assert_eq!(seen, ids);
    }

    #[test]
    fn awareness_over_the_limit_should_not_encode() {
        let message = Message::Awareness {
            doc: DocId::from_bytes([0; 16]),
            hops: 1,
            data: vec![0; MAX_AWARENESS_LEN as usize + 1],
        };
        assert!(matches!(message.encode(), Err(WireError::TooLarge(_))));
    }
}
