# Try the Foundation release on two Macs

This walks through running a command on the iMac from the MacBook Pro.

## 1. Connect the Macs (optional but recommended)

Plug a Thunderbolt cable between the two Macs. Each Mac gets a
**Thunderbolt Bridge** network (System Settings → Network) with a
self-assigned `169.254.x.x` address. MacCluster prefers that link over
Wi-Fi automatically. Without the cable everything still works over your
normal network, just slower.

## 2. Build on both Macs

Install Rust once per Mac if needed:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then on each Mac:

```sh
git clone https://github.com/Gold240sx/maccluster.git
cd maccluster
cargo build --release
```

The binaries are `target/release/mc-agent` and `target/release/mc`.

## 3. Start the agent on the iMac

```sh
./target/release/mc-agent
```

It prints its name, memory and a 6-digit **pairing code**. Allow incoming
connections if macOS asks. Leave it running.

## 4. Find, pair and run from the MacBook

```sh
./target/release/mc machines          # should list the iMac
./target/release/mc pair <iMac name>  # type the code the agent shows
./target/release/mc run -- uname -a   # runs on the iMac
```

If macOS asks whether Terminal (or Cursor) may find devices on your local
network, allow it; Bonjour discovery needs that.

More to try:

```sh
mc run --cwd /tmp -- sh -c 'echo hello from $(hostname); sysctl -n hw.memsize'
mc run -- sleep 60      # then press Ctrl-C: the job stops on the iMac
```

## Where things live

`~/Library/Application Support/MacCluster/` holds this Mac's identity
certificate and `trust.json` (which Macs it trusts). Delete `trust.json`
to forget all pairings.

## Known limits of this release

- Jobs run as the user who started `mc-agent`, with full access to that
  account. Only pair Macs you own. A dedicated worker account comes later.
- No project sync yet: `--cwd` must be a folder that already exists on the
  worker. Sync arrives in the next milestone.
- The agent runs in a terminal; a login service and installer come later.
