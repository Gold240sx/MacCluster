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
  echo "Installed mc-agent -> $AGENT"

  # Xcode check: test runs from other Macs need full Xcode selected, not
  # just the Command Line Tools.
  DEV_DIR=$(xcode-select -p 2>/dev/null || true)
  if [ -d /Applications/Xcode.app ]; then
    case "$DEV_DIR" in
      *CommandLineTools*)
        echo "Note: Xcode is installed but the Command Line Tools are selected, so xcodebuild tests can't run here. Fix with:" >&2
        echo "  sudo xcode-select -s /Applications/Xcode.app/Contents/Developer && sudo xcodebuild -runFirstLaunch" >&2
        ;;
    esac
  else
    echo "Note: Xcode isn't installed here, so Xcode test runs will fail on this worker (dev servers and Node work fine)." >&2
  fi

  # Run the agent as a login service, so updates restart it and nobody has
  # to keep a terminal open. MC_NO_SERVICE=1 skips this (run mc-agent by hand).
  if [ "${MC_NO_SERVICE:-}" != "1" ]; then
    LABEL=com.maccluster.agent
    PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
    LOGDIR="$HOME/Library/Application Support/MacCluster/logs"
    mkdir -p "$HOME/Library/LaunchAgents" "$LOGDIR"
    UIDN=$(id -u)
    launchctl bootout "gui/$UIDN/$LABEL" >/dev/null 2>&1 || true
    # Stop any copy started by hand in a terminal.
    pkill -x mc-agent >/dev/null 2>&1 || true
    sleep 1
    xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }
    cat > "$PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key><array><string>$(xml "$AGENT")</string></array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>$(xml "$PATH")</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>$(xml "$LOGDIR/agent.log")</string>
  <key>StandardErrorPath</key><string>$(xml "$LOGDIR/agent.log")</string>
</dict>
</plist>
PLIST
    : > "$LOGDIR/agent.log"
    launchctl bootstrap "gui/$UIDN" "$PLIST"
    sleep 2
    echo "mc-agent is running in the background and starts at login."
    grep -m1 "pairing code" "$LOGDIR/agent.log" || true
    echo "Log: $LOGDIR/agent.log   Stop: launchctl bootout gui/$UIDN/$LABEL"
  else
    echo "Start it with: mc-agent"
  fi
fi
