use clap::Parser;
use rig_core::serve;
use rig_proto::addr::normalize_tcp_addr;
use std::io::{self, Write};
use tokio::net::TcpListener;

#[derive(Parser, Debug)]
#[command(name = "rig-core", version, about = "rig microkernel state bus daemon")]
struct Args {
    #[arg(long, env = "RIG_ADDR", default_value = "127.0.0.1:7700")]
    addr: String,
}

async fn shutdown_signal() {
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let tcp_addr = normalize_tcp_addr(&args.addr)?;
    let listener = TcpListener::bind(&tcp_addr).await?;
    let local_addr = listener.local_addr()?;

    let mut stdout = io::stdout().lock();
    writeln!(stdout, "RIG_READY {local_addr}")?;
    stdout.flush()?;
    drop(stdout);

    eprintln!("[rig-core] listening on tcp://{local_addr}");
    serve(listener, shutdown_signal()).await?;
    eprintln!("[rig-core] shutting down");
    Ok(())
}
