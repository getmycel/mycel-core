//! One document's entries, as contiguous per-author chains, optionally
//! compacted under a snapshot.

use std::collections::BTreeMap;

use thiserror::Error;

use crate::{AuthorId, DocId, Entry, EntryId, Head, Snapshot, Vector, WorkspaceId};

/// The entries a node holds of one document: one chain per author, each
/// contiguous, plus at most one [`Snapshot`] covering the start of the chains.
///
/// Chains are kept contiguous because a Yjs doc silently parks an update
/// whose dependencies it lacks; a gap would hide content without an error.
/// An entry that would leave a gap is refused, and the node asks for the
/// missing range instead.
#[derive(Clone, Debug)]
pub struct DocLog {
    workspace: WorkspaceId,
    doc: DocId,
    snapshot: Option<Snapshot>,
    chains: BTreeMap<AuthorId, Chain>,
}

/// One author's chain: the head a snapshot covers, if any, then the entries
/// after it.
#[derive(Clone, Debug, Default)]
struct Chain {
    base: Option<Head>,
    entries: Vec<Entry>,
}

impl Chain {
    fn base_seq(&self) -> u64 {
        self.base.map_or(0, |base| base.seq)
    }

    /// The last seq held, through the snapshot or an entry.
    fn held(&self) -> u64 {
        self.base_seq() + self.entries.len() as u64
    }

    fn tip(&self) -> Option<Head> {
        self.entries
            .last()
            .map(|entry| Head {
                seq: entry.header().seq,
                id: entry.id(),
            })
            .or(self.base)
    }

    /// The id at `seq`. `None` below the base: the snapshot covers it and the
    /// entry is gone.
    fn id_at(&self, seq: u64) -> Option<EntryId> {
        let base = self.base_seq();
        if seq == base {
            return self.base.map(|head| head.id);
        }
        let index = usize::try_from(seq.checked_sub(base + 1)?).ok()?;
        self.entries.get(index).map(Entry::id)
    }

    /// The entries after `after`, from the base on.
    fn after(&self, after: u64) -> &[Entry] {
        let skip = after.saturating_sub(self.base_seq());
        let start = usize::try_from(skip).unwrap_or(usize::MAX);
        self.entries.get(start..).unwrap_or_default()
    }
}

/// An entry the log took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accepted {
    /// The entry extended its author's chain. Apply it and forward it.
    Appended,
    /// The entry was already held, or the snapshot covers it. Don't forward
    /// it again.
    Duplicate,
}

/// What [`DocLog::apply_snapshot`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotOutcome {
    /// The snapshot covers everything the held one did and more: the log now
    /// starts from it. Apply its payload to the document (Yjs merges it with
    /// what's already there) and forward it.
    Adopted,
    /// The held snapshot already covers everything this one does.
    Stale,
    /// Each snapshot covers entries the other doesn't. The log is unchanged;
    /// a member should merge both states and sign a snapshot covering both
    /// frontiers ([`Vector::join`]).
    Incomparable,
}

/// An entry or snapshot the log refused.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Rejected {
    /// The entry or snapshot belongs to another workspace or document.
    #[error("entry is for another document")]
    WrongDoc,
    /// Entries between the held head and this one are missing.
    #[error("gap in {author}'s chain: hold up to {held}, got {got}")]
    Gap {
        /// The entry's author.
        author: AuthorId,
        /// The last seq held.
        held: u64,
        /// The entry's seq.
        got: u64,
    },
    /// The entry or snapshot contradicts the held chain: it differs from the
    /// entry held at its seq, or names another entry as the one before it.
    #[error("{author}'s chain forked at seq {seq}")]
    Fork {
        /// The entry's author.
        author: AuthorId,
        /// The seq where the chains differ.
        seq: u64,
        /// The id held at that seq.
        held: EntryId,
        /// The id the incoming chain has at that seq.
        got: EntryId,
    },
}

/// What a peer lacks of a document: the snapshot first if it's behind it,
/// then entries, each chain in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// The snapshot, when the peer lacks entries it covers.
    pub snapshot: Option<Snapshot>,
    /// The entries after what the peer (or the snapshot) holds.
    pub entries: Vec<Entry>,
}

impl DocLog {
    /// An empty log for one document.
    pub fn new(workspace: WorkspaceId, doc: DocId) -> Self {
        Self {
            workspace,
            doc,
            snapshot: None,
            chains: BTreeMap::new(),
        }
    }

    /// The workspace this log belongs to.
    pub fn workspace(&self) -> WorkspaceId {
        self.workspace
    }

    /// The document this log holds.
    pub fn doc(&self) -> DocId {
        self.doc
    }

    /// The snapshot the chains start from, if any.
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// Adds an entry if it extends its author's chain.
    ///
    /// # Errors
    ///
    /// [`Rejected`] says why the entry wasn't taken; the log is unchanged.
    pub fn accept(&mut self, entry: Entry) -> Result<Accepted, Rejected> {
        let header = entry.header();
        if header.workspace != self.workspace || header.doc != self.doc {
            return Err(Rejected::WrongDoc);
        }
        let author = header.author;
        let seq = header.seq;
        let empty = Chain::default();
        let chain = self.chains.get(&author).unwrap_or(&empty);
        let held = chain.held();

        if seq <= held {
            return match chain.id_at(seq) {
                // Under the snapshot: covered, and there is nothing left to
                // compare it with.
                None => Ok(Accepted::Duplicate),
                Some(id) if id == entry.id() => Ok(Accepted::Duplicate),
                Some(id) => Err(Rejected::Fork {
                    author,
                    seq,
                    held: id,
                    got: entry.id(),
                }),
            };
        }
        if seq > held + 1 {
            return Err(Rejected::Gap {
                author,
                held,
                got: seq,
            });
        }
        let tip = chain.tip().map(|head| head.id);
        if header.prev != tip {
            // `seq` is `held + 1` here and `Header` guarantees `prev` is
            // `Some` exactly past seq 1, so both ids exist; the fallbacks
            // never apply.
            return Err(Rejected::Fork {
                author,
                seq: held,
                held: tip.unwrap_or(entry.id()),
                got: header.prev.unwrap_or(entry.id()),
            });
        }
        self.chains.entry(author).or_default().entries.push(entry);
        Ok(Accepted::Appended)
    }

    /// Adopts a snapshot that covers more than the held one, dropping the
    /// entries it covers.
    ///
    /// # Errors
    ///
    /// [`Rejected::WrongDoc`], or [`Rejected::Fork`] when the frontier names
    /// an entry other than the one held at that seq. The log is unchanged.
    pub fn apply_snapshot(&mut self, snapshot: Snapshot) -> Result<SnapshotOutcome, Rejected> {
        if snapshot.workspace() != self.workspace || snapshot.doc() != self.doc {
            return Err(Rejected::WrongDoc);
        }
        let held = self
            .snapshot
            .as_ref()
            .map_or_else(Vector::new, |held| held.frontier().clone());
        let frontier = snapshot.frontier();
        if held.covers(frontier) {
            return Ok(SnapshotOutcome::Stale);
        }
        if !frontier.covers(&held) {
            return Ok(SnapshotOutcome::Incomparable);
        }
        // Check every chain before changing any.
        for (author, head) in frontier.iter() {
            if let Some(chain) = self.chains.get(author)
                && let Some(id) = chain.id_at(head.seq)
                && id != head.id
            {
                return Err(Rejected::Fork {
                    author: *author,
                    seq: head.seq,
                    held: id,
                    got: head.id,
                });
            }
        }
        for (author, head) in frontier.iter() {
            let chain = self.chains.entry(*author).or_default();
            if chain.held() >= head.seq {
                let drop = usize::try_from(head.seq - chain.base_seq()).unwrap_or(usize::MAX);
                chain.entries.drain(..drop.min(chain.entries.len()));
            } else {
                // The snapshot holds more of this chain than the log does.
                chain.entries.clear();
            }
            chain.base = Some(*head);
        }
        self.snapshot = Some(snapshot);
        Ok(SnapshotOutcome::Adopted)
    }

    /// The head of every chain held, through the snapshot or entries.
    pub fn vector(&self) -> Vector {
        let mut vector = Vector::new();
        for (author, chain) in &self.chains {
            if let Some(tip) = chain.tip() {
                vector.insert(*author, tip);
            }
        }
        vector
    }

    /// `author`'s entries after seq `after`, in order. Entries the snapshot
    /// covers are gone, so this starts no earlier than the snapshot's head.
    pub fn entries_after(&self, author: &AuthorId, after: u64) -> &[Entry] {
        self.chains
            .get(author)
            .map_or(&[][..], |chain| chain.after(after))
    }

    /// What a node holding `theirs` lacks.
    pub fn missing(&self, theirs: &Vector) -> Missing {
        let snapshot = self
            .snapshot
            .as_ref()
            .filter(|snapshot| !theirs.covers(snapshot.frontier()))
            .cloned();
        let entries = theirs
            .wants(&self.vector())
            .iter()
            .flat_map(|want| self.entries_after(&want.author, want.after))
            .cloned()
            .collect();
        Missing { snapshot, entries }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceKey, PayloadKind};

    struct Writer {
        key: DeviceKey,
        seq: u64,
        prev: Option<EntryId>,
    }

    impl Writer {
        fn new(seed: u8) -> Self {
            Self {
                key: DeviceKey::from_seed(&[seed; 32]),
                seq: 0,
                prev: None,
            }
        }

        fn write(&mut self, payload: &[u8]) -> Entry {
            self.seq += 1;
            let entry = Entry::sign(
                &self.key,
                workspace(),
                doc(),
                0,
                self.seq,
                self.prev,
                PayloadKind::YJS_UPDATE,
                payload.to_vec(),
            )
            .unwrap();
            self.prev = Some(entry.id());
            entry
        }
    }

    fn snapshot_of(log: &DocLog, maker: u8, state: &[u8]) -> Snapshot {
        Snapshot::sign(
            &DeviceKey::from_seed(&[maker; 32]),
            workspace(),
            doc(),
            0,
            log.vector(),
            PayloadKind::YJS_UPDATE,
            state.to_vec(),
        )
        .unwrap()
    }

    fn workspace() -> WorkspaceId {
        WorkspaceId::from_bytes([4; 32])
    }

    fn doc() -> DocId {
        DocId::from_bytes([5; 16])
    }

    #[test]
    fn accept_should_append_a_chain_in_order_and_skip_duplicates() {
        let mut log = DocLog::new(workspace(), doc());
        let mut alice = Writer::new(1);
        let one = alice.write(b"1");
        let two = alice.write(b"2");
        assert_eq!(log.accept(one.clone()), Ok(Accepted::Appended));
        assert_eq!(log.accept(two.clone()), Ok(Accepted::Appended));
        assert_eq!(log.accept(one), Ok(Accepted::Duplicate));
        let head = log.vector().get(&alice.key.author()).copied();
        assert_eq!(
            head,
            Some(Head {
                seq: 2,
                id: two.id()
            })
        );
    }

    #[test]
    fn accept_should_refuse_an_entry_that_leaves_a_gap() {
        let mut log = DocLog::new(workspace(), doc());
        let mut alice = Writer::new(1);
        let _one = alice.write(b"1");
        let two = alice.write(b"2");
        assert_eq!(
            log.accept(two),
            Err(Rejected::Gap {
                author: alice.key.author(),
                held: 0,
                got: 2
            })
        );
        assert!(log.vector().is_empty());
    }

    #[test]
    fn accept_should_report_a_fork_when_seqs_are_reused() {
        let mut log = DocLog::new(workspace(), doc());
        let mut original = Writer::new(1);
        let mut restored = Writer::new(1); // same key, restored from a backup
        log.accept(original.write(b"1")).unwrap();
        log.accept(original.write(b"2")).unwrap();

        // Same seq 1, different content.
        let other_one = restored.write(b"other");
        assert!(matches!(
            log.accept(other_one),
            Err(Rejected::Fork { seq: 1, .. })
        ));
        // Seq 3 built on the restored chain names a seq-2 entry the log
        // doesn't hold.
        restored.write(b"2'");
        let three = restored.write(b"3'");
        assert!(matches!(
            log.accept(three),
            Err(Rejected::Fork { seq: 2, .. })
        ));
        assert_eq!(
            log.vector().get(&original.key.author()).map(|h| h.seq),
            Some(2)
        );
    }

    #[test]
    fn accept_should_refuse_entries_for_another_doc() {
        let mut log = DocLog::new(workspace(), DocId::from_bytes([6; 16]));
        assert_eq!(
            log.accept(Writer::new(1).write(b"1")),
            Err(Rejected::WrongDoc)
        );
    }

    #[test]
    fn two_logs_should_converge_by_exchanging_wants() {
        let mut alice = Writer::new(1);
        let mut bob = Writer::new(2);
        let mut a = DocLog::new(workspace(), doc());
        let mut b = DocLog::new(workspace(), doc());
        for n in 0..3u8 {
            a.accept(alice.write(&[n])).unwrap();
        }
        for n in 0..2u8 {
            b.accept(bob.write(&[n])).unwrap();
        }
        b.accept(a.entries_after(&alice.key.author(), 0)[0].clone())
            .unwrap();

        let to_a = b.missing(&a.vector()).entries;
        let to_b = a.missing(&b.vector()).entries;
        assert_eq!(to_a.len(), 2);
        assert_eq!(to_b.len(), 2);
        for entry in to_a {
            assert_eq!(a.accept(entry), Ok(Accepted::Appended));
        }
        for entry in to_b {
            assert_eq!(b.accept(entry), Ok(Accepted::Appended));
        }
        assert_eq!(a.vector(), b.vector());
        assert_eq!(a.vector().digest(), b.vector().digest());
    }

    #[test]
    fn apply_snapshot_should_drop_covered_entries_and_keep_the_vector() {
        let mut log = DocLog::new(workspace(), doc());
        let mut alice = Writer::new(1);
        let one = alice.write(b"1");
        log.accept(one.clone()).unwrap();
        log.accept(alice.write(b"2")).unwrap();
        let before = log.vector();

        let snap = snapshot_of(&log, 9, b"state");
        assert_eq!(
            log.apply_snapshot(snap.clone()),
            Ok(SnapshotOutcome::Adopted)
        );
        assert_eq!(log.vector(), before);
        assert_eq!(log.entries_after(&alice.key.author(), 0), &[]);
        // An entry under the snapshot is covered, not a gap or a fork.
        assert_eq!(log.accept(one), Ok(Accepted::Duplicate));
        // The chain goes on from the snapshot's head.
        let three = alice.write(b"3");
        assert_eq!(log.accept(three.clone()), Ok(Accepted::Appended));
        assert_eq!(log.entries_after(&alice.key.author(), 0), &[three]);
        assert_eq!(log.apply_snapshot(snap), Ok(SnapshotOutcome::Stale));
    }

    #[test]
    fn apply_snapshot_should_let_an_empty_log_start_from_it() {
        let mut full = DocLog::new(workspace(), doc());
        let mut alice = Writer::new(1);
        full.accept(alice.write(b"1")).unwrap();
        full.accept(alice.write(b"2")).unwrap();
        let snap = snapshot_of(&full, 9, b"state");
        full.apply_snapshot(snap).unwrap();
        let three = alice.write(b"3");
        full.accept(three.clone()).unwrap();

        let mut fresh = DocLog::new(workspace(), doc());
        let missing = full.missing(&fresh.vector());
        assert_eq!(missing.entries, vec![three]);
        let snap = missing.snapshot.unwrap();
        assert_eq!(fresh.apply_snapshot(snap), Ok(SnapshotOutcome::Adopted));
        for entry in missing.entries {
            assert_eq!(fresh.accept(entry), Ok(Accepted::Appended));
        }
        assert_eq!(fresh.vector(), full.vector());
        assert_eq!(full.missing(&fresh.vector()), Missing::default());
    }

    #[test]
    fn apply_snapshot_should_report_incomparable_frontiers() {
        let mut alice = Writer::new(1);
        let mut bob = Writer::new(2);
        let mut a = DocLog::new(workspace(), doc());
        let mut b = DocLog::new(workspace(), doc());
        a.accept(alice.write(b"a")).unwrap();
        b.accept(bob.write(b"b")).unwrap();
        let snap_a = snapshot_of(&a, 1, b"A");
        let snap_b = snapshot_of(&b, 2, b"B");
        a.apply_snapshot(snap_a.clone()).unwrap();
        assert_eq!(
            a.apply_snapshot(snap_b.clone()),
            Ok(SnapshotOutcome::Incomparable)
        );
        assert_eq!(a.snapshot(), Some(&snap_a));

        // A member merges the two into one covering both.
        let joined = snap_a.frontier().join(snap_b.frontier());
        let merged = Snapshot::sign(
            &DeviceKey::from_seed(&[1; 32]),
            workspace(),
            doc(),
            0,
            joined.clone(),
            PayloadKind::YJS_UPDATE,
            b"A+B".to_vec(),
        )
        .unwrap();
        assert_eq!(a.apply_snapshot(merged), Ok(SnapshotOutcome::Adopted));
        assert_eq!(a.vector(), joined);
    }

    #[test]
    fn apply_snapshot_should_refuse_a_frontier_that_forks_a_held_chain() {
        let mut log = DocLog::new(workspace(), doc());
        let mut original = Writer::new(1);
        log.accept(original.write(b"1")).unwrap();
        let mut other = DocLog::new(workspace(), doc());
        other.accept(Writer::new(1).write(b"different")).unwrap();
        let snap = snapshot_of(&other, 9, b"state");
        assert!(matches!(
            log.apply_snapshot(snap),
            Err(Rejected::Fork { seq: 1, .. })
        ));
        assert_eq!(log.snapshot(), None);
    }
}
