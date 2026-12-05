use rig_proto::addr::normalize_tcp_addr;
use rig_proto::ipc::{ClientMessage, ServerMessage};
use rig_proto::manifest::{toml_to_json, EntityDef};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

async fn send_and_read_one(
    addr: &str,
    messages: &[ClientMessage],
) -> Result<ServerMessage, String> {
    let tcp_addr = normalize_tcp_addr(addr)?;
    let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(&tcp_addr))
        .await
        .map_err(|_| format!("timed out connecting to rig-core at {tcp_addr}"))?
        .map_err(|e| format!("failed to connect to rig-core at {tcp_addr}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let (read_half, mut write_half) = stream.into_split();

    for msg in messages {
        let mut line = serde_json::to_string(msg)
            .map_err(|e| format!("failed to serialize IPC message: {e}"))?;
        line.push('\n');
        write_half
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("failed to send IPC message: {e}"))?;
    }
    write_half
        .flush()
        .await
        .map_err(|e| format!("failed to flush IPC socket: {e}"))?;

    let mut reader = BufReader::new(read_half);
    let mut resp_line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut resp_line))
        .await
        .map_err(|_| "timed out waiting for rig-core response".to_string())?
        .map_err(|e| format!("failed reading response from rig-core: {e}"))?;
    if n == 0 {
        return Err("rig-core closed connection before responding".to_string());
    }

    serde_json::from_str::<ServerMessage>(resp_line.trim())
        .map_err(|e| format!("invalid response from rig-core: {e}"))
}

pub async fn cmd_inspect(addr: &str) -> Result<(), String> {
    match send_and_read_one(addr, &[ClientMessage::Inspect]).await? {
        ServerMessage::Snapshot { entities } => {
            let pretty = serde_json::to_string_pretty(&entities)
                .map_err(|e| format!("failed to format JSON: {e}"))?;
            println!("{pretty}");
            Ok(())
        }
        ServerMessage::Error { code, message } => Err(format!("rig-core error [{code}]: {message}")),
        other => Err(format!("unexpected response from rig-core: {other:?}")),
    }
}

pub async fn cmd_set(
    addr: &str,
    entity: &str,
    component: &str,
    raw_json: &str,
) -> Result<(), String> {
    let value: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| format!("invalid component JSON: {e}"))?;
    let msgs = [
        ClientMessage::Set {
            entity: entity.to_string(),
            component: component.to_string(),
            value,
        },
        ClientMessage::Inspect,
    ];
    match send_and_read_one(addr, &msgs).await? {
        ServerMessage::Snapshot { .. } => Ok(()),
        ServerMessage::Error { code, message } => Err(format!("rig-core error [{code}]: {message}")),
        other => Err(format!("unexpected response from rig-core: {other:?}")),
    }
}

pub async fn cmd_emit(addr: &str, topic: &str, raw_json: &str) -> Result<(), String> {
    let payload: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| format!("invalid event payload JSON: {e}"))?;
    let msgs = [
        ClientMessage::Emit {
            topic: topic.to_string(),
            payload,
        },
        ClientMessage::Inspect,
    ];
    match send_and_read_one(addr, &msgs).await? {
        ServerMessage::Snapshot { .. } => Ok(()),
        ServerMessage::Error { code, message } => Err(format!("rig-core error [{code}]: {message}")),
        other => Err(format!("unexpected response from rig-core: {other:?}")),
    }
}

pub async fn seed_entities(addr: &str, entities: &[EntityDef]) -> Result<(), String> {
    if entities.is_empty() {
        return Ok(());
    }
    let mut msgs = Vec::new();
    for entity in entities {
        for (comp, val) in &entity.components {
            msgs.push(ClientMessage::Set {
                entity: entity.id.clone(),
                component: comp.clone(),
                value: toml_to_json(val),
            });
        }
    }
    if msgs.is_empty() {
        return Ok(());
    }
    msgs.push(ClientMessage::Inspect);

    match send_and_read_one(addr, &msgs).await? {
        ServerMessage::Snapshot { .. } => Ok(()),
        ServerMessage::Error { code, message } => Err(format!("seed error [{code}]: {message}")),
        other => Err(format!("unexpected seed response: {other:?}")),
    }
}
