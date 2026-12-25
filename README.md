# comfy-ai

Local bridge between coding agents (Claude Code, Cursor, etc.) and the
in-browser **ComfyAI** agent panel running inside ComfyUI's frontend
SPA.

The ComfyAI panel itself is frontend-only — it executes everything in
the user's browser, holds the user's API key, and never talks to a
backend it doesn't already trust. This bridge gives a *local* agent on
the same machine a way to:

- See what's happening in the SPA (read-only tail)
- Send the SPA a user message as if the user typed it
- Run a one-shot shell command in the SPA's runtime and read the
  result (the killer primitive: `comfy-ai eval "graph summary"`)

The SPA stays the source of truth and the only execution sandbox. The
bridge is a thin relay — it owns no agent logic.

## Architecture

```
local agent (Claude Code, Cursor, etc.)
        │
        ▼
   comfy-ai CLI ─── ws://localhost:7437/ctl ──┐
                                              │
                                              ▼
                                    comfy-ai daemon
                                              ▲
                                              │
   browser SPA tab ── ws://localhost:7437/spa ┘
```

Two WS endpoints:

- `/spa` — browser SPA tabs connect here on load. Each tab is one
  session.
- `/ctl` — local CLI clients connect here, optionally with a token
  obtained from `/pair/<code>`.

Plus an HTTP `/pair/<code>` endpoint that's hit once during pairing.

## Pairing UX

1. User clicks "Pair Local Agent" in the SPA's agent panel.
2. SPA generates a 4–6 char code, sends `pair-request` to the daemon,
   shows a modal:
   > Run this in your terminal:
   > `npx comfy-ai pair http://localhost:7437/pair/7K3F`
3. User pastes the command (or asks their local agent to run it).
4. CLI hits the URL, gets back `{ sessionId, title, token }`, saves it
   under `~/.config/comfy-ai/state.json`. The SPA's modal dismisses
   automatically.
5. From then on, `comfy-ai send / eval / tail / attach` work without
   `--session`.

Codes are one-shot and expire in 5 minutes. Tokens are session-scoped:
when the SPA tab closes, all tokens for that session become invalid.

## Install / build

```bash
bun install
bun run build:cli              # → dist/cli.js
chmod +x dist/cli.js
```

For a published flow:

```bash
npm install -g comfy-ai
# or one-shot:
npx comfy-ai pair http://localhost:7437/pair/7K3F
```

`comfy-ai` installs as a native binary: the build for Linux, macOS or Windows,
x64 or arm64, is picked for you. It answers `pair`, `list`, `send`, `eval`,
`kill`, `logout`, `tail`, `attach`, `upgrade`, `--help` and `--version`
itself. `serve` (the daemon) still runs the JavaScript, so
[Bun](https://bun.sh) has to be installed, as before.

## Commands

| Command | What it does |
|---|---|
| `comfy-ai serve [--port 7437]` | Start the bridge daemon. Localhost-only by default. |
| `comfy-ai pair <url>` | Claim a pairing code shown in the SPA modal. Saves token + sessionId locally. |
| `comfy-ai list` | List active SPA tabs (id, title, age, the comfy-ai each runs), and the daemon's version (see [Versions](#versions)). |
| `comfy-ai tail [session]` | Stream session events to stdout (read-only). |
| `comfy-ai attach [session]` | Bidirectional REPL — stdin lines become user messages, events render to stdout. |
| `comfy-ai send <text>` | Fire-and-forget user message. |
| `comfy-ai eval <script>` | Run one shell command in the SPA's runtime. Prints stdout/stderr; exits with the same code. **The killer primitive.** |
| `comfy-ai kill [session]` | Abort the current stream. |
| `comfy-ai logout` | Clear locally stored pairing state. |
| `comfy-ai upgrade [--check] [--to <v>]` | Update comfy-ai with the package manager that installed it (see [Updates](#updates)). |

`<session>` is optional once you've paired — the saved sessionId becomes
the default. Use `--session=<id>` (or pass `[session]`) to target a
specific tab when more than one is open.

## Updates

Installed globally (`bun add -g`, `npm install -g` or `pnpm add -g`),
comfy-ai asks the npm registry at most once a day, in the background,
whether there is a newer version. When there is, a later command ends with a
notice on stderr, after its own output and only on a terminal:

```
comfy-ai 1.3.0 is available (this is 1.2.3). Update: npm install -g comfy-ai@latest
(COMFY_AI_UPDATES=off turns these notices off.)
```

The command it gives is for the package manager that installed this copy,
and the notice also says when the version you run has been deprecated.
Nothing goes to stdout, so what `eval`, `tail` and `list` print is unchanged.
`serve` checks when it starts, not while it runs.

```bash
comfy-ai upgrade              # install the latest version, with that package manager
comfy-ai upgrade --check      # only say whether there is a newer version
comfy-ai upgrade --to 1.2.3   # a version or a dist-tag
```

- `COMFY_AI_UPDATES=off|notify|auto`: `notify` is the default; `off` stops
  the check and the notice; `auto` also installs the update in the
  background, and it runs from the next start (a `comfy-ai upgrade`
  meanwhile waits for that install). `COMFY_AI_NO_UPDATE_NOTIFIER` or
  `NO_UPDATE_NOTIFIER`, set to anything, turn it off too.
- It is off in CI (`CI`, `GITHUB_ACTIONS` and the like), when
  `NODE_ENV=test`, and under sudo (`SUDO_USER` set), where root would write
  into your cache.
- A copy that is not a global install, such as an `npx comfy-ai` run or a
  project's own dependency, is never updated: `comfy-ai upgrade` leaves it
  alone and says how to update it. A checkout never checks.
- The registry is told the package name and the version that runs, nothing
  else; it is the one `npm_config_registry` names, else registry.npmjs.org.
  The check, and the package manager of an install, start in
  `~/.cache/comfy-ai` (`%LOCALAPPDATA%\comfy-ai` on Windows), never in your
  directory, and get only the variables they use (the switches above, npm,
  bun and pnpm settings, proxies, PATH and the like), not your tokens. Each
  installed copy keeps its own record there, `update-check-<id>.txt`: times,
  versions and the update command.
- The directory you run comfy-ai in never decides where an update comes from,
  what installs it or where it goes; your own settings, from your shell or
  `~/.npmrc`, do. The settings of a project's `.env` files, which bun loads
  from that directory, are left out on Linux. macOS and Windows do not tell
  them from yours: where such a file names one of them, or (on every system)
  where npm runs comfy-ai in a project with an `.npmrc`, nothing is checked or
  installed, and `comfy-ai upgrade` says why and exits 1: run it from another
  directory.
- `comfy-ai upgrade` runs with node as well as with bun, so it also works
  where only node is installed.

The levels and rules are those of rustify's
[docs/updates.md](https://github.com/snomiao/rustify/blob/main/docs/updates.md)
(U1 and U3).

## Wire protocol (v=1)

JSON-encoded text frames over WebSocket. Every envelope carries
`{ v: 1, type: <string>, ... }`. Receivers MUST drop frames with a
mismatched `v`, but read a `hello` of any `v` to say that the two sides
cannot work together.

See `ts/protocol.ts` for the full type definitions. Headlines:

- SPA → daemon: `hello`, `event`, `evalResult`, `pair-request`, `pong`
- daemon → SPA: `hello` (only in answer to a tab's `hello` that has `version`), `send`, `eval`, `abort`, `paired`, `ping`
- CLI → daemon: `list`, `subscribe`, `send`, `eval`, `abort`
- daemon → CLI: `sessions`, `event`, `evalResult`, `error`

## Versions

Each side says which comfy-ai it runs, so that when two differ, one of them
says so, with the side to update and how. This is peer level P1 of
rustify's [docs/updates.md](https://github.com/snomiao/rustify/blob/main/docs/updates.md),
and P2 for `list`. The fields are optional both ways: a side that does not
send them, or does not know them, works as before.

- **A tab's** `hello` may carry `version`, its comfy-ai version. The daemon
  answers such a hello, and only such a hello, with its own:
  `{ "v": 1, "type": "hello", "version": "1.4.0" }`. It keeps the tab's
  version, and says on stderr when it is another comfy-ai than its own:
  ```
  comfy-ai: tab 7f3c… runs comfy-ai 1.3.0, older than this server (1.4.0): reinstall or update the extension or userscript in that browser.
  ```
- **A tab whose hello has no `version`**, as from comfy-ai 1.3.0 and before,
  gets no hello, and sees exactly the traffic it saw before.
- **A tab of another protocol `v`** is not served, as before. The daemon now
  says so on stderr, and answers its hello when it names a version.
- **The extension and the userscript**: the panel sends no hello of its
  own. When the first message from the WebSocket it connects to is a
  comfy-ai hello all the same, the panel does not print it, and shows a line
  when that server runs another comfy-ai:
  ```
  The comfy-ai server (1.3.0) is older than this extension (1.4.0): update the server with `comfy-ai upgrade`, then restart `comfy-ai serve`.
  This extension (1.3.0) is older than the comfy-ai server (1.4.0): reinstall or update the extension.
  ```
  When the protocol versions differ, the line says that the two cannot work
  together. A server whose first message is anything else, such as a
  terminal server, sees no change. `ts/versions.ts` has these lines for any
  browser side; `ts/mock-spa.ts` uses them too.
- **`comfy-ai list`** shows each tab's version after its age, and the
  daemon's on stderr, each marked when it is older or newer than this
  comfy-ai:
  ```
  $ comfy-ai list
  7f3c…  ComfyUI  +12s  comfy-ai 1.3.0, older than this comfy-ai (1.4.0)
  a91e…  ComfyUI  +3s  comfy-ai 1.4.0
  daemon: comfy-ai 1.4.0
  ```
  A daemon from before versions were exchanged names none: `list` lists its
  tabs as before, and ends with
  ```
  daemon: a comfy-ai older than 1.4.0, which does not say its version: restart `comfy-ai serve` to run 1.4.0
  ```

## Local development

```bash
# Terminal A — start the daemon
bun run ts/cli.ts serve --verbose

# Terminal B — fake an SPA so you can drive it without the real frontend
COMFY_AI_PAIR_CODE=DEMO bun run ts/mock-spa.ts

# Terminal C — drive it from the CLI
bun run ts/cli.ts list
bun run ts/cli.ts pair http://127.0.0.1:7437/pair/DEMO
bun run ts/cli.ts send "hello"
bun run ts/cli.ts eval "graph summary"
```

## Security model

- Daemon binds to `127.0.0.1` only by default. Anything on the same
  machine that can reach localhost can use the daemon — same trust
  level as `redis-cli`, `psql`, the Docker socket, etc.
- Pairing tokens are random UUIDs, never written to disk by the
  daemon. The CLI persists them in `~/.config/comfy-ai/state.json`
  (mode 0644 by default; consider tightening if your home dir is
  shared).
- The SPA never receives the local agent's API key, and the local
  agent never receives the SPA's API key. They communicate over
  *messages*, not credentials.
- Mixed Content (browser tab on `https://` reaching `ws://localhost`)
  is the one packaging gotcha. For self-hosted ComfyUI on `http://`
  this is a non-issue. For HTTPS-served SPAs (Cloudflare Pages, prod
  cloud) a thin browser extension shim is the planned fix; the
  protocol stays identical.

## License

MIT
