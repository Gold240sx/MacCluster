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
| `crates/sync` | Content-addressed project sync |
| `crates/agent` | `mc-agent`, the worker that runs jobs |
| `cli/mc` | `mc`, the command-line client |
| `apps/studio` | SwiftUI app (later milestone) |

## Roadmap

1. **Repo setup** ✓
2. **Foundation** ✓ discovery, pairing, encrypted transport, `mc run` with streamed logs
3. **Offload dev work:** `mc dev` syncs a project, runs its dev server on the worker and forwards ports ([docs/mc-dev.md](docs/mc-dev.md)); `mc ui` dashboard; keeping the laptop out of swap with `mc shims`, Move to iMac and `mc guard` ([docs/prevent-swap.md](docs/prevent-swap.md))
4. **Smart scheduling:** profiling, adaptive concurrency, automatic machine choice

## Try it

See [docs/try-foundation.md](docs/try-foundation.md) to run a command on
one Mac from another.

## How trust works

Each Mac has a self-signed certificate. Connections use mutual TLS 1.3
(with post-quantum key exchange). Pairing proves a 6-digit code shown on
the worker without sending it: the client sends an HMAC of both
certificate fingerprints keyed by the code, so a machine in the middle
cannot reuse it. After pairing, each side pins the other's fingerprint.
Three wrong codes replace the code.

## Build

```sh
cargo build --release
cargo test --workspace
```
