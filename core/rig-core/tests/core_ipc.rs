use rig_core::serve;
use rig_proto::ipc::{ClientMessage, ServerMessage};
use serde_json::json;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

struct TestClient {
    reader: BufReader<OwnedReadHalf>,
    writer: BufWriter<OwnedWriteHalf>,
}

impl TestClient {
    async fn connect(addr: std::net::SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).await.unwrap();
        let (r, w) = stream.into_split();
        Self {
            reader: BufReader::new(r),
            writer: BufWriter::new(w),
        }
    }

    async fn send(&mut self, msg: &ClientMessage) {
        let mut line = serde_json::to_string(msg).unwrap();
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await.unwrap();
        self.writer.flush().await.unwrap();
    }

    async fn send_raw(&mut self, raw: &str) {
        self.writer.write_all(raw.as_bytes()).await.unwrap();
        self.writer.write_all(b"\n").await.unwrap();
        self.writer.flush().await.unwrap();
    }

    async fn recv(&mut self) -> ServerMessage {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(2), self.reader.read_line(&mut line))
            .await
            .expect("timed out waiting for server message")
            .unwrap();
        assert!(n > 0, "unexpected EOF");
        serde_json::from_str(line.trim()).unwrap()
    }

    async fn expect_no_msg(&mut self) {
        let mut line = String::new();
        let res =
            tokio::time::timeout(Duration::from_millis(80), self.reader.read_line(&mut line)).await;
        assert!(res.is_err(), "expected no message, got: {line}");
    }
}

#[tokio::test]
async fn ipc_pubsub_state_and_isolation() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel::<()>();

    let server = tokio::spawn(async move {
        serve(listener, async move {
            let _ = rx.await;
        })
        .await
        .unwrap();
    });

    let mut c_sender = TestClient::connect(addr).await;
    let mut c_sub = TestClient::connect(addr).await;
    let mut c_wild = TestClient::connect(addr).await;

    c_sender
        .send(&ClientMessage::Hello {
            module: "sender".into(),
            version: "0.1.0".into(),
            sub: vec!["std.transform.v1".into()],
        })
        .await;
    assert!(matches!(c_sender.recv().await, ServerMessage::Snapshot { entities } if entities.is_empty()));

    c_sub
        .send(&ClientMessage::Hello {
            module: "sub".into(),
            version: "0.1.0".into(),
            sub: vec!["std.transform.v1".into(), "sys.tick".into()],
        })
        .await;
    assert!(matches!(c_sub.recv().await, ServerMessage::Snapshot { .. }));

    c_wild
        .send(&ClientMessage::Hello {
            module: "wild".into(),
            version: "0.1.0".into(),
            sub: vec!["*".into()],
        })
        .await;
    assert!(matches!(c_wild.recv().await, ServerMessage::Snapshot { .. }));

    // Set component: c_sub and c_wild receive Patch; c_sender does NOT get echo-back.
    c_sender
        .send(&ClientMessage::Set {
            entity: "player".into(),
            component: "std.transform.v1".into(),
            value: json!({"pos": [0, 0.5, -1]}),
        })
        .await;

    match c_sub.recv().await {
        ServerMessage::Patch {
            entity,
            component,
            value,
        } => {
            assert_eq!(entity, "player");
            assert_eq!(component, "std.transform.v1");
            assert_eq!(value["pos"][2], json!(-1));
        }
        other => panic!("unexpected msg: {other:?}"),
    }
    assert!(matches!(c_wild.recv().await, ServerMessage::Patch { .. }));
    c_sender.expect_no_msg().await;

    // Emit event: transient, delivered to subscribers, not stored in snapshot.
    c_sender
        .send(&ClientMessage::Emit {
            topic: "sys.tick".into(),
            payload: json!({"tick": 1, "dt": 0.016}),
        })
        .await;
    assert!(matches!(
        c_sub.recv().await,
        ServerMessage::Event { topic, .. } if topic == "sys.tick"
    ));
    assert!(matches!(
        c_wild.recv().await,
        ServerMessage::Event { topic, .. } if topic == "sys.tick"
    ));

    // Invalid JSON returns Error and keeps connection alive.
    c_sender.send_raw("{not-json").await;
    assert!(matches!(
        c_sender.recv().await,
        ServerMessage::Error { code, .. } if code == "invalid_json"
    ));

    // Inspect still works on same connection and reflects only stored components.
    c_sender.send(&ClientMessage::Inspect).await;
    match c_sender.recv().await {
        ServerMessage::Snapshot { entities } => {
            assert_eq!(entities.len(), 1);
            assert!(entities["player"].contains_key("std.transform.v1"));
        }
        other => panic!("unexpected msg: {other:?}"),
    }

    // Add second component, drop c_wild abruptly, test Del component and Del entity.
    c_sender
        .send(&ClientMessage::Set {
            entity: "player".into(),
            component: "tag.controllable".into(),
            value: json!(true),
        })
        .await;
    assert!(matches!(c_wild.recv().await, ServerMessage::Patch { .. }));
    drop(c_wild);
    tokio::time::sleep(Duration::from_millis(20)).await;

    // Delete single component.
    c_sender
        .send(&ClientMessage::Del {
            entity: "player".into(),
            component: Some("std.transform.v1".into()),
        })
        .await;
    assert!(matches!(
        c_sub.recv().await,
        ServerMessage::Removed {
            entity,
            component: Some(comp)
        } if entity == "player" && comp == "std.transform.v1"
    ));

    // Delete entire remaining entity (still has tag.controllable).
    c_sender
        .send(&ClientMessage::Set {
            entity: "player".into(),
            component: "std.transform.v1".into(),
            value: json!({"pos": [1, 2, 3]}),
        })
        .await;
    assert!(matches!(c_sub.recv().await, ServerMessage::Patch { .. }));

    c_sender
        .send(&ClientMessage::Del {
            entity: "player".into(),
            component: None,
        })
        .await;
    assert!(matches!(
        c_sub.recv().await,
        ServerMessage::Removed {
            entity,
            component: Some(comp)
        } if entity == "player" && comp == "std.transform.v1"
    ));

    c_sender.send(&ClientMessage::Inspect).await;
    match c_sender.recv().await {
        ServerMessage::Snapshot { entities } => assert!(entities.is_empty()),
        other => panic!("unexpected msg: {other:?}"),
    }

    let _ = tx.send(());
    server.await.unwrap();
}
