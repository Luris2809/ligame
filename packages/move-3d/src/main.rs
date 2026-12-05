use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Transform {
    #[serde(default)]
    pos: [f64; 3],
    #[serde(default)]
    rot: [f64; 3],
    #[serde(default = "default_scale")]
    scale: [f64; 3],
}

fn default_scale() -> [f64; 3] {
    [1.0, 1.0, 1.0]
}

#[derive(Debug, Default)]
struct WorldView {
    transforms: BTreeMap<String, Transform>,
    controllable: BTreeSet<String>,
    inputs: BTreeMap<String, [f64; 3]>,
}

impl WorldView {
    fn apply_component(&mut self, entity: &str, component: &str, value: &Value) {
        match component {
            "std.transform.v1" => {
                if let Ok(tf) = serde_json::from_value::<Transform>(value.clone()) {
                    self.transforms.insert(entity.to_string(), tf);
                }
            }
            "tag.controllable" => {
                if value.as_bool() == Some(true) {
                    self.controllable.insert(entity.to_string());
                } else {
                    self.controllable.remove(entity);
                }
            }
            "std.input.axis.v1" => {
                if let Some(arr) = value.get("move").and_then(|v| v.as_array()) {
                    let mv = [
                        arr.first().and_then(|v| v.as_f64()).unwrap_or(0.0),
                        arr.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0),
                        arr.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0),
                    ];
                    self.inputs.insert(entity.to_string(), mv);
                }
            }
            _ => {}
        }
    }

    fn remove_component(&mut self, entity: &str, component: Option<&str>) {
        match component {
            Some("std.transform.v1") => {
                self.transforms.remove(entity);
            }
            Some("tag.controllable") => {
                self.controllable.remove(entity);
            }
            Some("std.input.axis.v1") => {
                self.inputs.remove(entity);
            }
            Some(_) => {}
            None => {
                self.transforms.remove(entity);
                self.controllable.remove(entity);
                self.inputs.remove(entity);
            }
        }
    }

    fn input_for(&self, entity: &str) -> [f64; 3] {
        if let Some(&mv) = self.inputs.get(entity) {
            return mv;
        }
        if let Some(&mv) = self.inputs.get("input") {
            return mv;
        }
        for &mv in self.inputs.values() {
            if mv[0].abs() > 1e-6 || mv[1].abs() > 1e-6 || mv[2].abs() > 1e-6 {
                return mv;
            }
        }
        [0.0, 0.0, 0.0]
    }
}

fn connect_with_retry(addr: &str) -> TcpStream {
    let clean = addr.strip_prefix("tcp://").unwrap_or(addr);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpStream::connect(clean) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return stream;
            }
            Err(err) => {
                if Instant::now() >= deadline {
                    panic!("move-3d failed to connect to {clean}: {err}");
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn main() {
    let addr = env::var("RIG_ADDR").unwrap_or_else(|_| "127.0.0.1:7700".to_string());
    let module = env::var("RIG_MODULE").unwrap_or_else(|_| "move-3d".to_string());
    let speed: f64 = env::var("RIG_MOVE_SPEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5.0);

    let stream = connect_with_retry(&addr);
    let read_stream = stream.try_clone().expect("failed to clone TCP stream");
    let mut writer = BufWriter::new(stream);

    let hello = serde_json::json!({
        "op": "hello",
        "module": module,
        "version": "0.1.0",
        "sub": ["sys.tick", "std.input.axis.v1", "std.transform.v1", "tag.controllable"]
    });
    if writeln!(writer, "{hello}").is_err() || writer.flush().is_err() {
        return;
    }

    let mut world = WorldView::default();
    let mut reader = BufReader::new(read_stream);
    let mut line = String::new();

    while let Ok(n) = reader.read_line(&mut line) {
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            line.clear();
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            line.clear();
            continue;
        };

        match msg.get("op").and_then(|v| v.as_str()) {
            Some("snapshot") => {
                world = WorldView::default();
                if let Some(entities) = msg.get("entities").and_then(|v| v.as_object()) {
                    for (entity, comps) in entities {
                        if let Some(comp_map) = comps.as_object() {
                            for (comp, val) in comp_map {
                                world.apply_component(entity, comp, val);
                            }
                        }
                    }
                }
            }
            Some("patch") => {
                if let (Some(entity), Some(comp), Some(val)) = (
                    msg.get("entity").and_then(|v| v.as_str()),
                    msg.get("component").and_then(|v| v.as_str()),
                    msg.get("value"),
                ) {
                    world.apply_component(entity, comp, val);
                }
            }
            Some("removed") => {
                if let Some(entity) = msg.get("entity").and_then(|v| v.as_str()) {
                    let comp = msg.get("component").and_then(|v| v.as_str());
                    world.remove_component(entity, comp);
                }
            }
            Some("event") => {
                if msg.get("topic").and_then(|v| v.as_str()) == Some("sys.tick") {
                    let dt = msg
                        .get("payload")
                        .and_then(|p| p.get("dt"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0 / 60.0);

                    let entities: Vec<String> = world.controllable.iter().cloned().collect();
                    let mut wrote = false;
                    for entity in entities {
                        let mv = world.input_for(&entity);
                        if mv[0].abs() <= 1e-6 && mv[1].abs() <= 1e-6 && mv[2].abs() <= 1e-6 {
                            continue;
                        }
                        if let Some(tf) = world.transforms.get_mut(&entity) {
                            tf.pos[0] += mv[0] * speed * dt;
                            tf.pos[1] += mv[1] * speed * dt;
                            tf.pos[2] += mv[2] * speed * dt;
                            let updated = tf.clone();
                            let out = serde_json::json!({
                                "op": "set",
                                "entity": entity,
                                "component": "std.transform.v1",
                                "value": updated,
                            });
                            if writeln!(writer, "{out}").is_err() {
                                return;
                            }
                            wrote = true;
                        }
                    }
                    if wrote && writer.flush().is_err() {
                        break;
                    }
                }
            }
            _ => {}
        }

        line.clear();
    }
}
