#!/bin/sh
# Build and install MacCluster on this Mac.
#   scripts/install.sh          install the mc client
#   scripts/install.sh worker   also install mc-agent and allow it through the firewall
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1; then
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
command -v cargo >/dev/null 2>&1 || {
  echo "Rust isn't installed. See 'Prerequisites' in docs/try-foundation.md." >&2
  exit 1
}

cargo install --quiet --path cli/mc
echo "Installed mc -> $HOME/.cargo/bin/mc"

if [ "${1:-}" = "worker" ]; then
  cargo install --quiet --path crates/agent
  AGENT="$HOME/.cargo/bin/mc-agent"
  # A stable ad-hoc signature lets the firewall remember its decision.
  codesign -s - -f "$AGENT" >/dev/null 2>&1
  FW=/usr/libexec/ApplicationFirewall/socketfilterfw
  echo "Allowing mc-agent through the macOS firewall (asks for your password)..."
  sudo "$FW" --add "$AGENT" >/dev/null
  sudo "$FW" --unblockapp "$AGENT" >/dev/null
  if "$FW" --getblockall | grep -q ENABLED; then
    echo "Warning: 'Block all incoming connections' is on; turn it off in System Settings > Network > Firewall > Options." >&2
  fi
  echo "Installed mc-agent -> $AGENT. Start it with: mc-agent"
fi
