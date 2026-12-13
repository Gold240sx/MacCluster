use anyhow::Context;
use clap::Parser;
use mc_agent::Agent;
use std::path::PathBuf;
use std::sync::Arc;

/// MacCluster worker agent: runs jobs sent from other paired Macs.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// TCP port to listen on.
    #[arg(long, default_value_t = mc_core::DEFAULT_AGENT_PORT)]
    port: u16,
    /// Name shown to other Macs (defaults to this Mac's host name).
    #[arg(long)]
    name: Option<String>,
    /// Where identity and trust are stored (or set MACCLUSTER_HOME).
    #[arg(long)]
    home: Option<PathBuf>,
    /// Don't advertise over Bonjour.
    #[arg(long)]
    no_discovery: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    let home = args.home.unwrap_or_else(mc_security::default_home);
    let identity = mc_security::Identity::load_or_create(&home)?;
    let name = args.name.unwrap_or_else(mc_core::local_name);
    let machine = mc_core::local_machine(&name);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", args.port))
        .await
        .with_context(|| format!("listening on port {}", args.port))?;
    let _ad = if args.no_discovery {
        None
    } else {
        Some(mc_discovery::advertise(
            &machine,
            args.port,
            &identity.fingerprint,
        )?)
    };
    println!(
        "mc-agent: {} ({:?}, {} cores, {}) listening on port {}",
        machine.name,
        machine.arch,
        machine.cpu_cores,
        mc_core::format_gb(machine.memory_bytes),
        args.port
    );
    println!("fingerprint: {}", mc_security::short(&identity.fingerprint));
    let agent = Agent::new(
        identity,
        machine,
        home,
        Box::new(|code| {
            println!("pairing code: {code}  (enter this in `mc pair` on the other Mac)")
        }),
    )?;
    Arc::new(agent).serve(listener).await
}
