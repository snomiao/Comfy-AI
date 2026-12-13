// Runs one parity case's command against a stand-in for the comfy-ai daemon
// and the browser tab, under bun (it serves WebSockets with Bun.serve):
//
//   bun rs/parity/stand-in.mjs <directory of the case> <command> [args...]
//
// rs/parity/run.sh starts it, from a directory of its own (COMFY_PARITY_DIR),
// so that no .env or bunfig.toml of the case reaches this process. It sets
// the scene up, runs the command in the case's directory with this process's
// standard streams, waits until what the command sent has arrived, writes
// everything it saw to COMFY_PARITY_DIR/log, and ends as the command ended.
// A case prints that log in an `after` line, so that what each
// implementation sent the daemon is compared, and not only what it printed.
//
// The scene is COMFY_PARITY_SCENE, a JSON object:
//
//   "real": true       the daemon is the TypeScript's own: `bun dist/cli.js
//                      serve --port 0 --verbose`, started here, with a
//                      recording proxy in front of it that the command talks
//                      to. "tabs" are browser tabs connected to its /spa:
//     { "id": "s1", "title": "One",          their hello (title left out when absent;
//       "hello": <raw text>,                   or the hello frame exactly as given)
//       "pair": "CODE", "ttlMs": 1000,         a pairing code the tab registers (a ttlMs
//                                              under 100 is waited out: that code has
//                                              expired when the command starts)
//       "onEval": { "stdout": "x", ... },      the evalResult it answers an eval with
//                                              (the opId is added; "raw": text instead)
//       "onSend": [<payload>...],              events it emits on each send it gets
//       "onSubscribe": [<payload>...] }        events it emits once the command has
//                                              subscribed (seen by the proxy)
//   "claim": "CODE"    the stand-in claims this code itself, as `pair` would,
//                      and writes "stateText" to "statePath" with @DAEMON@
//                      (the proxy's URL) and @TOKEN@ (the token) in it
//   "closeTabs": true  the tabs close before the command starts (after the
//                      claim): their sessions, codes and tokens are void
//
//   otherwise the daemon is a fake that answers by rules:
//   "http": { "/pair/abc": { "status": 200, "body": "...", "type": "..." } }
//                      HTTP answers by path (anything else: 404, empty)
//   "refuse": { "status": 401, "body": "invalid token" }
//                      every WebSocket upgrade is answered so
//   "on": { "list": [<reply>...], "open": [...], ... }
//                      what it sends back on each frame of that type (or
//                      right after the upgrade, for "open"). A reply is the raw
//                      text of a frame; "@OPID@" in it is the opId of the
//                      frame answered, "@NOW-90000@" the time 90 s ago in ms
//                      (or "@NOW+5000@", 5 s ahead);
//                      "!close 1000 bye" closes the connection, "!wait 200"
//                      waits that many ms, "!terminate" drops the connection,
//                      "!binary <text>" sends the text as a binary frame.
//
//   "statePath", "stateText"   a state file written before the command runs
//                      (@PORT@, @DAEMON@ and @TOKEN@ replaced)
//
//   In any string of the scene, @REPEAT:<n>:<text>@ is <text> n times,
//   @NEST:<n>@ is n nested empty arrays, and @VERSION@ is the version in
//   package.json (what dist/cli.js names as its own).
//   "stdin": [{ "line": "hi\n", "after": "send" }, ...]
//                      the command's standard input is a pipe from here: each
//                      text is written once the tab has received that many
//                      frames of that type ("after": "send" counts them all),
//                      then the pipe is closed (otherwise the command reads
//                      this process's standard input); "hex": "ff0a" in
//                      place of "line" writes those bytes
//   "limit": 3000      a command still running after that many ms is killed,
//                      and the log says so (exit code 124)
//   "interrupt": "event"   end the command with SIGINT once the proxy has
//                      passed every event of "onSubscribe" on to it
//
// @PORT@ in the command's arguments and in COMFY_AI_DAEMON is replaced by the
// port the command is to talk to. In the log, that port is @PORT@, the real
// daemon's own @DPORT@, every token the daemon issued @TOKEN1@, @TOKEN2@, …,
// any other random (version 4) UUID @UUID@, and a time in ms within ten
// minutes of now @NOW@. Nothing here reaches beyond 127.0.0.1.

import fs from "node:fs";
import path from "node:path";

const [caseDir, program, ...rawArgs] = process.argv.slice(2);
const dir = process.env.COMFY_PARITY_DIR;
const version = JSON.parse(fs.readFileSync(path.resolve(import.meta.dir, "..", "..", "package.json"), "utf8")).version;
// @REPEAT:<n>:<text>@ and @NEST:<n>@ in any string of the scene are <text>
// n times and n nested empty arrays: payloads too large for a variable.
// @VERSION@ is this comfy-ai's version, which rs/parity.json must not name.
const expand = (v) =>
  typeof v === "string"
    ? v.replace(/@REPEAT:(\d+):([^@]*)@/g, (_, n, t) => t.repeat(Number(n))).replace(/@NEST:(\d+)@/g, (_, n) => "[".repeat(Number(n)) + "]".repeat(Number(n))).replace(/@VERSION@/g, version)
    : Array.isArray(v)
      ? v.map(expand)
      : v && typeof v === "object"
        ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, expand(x)]))
        : v;
const scene = expand(JSON.parse(process.env.COMFY_PARITY_SCENE || "{}"));
if (!caseDir || !program || !dir) {
  console.error("usage: COMFY_PARITY_DIR=<dir> COMFY_PARITY_SCENE=<json> bun stand-in.mjs <case dir> <command> [args...]");
  process.exit(2);
}
const repo = path.resolve(import.meta.dir, "..", "..");
// What the command's side saw (its requests, its frames and the answers to
// them, in the order they came), and apart from it what each tab received:
// the order between the two is the daemon's and the system's, not the
// command's.
const lines = [];
const log = (line) => lines.push(line);
const tabLines = [];
const tokens = [];
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
// A hard limit, so that nothing of a case is ever left running.
setTimeout(() => {
  log("stand-in: gave up after 90 s");
  finish(125);
}, 90_000).unref();

let daemon = null;
let daemonPort = 0;
let port = 0;
const children = [];

function normal(text) {
  let out = String(text);
  tokens.forEach((token, i) => {
    out = out.split(token).join(`@TOKEN${i + 1}@`);
  });
  if (daemonPort) out = out.split(`:${daemonPort}`).join(":@DPORT@");
  if (port) out = out.split(`:${port}`).join(":@PORT@");
  out = out.replace(/[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g, "@UUID@");
  const now = Date.now();
  out = out.replace(/\b1\d{12}\b/g, (ms) => (Math.abs(Number(ms) - now) < 600_000 ? "@NOW@" : ms));
  return out;
}
const show = (raw) => JSON.stringify(typeof raw === "string" ? raw : Buffer.from(raw).toString("latin1"));

// ── the tabs (real daemon) ────────────────────────────────────────────────

const received = {};
const waiters = [];
function note(type) {
  received[type] = (received[type] || 0) + 1;
  for (const w of [...waiters]) if ((received[w.type] || 0) >= w.count) {
    waiters.splice(waiters.indexOf(w), 1);
    w.resolve();
  }
}
const receivedAtLeast = (type, count) =>
  (received[type] || 0) >= count ? Promise.resolve() : new Promise((resolve) => waiters.push({ type, count, resolve }));

const tabs = [];
async function openTab(spec, index) {
  const ws = new WebSocket(`ws://127.0.0.1:${daemonPort}/spa`);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", () => reject(new Error(`tab ${index} cannot connect`)), { once: true });
  });
  const tab = { spec, ws, index };
  tabs.push(tab);
  ws.addEventListener("message", (ev) => {
    tabLines.push(`tab${index}< ${show(ev.data)}`);
    let msg = null;
    try {
      msg = JSON.parse(ev.data);
    } catch {}
    if (!msg) return;
    if (msg.type === "eval" && spec.onEval) {
      const reply = spec.onEval.raw !== undefined ? spec.onEval.raw.split("@OPID@").join(msg.opId) : JSON.stringify({ v: 1, type: "evalResult", opId: msg.opId, ...spec.onEval });
      ws.send(reply);
    }
    if (msg.type === "send" && spec.onSend) for (const payload of spec.onSend) ws.send(JSON.stringify({ v: 1, type: "event", payload }));
    note(msg.type);
  });
  ws.send(spec.hello ?? JSON.stringify({ v: 1, type: "hello", sessionId: spec.id, ...(spec.title === undefined ? {} : { title: spec.title }) }));
  if (spec.pair) ws.send(JSON.stringify({ v: 1, type: "pair-request", code: spec.pair, ...(spec.ttlMs === undefined ? {} : { ttlMs: spec.ttlMs }) }));
  // The daemon has the hello and the code once it answers a request made
  // after them: /health counts the sessions.
  for (let i = 0; i < 200; i++) {
    const health = await (await fetch(`http://127.0.0.1:${daemonPort}/health`)).json();
    if (health.sessions >= tabs.length) break;
    await wait(10);
  }
  // A code meant to expire (a ttlMs under 100) has expired before the
  // command starts: the daemon drops a code once its expiresAt is behind
  // Date.now(), and the binary, which starts in a few milliseconds, could
  // otherwise ask within that millisecond where the TypeScript never does.
  if (spec.pair && spec.ttlMs !== undefined && spec.ttlMs < 100) await wait(spec.ttlMs + 25);
}

async function startDaemon() {
  const env = { ...process.env };
  for (const name of Object.keys(env)) if (/^COMFY_/i.test(name)) delete env[name];
  daemon = Bun.spawn(["bun", path.join(repo, "dist", "cli.js"), "serve", "--port", "0", "--verbose"], {
    cwd: dir,
    env,
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
  });
  children.push(daemon);
  const reader = daemon.stderr.getReader();
  const decoder = new TextDecoder();
  let text = "";
  while (!/Press Ctrl\+C to stop\./.test(text)) {
    const { value, done } = await reader.read();
    if (done) throw new Error(`the daemon did not start: ${text}`);
    text += decoder.decode(value);
  }
  daemonPort = Number(/listening on http:\/\/127\.0\.0\.1:(\d+)/.exec(text)[1]);
  daemon.lines = [];
  daemon.rest = text.slice(text.indexOf("Press Ctrl+C to stop.") + "Press Ctrl+C to stop.\n".length);
  (async () => {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      daemon.rest += decoder.decode(value);
    }
  })();
}

// ── the server the command talks to: proxy (real) or fake ─────────────────

let subscribedTabs = null;
let interruptWhen = null;
function fill(reply, frame) {
  const msg = (() => {
    try {
      return JSON.parse(frame);
    } catch {
      return {};
    }
  })();
  return reply.split("@OPID@").join(String(msg?.opId)).replace(/@NOW([-+])(\d+)@/g, (_, sign, ms) => String(Date.now() + (sign === "-" ? -1 : 1) * Number(ms)));
}
async function play(ws, replies, frame) {
  for (const reply of replies) {
    if (reply.startsWith("!wait ")) await wait(Number(reply.slice(6)));
    else if (reply === "!terminate") ws.terminate();
    else if (reply.startsWith("!binary ")) ws.sendBinary(new TextEncoder().encode(fill(reply.slice(8), frame)));
    else if (reply.startsWith("!close")) {
      const [, code, ...reason] = reply.split(" ");
      code ? ws.close(Number(code), reason.join(" ")) : ws.close();
    } else ws.send(fill(reply, frame));
  }
}

function startServer() {
  const server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    async fetch(req, srv) {
      const url = new URL(req.url);
      const target = url.pathname + url.search;
      const upgrade = (req.headers.get("upgrade") || "").toLowerCase() === "websocket";
      if (!upgrade) {
        if (scene.real) {
          const res = await fetch(`http://127.0.0.1:${daemonPort}${target}`, { method: req.method, redirect: "manual" });
          const body = await res.text();
          const issued = /"token":"([^"]+)"/.exec(body);
          if (issued && !tokens.includes(issued[1])) tokens.push(issued[1]);
          log(`http ${req.method} ${target} -> ${res.status} ${body}`);
          return new Response(body, { status: res.status, headers: { "Content-Type": res.headers.get("content-type") || "text/plain" } });
        }
        const answer = scene.http?.[url.pathname];
        log(`http ${req.method} ${target} -> ${answer?.status ?? 404}`);
        if (!answer) return new Response("", { status: 404 });
        return new Response(answer.body ?? "", { status: answer.status ?? 200, headers: { "Content-Type": answer.type ?? "application/json;charset=utf-8", ...(answer.headers || {}) } });
      }
      log(`ws ${target}`);
      if (scene.refuse) return new Response(scene.refuse.body ?? "", { status: scene.refuse.status ?? 401 });
      if (scene.real) {
        // What the daemon answers a plain request to the same address: 401
        // for a token no tab holds, 400 (it cannot upgrade it) otherwise.
        const check = await fetch(`http://127.0.0.1:${daemonPort}${target}`);
        if (check.status === 401) {
          log("ws refused by the daemon: 401");
          return new Response(await check.text(), { status: 401 });
        }
        const upstream = new WebSocket(`ws://127.0.0.1:${daemonPort}${target}`);
        await new Promise((resolve, reject) => {
          upstream.addEventListener("open", resolve, { once: true });
          upstream.addEventListener("error", reject, { once: true });
        });
        if (srv.upgrade(req, { data: { upstream } })) return undefined;
        return new Response("upgrade failed", { status: 400 });
      }
      if (srv.upgrade(req, { data: {} })) return undefined;
      return new Response("upgrade failed", { status: 400 });
    },
    websocket: {
      open(ws) {
        const upstream = ws.data.upstream;
        if (upstream) {
          upstream.addEventListener("message", (ev) => {
            log(`ctl< ${show(ev.data)}`);
            ws.send(ev.data);
            if (interruptWhen && /"type":"event"/.test(ev.data)) interruptWhen.seen();
          });
          upstream.addEventListener("close", (ev) => {
            try {
              ws.close();
            } catch {}
          });
        } else if (scene.on?.open) play(ws, scene.on.open, "{}");
      },
      async message(ws, raw) {
        log(`ctl> ${show(raw)}`);
        const upstream = ws.data.upstream;
        if (upstream) {
          upstream.send(raw);
          if (/"type":"subscribe"/.test(String(raw)) && !subscribedTabs) {
            subscribedTabs = (async () => {
              await wait(200);
              for (const tab of tabs) for (const payload of tab.spec.onSubscribe || []) tab.ws.send(JSON.stringify({ v: 1, type: "event", payload }));
            })();
          }
          return;
        }
        let type = "?";
        try {
          type = JSON.parse(raw).type;
        } catch {}
        if (scene.on?.[type]) await play(ws, scene.on[type], String(raw));
      },
      close(ws, code, reason) {
        // ws.close() in bun sends code 1000 or a close frame without a code
        // (1005 here), by version and timing (1.4.0 on Linux always 1000;
        // 1.4.4 on macOS 1005; 1.4.5 on Linux either): both are the normal
        // end.
        const normal = (code === 1000 || code === 1005) && !reason;
        log(normal ? "ctl close normal" : `ctl close ${code} ${JSON.stringify(reason)}`);
        try {
          ws.data.upstream?.close();
        } catch {}
      },
    },
  });
  return server.port;
}

// ── the command ───────────────────────────────────────────────────────────

let finished = false;
let child = null;
async function finish(code, signal) {
  if (finished) return;
  finished = true;
  if (child && child.exitCode === null && child.signalCode === null) {
    // On Windows the binary waits for the JavaScript it handed back to, as
    // a child of its own: the whole tree goes.
    if (process.platform === "win32") Bun.spawnSync(["taskkill", "/T", "/F", "/PID", String(child.pid)], { stdout: "ignore", stderr: "ignore" });
    child.kill("SIGKILL");
  }
  // What the command sent just before it ended is on its way to the tabs.
  await wait(scene.real ? 400 : 150);
  lines.push(...tabLines);
  if (scene.statePath) {
    let text;
    try {
      text = fs.readFileSync(scene.statePath, "utf8");
    } catch (err) {
      text = `(${err.code})`;
    }
    log(`state: ${text}`);
  }
  for (const tab of tabs) tab.ws.close();
  if (daemon) {
    await wait(100);
    daemon.kill();
    await daemon.exited;
    for (const line of daemon.rest.split("\n")) if (line) log(`daemon: ${line}`);
  }
  fs.writeFileSync(path.join(dir, "log"), lines.map(normal).join("\n") + (lines.length ? "\n" : ""));
  if (signal) process.kill(process.pid, signal);
  process.exit(code ?? 1);
}

try {
  if (scene.real) {
    await startDaemon();
    port = startServer();
    for (const [i, spec] of (scene.tabs || []).entries()) await openTab(spec, i);
    if (scene.claim) {
      const res = await fetch(`http://127.0.0.1:${daemonPort}/pair/${scene.claim}`);
      const body = await res.json();
      if (!body.ok) throw new Error(`cannot claim ${scene.claim}: ${JSON.stringify(body)}`);
      tokens.push(body.token);
    }
    if (scene.closeTabs) {
      for (const tab of tabs) tab.ws.close();
      for (let i = 0; i < 200; i++) {
        const health = await (await fetch(`http://127.0.0.1:${daemonPort}/health`)).json();
        if (health.sessions === 0) break;
        await wait(10);
      }
      tabs.length = 0;
    }
  } else {
    port = startServer();
  }
  if (scene.statePath && scene.stateText !== undefined) {
    const text = scene.stateText
      .split("@DAEMON@")
      .join(`http://127.0.0.1:${port}`)
      .split("@PORT@")
      .join(String(port))
      .split("@TOKEN@")
      .join(tokens[0] ?? "");
    fs.mkdirSync(path.dirname(scene.statePath), { recursive: true });
    fs.writeFileSync(scene.statePath, text);
  }
} catch (err) {
  log(`stand-in: ${err.message}`);
  await finish(125);
}

const env = { ...process.env };
delete env.COMFY_PARITY_SCENE;
delete env.COMFY_PARITY_DIR;
if (env.COMFY_AI_DAEMON) env.COMFY_AI_DAEMON = env.COMFY_AI_DAEMON.split("@PORT@").join(String(port));
const args = rawArgs.map((arg) => arg.split("@PORT@").join(String(port)));
child = Bun.spawn([program, ...args], {
  cwd: caseDir,
  env,
  stdin: scene.stdin ? "pipe" : "inherit",
  stdout: "inherit",
  stderr: "inherit",
});
children.push(child);
if (scene.stdin) {
  (async () => {
    for (const step of scene.stdin) {
      if (step.after) await receivedAtLeast(step.after, step.count ?? 1);
      if (step.wait) await wait(step.wait);
      child.stdin.write(step.hex !== undefined ? Buffer.from(step.hex, "hex") : step.line);
      await child.stdin.flush();
    }
    // Events the tab sent on what it received reach the command first.
    await wait(scene.stdinGrace ?? 500);
    child.stdin.end();
  })();
}
if (scene.interrupt) {
  const expected = tabs.reduce((n, tab) => n + (tab.spec.onSubscribe || []).length, 0);
  let seen = 0;
  interruptWhen = {
    seen() {
      if (++seen === expected) setTimeout(() => child.kill("SIGINT"), scene.interruptGrace ?? 500);
    },
  };
}
if (scene.limit) {
  // A command that would wait for ever: what it did until then is compared.
  setTimeout(() => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    log(`stand-in: the command was still running after ${scene.limit} ms`);
    finish(124);
  }, scene.limit);
}
const code = await child.exited;
await finish(child.signalCode ? null : code, child.signalCode || undefined);
