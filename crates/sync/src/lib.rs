//! Mycel's sync protocol: the data model every node shares.
//!
//! Mycel syncs as a mesh of equal nodes. A self-hosted `mycel-server` is one
//! such node that stays online and keeps a copy of everything; desktops and
//! phones speak the same protocol. Nodes never need to decode a document to
//! pass it on, so the same model works for plaintext and sealed (end-to-end
//! encrypted) workspaces.
//!
//! # Model
//!
//! - Each install has a [`DeviceKey`] (Ed25519). Its public half is the
//!   [`AuthorId`].
//! - A workspace's id is derived from its creator's key and a random
//!   [`WorkspaceNonce`] ([`WorkspaceId::new`]), so it proves where it came
//!   from.
//! - Every edit is an [`Entry`]: a fixed-size signed [`Header`] plus a payload
//!   (a Yjs update, or ciphertext). An author's entries for one document form
//!   a hash chain, numbered from 1 (`seq`), each naming the previous entry's
//!   [`EntryId`].
//! - A node holds, per document, a [`DocLog`]: one contiguous chain per
//!   author. Its summary is a [`Vector`] of `(seq, head)` per author. Two
//!   nodes compare vectors and send each other the entries the other lacks.
//! - A [`Snapshot`] holds a document's state up to a frontier vector, so the
//!   entries it covers can be dropped.
//! - A connection starts with each side proving its device key
//!   ([`Challenge`], [`Proof`]).
//! - Files documents refer to (images, fonts) are blobs, named by content
//!   ([`BlobId`]) and exchanged on request ([`BlobTransfer`]).
//! - Nodes talk in [`Message`]s inside a fixed frame. A [`Session`] holds one
//!   connection's protocol logic without doing I/O, against a [`Store`].
//!
//! Every [`Entry`] value has been verified: the only ways to get one are to
//! sign it ([`Entry::sign`]) or to decode and check it ([`Entry::decode`]).
//!
//! The design record is `docs/options/collaboration-sync.md` in the app
//! repository ("Mesh review findings").

mod auth;
mod blob;
mod entry;
mod id;
mod key;
mod log;
mod message;
mod session;
mod snapshot;
mod store;
mod vector;

pub use auth::{
    ANSWER_LEN, Answer, AuthError, CREATOR_ANSWER_LEN, Challenge, PROOF_LEN, Proof,
    answer_challenge, read_answer,
};
pub use blob::{BlobOutput, BlobStore, BlobTransfer, MAX_BLOB_IDS, MAX_BLOB_USES};
pub use entry::{
    Entry, EntryError, FORMAT_V1, HEADER_LEN, Header, MAX_PAYLOAD_LEN, PayloadKind, SIGNATURE_LEN,
};
pub use id::{AuthorId, BlobId, DocId, EntryId, ParseIdError, WorkspaceId, WorkspaceNonce};
pub use key::DeviceKey;
pub use log::{Accepted, DocLog, Missing, Rejected, SnapshotOutcome};
pub use message::{
    BLOB_PART_LEN, FRAME_HEADER_LEN, FRAME_V1, MAX_AWARENESS_LEN, MAX_BLOB_LEN, MAX_FRAME_BODY,
    Message, PROTOCOL_VERSION, WireError,
};
pub use session::{Awareness, Output, PeerInfo, Session, SessionError};
pub use snapshot::{MAX_FRONTIER_AUTHORS, MAX_SNAPSHOT_LEN, Snapshot};
pub use store::{MemoryStore, Store};
pub use vector::{Head, Vector, VectorDigest, Want};
