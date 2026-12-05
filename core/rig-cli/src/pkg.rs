use crate::check::ResolvedPackage;
use rig_proto::manifest::{
    Lockfile, LockedPackage, PackageSpec, PkgManifest, ProjectMeta, RigManifest,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn project_dir_of(manifest_path: &Path) -> PathBuf {
    match manifest_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

pub fn load_rig_manifest(path: &Path) -> Result<RigManifest, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    toml::from_str(&raw).map_err(|e| format!("failed to parse {}: {e}", path.display()))
}

pub fn save_rig_manifest(path: &Path, manifest: &RigManifest) -> Result<(), String> {
    fs::write(path, manifest.to_pretty_toml())
        .map_err(|e| format!("failed to write {}: {e}", path.display()))
}

pub fn load_pkg_manifest(dir: &Path) -> Result<PkgManifest, String> {
    let pkg_toml = dir.join("pkg.toml");
    let raw = fs::read_to_string(&pkg_toml)
        .map_err(|e| format!("failed to read {}: {e}", pkg_toml.display()))?;
    toml::from_str(&raw).map_err(|e| format!("failed to parse {}: {e}", pkg_toml.display()))
}

fn sanitize_pkg_dir_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn resolve_package(
    project_dir: &Path,
    name: &str,
    spec: &PackageSpec,
) -> Result<ResolvedPackage, String> {
    match spec {
        PackageSpec::Path { path } => {
            let dir = if Path::new(path).is_absolute() {
                PathBuf::from(path)
            } else {
                project_dir.join(path)
            };
            let manifest = load_pkg_manifest(&dir)?;
            Ok(ResolvedPackage {
                name: name.to_string(),
                dir,
                manifest,
                source: format!("path:{path}"),
            })
        }
        PackageSpec::Git { git, git_ref } => {
            let dir = project_dir
                .join(".rig")
                .join("packages")
                .join(sanitize_pkg_dir_name(name));
            if !dir.join("pkg.toml").exists() {
                return Err(format!(
                    "git package '{name}' not cached at {}; re-run `rig add`",
                    dir.display()
                ));
            }
            let manifest = load_pkg_manifest(&dir)?;
            let source = match git_ref {
                Some(r) => format!("git:{git}#{r}"),
                None => format!("git:{git}"),
            };
            Ok(ResolvedPackage {
                name: name.to_string(),
                dir,
                manifest,
                source,
            })
        }
        PackageSpec::Registry { version } => {
            let dir = project_dir
                .join(".rig")
                .join("packages")
                .join(sanitize_pkg_dir_name(name));
            let manifest = load_pkg_manifest(&dir)?;
            Ok(ResolvedPackage {
                name: name.to_string(),
                dir,
                manifest,
                source: format!("registry:{name}@{version}"),
            })
        }
    }
}

pub fn resolve_all_packages(
    manifest_path: &Path,
    manifest: &RigManifest,
) -> Result<Vec<ResolvedPackage>, String> {
    let project_dir = project_dir_of(manifest_path);
    let mut out = Vec::with_capacity(manifest.packages.len());
    for (name, spec) in &manifest.packages {
        out.push(resolve_package(&project_dir, name, spec)?);
    }
    Ok(out)
}

pub fn write_lockfile(manifest_path: &Path, packages: &[ResolvedPackage]) -> Result<(), String> {
    let lock_path = project_dir_of(manifest_path).join("rig.lock");
    let lock = Lockfile {
        version: 1,
        package: packages
            .iter()
            .map(|p| LockedPackage {
                name: p.manifest.package.name.clone(),
                version: p.manifest.package.version.clone(),
                source: p.source.clone(),
                provides: p.manifest.package.provides.clone(),
                reads: p.manifest.contracts.reads.clone(),
                writes: p.manifest.contracts.writes.clone(),
            })
            .collect(),
    };
    let content =
        toml::to_string_pretty(&lock).map_err(|e| format!("failed to serialize rig.lock: {e}"))?;
    fs::write(&lock_path, content)
        .map_err(|e| format!("failed to write {}: {e}", lock_path.display()))
}

pub fn cmd_init(dir: Option<&Path>) -> Result<(), String> {
    let target = dir.unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(target)
        .map_err(|e| format!("failed to create {}: {e}", target.display()))?;
    let manifest_path = target.join("rig.toml");
    if manifest_path.exists() {
        return Err(format!("{} already exists", manifest_path.display()));
    }

    let name = fs::canonicalize(target)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "rig-project".to_string());

    let manifest = RigManifest {
        project: ProjectMeta {
            name,
            core: "0.1".to_string(),
            addr: "127.0.0.1:7700".to_string(),
        },
        packages: BTreeMap::new(),
        entities: Vec::new(),
    };
    save_rig_manifest(&manifest_path, &manifest)?;
    println!("initialized {}", manifest_path.display());
    Ok(())
}

pub fn cmd_add(manifest_path: &Path, source: &str) -> Result<(), String> {
    let mut manifest = load_rig_manifest(manifest_path)?;
    let project_dir = project_dir_of(manifest_path);
    let (pkg_name, pkg_version, spec) = fetch_package_spec(&project_dir, source)?;

    let mut candidate = manifest.clone();
    candidate.packages.insert(pkg_name.clone(), spec.clone());
    let resolved = resolve_all_packages(manifest_path, &candidate)?;
    let report = crate::check::check_packages(&candidate, &resolved);

    for w in &report.warnings {
        eprintln!("[rig] warning: {w}");
    }
    if !report.errors.is_empty() {
        for e in &report.errors {
            eprintln!("[rig] error: {e}");
        }
        return Err(format!(
            "aborted adding '{pkg_name}' due to {} compatibility error(s)",
            report.errors.len()
        ));
    }

    manifest = candidate;
    save_rig_manifest(manifest_path, &manifest)?;
    write_lockfile(manifest_path, &resolved)?;
    println!("added {pkg_name} v{pkg_version}");
    Ok(())
}

fn fetch_package_spec(
    project_dir: &Path,
    source: &str,
) -> Result<(String, String, PackageSpec), String> {
    if let Some(raw_path) = source.strip_prefix("path:") {
        let p = Path::new(raw_path);
        let (dir, stored_path) = if p.is_absolute() {
            (p.to_path_buf(), raw_path.to_string())
        } else if project_dir.join(p).join("pkg.toml").exists() {
            (project_dir.join(p), raw_path.to_string())
        } else {
            let cwd_dir = std::env::current_dir()
                .map_err(|e| format!("failed to get cwd: {e}"))?
                .join(p);
            let abs = fs::canonicalize(&cwd_dir).unwrap_or(cwd_dir);
            let stored = abs.to_string_lossy().into_owned();
            (abs, stored)
        };
        let pkg = load_pkg_manifest(&dir)?;
        return Ok((
            pkg.package.name,
            pkg.package.version,
            PackageSpec::Path { path: stored_path },
        ));
    }

    if let Some(raw_git) = source.strip_prefix("git:") {
        let (git_url, git_ref) = match raw_git.rsplit_once('#') {
            Some((u, r)) if !r.is_empty() => (u.to_string(), Some(r.to_string())),
            _ => (raw_git.to_string(), None),
        };

        let rig_dir = project_dir.join(".rig");
        let pkgs_dir = rig_dir.join("packages");
        fs::create_dir_all(&pkgs_dir)
            .map_err(|e| format!("failed to create {}: {e}", pkgs_dir.display()))?;
        let tmp_dir = rig_dir.join(format!("tmp-clone-{}", std::process::id()));
        if tmp_dir.exists() {
            let _ = fs::remove_dir_all(&tmp_dir);
        }

        let status = Command::new("git")
            .args(["clone", "--quiet", &git_url])
            .arg(&tmp_dir)
            .status()
            .map_err(|e| format!("failed to invoke git clone: {e}"))?;
        if !status.success() {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(format!("git clone failed for '{git_url}'"));
        }

        if let Some(ref r) = git_ref {
            let status = Command::new("git")
                .args(["-C"])
                .arg(&tmp_dir)
                .args(["checkout", "--quiet", r])
                .status()
                .map_err(|e| format!("failed to invoke git checkout: {e}"))?;
            if !status.success() {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err(format!("git checkout '{r}' failed for '{git_url}'"));
            }
        }

        let pkg = match load_pkg_manifest(&tmp_dir) {
            Ok(p) => p,
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err(e);
            }
        };

        let dest = pkgs_dir.join(sanitize_pkg_dir_name(&pkg.package.name));
        if dest.exists() {
            fs::remove_dir_all(&dest)
                .map_err(|e| format!("failed to replace {}: {e}", dest.display()))?;
        }
        fs::rename(&tmp_dir, &dest)
            .map_err(|e| format!("failed to move cloned package to {}: {e}", dest.display()))?;

        return Ok((
            pkg.package.name,
            pkg.package.version,
            PackageSpec::Git {
                git: git_url,
                git_ref,
            },
        ));
    }

    if let Ok(reg_path) = std::env::var("RIG_REGISTRY") {
        let raw = fs::read_to_string(&reg_path)
            .map_err(|e| format!("failed to read RIG_REGISTRY '{reg_path}': {e}"))?;
        let idx: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("invalid RIG_REGISTRY JSON '{reg_path}': {e}"))?;
        let entry = idx
            .get(source)
            .or_else(|| idx.get("packages").and_then(|p| p.get(source)))
            .and_then(|v| v.as_str());
        if let Some(resolved_src) = entry {
            return fetch_package_spec(project_dir, resolved_src);
        }
        return Err(format!("package '{source}' not found in RIG_REGISTRY"));
    }

    Err(format!(
        "registry lookup is not configured for '{source}' (use `path:<dir>` or `git:<url>[#ref]`, or set RIG_REGISTRY)"
    ))
}

pub fn cmd_rm(manifest_path: &Path, name: &str) -> Result<(), String> {
    let mut manifest = load_rig_manifest(manifest_path)?;
    if manifest.packages.remove(name).is_none() {
        return Err(format!(
            "package '{name}' is not installed in {}",
            manifest_path.display()
        ));
    }
    let resolved = resolve_all_packages(manifest_path, &manifest)?;
    save_rig_manifest(manifest_path, &manifest)?;
    write_lockfile(manifest_path, &resolved)?;
    println!("removed {name}");
    Ok(())
}

pub fn cmd_ls(manifest_path: &Path) -> Result<(), String> {
    let manifest = load_rig_manifest(manifest_path)?;
    let packages = resolve_all_packages(manifest_path, &manifest)?;
    if packages.is_empty() {
        println!("(no packages installed)");
        return Ok(());
    }
    println!(
        "{:<18} {:<10} {:<26} {:<32} {}",
        "NAME", "VERSION", "PROVIDES", "READS", "WRITES"
    );
    for pkg in packages {
        let provides = join_or_dash(&pkg.manifest.package.provides);
        let reads = join_or_dash(&pkg.manifest.contracts.reads);
        let writes = join_or_dash(&pkg.manifest.contracts.writes);
        println!(
            "{:<18} {:<10} {:<26} {:<32} {}",
            pkg.manifest.package.name, pkg.manifest.package.version, provides, reads, writes
        );
    }
    Ok(())
}

fn join_or_dash(items: &[String]) -> String {
    if items.is_empty() {
        "-".to_string()
    } else {
        items.join(",")
    }
}

pub fn cmd_check(manifest_path: &Path) -> Result<(), String> {
    let manifest = load_rig_manifest(manifest_path)?;
    let packages = resolve_all_packages(manifest_path, &manifest)?;
    let report = crate::check::check_packages(&manifest, &packages);

    for w in &report.warnings {
        eprintln!("[rig] warning: {w}");
    }
    if !report.errors.is_empty() {
        for e in &report.errors {
            eprintln!("[rig] error: {e}");
        }
        return Err(format!(
            "rig check failed with {} error(s)",
            report.errors.len()
        ));
    }

    println!(
        "rig check passed ({} package(s), {} warning(s))",
        packages.len(),
        report.warnings.len()
    );
    Ok(())
}
