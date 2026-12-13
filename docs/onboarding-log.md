# Setup and onboarding log

An exact record of what it took to get MacCluster running on real hardware,
what failed, and what each step means for the finished app's installer and
onboarding flow. Newest entries at the bottom. Keep adding to it.

**Reference setup:** MacBook Pro M1 Pro, 16 GB (client) and 2019 27" iMac,
6-core i5, 128 GB, macOS 15 / Darwin 24.6 (worker). Thunderbolt cable
between them. Terminal app on both: Rex Server.

Legend: ✅ worked · ❌ failed · ➡️ onboarding implication

---

## 1. Get the code and toolchain (2026-12-13)

| # | Step | Result | Onboarding implication |
|---|------|--------|------------------------|
| 1.1 | `git clone` the repo | ✅ | ➡️ Users won't clone; ship a signed `.pkg`/app instead. |
| 1.2 | `cargo build` straight after cloning | ❌ `zsh: command not found: cargo` (Rust not installed) | ➡️ Never require Rust. Ship prebuilt universal binaries (arm64 + x86_64). |
| 1.3 | Install Rust with rustup | ✅ but `cargo` still not found in the same terminal | ➡️ Same lesson: avoid PATH changes that need a new shell. |
| 1.4 | `source "$HOME/.cargo/env"` or new terminal window | ✅ | — |
| 1.5 | First build on the iMac: long `cargo:rerun-if-env-changed … CC …` dump | ❌ C build step for the TLS library (aws-lc) failed; real error hidden in the noise | ➡️ Prebuilt binaries remove the need for Xcode Command Line Tools on end-user Macs. |
| 1.6 | `xcode-select --install`, then rebuild | ✅ (build finished in ~1m 20s on the iMac, ~25–35s on the M1 Pro) | — |
| 1.7 | Built `main` on the MacBook while the iMac ran the `foundation` branch | ❌ `mc` printed "lands in the Foundation milestone" stubs | ➡️ One version everywhere: the app must check both Macs run compatible versions (protocol version is already exchanged in Hello) and offer to update the other one. |
| 1.8 | Ran `mc` by name instead of `./target/release/mc` | ❌ `command not found: mc` | ➡️ Installer puts `mc` on PATH (e.g. `/usr/local/bin`) and the app works without a terminal. |
| 1.9 | `cargo install --path cli/mc` / `crates/agent`, later `scripts/install.sh [worker]` | ✅ | ➡️ Interim install path until there is a `.pkg`. |

## 2. Find each other on the network

| # | Step | Result | Onboarding implication |
|---|------|--------|------------------------|
| 2.1 | Start `mc-agent` on the iMac | ✅ printed name, 6 cores, 128 GB, port 7420, pairing code | ➡️ Agent should run as a login item / launchd service, not a terminal window. |
| 2.2 | `mc machines` on the MacBook | ✅ found `Michaels-iMac` at `169.254.132.52:7420` (Thunderbolt Bridge, self-assigned) | ➡️ Bonjour works over the Thunderbolt Bridge with zero config. Show the link type (Thunderbolt / Ethernet / Wi-Fi) in the UI. |
| 2.3 | Local Network privacy (macOS 15) | Already allowed for Rex Server on both Macs | ➡️ Onboarding must check and explain the Local Network permission for whichever app launches `mc`; a signed app gets one clear prompt. |
| 2.4 | `ping` to the iMac's 169.254 address was ambiguous: the MacBook also had a 169.254 route on another interface (reported as en15) | ⚠️ Link-local addresses can exist on several interfaces at once | ➡️ Pin connections to the Thunderbolt interface when it exists, and show which interface is in use. |

## 3. Pair

| # | Step | Result | Onboarding implication |
|---|------|--------|------------------------|
| 3.1 | `mc pair 363030` (code passed as the machine) | ❌ usage confusion | ➡️ Pairing should be a guided screen: pick the Mac, type the code shown on it. |
| 3.2 | `mc pair Michaels-iMac --code …` | ❌ "couldn't find a Mac called Michaels-iMac" although `mc machines` listed it. **Bug:** Bonjour reported the service before its address; `mc` gave up on the first, address-less answer. Fixed: merge addresses and wait for one. | ➡️ Discovery must tolerate partial results. |
| 3.3 | `mc pair 169.254.132.52:7420 --code …` | ❌ timed out; `nc -vz 169.254.132.52 7420` succeeded | ➡️ A built-in connectivity check that tells "network" from "app blocked" apart is worth having. |
| 3.4 | Agent log showed `Socket is not connected (os error 57)`; client later saw `TLS handshake … Broken pipe` | ❌ **Cause: macOS Application Firewall on the iMac** cut connections to the new, unsigned `mc-agent` binary (every rebuild counts as a new app) | ➡️ Sign and notarize `mc-agent` with a Developer ID so the firewall remembers it, and have the installer register it with the firewall. Detect this failure and say so (now done in the error message). |
| 3.5 | `codesign -s - -f ~/.cargo/bin/mc-agent` + `socketfilterfw --add` and `--unblockapp`; checked `--getblockall` is DISABLED | ✅ | ➡️ Automate in the installer (done for now in `scripts/install.sh worker`). Warn when "Block all incoming connections" is on. |
| 3.6 | `mc pair Michaels-iMac --code <code>` | ✅ "Paired with Michaels-iMac" | — |
| 3.7 | `mc run -- uname -a` | ✅ ran on the iMac over Thunderbolt (`Darwin Michaels-iMac.local 24.6.0 … x86_64`) | First end-to-end success. |

Notes: the pairing code changes after a successful pairing and after 3 wrong
tries, so an old code from earlier attempts stops working. ➡️ The UI should
always show the current code.

## 4. Find what to offload

Commands used on the MacBook:

```sh
top -l 1 -o mem -n 30 -stats pid,mem,command
ps -axo rss=,comm= | awk '…group by app…' | sort -rn | head -20
sysctl vm.swapusage; memory_pressure | tail -1
ps -axo pid,ppid,rss,command | grep -E '[n]ode|[Z]ude' | sort -k3 -rn | head -25
```

Findings (swap 12.3 GB of 13.3 GB used, 34% free):

| Process | Footprint | Can it move? |
|---------|-----------|--------------|
| Zude (own app, Xcode debug build) | 25 GB, only ~0.5 GB resident: a leak, and the main cause of swap | No (GUI app). Fix the leak; stopping the debug run frees it. |
| `lldb-rpc-server` | 3.5 GB | No. Freed when debugging stops. |
| `next dev --turbo` for Business_In_A_Box, plus pool workers | ~6.4 GB | **Yes** → `mc dev`. |
| ~15 `node` at ~233 MB: duplicate MCP servers (convex ×4, aikido ×2, devspace ×2, …), one set per Cursor/Claude window | ~3.5 GB | Close unused windows; later, could be hosted on the worker. |

➡️ The app should do this analysis itself: a "what's using my memory and
what could move" screen, using footprint (not RSS) so swapped memory shows up,
and grouping helper processes by app.

## 5. `mc dev` (offload a dev server)

| # | Step | Result | Onboarding implication |
|---|------|--------|------------------------|
| 5.1 | Stopped Zude (the leaking app) on the MacBook | ✅ freed its memory; swap stayed ~13 GB, now held by the Business Dash dev server (~6.3 GB), Xcode's debugger (~3.5 GB), ActiveDock 2 (~1.6 GB) | ➡️ Show *who* owns swap, not just the total. |
| 5.2 | Ran `pnpm dev` instead of `mc dev` | ❌ started a second local server; Next.js refused because the old one (PID 22916) still held port 3000 | ➡️ `mc dev` should detect a local server on the same port/project and offer to stop it and take over. |
| 5.3 | `kill 22916`, then `mc dev -p 3000 -- sh -c "pnpm install && pnpm dev"` from `apps/web` | ✅ synced the monorepo, installed and ran Next.js 16 (Turbopack) on the iMac; `localhost:3000` kept working on the MacBook through the tunnel | First real offload. |
| 5.4 | `mc ui` | ✅ Pool in / Pool out showed the dev server's memory on the iMac | — |
| 5.5 | MacBook swap afterwards | ⚠️ still ~11 GB (from 12.3 GB) | macOS leaves already-swapped pages of *other* apps on disk until they're touched or the app restarts, so "swap used" lags. ➡️ Lead with memory pressure and live swap traffic (now in `mc ui`), and explain that parked swap clears over time or on restart. |

## 6. Live dashboard (`mc ui`)

Asked for: a UI showing how much of the MacBook's memory the iMac takes on,
with physical memory, used, cached files and swap for both Macs, and
**pool in / pool out**.

`mc ui` serves a page at `http://localhost:7421` and refreshes every 2 s:

- **Pool out**: memory of jobs this Mac started on the worker.
- **Pool in**: memory the worker holds for other Macs.
- **Own load** = used − pool in + pool out: what each Mac's own work really takes.
- Side-by-side table (physical, used, cached, free, swap, pool in/out),
  a to-scale bar of both Macs' RAM, per-Mac breakdowns, a 10-minute chart of
  MacBook swap vs. memory carried by the iMac, and the list of jobs.

Measured with job process-group RSS on the worker (the worker isn't
swapping, so RSS is close to the real footprint) and `vm_stat`,
`sysctl vm.swapusage` and `kern.memorystatus_level` on each Mac.

➡️ This is the first piece of the Studio app: the same data should power
the menu-bar item and main window.

## 7. Prevent swap instead of reacting to it

Asked for: make MacCluster more aggressively keep the MacBook out of swap.

Constraint found: a running process can't be moved between Macs live, and
GUI apps (Cursor, Xcode, Zude) have to stay local. So the work is in three
layers ([prevent-swap.md](prevent-swap.md)):

1. **`mc shims install`**: `pnpm`/`npm`/`yarn`/`bun` shims first on PATH, so
   dev servers, tests and builds *start* on the worker. Falls back to local
   in under a second when the worker isn't reachable. ➡️ The installer should
   offer this as "Run dev servers and tests on your other Mac automatically".
2. **Move to iMac in `mc ui`** for running dev servers and test runs, with a
   classified list of what's using memory. ➡️ Core Studio screen.
3. **`mc guard [--auto] [--install]`**: watches pressure and swap traffic,
   notifies or moves automatically, and can run at login via launchd.
   ➡️ The Studio app's background helper.

Implementation notes for the product:
- Use footprint (top's MEM), not RSS, or swapped memory is invisible.
- Repeat syncs of a big repo hash only changed files (size + mtime cache).
- Moved jobs keep running after the terminal closes; their output goes to
  a log file. The app should show it.

## 8. SSD wear from swapping

Michael's point: swap on an Apple Silicon MacBook is writes to the soldered
SSD, so years of swapping shorten the life of the whole machine. `mc ui` now
shows swap written since boot and, with `brew install smartmontools`, the
SSD's lifetime data written and percentage used.
➡️ Onboarding should show this as a reason to set up a worker, and the app
should show how much swap writing it has saved.

## 9. Crash prevention: pause the runaway

Framing from Michael: compare offloading to a crash and lost work, not to
local swap. Decision (2026-12-13): guard may **pause** a runaway process near
the swap cap on its own, but **asks before pausing a GUI app**; one click
resumes. Tested: a process growing 1.5 GB/min was paused (state T), listed by
`mc resume`, and resumed with `mc resume --all`.
➡️ Onboarding should ask for notification permission and explain pause/resume.

## 10. Pool out looked too small

Observed: Pool out showed 671 MB after moving the Business Dash dev server,
though it had used ~6.4 GB on the MacBook. Causes:
- A freshly started `next dev` is small. It grows as routes compile, so the
  MacBook figure was after hours of use (plus compressed and swapped pages).
- Pool out only counted the job's process group. Now it also follows every
  descendant, including workers that start their own group.
➡️ The app should show memory freed on the client alongside pool out, since
pool out shows only what the job uses *now* on the worker.

## 11. Move to iMac on a big repo (Business_In_A_Box, ~30 GB on disk)

Observed: "Move to iMac" showed "Moving `pnpm dev`…" and nothing else, and
the dev server ended up running on the MacBook again. Pool out never changed.
Causes found in the code:
- A move fell back to running locally **without saying so** if the worker's
  saved address didn't answer within 0.8 s.
- Nothing showed sync progress, so a long first sync looked like a hang.

Fixes:
- A move now retries discovery (10 s). If it still fails, the log and `mc ui`
  say **MOVE FAILED: <reason>**, then the dev server restarts locally so work
  isn't lost.
- Sync prints scanning and upload progress (bytes, %, rate, ETA). `mc ui`
  shows the last lines of the move's log under the Move message.
- If over 1 GB needs sending, it lists the biggest folders. A `.mcignore`
  (gitignore syntax) at any level keeps tracked-but-unneeded files (media,
  datasets) off the worker. `.pnpm-store` and `.vercel` are always skipped,
  as are `.git`, `node_modules`, `.next`, `.turbo` and build folders.
➡️ The app should show sync progress and offer to add big folders to
`.mcignore` during the first move of a project.

## 12. localhost:3000 still answered by the MacBook

Observed (iMac monitor): the iMac's `next dev` got zero requests while
Michael used localhost:3000, and the MacBook still ran Business Dash.
Cause: `mc dev` listened only on 127.0.0.1. A local dev server on IPv6 `::`
could keep running, and browsers try `::1` first for `localhost`, so they
reached the local copy.
Fix: `mc dev` refuses to start if anything on this Mac still answers on the
port, and names it ("served by node (pid 123)"). It forwards on both
127.0.0.1 and ::1.
➡️ The app must check the port is really free before saying a move worked.

## 13. Slow sync (~50 MB/s) and Wi-Fi

macOS adds a 169.254/16 route on Wi-Fi as well as on the Thunderbolt Bridge,
so link-local traffic can go out over Wi-Fi. Connections to a 169.254.x
address are now pinned (IP_BOUND_IF) to the interface that owns a
link-local address, preferring `bridge*`. The base64 + JSON framing also
caps throughput; a binary file stream is future work.
Check: `route get 169.254.132.52` should say `interface: bridge0`.

## 14. "Too many changes at once" during builds

A big build or branch switch overflows the file watcher. It used to print
"restart to resync". It now rescans and sends only what changed.
(The `custom-demo#build` failure came from the project's own turbo build,
not from mc.)

## 15. Xcode and Swift tests on the worker

Michael wants Zude's test suites (which never finished on the MacBook) to
run on the iMac. `mc shims install` now also covers `xcodebuild` and
`swift`. Test runs (`xcodebuild test`, `test-without-building`,
`build-for-testing`, `swift test`) go to the worker. Builds and archives stay
local because this Mac needs their output. `TEST_RUNNER_*` and
`SIMCTL_CHILD_*` variables are passed through.
Worker requirements: Xcode installed and opened once (license + components),
the same simulator runtimes (e.g. iPhone 17), and code that builds for x86_64
on an Intel worker.
Limit: tests started from Xcode's own ⌘U can't be redirected. Only terminal
and agent runs (Claude Code, Cursor) go through the shims.
➡️ Onboarding should check Xcode on the worker and offer to install runtimes.

## 16. Never test stale files

Michael's requirement: projects change constantly while agents work on them,
so every remote test or build must run on exactly the current files.
How `mc dev`, `mc auto` and the shims guarantee it:
1. Before every run: scan (hash cache, so only edited files are re-read),
   send what differs, and commit.
2. The worker checks every file against the manifest's SHA-256. It also
   rescans locally. Anything edited mid-sync is re-sent, up to 5 rounds. If
   files keep changing, it refuses to run on a half-updated copy.
3. Output names the exact snapshot:
   `mc: Michaels-iMac has exactly this Mac's files: snapshot 17834cbb26ea (git e92c84c + 2 uncommitted changes)`.
4. Test and build runs don't pick up edits mid-run, so results stay
   consistent. If files changed while it ran, the end says so:
   `mc: note: files changed while this ran. These results are for snapshot …, not the latest … Run again to test the current files.`
Dev servers (`mc dev` with watching) keep syncing live instead.
➡️ The app should show the snapshot on every result and offer "re-run on latest".

## 17. Restarting the agent after an update

Observed: after `scripts/install.sh worker`, starting `mc-agent` failed
with "Address already in use (os error 48)", because the old agent was still
running in another terminal. Also, `git pull` said "Already up to date"
because the iMac was still on an older branch.
Fix: `install.sh worker` now installs mc-agent as a LaunchAgent
(`com.maccluster.agent`, KeepAlive, starts at login, PATH from the
installing shell so jobs find node, pnpm and Xcode). It stops any copy that
was started by hand, restarts the service and prints the pairing code. The
log is in `~/Library/Application Support/MacCluster/logs/agent.log`.
`MC_NO_SERVICE=1` keeps the old manual behaviour.
➡️ The app's worker setup should be a single "Make this Mac a worker"
switch that owns the service. Updates must restart it automatically.
Watch for a Local Network prompt for mc-agent the first time it runs as a
service.

## 18. Java and Xcode left running by other sessions

Observed: 3 Java processes and 2 Xcode instances on the MacBook while another
agent session built the Android and iPhone apps. The Java processes are
Gradle and Kotlin compile daemons, which keep 1–2 GB each between builds.
`mc ui` now labels them "idle, can stop" and has a **Stop** button (SIGTERM,
allowed only for recognised build daemons). lldb-rpc-server is labelled
with "stop the debug session in Xcode".
Not routed: `./gradlew` is a script inside each project, so a PATH shim
can't catch it, and Android/iOS app builds must produce their output on the
MacBook anyway.
➡️ Later: guard could stop idle build daemons by itself (low CPU for a few
minutes) before pausing anything.

## 19. First real remote build and test runs

- `pnpm build` (turbo, 19 packages) for Business_In_A_Box ran on the iMac:
  11,339 files (735 MB) checked in 0.7 s with nothing to send, snapshot and
  git state printed. `custom-demo` failed on a missing organizationId (a
  project issue, not mc).
- Zude `xcodebuild test` reached the iMac but failed: `xcode-select`
  pointed at the Command Line Tools. Fix: `sudo xcode-select -s
  /Applications/Xcode.app/Contents/Developer && sudo xcodebuild -runFirstLaunch`.
  `install.sh worker` now warns about this.
- Michael also started `mc-agent` on the MacBook by mistake. Only the worker
  runs the agent.
➡️ Worker setup needs an Xcode check (selected developer dir, first launch,
simulator runtimes). The client should never offer to run the agent unless
the Mac is being made a worker.

## 20. Readable process names and a move progress bar (for the Swift app)

The final product is a SwiftUI app. `mc ui` is the interim front end, and the
logic lives in Rust and is served as JSON (`/api`), so Studio can reuse it.
- `friendly_name`: node, java and python processes get names such as
  "next dev – web", "convex-dev/mcp-server (MCP server)", "TypeScript language
  server", "Gradle daemon", plus "(from Cursor)" when an app started them.
- `move_progress`: the stage (stopping, connecting, scanning, sending,
  starting, installing, running, failed) and percent come from the move's
  log. They show in a sticky footer bar so a move never looks stuck.
➡️ SwiftUI port: the same fields drive a bottom progress strip and the
process list.

## 21. Zude `xcodebuild test` on the worker

What happened on the first runs on the iMac:
1. `xcode-select` pointed at the Command Line Tools. Fixed by selecting
   Xcode.app (see 19).
2. A fresh package checkout plus build in one `xcodebuild test` crashed
   xcodebuild itself (NSInvalidArgumentException in IDESwiftPackageCore,
   "count of array (16) differs from count of index set (15)").
   Workaround: `-resolvePackageDependencies` as its own step first.
3. Then: "Macro PerceptionMacros must be enabled". On a headless worker
   nobody can answer Xcode's macro and plugin trust prompts.
Built in: `xcodebuild test` through the shims (or `mc auto xcodebuild …`)
now runs on the worker as (a) resolve packages quietly, showing the log only
on failure, then (b) `xcodebuild … -skipMacroValidation
-skipPackagePluginValidation -disableAutomaticPackageResolution`.
DerivedData stays in the worker's default location, keyed by the workspace
path, so later runs are incremental.
➡️ Worker onboarding: explain that macros and plugins you trusted on your
Mac run on the worker without asking again.

## Pitch data point

Michael, after the first remote `pnpm build` of Business Dash (turbo, 19
packages): "it was WAYYY faster than running internally with my mbp
struggling for resources and slowing down everything." The 2019 Intel iMac
beat the M1 Pro, because the M1 Pro was out of memory and swapping.
4. Next: missing provisioning profiles for com.inovadev.zude(.helper). The
   signing certificate and profiles live only on the MacBook. Built in:
   unless the command sets CODE_SIGN* itself, worker test runs are signed ad
   hoc (`CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY=- DEVELOPMENT_TEAM=
   PROVISIONING_PROFILE_SPECIFIER=`). Entitlements that need a team (app
   groups, keychain sharing) may behave differently in those tests.
5. Intel worker vs Apple-silicon-only binaries: `Vendor/Tailscale/TailscaleKit.xcframework`
   has no x86_64 macOS slice, so the Mac app can't link on the 2019 iMac.
   `mc dev` now checks the project's xcframeworks before a Mac build on an
   Intel worker and lists the ones that will fail.
   Options: build the framework with an x86_64 slice, make it optional in
   test builds, or run only packages that don't use it.
➡️ Product: show each worker's architecture next to its name, and warn
before routing a Mac build that can't link there. Apple silicon workers
avoid this entirely.

## 22. First Swift test run on the worker: Y00tubeKit

`cd Packages/Y00tubeKit && mc dev --no-watch -- swift test` on the iMac:
**55/55 tests in 9 suites passed**, build 155 s (cold). Pure SwiftPM
packages are arch-neutral and run fine on the Intel worker.

## 23. Worker capability preflight

Michael's concern: an Intel worker can't run arm64-only binaries (no
emulation in that direction), Xcode versions can differ, and results might
not match Apple silicon.
Built:
- Every agent reports its CPU (Intel x86_64 / Apple silicon arm64), macOS
  version and selected Xcode in the Hello (`MachineInfo.macos/xcode`).
  Xcode is read only if `xcode-select` points into an .app, to avoid the
  "install developer tools" popup.
- Before routing `xcodebuild` or `swift` (shims / `mc auto`), mc checks:
  worker has Xcode selected; same Xcode **major** version as this Mac; on an
  Intel worker, no `.xcframework` without an x86_64 slice for the target
  (macOS, or iOS Simulator for simulator destinations; a Swift package scans
  only its own folder); tests on a physical iPhone stay local.
  On a mismatch it runs **here** with one line, e.g.
  `mc: running here: Michaels-iMac is an Intel Mac and Vendor/Tailscale/TailscaleKit.xcframework has no Intel build`.
- JS jobs (pnpm/npm/yarn/bun) and clean SwiftPM tests go to the worker as before.
- Every run is labelled with the machine that ran it:
  `mc: ran on Michaels-iMac (Intel x86_64, macOS 15.6, Xcode 26.3 (17C529)), snapshot …, exit 0`.
➡️ Product: show each worker's capabilities in the app, and explain the
routing decision on every job. Apple silicon workers remove most limits.

## 24. MacCluster Studio replaces the scripts

Michael: "build the macOS apps now so we're not running everything over
scripts." One SwiftUI app (`apps/studio`, see [studio.md](studio.md)) for
both roles, with universal `mc` and `mc-agent` bundled inside. Logic stays
in Rust; the app reads JSON (`mc ui` API, `mc machines --json`,
`mc status --json`). How each earlier lesson became part of the app:

| Log | Lesson | In Studio |
|-----|--------|-----------|
| 1.2–1.8 | Rust, CLT, PATH, version mismatch | Binaries ship inside the app; one build = one version on both Macs. |
| 2.1, 17 | Agent in a terminal; "Address already in use" | **Make This Mac a Worker** installs the LaunchAgent, stops hand-started copies, restarts on update. |
| 2.3 | Local Network permission | Info.plist declares `_maccluster._tcp` and a usage string; setup explains the prompt. |
| 3.1–3.2 | Pairing usage confusion | Discovery list → **Pair…** → 6-digit field; explains code rotation after wrong tries. |
| 3.4–3.5 | Firewall cut unsigned mc-agent | One password prompt (`socketfilterfw --add/--unblockapp`); checks firewall state and "Block all incoming". |
| 17 | Jobs need node/pnpm/Xcode on PATH | LaunchAgent gets the login shell's PATH (`zsh -l -i`), as the script did. |
| 19 | CLT selected instead of Xcode | Worker check with a **Select Xcode** button. |
| 4, 18, 20 | What to offload; readable names; progress | Memory & Moves list with Move/Stop and a sticky progress footer. |
| 9 | Pause, ask first for GUI apps | Guard switch; paused list with Resume (also in the menu bar). |
| 8 | SSD wear | SSD Wear screen; prompts for smartmontools. |
| 23 | Worker capabilities | Arch/macOS/Xcode chips and routing notes per worker. |

Open questions to verify on the real Macs: whether macOS shows a Local
Network prompt for the app or for `mc-agent` when it runs from the app,
and whether the firewall asks again after each ad hoc-signed update.

## 25. The helper's own overview, and SSD wear without Homebrew

Michael: the helper (iMac) should show its own overview and SSD wear too,
and the app shouldn't make him install smartmontools.
- mc-agent writes `agent-stats.json` (jobs, pool_in, clients) into its home
  every 2 s. `mc ui` and Studio on the same Mac read it as `hosting`, with no
  pairing to itself. The web dashboard shows a "This Mac is a helper" panel.
- SSD wear is read natively through IOKit's SMART plug-ins: NVMe
  (IONVMeSMARTInterface, log page 02h) for Apple silicon and T2 Macs, and
  SATA (IOATASMARTInterface, attributes 241/242/9/177) for drives like
  the iMac's Samsung 860 EVO. smartctl is only a fallback and is never
  bundled (GPL; MacCluster will be sold). `wear.ssd.source` says which
  path the numbers came from.
➡️ No Homebrew step in onboarding. Show wear for every Mac in the cluster.

## 26. Studio on the helper, and the smartctl fallback

Studio runs its dashboard on every role, so the iMac gets Overview (its
memory, what it carries for each Mac, the jobs it runs) and SSD Wear, read
from `hosting` and the native SMART figures above. Only if every native
read fails and `mc` reports smartctl missing does Studio install
smartmontools through Homebrew on its own, and the SSD Wear screen says so.

## 27. What if MacCluster is force-quit mid-move or while things run remotely?

Michael asked. Checked each case and hardened them:
- **Swap and memory:** the kernel's job, unaffected.
- **Moved jobs and their tunnels** live in a detached background `mc auto`
  process, not in Studio or `mc ui`. Quitting the app leaves them running,
  and localhost:3000 keeps working.
- **A move cut off part-way:** the local copy now stays running until the
  background mover has reached the worker. Only then does the mover stop
  it. If the worker can't be reached: "MOVE FAILED … nothing changed".
  Tested.
- **The mover is quit (SIGTERM) or its terminal closes (SIGHUP):** it
  cancels the job on the worker and restarts it on this Mac. Tested: the
  local server is back, the remote one is gone, and the move record is
  removed.
- **The mover is killed hard (SIGKILL or a crash):** it can't clean up, so
  every move is recorded in `moves.json`. On the next launch, `mc ui` and
  Studio list it under "A move was interrupted", with Start here again
  (`POST /api/restart_here?mover=`) and Dismiss (`/api/dismiss_move`).
  Tested.
- **Processes paused by guard:** each pause records its owner. Guard resumes
  its own pauses on SIGTERM, SIGHUP or Ctrl-C. Anything whose owner has died
  is resumed automatically by the next guard start and by `mc ui` within
  5 s. Tested: a stopped process with a dead owner went from T to S.
➡️ The app can be quit at any time. The worst case, a hard kill of the
mover, shows up on the next launch with a single button to fix it.

## 2026-12-13: Signed universal Studio.app on the iMac (Intel, macOS 15.6)

- Rust targets aarch64-apple-darwin and x86_64-apple-darwin were already
  installed; `~/.cargo/bin` is not on the PATH of a non-login shell, so
  export it first (build.sh also sources `~/.cargo/env` if present).
- Only signing identity on this Mac: "Apple Development: Michael Martell
  (BASSPED38N)", team 3M7PED79H5. No "Developer ID Application" yet.
- Added `--sign <identity>` (or `MC_SIGN_IDENTITY`) to `apps/studio/build.sh`:
  signs mc, mc-agent, then the app with hardened runtime and a secure
  timestamp. Default stays ad hoc.
- `build.sh --sign C0C689DF6D10F817A21750AB00228DC79BAA130C` built all three
  binaries as x86_64 + arm64. `codesign --verify --deep --strict` passes,
  each binary shows flags=runtime, a timestamp and team 3M7PED79H5.
- `spctl -a -t exec` rejects it, as expected for an Apple Development
  certificate: Gatekeeper accepts only Developer ID (plus notarization) on
  other Macs. It runs on Macs where the user approves it.
- Launch test with hardened runtime: the app started and spawned its
  private `mc ui`. Killing the app with SIGTERM left that `mc ui` running
  (applicationWillTerminate doesn't run on a signal), so quitting normally
  is what cleans it up.
- Copied to `~/Desktop/MacCluster Studio.app` with ditto.

## 28. One-click cleanup: node_modules

Michael asked for one click to free RAM, purgeable space and the DNS cache,
and to delete node_modules folders, but never the one pnpm points to. Studio
does purge, DNS and snapshots. `mc clean` handles node_modules:
- `mc clean scan [--json] [--root DIR]…` searches ~/dev, ~/Developer,
  ~/Projects, ~/code, ~/src, ~/Documents, ~/Desktop and the repositories of
  running JS processes. It lists real node_modules folders only (not links),
  never looks inside them, and reports each size (`du`), age, and whether
  it's in use (any node/bun/deno/pnpm process working in that repository).
- Never listed or deleted: the pnpm store (`pnpm store path`,
  ~/Library/pnpm/store, ~/.pnpm-store, any `.pnpm-store`, store-dir in
  ~/.npmrc) and MacCluster's worker workspaces.
- `mc clean delete [--json] PATH…` checks every path again at delete time
  (still a real node_modules, not in a store, not in use) before removing it.
➡️ Deleting is safe to undo: `pnpm install` restores node_modules from the
store in seconds, with no download.

## 29. One-click cleanup: the Studio side

Studio's **Clean Up** screen (and a menu bar button) runs `purge`,
`dscacheutil -flushcache` + `killall -HUP mDNSResponder` and
`tmutil thinlocalsnapshots / … 4` (local Time Machine snapshots are most
of what macOS calls purgeable) under one password prompt, then reports
memory released, disk freed and snapshots before/after. The UI says
plainly that purge frees cache, not apps' own memory. Below it, the
node_modules list from `mc clean scan` shows size and age, locks in-use
projects, and deletes the selection only after a confirmation.
➡️ Product: offer cleanup when memory or disk gets tight, alongside Move.

## 29. `pnpm build` wasn't offered as "can move"

Cause: the process list used an older, narrower rule (only dev/start/test/
storybook/watch scripts) than auto-routing. Builds, lint, type checks and
e2e weren't movable mid-run. Both now use the same `auto::classify`, so
anything the shims would send to the worker can also be moved while it
runs. A build moved mid-run restarts on the worker (turbo's cache keeps
that cheap), and its output (`.next`, `dist`) stays on the worker.
Auto-offloading at launch still needs the shims on PATH: `which pnpm` must
print `~/.maccluster/shims/pnpm`. If it doesn't: `mc shims install`, then
open a new terminal tab (Rex Server reads ~/.zshrc like any zsh).
➡️ Studio should show the shim state, offer to install the shims, and warn
when a terminal app's shell doesn't see them.

## 30. Guard asks per app before pausing (2026-12-13)

**What happened:** Michael didn't want `mc guard` to pause every runaway the same way. He asked for three choices on each prompt: "Don't auto-pause this app", "Always auto-pause", and "Pause just this once (ask again)".

**What changed:**
- Each app now has a pause policy, kept in `pause-policy.json` in the MacCluster data folder: `ask` (the default), `always` or `never`. The key is the display name without " (from …)".
- When guard would pause something, it checks the policy:
  - `never`: it only sends a notification.
  - `always`: it pauses without asking.
  - `ask`: it writes `pause-request.json` and waits 45 s for an answer.
- While a dashboard is open (mc ui or Studio polling `/api` with its token within the last 6 s), the question appears there and guard sends a notification telling you to answer in MacCluster. Otherwise guard shows a three-button macOS dialog.
- If nobody answers, the app keeps running. Pausing never happens without consent unless the app is set to `always`.
- This applies to every process, not only GUI apps.
- JSON API:
  - `GET /api` now includes `pause_request` and `pause_policy`.
  - `POST /api/pause_answer?id=&choice=once|always|never|skip` records the answer. `always` and `never` also save the app's policy.
  - `POST /api/pause_policy?name=&policy=ask|always|never` changes a policy.
- CLI: `mc pause-policy [NAME] [ask|always|never] [--json]` and `mc pause-answer [once|always|never|skip] [--json]`.

**Onboarding implication:** First run should explain that guard always asks the first time, and where the saved rules live (dashboard "Auto-pause rules", with an "Ask instead" button). Studio must send `X-MC-Token` on its `GET /api` polls, or guard will fall back to the dialog.

## 31. Studio answers guard's pause question

Studio sends its token on every `/api` poll, so guard asks in the app
instead of an osascript dialog while Studio is open. The question shows
as a card on Overview, Memory & Moves and in the menu bar (with a
countdown), and as a notification with the four answers, plus a Dock
bounce. Protection lists saved per-app policies with an Ask / Always /
Never picker.
➡️ Onboarding: ask for notification permission when guard is turned on.

## 31. Misleading "TLS handshake failed" on the worker (2026-12-13)

**What happened:** Starting around 10:47 UTC, the iMac's agent.log showed "TLS handshake failed … tls handshake eof" right before almost every job, along with the firewall hint. Every one of those jobs still succeeded 1–2 s later.

**Cause:** Before each routed job, `mc auto` checks whether the worker is reachable by opening a plain TCP connection and then closing it. The agent then tried TLS on that connection and logged the EOF as a failure.

**Fix:**
- The agent now peeks at each new connection. If the connection closes before sending anything, it treats it as a reachability check and logs it only at debug level.
- Real handshake failures, such as garbage bytes or the firewall cutting the connection mid-handshake, still warn.
- The probe now uses the same link-local interface pinning as real connections.

**Onboarding implication:** A troubleshooting screen should only show the firewall warning when the handshake actually started. Otherwise users get sent to firewall settings for nothing.
