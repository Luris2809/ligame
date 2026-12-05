use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type WorldSnapshot = BTreeMap<String, BTreeMap<String, serde_json::Value>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello {
        module: String,
        #[serde(default)]
        version: String,
        #[serde(default)]
        sub: Vec<String>,
    },
    Set {
        entity: String,
        component: String,
        value: serde_json::Value,
    },
    Del {
        entity: String,
        #[serde(default)]
        component: Option<String>,
    },
    Emit {
        topic: String,
        payload: serde_json::Value,
    },
    Inspect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ServerMessage {
    Snapshot {
        entities: WorldSnapshot,
    },
    Patch {
        entity: String,
        component: String,
        value: serde_json::Value,
    },
    Removed {
        entity: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        component: Option<String>,
    },
    Event {
        topic: String,
        payload: serde_json::Value,
    },
    Error {
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn client_messages_roundtrip() {
        let msgs = vec![
            r#"{"op":"hello","module":"move-3d","version":"0.1.0","sub":["sys.tick","std.transform.v1"]}"#,
            r#"{"op":"set","entity":"player","component":"std.transform.v1","value":{"pos":[0,0.5,-1]}}"#,
            r#"{"op":"del","entity":"player","component":"tag.controllable"}"#,
            r#"{"op":"del","entity":"player"}"#,
            r#"{"op":"emit","topic":"sys.key","payload":{"code":"KeyW","down":true}}"#,
            r#"{"op":"inspect"}"#,
        ];

        for raw in msgs {
            let parsed: ClientMessage = serde_json::from_str(raw).unwrap();
            let serialized = serde_json::to_string(&parsed).unwrap();
            let reparsed: ClientMessage = serde_json::from_str(&serialized).unwrap();
            assert_eq!(parsed, reparsed);
        }
    }

    #[test]
    fn server_messages_roundtrip() {
        let mut entities = WorldSnapshot::new();
        let mut player = BTreeMap::new();
        player.insert(
            "std.transform.v1".to_string(),
            json!({"pos":[0,0.5,0],"rot":[0,0,0],"scale":[1,1,1]}),
        );
        entities.insert("player".to_string(), player);

        let msgs = vec![
            ServerMessage::Snapshot { entities },
            ServerMessage::Patch {
                entity: "player".to_string(),
                component: "std.transform.v1".to_string(),
                value: json!({"pos":[0,0.5,-1]}),
            },
            ServerMessage::Removed {
                entity: "player".to_string(),
                component: Some("tag.controllable".to_string()),
            },
            ServerMessage::Event {
                topic: "sys.tick".to_string(),
                payload: json!({"tick": 42, "dt": 0.0166}),
            },
            ServerMessage::Error {
                code: "invalid_json".to_string(),
                message: "expected valid JSON object".to_string(),
            },
        ];

        for msg in msgs {
            let raw = serde_json::to_string(&msg).unwrap();
            let reparsed: ServerMessage = serde_json::from_str(&raw).unwrap();
            assert_eq!(msg, reparsed);
        }
    }
}
