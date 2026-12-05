use rig_proto::manifest::{PkgManifest, RigManifest};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: PkgManifest,
    pub source: String,
}

#[derive(Debug, Default)]
pub struct CheckReport {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn check_packages(manifest: &RigManifest, packages: &[ResolvedPackage]) -> CheckReport {
    let mut report = CheckReport::default();

    // 1. Capability conflict check
    let mut capability_owners: HashMap<&str, Vec<&str>> = HashMap::new();
    for pkg in packages {
        for cap in &pkg.manifest.package.provides {
            capability_owners
                .entry(cap.as_str())
                .or_default()
                .push(pkg.name.as_str());
        }
    }
    let mut caps: Vec<_> = capability_owners.into_iter().collect();
    caps.sort_by_key(|(cap, _)| *cap);
    for (cap, owners) in caps {
        if owners.len() > 1 {
            report.errors.push(format!(
                "capability conflict for '{cap}': provided by {}",
                owners.join(", ")
            ));
        }
    }

    // 2. Unconnected read check (warning only)
    let mut available_schemas: HashSet<String> = HashSet::new();
    for pkg in packages {
        for schema in &pkg.manifest.contracts.writes {
            available_schemas.insert(schema.clone());
        }
    }
    for entity in &manifest.entities {
        for comp in entity.components.keys() {
            available_schemas.insert(comp.clone());
        }
    }

    for pkg in packages {
        for req in &pkg.manifest.contracts.reads {
            if req != "*" && !available_schemas.contains(req) {
                report.warnings.push(format!(
                    "unconnected read '{req}' in package '{}' (no package writes it and no initial entity defines it)",
                    pkg.name
                ));
            }
        }
    }

    // 3. Runtime executable check
    for pkg in packages {
        if pkg.manifest.runtime.cmd.is_empty() {
            report.errors.push(format!(
                "package '{}' has empty [runtime].cmd",
                pkg.name
            ));
            continue;
        }
        let bin = &pkg.manifest.runtime.cmd[0];
        if !is_executable_available(bin, &pkg.dir) {
            report.errors.push(format!(
                "runtime executable '{bin}' for package '{}' not found or not executable",
                pkg.name
            ));
        }
    }

    report
}

fn is_executable_available(bin: &str, pkg_dir: &Path) -> bool {
    if bin.contains('/') {
        let candidate = if Path::new(bin).is_absolute() {
            PathBuf::from(bin)
        } else {
            pkg_dir.join(bin)
        };
        return is_executable_file(&candidate);
    }

    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| is_executable_file(&dir.join(bin)))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_proto::manifest::{EntityDef, PkgContracts, PkgMeta, PkgRuntime, ProjectMeta};
    use std::collections::BTreeMap;

    fn make_pkg(
        name: &str,
        provides: Vec<&str>,
        reads: Vec<&str>,
        writes: Vec<&str>,
        cmd: Vec<&str>,
    ) -> ResolvedPackage {
        ResolvedPackage {
            name: name.to_string(),
            dir: PathBuf::from("."),
            source: format!("path:{name}"),
            manifest: PkgManifest {
                package: PkgMeta {
                    name: name.to_string(),
                    version: "0.1.0".to_string(),
                    description: String::new(),
                    provides: provides.into_iter().map(String::from).collect(),
                },
                contracts: PkgContracts {
                    reads: reads.into_iter().map(String::from).collect(),
                    writes: writes.into_iter().map(String::from).collect(),
                },
                runtime: PkgRuntime {
                    cmd: cmd.into_iter().map(String::from).collect(),
                },
            },
        }
    }

    fn base_manifest() -> RigManifest {
        RigManifest {
            project: ProjectMeta {
                name: "test".to_string(),
                core: "0.1".to_string(),
                addr: "127.0.0.1:7700".to_string(),
            },
            packages: BTreeMap::new(),
            entities: vec![],
        }
    }

    #[test]
    fn detects_capability_conflict() {
        let m = base_manifest();
        let pkgs = vec![
            make_pkg("clock-a", vec!["clock"], vec![], vec!["sys.tick"], vec!["sh"]),
            make_pkg("clock-b", vec!["clock"], vec![], vec!["sys.tick"], vec!["sh"]),
        ];
        let report = check_packages(&m, &pkgs);
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].contains("capability conflict for 'clock'"));
    }

    #[test]
    fn warns_on_unconnected_read_without_error() {
        let mut m = base_manifest();
        let mut comps = BTreeMap::new();
        comps.insert("std.transform.v1".to_string(), toml::Value::Boolean(true));
        m.entities.push(EntityDef {
            id: "player".to_string(),
            components: comps,
        });

        let pkgs = vec![make_pkg(
            "input-kbd",
            vec!["input-axis"],
            vec!["sys.key", "std.transform.v1"],
            vec!["std.input.axis.v1"],
            vec!["sh"],
        )];
        let report = check_packages(&m, &pkgs);
        assert!(report.errors.is_empty());
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].contains("sys.key"));
    }

    #[test]
    fn errors_on_missing_runtime() {
        let m = base_manifest();
        let pkgs = vec![make_pkg(
            "broken",
            vec!["x"],
            vec![],
            vec![],
            vec!["definitely_nonexistent_rig_runtime_binary_xyz"],
        )];
        let report = check_packages(&m, &pkgs);
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].contains("not found or not executable"));
    }
}
