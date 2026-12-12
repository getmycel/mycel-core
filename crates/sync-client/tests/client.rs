//! The client against a small in-test server speaking the same handshake and
//! session.

#![expect(
    clippy::unwrap_used,
    reason = "the in-test server and helpers panic on failure, like the tests"
)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use mycel_sync::{
    Challenge, DeviceKey, DocId, Entry, EntryId, MemoryStore, Message, PayloadKind, Proof, Session,
    Store, WorkspaceId, read_answer,
};
use mycel_sync_client::{ClientError, Config, Event, Outgoing, connect};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const DOC: DocId = DocId::from_bytes([1; 16]);

fn server_key() -> DeviceKey {
    DeviceKey::from_seed(&[100; 32])
}

/// Serves one connection: the handshake (closing it when `admit` is false),
/// then a session over `store`.
async fn serve_one(store: Arc<Mutex<MemoryStore>>, admit: bool) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let workspace = store.lock().unwrap().workspace();
        let sent = Challenge([7; 32]);
        socket
            .send(WsMessage::Binary(sent.0.to_vec().into()))
            .await
            .unwrap();
        let Some(Ok(WsMessage::Binary(answer))) = socket.next().await else {
            return;
        };
        let answer = read_answer(&workspace, &sent, &answer).unwrap();
        let (author, theirs) = (answer.author, answer.challenge);
        if !admit {
            let _ = socket.close(None).await;
            return;
        }
        let proof = Proof::sign(&server_key(), &workspace, &theirs).encode();
        socket
            .send(WsMessage::Binary(proof.to_vec().into()))
            .await
            .unwrap();

        let mut session = Session::new(workspace, server_key().author(), 0, Some(author));
        let start = session.start(&*store.lock().unwrap()).unwrap();
        for message in start {
            let frame = message.encode().unwrap();
            socket.send(WsMessage::Binary(frame.into())).await.unwrap();
        }
        while let Some(Ok(WsMessage::Binary(frame))) = socket.next().await {
            let Some(message) = Message::decode(&frame).unwrap() else {
                continue;
            };
            let out = session
                .handle(&mut *store.lock().unwrap(), message)
                .unwrap();
            for message in out.send {
                let frame = message.encode().unwrap();
                socket.send(WsMessage::Binary(frame.into())).await.unwrap();
            }
        }
    });
    addr
}

struct Writer {
    key: DeviceKey,
    workspace: WorkspaceId,
    seq: u64,
    prev: Option<EntryId>,
}

impl Writer {
    fn new(seed: u8, workspace: WorkspaceId) -> Self {
        Self {
            key: DeviceKey::from_seed(&[seed; 32]),
            workspace,
            seq: 0,
            prev: None,
        }
    }

    fn write(&mut self, payload: &[u8]) -> Entry {
        self.seq += 1;
        let entry = Entry::sign(
            &self.key,
            self.workspace,
            DOC,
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

fn config(addr: SocketAddr, writer: &Writer) -> Config {
    Config {
        server: format!("http://{addr}"),
        key: writer.key.clone(),
        workspace: writer.workspace,
        schema: 1,
        creator_nonce: None,
        pinned_server: None,
    }
}

#[tokio::test]
async fn run_should_sync_offline_edits_both_ways_and_push_live_ones() {
    let workspace = WorkspaceId::from_bytes([9; 32]);
    let mut other = Writer::new(2, workspace);
    let server_store = Arc::new(Mutex::new(MemoryStore::new(workspace)));
    server_store
        .lock()
        .unwrap()
        .accept(other.write(b"from elsewhere"))
        .unwrap()
        .unwrap();
    let addr = serve_one(Arc::clone(&server_store), true).await;

    let mut me = Writer::new(1, workspace);
    let local = Mutex::new(MemoryStore::new(workspace));
    for payload in [b"one", b"two"] {
        local
            .lock()
            .unwrap()
            .accept(me.write(payload))
            .unwrap()
            .unwrap();
    }
    let connection = connect(&config(addr, &me)).await.unwrap();
    assert_eq!(connection.server(), server_key().author());

    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let live = me.write(b"live");
    local.lock().unwrap().accept(live.clone()).unwrap().unwrap();
    let driver = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        out_tx.send(Outgoing::Entries(vec![live])).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(out_tx);
    };
    let (result, ()) = tokio::join!(connection.run(&local, out_rx, ev_tx), driver);
    result.unwrap();

    let mut appended = 0;
    while let Ok(event) = ev_rx.try_recv() {
        if let Event::Appended(entries) = event {
            appended += entries.len();
        }
    }
    assert_eq!(appended, 1);
    assert_eq!(
        local.lock().unwrap().vector(DOC).unwrap(),
        server_store.lock().unwrap().vector(DOC).unwrap()
    );
    assert_eq!(local.lock().unwrap().vector(DOC).unwrap().len(), 2);
}

#[tokio::test]
async fn connect_should_report_a_refusal() {
    let workspace = WorkspaceId::from_bytes([9; 32]);
    let store = Arc::new(Mutex::new(MemoryStore::new(workspace)));
    let addr = serve_one(store, false).await;
    let me = Writer::new(1, workspace);
    let result = connect(&config(addr, &me)).await;
    assert!(matches!(result, Err(ClientError::Refused)), "{result:?}");
}

#[tokio::test]
async fn connect_should_refuse_a_server_with_another_key_than_pinned() {
    let workspace = WorkspaceId::from_bytes([9; 32]);
    let store = Arc::new(Mutex::new(MemoryStore::new(workspace)));
    let addr = serve_one(store, true).await;
    let me = Writer::new(1, workspace);
    let mut config = config(addr, &me);
    config.pinned_server = Some(DeviceKey::from_seed(&[5; 32]).author());
    assert!(matches!(
        connect(&config).await,
        Err(ClientError::WrongServer { .. })
    ));
}
