# Keep the MacBook out of swap

A process that's already running can't be moved live between Macs, so
MacCluster works on three levels.

## 1. Start heavy work on the worker: `mc shims install`

```sh
mc shims install      # then open a new terminal
```

From then on these run on the iMac whenever it's reachable, with ports
forwarded to `localhost` and dependencies installed there:

| Runs on the worker | Stays local |
|---|---|
| `pnpm dev`, `pnpm start`, `pnpm run dev:*`, `storybook`, `watch*` | `pnpm install`, `add`, `remove`, `update`… |
| `pnpm test`, `pnpm build`, `lint`, `typecheck`, `check`, `e2e` | any other script |
| `pnpm exec vitest/jest/playwright/tsc/eslint`, `next build` | everything when the worker is unreachable |

The same rules apply to `npm`, `yarn` and `bun`. Dev ports come from the
script (`--port 4000`, Vite 5173, Astro 4321, Storybook 6006, else 3000); set
`MC_PORTS=3000,3001` for monorepos that start several servers.

- `MC_LOCAL=1 pnpm dev` runs one command locally.
- `mc shims uninstall` removes the shims and the PATH line from `~/.zshrc`.

## 2. See and move what's already running: `mc ui`

The **What's using this Mac's memory** table groups processes (a dev
server and its workers count as one), counts compressed and swapped memory,
and labels each row:

- **can move**: a dev server, test run or watcher started with pnpm, npm,
  yarn or bun. **Move to iMac** stops it here and restarts it there with the
  same folder and ports. Its output goes to `~/Library/Application Support/MacCluster/logs/`.
- **can restart**: MCP servers and editor language servers, often one copy
  per window. Close windows you aren't using.
- **stays here**: apps (Cursor, Xcode, browsers) and everything else.

## 3. Act automatically: `mc guard`

```sh
mc guard                     # notify when memory gets tight
mc guard --auto              # also move the biggest dev server/test run
mc guard --auto --install    # run in the background and at login
mc guard --uninstall
```

It checks every 5 seconds. "Tight" means macOS reports under 25% memory
free (`--min-free`) or swap traffic above 8 MB/s (`--swap-rate`) on two
checks in a row. It then moves or names the biggest movable job, or names
the biggest thing using memory if nothing can move.

### Critical tier: pause the runaway before macOS kills apps

macOS can't grow swap past a cap tied to RAM. Near that cap it shows "Your
system has run out of application memory" and starts killing apps, and that
is when work gets lost. Guard treats these as **critical**: under 12% free
(`--critical-free`), swap at 90% of the cap (`--swap-cap-gb`, default = RAM),
or under 5 minutes to the cap at the current growth rate.

When critical, guard finds the process growing fastest (over
`--runaway-mb-per-min`, default 500 MB/min, measured over about a minute):

- With `--auto` it first moves it to the worker if it's a dev server or test run.
- Otherwise it **pauses** it (SIGSTOP). It keeps its memory but stops
  growing, and macOS can page it out calmly instead of killing things.
- For a GUI app it **asks first** in a dialog. No answer in 45 s means no pause.
- Resume with the **Resume** button in `mc ui`, `mc resume <pid>` or
  `mc resume --all`.

If nothing is clearly running away it sends a "Memory critical" notification
naming the biggest users. `MC_GUARD_DEBUG=1` prints each check.
