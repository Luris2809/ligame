use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PkgManifest {
    pub package: PkgMeta,
    #[serde(default)]
    pub contracts: PkgContracts,
    pub runtime: PkgRuntime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PkgMeta {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub provides: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PkgContracts {
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PkgRuntime {
    pub cmd: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RigManifest {
    pub project: ProjectMeta,
    #[serde(default)]
    pub packages: BTreeMap<String, PackageSpec>,
    #[serde(default)]
    pub entities: Vec<EntityDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub name: String,
    #[serde(default = "default_core")]
    pub core: String,
    #[serde(default = "default_addr")]
    pub addr: String,
}

fn default_core() -> String {
    "0.1".to_string()
}

fn default_addr() -> String {
    "127.0.0.1:7700".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PackageSpec {
    Path {
        path: String,
    },
    Git {
        git: String,
        #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
    },
    Registry {
        version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityDef {
    pub id: String,
    #[serde(flatten)]
    pub components: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lockfile {
    pub version: u32,
    #[serde(default)]
    pub package: Vec<LockedPackage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    pub source: String,
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
}

pub fn toml_to_json(v: &toml::Value) -> serde_json::Value {
    match v {
        toml::Value::String(s) => serde_json::Value::String(s.clone()),
        toml::Value::Integer(i) => serde_json::Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        toml::Value::Boolean(b) => serde_json::Value::Bool(*b),
        toml::Value::Datetime(dt) => serde_json::Value::String(dt.to_string()),
        toml::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(toml_to_json).collect())
        }
        toml::Value::Table(tbl) => {
            let mut map = serde_json::Map::new();
            for (k, val) in tbl {
                map.insert(k.clone(), toml_to_json(val));
            }
            serde_json::Value::Object(map)
        }
    }
}

fn format_toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_toml_key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        k.to_string()
    } else {
        format_toml_string(k)
    }
}

fn format_toml_value(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => format_toml_string(s),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => {
            let s = f.to_string();
            if s.contains('.') || s.contains('e') || s.contains('E') {
                s
            } else {
                format!("{s}.0")
            }
        }
        toml::Value::Boolean(b) => b.to_string(),
        toml::Value::Datetime(dt) => dt.to_string(),
        toml::Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(format_toml_value).collect();
            format!("[{}]", parts.join(", "))
        }
        toml::Value::Table(tbl) => {
            let parts: Vec<String> = tbl
                .iter()
                .map(|(k, val)| format!("{} = {}", format_toml_key(k), format_toml_value(val)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
    }
}

impl RigManifest {
    pub fn to_pretty_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("[project]\n");
        let _ = writeln!(out, "name = {}", format_toml_string(&self.project.name));
        let _ = writeln!(out, "core = {}", format_toml_string(&self.project.core));
        let _ = writeln!(out, "addr = {}", format_toml_string(&self.project.addr));

        out.push_str("\n[packages]\n");
        for (name, spec) in &self.packages {
            let key = format_toml_key(name);
            match spec {
                PackageSpec::Path { path } => {
                    let _ = writeln!(out, "{key} = {{ path = {} }}", format_toml_string(path));
                }
                PackageSpec::Git { git, git_ref } => {
                    if let Some(r) = git_ref {
                        let _ = writeln!(
                            out,
                            "{key} = {{ git = {}, ref = {} }}",
                            format_toml_string(git),
                            format_toml_string(r)
                        );
                    } else {
                        let _ = writeln!(out, "{key} = {{ git = {} }}", format_toml_string(git));
                    }
                }
                PackageSpec::Registry { version } => {
                    let _ = writeln!(
                        out,
                        "{key} = {{ version = {} }}",
                        format_toml_string(version)
                    );
                }
            }
        }

        for entity in &self.entities {
            out.push_str("\n[[entities]]\n");
            let _ = writeln!(out, "id = {}", format_toml_string(&entity.id));
            for (comp, val) in &entity.components {
                let _ = writeln!(
                    out,
                    "{} = {}",
                    format_toml_key(comp),
                    format_toml_value(val)
                );
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pkg_toml() {
        let src = r#"
[package]
name = "view-3d-web"
version = "0.1.0"
description = "Browser-based 3D renderer daemon via WebSocket and Three.js"
provides = ["renderer-3d", "input-source-key"]

[contracts]
reads  = ["std.transform.v1", "std.mesh.v1", "std.camera.v1"]
writes = ["sys.key"]

[runtime]
cmd = ["node", "server.js"]
"#;
        let pkg: PkgManifest = toml::from_str(src).unwrap();
        assert_eq!(pkg.package.name, "view-3d-web");
        assert_eq!(pkg.package.provides, vec!["renderer-3d", "input-source-key"]);
        assert_eq!(pkg.contracts.reads.len(), 3);
        assert_eq!(pkg.contracts.writes, vec!["sys.key"]);
        assert_eq!(pkg.runtime.cmd, vec!["node", "server.js"]);
    }

    #[test]
    fn parses_and_roundtrips_rig_toml() {
        let src = r##"
[project]
name = "walk-3d"
core = "0.1"
addr = "127.0.0.1:7700"

[packages]
clock-fixed = { path = "../../packages/clock-fixed" }
view-3d-web = { git = "https://github.com/example/view-3d-web", ref = "main" }

[[entities]]
id = "player"
"std.transform.v1" = { pos = [0, 0.5, 0], rot = [0, 0, 0], scale = [1, 1, 1] }
"std.mesh.v1" = { kind = "box", size = [1, 1, 1], color = "#4ade80" }
"tag.controllable" = true
"##;
        let parsed: RigManifest = toml::from_str(src).unwrap();
        assert_eq!(parsed.project.name, "walk-3d");
        assert_eq!(parsed.packages.len(), 2);
        assert_eq!(parsed.entities.len(), 1);
        assert_eq!(parsed.entities[0].id, "player");
        assert!(parsed.entities[0].components.contains_key("std.transform.v1"));

        let json_val = toml_to_json(&parsed.entities[0].components["std.transform.v1"]);
        assert_eq!(json_val["pos"][1], serde_json::json!(0.5));

        let pretty = parsed.to_pretty_toml();
        let reparsed: RigManifest = toml::from_str(&pretty).unwrap();
        assert_eq!(parsed, reparsed);
    }
}
