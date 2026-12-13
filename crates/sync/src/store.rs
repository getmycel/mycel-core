//! Where a node keeps its entries.

use std::collections::BTreeMap;
use std::convert::Infallible;

use crate::{
    Accepted, BlobId, DocId, DocLog, Entry, Missing, Rejected, Snapshot, SnapshotOutcome, Vector,
    VectorDigest, WorkspaceId,
};

/// A node's entries for one workspace. The server keeps them in a database,
/// a desktop in SQLite, and tests in a [`MemoryStore`].
///
/// Implementations must keep each author's chain contiguous, as [`DocLog`]
/// does; the simplest way is to hold a [`DocLog`] per document, or to check an
/// entry with one before writing it.
pub trait Store {
    /// A storage failure (not a refused entry).
    type Error: std::error::Error + Send + Sync + 'static;

    /// The workspace this store holds.
    fn workspace(&self) -> WorkspaceId;

    /// Every document held, with its vector's digest.
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn summary(&self) -> Result<Vec<(DocId, VectorDigest)>, Self::Error>;

    /// What is held of `doc` (empty if nothing).
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn vector(&self, doc: DocId) -> Result<Vector, Self::Error>;

    /// Adds an entry, as [`DocLog::accept`] does.
    ///
    /// # Errors
    ///
    /// A storage failure. A refused entry is the inner `Err`.
    fn accept(&mut self, entry: Entry) -> Result<Result<Accepted, Rejected>, Self::Error>;

    /// Adopts a snapshot, as [`DocLog::apply_snapshot`] does.
    ///
    /// # Errors
    ///
    /// A storage failure. A refused snapshot is the inner `Err`.
    fn apply_snapshot(
        &mut self,
        snapshot: Snapshot,
    ) -> Result<Result<SnapshotOutcome, Rejected>, Self::Error>;

    /// What a node holding `theirs` of `doc` lacks, as [`DocLog::missing`].
    ///
    /// # Errors
    ///
    /// A storage failure.
    fn missing(&self, doc: DocId, theirs: &Vector) -> Result<Missing, Self::Error>;
}

/// A [`Store`] in memory.
#[derive(Clone, Debug)]
pub struct MemoryStore {
    workspace: WorkspaceId,
    docs: BTreeMap<DocId, DocLog>,
    /// Blobs, for [`BlobStore`](crate::BlobStore).
    pub(crate) blobs: BTreeMap<BlobId, Vec<u8>>,
}

impl MemoryStore {
    /// An empty store for `workspace`.
    pub fn new(workspace: WorkspaceId) -> Self {
        Self {
            workspace,
            docs: BTreeMap::new(),
            blobs: BTreeMap::new(),
        }
    }

    /// Runs `change` on `doc`'s log, made empty if needed. An empty log isn't
    /// kept (a refused first entry), so it doesn't show in the summary.
    fn with_log<T>(&mut self, doc: DocId, change: impl FnOnce(&mut DocLog) -> T) -> T {
        let mut log = self
            .docs
            .remove(&doc)
            .unwrap_or_else(|| DocLog::new(self.workspace, doc));
        let result = change(&mut log);
        if !log.vector().is_empty() {
            self.docs.insert(doc, log);
        }
        result
    }

    /// The log of `doc`, if anything of it is held.
    pub fn log(&self, doc: DocId) -> Option<&DocLog> {
        self.docs.get(&doc)
    }
}

impl Store for MemoryStore {
    type Error = Infallible;

    fn workspace(&self) -> WorkspaceId {
        self.workspace
    }

    fn summary(&self) -> Result<Vec<(DocId, VectorDigest)>, Infallible> {
        Ok(self
            .docs
            .iter()
            .map(|(doc, log)| (*doc, log.vector().digest()))
            .collect())
    }

    fn vector(&self, doc: DocId) -> Result<Vector, Infallible> {
        Ok(self.docs.get(&doc).map_or_else(Vector::new, DocLog::vector))
    }

    fn accept(&mut self, entry: Entry) -> Result<Result<Accepted, Rejected>, Infallible> {
        let doc = entry.header().doc;
        Ok(self.with_log(doc, |log| log.accept(entry)))
    }

    fn apply_snapshot(
        &mut self,
        snapshot: Snapshot,
    ) -> Result<Result<SnapshotOutcome, Rejected>, Infallible> {
        let doc = snapshot.doc();
        Ok(self.with_log(doc, |log| log.apply_snapshot(snapshot)))
    }

    fn missing(&self, doc: DocId, theirs: &Vector) -> Result<Missing, Infallible> {
        Ok(self
            .docs
            .get(&doc)
            .map_or_else(Missing::default, |log| log.missing(theirs)))
    }
}
