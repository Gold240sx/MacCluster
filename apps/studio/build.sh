#!/bin/sh
# Build "MacCluster Studio.app": the SwiftUI app with the Rust `mc` and
# `mc-agent` inside it, universal (Apple silicon + Intel).
#
#   apps/studio/build.sh            build into target/studio/
#   apps/studio/build.sh --install  build, then copy to /Applications
#   apps/studio/build.sh --native   this Mac's architecture only (faster)
#   apps/studio/build.sh --sign "Developer ID Application: ..."
#                                   sign with a real identity (hardened
#                                   runtime + timestamp) instead of ad hoc;
#                                   MC_SIGN_IDENTITY works too
#
# Needs Rust (rustup) and Xcode. Output: target/studio/MacCluster Studio.app
set -eu
cd "$(dirname "$0")"
STUDIO=$(pwd)
ROOT=$(cd ../.. && pwd)
OUT="$ROOT/target/studio"
APP="$OUT/MacCluster Studio.app"

INSTALL=0
NATIVE=0
SIGN_ID="${MC_SIGN_IDENTITY:--}"
while [ $# -gt 0 ]; do
  case "$1" in
    --install) INSTALL=1 ;;
    --native) NATIVE=1 ;;
    --sign) shift; SIGN_ID="${1:?--sign needs an identity}" ;;
    --sign=*) SIGN_ID="${1#--sign=}" ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi
command -v cargo >/dev/null 2>&1 || { echo "Rust isn't installed: https://rustup.rs" >&2; exit 1; }
command -v swift >/dev/null 2>&1 || { echo "Swift isn't available: install Xcode" >&2; exit 1; }

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
BUILD=$(git -C "$ROOT" rev-list --count HEAD 2>/dev/null || echo 1)
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)

# 1. Rust binaries.
mkdir -p "$OUT/bin"
if [ "$NATIVE" = 1 ]; then
  echo "==> Building mc and mc-agent ($(uname -m))"
  (cd "$ROOT" && cargo build --release -p mc -p mc-agent)
  cp "$ROOT/target/release/mc" "$ROOT/target/release/mc-agent" "$OUT/bin/"
  SWIFT_ARCH=""
else
  echo "==> Building mc and mc-agent (arm64 + x86_64)"
  if command -v rustup >/dev/null 2>&1; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
  fi
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    (cd "$ROOT" && cargo build --release -p mc -p mc-agent --target "$t")
  done
  for b in mc mc-agent; do
    lipo -create -output "$OUT/bin/$b" \
      "$ROOT/target/aarch64-apple-darwin/release/$b" \
      "$ROOT/target/x86_64-apple-darwin/release/$b"
  done
  SWIFT_ARCH="--arch arm64 --arch x86_64"
fi

# 2. The Swift app.
echo "==> Building MacCluster Studio"
# shellcheck disable=SC2086
swift build -c release $SWIFT_ARCH --package-path "$STUDIO"
# shellcheck disable=SC2086
BIN=$(swift build -c release $SWIFT_ARCH --package-path "$STUDIO" --show-bin-path)

# 3. Assemble the bundle.
echo "==> Assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/MacClusterStudio" "$APP/Contents/MacOS/"
cp "$OUT/bin/mc" "$OUT/bin/mc-agent" "$APP/Contents/MacOS/"
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" "$STUDIO/Support/Info.plist" > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
echo "$COMMIT" > "$APP/Contents/Resources/commit.txt"

ICONSET="$OUT/AppIcon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
cp "$STUDIO"/Resources/Assets.xcassets/AppIcon.appiconset/icon_*.png "$ICONSET/"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

# 4. Sign: ad hoc by default, or with --sign / MC_SIGN_IDENTITY (hardened
# runtime + secure timestamp, as notarization requires). Inner tools first,
# each with a stable identifier so the firewall can recognise mc-agent.
if [ "$SIGN_ID" = "-" ]; then
  SIGN_OPTS=""
  echo "==> Signing ad hoc"
else
  SIGN_OPTS="--options runtime --timestamp"
  echo "==> Signing as: $SIGN_ID"
fi
# shellcheck disable=SC2086
codesign --force $SIGN_OPTS -s "$SIGN_ID" -i com.maccluster.mc "$APP/Contents/MacOS/mc"
# shellcheck disable=SC2086
codesign --force $SIGN_OPTS -s "$SIGN_ID" -i com.maccluster.agent "$APP/Contents/MacOS/mc-agent"
# shellcheck disable=SC2086
codesign --force $SIGN_OPTS -s "$SIGN_ID" "$APP"
codesign --verify --deep --strict "$APP"
lipo -info "$APP/Contents/MacOS/MacClusterStudio" "$APP/Contents/MacOS/mc" "$APP/Contents/MacOS/mc-agent"
echo "Built $APP (version $VERSION, build $BUILD, $COMMIT)"

if [ "$INSTALL" = 1 ]; then
  DEST="/Applications/MacCluster Studio.app"
  osascript -e 'tell application id "com.maccluster.studio" to quit' >/dev/null 2>&1 || true
  sleep 1
  rm -rf "$DEST"
  cp -R "$APP" "$DEST"
  echo "Installed $DEST"
  # A worker service started from the app picks up the new mc-agent.
  if grep -q "MacCluster Studio.app" "$HOME/Library/LaunchAgents/com.maccluster.agent.plist" 2>/dev/null; then
    launchctl kickstart -k "gui/$(id -u)/com.maccluster.agent" >/dev/null 2>&1 || true
    echo "Restarted the worker service with the new mc-agent."
  fi
  echo "Open it with: open \"$DEST\""
fi
