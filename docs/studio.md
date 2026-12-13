# MacCluster Studio

The Mac app. One app for both roles:

- **This Mac needs help** (the MacBook): live memory, pool in/out, Move to
  worker, guard, shims, SSD wear, pairing.
- **This Mac is the helper** (the iMac): runs `mc-agent` as a login
  service, shows the pairing code, firewall and Xcode checks.
- **Both**.

Studio has no cluster logic of its own. It bundles universal `mc` and
`mc-agent` inside the app (`Contents/MacOS`) and talks to them as JSON:
a private `mc ui --no-open` on 127.0.0.1:7431+ for the live snapshot and
actions, plus `mc machines --json`, `mc status --json`, `mc pair`,
`mc guard --install/--uninstall` and `mc shims install/uninstall`.
Code: `apps/studio` (`StudioCore` = models, `mc` bridge, worker setup;
`MacClusterStudio` = SwiftUI).

## Build and install

Needs Rust (rustup) and Xcode, both already on the MacBook and the iMac.
Same steps on both Macs, in Rex Server:

```sh
cd ~/MacCluster            # wherever the repo is
git fetch origin
git checkout claude/project-thread-q0i9k1    # main once merged
git pull
apps/studio/build.sh --install
open "/Applications/MacCluster Studio.app"
```

`build.sh` builds `mc` and `mc-agent` for arm64 and x86_64, the Swift app
for both, combines them, signs ad hoc and copies the app to /Applications.
The first universal build takes a few minutes (longer on the iMac).
`--native` builds only this Mac's architecture, which is faster.

Without building: every CI run on GitHub has a `MacCluster-Studio`
artifact (a zip of the universal app). After unzipping a downloaded copy,
clear the quarantine flag, because it isn't notarized yet:
`xattr -dr com.apple.quarantine "MacCluster Studio.app"`.

## First run

**iMac:** choose *This Mac is the helper* → **Make This Mac a Worker**.
macOS asks for your password once (firewall approval for `mc-agent`).
The 6-digit pairing code appears. This replaces `scripts/install.sh
worker`: the LaunchAgent `com.maccluster.agent` now runs the `mc-agent`
inside the app, with your login shell's PATH. If you used the script
before, the screen shows **Repair / Update** to switch it over.

**MacBook:** choose *This Mac needs help* → the iMac shows up under
*Found on the network* → **Pair…** → type the code. Then turn on Guard
and *Run on the worker automatically* (shims) if you want them.

The `mc` that Studio installs into the shims and guard is the one inside
the app, so keep the app in /Applications.

## Updating

`git pull && apps/studio/build.sh --install` on each Mac. On the worker,
`build.sh` restarts the service so it runs the new `mc-agent`. Because the
signature is ad hoc, macOS may ask again to allow incoming connections; if
the MacBook can't connect after an update, open *This Mac as Worker* on
the iMac and press **Repair / Update**.

## Before selling

- Developer ID signing and notarization (removes the quarantine and
  repeated firewall steps).
- A .pkg or DMG, and in-app updates.
- Compatibility check between the two Macs' versions (log 1.7).
