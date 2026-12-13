use anyhow::{anyhow, bail, Context, Result};
mod auto;
mod clean;
mod dev;
mod guard;
mod policy;
mod procs;
mod ui;
mod wear;

use clap::{Parser, Subcommand};
use mc_protocol::{Message, RunRequest, Stream};
use mc_security::{Identity, Peer, TrustStore};
use mc_transport::session::Session;
use mc_transport::{read_message, write_message};
use std::io::Write;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

/// MacCluster: run work on the other Macs you own.
#[derive(Parser)]
#[command(name = "mc", version)]
struct Cli {
    /// Where identity and trust are stored (or set MACCLUSTER_HOME).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List MacCluster agents on the local network.
    Machines {
        /// Seconds to listen for agents.
        #[arg(long, default_value_t = 2)]
        wait: u64,
        /// Print JSON for apps (MacCluster Studio).
        #[arg(long)]
        json: bool,
    },
    /// Paired workers and what's installed on this Mac.
    Status {
        /// Print JSON for apps (MacCluster Studio).
        #[arg(long)]
        json: bool,
    },
    /// Pair with an agent using the code it displays.
    Pair {
        /// Agent name from `mc machines`, or host[:port].
        machine: String,
        /// The pairing code shown by the agent (prompted for if omitted).
        #[arg(long)]
        code: Option<String>,
    },
    /// Run a command on another Mac and stream its output.
    Run {
        /// Which paired Mac to use. Optional if only one is paired.
        #[arg(long)]
        on: Option<String>,
        /// Working directory on the worker (defaults to its home folder).
        #[arg(long)]
        cwd: Option<String>,
        /// Environment variables for the job, as KEY=VALUE.
        #[arg(long = "env", value_name = "KEY=VALUE")]
        env: Vec<String>,
        #[arg(trailing_var_arg = true, required = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Sync this project to another Mac, run a dev server or other long job
    /// there, keep syncing your edits, and forward its ports to this Mac.
    Dev(dev::DevArgs),
    /// Live dashboard: how much of this Mac's memory load the worker carries.
    Ui(ui::UiArgs),
    /// Run a package-manager command, on the worker if it's a dev server,
    /// test run or build (used by the shims; `MC_LOCAL=1` forces local).
    #[command(hide = true)]
    Auto {
        tool: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Watch memory and move dev servers/tests to the worker before this Mac swaps.
    Guard(guard::GuardArgs),
    /// Resume a process that mc guard paused (no PID: list them).
    Resume {
        pid: Option<u32>,
        /// Resume everything mc guard paused.
        #[arg(long)]
        all: bool,
    },
    /// Show or set how mc guard treats an app near the swap limit:
    /// ask (default), always (pause without asking) or never.
    PausePolicy {
        /// App or process name, as mc ui shows it (no name: list).
        name: Option<String>,
        /// ask, always or never.
        policy: Option<policy::Policy>,
        #[arg(long)]
        json: bool,
    },
    /// Answer guard's open "pause this app?" question:
    /// once, always, never or skip (no answer: show it).
    PauseAnswer {
        choice: Option<policy::Choice>,
        #[arg(long)]
        json: bool,
    },
    /// Find and delete node_modules folders (never the pnpm store).
    Clean(clean::CleanArgs),
    /// Make `pnpm dev`, `npm test`, `yarn build`... run on the worker automatically.
    Shims {
        #[command(subcommand)]
        action: ShimAction,
    },
}

#[derive(Subcommand)]
enum ShimAction {
    /// Install the pnpm/npm/yarn/bun shims and put them first on PATH.
    Install,
    /// Remove the shims and the PATH change.
    Uninstall,
}

#[tokio::main]
async fn main() {
    match real_main().await {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("mc: {e:#}");
            std::process::exit(1);
        }
    }
}

async fn real_main() -> Result<i32> {
    let cli = Cli::parse();
    let home = cli.home.unwrap_or_else(mc_security::default_home);
    match cli.command {
        Command::Machines { wait, json } => machines(&home, wait, json).await,
        Command::Status { json } => status(&home, json),
        Command::Clean(args) => clean::clean(args),
        Command::Pair { machine, code } => pair(&home, &machine, code).await,
        Command::Dev(args) => dev::dev(&home, args).await,
        Command::Ui(args) => ui::ui(&home, args).await,
        Command::Guard(args) => guard::guard(&home, args).await,
        Command::PausePolicy {
            name,
            policy: p,
            json,
        } => {
            if let (Some(name), Some(p)) = (&name, p) {
                policy::set(&policy::key_for(name), p)?;
            }
            let all = policy::all();
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else if let Some(name) = name {
                let key = policy::key_for(&name);
                println!("{key}: {}", policy::describe(policy::get(&key)));
            } else if all.is_empty() {
                println!("Every app is on \"ask\" (the default).");
            } else {
                for (k, v) in &all {
                    println!("{k}: {}", policy::describe(*v));
                }
            }
            Ok(0)
        }
        Command::PauseAnswer { choice, json } => {
            let Some(req) = policy::pending() else {
                if json {
                    println!("null");
                } else {
                    println!("No question is open.");
                }
                return Ok(0);
            };
            match choice {
                Some(c) => println!("{}", policy::answer(&req.id, c)?),
                None if json => println!("{}", serde_json::to_string_pretty(&req)?),
                None => println!(
                    "Pause {} ({}, {})? Answer: mc pause-answer once|always|never|skip",
                    req.name,
                    mc_core::format_gb(req.memory),
                    req.reason
                ),
            }
            Ok(0)
        }
        Command::Resume { pid, all } => {
            let list = procs::paused_list();
            let targets: Vec<u32> = match (pid, all) {
                (Some(p), _) => vec![p],
                (None, true) => list.iter().map(|p| p.pid).collect(),
                (None, false) => {
                    if list.is_empty() {
                        println!("Nothing is paused.");
                    }
                    for p in &list {
                        println!(
                            "{:>7}  {}  ({})  resume with: mc resume {}",
                            p.pid,
                            p.name,
                            mc_core::format_gb(p.memory),
                            p.pid
                        );
                    }
                    return Ok(0);
                }
            };
            for p in targets {
                println!("Resumed {}", procs::resume(p)?);
            }
            Ok(0)
        }
        Command::Auto { tool, args } => auto::auto(&home, tool, args).await,
        Command::Shims {
            action: ShimAction::Install,
        } => auto::shims_install(),
        Command::Shims {
            action: ShimAction::Uninstall,
        } => auto::shims_uninstall(),
        Command::Run {
            on,
            cwd,
            env,
            command,
        } => run(&home, on, cwd, env, command).await,
    }
}

async fn machines(home: &std::path::Path, wait: u64, json: bool) -> Result<i32> {
    let trust = TrustStore::load(home)?;
    let found =
        tokio::task::spawn_blocking(move || mc_discovery::browse(Duration::from_secs(wait), None))
            .await??;
    if json {
        let v: Vec<_> = found
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "fingerprint": f.fingerprint,
                    "arch": f.arch,
                    "memory_bytes": f.memory_bytes,
                    "addrs": f.addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
                    "paired": f.fingerprint.as_deref().and_then(|fp| trust.worker_by_fp(fp)).is_some(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if found.is_empty() {
        println!("No MacCluster agents found. Is `mc-agent` running on the other Mac, on the same network?");
        return Ok(0);
    }
    println!(
        "{:<24} {:<8} {:>8}  {:<8} ADDRESS",
        "NAME", "ARCH", "MEMORY", "PAIRED"
    );
    for f in found {
        let paired = f
            .fingerprint
            .as_deref()
            .and_then(|fp| trust.worker_by_fp(fp))
            .is_some();
        println!(
            "{:<24} {:<8} {:>8}  {:<8} {}",
            f.name,
            f.arch.unwrap_or_default(),
            f.memory_bytes.map(mc_core::format_gb).unwrap_or_default(),
            if paired { "yes" } else { "no" },
            f.addrs.first().map(|a| a.to_string()).unwrap_or_default()
        );
    }
    Ok(0)
}

/// Paired workers and what's installed on this Mac.
fn status(home: &std::path::Path, json: bool) -> Result<i32> {
    let trust = TrustStore::load(home)?;
    let la = |label: &str| {
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .map(|h| {
                h.join(format!("Library/LaunchAgents/{label}.plist"))
                    .exists()
            })
            .unwrap_or(false)
    };
    let guard = guard::plist_path().map(|p| p.exists()).unwrap_or(false);
    let shims = auto::shims_installed();
    let agent = la("com.maccluster.agent");
    if json {
        let v = serde_json::json!({
            "workers": trust.workers.iter().map(|w| serde_json::json!({
                "name": w.name,
                "fingerprint": w.fingerprint,
                "address": w.address,
            })).collect::<Vec<_>>(),
            "guard_installed": guard,
            "shims_installed": shims,
            "agent_service_installed": agent,
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if trust.workers.is_empty() {
        println!("No paired workers. Run `mc machines`, then `mc pair <name>`.");
    }
    for w in &trust.workers {
        println!(
            "worker {}  {}  {}",
            w.name,
            mc_security::short(&w.fingerprint),
            w.address.as_deref().unwrap_or("-")
        );
    }
    let yn = |b: bool| if b { "yes" } else { "no" };
    println!("guard installed: {}", yn(guard));
    println!("shims installed: {}", yn(shims));
    println!("agent service on this Mac: {}", yn(agent));
    Ok(0)
}

/// Find a Mac on the network and connect to it. A paired Mac's last known
/// address is tried first; Bonjour and plain host names are the fallback.
async fn connect(
    target: &str,
    trust: &TrustStore,
    id: &Identity,
    me: &mc_protocol::MachineInfo,
) -> Result<Session> {
    if let Some(a) = trust
        .worker_by_name(target)
        .and_then(|p| p.address.as_deref())
        .and_then(|a| a.parse::<SocketAddr>().ok())
    {
        if let Ok(s) = Session::open(id, me, &[a]).await {
            return Ok(s);
        }
    }
    let name = target.to_string();
    let found = tokio::task::spawn_blocking(move || {
        mc_discovery::browse(Duration::from_secs(3), Some(&name))
    })
    .await??;
    let mut addrs: Vec<SocketAddr> = found
        .into_iter()
        .find(|f| f.name.eq_ignore_ascii_case(target))
        .map(|f| f.addrs)
        .unwrap_or_default();
    if addrs.is_empty() && !target.contains(':') && !target.contains('.') {
        // macOS resolves `<host>.local` over Bonjour too.
        if let Ok(it) = format!("{target}.local:{}", mc_core::DEFAULT_AGENT_PORT).to_socket_addrs()
        {
            addrs.extend(it);
        }
    }
    if addrs.is_empty() {
        let with_port = if target.contains(':') {
            target.to_string()
        } else {
            format!("{target}:{}", mc_core::DEFAULT_AGENT_PORT)
        };
        if let Ok(it) = with_port.to_socket_addrs() {
            addrs.extend(it);
        }
    }
    if addrs.is_empty() {
        bail!("couldn't find a Mac called {target}. Try `mc machines`, or give its address");
    }
    Session::open(id, me, &addrs).await
}

fn load(home: &std::path::Path) -> Result<(Identity, TrustStore, mc_protocol::MachineInfo)> {
    let id = Identity::load_or_create(home)?;
    let trust = TrustStore::load(home)?;
    Ok((id, trust, mc_core::local_machine(&mc_core::local_name())))
}

async fn pair(home: &std::path::Path, target: &str, code: Option<String>) -> Result<i32> {
    let (id, mut trust, me) = load(home)?;
    let mut s = connect(target, &trust, &id, &me).await?;
    println!(
        "Connected to {} at {} (fingerprint {}).",
        s.server.name,
        s.addr,
        mc_security::short(&s.server_fp)
    );
    let code = match code {
        Some(c) => c,
        None => {
            print!(
                "Enter the pairing code shown by mc-agent on {}: ",
                s.server.name
            );
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            line
        }
    };
    let proof = mc_security::pairing_proof(code.trim(), &id.fingerprint, &s.server_fp);
    write_message(&mut s.stream, &Message::Pair { proof }).await?;
    match read_message(&mut s.stream).await? {
        Some(Message::Paired) => {
            TrustStore::upsert(
                &mut trust.workers,
                Peer {
                    name: s.server.name.clone(),
                    fingerprint: s.server_fp.clone(),
                    address: Some(s.addr.to_string()),
                },
            );
            trust.save(home)?;
            println!(
                "Paired with {}. Try: mc run --on {} -- uname -a",
                s.server.name, s.server.name
            );
            Ok(0)
        }
        Some(Message::Error { message, .. }) => bail!("pairing failed: {message}"),
        other => bail!("unexpected reply: {other:?}"),
    }
}

/// A connection to a paired worker whose identity has been checked.
pub(crate) struct Worker {
    pub session: Session,
    pub target: String,
    pub id: Identity,
    pub me: mc_protocol::MachineInfo,
}

/// Connect to the chosen (or only) paired worker and pin its certificate.
pub(crate) async fn open_paired(home: &std::path::Path, on: Option<String>) -> Result<Worker> {
    let (id, mut trust, me) = load(home)?;
    let target = match on {
        Some(t) => t,
        None => match trust.workers.as_slice() {
            [only] => only.name.clone(),
            [] => bail!("no paired Macs yet. Run `mc machines`, then `mc pair <name>`"),
            _ => bail!("more than one Mac is paired; choose one with --on <name>"),
        },
    };
    let s = connect(&target, &trust, &id, &me).await?;
    // Pin the agent's certificate: refuse to send work to an impostor.
    let Some(peer) = trust.worker_by_fp(&s.server_fp).cloned() else {
        bail!(
            "{} at {} isn't paired with this Mac (or its identity changed). Run `mc pair {}`",
            s.server.name,
            s.addr,
            target
        );
    };
    if peer.address.as_deref() != Some(&s.addr.to_string()) {
        TrustStore::upsert(
            &mut trust.workers,
            Peer {
                address: Some(s.addr.to_string()),
                ..peer
            },
        );
        let _ = trust.save(home);
    }
    Ok(Worker {
        session: s,
        target,
        id,
        me,
    })
}

async fn run(
    home: &std::path::Path,
    on: Option<String>,
    cwd: Option<String>,
    env: Vec<String>,
    command: Vec<String>,
) -> Result<i32> {
    let w = open_paired(home, on).await?;
    let (s, target) = (w.session, w.target);

    let env = env
        .into_iter()
        .map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .ok_or_else(|| anyhow!("--env needs KEY=VALUE, got {kv}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let job_id = uuid::Uuid::new_v4();
    let (program, args) = command.split_first().context("no command given")?;
    let (mut rd, mut wr) = tokio::io::split(s.stream);
    write_message(
        &mut wr,
        &Message::Run(RunRequest {
            job_id,
            workspace: None,
            program: program.clone(),
            args: args.to_vec(),
            cwd,
            env,
        }),
    )
    .await?;

    let (tx, mut inbox) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        loop {
            let m = read_message(&mut rd).await;
            let end = !matches!(m, Ok(Some(_)));
            if tx.send(m).await.is_err() || end {
                break;
            }
        }
    });

    let mut cancelled = false;
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    loop {
        tokio::select! {
            m = inbox.recv() => match m {
                Some(Ok(Some(Message::Output { stream, data, .. }))) => {
                    match stream {
                        Stream::Stdout => { stdout.write_all(data.as_bytes())?; stdout.flush()?; }
                        Stream::Stderr => { stderr.write_all(data.as_bytes())?; stderr.flush()?; }
                    }
                }
                Some(Ok(Some(Message::Exit { code, .. }))) => {
                    return Ok(if cancelled { 130 } else { code.unwrap_or(1) });
                }
                Some(Ok(Some(Message::Error { message, .. }))) => eprintln!("mc: {message}"),
                Some(Ok(Some(_))) => {}
                Some(Ok(None)) | None => bail!("connection to {} closed before the job finished", target),
                Some(Err(e)) => return Err(e),
            },
            _ = tokio::signal::ctrl_c() => {
                if cancelled {
                    return Ok(130);
                }
                cancelled = true;
                eprintln!("\nmc: stopping job on {target} (press Ctrl-C again to leave it running)");
                write_message(&mut wr, &Message::Cancel { job_id }).await?;
            }
        }
    }
}
