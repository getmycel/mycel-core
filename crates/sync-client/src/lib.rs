//! Connects a Mycel device to a sync server (such as `mycel-server`) over a
//! WebSocket.
//!
//! [`connect`] opens the socket and runs the handshake from
//! [`mycel_sync`'s auth docs](mycel_sync::answer_challenge), so both sides
//! know each other's key. [`Connection::run`] then syncs the device's
//! [`Store`] with the server and keeps pushing both ways until the socket
//! closes or the host drops its [`Outgoing`] sender:
//!
//! - edits the host makes go out as [`Outgoing`] (the host has already put
//!   them in its store);
//! - what arrives comes back as [`Event`]s for the host to apply to its Yjs
//!   docs;
//! - blobs go out when the host offers them ([`Outgoing::HaveBlobs`]) and
//!   the server asks, and come in when the host asks
//!   ([`Outgoing::WantBlobs`]), straight into the store's [`BlobStore`].
//!   The host also declares the blobs its documents use
//!   ([`Outgoing::UseBlobs`]), so the server can drop the rest.
//!
//! Reconnecting is the host's choice: call [`connect`] again.

use std::collections::BTreeSet;
use std::sync::Mutex;

use futures_util::{SinkExt as _, StreamExt as _};
use mycel_sync::{
    AuthorId, Awareness, BlobId, BlobStore, BlobTransfer, Challenge, DeviceKey, DocId, Entry,
    Message, Proof, Rejected, Session, SessionError, Snapshot, Store, WireError, WorkspaceId,
    WorkspaceNonce, answer_challenge,
};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Where and as whom to connect.
#[derive(Clone, Debug)]
pub struct Config {
    /// The server's base URL: `wss://sync.example.com` (or `ws://` on a
    /// tailnet). `https://` and `http://` are accepted and mean the same.
    pub server: String,
    /// This device's key.
    pub key: DeviceKey,
    /// The workspace to sync.
    pub workspace: WorkspaceId,
    /// The nonce this device made the workspace with, if it created it. Sent
    /// in the handshake, so a server that doesn't hold the workspace yet can
    /// create it.
    pub creator_nonce: Option<WorkspaceNonce>,
    /// The newest document schema this app understands.
    pub schema: u32,
    /// The server's key, if the device already knows it. A server proving
    /// another key is refused.
    pub pinned_server: Option<AuthorId>,
}

/// Something for the connection to send.
#[derive(Clone, Debug)]
pub enum Outgoing {
    /// Entries this device wrote (or got from another peer), each chain in
    /// order.
    Entries(Vec<Entry>),
    /// A snapshot this device made or adopted.
    Snapshot(Snapshot),
    /// Presence for a document.
    Awareness {
        /// The document.
        doc: DocId,
        /// How many nodes may forward it after the server.
        hops: u8,
        /// The awareness update.
        data: Vec<u8>,
    },
    /// Blobs this device holds that the server may lack.
    HaveBlobs(Vec<BlobId>),
    /// Blobs this device needs. Those it already holds or is receiving are
    /// skipped; the server sends those it has.
    WantBlobs(Vec<BlobId>),
    /// Every blob this device's documents use, so the server can drop the
    /// ones no member uses. Send the whole set on connecting and when it
    /// changes: it replaces the one sent before.
    UseBlobs(BTreeSet<BlobId>),
}

/// Something that arrived.
#[derive(Clone, Debug)]
pub enum Event {
    /// New entries, already in the store: apply them to the documents.
    Appended(Vec<Entry>),
    /// A snapshot the store adopted: apply its payload to the document.
    Adopted(Snapshot),
    /// A snapshot incomparable with the held one: merge both states and sign
    /// a snapshot covering both frontiers.
    Incomparable(Snapshot),
    /// Something the store refused (a fork, or another workspace's entry).
    Rejected(Rejected),
    /// Presence from another device.
    Awareness(Awareness),
    /// Blobs the server (now) has that this device lacks. Send
    /// [`Outgoing::WantBlobs`] for those it needs.
    BlobsOffered(Vec<BlobId>),
    /// Blobs now in the store.
    BlobsReceived(Vec<BlobId>),
    /// Blobs whose bytes didn't match their id, dropped.
    BlobsRejected(Vec<BlobId>),
}

/// Why connecting or syncing failed.
#[derive(Debug, Error)]
pub enum ClientError {
    /// The URL isn't `ws://`, `wss://`, `http://` or `https://`.
    #[error("server URL must start with ws://, wss://, http:// or https://: {0}")]
    BadUrl(String),
    /// The WebSocket failed.
    #[error("websocket: {0}")]
    Socket(#[from] tokio_tungstenite::tungstenite::Error),
    /// The server closed the connection during the handshake, which is how
    /// it refuses a device that isn't a member.
    #[error("the server closed the connection (is this device a member?)")]
    Refused,
    /// The handshake failed.
    #[error("handshake: {0}")]
    Auth(#[from] mycel_sync::AuthError),
    /// The server proved a key other than the pinned one.
    #[error("server proved key {proved}, expected {pinned}")]
    WrongServer {
        /// The key the server proved.
        proved: AuthorId,
        /// The key the device expected.
        pinned: AuthorId,
    },
    /// The server sent a text message.
    #[error("server sent a text message")]
    Text,
    /// A message couldn't be read or written.
    #[error("wire: {0}")]
    Wire(#[from] WireError),
    /// The protocol failed (or the store did).
    #[error("session: {0}")]
    Session(String),
    /// The store's lock was poisoned.
    #[error("store lock is poisoned")]
    Poisoned,
    /// The system's random source failed.
    #[error("no secure random source: {0}")]
    Random(getrandom::Error),
}

impl<E: std::error::Error> From<SessionError<E>> for ClientError {
    fn from(error: SessionError<E>) -> Self {
        Self::Session(error.to_string())
    }
}

/// A connection past the handshake, ready to [`run`](Connection::run).
#[derive(Debug)]
pub struct Connection {
    socket: Socket,
    session: Session,
    server: AuthorId,
}

/// The sync URL for a workspace on a server.
///
/// # Errors
///
/// [`ClientError::BadUrl`] for another scheme.
pub fn sync_url(server: &str, workspace: &WorkspaceId) -> Result<String, ClientError> {
    let base = server.trim_end_matches('/');
    let base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if base.starts_with("wss://") || base.starts_with("ws://") {
        base.to_owned()
    } else {
        return Err(ClientError::BadUrl(server.to_owned()));
    };
    Ok(format!("{base}/v1/sync/{workspace}"))
}

/// Connects and proves keys both ways.
///
/// # Errors
///
/// [`ClientError`]; [`ClientError::Refused`] when the server turns the
/// device away.
pub async fn connect(config: &Config) -> Result<Connection, ClientError> {
    // rustls needs a process-wide crypto provider. Installing fails only when
    // one is already installed, which is fine.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let url = sync_url(&config.server, &config.workspace)?;
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await?;

    let challenge = next_binary(&mut socket)
        .await?
        .ok_or(ClientError::Refused)?;
    let mut mine = [0u8; 32];
    getrandom::fill(&mut mine).map_err(ClientError::Random)?;
    let mine = Challenge(mine);
    let answer = answer_challenge(
        &config.key,
        &config.workspace,
        &challenge,
        &mine,
        config.creator_nonce.as_ref(),
    )?;
    socket.send(WsMessage::Binary(answer.into())).await?;
    let proof = next_binary(&mut socket)
        .await?
        .ok_or(ClientError::Refused)?;
    let server = Proof::decode(&proof)?.verify(&config.workspace, &mine)?;
    if let Some(pinned) = config.pinned_server
        && pinned != server
    {
        return Err(ClientError::WrongServer {
            proved: server,
            pinned,
        });
    }
    let session = Session::new(
        config.workspace,
        config.key.author(),
        config.schema,
        Some(server),
    );
    Ok(Connection {
        socket,
        session,
        server,
    })
}

impl Connection {
    /// The key the server proved. Store it and pin it next time.
    pub fn server(&self) -> AuthorId {
        self.server
    }

    /// Syncs `store` with the server, then keeps pushing both ways. Returns
    /// when the server closes the connection or `outgoing` is closed.
    ///
    /// The store's lock is held only while a message is handled, never
    /// across a wait.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the socket, the protocol or the store fails.
    pub async fn run<S: Store + BlobStore>(
        mut self,
        store: &Mutex<S>,
        mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<(), ClientError> {
        let start = {
            let store = store.lock().map_err(|_| ClientError::Poisoned)?;
            self.session
                .start(&*store)
                .map_err(|error| ClientError::Session(error.to_string()))?
        };
        for message in start {
            self.send(&message).await?;
        }
        let mut blobs = BlobTransfer::new();
        loop {
            tokio::select! {
                incoming = next_binary(&mut self.socket) => {
                    let Some(frame) = incoming? else { return Ok(()) };
                    let Some(message) = Message::decode(&frame)? else { continue };
                    let (out, blob_out) = {
                        let mut store = store.lock().map_err(|_| ClientError::Poisoned)?;
                        let mut out = self.session.handle(&mut *store, message)?;
                        let mut blob_out = mycel_sync::BlobOutput::default();
                        for message in std::mem::take(&mut out.blobs) {
                            let one = blobs
                                .handle(&mut *store, message)
                                .map_err(|error| ClientError::Session(error.to_string()))?;
                            blob_out.send.extend(one.send);
                            blob_out.offered.extend(one.offered);
                            blob_out.received.extend(one.received);
                            blob_out.rejected.extend(one.rejected);
                        }
                        (out, blob_out)
                    };
                    for message in out.send.iter().chain(&blob_out.send) {
                        self.send(message).await?;
                    }
                    if !blob_out.offered.is_empty() {
                        let _ = events.send(Event::BlobsOffered(blob_out.offered));
                    }
                    if !blob_out.received.is_empty() {
                        let _ = events.send(Event::BlobsReceived(blob_out.received));
                    }
                    if !blob_out.rejected.is_empty() {
                        let _ = events.send(Event::BlobsRejected(blob_out.rejected));
                    }
                    // A closed receiver means the host stopped listening;
                    // syncing the store still goes on.
                    for snapshot in out.adopted {
                        let _ = events.send(Event::Adopted(snapshot));
                    }
                    if !out.appended.is_empty() {
                        let _ = events.send(Event::Appended(out.appended));
                    }
                    for snapshot in out.incomparable {
                        let _ = events.send(Event::Incomparable(snapshot));
                    }
                    for rejected in out.rejected {
                        let _ = events.send(Event::Rejected(rejected));
                    }
                    for awareness in out.awareness {
                        let _ = events.send(Event::Awareness(awareness));
                    }
                }
                local = outgoing.recv() => {
                    let Some(local) = local else {
                        self.socket.close(None).await?;
                        return Ok(());
                    };
                    let messages = match local {
                        Outgoing::Entries(entries) => Session::push(entries),
                        Outgoing::Snapshot(snapshot) => vec![Message::Snapshot(snapshot)],
                        Outgoing::Awareness { doc, hops, data } => {
                            vec![Message::Awareness { doc, hops, data }]
                        }
                        Outgoing::HaveBlobs(ids) => BlobTransfer::offer(&ids),
                        Outgoing::UseBlobs(ids) => BlobTransfer::uses(&ids),
                        Outgoing::WantBlobs(ids) => {
                            let store = store.lock().map_err(|_| ClientError::Poisoned)?;
                            blobs
                                .want(&*store, ids)
                                .map_err(|error| ClientError::Session(error.to_string()))?
                        }
                    };
                    for message in &messages {
                        self.send(message).await?;
                    }
                }
            }
        }
    }

    async fn send(&mut self, message: &Message) -> Result<(), ClientError> {
        let frame = message.encode()?;
        self.socket.send(WsMessage::Binary(frame.into())).await?;
        Ok(())
    }
}

/// The next binary message, or `None` when the server closes.
async fn next_binary(socket: &mut Socket) -> Result<Option<Vec<u8>>, ClientError> {
    while let Some(message) = socket.next().await {
        match message {
            Ok(WsMessage::Binary(bytes)) => return Ok(Some(bytes.to_vec())),
            Ok(WsMessage::Close(_))
            | Err(
                tokio_tungstenite::tungstenite::Error::ConnectionClosed
                | tokio_tungstenite::tungstenite::Error::Protocol(
                    tokio_tungstenite::tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                ),
            ) => return Ok(None),
            Ok(WsMessage::Text(_)) => return Err(ClientError::Text),
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_url_should_accept_websocket_and_http_schemes() {
        let workspace = WorkspaceId::from_bytes([0xab; 32]);
        let path = format!("/v1/sync/{workspace}");
        assert_eq!(
            sync_url("https://sync.example.com/", &workspace).unwrap(),
            format!("wss://sync.example.com{path}")
        );
        assert_eq!(
            sync_url("ws://hub.tailnet.ts.net:7878", &workspace).unwrap(),
            format!("ws://hub.tailnet.ts.net:7878{path}")
        );
        assert!(matches!(
            sync_url("ftp://x", &workspace),
            Err(ClientError::BadUrl(_))
        ));
    }
}
