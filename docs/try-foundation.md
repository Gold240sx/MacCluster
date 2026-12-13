# Try the Foundation release on two Macs

This walks through running a command on the iMac from the MacBook Pro.

## 0. Prerequisites (do this on both Macs)

MacCluster is built from source for now, so each Mac needs Apple's command
line tools and Rust.

```sh
# Apple's compiler and git. If it says they're already installed, that's fine.
xcode-select --install

# Rust (choose the default install when asked)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Load Rust into this terminal (or just open a new terminal window)
source "$HOME/.cargo/env"

# Check it worked
cargo --version
```

If you see `zsh: command not found: cargo`, Rust is either not installed
yet or this terminal was opened before installing it: run the
`source "$HOME/.cargo/env"` line or open a new terminal.

## 1. Connect the Macs (optional but recommended)

Plug a Thunderbolt cable between the two Macs. Each Mac gets a
**Thunderbolt Bridge** network (System Settings → Network) with a
self-assigned `169.254.x.x` address. MacCluster prefers that link over
Wi-Fi automatically. Without the cable everything still works over your
normal network, just slower.

## 2. Build on both Macs

On each Mac:

```sh
git clone -b foundation https://github.com/Gold240sx/maccluster.git
cd maccluster    # already cloned? run: git checkout foundation && git pull
cargo build --release
```

The first build downloads dependencies and takes a few minutes, longer on
the iMac. To be able to type `mc` and `mc-agent` from anywhere, install them:

```sh
cargo install --path cli/mc
cargo install --path crates/agent
```

(Re-run those two lines after each `git pull`. Without installing, use
`./target/release/mc` and `./target/release/mc-agent` from this folder.)

## 3. Start the agent on the iMac

```sh
mc-agent
```

It prints its name, memory and a 6-digit **pairing code**. Allow incoming
connections if macOS asks. Leave it running.

## 4. Find, pair and run from the MacBook

```sh
mc machines          # should list the iMac
mc pair <iMac name>  # type the code the agent shows
mc run -- uname -a   # runs on the iMac
```

If macOS asks whether Terminal (or Cursor) may find devices on your local
network, allow it. If `mc` times out but `nc -vz <address> 7420` connects,
that permission is off: turn your terminal app on in System Settings →
Privacy & Security → Local Network, then open a new terminal window. On the
iMac, allow incoming connections for `mc-agent` if the firewall asks.

More to try:

```sh
mc run --cwd /tmp -- sh -c 'echo hello from $(hostname); sysctl -n hw.memsize'
mc run -- sleep 60      # then press Ctrl-C: the job stops on the iMac
```

## If pairing fails with "Broken pipe" or times out

That means the macOS firewall on the worker is cutting connections to
`mc-agent`. Allow it on the worker (the iMac):

```sh
cargo install --path crates/agent        # puts mc-agent at ~/.cargo/bin/mc-agent
codesign -s - -f ~/.cargo/bin/mc-agent   # give it a stable identity the firewall can remember
FW=/usr/libexec/ApplicationFirewall/socketfilterfw
sudo $FW --add ~/.cargo/bin/mc-agent
sudo $FW --unblockapp ~/.cargo/bin/mc-agent
$FW --getblockall                        # must say "DISABLED"
mc-agent
```

Repeat the `codesign` and `sudo` lines after reinstalling `mc-agent`.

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
