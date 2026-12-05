use rig_proto::ipc::{ClientMessage, ServerMessage, WorldSnapshot};
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

pub type WorldState = WorldSnapshot;

struct ClientState {
    id: u64,
    module: String,
    sub_all: bool,
    subs: HashSet<String>,
    tx: mpsc::UnboundedSender<String>,
}

#[derive(Default)]
pub struct Hub {
    next_id: u64,
    world: WorldState,
    clients: BTreeMap<u64, ClientState>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_client(&mut self, tx: mpsc::UnboundedSender<String>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.clients.insert(
            id,
            ClientState {
                id,
                module: String::new(),
                sub_all: false,
                subs: HashSet::new(),
                tx,
            },
        );
        id
    }

    pub fn remove_client(&mut self, id: u64) {
        self.clients.remove(&id);
    }

    pub fn send_error(&self, client_id: u64, code: &str, message: &str) {
        let msg = ServerMessage::Error {
            code: code.to_string(),
            message: message.to_string(),
        };
        if let (Some(client), Ok(line)) = (self.clients.get(&client_id), encode_line(&msg)) {
            let _ = client.tx.send(line);
        }
    }

    pub fn handle_message(&mut self, client_id: u64, msg: ClientMessage) {
        match msg {
            ClientMessage::Hello { module, sub, .. } => {
                if let Some(client) = self.clients.get_mut(&client_id) {
                    client.module = module;
                    client.sub_all = sub.iter().any(|s| s == "*");
                    client.subs = sub.into_iter().collect();
                }
                self.send_snapshot(client_id);
            }
            ClientMessage::Inspect => {
                self.send_snapshot(client_id);
            }
            ClientMessage::Set {
                entity,
                component,
                value,
            } => {
                self.world
                    .entry(entity.clone())
                    .or_default()
                    .insert(component.clone(), value.clone());
                let patch = ServerMessage::Patch {
                    entity,
                    component: component.clone(),
                    value,
                };
                self.broadcast_matching(client_id, &component, &patch);
            }
            ClientMessage::Del { entity, component } => match component {
                Some(comp) => {
                    let removed = if let Some(comps) = self.world.get_mut(&entity) {
                        let existed = comps.remove(&comp).is_some();
                        if comps.is_empty() {
                            self.world.remove(&entity);
                        }
                        existed
                    } else {
                        false
                    };
                    if removed {
                        let msg = ServerMessage::Removed {
                            entity,
                            component: Some(comp.clone()),
                        };
                        self.broadcast_matching(client_id, &comp, &msg);
                    }
                }
                None => {
                    if let Some(comps) = self.world.remove(&entity) {
                        for comp in comps.keys() {
                            let msg = ServerMessage::Removed {
                                entity: entity.clone(),
                                component: Some(comp.clone()),
                            };
                            self.broadcast_matching(client_id, comp, &msg);
                        }
                    }
                }
            },
            ClientMessage::Emit { topic, payload } => {
                let event = ServerMessage::Event {
                    topic: topic.clone(),
                    payload,
                };
                self.broadcast_matching(client_id, &topic, &event);
            }
        }
    }

    fn send_snapshot(&self, client_id: u64) {
        let msg = ServerMessage::Snapshot {
            entities: self.world.clone(),
        };
        if let (Some(client), Ok(line)) = (self.clients.get(&client_id), encode_line(&msg)) {
            let _ = client.tx.send(line);
        }
    }

    fn broadcast_matching(&self, sender_id: u64, key: &str, msg: &ServerMessage) {
        let Ok(line) = encode_line(msg) else {
            return;
        };
        for client in self.clients.values() {
            if client.id != sender_id && (client.sub_all || client.subs.contains(key)) {
                let _ = client.tx.send(line.clone());
            }
        }
    }
}

fn encode_line(msg: &ServerMessage) -> Result<String, serde_json::Error> {
    let mut s = serde_json::to_string(msg)?;
    s.push('\n');
    Ok(s)
}

pub async fn serve(
    listener: TcpListener,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let hub = Arc::new(Mutex::new(Hub::new()));
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let hub = Arc::clone(&hub);
                        tokio::spawn(async move {
                            handle_connection(stream, hub).await;
                        });
                    }
                    Err(e) => {
                        eprintln!("[rig-core] accept error: {e}");
                    }
                }
            }
        }
    }
    Ok(())
}

async fn handle_connection(stream: TcpStream, hub: Arc<Mutex<Hub>>) {
    let _ = stream.set_nodelay(true);
    let (read_half, mut write_half) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    let client_id = {
        let mut guard = hub.lock().expect("hub mutex poisoned");
        guard.register_client(tx)
    };

    let writer_task = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if write_half.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<ClientMessage>(trimmed) {
                    Ok(msg) => {
                        let mut guard = hub.lock().expect("hub mutex poisoned");
                        guard.handle_message(client_id, msg);
                    }
                    Err(err) => {
                        let guard = hub.lock().expect("hub mutex poisoned");
                        guard.send_error(client_id, "invalid_json", &err.to_string());
                    }
                }
            }
        }
    }

    {
        let mut guard = hub.lock().expect("hub mutex poisoned");
        guard.remove_client(client_id);
    }
    drop(reader);
    let _ = writer_task.await;
}
