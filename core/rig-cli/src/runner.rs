use crate::check::check_packages;
use crate::client::seed_entities;
use crate::pkg::{load_rig_manifest, resolve_all_packages};
use rig_proto::addr::normalize_tcp_addr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

#[cfg(unix)]
mod sys {
    extern "C" {
        pub fn kill(pid: i32, sig: i32) -> i32;
    }

    pub const SIGTERM: i32 = 15;
    pub const SIGKILL: i32 = 9;

    pub fn signal_process_group(pgid: i32, sig: i32) {
        if pgid > 0 {
            unsafe {
                kill(-pgid, sig);
            }
        }
    }
}

fn find_rig_core_bin() -> PathBuf {
    if let Some(val) = std::env::var_os("RIG_CORE_BIN") {
        if !val.is_empty() {
            return PathBuf::from(val);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("rig-core");
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from("rig-core")
}

fn spawn_log_forwarder<R: AsyncRead + Unpin + Send + 'static>(prefix: String, reader: R) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            eprintln!("[{prefix}] {line}");
        }
    });
}

async fn wait_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm =
            signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub async fn cmd_up(manifest_path: &Path, addr_override: Option<&str>) -> Result<(), String> {
    let manifest = load_rig_manifest(manifest_path)?;
    let packages = resolve_all_packages(manifest_path, &manifest)?;
    let report = check_packages(&manifest, &packages);

    for w in &report.warnings {
        eprintln!("[rig] warning: {w}");
    }
    if !report.errors.is_empty() {
        for e in &report.errors {
            eprintln!("[rig] error: {e}");
        }
        return Err(format!(
            "cannot start `rig up`: {} compatibility error(s)",
            report.errors.len()
        ));
    }

    let raw_addr = addr_override
        .map(str::to_string)
        .or_else(|| std::env::var("RIG_ADDR").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| manifest.project.addr.clone());
    let tcp_addr = normalize_tcp_addr(&raw_addr)?;

    let core_bin = find_rig_core_bin();
    let mut core_cmd = Command::new(&core_bin);
    core_cmd
        .arg("--addr")
        .arg(&tcp_addr)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);

    let mut core_child = core_cmd.spawn().map_err(|e| {
        format!(
            "failed to spawn rig-core ({}): {e}",
            core_bin.display()
        )
    })?;
    let core_pgid = core_child
        .id()
        .ok_or_else(|| "rig-core exited before pid was captured".to_string())?
        as i32;

    if let Some(core_stderr) = core_child.stderr.take() {
        spawn_log_forwarder("rig-core".to_string(), core_stderr);
    }

    let core_stdout = core_child
        .stdout
        .take()
        .ok_or_else(|| "failed to capture rig-core stdout".to_string())?;
    let mut stdout_reader = BufReader::new(core_stdout);

    let actual_addr = tokio::time::timeout(Duration::from_secs(5), async {
        let mut line = String::new();
        loop {
            line.clear();
            let n = stdout_reader
                .read_line(&mut line)
                .await
                .map_err(|e| format!("failed reading rig-core stdout: {e}"))?;
            if n == 0 {
                return Err("rig-core exited before reporting readiness".to_string());
            }
            let trimmed = line.trim();
            if let Some(addr) = trimmed.strip_prefix("RIG_READY ") {
                return Ok(addr.trim().to_string());
            }
            if !trimmed.is_empty() {
                eprintln!("[rig-core] {trimmed}");
            }
        }
    })
    .await
    .map_err(|_| {
        sys::signal_process_group(core_pgid, sys::SIGKILL);
        "timed out waiting for rig-core readiness".to_string()
    })?;

    let actual_addr = match actual_addr {
        Ok(addr) => addr,
        Err(e) => {
            sys::signal_process_group(core_pgid, sys::SIGKILL);
            let _ = core_child.wait().await;
            return Err(e);
        }
    };

    // Keep draining rig-core stdout so the pipe never fills.
    spawn_log_forwarder("rig-core".to_string(), stdout_reader.into_inner());

    let (core_exit_tx, mut core_exit_rx) = oneshot::channel();
    tokio::spawn(async move {
        let res = core_child.wait().await;
        let _ = core_exit_tx.send(res);
    });

    if let Err(e) = seed_entities(&actual_addr, &manifest.entities).await {
        sys::signal_process_group(core_pgid, sys::SIGTERM);
        let _ = tokio::time::timeout(Duration::from_millis(500), &mut core_exit_rx).await;
        sys::signal_process_group(core_pgid, sys::SIGKILL);
        return Err(format!("failed to seed initial entities: {e}"));
    }

    eprintln!(
        "[rig] core ready at tcp://{actual_addr}; seeded {} entity(ies)",
        manifest.entities.len()
    );

    let (mod_exit_tx, mut mod_exit_rx) =
        mpsc::unbounded_channel::<(String, std::io::Result<std::process::ExitStatus>)>();
    let mut active_pgids: HashMap<String, i32> = HashMap::new();

    for pkg in &packages {
        let bin = &pkg.manifest.runtime.cmd[0];
        let args = &pkg.manifest.runtime.cmd[1..];
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&pkg.dir)
            .env("RIG_ADDR", &actual_addr)
            .env("RIG_MODULE", &pkg.manifest.package.name)
            .env("PYTHONUNBUFFERED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);

        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(pid) = child.id() {
                    active_pgids.insert(pkg.name.clone(), pid as i32);
                }
                if let Some(out) = child.stdout.take() {
                    spawn_log_forwarder(pkg.name.clone(), out);
                }
                if let Some(err) = child.stderr.take() {
                    spawn_log_forwarder(pkg.name.clone(), err);
                }
                let mod_name = pkg.name.clone();
                let tx = mod_exit_tx.clone();
                tokio::spawn(async move {
                    let status = child.wait().await;
                    let _ = tx.send((mod_name, status));
                });
                eprintln!("[rig] started module '{}'", pkg.name);
            }
            Err(e) => {
                eprintln!(
                    "[rig] failed to start module '{}': {e}; rig-core continues running",
                    pkg.name
                );
            }
        }
    }
    drop(mod_exit_tx);

    let shutdown_fut = wait_shutdown_signal();
    tokio::pin!(shutdown_fut);
    let mut core_exited = false;

    loop {
        tokio::select! {
            _ = &mut shutdown_fut => {
                eprintln!("[rig] shutting down...");
                break;
            }
            res = &mut core_exit_rx => {
                let status_desc = match res {
                    Ok(Ok(s)) => s.to_string(),
                    Ok(Err(e)) => format!("wait error: {e}"),
                    Err(_) => "unknown".to_string(),
                };
                eprintln!("[rig] rig-core exited unexpectedly ({status_desc}); shutting down modules");
                core_exited = true;
                break;
            }
            msg = mod_exit_rx.recv() => {
                match msg {
                    Some((mod_name, status_res)) => {
                        active_pgids.remove(&mod_name);
                        match status_res {
                            Ok(s) => eprintln!(
                                "[rig] module '{mod_name}' exited ({s}); rig-core continues running"
                            ),
                            Err(e) => eprintln!(
                                "[rig] module '{mod_name}' wait error: {e}; rig-core continues running"
                            ),
                        }
                    }
                    None => {
                        // All started modules exited; keep rig-core alive until signal.
                        tokio::select! {
                            _ = &mut shutdown_fut => {
                                eprintln!("[rig] shutting down...");
                            }
                            res = &mut core_exit_rx => {
                                let status_desc = match res {
                                    Ok(Ok(s)) => s.to_string(),
                                    Ok(Err(e)) => format!("wait error: {e}"),
                                    Err(_) => "unknown".to_string(),
                                };
                                eprintln!("[rig] rig-core exited ({status_desc})");
                                core_exited = true;
                            }
                        }
                        break;
                    }
                }
            }
        }
    }

    // Gracefully terminate all active module process groups, then force-kill leftovers.
    for &pgid in active_pgids.values() {
        sys::signal_process_group(pgid, sys::SIGTERM);
    }
    if !active_pgids.is_empty() {
        let deadline = tokio::time::sleep(Duration::from_millis(800));
        tokio::pin!(deadline);
        loop {
            if active_pgids.is_empty() {
                break;
            }
            tokio::select! {
                _ = &mut deadline => break,
                msg = mod_exit_rx.recv() => {
                    match msg {
                        Some((mod_name, _)) => {
                            active_pgids.remove(&mod_name);
                        }
                        None => break,
                    }
                }
            }
        }
        for &pgid in active_pgids.values() {
            sys::signal_process_group(pgid, sys::SIGKILL);
        }
    }

    if !core_exited {
        sys::signal_process_group(core_pgid, sys::SIGTERM);
        if tokio::time::timeout(Duration::from_millis(800), &mut core_exit_rx)
            .await
            .is_err()
        {
            sys::signal_process_group(core_pgid, sys::SIGKILL);
            let _ = tokio::time::timeout(Duration::from_millis(300), &mut core_exit_rx).await;
        }
    }

    Ok(())
}
