mod check;
mod client;
mod pkg;
mod runner;

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(name = "rig", version, about = "rig microkernel game engine CLI")]
struct Cli {
    #[arg(long, global = true, default_value = "rig.toml")]
    manifest: PathBuf,

    #[arg(long, global = true)]
    addr: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Initialize a new empty rig project
    Init { dir: Option<PathBuf> },
    /// Add a package (path:<dir>, git:<url>[#ref], or registry name)
    Add { source: String },
    /// Remove an installed package
    Rm { name: String },
    /// List installed packages, capabilities, and contracts
    Ls,
    /// Verify capabilities, contract wiring, and runtime executables
    Check,
    /// Start rig-core, seed entities, and run all installed packages
    Up,
    /// Print live world state JSON from running rig-core
    Inspect,
    /// Update a component on a live entity
    Set {
        entity: String,
        component: String,
        json: String,
    },
    /// Emit a transient event onto the live bus
    Emit { topic: String, json: String },
}

fn resolve_live_addr(addr_flag: Option<&str>, manifest_path: &Path) -> String {
    if let Some(a) = addr_flag {
        return a.to_string();
    }
    if let Ok(env_addr) = std::env::var("RIG_ADDR") {
        if !env_addr.trim().is_empty() {
            return env_addr;
        }
    }
    if manifest_path.exists() {
        if let Ok(m) = pkg::load_rig_manifest(manifest_path) {
            return m.project.addr;
        }
    }
    "127.0.0.1:7700".to_string()
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.command {
        Command::Init { dir } => pkg::cmd_init(dir.as_deref()),
        Command::Add { source } => pkg::cmd_add(&cli.manifest, &source),
        Command::Rm { name } => pkg::cmd_rm(&cli.manifest, &name),
        Command::Ls => pkg::cmd_ls(&cli.manifest),
        Command::Check => pkg::cmd_check(&cli.manifest),
        Command::Up => runner::cmd_up(&cli.manifest, cli.addr.as_deref()).await,
        Command::Inspect => {
            let addr = resolve_live_addr(cli.addr.as_deref(), &cli.manifest);
            client::cmd_inspect(&addr).await
        }
        Command::Set {
            entity,
            component,
            json,
        } => {
            let addr = resolve_live_addr(cli.addr.as_deref(), &cli.manifest);
            client::cmd_set(&addr, &entity, &component, &json).await
        }
        Command::Emit { topic, json } => {
            let addr = resolve_live_addr(cli.addr.as_deref(), &cli.manifest);
            client::cmd_emit(&addr, &topic, &json).await
        }
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
