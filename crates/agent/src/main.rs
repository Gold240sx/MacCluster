use clap::Parser;

/// MacCluster worker agent: runs jobs sent from other paired Macs.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// TCP port to listen on.
    #[arg(long, default_value_t = mc_core::DEFAULT_AGENT_PORT)]
    port: u16,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let args = Args::parse();
    tracing::info!(port = args.port, arch = ?mc_core::Arch::current(), "mc-agent starting");
    anyhow::bail!("job execution lands in the Foundation milestone")
}
