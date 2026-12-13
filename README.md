# MacCluster

Make every Mac count. MacCluster pools the memory and CPU of the Macs you
already own over your local network, so a memory-starved laptop can hand
heavy work (test suites, builds, dependency installs) to an idle desktop.

## Layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | Wire messages between `mc`, agents and the scheduler |
| `crates/core` | Shared domain types |
| `crates/transport` | Framed, encrypted connections |
| `crates/discovery` | Bonjour discovery of agents |
| `crates/security` | Machine identity and pairing |
| `crates/agent` | `mc-agent`, the worker that runs jobs |
| `cli/mc` | `mc`, the command-line client |
| `apps/studio` | SwiftUI app (later milestone) |

## Roadmap

1. **Repo setup** (this commit)
2. **Foundation:** discovery, pairing, encrypted transport, `mc run` with streamed logs
3. **Real test runs:** incremental project sync, per-worker Node, Jest/Vitest
4. **Smart scheduling:** profiling, adaptive concurrency, automatic machine choice

## Build

```sh
cargo build --release
cargo test --workspace
```
