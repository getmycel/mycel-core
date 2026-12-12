//! Version vectors: what a node holds of one document.

use std::collections::BTreeMap;

use crate::{AuthorId, EntryId};

/// The last entry a node holds of one author's chain. Holding a head means
/// holding every entry from 1 to `seq`: chains are kept contiguous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// The entry's seq.
    pub seq: u64,
    /// The entry's id. Two nodes with the same `seq` but different ids have
    /// forked chains (a device restored from a backup reused its seqs).
    pub id: EntryId,
}

/// One author's head per author, for one document: the summary two nodes
/// exchange to find what each lacks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vector(BTreeMap<AuthorId, Head>);

/// Eight bytes standing for a whole [`Vector`]. Equal digests mean the two
/// nodes hold the same of that document, so a sync can skip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VectorDigest(pub [u8; 8]);

/// A request for one author's entries after `after` (0 asks for all of them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    /// The author whose chain is wanted.
    pub author: AuthorId,
    /// The last seq the asking node holds.
    pub after: u64,
}

/// BLAKE3 context for [`Vector::digest`].
const DIGEST_CONTEXT: &str = "mycel-sync 2026-12-12 vector digest";

impl Vector {
    /// An empty vector.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `author`'s head, replacing an earlier one.
    pub fn insert(&mut self, author: AuthorId, head: Head) {
        self.0.insert(author, head);
    }

    /// `author`'s head, if any of their entries is held.
    pub fn get(&self, author: &AuthorId) -> Option<&Head> {
        self.0.get(author)
    }

    /// The heads, by author.
    pub fn iter(&self) -> impl Iterator<Item = (&AuthorId, &Head)> {
        self.0.iter()
    }

    /// The number of authors.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no entry is held.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A short hash of the whole vector.
    pub fn digest(&self) -> VectorDigest {
        let mut hasher = blake3::Hasher::new_derive_key(DIGEST_CONTEXT);
        // A BTreeMap iterates in key order, so equal vectors hash equally.
        for (author, head) in &self.0 {
            hasher.update(author.as_bytes());
            hasher.update(&head.seq.to_be_bytes());
            hasher.update(head.id.as_bytes());
        }
        let mut out = [0u8; 8];
        hasher.finalize_xof().fill(&mut out);
        VectorDigest(out)
    }

    /// Whether this vector is at least as far along as `other` on every
    /// chain. Compares seqs only; forks show up when entries are checked.
    pub fn covers(&self, other: &Vector) -> bool {
        other
            .iter()
            .all(|(author, head)| self.get(author).is_some_and(|ours| ours.seq >= head.seq))
    }

    /// The furthest head of each chain in either vector: the frontier of a
    /// snapshot that merges two others. On equal seqs, this one's head wins.
    #[must_use]
    pub fn join(&self, other: &Vector) -> Vector {
        let mut joined = self.clone();
        for (author, head) in other.iter() {
            if joined.get(author).is_none_or(|ours| ours.seq < head.seq) {
                joined.insert(*author, *head);
            }
        }
        joined
    }

    /// What this node should ask a peer holding `theirs` for: every chain
    /// where the peer is further along.
    pub fn wants(&self, theirs: &Vector) -> Vec<Want> {
        theirs
            .iter()
            .filter_map(|(author, head)| {
                let after = self.get(author).map_or(0, |ours| ours.seq);
                (head.seq > after).then_some(Want {
                    author: *author,
                    after,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(seq: u64, id: u8) -> Head {
        Head {
            seq,
            id: EntryId::from_bytes([id; 32]),
        }
    }

    fn author(n: u8) -> AuthorId {
        AuthorId::from_bytes([n; 32])
    }

    #[test]
    fn digest_should_not_depend_on_insertion_order() {
        let mut a = Vector::new();
        a.insert(author(1), head(3, 1));
        a.insert(author(2), head(5, 2));
        let mut b = Vector::new();
        b.insert(author(2), head(5, 2));
        b.insert(author(1), head(3, 1));
        assert_eq!(a.digest(), b.digest());
    }

    #[test]
    fn digest_should_change_when_a_head_changes() {
        let mut a = Vector::new();
        a.insert(author(1), head(3, 1));
        let mut forked = a.clone();
        forked.insert(author(1), head(3, 9));
        let mut longer = a.clone();
        longer.insert(author(1), head(4, 1));
        assert_ne!(a.digest(), forked.digest());
        assert_ne!(a.digest(), longer.digest());
        assert_ne!(a.digest(), Vector::new().digest());
    }

    #[test]
    fn covers_and_join_should_compare_chain_by_chain() {
        let mut a = Vector::new();
        a.insert(author(1), head(3, 1));
        let mut b = Vector::new();
        b.insert(author(1), head(2, 1));
        b.insert(author(2), head(5, 2));
        assert!(!a.covers(&b));
        assert!(!b.covers(&a));
        let joined = a.join(&b);
        assert!(joined.covers(&a) && joined.covers(&b));
        assert_eq!(joined.get(&author(1)).map(|h| h.seq), Some(3));
        assert!(a.covers(&Vector::new()));
    }

    #[test]
    fn wants_should_list_only_chains_the_peer_is_ahead_on() {
        let mut ours = Vector::new();
        ours.insert(author(1), head(3, 1));
        ours.insert(author(2), head(9, 2));
        let mut theirs = Vector::new();
        theirs.insert(author(1), head(5, 1));
        theirs.insert(author(2), head(4, 2));
        theirs.insert(author(3), head(2, 3));
        assert_eq!(
            ours.wants(&theirs),
            vec![
                Want {
                    author: author(1),
                    after: 3
                },
                Want {
                    author: author(3),
                    after: 0
                },
            ]
        );
    }
}
