//! One connection's protocol logic, without I/O.
//!
//! A [`Session`] turns incoming messages into outgoing ones against a
//! [`Store`]. The host owns the socket: it sends [`Session::start`]'s
//! messages, feeds each received message to [`Session::handle`], sends what
//! that returns, applies [`Output::appended`] to its Yjs docs and forwards
//! them to its other peers (never back to this one) with [`Session::push`].

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::message::PROTOCOL_VERSION;
use crate::{
    Accepted, AuthorId, DocId, Entry, Message, Rejected, Snapshot, SnapshotOutcome, Store,
    WorkspaceId,
};

/// What the peer said in its [`Message::Hello`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    /// The peer's protocol version.
    pub protocol: u16,
    /// The newest document schema the peer's app understands.
    pub schema: u32,
    /// The peer's device key.
    pub node: AuthorId,
}

/// Awareness to show, and to forward with one hop fewer if `hops` is above
/// zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Awareness {
    /// The document.
    pub doc: DocId,
    /// How many more nodes may forward it.
    pub hops: u8,
    /// The awareness update.
    pub data: Vec<u8>,
}

/// What handling one message produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Messages to send to this peer, in order.
    pub send: Vec<Message>,
    /// Entries new to this node: apply them, and forward them to other peers.
    pub appended: Vec<Entry>,
    /// Snapshots this node adopted: apply their payloads (before
    /// [`Output::appended`]), and forward them to other peers.
    pub adopted: Vec<Snapshot>,
    /// Snapshots incomparable with the held one. A member holding the
    /// document should merge both states and sign a snapshot covering both
    /// frontiers.
    pub incomparable: Vec<Snapshot>,
    /// Entries refused for contradicting a held chain or naming another
    /// workspace. Gaps aren't listed: the session asks for what's missing.
    pub rejected: Vec<Rejected>,
    /// Presence from the peer.
    pub awareness: Vec<Awareness>,
    /// Blob messages ([`Message::BlobHave`], [`Message::BlobWant`],
    /// [`Message::BlobPart`], [`Message::BlobUses`]), for the host's
    /// [`BlobTransfer`](crate::BlobTransfer).
    pub blobs: Vec<Message>,
}

/// Why a connection can't go on. The host should close it.
#[derive(Debug, Error)]
pub enum SessionError<E> {
    /// The peer sent something before its [`Message::Hello`].
    #[error("peer sent a message before Hello")]
    NoHello,
    /// The peer sent a second [`Message::Hello`].
    #[error("peer sent Hello twice")]
    HelloAgain,
    /// The peer syncs another workspace.
    #[error("peer syncs workspace {0}")]
    WrongWorkspace(WorkspaceId),
    /// The peer's protocol version can't be spoken.
    #[error("peer speaks protocol {0}")]
    Protocol(u16),
    /// The peer's Hello names a device other than the one the transport
    /// authenticated.
    #[error("peer claims to be {claimed} but authenticated as {authenticated}")]
    WrongNode {
        /// The node in the Hello.
        claimed: AuthorId,
        /// The key the transport authenticated.
        authenticated: AuthorId,
    },
    /// The store failed.
    #[error("store failed: {0}")]
    Store(#[source] E),
}

/// The protocol state of one connection.
#[derive(Clone, Debug)]
pub struct Session {
    workspace: WorkspaceId,
    me: AuthorId,
    schema: u32,
    authenticated: Option<AuthorId>,
    peer: Option<PeerInfo>,
}

impl Session {
    /// A session for this node (`me`, whose app understands documents up to
    /// `schema`) syncing `workspace`. `authenticated` is the peer key the
    /// transport proved, if it proves one; the peer's Hello must match it.
    pub fn new(
        workspace: WorkspaceId,
        me: AuthorId,
        schema: u32,
        authenticated: Option<AuthorId>,
    ) -> Self {
        Self {
            workspace,
            me,
            schema,
            authenticated,
            peer: None,
        }
    }

    /// The peer, once its Hello has arrived.
    pub fn peer(&self) -> Option<&PeerInfo> {
        self.peer.as_ref()
    }

    /// The first messages to send: Hello, then the store's summary.
    ///
    /// # Errors
    ///
    /// A storage failure.
    pub fn start<S: Store>(&self, store: &S) -> Result<Vec<Message>, S::Error> {
        Ok(vec![
            Message::Hello {
                protocol: PROTOCOL_VERSION,
                schema: self.schema,
                workspace: self.workspace,
                node: self.me,
            },
            Message::Summary(store.summary()?),
        ])
    }

    /// Messages carrying entries this node wrote or received from another
    /// peer, for live updates. Send adopted snapshots as
    /// [`Message::Snapshot`] before them.
    pub fn push(entries: Vec<Entry>) -> Vec<Message> {
        Message::entries_batches(entries)
    }

    /// Handles one message from the peer.
    ///
    /// # Errors
    ///
    /// [`SessionError`] when the connection should close.
    pub fn handle<S: Store>(
        &mut self,
        store: &mut S,
        message: Message,
    ) -> Result<Output, SessionError<S::Error>> {
        let mut out = Output::default();
        match message {
            Message::Hello {
                protocol,
                schema,
                workspace,
                node,
            } => {
                if self.peer.is_some() {
                    return Err(SessionError::HelloAgain);
                }
                if workspace != self.workspace {
                    return Err(SessionError::WrongWorkspace(workspace));
                }
                // Newer peers fall back to what this node speaks: messages it
                // doesn't know are skipped.
                if protocol == 0 {
                    return Err(SessionError::Protocol(protocol));
                }
                if let Some(authenticated) = self.authenticated
                    && authenticated != node
                {
                    return Err(SessionError::WrongNode {
                        claimed: node,
                        authenticated,
                    });
                }
                self.peer = Some(PeerInfo {
                    protocol,
                    schema,
                    node,
                });
            }
            _ if self.peer.is_none() => return Err(SessionError::NoHello),
            Message::Summary(theirs) => {
                let ours: BTreeMap<_, _> = store
                    .summary()
                    .map_err(SessionError::Store)?
                    .into_iter()
                    .collect();
                for (doc, digest) in theirs {
                    if ours.get(&doc) != Some(&digest) {
                        let vector = store.vector(doc).map_err(SessionError::Store)?;
                        out.send.push(Message::Want { doc, vector });
                    }
                }
            }
            Message::Want { doc, vector } => {
                let missing = store.missing(doc, &vector).map_err(SessionError::Store)?;
                out.send.extend(missing.snapshot.map(Message::Snapshot));
                out.send.extend(Message::entries_batches(missing.entries));
            }
            Message::Entries(entries) => {
                let mut gaps = BTreeSet::new();
                for entry in entries {
                    let doc = entry.header().doc;
                    match store.accept(entry.clone()).map_err(SessionError::Store)? {
                        Ok(Accepted::Appended) => out.appended.push(entry),
                        Ok(Accepted::Duplicate) => {}
                        Err(Rejected::Gap { .. }) => {
                            gaps.insert(doc);
                        }
                        Err(rejected) => out.rejected.push(rejected),
                    }
                }
                for doc in gaps {
                    let vector = store.vector(doc).map_err(SessionError::Store)?;
                    out.send.push(Message::Want { doc, vector });
                }
            }
            Message::Awareness { doc, hops, data } => {
                out.awareness.push(Awareness { doc, hops, data });
            }
            Message::Snapshot(snapshot) => {
                match store
                    .apply_snapshot(snapshot.clone())
                    .map_err(SessionError::Store)?
                {
                    Ok(SnapshotOutcome::Adopted) => out.adopted.push(snapshot),
                    Ok(SnapshotOutcome::Stale) => {}
                    Ok(SnapshotOutcome::Incomparable) => out.incomparable.push(snapshot),
                    Err(rejected) => out.rejected.push(rejected),
                }
            }
            message @ (Message::BlobHave(_)
            | Message::BlobWant(_)
            | Message::BlobPart { .. }
            | Message::BlobUses { .. }) => {
                out.blobs.push(message);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::{DeviceKey, EntryId, MemoryStore, PayloadKind};

    struct Node {
        key: DeviceKey,
        store: MemoryStore,
        session: Session,
        prev: BTreeMap<DocId, (u64, EntryId)>,
    }

    impl Node {
        fn new(seed: u8, workspace: WorkspaceId) -> Self {
            let key = DeviceKey::from_seed(&[seed; 32]);
            Self {
                session: Session::new(workspace, key.author(), 1, None),
                store: MemoryStore::new(workspace),
                key,
                prev: BTreeMap::new(),
            }
        }

        fn write(&mut self, doc: DocId, payload: &[u8]) -> Entry {
            let (seq, prev) = self
                .prev
                .get(&doc)
                .map_or((1, None), |(seq, id)| (seq + 1, Some(*id)));
            let entry = Entry::sign(
                &self.key,
                self.store.workspace(),
                doc,
                0,
                seq,
                prev,
                PayloadKind::YJS_UPDATE,
                payload.to_vec(),
            )
            .unwrap();
            self.prev.insert(doc, (seq, entry.id()));
            self.store.accept(entry.clone()).unwrap().unwrap();
            entry
        }
    }

    /// Runs two sessions over an in-memory "socket" until neither has
    /// anything to send. Every message goes through its wire form.
    fn pump(a: &mut Node, b: &mut Node, a_first: Vec<Message>, b_first: Vec<Message>) {
        let mut to_b: VecDeque<Message> = a_first.into();
        let mut to_a: VecDeque<Message> = b_first.into();
        let wire = |m: &Message| Message::decode(&m.encode().unwrap()).unwrap().unwrap();
        while !(to_a.is_empty() && to_b.is_empty()) {
            if let Some(m) = to_b.pop_front() {
                let out = b.session.handle(&mut b.store, wire(&m)).unwrap();
                to_a.extend(out.send);
            }
            if let Some(m) = to_a.pop_front() {
                let out = a.session.handle(&mut a.store, wire(&m)).unwrap();
                to_b.extend(out.send);
            }
        }
    }

    fn docs() -> (DocId, DocId) {
        (DocId::from_bytes([1; 16]), DocId::from_bytes([2; 16]))
    }

    #[test]
    fn two_nodes_should_converge_after_offline_edits() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let (page, index) = docs();
        let mut a = Node::new(1, workspace);
        let mut b = Node::new(2, workspace);
        a.write(page, b"a1");
        a.write(page, b"a2");
        a.write(index, b"a-index");
        b.write(page, b"b1");

        let a_start = a.session.start(&a.store).unwrap();
        let b_start = b.session.start(&b.store).unwrap();
        pump(&mut a, &mut b, a_start, b_start);

        for doc in [page, index] {
            assert_eq!(a.store.vector(doc).unwrap(), b.store.vector(doc).unwrap());
        }
        assert_eq!(a.store.summary().unwrap(), b.store.summary().unwrap());
        assert_eq!(a.session.peer().map(|p| p.node), Some(b.key.author()));
    }

    #[test]
    fn a_live_entry_after_a_gap_should_make_the_session_ask_for_the_rest() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let (page, _) = docs();
        let mut a = Node::new(1, workspace);
        let mut b = Node::new(2, workspace);
        let hello = |n: &Node| n.session.start(&n.store).unwrap();
        let (a_hello, b_hello) = (hello(&a), hello(&b));
        pump(&mut a, &mut b, a_hello, b_hello);

        // A writes twice, but only the second reaches B live.
        a.write(page, b"1");
        let second = a.write(page, b"2");
        let out = b
            .session
            .handle(&mut b.store, Message::Entries(vec![second]))
            .unwrap();
        assert_eq!(out.appended, Vec::new());
        assert!(matches!(out.send.as_slice(), [Message::Want { doc, .. }] if *doc == page));

        pump(&mut a, &mut b, Vec::new(), out.send);
        assert_eq!(a.store.vector(page).unwrap(), b.store.vector(page).unwrap());
    }

    #[test]
    fn handle_should_refuse_messages_before_hello() {
        let mut a = Node::new(1, WorkspaceId::from_bytes([7; 32]));
        let result = a.session.handle(&mut a.store, Message::Summary(Vec::new()));
        assert!(matches!(result, Err(SessionError::NoHello)));
    }

    #[test]
    fn handle_should_refuse_another_workspace_and_a_second_hello() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let mut a = Node::new(1, workspace);
        let hello = |workspace| Message::Hello {
            protocol: PROTOCOL_VERSION,
            schema: 1,
            workspace,
            node: AuthorId::from_bytes([9; 32]),
        };
        let other = WorkspaceId::from_bytes([8; 32]);
        assert!(matches!(
            a.session.handle(&mut a.store, hello(other)),
            Err(SessionError::WrongWorkspace(w)) if w == other
        ));
        a.session.handle(&mut a.store, hello(workspace)).unwrap();
        assert!(matches!(
            a.session.handle(&mut a.store, hello(workspace)),
            Err(SessionError::HelloAgain)
        ));
    }

    #[test]
    fn handle_should_refuse_a_hello_from_another_device_than_authenticated() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let mut a = Node::new(1, workspace);
        let real = AuthorId::from_bytes([3; 32]);
        a.session = Session::new(workspace, a.key.author(), 1, Some(real));
        let result = a.session.handle(
            &mut a.store,
            Message::Hello {
                protocol: PROTOCOL_VERSION,
                schema: 1,
                workspace,
                node: AuthorId::from_bytes([4; 32]),
            },
        );
        assert!(matches!(result, Err(SessionError::WrongNode { .. })));
    }

    #[test]
    fn entries_for_another_workspace_should_be_reported_not_stored() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let (page, _) = docs();
        let mut a = Node::new(1, workspace);
        let mut stranger = Node::new(2, WorkspaceId::from_bytes([8; 32]));
        let entry = stranger.write(page, b"x");
        a.session
            .handle(
                &mut a.store,
                Message::Hello {
                    protocol: PROTOCOL_VERSION,
                    schema: 1,
                    workspace,
                    node: stranger.key.author(),
                },
            )
            .unwrap();
        let out = a
            .session
            .handle(&mut a.store, Message::Entries(vec![entry]))
            .unwrap();
        assert_eq!(out.rejected, vec![Rejected::WrongDoc]);
        assert_eq!(a.store.summary().unwrap(), Vec::new());
    }

    #[test]
    fn a_new_node_should_catch_up_from_a_compacted_one() {
        let workspace = WorkspaceId::from_bytes([7; 32]);
        let (page, _) = docs();
        let mut hub = Node::new(1, workspace);
        hub.write(page, b"1");
        hub.write(page, b"2");
        let snapshot = Snapshot::sign(
            &hub.key,
            workspace,
            page,
            0,
            hub.store.vector(page).unwrap(),
            PayloadKind::YJS_UPDATE,
            b"state after 2".to_vec(),
        )
        .unwrap();
        hub.store.apply_snapshot(snapshot.clone()).unwrap().unwrap();
        hub.write(page, b"3");

        let mut phone = Node::new(2, workspace);
        let hub_start = hub.session.start(&hub.store).unwrap();
        let phone_start = phone.session.start(&phone.store).unwrap();
        // Run the phone's side by hand to see what it adopts.
        let mut adopted = Vec::new();
        let mut appended = 0;
        let mut to_phone: VecDeque<Message> = hub_start.into();
        let mut to_hub: VecDeque<Message> = phone_start.into();
        while !(to_phone.is_empty() && to_hub.is_empty()) {
            if let Some(m) = to_hub.pop_front() {
                to_phone.extend(hub.session.handle(&mut hub.store, m).unwrap().send);
            }
            if let Some(m) = to_phone.pop_front() {
                let out = phone.session.handle(&mut phone.store, m).unwrap();
                adopted.extend(out.adopted);
                appended += out.appended.len();
                to_hub.extend(out.send);
            }
        }
        assert_eq!(adopted, vec![snapshot]);
        assert_eq!(appended, 1);
        assert_eq!(
            phone.store.vector(page).unwrap(),
            hub.store.vector(page).unwrap()
        );
    }
}
