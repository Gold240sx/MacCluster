use clap::{Parser, Subcommand};

/// MacCluster: run work on the other Macs you own.
#[derive(Parser)]
#[command(name = "mc", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List MacCluster agents on the local network.
    Machines,
    /// Pair with an agent using the code it displays.
    Pair { machine: String },
    /// Run a command on another Mac and stream its output.
    Run {
        #[arg(long)]
        on: Option<String>,
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let name = match cli.command {
        Command::Machines => "machines",
        Command::Pair { .. } => "pair",
        Command::Run { .. } => "run",
    };
    anyhow::bail!("`mc {name}` lands in the Foundation milestone")
}
