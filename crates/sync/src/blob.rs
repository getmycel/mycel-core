//! Blobs: the files documents refer to (images, fonts), by content.
//!
//! Entries carry document edits; a document only names its blobs by
//! [`BlobId`]. Blobs travel separately, on request:
//!
//! - a node that holds blobs its peer may need offers them
//!   ([`BlobTransfer::offer`], [`Message::BlobHave`]);
//! - a node that needs blobs asks for them ([`BlobTransfer::want`],
//!   [`Message::BlobWant`]), whether or not they were offered: the peer sends
//!   what it holds and skips the rest;
//! - the blob arrives in [`Message::BlobPart`]s, which [`BlobTransfer`]
//!   joins and checks against the id before storing it.
//!
//! Which blobs to ask for is the host's choice: a server keeps every blob
//! offered to it, a desktop only those its documents refer to. A node only
//! takes parts of blobs it asked for.
//!
//! A device also declares which blobs its documents use
//! ([`BlobTransfer::uses`], [`Message::BlobUses`]), so a server can drop the
//! ones no member uses any more.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use crate::message::{BLOB_PART_LEN, MAX_BLOB_LEN};
use crate::{BlobId, MemoryStore, Message};

/// The most ids one [`Message::BlobHave`] or [`Message::BlobWant`] carries,
/// well inside a frame.
pub const MAX_BLOB_IDS: usize = 64 * 1024;

/// The most blobs one [`Message::BlobUses`] set names (256 Ki, 8 MiB of
/// ids). A longer set is dropped, as if it was never sent.
pub const MAX_BLOB_USES: usize = 256 * 1024;

/// Where a node keeps blobs.
pub trait BlobStore {
    /// A storage failure.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Whether blob `id` is held.
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn has_blob(&self, id: &BlobId) -> Result<bool, Self::Error>;

    /// The bytes of blob `id`, if held.
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn blob(&self, id: &BlobId) -> Result<Option<Vec<u8>>, Self::Error>;

    /// Keeps `data` as blob `id`. The caller has checked that `id` is
    /// [`BlobId::of`] `data`.
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn put_blob(&mut self, id: &BlobId, data: &[u8]) -> Result<(), Self::Error>;
}

/// What handling one blob message produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobOutput {
    /// Messages to send to the peer, in order.
    pub send: Vec<Message>,
    /// Blobs the peer offered that this node lacks. Ask for the ones it
    /// needs with [`BlobTransfer::want`].
    pub offered: Vec<BlobId>,
    /// Blobs now stored.
    pub received: Vec<BlobId>,
    /// Blobs whose parts didn't add up (out of order, a changed length, or
    /// bytes that don't hash to the id). They were dropped and are no longer
    /// asked for; ask again to retry.
    pub rejected: Vec<BlobId>,
    /// The blobs the peer's documents use, when the peer finished declaring
    /// them ([`Message::BlobUses`]). It replaces the set the peer declared
    /// before.
    pub uses: Option<BTreeSet<BlobId>>,
}

/// A blob being received.
#[derive(Clone, Debug)]
struct Partial {
    total: u64,
    data: Vec<u8>,
}

/// One connection's blob exchange, without I/O. Feed it the blob messages
/// [`Session::handle`](crate::Session::handle) passes on in
/// [`Output::blobs`](crate::Output::blobs).
#[derive(Clone, Debug, Default)]
pub struct BlobTransfer {
    /// Blobs asked for and not yet stored.
    asked: BTreeSet<BlobId>,
    /// Blobs partly received.
    receiving: BTreeMap<BlobId, Partial>,
    /// The blob uses the peer is declaring.
    declaring: BTreeSet<BlobId>,
    /// Whether the set being declared grew over [`MAX_BLOB_USES`]: it's
    /// dropped at its last message.
    overflowed: bool,
}

impl BlobTransfer {
    /// A transfer with nothing asked for.
    pub fn new() -> Self {
        Self::default()
    }

    /// Messages declaring that this node's documents use `ids` and no other
    /// blobs. Send the whole set each time: it replaces the one before.
    pub fn uses(ids: &BTreeSet<BlobId>) -> Vec<Message> {
        let ids: Vec<BlobId> = ids.iter().copied().collect();
        if ids.is_empty() {
            return vec![Message::BlobUses {
                last: true,
                ids: Vec::new(),
            }];
        }
        let count = ids.len().div_ceil(MAX_BLOB_IDS);
        ids.chunks(MAX_BLOB_IDS)
            .enumerate()
            .map(|(i, ids)| Message::BlobUses {
                last: i + 1 == count,
                ids: ids.to_vec(),
            })
            .collect()
    }

    /// Messages offering `ids` to the peer.
    pub fn offer(ids: &[BlobId]) -> Vec<Message> {
        ids.chunks(MAX_BLOB_IDS)
            .map(|ids| Message::BlobHave(ids.to_vec()))
            .collect()
    }

    /// Messages asking the peer for those of `ids` this node neither holds
    /// nor is receiving. Asking again for a blob the peer lacked is how to
    /// retry once it may have it.
    ///
    /// # Errors
    ///
    /// A storage failure.
    pub fn want<S: BlobStore>(
        &mut self,
        store: &S,
        ids: impl IntoIterator<Item = BlobId>,
    ) -> Result<Vec<Message>, S::Error> {
        let mut wanted = Vec::new();
        for id in ids {
            if self.receiving.contains_key(&id) || wanted.contains(&id) || store.has_blob(&id)? {
                continue;
            }
            self.asked.insert(id);
            wanted.push(id);
        }
        Ok(wanted
            .chunks(MAX_BLOB_IDS)
            .map(|ids| Message::BlobWant(ids.to_vec()))
            .collect())
    }

    /// The parts that send blob `id` (`data`). Empty for a blob over
    /// [`MAX_BLOB_LEN`], which doesn't sync.
    pub fn parts(id: BlobId, data: &[u8]) -> Vec<Message> {
        let total = data.len() as u64;
        if total > MAX_BLOB_LEN {
            return Vec::new();
        }
        if data.is_empty() {
            return vec![Message::BlobPart {
                id,
                total,
                offset: 0,
                data: Vec::new(),
            }];
        }
        data.chunks(BLOB_PART_LEN)
            .scan(0u64, |offset, chunk| {
                let part = Message::BlobPart {
                    id,
                    total,
                    offset: *offset,
                    data: chunk.to_vec(),
                };
                *offset += chunk.len() as u64;
                Some(part)
            })
            .collect()
    }

    /// Handles one blob message from the peer. Other messages produce
    /// nothing.
    ///
    /// # Errors
    ///
    /// A storage failure.
    pub fn handle<S: BlobStore>(
        &mut self,
        store: &mut S,
        message: Message,
    ) -> Result<BlobOutput, S::Error> {
        let mut out = BlobOutput::default();
        match message {
            Message::BlobHave(ids) => {
                for id in ids {
                    if !out.offered.contains(&id) && !store.has_blob(&id)? {
                        out.offered.push(id);
                    }
                }
            }
            Message::BlobWant(ids) => {
                for id in ids {
                    if let Some(data) = store.blob(&id)? {
                        out.send.extend(Self::parts(id, &data));
                    }
                }
            }
            Message::BlobPart {
                id,
                total,
                offset,
                data,
            } => self.receive(store, id, total, offset, &data, &mut out)?,
            Message::BlobUses { last, ids } => {
                if !self.overflowed {
                    self.declaring.extend(ids);
                    if self.declaring.len() > MAX_BLOB_USES {
                        self.overflowed = true;
                        self.declaring.clear();
                    }
                }
                if last {
                    let declared = std::mem::take(&mut self.declaring);
                    if !std::mem::take(&mut self.overflowed) {
                        out.uses = Some(declared);
                    }
                }
            }
            _ => {}
        }
        Ok(out)
    }

    fn receive<S: BlobStore>(
        &mut self,
        store: &mut S,
        id: BlobId,
        total: u64,
        offset: u64,
        data: &[u8],
        out: &mut BlobOutput,
    ) -> Result<(), S::Error> {
        if !self.asked.contains(&id) {
            return Ok(());
        }
        let partial = self.receiving.entry(id).or_insert_with(|| Partial {
            total,
            data: Vec::new(),
        });
        let held = partial.data.len() as u64;
        let fits = partial.total == total
            && offset == held
            && held + data.len() as u64 <= total
            && (!data.is_empty() || total == 0);
        if !fits {
            self.receiving.remove(&id);
            self.asked.remove(&id);
            out.rejected.push(id);
            return Ok(());
        }
        partial.data.extend_from_slice(data);
        if (partial.data.len() as u64) < total {
            return Ok(());
        }
        let Some(Partial { data, .. }) = self.receiving.remove(&id) else {
            return Ok(());
        };
        self.asked.remove(&id);
        if BlobId::of(&data) == id {
            store.put_blob(&id, &data)?;
            out.received.push(id);
        } else {
            out.rejected.push(id);
        }
        Ok(())
    }
}

impl BlobStore for MemoryStore {
    type Error = Infallible;

    fn has_blob(&self, id: &BlobId) -> Result<bool, Infallible> {
        Ok(self.blobs.contains_key(id))
    }

    fn blob(&self, id: &BlobId) -> Result<Option<Vec<u8>>, Infallible> {
        Ok(self.blobs.get(id).cloned())
    }

    fn put_blob(&mut self, id: &BlobId, data: &[u8]) -> Result<(), Infallible> {
        self.blobs.insert(*id, data.to_vec());
        Ok(())
    }
}

#[cfg(test)]
mod uses_tests {
    use super::*;
    use crate::{AuthorId, WorkspaceId, WorkspaceNonce};

    fn store() -> MemoryStore {
        MemoryStore::new(WorkspaceId::new(
            &AuthorId::from_bytes([1; 32]),
            &WorkspaceNonce::from_bytes([2; 16]),
        ))
    }

    fn ids(count: u32) -> BTreeSet<BlobId> {
        (0..count).map(|i| BlobId::of(&i.to_be_bytes())).collect()
    }

    /// Feeds `messages` to `transfer`, and returns the sets it finished.
    fn declared(transfer: &mut BlobTransfer, messages: Vec<Message>) -> Vec<BTreeSet<BlobId>> {
        let mut store = store();
        messages
            .into_iter()
            .filter_map(|message| transfer.handle(&mut store, message).unwrap().uses)
            .collect()
    }

    #[test]
    fn uses_should_arrive_whole_when_split_over_several_messages() {
        let set = ids(u32::try_from(MAX_BLOB_IDS).unwrap() + 1);
        let messages = BlobTransfer::uses(&set);
        assert_eq!(messages.len(), 2);
        assert_eq!(declared(&mut BlobTransfer::new(), messages), [set]);
    }

    #[test]
    fn an_empty_use_set_should_still_be_declared() {
        let messages = BlobTransfer::uses(&BTreeSet::new());
        assert_eq!(
            declared(&mut BlobTransfer::new(), messages),
            [BTreeSet::new()]
        );
    }

    #[test]
    fn a_use_set_over_the_limit_should_be_dropped_and_the_next_one_kept() {
        let mut transfer = BlobTransfer::new();
        let too_many = ids(u32::try_from(MAX_BLOB_USES).unwrap() + 1);
        let mut messages = BlobTransfer::uses(&too_many);
        let small = ids(3);
        messages.extend(BlobTransfer::uses(&small));
        assert_eq!(declared(&mut transfer, messages), [small]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuthorId, WorkspaceId, WorkspaceNonce};

    fn store() -> MemoryStore {
        MemoryStore::new(WorkspaceId::new(
            &AuthorId::from_bytes([1; 32]),
            &WorkspaceNonce::from_bytes([2; 16]),
        ))
    }

    /// Delivers `messages` from `from` to `to`, and `to`'s replies back,
    /// until both are quiet. Returns what `to` received.
    fn exchange(
        (from, from_store): (&mut BlobTransfer, &mut MemoryStore),
        (to, to_store): (&mut BlobTransfer, &mut MemoryStore),
        messages: Vec<Message>,
    ) -> Vec<BlobId> {
        let mut received = Vec::new();
        let mut queue: Vec<(bool, Message)> = messages.into_iter().map(|m| (true, m)).collect();
        while !queue.is_empty() {
            let (to_peer, message) = queue.remove(0);
            let out = if to_peer {
                to.handle(to_store, message).unwrap()
            } else {
                from.handle(from_store, message).unwrap()
            };
            if to_peer {
                received.extend(out.received);
                let wants = to.want(to_store, out.offered).unwrap();
                queue.extend(wants.into_iter().map(|m| (false, m)));
            }
            queue.extend(out.send.into_iter().map(|m| (!to_peer, m)));
        }
        received
    }

    #[test]
    fn an_offered_blob_should_be_asked_for_sent_in_parts_and_stored() {
        let big: Vec<u8> = (0..BLOB_PART_LEN * 2 + 5)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let id = BlobId::of(&big);
        let (mut a, mut a_store) = (BlobTransfer::new(), store());
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        a_store.put_blob(&id, &big).unwrap();

        let received = exchange(
            (&mut a, &mut a_store),
            (&mut b, &mut b_store),
            BlobTransfer::offer(&[id]),
        );
        assert_eq!(received, vec![id]);
        assert_eq!(b_store.blob(&id).unwrap(), Some(big));
        // Offering it again asks for nothing.
        let out = b.handle(&mut b_store, Message::BlobHave(vec![id])).unwrap();
        assert_eq!(out.offered, []);
    }

    #[test]
    fn an_empty_blob_should_sync() {
        let id = BlobId::of(b"");
        let (mut a, mut a_store) = (BlobTransfer::new(), store());
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        a_store.put_blob(&id, b"").unwrap();
        let ask = b.want(&b_store, [id]).unwrap();
        let received = exchange((&mut b, &mut b_store), (&mut a, &mut a_store), ask);
        assert_eq!(received, [], "a received nothing");
        assert_eq!(b_store.blob(&id).unwrap(), Some(Vec::new()));
    }

    #[test]
    fn a_want_for_a_blob_not_held_should_be_skipped() {
        let (mut a, mut a_store) = (BlobTransfer::new(), store());
        let out = a
            .handle(&mut a_store, Message::BlobWant(vec![BlobId::of(b"x")]))
            .unwrap();
        assert_eq!(out.send, []);
    }

    #[test]
    fn parts_not_asked_for_should_be_ignored() {
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        let id = BlobId::of(b"pushed");
        for part in BlobTransfer::parts(id, b"pushed") {
            let out = b.handle(&mut b_store, part).unwrap();
            assert_eq!(out, BlobOutput::default());
        }
        assert!(!b_store.has_blob(&id).unwrap());
    }

    #[test]
    fn bytes_that_do_not_hash_to_the_id_should_be_rejected() {
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        let id = BlobId::of(b"real");
        b.want(&b_store, [id]).unwrap();
        let mut got = BlobOutput::default();
        for part in BlobTransfer::parts(id, b"fake") {
            got = b.handle(&mut b_store, part).unwrap();
        }
        assert_eq!(got.rejected, vec![id]);
        assert!(!b_store.has_blob(&id).unwrap());
        // Asking again is allowed.
        assert_eq!(b.want(&b_store, [id]).unwrap().len(), 1);
    }

    #[test]
    fn a_part_out_of_order_should_drop_the_blob() {
        let data = vec![7; BLOB_PART_LEN + 1];
        let id = BlobId::of(&data);
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        b.want(&b_store, [id]).unwrap();
        let parts = BlobTransfer::parts(id, &data);
        let out = b.handle(&mut b_store, parts[1].clone()).unwrap();
        assert_eq!(out.rejected, vec![id]);
        // Later parts of the dropped blob are ignored.
        let out = b.handle(&mut b_store, parts[0].clone()).unwrap();
        assert_eq!(out, BlobOutput::default());
    }

    #[test]
    fn want_should_skip_held_and_repeated_ids() {
        let (mut b, mut b_store) = (BlobTransfer::new(), store());
        let held = BlobId::of(b"held");
        b_store.put_blob(&held, b"held").unwrap();
        let other = BlobId::of(b"other");
        let messages = b.want(&b_store, [held, other, other]).unwrap();
        assert_eq!(messages, vec![Message::BlobWant(vec![other])]);
        assert_eq!(b.want(&b_store, []).unwrap(), []);
    }

    #[test]
    fn a_blob_over_the_limit_should_have_no_parts() {
        let len = usize::try_from(MAX_BLOB_LEN).unwrap() + 1;
        assert_eq!(
            BlobTransfer::parts(BlobId::from_bytes([0; 32]), &vec![0; len]),
            []
        );
    }
}
