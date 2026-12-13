# Run your dev server on the iMac with `mc dev`

`mc dev` moves a dev server (or any long-running job) off your laptop:

1. It syncs the project to the worker. The first run copies the files;
   after that only changed files travel. `.gitignore` is respected, but
   `.env*` files are always included. `node_modules`, `.next`, `.turbo`
   and `.git` are never copied: the worker installs and builds its own,
   which also keeps native modules correct for its chip.
2. It runs your command there, in the same sub-folder you ran `mc dev` from.
3. It keeps syncing as you save in Cursor.
4. It forwards ports, so you still open `http://localhost:3000` on the
   laptop. Hot reload, cookies and OAuth callbacks behave as before.

Synced projects live in `~/MacCluster/workspaces/` on the worker.

## Next.js example

Stop the local dev server first, so port 3000 is free on the laptop. Then,
from the folder where you normally run `pnpm dev`:

```sh
# first time: install dependencies on the iMac, then start the server
mc dev -p 3000 -- sh -c "pnpm install && pnpm dev"

# afterwards
mc dev -p 3000 -- pnpm dev
```

Ctrl-C stops the server on the iMac.

Options:

- `-p 3000` forwards one port; repeat it for more (`-p 3000 -p 6006`).
  Use `-p 3001:3000` to reach the iMac's 3000 at local 3001.
- `--root <dir>` chooses what to sync (default: the enclosing git repo).
- `--env KEY=VALUE` sets extra environment variables.
- `--no-watch` syncs once without following edits.

## Requirements on the worker

The command runs with the environment `mc-agent` was started from, so
start `mc-agent` in a terminal where `node`/`pnpm` work (for example with
your asdf or nvm setup loaded). Check with:

```sh
mc run -- sh -c "node -v; pnpm -v"
```

## Watch it work: `mc ui`

```sh
mc ui
```

Opens a live dashboard showing both Macs' memory, swap and cache, how much
of the MacBook's work the iMac is holding (pool out / pool in), and every job
running there.
