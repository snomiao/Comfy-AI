#!/usr/bin/env node
// Writes rs/parity.json, the parity cases for comfy-ai (Rust against the
// TypeScript that npm publishes, dist/cli.js run by bun).
//
//   node rs/parity.gen.mjs            rewrite rs/parity.json
//   node rs/parity.gen.mjs --check    fail if rs/parity.json is out of date
//
// How to run the cases (from the repository root, after `bun install`,
// `bun run build:cli` and `cargo build --release --manifest-path rs/Cargo.toml`):
//
//   node <rustify>/templates/parity/parity.mjs --cases rs/parity.json \
//     --ts "sh rs/parity/run.sh bun dist/cli.js" \
//     --rs "env COMFY_AI_PACKAGE_ROOT=$PWD sh rs/parity/run.sh rs/target/release/comfy-ai"
//   node <rustify>/templates/parity/parity.mjs --cases rs/parity.json \
//     --rs "sh rs/parity/run.sh rs/target/release/comfy-ai" \
//     --handback COMFY_AI_PACKAGE_ROOT=dist/cli.js
//
// The first compares everything a case names; COMFY_AI_PACKAGE_ROOT lets the
// binary hand back what it does not answer itself. The second runs the
// binary against a stand-in package and fails unless exactly the cases
// marked `handback` for the system it runs on reached the JavaScript.
// `sh rs/parity/proof.sh <parity.mjs> <binary>` runs both, in lanes side by
// side, and the first again on a terminal, on Linux, macOS or Windows (Git
// Bash): what the CI workflow runs on each.
//
// Stand-ins. No case reaches a real daemon, a browser or the network. A case
// that talks to a daemon has a scene (COMFY_PARITY_SCENE): rs/parity/run.sh
// starts rs/parity/stand-in.mjs, which runs either the TypeScript's own
// daemon (`dist/cli.js serve` on a free port of 127.0.0.1) with stand-in
// browser tabs and a recording proxy in front of it, or a fake daemon that
// answers by rules; the case's `after` line prints what the stand-in saw
// (the HTTP requests, every frame the command sent, the close, what the tabs
// received, the daemon's own log, the state file), so that what each
// implementation asked the daemon is compared, not only what it printed.
// Every case has COMFY_AI_DAEMON set (to a closed port, 127.0.0.1:1, where
// it does not name a stand-in), so that the built-in daemon address,
// 127.0.0.1:7437, where someone's real daemon may run, is never used.
//
// A case that the binary hands back after it has asked the daemon something
// (only reads: a `list`, or a `pair` whose whole answer shows that no token
// was given out: not a JSON object, at a status below 500) reaches the
// stand-in twice on the Rust side; those compare the set of what was asked
// (`sort -u`), not the count.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const flags = new Set(process.argv.slice(2));
const cases = [];
function add(name, args, o = {}) {
  if (cases.some((c) => c.name === name)) throw new Error(`two cases named ${JSON.stringify(name)}`);
  const c = { name, args, ...o };
  cases.push(c);
  return c;
}

// ── scenery ────────────────────────────────────────────────────────────────

const STATE = "<HOME>/.config/comfy-ai/state.json";
const sq = (text) => `'${text.replace(/'/g, `'\\''`)}'`;
/** Shell: write `text` to `file`, its directory made first. */
const put = (file, text) => `mkdir -p "$(dirname "${file}")" && printf '%s' ${sq(text)} > "${file}"`;
const LOG = 'cat "<ROOT>/scene/log"';
/** What the stand-in was asked, once each: for cases the binary hands back after asking. */
const LOG_SET = 'sort -u "<ROOT>/scene/log"';
const SHOW_STATE = `cat "${STATE}"`;
/** The start of each line of the log, and its size: for answers too large to show. */
const LOG_HEAD = 'cut -c1-300 "<ROOT>/scene/log"; wc -c < "<ROOT>/scene/log"';
const scene = (s) => ({ COMFY_PARITY_DIR: "<ROOT>/scene", COMFY_PARITY_SCENE: JSON.stringify(s) });
const DAEMON = "http://127.0.0.1:@PORT@";
const msg = (o) => JSON.stringify({ v: 1, ...o });
const sessions = (list) => msg({ type: "sessions", sessions: list }).replace(/"@NOW([-+]\d+)@"/g, "@NOW$1@");
const result = (o) => msg({ type: "evalResult", opId: "@OPID@", ...o });
/** A fake daemon, with a paired state file naming it. */
const paired = (s = {}, state = { sessionId: "s1", token: "tok-1", daemonUrl: "@DAEMON@", title: "One", pairedAt: 1700000000000 }) => ({
  statePath: STATE,
  stateText: JSON.stringify(state, null, 2) + "\n",
  ...s,
});

// ═══════════════════════════ the command line ═══════════════════════════

add("no command: demandCommand's message", [], { after: [] });
// yargs's own answers: help, the version and its usage errors are the
// binary's for the command lines rs/src/cli.rs takes (plain words, --help
// and --version anywhere, the commands' own options in their plain
// spellings); every other shape goes back.
const HANDBACK_YARGS = "yargs's less common spellings: other options, --, values that start with a dash";
for (const [name, args, back] of [
  ["--help", ["--help"]],
  ["--version", ["--version"]],
  ["help as a command", ["help"]],
  ["serve --help", ["serve", "--help"]],
  ["pair --help", ["pair", "--help"]],
  ["pair <url> help", ["pair", "http://127.0.0.1:1/pair/x", "help"]],
  ["send help", ["send", "help"]],
  ["unknown command", ["nope"]],
  ["unknown option", ["--nope"], true],
  ["logout with an argument", ["logout", "x"]],
  ["pair without a url", ["pair"]],
  ["pair with two urls", ["pair", "a", "b"]],
  ["pair --", ["pair", "--", "x"], true],
  ["send without text", ["send"]],
  ["send -s without a value", ["send", "hi", "-s"], true],
  ["send with an unknown option", ["send", "hi", "-x"], true],
  ["send -s twice", ["send", "hi", "-s", "a", "-s", "b"], true],
  ["send -sa", ["send", "hi", "-sa"], true],
  ["send with two texts", ["send", "a", "b"]],
  ["send with an empty text", ["send", ""], true],
  ["kill with two sessions", ["kill", "a", "b"]],
  ["kill --session", ["kill", "--session", "a"], true],
  ["list with a word", ["list", "x"]],
  ["list --daemon without a value", ["list", "--daemon"], true],
  ["eval -s help", ["eval", "ls", "-s", "help"], true],
  ["the word before the command", ["-s", "a", "send", "hi"], true],
]) {
  add(`argv: ${name}`, args, back ? { handback: HANDBACK_YARGS } : {});
}

// ── help ──
// What yargs prints is laid out for min(80, the terminal's columns): the
// parity runner's terminal has 80.
for (const command of ["", "serve", "pair", "list", "tail", "attach", "send", "eval", "kill", "logout", "upgrade"]) {
  const words = command ? [command] : [];
  add(`help: ${[...words, "--help"].join(" ")}`, [...words, "--help"]);
  add(`help: ${[...words, "help"].join(" ")}`, [...words, "help"]);
}
add("help: --help on a terminal", ["--help"], { tty: true });
add("help: list --help on a terminal", ["list", "--help"], { tty: true });
add("help: --help, stdout a terminal", ["send", "--help"], { tty: "stdout" });
add("help: --help, stderr a terminal", ["--help"], { tty: "stderr" });
for (const [name, args] of [
  ["--help before the command", ["--help", "send"]],
  ["--help after the command's words", ["pair", "a", "b", "--help"]],
  ["--help with an unknown command", ["nope", "--help"]],
  ["help after an unknown command", ["nope", "help"]],
  ["help help", ["help", "help"]],
  ["--version and --help", ["--version", "--help"]],
  ["send --version --help", ["send", "--version", "--help"]],
  ["--help with send's options", ["send", "hi", "-s", "s1", "--help"]],
  ["help after send's options", ["send", "--session=s1", "hi", "help"]],
  ["kill a b help", ["kill", "a", "b", "help"]],
  ["list --daemon=… help", ["list", "--daemon=http://127.0.0.1:1", "help"]],
  ["upgrade --check --help", ["upgrade", "--check", "--help"]],
  ["upgrade --to 1.2.3 help", ["upgrade", "--to", "1.2.3", "help"]],
  ["the command in capitals", ["SEND", "--help"]],
  ["an empty word then help", ["", "help"]],
]) {
  add(`help: ${name}`, args);
}
// list's --daemon shows COMFY_AI_DAEMON as its default.
for (const [name, value] of [
  ["empty: the built-in daemon", ""],
  ["ws: made http:", "ws://127.0.0.1:9"],
  ["one character", "h"],
  ["with a space and quotes", 'http://a "b" c'],
  ["48 characters, the last on the option's line", `http://${"a".repeat(41)}`],
  ["49 characters, on a line of its own", `http://${"a".repeat(42)}`],
  ["56 characters, the last on a line of its own", `http://${"a".repeat(49)}`],
]) {
  add(`help: list --help, COMFY_AI_DAEMON ${name}`, ["list", "--help"], { env: { COMFY_AI_DAEMON: value } });
}
add("help: list --help, COMFY_AI_DAEMON unset", ["list", "--help"], { env: { COMFY_AI_DAEMON: null } });
const WRAPPED = "a --daemon default that cliui wraps, or measures by rules of its own";
add("help: list --help, COMFY_AI_DAEMON of 57 characters goes back", ["list", "--help"], { env: { COMFY_AI_DAEMON: `http://${"a".repeat(50)}` }, handback: WRAPPED });
add("help: list --help, COMFY_AI_DAEMON not ASCII goes back", ["list", "--help"], { env: { COMFY_AI_DAEMON: "http://é漢字" }, handback: WRAPPED });
add("help: list --help, COMFY_AI_DAEMON with a tab goes back", ["list", "--help"], { env: { COMFY_AI_DAEMON: "http://a\tb" }, handback: WRAPPED });
add("help: send --help with COMFY_AI_DAEMON not ASCII", ["send", "--help"], { env: { COMFY_AI_DAEMON: "http://é漢字" } });
add("help: YARGS_DISABLE_WRAP goes back", ["--help"], { env: { YARGS_DISABLE_WRAP: "1" }, handback: "YARGS_DISABLE_WRAP: yargs lays the help out otherwise" });
for (const [name, env] of [
  ["LANG=de_DE.UTF-8", { LANG: "de_DE.UTF-8" }],
  ["LC_ALL=ja_JP.UTF-8", { LC_ALL: "ja_JP.UTF-8" }],
  ["LC_ALL=C", { LC_ALL: "C" }],
  ["LANGUAGE=fr", { LANGUAGE: "fr" }],
  ["LC_ALL empty, LANG=de_DE", { LC_ALL: "", LANG: "de_DE" }],
]) {
  add(`help: ${name}, no translations beside dist/cli.js`, ["--help"], { env });
  add(`usage: ${name}, no translations beside dist/cli.js`, ["nope"], { env });
}
add("help: LANG with a slash goes back", ["--help"], { env: { LANG: "/tmp/x" }, handback: "a locale that may name a translation file elsewhere" });

// ── usage errors (the fail() handler: the message, exit 1) ──
for (const [name, args] of [
  ["two unknown words", ["nope", "x"]],
  ["an unknown word with commands after it", ["nope", "pair", "x", "logout"]],
  ["help before an unknown word", ["help", "nope"]],
  ["the same unknown word twice", ["nope", "nope"]],
  ["a number", ["5"]],
  ["a number yargs could convert", ["1e3"]],
  ["hex", ["0x10"]],
  ["an empty word", [""]],
  ["a blank word", [" "]],
  ["a word with a space", ["a b"]],
  ["white space around a word", [" x "]],
  ["non-ASCII", ["é😀"]],
  ["format codes", ["%s %d %%"]],
  ["a line break", ["a\nb"]],
  ["the command in capitals", ["PAIR", "x"]],
  ["UPGRADE", ["UPGRADE"]],
  ["pair with three words", ["pair", "a", "b", "c"]],
  ["pair with a word twice", ["pair", "a", "b", "b"]],
  ["pair with an empty word after the url", ["pair", "a", ""]],
  ["send with a command after the text", ["send", "hi", "pair"]],
  ["send -s without text", ["send", "-s", "s1"]],
  ["send -s with two texts", ["send", "-s", "s1", "a", "b"]],
  ["eval --session= without a script", ["eval", "--session=s1"]],
  ["eval with two scripts", ["eval", "ls", "pwd"]],
  ["list --daemon and a word", ["list", "--daemon", "http://127.0.0.1:1", "x"]],
  ["list --daemon= and two words", ["list", "--daemon=http://127.0.0.1:1", "x", "y"]],
  ["logout with two words", ["logout", "a", "b"]],
  ["tail with two sessions", ["tail", "a", "b"]],
  ["attach with two sessions", ["attach", "a", "b"]],
  ["serve with a word", ["serve", "x"]],
  ["upgrade with a word", ["upgrade", "x"]],
  ["upgrade --check with a word", ["upgrade", "--check", "x"]],
  ["upgrade --to with a word", ["upgrade", "--to", "1.2.3", "x"]],
  ["help not last", ["pair", "help", "x"]],
]) {
  add(`usage: ${name}`, args);
}
add("usage: on a terminal", ["nope"], { tty: true });
add("usage: stderr a terminal", ["pair"], { tty: "stderr" });
add("usage: stdout a terminal goes back", ["nope"], { tty: "stdout", handback: "stdout a terminal and stderr not: bun decides the colour by TERM and more" });
add("usage: NO_COLOR on a terminal", ["logout", "x"], { tty: true, env: { NO_COLOR: "1" } });
add("usage: FORCE_COLOR", ["logout", "x"], { env: { FORCE_COLOR: "1" } });
add("usage: an unknown option goes back", ["send", "hi", "--frob"], { handback: HANDBACK_YARGS });
add("usage: a negative number goes back", ["logout", "-5"], { handback: HANDBACK_YARGS });
add("usage: -- goes back", ["nope", "--", "x"], { handback: HANDBACK_YARGS });
// The binary runs a plain upgrade line itself (updates.mjs); any other goes
// to dist/cli.js, whose yargs rejects this one before anything is asked.
add("usage: upgrade with an unknown option goes back", ["upgrade", "--bogus"], { handback: HANDBACK_YARGS });
add("usage: upgrade --check=true goes back", ["upgrade", "--check=true", "x"], { handback: HANDBACK_YARGS });

// ── --version ──
// yargs prints the version of the first package.json it finds upwards from
// the directory above the last node_modules in dist/cli.js's real path, or,
// with none in it (a checkout, as here), from the working directory: `unknown`
// where it finds none, or one without a version.
const VERSION_NOT_TEXT = "a version that is not a string: console.log formats it";
add("version: nothing above", ["--version"]);
add("version: on a terminal", ["--version"], { tty: true });
add("version: after a command", ["send", "--version"]);
add("version: with usage errors", ["pair", "a", "b", "--version"]);
add("version: with an unknown command", ["nope", "--version"]);
add("version: a package.json above", ["--version"], { setup: [put("<ROOT>/package.json", '{"name":"above","version":"9.8.7"}')] });
add("version: a package.json here", ["--version"], { files: { "package.json": '{"name":"here","version":"2.0.0-rc.1+b"}' } });
add("version: the nearest wins", ["--version"], { files: { "package.json": '{"version":"1.1.1"}' }, setup: [put("<ROOT>/package.json", '{"version":"2.2.2"}')] });
add("version: a package.json without a version", ["--version"], { files: { "package.json": '{"name":"x"}' }, setup: [put("<ROOT>/package.json", '{"version":"2.2.2"}')] });
add("version: an empty version", ["--version"], { files: { "package.json": '{"version":""}' } });
add("version: a version null", ["--version"], { files: { "package.json": '{"version":null}' } });
add("version: any text", ["--version"], { files: { "package.json": '{"version":"not semver é %s"}' } });
add("version: a version given twice", ["--version"], { files: { "package.json": '{"version":"1.0.0","name":"x","version":"3.0.0"}' }, handback: "bun warns about a key given twice" });
add("version: a version that is a number goes back", ["--version"], { files: { "package.json": '{"version":7}' }, handback: VERSION_NOT_TEXT });
add("version: a version that is true goes back", ["--version"], { files: { "package.json": '{"version":true}' }, handback: VERSION_NOT_TEXT });
add("version: a version 0", ["--version"], { files: { "package.json": '{"version":0}' } });
add("version: a package.json that is an array", ["--version"], { files: { "package.json": "[]" } });
add("version: a working directory with an extension", ["--version"], { env: { COMFY_PARITY_CWD: "<CWD>/dir.d" }, files: { "dir.d/package.json": '{"version":"4.4.4"}', "package.json": '{"version":"5.5.5"}' } });
add("version: a working directory that starts with a dot", ["--version"], { env: { COMFY_PARITY_CWD: "<CWD>/.dir" }, files: { ".dir/package.json": '{"version":"4.4.4"}' } });
// Installed: a copy of the package where a package manager puts it.
const INSTALLED = (dir) => ({ COMFY_PARITY_INSTALL: dir, COMFY_AI_UPDATES: "off" });
add("version: installed, the directory above node_modules has none", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai") });
add("version: installed, the global package.json has no version (bun i -g)", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai"), setup: [put("<ROOT>/g/package.json", '{"dependencies":{"comfy-ai":"latest"}}')] });
add("version: installed, a version above node_modules", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai"), setup: [put("<ROOT>/package.json", '{"version":"6.0.0"}')] });
add("version: installed, a directory with an extension above node_modules", ["--version"], { env: INSTALLED("<ROOT>/g.d/node_modules/comfy-ai"), setup: [put("<ROOT>/g.d/package.json", '{"version":"7.0.0"}'), put("<ROOT>/package.json", '{"version":"6.0.0"}')] });
add("version: installed, node_modules inside a name", ["--version"], { env: INSTALLED("<ROOT>/my_node_modules_x/comfy-ai"), setup: [put("<ROOT>/package.json", '{"version":"6.0.0"}')] });
add("version: installed, the last node_modules counts", ["--version"], { env: INSTALLED("<ROOT>/a/node_modules/b/node_modules/comfy-ai"), setup: [put("<ROOT>/a/node_modules/b/package.json", '{"version":"8.0.0"}'), put("<ROOT>/a/package.json", '{"version":"9.0.0"}')] });
add("version: installed, package.json a directory", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai"), setup: ['mkdir -p "<ROOT>/g/package.json"', put("<ROOT>/package.json", '{"version":"6.0.0"}')] });
add("version: installed, a package.json that is not JSON", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai"), setup: [put("<ROOT>/g/package.json", "{not json")] });
add("version: installed, a package.json with a byte order mark", ["--version"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai"), setup: [put("<ROOT>/g/package.json", '﻿{"version":"1.0.0"}')] });
add("help: installed", ["pair", "--help"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai") });
add("usage: installed", ["nope"], { env: INSTALLED("<ROOT>/g/node_modules/comfy-ai") });
// y18n reads <dist/cli.js>/../../../locales/<locale>.json: here
// <ROOT>/g/node_modules/locales.
const TRANSLATED = "translations beside dist/cli.js: yargs speaks the locale's language";
const GERMAN = put("<ROOT>/g/node_modules/locales/de.json", JSON.stringify({ "Show help": "Hilfe anzeigen", "Unknown argument: %s": { one: "Unbekanntes Argument: %s", other: "Unbekannte Argumente: %s" } }));
add("help: installed, translations beside it go back", ["--help"], { env: { LANG: "de_DE.UTF-8", ...INSTALLED("<ROOT>/g/node_modules/comfy-ai") }, setup: [GERMAN], handback: TRANSLATED });
add("usage: installed, translations beside it go back", ["nope"], { env: { LANG: "de_DE.UTF-8", ...INSTALLED("<ROOT>/g/node_modules/comfy-ai") }, setup: [GERMAN], handback: TRANSLATED });
add("version: installed, translations beside it", ["--version"], { env: { LANG: "de_DE.UTF-8", ...INSTALLED("<ROOT>/g/node_modules/comfy-ai") }, setup: [GERMAN] });

// Not ported: the daemon.
add("serve --port 0 is handed back (the daemon is not ported)", ["serve", "--port", "0"], {
  handback: "the daemon is not ported",
  env: scene({ limit: 1500 }),
  after: [LOG],
  // The port it was given by the system, which is new on every run.
  normalize: [["127\\.0\\.0\\.1:[0-9]+", "127.0.0.1:<PORT>"]],
});

// ═══════════════════════════ what bun does first ═══════════════════════════

const BUN_FILES = "bun reads it before the program starts (.env files, bunfig.toml, a package.json or tsconfig.json it would complain about)";
add("startup: .env in the directory", ["logout"], { files: { ".env": "COMFY_AI_CONFIG_DIR=from-env\n" }, after: ["ls -a from-env"], handback: BUN_FILES });
add("startup: .env.local in the directory", ["logout"], { files: { ".env.local": "COMFY_AI_CONFIG_DIR=from-env\n" }, after: ["ls -a from-env"], handback: BUN_FILES });
add("startup: .env.development in the directory", ["logout"], { files: { ".env.development": "X=1\n" }, handback: BUN_FILES });
add("startup: .env.development.local in the directory", ["logout"], { files: { ".env.development.local": "X=1\n" }, handback: BUN_FILES });
add("startup: .env.production is not read", ["logout"], { files: { ".env.production": "COMFY_AI_CONFIG_DIR=from-env\n" }, after: ["ls -a", SHOW_STATE] });
add("startup: .envrc is not read", ["logout"], { files: { ".envrc": "export COMFY_AI_CONFIG_DIR=from-env\n" }, after: ["ls -a", SHOW_STATE] });
add("startup: bunfig.toml in the directory", ["logout"], { files: { "bunfig.toml": "[run]\n" }, handback: BUN_FILES });
add("startup: ~/.bunfig.toml", ["logout"], { setup: [put("<HOME>/.bunfig.toml", "[run]\n")], handback: BUN_FILES });
add("startup: a package.json bun cannot read", ["logout"], { files: { "package.json": "{bad" }, handback: BUN_FILES });
add("startup: a package.json above that bun cannot read", ["logout"], { setup: [put("<ROOT>/package.json", "{bad")], handback: BUN_FILES });
add("startup: a tsconfig.json bun cannot read", ["logout"], { files: { "tsconfig.json": "{bad" }, handback: BUN_FILES });
add("startup: a tsconfig.json with a comment (bun reads it)", ["logout"], { files: { "tsconfig.json": "// c\n{}" }, handback: BUN_FILES });
add("startup: a package.json with a type bun warns about", ["logout"], { files: { "package.json": '{"type":"weird"}' }, handback: BUN_FILES });
add("startup: a package.json with exports", ["logout"], { files: { "package.json": '{"exports":"./x.js"}' }, handback: BUN_FILES });
add("startup: a plain package.json", ["logout"], { files: { "package.json": '{"name":"x","version":"1.0.0","type":"module","scripts":{"a":"b"}}\n' }, after: [SHOW_STATE] });
add("startup: a plain package.json above", ["logout"], { setup: [put("<ROOT>/package.json", '{"name":"above","private":true}')], after: [SHOW_STATE] });
add("startup: a plain tsconfig.json", ["logout"], { files: { "tsconfig.json": '{"compilerOptions":{"strict":true}}' }, after: [SHOW_STATE] });
add("startup: a jsconfig.json that is an array", ["logout"], { files: { "jsconfig.json": "[]" }, after: [SHOW_STATE] });
const BUN_VARS = "a variable meant for bun or node";
add("startup: NODE_ENV", ["logout"], { env: { NODE_ENV: "production" }, handback: BUN_VARS });
add("startup: BUN_OPTIONS", ["logout"], { env: { BUN_OPTIONS: "--silent" }, handback: BUN_VARS });
add("startup: BUN_CONFIG_VERBOSE_FETCH", ["list", "--daemon", DAEMON], { env: { BUN_CONFIG_VERBOSE_FETCH: "curl", ...scene({ on: { list: [sessions([])] } }) }, after: [LOG], handback: BUN_VARS });
add("startup: NODE_DEBUG", ["logout"], { env: { NODE_DEBUG: "fs" }, handback: BUN_VARS });
add("startup: BUN_INSTALL is the installer's", ["logout"], { env: { BUN_INSTALL: "<HOME>/.bun" }, after: [SHOW_STATE] });
add("startup: a proxy variable", ["list", "--daemon", DAEMON], { env: { HTTP_PROXY: "http://127.0.0.1:1", ...scene({ on: { list: [sessions([])] } }) }, after: [LOG], handback: "bun's fetch and WebSocket may use a proxy" });
add("startup: no_proxy", ["send", "hi", "-s", "s1"], {
  env: { no_proxy: "*", COMFY_AI_DAEMON: DAEMON, ...scene({}) },
  after: [LOG],
  handback: "bun's fetch and WebSocket may use a proxy",
  skip: { win32: "bun on Windows keeps no_proxy to itself: the stand-in, a bun, does not pass it on to the command" },
});

// ═══════════════════════════ logout and the state file ═══════════════════════════

add("logout: no state yet", ["logout"], { after: [SHOW_STATE, 'ls -a "<HOME>/.config/comfy-ai"'] });
add("logout: over a paired state", ["logout"], { setup: [put(STATE, JSON.stringify({ sessionId: "s1", token: "t", daemonUrl: "http://127.0.0.1:1", pairedAt: 1 }, null, 2) + "\n")], after: [SHOW_STATE] });
add("logout: over a file that is not JSON", ["logout"], { setup: [put(STATE, "not json at all, and longer than {}\n")], after: [SHOW_STATE] });
add("logout: COMFY_AI_CONFIG_DIR, made", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg/deeper" }, after: ["cat cfg/deeper/state.json", "ls -a cfg cfg/deeper", 'ls -a "<HOME>"/.config 2>&1 | grep -c comfy || true'] });
add("logout: COMFY_AI_CONFIG_DIR empty is the current directory", ["logout"], {
  env: { COMFY_AI_CONFIG_DIR: "" },
  after: ["cat state.json"],
  handback: { win32: "bun's mkdirSync('.', { recursive: true }) fails with EEXIST on Windows (bun 1.4.2)" },
});
add("logout: COMFY_AI_CONFIG_DIR an existing relative directory", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "cfg" }, files: { "cfg/keep": "x" }, after: ["cat cfg/state.json", "ls -a cfg"] });
add("logout: COMFY_AI_CONFIG_DIR that ends at the current directory", ["logout"], {
  env: { COMFY_AI_CONFIG_DIR: "a/.." },
  after: ["cat state.json", "ls -a"],
  handback: { win32: "bun's mkdirSync('.', { recursive: true }) fails with EEXIST on Windows (bun 1.4.2)" },
});
add("logout: COMFY_AI_CONFIG_DIR relative", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "a/../b/./c" }, after: ["cat b/c/state.json", "ls -a"] });
add("logout: COMFY_AI_CONFIG_DIR with .. through a directory that is not there", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "gone/../here" }, after: ["cat here/state.json", "ls -a"] });
add("logout: COMFY_AI_CONFIG_DIR a file", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/afile" }, files: { afile: "x" }, after: ["cat afile"], handback: "mkdir fails: bun's own words" });
add("logout: state.json a directory", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg" }, setup: ["mkdir -p cfg/state.json"], after: ["ls -a cfg/state.json"], handback: "the write fails: bun's own words" });
add("logout: state.json a link to a file", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg" }, setup: ["mkdir cfg && printf x > target && ln -s ../target cfg/state.json"], after: ["cat target", "ls -l cfg | grep -c 'state.json -> ../target'"] });
add("logout: new file and directories under umask 000", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/m/n", COMFY_PARITY_UMASK: "000" }, after: ["ls -ld m m/n m/n/state.json | cut -c1-10"] });
add("logout: new file under umask 077", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/m", COMFY_PARITY_UMASK: "077" }, after: ["ls -ld m m/state.json | cut -c1-10"] });
add("logout: an existing file keeps its mode", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/m" }, setup: ["mkdir m && printf '{\"a\":1}' > m/state.json && chmod 600 m/state.json"], after: ["ls -l m/state.json | cut -c1-10", "cat m/state.json"] });
add("logout: on a terminal", ["logout"], { tty: true, after: [SHOW_STATE] });

// ═══════════════════════════ which session ═══════════════════════════

for (const cmd of [["send", "hi"], ["eval", "ls"], ["kill"]]) {
  const name = cmd[0];
  add(`${name}: no state, no session`, cmd);
  add(`${name}: no session on a terminal`, cmd, { tty: true });
  add(`${name}: state without a sessionId`, cmd, { setup: [put(STATE, '{"token":"t","daemonUrl":"http://127.0.0.1:1"}')] });
  add(`${name}: a sessionId that is empty`, cmd, { setup: [put(STATE, '{"sessionId":""}')] });
  add(`${name}: a sessionId 0`, cmd, { setup: [put(STATE, '{"sessionId":0}')] });
  add(`${name}: a sessionId false`, cmd, { setup: [put(STATE, '{"sessionId":false,"daemonUrl":5}')] });
  add(`${name}: a sessionId null`, cmd, { setup: [put(STATE, '{"sessionId":null}')] });
  add(`${name}: state that is not JSON`, cmd, { setup: [put(STATE, '{"sessionId":"s1",}')] });
  add(`${name}: state that is an array`, cmd, { setup: [put(STATE, '["s1"]')] });
  add(`${name}: state that is a directory`, cmd, { setup: [`mkdir -p "${STATE}"`] });
  add(`${name}: state with a byte order mark`, cmd, { setup: [put(STATE, '﻿{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1"}')] });
  add(`${name}: state null`, cmd, { setup: [put(STATE, "null")], handback: "`state.daemonUrl` of null throws, in bun's words" });
  add(`${name}: no session, in COMFY_AI_CONFIG_DIR`, cmd, { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg" }, files: { "cfg/state.json": '{"sessionId":""}' } });
}

// ═══════════════════════════ pair ═══════════════════════════

add("pair: not an http URL", ["pair", "not-a-url"]);
add("pair: not an http URL, on a terminal", ["pair", "not-a-url"], { tty: true });
add("pair: not an http URL, stderr a terminal", ["pair", "not-a-url"], { tty: "stderr" });
add("pair: not an http URL, stdout a terminal", ["pair", "not-a-url"], { tty: "stdout", handback: "stdout a terminal and stderr not: bun decides the colour by TERM and more" });
add("pair: not an http URL, NO_COLOR on a terminal", ["pair", "not-a-url"], { tty: true, env: { NO_COLOR: "1" } });
add("pair: not an http URL, FORCE_COLOR", ["pair", "not-a-url"], { env: { FORCE_COLOR: "1" } });
add("pair: not an http URL, FORCE_COLOR=0 on a terminal", ["pair", "not-a-url"], { tty: true, env: { FORCE_COLOR: "0" } });
add("pair: an unusual NO_COLOR", ["pair", "not-a-url"], { tty: true, env: { NO_COLOR: "maybe" }, handback: "a NO_COLOR value whose meaning to bun was not tried" });
add("pair: trimmed", ["pair", "  ftp://x  "]);
add("pair: JavaScript's white space trimmed", ["pair", "　 ﻿what \t"]);
add("pair: U+0085 is not white space to JavaScript", ["pair", "\u0085what"]);
add("pair: upper-case HTTP", ["pair", "HTTP://127.0.0.1:1/pair/x"]);
add("pair: quotes and non-ASCII in the message", ["pair", `"x" 'y' é 😀 \\n`]);
add("pair: https goes back", ["pair", "https://127.0.0.1:1/pair/x"], { handback: "https: TLS is not ported" });
add("pair: httpx goes back", ["pair", "httpx"], { handback: "a URL fetch would refuse in bun's words" });
add("pair: another host goes back", ["pair", "http://0.0.0.0:1/pair/x"], { handback: "only this machine's daemon is ported" });
add("pair: a query goes back", ["pair", `${DAEMON}/pair/c?x=1`], { env: scene({ http: { "/pair/c": { status: 200, body: '{"ok":true,"sessionId":"s","token":"t"}' } } }), after: [LOG], handback: "URL parsing beyond the plain spelling" });
add("pair: nothing listens", ["pair", "http://127.0.0.1:1/pair/x"], { handback: "bun's fetch reports a failed connection in its own words" });

const realPair = (tabs, o = {}) => ({ real: true, tabs, statePath: STATE, ...o });
add("pair: claims a code from the daemon", ["pair", `${DAEMON}/pair/CODE1`], { env: scene(realPair([{ id: "s1", title: "Tab One", pair: "CODE1" }])), after: [LOG] });
add("pair: a tab without a title", ["pair", `${DAEMON}/pair/C2`], { env: scene(realPair([{ id: "sess-2", pair: "C2" }])), after: [LOG] });
add("pair: through localhost", ["pair", "http://localhost:@PORT@/pair/C3"], { env: scene(realPair([{ id: "s3", title: "Three", pair: "C3" }])), after: [LOG] });
add("pair: a URL with spaces around it", ["pair", ` ${DAEMON}/pair/C4 `], { env: scene(realPair([{ id: "s4", title: "Four", pair: "C4" }])), after: [LOG] });
add("pair: over an earlier pairing", ["pair", `${DAEMON}/pair/C5`], { env: scene(realPair([{ id: "s5", title: "Five", pair: "C5" }], { stateText: '{"sessionId":"old","token":"old","extra":true}\n' })), after: [LOG] });
add("pair: into COMFY_AI_CONFIG_DIR", ["pair", `${DAEMON}/pair/C6`], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg", ...scene({ ...realPair([{ id: "s6", title: "Six", pair: "C6" }]), statePath: "<CWD>/cfg/state.json" }) }, after: [LOG, "ls -a cfg"] });
add("pair: a title with quotes and non-ASCII", ["pair", `${DAEMON}/pair/C7`], { env: scene(realPair([{ id: "s7", title: 'He said "hi"\n\té 😀', pair: "C7" }])), after: [LOG] });
add("pair: an unknown code", ["pair", `${DAEMON}/pair/NOPE`], { env: scene(realPair([{ id: "s1", title: "One", pair: "CODE1" }])), after: [LOG] });
add("pair: no code", ["pair", `${DAEMON}/pair/`], { env: scene(realPair([{ id: "s1", pair: "CODE1" }])), after: [LOG] });
add("pair: a code that has expired", ["pair", `${DAEMON}/pair/OLD`], { env: scene(realPair([{ id: "s1", pair: "OLD", ttlMs: 1 }])), after: [LOG] });
add("pair: a code whose tab has closed", ["pair", `${DAEMON}/pair/GONE`], { env: scene(realPair([{ id: "s1", pair: "GONE" }], { closeTabs: true })), after: [LOG] });
add("pair: the daemon's /health", ["pair", `${DAEMON}/health`], { env: scene(realPair([{ id: "s1" }])), after: [LOG] });
// res.json()'s words for what is not JSON change with bun's version
// ("Failed to parse JSON" in 1.4.0, JavaScriptCore's "JSON Parse error: …"
// in 1.4.2 and 1.4.4): such an answer below 500 goes back.
const NOT_JSON = "an answer that is not JSON: res.json()'s words change with bun's version";
add("pair: the daemon's banner (not JSON) goes back", ["pair", `${DAEMON}/`], { env: scene(realPair([])), after: [LOG_SET], handback: NOT_JSON });
add("pair: into the current directory (COMFY_AI_CONFIG_DIR empty)", ["pair", `${DAEMON}/pair/C9`], {
  env: { COMFY_AI_CONFIG_DIR: "", ...scene({ ...realPair([{ id: "s9", title: "Nine", pair: "C9" }]), statePath: "<CWD>/state.json" }) },
  after: [LOG],
  handback: { win32: "bun's mkdirSync('.', { recursive: true }) fails with EEXIST on Windows (bun 1.4.2)" },
});
add("pair: no state directory yet, made", ["pair", `${DAEMON}/pair/C8`], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/a/b/c", ...scene({ ...realPair([{ id: "s8", title: "Eight", pair: "C8" }]), statePath: "<CWD>/a/b/c/state.json" }) }, after: [LOG, "ls -a a/b"] });

const fakePair = (status, body, o = {}) => scene({ statePath: STATE, http: { "/pair/x": { status, body } }, ...o });
for (const [name, status, body] of [
  ["success, the session id for a name", 200, '{"ok":true,"sessionId":"s9","token":"t9"}'],
  ["success, title null", 200, '{"ok":true,"sessionId":"s9","token":"t9","title":null}'],
  ["success, a title that is an object", 200, '{"ok":true,"sessionId":5,"token":"t","title":{"b":[1,"x",null,true],"2":{},"a":[],"1":-0.5}}'],
  ["success, numbers", 200, '{"ok":1,"sessionId":1e21,"token":12345678901234,"title":-1.5e-7}'],
  ["success, nothing else", 200, '{"ok":"yes"}'],
  ["success with an error field", 201, '{"ok":true,"error":"e","sessionId":"s","token":"t"}'],
  ["success, white space and escapes", 200, ' \r\n{"ok" : true , "sessionId":"a\\u00e9\\ud83d\\ude00\\n\\"","token":"\\/t"} \n'],
  ["success, a key given twice", 200, '{"ok":true,"sessionId":"first","token":"t","sessionId":"second"}'],
  ["ok false", 200, '{"ok":false,"error":"nope"}'],
  ["ok false, no error", 200, '{"ok":false}'],
  ["404 with ok true", 404, '{"ok":true,"error":5}'],
  ["404, nothing", 404, "{}"],
  ["404, error null", 404, '{"error":null}'],
  ["500, error an array", 500, '{"error":[1,null,"x",[2,3]]}'],
  ["503, error an object", 503, '{"error":{"a":1}}'],
  ["400, error with a newline", 400, '{"ok":false,"error":"two\\nlines"}'],
]) {
  add(`pair: a server answering ${name}`, ["pair", `${DAEMON}/pair/x`], { env: fakePair(status, body), after: [LOG] });
}
for (const [name, status, body] of [
  ["not JSON", 200, "not json"],
  ["a trailing comma", 200, '{"ok":true,}'],
  ["white space only", 404, " \n"],
]) {
  add(`pair: a server answering ${name} goes back`, ["pair", `${DAEMON}/pair/x`], { env: fakePair(status, body), after: [LOG_SET], handback: NOT_JSON });
}
for (const [name, status, body] of [
  ["an array", 200, "[]"],
  ["null", 404, "null"],
  ["a string", 200, '"x"'],
  ["nothing", 200, ""],
  ["a redirect", 302, ""],
]) {
  add(`pair: a server answering ${name} goes back`, ["pair", `${DAEMON}/pair/x`], { env: fakePair(status, body), after: [LOG_SET], handback: "an answer no comfy-ai daemon gives: bun's own words" });
}

// ═══════════════════════════ list ═══════════════════════════

const fakeList = (replies, o = {}) => scene({ on: { list: replies }, ...o });
add("list: no tabs", ["list", "--daemon", DAEMON], { env: fakeList([sessions([])]), after: [LOG] });
add("list: no tabs, --daemon=", ["list", `--daemon=${DAEMON}`], { env: fakeList([sessions([])]), after: [LOG] });
add("list: tabs, titles and ages", ["list", "--daemon", DAEMON], {
  env: fakeList([sessions([{ id: "a", title: "Tab A", openedAt: "@NOW-90000@" }, { id: "b", openedAt: "@NOW-1500@" }, { id: "c", title: null, openedAt: "@NOW-3600000@" }, { id: "d", title: "", openedAt: "@NOW+5000@" }])]),
  after: [LOG],
});
add("list: odd values", ["list", "--daemon", DAEMON], {
  env: fakeList([sessions([{ id: 7, title: 5.5, openedAt: "@NOW-2000@" }, { title: true, openedAt: "@NOW-2000@" }, { id: [1, [2, null]], title: { x: 1 } }, { id: "é😀 ", title: "a\tb", openedAt: "@NOW-100@" }])]),
  after: [LOG],
});
add("list: format codes and a lone surrogate in the lines", ["list", "--daemon", DAEMON], {
  env: fakeList([sessions([{ id: "%s %d %% %c", title: "%o %j", openedAt: "@NOW-2000@" }]).replace(/\]\}$/, ',{"id":"x\\ud800y","title":"\\udfff","openedAt":@NOW-2000@}]}')]),
  after: [LOG],
});
add("list: an openedAt far away", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "z", openedAt: -1e300 }, { id: "y", openedAt: 1e300 }])]), after: [LOG] });
add("list: frames it ignores first", ["list", "--daemon", DAEMON], {
  env: fakeList(["not json", "null", "[]", "5", msg({ type: "event" }), JSON.stringify({ v: 2, type: "sessions", sessions: [{ id: "wrong" }] }), JSON.stringify({ type: "sessions", sessions: [{ id: "nov" }] }), JSON.stringify({ v: "1", type: "sessions", sessions: [] }), sessions([{ id: "right", openedAt: "@NOW-2000@" }])]),
  after: [LOG],
});
add("list: the answer as a binary frame", ["list", "--daemon", DAEMON], { env: fakeList([`!binary ${sessions([{ id: "bin", openedAt: "@NOW-2000@" }])}`]), after: [LOG] });
add("list: sessions that is not a list goes back", ["list", "--daemon", DAEMON], { env: fakeList([msg({ type: "sessions", sessions: "ab" })], { limit: 10000 }), after: [LOG_SET], handback: "an answer no comfy-ai daemon gives" });
add("list: a session that is not an object goes back", ["list", "--daemon", DAEMON], { env: fakeList([msg({ type: "sessions", sessions: [5, "x"] })], { limit: 10000 }), after: [LOG_SET], handback: "an answer no comfy-ai daemon gives" });
add("list: the daemon closes without an answer: it waits", ["list", "--daemon", DAEMON], { env: fakeList(["!close 1000 bye"], { limit: 2500 }), after: [LOG] });
add("list: the daemon never answers: it waits", ["list", "--daemon", DAEMON], { env: fakeList([], { limit: 2500 }), after: [LOG] });
add("list: the upgrade refused", ["list", "--daemon", DAEMON], { env: scene({ refuse: { status: 401, body: "invalid token" } }), after: [LOG] });
add("list: the upgrade answered 200", ["list", "--daemon", DAEMON], { env: scene({ refuse: { status: 200, body: "hello" } }), after: [LOG] });
add("list: nothing listens", ["list", "--daemon", "http://127.0.0.1:1"]);
add("list: nothing listens, on a terminal", ["list", "--daemon", "http://127.0.0.1:1"], { tty: true });
add("list: COMFY_AI_DAEMON", ["list"], { env: { COMFY_AI_DAEMON: DAEMON, ...fakeList([sessions([{ id: "env", openedAt: "@NOW-2000@" }])]) }, after: [LOG] });
add("list: COMFY_AI_DAEMON as ws:", ["list"], { env: { COMFY_AI_DAEMON: "ws://127.0.0.1:@PORT@", ...fakeList([sessions([])]) }, after: [LOG] });
add("list: COMFY_AI_DAEMON as wss: goes back", ["list"], { env: { COMFY_AI_DAEMON: "wss://127.0.0.1:1" }, handback: "https: TLS is not ported" });
add("list: COMFY_AI_DAEMON with a path", ["list"], { env: { COMFY_AI_DAEMON: `${DAEMON}/some/path/`, ...fakeList([sessions([])]) }, after: [LOG] });
add("list: the paired daemon", ["list"], { env: { COMFY_AI_DAEMON: "http://127.0.0.1:1", ...scene(paired({ on: { list: [sessions([{ id: "paired", openedAt: "@NOW-2000@" }])] } })) }, after: [LOG] });
add("list: --daemon as the default lets the paired daemon win", ["list", "--daemon", "http://127.0.0.1:1"], { env: { COMFY_AI_DAEMON: "http://127.0.0.1:1", ...scene(paired({ on: { list: [sessions([])] } })) }, after: [LOG] });
add("list: --daemon wins over the paired daemon", ["list", "--daemon", DAEMON], { env: scene(paired({ on: { list: [sessions([])] } }, { daemonUrl: "http://127.0.0.1:1" })), after: [LOG] });
add("list: state that is not JSON", ["list"], { env: { COMFY_AI_DAEMON: DAEMON, ...fakeList([sessions([])], { statePath: STATE, stateText: '{"daemonUrl":"http://127.0.0.1:1",}' }) }, after: [LOG] });
add("list: a daemon URL in upper case goes back", ["list", "--daemon", "HTTP://127.0.0.1:1"], { handback: "URL parsing beyond the plain spelling" });
add("list: a daemon URL that is not one goes back", ["list", "--daemon", "nope"], { handback: "new URL() throws, in bun's words" });
add("list: a daemon elsewhere goes back", ["list", "--daemon", "http://0.0.0.0:1"], { handback: "only this machine's daemon is ported" });
add("list: the TypeScript daemon with two tabs", ["list", "--daemon", DAEMON], {
  env: scene({ real: true, tabs: [{ id: "s1", title: "First" }, { id: "s2" }] }),
  after: [LOG],
  // The tabs opened a moment before: how many seconds, on a busy machine,
  // is not the command's. (A terminal ends the line with CR LF.)
  normalize: [["  \\+[0-9]+s(\\r?\\n)", "  +<AGE>s$1"]],
});
add("list: the TypeScript daemon, no tabs", ["list", "--daemon", DAEMON], { env: scene({ real: true, tabs: [] }), after: [LOG] });

// ═══════════════════════════ send and kill ═══════════════════════════

for (const [cmd, args] of [["send", ["send", "hello"]], ["kill", ["kill"]]]) {
  add(`${cmd}: the paired session`, args, { env: scene(paired()), after: [LOG] });
  add(`${cmd}: on a terminal`, args, { env: scene(paired()), after: [LOG], tty: true });
  add(`${cmd}: the token in the query, encoded`, args, { env: scene(paired({}, { sessionId: "s1", token: "a b/é+&=?", daemonUrl: "@DAEMON@" })), after: [LOG] });
  add(`${cmd}: an empty token is left out`, args, { env: scene(paired({}, { sessionId: "s1", token: "", daemonUrl: "@DAEMON@" })), after: [LOG] });
  add(`${cmd}: no token`, args, { env: scene(paired({}, { sessionId: "s1", daemonUrl: "@DAEMON@" })), after: [LOG] });
  add(`${cmd}: a token that is a number goes back`, args, { env: scene(paired({}, { sessionId: "s1", token: 5, daemonUrl: "@DAEMON@" })), after: [LOG], handback: "a state file this port does not read" });
  add(`${cmd}: a session id that is a number goes back`, args, { env: scene(paired({}, { sessionId: 5, token: "t", daemonUrl: "@DAEMON@" })), after: [LOG], handback: "a state file this port does not read" });
  add(`${cmd}: the daemon URL with a path`, args, { env: scene(paired({}, { sessionId: "s1", token: "t", daemonUrl: "@DAEMON@/x/y?" })), after: [LOG], handback: "URL parsing beyond the plain spelling" });
  add(`${cmd}: the daemon URL with a path, plain`, args, { env: scene(paired({}, { sessionId: "s1", token: "t", daemonUrl: "@DAEMON@/x/y/" })), after: [LOG] });
  add(`${cmd}: the daemon URL in upper case goes back`, args, { env: scene(paired({}, { sessionId: "s1", token: "t", daemonUrl: "http://LOCALHOST:@PORT@" })), after: [LOG], handback: "URL parsing beyond the plain spelling" });
  add(`${cmd}: the daemon URL empty goes back`, args, { env: scene(paired({}, { sessionId: "s1", daemonUrl: "" })), after: [LOG], handback: "new URL() throws, in bun's words" });
  add(`${cmd}: through localhost`, args, { env: scene(paired({}, { sessionId: "s1", token: "t", daemonUrl: "http://localhost:@PORT@" })), after: [LOG] });
  add(`${cmd}: COMFY_AI_DAEMON when the state names none`, args, { env: { COMFY_AI_DAEMON: DAEMON, ...scene(paired({}, { sessionId: "s1", token: "t" })) }, after: [LOG] });
  add(`${cmd}: the state's daemon over COMFY_AI_DAEMON`, args, { env: { COMFY_AI_DAEMON: "http://127.0.0.1:1", ...scene(paired()) }, after: [LOG] });
  add(`${cmd}: the upgrade refused`, args, { env: scene(paired({ refuse: { status: 401, body: "invalid token" } })), after: [LOG] });
  add(`${cmd}: nothing listens`, args, { setup: [put(STATE, '{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1"}')] });
  add(`${cmd}: the daemon answers with an error, unheard`, args, { env: scene(paired({ on: { send: [msg({ type: "error", message: "unknown session: s1" })], abort: [msg({ type: "error", message: "x" })] } })), after: [LOG] });
}
add("send: -s names the session", ["send", "hi", "-s", "other"], { env: scene(paired()), after: [LOG] });
add("send: --session= before the text", ["send", "--session=other", "hi"], { env: scene(paired()), after: [LOG] });
add("send: --session names the session", ["send", "hi", "--session", "other"], { env: scene(paired()), after: [LOG] });
add("send: -s with no state", ["send", "hi", "-s", "s1"], { env: { COMFY_AI_DAEMON: DAEMON, ...scene({}) }, after: [LOG] });
add("send: text that JSON escapes", ["send", 'he said "hi"\n\t\u0001\u007f\\ é 😀  '], { env: scene(paired()), after: [LOG] });
add("send: text that looks like a number", ["send", "42"], { env: scene(paired()), after: [LOG] });
add("send: text that looks like true", ["send", "true", "-s", "0x10"], { env: scene(paired()), after: [LOG] });
add("kill: names the session", ["kill", "other"], { env: scene(paired()), after: [LOG] });
add("kill: a session that looks like a number", ["kill", "007"], { env: scene(paired()), after: [LOG] });
add("kill: format codes in the session", ["kill", "%s %d %%"], { env: scene(paired()), after: [LOG] });
add("send: text with white space around it is sent as it is", ["send", "  two  words \t"], { env: scene(paired()), after: [LOG] });
add("pair: format codes in the message", ["pair", "%s %d %%"]);

// Against the TypeScript daemon, with a tab paired the way `pair` does it.
const realPaired = (tabs, o = {}) => scene({ real: true, tabs, claim: "PAIR", statePath: STATE, stateText: JSON.stringify({ sessionId: "tab-1", token: "@TOKEN@", daemonUrl: "@DAEMON@", title: "Tab", pairedAt: 1700000000000 }, null, 2) + "\n", ...o });
const TAB = { id: "tab-1", title: "Tab", pair: "PAIR" };
add("send: reaches the tab through the daemon", ["send", "hello there"], { env: realPaired([TAB]), after: [LOG] });
add("send: to another tab with the paired token", ["send", "hi", "-s", "tab-2"], { env: realPaired([TAB, { id: "tab-2", title: "Two" }]), after: [LOG] });
add("send: to a session the daemon does not know", ["send", "hi", "-s", "nope"], { env: realPaired([TAB]), after: [LOG] });
add("send: a token whose tab has closed", ["send", "hi"], { env: realPaired([TAB], { closeTabs: true }), after: [LOG] });
add("kill: reaches the tab through the daemon", ["kill"], { env: realPaired([TAB]), after: [LOG] });
add("kill: a session the daemon does not know", ["kill", "nope"], { env: realPaired([TAB]), after: [LOG] });

// ═══════════════════════════ eval ═══════════════════════════

const fakeEval = (replies, o = {}) => scene(paired({ on: { eval: replies }, ...o }));
add("eval: stdout, stderr and an exit code", ["eval", "ls -la"], { env: fakeEval([result({ stdout: "out\n", stderr: "err\n", exitCode: 3 })]), after: [LOG] });
add("eval: on a terminal", ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", stderr: "err\n", exitCode: 0 })]), after: [LOG], tty: true });
add("eval: no exit code", ["eval", "ls"], { env: fakeEval([result({ stdout: "x" })]), after: [LOG] });
add("eval: nothing at all", ["eval", "ls"], { env: fakeEval([msg({ type: "evalResult", opId: "@OPID@" })]), after: [LOG] });
add("eval: output without a newline, and odd text", ["eval", "ls"], { env: fakeEval([result({ stdout: "a\u0000b\tc é😀", stderr: "no newline", exitCode: 0 })]), after: [LOG] });
add("eval: a lone surrogate in the output", ["eval", "ls"], { env: fakeEval([result({ exitCode: 0 }).replace("}", ',"stdout":"x\\ud800y\\udc00"}')]), after: [LOG] });
add("eval: falsy output is not written", ["eval", "ls"], { env: fakeEval([result({ stdout: 0, stderr: false, exitCode: 1 })]), after: [LOG] });
add("eval: null output is not written", ["eval", "ls"], { env: fakeEval([result({ stdout: null, stderr: "", exitCode: 2 })]), after: [LOG] });
for (const [name, code] of [
  ["300", 300], ["-1", -1], ["256", 256], ["-255", -255], ["4294967297", 4294967297], ["1e3", "%raw:1e3%"], ["-0", "%raw:-0%"], ["null", null],
  ["1.5", 1.5], ["-0.5", -0.5], ["Infinity", "%raw:1e400%"], ["1e21", 1e21], ["9007199254740993", "%raw:9007199254740993%"], ["1.5e-7", 1.5e-7],
  ["true", true], ["an object", { a: 1 }], ["an array", [1]],
  ["the string 3", "3"], ["the string  -2 ", " -2 "], ["the string 0x10", "0x10"], ["the string 0b11", "0b11"], ["an empty string", ""], ["blanks", "  "], ["the string 5px", "5px"], ["the string 1.5", "1.5"], ["the string Infinity", "Infinity"], ["the string 1_000", "1_000"],
]) {
  // A number as JSON can write it and JSON.stringify does not.
  const text = result({ stdout: "out\n", exitCode: code }).replace(/"%raw:([^"]*)%"/, "$1");
  add(`eval: exit code ${name}`, ["eval", "ls"], { env: fakeEval([text]), after: [LOG] });
}
add("eval: the daemon's error for this opId", ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: "unknown session: s1", opId: "@OPID@" })]), after: [LOG] });
add("eval: an error message that is a number", ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: 5, opId: "@OPID@" })]), after: [LOG] });
add("eval: an error with no message", ["eval", "ls"], { env: fakeEval([msg({ type: "error", opId: "@OPID@" })]), after: [LOG] });
add("eval: an error on a terminal", ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: "boom", opId: "@OPID@" })]), after: [LOG], tty: true });
add("eval: frames it ignores first", ["eval", "ls"], {
  env: fakeEval(["nope", msg({ type: "error", message: "not ours" }), msg({ type: "error", message: "other", opId: "other" }), msg({ type: "evalResult", opId: "other", stdout: "other\n", exitCode: 9 }), JSON.stringify({ v: 2, type: "evalResult", opId: "@OPID@", exitCode: 8 }), "!wait 100", result({ stdout: "ours\n", exitCode: 4 })]),
  after: [LOG],
});
add("eval: the answer as a binary frame", ["eval", "ls"], { env: fakeEval([`!binary ${result({ stdout: "bin\n", exitCode: 5 })}`]), after: [LOG] });
add("eval: a script that JSON escapes", ["eval", 'echo "a\\b"\n\u0007é'], { env: fakeEval([result({ exitCode: 0 })]), after: [LOG] });
add("eval: -s names the session", ["eval", "ls", "-s", "other"], { env: fakeEval([result({ stdout: "x\n", exitCode: 0 })]), after: [LOG] });
add("eval: the upgrade refused", ["eval", "ls"], { env: scene(paired({ refuse: { status: 401, body: "invalid token" } })), after: [LOG] });
add("eval: nothing listens", ["eval", "ls"], { setup: [put(STATE, '{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1"}')] });
add("eval: the daemon closes: the timer runs out", ["eval", "ls"], { env: fakeEval(["!close 1000 bye"]), after: [LOG], timeout: 150 });
add("eval: no answer: the timer runs out", ["eval", "ls"], { env: fakeEval([]), after: [LOG], timeout: 150 });
add("eval: through the TypeScript daemon", ["eval", "echo hi"], { env: realPaired([{ ...TAB, onEval: { stdout: "hi\n", stderr: "warn\n", exitCode: 7 } }]), after: [LOG] });
add("eval: a session the daemon does not know", ["eval", "ls", "-s", "nope"], { env: realPaired([TAB]), after: [LOG] });

// ═══════════════════════════ tail and attach ═══════════════════════════
//
// Both listen for as long as they live, also after the daemon has closed the
// connection: the stand-in ends them ("limit", exit 124 on both sides, or
// "interrupt"), and what they printed until then is compared. attach ends
// at the end of its stdin.

const ev = (payload) => msg({ type: "event", sessionId: "s1", payload });
const rawEv = (payload) => `{"v":1,"type":"event","sessionId":"s1","payload":${payload}}`;
const errorFrame = (message) => msg({ type: "error", message });
const EVENTS = [
  ev({ kind: "message", role: "user", text: "hi there" }),
  ev({ kind: "message", role: "assistant", text: "line one\nline two" }),
  ev({ kind: "delta", text: "partial " }),
  ev({ kind: "delta", text: "" }),
  ev({ kind: "tool", script: "ls -la", stdout: "a\nb", stderr: "warn", exitCode: 2 }),
  ev({ kind: "tool", script: "true", stdout: "", stderr: "", exitCode: 0 }),
  ev({ kind: "tool", script: "x", stderr: "only err" }),
  ev({ kind: "state", isStreaming: true }),
  ev({ kind: "state", isStreaming: false }),
  ev({ kind: "state" }),
  ev({ kind: "clear" }),
  ev({ kind: "nope" }),
  errorFrame("unknown session: s1"),
];
const fakeTail = (replies, o = {}) => scene(paired({ on: { subscribe: replies }, limit: 3000, ...o }));
for (const [cmd, extra] of [["tail", {}], ["attach", { stdin: "" }]]) {
  // attach with nothing on stdin ends at once: these give it input that ends later.
  const later = cmd === "attach" ? { stdin: [{ line: "", wait: 1500 }] } : {};
  const fake = (replies, o = {}) => fakeTail(replies, { ...later, ...o });
  add(`${cmd}: events of every kind`, [cmd], { env: fake(EVENTS), after: [LOG] });
  add(`${cmd}: on a terminal`, [cmd], { env: fake(EVENTS), after: [LOG], tty: cmd === "tail" ? true : "stdout,stderr" });
  add(`${cmd}: stderr a terminal`, [cmd], { env: fake(EVENTS.slice(-3)), after: [LOG], tty: "stderr" });
  add(`${cmd}: names the session`, [cmd, "other"], { env: fake([ev({ kind: "delta", text: "x" })]), after: [LOG] });
  add(`${cmd}: the token in the query, encoded`, [cmd], { env: scene(paired({ on: { subscribe: [ev({ kind: "clear" })] }, limit: 3000, ...later }, { sessionId: "s1", token: "a b/é+&=?", daemonUrl: "@DAEMON@" })), after: [LOG] });
  add(`${cmd}: no token`, [cmd], { env: scene(paired({ on: { subscribe: [ev({ kind: "clear" })] }, limit: 3000, ...later }, { sessionId: "s1", daemonUrl: "@DAEMON@" })), after: [LOG] });
  add(`${cmd}: COMFY_AI_DAEMON when the state names none`, [cmd], { env: { COMFY_AI_DAEMON: DAEMON, ...scene(paired({ on: { subscribe: [ev({ kind: "clear" })] }, limit: 3000, ...later }, { sessionId: "s1", token: "t" })) }, after: [LOG] });
  add(`${cmd}: the state's daemon over COMFY_AI_DAEMON`, [cmd], { env: { COMFY_AI_DAEMON: "http://127.0.0.1:1", ...fake([ev({ kind: "clear" })]) }, after: [LOG] });
  add(`${cmd}: through localhost`, [cmd], { env: scene(paired({ on: { subscribe: [ev({ kind: "clear" })] }, limit: 3000, ...later }, { sessionId: "s1", token: "t", daemonUrl: "http://localhost:@PORT@" })), after: [LOG] });
  add(`${cmd}: no paired session`, [cmd], { ...extra });
  add(`${cmd}: no paired session, on a terminal`, [cmd], { tty: true });
  add(`${cmd}: a sessionId that is empty`, [cmd], { setup: [put(STATE, '{"sessionId":""}')], ...extra });
  add(`${cmd}: nothing listens`, [cmd], { setup: [put(STATE, '{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1"}')], ...extra });
  add(`${cmd}: nothing listens, a session named`, [cmd, "s9"], { ...extra });
  add(`${cmd}: the upgrade refused`, [cmd], { env: scene(paired({ refuse: { status: 401, body: "invalid token" } })), after: [LOG], ...extra });
  add(`${cmd}: the daemon closes: it listens on`, [cmd], { env: fake([ev({ kind: "delta", text: "before" }), "!close 1000 bye"]), after: [LOG] });
  add(`${cmd}: the daemon drops the connection: it listens on`, [cmd], { env: fake([ev({ kind: "delta", text: "before" }), "!wait 100", "!terminate"]), after: [LOG] });
  add(`${cmd}: frames it ignores`, [cmd], {
    env: fake(["not json", "null", "[]", "5", '"event"', JSON.stringify({ v: 2, type: "event", payload: { kind: "clear" } }), JSON.stringify({ type: "event", payload: { kind: "clear" } }), JSON.stringify({ v: "1", type: "event", payload: { kind: "clear" } }), msg({ type: "sessions", sessions: [] }), msg({ type: "evalResult", opId: "x", stdout: "no" }), msg({ type: "Event", payload: { kind: "clear" } }), ev({ kind: "delta", text: "the one" })]),
    after: [LOG],
  });
  add(`${cmd}: an event as a binary frame`, [cmd], { env: fake([`!binary ${ev({ kind: "delta", text: "bin é" })}`]), after: [LOG] });
  add(`${cmd}: the daemon's error messages`, [cmd], { env: fake([errorFrame("plain"), msg({ type: "error", message: 5 }), msg({ type: "error", message: [1, [2, null]] }), msg({ type: "error", message: { a: 1 } }), msg({ type: "error", message: null }), msg({ type: "error" }), msg({ type: "error", message: "a\nb %s %d" })]), after: [LOG] });
}
for (const [name, payload] of [
  ["texts of every JSON type", [ev({ kind: "message", role: 5, text: null }), ev({ kind: "message", role: [1, [2, [3]], null], text: { a: 1 } }), ev({ kind: "message", role: true, text: -0.5 }), ev({ kind: "message" }), ev({ kind: "delta" }), ev({ kind: "delta", text: 1e21 }), ev({ kind: "delta", text: [] }), ev({ kind: "delta", text: { valueOf: 1 } })]],
  ["numbers as JavaScript writes them", [rawEv('{"kind":"delta","text":0.30000000000000004}'), rawEv('{"kind":"delta","text":1459077941253781.25}'), rawEv('{"kind":"delta","text":1e-7}'), rawEv('{"kind":"delta","text":-0}'), rawEv('{"kind":"tool","script":1e300,"exitCode":123456789012345678901234}')]],
  ["tool events of every shape", [ev({ kind: "tool" }), ev({ kind: "tool", script: "s", stdout: 0, stderr: false, exitCode: null }), ev({ kind: "tool", script: "s", stdout: [], stderr: [[]], exitCode: 1 }), ev({ kind: "tool", script: "s", stdout: { x: 1 }, stderr: 7 }), ev({ kind: "tool", script: ["a", "b"], stdout: "o\n", stderr: "e\n", exitCode: "3" })]],
  ["state and clear of every shape", [ev({ kind: "state", isStreaming: 0 }), ev({ kind: "state", isStreaming: "" }), ev({ kind: "state", isStreaming: "no" }), ev({ kind: "state", isStreaming: [] }), ev({ kind: "state", isStreaming: null }), ev({ kind: "clear", text: "x" })]],
  ["kinds it does not know", [ev({ kind: "Message", text: "x" }), ev({ kind: ["clear"] }), ev({ kind: null }), ev({}), ev(5), ev("text"), ev(true), ev([1]), rawEv('{"kind":"de\\u006cta","text":"escaped kind"}'), rawEv('{"kind":"clear\\ud800"}')]],
  ["text that JSON escapes, and non-ASCII", [ev({ kind: "delta", text: 'quotes " and \\ backslash\ttab\u0001\u007f' }), ev({ kind: "delta", text: "é 😀 漢字     ﻿" }), ev({ kind: "message", role: "%s", text: "%d %% %o %j %c" })]],
  ["lone surrogates", [rawEv('{"kind":"delta","text":"x\\ud800y\\udc00"}'), rawEv('{"kind":"message","role":"\\udfff","text":"\\ud83d"}')]],
  ["a key given twice", [rawEv('{"kind":"delta","text":"first","text":"second"}'), rawEv('{"kind":"nope","kind":"clear"}')]],
  ["keys every object has", [ev({ kind: "message", role: "constructor", text: "toString" }), ev({ kind: "delta", text: { constructor: 1, __proto__: 2 } })]],
  ["arrays nested 1000 levels deep", [rawEv(`{"kind":"delta","text":${"[".repeat(1000)}5${"]".repeat(1000)}}`)]],
  ["a payload nested 100000 levels deep elsewhere", [rawEv(`{"kind":"clear","deep":@NEST:100000@}`)]],
  ["2 MB of text", [ev({ kind: "delta", text: "@REPEAT:200000:0123456789@" })]],
]) {
  add(`tail: ${name}`, ["tail"], { env: fakeTail(payload), after: [LOG_HEAD], ...(name.includes("MB") ? { capture: "files", tty: false } : {}) });
}
add("tail: events of every kind, both streams a terminal", ["tail"], { env: fakeTail(EVENTS), after: [LOG], tty: "stdout,stderr" });
add("tail: NO_COLOR on a terminal", ["tail"], { env: { NO_COLOR: "1", ...fakeTail(EVENTS.slice(-2)) }, after: [LOG], tty: true });
add("tail: FORCE_COLOR", ["tail"], { env: { FORCE_COLOR: "1", ...fakeTail(EVENTS.slice(-2)) }, after: [LOG] });
add("tail: a session id with a line break, on a terminal", ["tail", "a\nb"], { env: fakeTail([ev({ kind: "clear" })]), after: [LOG], tty: true });
add("tail: a session id that JSON escapes", ["tail", 'q"\\é'], { env: fakeTail([ev({ kind: "clear" })]), after: [LOG] });
add("tail: stdout a terminal goes back", ["tail"], { env: fakeTail([ev({ kind: "clear" })]), tty: "stdout", handback: "stdout a terminal and stderr not: bun decides the colour by TERM and more" });
add("tail: the daemon URL in upper case goes back", ["tail"], { env: scene(paired({ limit: 3000 }, { sessionId: "s1", token: "t", daemonUrl: "http://LOCALHOST:@PORT@" })), after: [LOG], handback: "URL parsing beyond the plain spelling" });
add("tail: a token that is a number goes back", ["tail"], { env: scene(paired({ limit: 3000 }, { sessionId: "s1", token: 5, daemonUrl: "@DAEMON@" })), after: [LOG], handback: "a state file this port does not read" });
add("tail: wss goes back", ["tail", "s1"], { env: { COMFY_AI_DAEMON: "wss://127.0.0.1:1" }, handback: "https: TLS is not ported" });
add("tail: a proxy variable goes back", ["tail", "s1"], { env: { HTTPS_PROXY: "http://127.0.0.1:1" }, handback: "bun's fetch and WebSocket may use a proxy" });
add("tail: interrupted", ["tail"], { env: scene({ real: true, tabs: [{ ...TAB, onSubscribe: [{ kind: "delta", text: "from the tab" }, { kind: "state", isStreaming: false }] }], claim: "PAIR", statePath: STATE, stateText: JSON.stringify({ sessionId: "tab-1", token: "@TOKEN@", daemonUrl: "@DAEMON@" }, null, 2) + "\n", interrupt: "event" }), after: [LOG], skip: { win32: "a signal: Windows has none to send" } });
add("tail: through the TypeScript daemon", ["tail"], { env: realPaired([{ ...TAB, onSubscribe: [{ kind: "message", role: "user", text: "typed in the tab" }, { kind: "tool", script: "ls", stdout: "x\n", exitCode: 0 }, { kind: "clear" }] }], { limit: 4000 }), after: [LOG] });
add("tail: a session the TypeScript daemon does not know", ["tail", "nope"], { env: realPaired([TAB], { limit: 3000 }), after: [LOG] });
add("tail: another tab, with the paired token", ["tail", "tab-2"], { env: realPaired([TAB, { id: "tab-2", title: "Two", onSubscribe: [{ kind: "delta", text: "two" }] }], { limit: 4000 }), after: [LOG] });
add("tail: a token whose tab has closed", ["tail"], { env: realPaired([TAB], { closeTabs: true }), after: [LOG] });

// attach: what it reads from stdin, and what it sends.
const echo = { send: [ev({ kind: "message", role: "assistant", text: "got it" })] };
const fakeAttach = (stdin, o = {}) => scene(paired({ on: { subscribe: [ev({ kind: "delta", text: "hello from the tab" })], ...echo }, stdin, ...o }));
add("attach: lines sent, events printed", ["attach"], { env: fakeAttach([{ line: "hello\n", wait: 300 }, { line: "second line\n", wait: 200 }]), after: [LOG] });
add("attach: lines trimmed, blank ones not sent", ["attach"], { env: fakeAttach([{ line: "  \n\n 　 \n\t\r\n", wait: 300 }, { line: " spaced \t\r\n" }, { line: "﻿bom﻿\n" }, { line: " nbsp \n" }]), after: [LOG] });
add("attach: a CR inside a line stays", ["attach"], { env: fakeAttach([{ line: "a\rb\n", wait: 300 }, { line: "c\r\r\n" }]), after: [LOG] });
add("attach: text that JSON escapes", ["attach"], { env: fakeAttach([{ line: 'he said "hi" \\ \u0001\u007f é 😀   x\n', wait: 300 }]), after: [LOG] });
add("attach: the last line without a line end", ["attach"], { env: fakeAttach([{ line: "one\n", wait: 300 }, { line: "last" }]), after: [LOG] });
add("attach: a line in pieces", ["attach"], { env: fakeAttach([{ line: "pie", wait: 300 }, { line: "ces\nand ", wait: 200 }, { line: "more\n" }]), after: [LOG] });
add("attach: many lines at once", ["attach"], { env: fakeAttach([{ line: Array.from({ length: 50 }, (_, i) => `line ${i}`).join("\n") + "\n", wait: 300 }]), after: [LOG] });
add("attach: bytes that are not UTF-8", ["attach"], { env: fakeAttach([{ hex: "61ff620a", wait: 300 }, { hex: "c3280a" }, { hex: "e282" }, { hex: "0a" }, { hex: "f0908080f09080" }, { hex: "0a" }, { hex: "eda080eda0bd0a" }]), after: [LOG] });
add("attach: a long line", ["attach"], { env: fakeAttach([{ line: "@REPEAT:20000:0123456789@\n", wait: 300 }]), after: [LOG_HEAD] });
add("attach: no input", ["attach"], { env: fakeAttach([]), after: [LOG] });
add("attach: an empty input", ["attach"], { env: fakeAttach([{ line: "" }]), after: [LOG] });
add("attach: the daemon closes, input goes on", ["attach"], { env: scene(paired({ on: { subscribe: [ev({ kind: "clear" }), "!close 1000 bye"] }, stdin: [{ line: "unheard\n", wait: 600 }] })), after: [LOG] });
add("attach: the daemon's error for each send", ["attach", "nope"], { env: scene(paired({ on: { send: [errorFrame("unknown session: nope")] }, stdin: [{ line: "a\n", wait: 300 }, { line: "b\n", wait: 200 }] })), after: [LOG] });
add("attach: on a terminal, typed", ["attach"], { env: scene(paired({ on: { subscribe: [ev({ kind: "delta", text: "ready" })], ...echo } })), after: [LOG], tty: true, stdin: [["ready", "hello\n"], ["got it", "  second  \n"], ["got it", "\u0004"]] });
// The line typed before the first Ctrl+D is read without a line end: it is
// sent with the end of the input, at the second, and nothing after it is read.
add("attach: on a terminal, a line ended by Ctrl+D", ["attach"], { env: scene(paired({ on: { subscribe: [ev({ kind: "delta", text: "ready" })], ...echo } })), after: [LOG], tty: true, stdin: [["ready", "no newline\u0004"], ["no newline", "\u0004"]] });
add("attach: interrupted", ["attach"], { env: scene({ real: true, tabs: [{ ...TAB, onSubscribe: [{ kind: "delta", text: "from the tab" }] }], claim: "PAIR", statePath: STATE, stateText: JSON.stringify({ sessionId: "tab-1", token: "@TOKEN@", daemonUrl: "@DAEMON@" }, null, 2) + "\n", interrupt: "event", stdin: [{ line: "", wait: 5000 }] }), after: [LOG], skip: { win32: "a signal: Windows has none to send" } });
add("attach: through the TypeScript daemon", ["attach"], {
  env: realPaired([{ ...TAB, onSubscribe: [{ kind: "delta", text: "subscribed" }], onSend: [{ kind: "message", role: "assistant", text: "answered" }] }], { stdin: [{ line: "first\n", wait: 500 }, { line: "second\n", after: "send", wait: 300 }, { line: "  \n", after: "send", count: 2, wait: 300 }] }),
  after: [LOG],
});
add("attach: a session the TypeScript daemon does not know", ["attach", "nope"], { env: realPaired([TAB], { stdin: [{ line: "x\n", wait: 500 }] }), after: [LOG] });

// ═══════════════════════════ the independent verifier's cases ═══════════════════════════
//
// Written by the verifier of the port (named "v: …"), against what the
// author may have missed: depth and size, JavaScript's numbers and bun's
// words for them, what bun reads before the program, colours, spellings.
// Marked "handback" where the binary now hands the situation back.

const v = (name, args, o) => add(`v: ${name}`, args, o);
const nest = (n) => "[".repeat(n) + "]".repeat(n);
// bun's warning names bun as it was started: `bun.exe` on Windows from a
// shell, `bun` from the binary's hand-back.
const PID = [["\\(node:[0-9]+\\)", "(node:<PID>)"], ["`bun(\\.exe)? --trace-warnings", "`bun --trace-warnings"]];
const COLOURS_BOTH = "NO_COLOR and FORCE_COLOR together: bun's warning about them";

for (const [name, raw] of [
  ["the string 0x20000000000000 (2^53)", '"0x20000000000000"'],
  ["the string 0b1 and 53 zeros", `"0b1${"0".repeat(53)}"`],
  ["the string é", '"é"'],
  ["a string with a tab", '"a\\tb"'],
  ["a 26-character string", '"abcdefghijklmnopqrstuvwxyz"'],
  ["the string 18446744073709551617", '"18446744073709551617"'],
  ["1.0000000000000002", "1.0000000000000002"],
  ["0.30000000000000004", "0.30000000000000004"],
  ["2147483648", "2147483648"],
  ["-2147483649", "-2147483649"],
  ["the string NBSP 5", '"\\u00a05"'],
  ["the string U+180E 5", '"\\u180e5"'],
  ["the string -0x5", '"-0x5"'],
  ["the string +.5e1", '"+.5e1"'],
  ["the string 00012", '"00012"'],
  ["1E3", "1E3"],
  ["the string 1e-7", '"1e-7"'],
  ["the string -Infinity", '"-Infinity"'],
  ["the string 0X1F", '"0X1F"'],
  ["123456789.125", "123456789.125"],
]) {
  v(`eval: exit code ${name}`, ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", exitCode: "%RAW%" }).replace('"%RAW%"', raw)]), after: [LOG] });
}
v("eval: exit code an array nested 300 deep", ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", exitCode: "%RAW%" }).replace('"%RAW%"', nest(300))]), after: [LOG], timeout: 150 });
v("eval: a result with an extra field nested 300 deep", ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", exitCode: 0 }).replace(/}$/, `,"extra":${nest(300)}}`)]), after: [LOG], timeout: 150 });
v("eval: an error message 0.30000000000000004", ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: "%RAW%", opId: "@OPID@" }).replace('"%RAW%"', "0.30000000000000004")]), after: [LOG] });
v("eval: an error message an object", ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: { a: 1 }, opId: "@OPID@" })]), after: [LOG] });
v("eval: stdout empty and stderr the string 0", ["eval", "ls"], { env: fakeEval([result({ stdout: "", stderr: "0", exitCode: 0 })]), after: [LOG] });
// Into regular files: through a pipe bun loses what is still unwritten
// when process.exit() comes (about 128 KiB arrive), and the binary does
// not; that is for the owner (see the ledger).
v("eval: 3 MB of stdout", ["eval", "ls"], { env: fakeEval([result({ stdout: "@REPEAT:300000:0123456789@", exitCode: 0 })]), after: [LOG_HEAD], capture: "files", tty: false, timeout: 150 });
v("eval: an answer frame over 16 MiB", ["eval", "ls"], { env: fakeEval([result({ stdout: "@REPEAT:1700000:0123456789@", exitCode: 0 })]), after: [LOG_HEAD], capture: "files", tty: false, timeout: 150 });
v("eval: the daemon drops the connection", ["eval", "ls"], { env: fakeEval(["!terminate"]), after: [LOG], timeout: 150 });

for (const [cmd, args] of [["kill", ["kill"]], ["send", ["send", "hi"]]]) {
  v(`${cmd}: a state nested 300 deep`, args, { setup: [put(STATE, `{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1","x":${nest(300)}}`)] });
}
v("list: a state nested 300 deep names the daemon", ["list"], { env: fakeList([sessions([])], { statePath: STATE, stateText: `{"daemonUrl":"@DAEMON@","x":${nest(300)}}` }), after: [LOG] });
for (const [name, text] of [
  ["an empty state file", ""],
  ["a state of white space", " \n\t"],
  ["a state with a comment", '{"sessionId":"s1" /* c */}'],
  ["a state with two byte order marks", '﻿﻿{"sessionId":"s1"}'],
  ["a sessionId -0", '{"sessionId":-0}'],
  ["a sessionId true", '{"sessionId":true,"daemonUrl":"http://127.0.0.1:1"}'],
  ["a __proto__ key with a sessionId", '{"__proto__":{"sessionId":"s1"},"daemonUrl":"http://127.0.0.1:1"}'],
  ["a sessionId given twice, last empty", '{"sessionId":"s1","sessionId":""}'],
  ["a sessionId of white space", '{"sessionId":" ","daemonUrl":"http://127.0.0.1:1"}'],
  ["a token null", '{"sessionId":"s1","token":null,"daemonUrl":"http://127.0.0.1:1"}'],
  ["a daemonUrl null", '{"sessionId":"s1","daemonUrl":null}'],
]) {
  v(`kill: ${name}`, ["kill"], { setup: [put(STATE, text)], ...(name === "a sessionId true" ? { handback: "a state file this port does not read" } : {}) });
}

v("logout: COMFY_AI_CONFIG_DIR ~", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "~" }, after: ["ls -a '~'", "cat '~/state.json'"] });
v("logout: COMFY_AI_CONFIG_DIR with a trailing slash", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "cfg/" }, after: ["cat cfg/state.json"] });
v("logout: COMFY_AI_CONFIG_DIR ./", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "./" }, after: ["cat state.json"], handback: { win32: "bun's mkdirSync('.', { recursive: true }) fails with EEXIST on Windows (bun 1.4.2)" } });
v("logout: HOME relative", ["logout"], { env: { HOME: "rel" }, after: ["cat rel/.config/comfy-ai/state.json", "ls -a"] });
v("logout: HOME with trailing slashes", ["logout"], { env: { HOME: "<HOME>//" }, after: [SHOW_STATE] });
v("logout: COMFY_AI_CONFIG_DIR with a double slash", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "a//b" }, after: ["cat a/b/state.json"] });
v("logout: COMFY_AI_CONFIG_DIR a link to a directory", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/link" }, setup: ["mkdir real && ln -s real link"], after: ["cat real/state.json"] });
v("logout: state.json a dangling link", ["logout"], { env: { COMFY_AI_CONFIG_DIR: "<CWD>/cfg" }, setup: ["mkdir cfg && ln -s ../nowhere cfg/state.json"], after: ["cat nowhere 2>&1", "ls -a"], handback: "the port does not follow a dangling link" });

v("startup: a tsconfig.json above whose paths is odd", ["logout"], { setup: [put("<ROOT>/tsconfig.json", '{"compilerOptions":{"paths":{"a":5}}}')], after: [SHOW_STATE], handback: BUN_FILES });
v("startup: .env in the parent directory", ["logout"], { setup: [put("<ROOT>/.env", "COMFY_AI_CONFIG_DIR=from-parent-env\n")], after: ["ls -a", SHOW_STATE] });
v("startup: .env in the parent directory with a package.json there", ["logout"], { setup: [put("<ROOT>/.env", "COMFY_AI_CONFIG_DIR=from-parent-env\n"), put("<ROOT>/package.json", '{"name":"p"}')], after: ["ls -a", SHOW_STATE] });
v("startup: bunfig.toml in the parent directory", ["logout"], { setup: [put("<ROOT>/bunfig.toml", 'preload = ["./nope.js"]\n')], after: [SHOW_STATE] });
v("startup: $XDG_CONFIG_HOME/bun/bunfig.toml", ["logout"], { env: { XDG_CONFIG_HOME: "<HOME>/xdg" }, setup: [put("<HOME>/xdg/bun/bunfig.toml", 'preload = ["./nope.js"]\n')], after: [SHOW_STATE] });
v("startup: $XDG_CONFIG_HOME/.bunfig.toml", ["logout"], { env: { XDG_CONFIG_HOME: "<HOME>/xdg" }, setup: [put("<HOME>/xdg/.bunfig.toml", 'preload = ["./nope.js"]\n')], after: [SHOW_STATE], handback: BUN_FILES });
for (const [name, file, text, back] of [
  ["a package.json whose name is a number", "package.json", '{"name":5}'],
  ["a package.json whose workspaces is a number", "package.json", '{"workspaces":5}'],
  ["a package.json whose main is a number", "package.json", '{"main":5}'],
  ["a package.json whose browser is a number", "package.json", '{"browser":5}'],
  ["a package.json whose bin is a number", "package.json", '{"bin":5}'],
  ["a package.json whose dependencies is a string", "package.json", '{"dependencies":"x"}'],
  ["a package.json whose sideEffects is a string", "package.json", '{"sideEffects":"x"}'],
  ["a package.json that is an array", "package.json", "[]"],
  ["a package.json that is a string", "package.json", '"x"'],
  ["a tsconfig.json extending a missing file", "tsconfig.json", '{"extends":"./missing.json"}', true],
  ["a tsconfig.json whose baseUrl is a number", "tsconfig.json", '{"compilerOptions":{"baseUrl":5}}'],
  ["a tsconfig.json whose paths is odd", "tsconfig.json", '{"compilerOptions":{"paths":{"a":5}}}', true],
  ["a tsconfig.json whose jsx is odd", "tsconfig.json", '{"compilerOptions":{"jsx":"nope","jsxImportSource":5}}'],
  ["a jsconfig.json that is null", "jsconfig.json", "null"],
  ["a tsconfig.json that is a number", "tsconfig.json", "5"],
  ["a tsconfig.json with a paths pattern of two stars", "tsconfig.json", '{"compilerOptions":{"paths":{"a*b*":["x"]}}}', true],
  ["a tsconfig.json with a jsxFactory bun cannot read", "tsconfig.json", '{"compilerOptions":{"jsxFactory":"a b"}}', true],
  ["a tsconfig.json with an odd importsNotUsedAsValues", "tsconfig.json", '{"compilerOptions":{"importsNotUsedAsValues":"bad"}}', true],
  ["a jsconfig.json whose paths is odd", "jsconfig.json", '{"compilerOptions":{"paths":{"a":5}}}', true],
  ["a package.json with a browser mapping to a number", "package.json", '{"browser":{"a":5}}', true],
]) {
  v(`startup: ${name}`, ["logout"], { files: { [file]: text }, after: [SHOW_STATE], ...(back ? { handback: BUN_FILES } : {}) });
}

v("colour: TERM=dumb on a terminal", ["pair", "not-a-url"], { tty: true, env: { TERM: "dumb" } });
v("colour: TERM unset on a terminal", ["pair", "not-a-url"], { tty: true, env: { TERM: null } });
v("colour: CLICOLOR_FORCE, pipes", ["pair", "not-a-url"], { env: { CLICOLOR_FORCE: "1" } });
v("colour: CI and GITHUB_ACTIONS, pipes", ["pair", "not-a-url"], { env: { CI: "true", GITHUB_ACTIONS: "true" } });
v("colour: COLORTERM, stderr a terminal", ["pair", "not-a-url"], { tty: "stderr", env: { COLORTERM: "truecolor" } });
v("colour: NO_COLOR empty on a terminal", ["pair", "not-a-url"], { tty: true, env: { NO_COLOR: "" } });
v("colour: FORCE_COLOR empty, pipes", ["pair", "not-a-url"], { env: { FORCE_COLOR: "" } });
v("colour: NO_COLOR and FORCE_COLOR both, pipes", ["pair", "not-a-url"], { env: { NO_COLOR: "1", FORCE_COLOR: "1" }, normalize: PID, handback: COLOURS_BOTH });
v("env: NO_COLOR=1 and FORCE_COLOR=1, logout", ["logout"], { env: { NO_COLOR: "1", FORCE_COLOR: "1" }, normalize: PID, after: [SHOW_STATE], handback: COLOURS_BOTH });
v("env: NO_COLOR=0 and FORCE_COLOR=1, logout", ["logout"], { env: { NO_COLOR: "0", FORCE_COLOR: "1" }, normalize: PID, after: [SHOW_STATE], handback: COLOURS_BOTH });
v("env: NO_COLOR=true and FORCE_COLOR empty, send", ["send", "hi"], { env: { NO_COLOR: "true", FORCE_COLOR: "", ...scene(paired()) }, normalize: PID, after: [LOG], handback: COLOURS_BOTH });
v("env: NO_COLOR=1 and FORCE_COLOR=2, kill on a terminal", ["kill"], { env: { NO_COLOR: "1", FORCE_COLOR: "2", ...scene(paired()) }, normalize: PID, after: [LOG], tty: true, handback: COLOURS_BOTH });
v("colour: NO_COLOR=1 FORCE_COLOR=0 stderr a terminal", ["pair", "not-a-url"], { tty: "stderr", env: { NO_COLOR: "1", FORCE_COLOR: "0" }, normalize: PID, handback: COLOURS_BOTH });
v("colour: stdout a terminal, NO_COLOR=1", ["pair", "not-a-url"], { tty: "stdout", env: { NO_COLOR: "1" } });
v("colour: stdout a terminal, FORCE_COLOR=0", ["pair", "not-a-url"], { tty: "stdout", env: { FORCE_COLOR: "0" } });
v("colour: stdout a terminal, FORCE_COLOR=1", ["pair", "not-a-url"], { tty: "stdout", env: { FORCE_COLOR: "1" } });
v("colour: a multi-line message on a terminal", ["pair", "a\nb\r\nc"], { tty: true });
v("colour: kill a session with a newline, on a terminal", ["kill", "a\nb"], { env: scene(paired()), after: [LOG], tty: true });

v("argv: send -s before the text", ["send", "-s", "other", "hi"], { env: scene(paired()), after: [LOG] });
v("argv: send the text help me", ["send", "help me"], { env: scene(paired()), after: [LOG] });
v("argv: pair HELP", ["pair", "HELP"]);
v("argv: pair version", ["pair", "version"]);
v("argv: pair Help", ["pair", "Help"]);
v("argv: kill version", ["kill", "version"], { env: scene(paired()), after: [LOG] });
v("argv: kill completion", ["kill", "completion"], { env: scene(paired()), after: [LOG] });
for (const t of ["0x10", ".5", "1e3", "-0", "1.50", "Infinity", "NaN", "null", "undefined", "true"]) {
  v(`argv: send the text ${t}`, ["send", t], { env: scene(paired()), after: [LOG], ...(t.startsWith("-") ? { handback: "a word that starts with a dash" } : {}) });
}
v("argv: send -s 1e3", ["send", "hi", "-s", "1e3"], { env: scene(paired()), after: [LOG] });
v("argv: send --s a", ["send", "hi", "--s", "a"], { env: scene(paired()), after: [LOG], handback: "an option spelling yargs reads" });
v("argv: list --daemon=--x", ["list", "--daemon=--x"], { handback: "a value that starts with a dash" });
v("argv: send a single space", ["send", " "], { env: scene(paired()), after: [LOG] });
v("argv: send a newline", ["send", "\n"], { env: scene(paired()), after: [LOG] });
v("argv: send U+2028 and U+2029", ["send", "a b c"], { env: scene(paired()), after: [LOG] });
v("argv: send --session=a=b", ["send", "hi", "--session=a=b"], { env: scene(paired()), after: [LOG] });
v("argv: send 100 KB of text", ["send", "x".repeat(100000)], { env: scene(paired()), after: [LOG_HEAD], skip: { win32: "a command line over Windows' limit of 32,767 characters" } });
v("argv: list --daemon given as ws:", ["list", "--daemon", "ws://127.0.0.1:@PORT@"], { env: fakeList([sessions([])]), after: [LOG], handback: "URL parsing beyond the plain spelling" });
v("argv: eval --session= empty", ["eval", "ls", "--session="], { handback: "yargs: an empty value" });

v("list: the daemon drops the connection", ["list", "--daemon", DAEMON], { env: fakeList(["!terminate"], { limit: 3000 }), after: [LOG] });
v("list: the daemon closes with 4000", ["list", "--daemon", DAEMON], { env: fakeList(["!close 4000 odd"], { limit: 3000 }), after: [LOG] });
v("list: the daemon closes: still waiting after 20 s", ["list", "--daemon", DAEMON], { env: fakeList(["!close 1000 bye"], { limit: 20000 }), after: [LOG], timeout: 60 });
v("list: a title 0.30000000000000004", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "%RAW%", openedAt: "@NOW-2000@" }]).replace('"%RAW%"', "0.30000000000000004")], { limit: 10000 }), after: [LOG] });
v("list: a session with a field nested 300 deep", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "T", openedAt: "@NOW-2000@" }]).replace(/}\]}$/, `,"x":${nest(300)}}]}`)], { limit: 3000 }), after: [LOG] });
v("list: sessions without the list", ["list", "--daemon", DAEMON], { env: fakeList([msg({ type: "sessions" })], { limit: 3000 }), after: [`grep -v "ctl close" "<ROOT>/scene/log" | sort -u`], handback: "an answer no comfy-ai daemon gives" });
// The age: 17 MB take a while to send on a busy machine.
v("list: a sessions frame over 16 MiB", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "@REPEAT:1700000:0123456789@", openedAt: "@NOW-2000@" }])], { limit: 8000 }), after: [LOG_HEAD], capture: "files", tty: false, timeout: 120, normalize: [["  \\+[0-9]+s(\\r?\\n)", "  +<AGE>s$1"]] });
v("list: the TypeScript daemon, a tab whose title has U+2028", ["list", "--daemon", DAEMON], { env: scene({ real: true, tabs: [{ id: "s1", title: "a b" }] }), after: [LOG], normalize: [["  \\+[0-9]+s(\\r?\\n)", "  +<AGE>s$1"]] });

const STATE_HEAD = `sed -E 's/"token": "[^"]*"/"token": T/; s/:[0-9]+"/:P"/; s/"pairedAt": [0-9]+/"pairedAt": N/' "${STATE}" | cut -c1-60; wc -c < "${STATE}"`;
// Without the daemon's own log: its 1.1 MB line may still be on its way out
// when the stand-in stops it, and what follows it is then lost or not.
const LOG_HEAD_NOT_DAEMON = 'grep -v "^daemon:" "<ROOT>/scene/log" | cut -c1-300; grep -v "^daemon:" "<ROOT>/scene/log" | wc -c';
v("pair: a title of 1.1 MB", ["pair", `${DAEMON}/pair/BIG`], { env: scene(realPair([{ id: "s1", title: "@REPEAT:110000:0123456789@", pair: "BIG" }])), after: [LOG_HEAD_NOT_DAEMON, STATE_HEAD], capture: "files", tty: false, timeout: 120 });
v("pair: a title nested 300 deep", ["pair", `${DAEMON}/pair/DEEP`], { env: scene(realPair([{ hello: `{"v":1,"type":"hello","sessionId":"s1","title":${nest(300)}}`, pair: "DEEP" }])), after: [`grep -v "^daemon:" "<ROOT>/scene/log"`] });
v("pair: a title that is an empty string", ["pair", `${DAEMON}/pair/E`], { env: scene(realPair([{ id: "s1", title: "", pair: "E" }])), after: [LOG] });
v("pair: a title 0.30000000000000004", ["pair", `${DAEMON}/pair/N`], { env: scene(realPair([{ hello: '{"v":1,"type":"hello","sessionId":"s1","title":0.30000000000000004}', pair: "N" }])), after: [LOG] });
v("pair: a doubled slash in the path", ["pair", `${DAEMON}//pair/C`], { env: scene(realPair([{ id: "s1", pair: "C" }])), after: [LOG], handback: "a path bun's fetch does not send as written (two slashes at its start)" });
v("pair: a percent escape in the code", ["pair", `${DAEMON}/pair/C%41`], { env: scene(realPair([{ id: "s1", title: "T", pair: "C%41" }])), after: [LOG] });
v("pair: a fake answer with a byte order mark", ["pair", `${DAEMON}/pair/x`], { env: scene({ statePath: STATE, http: { "/pair/x": { status: 200, body: '﻿{"ok":true,"sessionId":"s","token":"t"}' } } }), after: [LOG_SET], handback: "a body with a byte order mark" });

// ═══════════════════════════ the repairs after verification ═══════════════════════════
//
// Each pins a repair: any depth of nesting as JavaScriptCore reads it (and
// String()/JSON.stringify to json::MAX_NEST, 1000 levels), messages up to
// bun's 128 MiB, JavaScript's numbers to the last digit, bun's words for a
// string exit code, a claim answered whatever the daemon says, and what bun
// reads before the program.

const DEEP = 100000;
for (const [name, raw] of [
  ["the string it's", '"it\'s"'],
  ['a string with " and \'', '"say \\"hi\\" it\'s"'],
  ["a string with a backslash and a newline", '"back\\\\slash\\nnext"'],
  ["a string with an escape sequence", '"\\u001b[31mred"'],
  ["a 28-character string", '"abcdefghijklmnopqrstuvwxyz01"'],
  ["a 29-character string", '"abcdefghijklmnopqrstuvwxyz012"'],
  ["a long string with a quote past the cut", `"${"a".repeat(29)}'"`],
  ["15 emoji, cut inside a pair", `"${"😀".repeat(15)}"`],
  ["a string with a lone surrogate", '"x\\udfffy"'],
  ["the string 0x20000000000003", '"0x20000000000003"'],
  ["the string 0xfffffffffffffffff", '"0xfffffffffffffffff"'],
  ["the string 0o and 30 sevens", `"0o${"7".repeat(30)}"`],
  ["the string 0x and 300 f's", `"0x${"f".repeat(300)}"`],
  ["the string 0x1fffffffffffff", '"0x1fffffffffffff"'],
  ["1459077941253781.25 (two nearest, the even one)", "1459077941253781.25"],
  ["1152921504606847232", "1152921504606847232"],
  ["5e-324", "5e-324"],
  ["1.7976931348623157e308", "1.7976931348623157e308"],
  [`an array nested ${DEEP} deep`, `@NEST:${DEEP}@`],
]) {
  add(`eval: exit code ${name}`, ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", exitCode: "%RAW%" }).replace('"%RAW%"', raw)]), after: [LOG] });
}
add(`eval: a result with an extra field nested ${DEEP} deep`, ["eval", "ls"], { env: fakeEval([result({ stdout: "out\n", exitCode: 0 }).replace(/}$/, `,"extra":@NEST:${DEEP}@}`)]), after: [LOG] });
for (const [name, raw] of [
  ["an array of numbers", "[0.30000000000000004,1459077941253781.25,1e21]"],
  ["a string with a lone surrogate", '"a\\ud800b"'],
  ["an array nested 1000 deep (as deep as this port goes)", nest(1000)],
]) {
  add(`eval: an error message ${name}`, ["eval", "ls"], { env: fakeEval([msg({ type: "error", message: "%RAW%", opId: "@OPID@" }).replace('"%RAW%"', raw)]), after: [LOG] });
}
add(`kill: a state nested ${DEEP} deep`, ["kill"], { env: scene({ statePath: STATE, stateText: `{"sessionId":"s1","daemonUrl":"http://127.0.0.1:1","x":@NEST:${DEEP}@}` }), after: [LOG] });
add(`list: a session with a field nested ${DEEP} deep`, ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "T", openedAt: "@NOW-2000@" }]).replace(/}\]}$/, `,"x":@NEST:${DEEP}@}]}`)], { limit: 3000 }), after: [LOG] });
add("list: a title nested 1000 deep (as deep as this port goes)", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "%RAW%", openedAt: "@NOW-2000@" }]).replace('"%RAW%"', nest(1000))], { limit: 3000 }), after: [LOG] });
add("list: a title nested 1001 deep goes back", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "%RAW%", openedAt: "@NOW-2000@" }]).replace('"%RAW%"', nest(1001))], { limit: 10000 }), after: [LOG_SET], handback: "String() deeper than this port goes (read-only: asked again)" });
add("list: titles with numbers JavaScript writes to the last digit", ["list", "--daemon", DAEMON], {
  env: fakeList([sessions([{ id: "%A%", title: "%B%", openedAt: "@NOW-2000@" }]).replace('"%A%"', "1459077941253781.25").replace('"%B%"', "[0.30000000000000004,1152921504606847232]")]),
  after: [LOG],
});
// bun 1.4.0's client drops the connection (and the TypeScript waits);
// 1.4.4's fires `error` (`error: list failed`): it goes back, read-only.
add("list: a sessions frame over 128 MiB goes back", ["list", "--daemon", DAEMON], { env: fakeList([sessions([{ id: "a", title: "@REPEAT:13500000:0123456789@", openedAt: "@NOW-2000@" }])], { limit: 8000 }), after: [`grep -v "ctl close" "<ROOT>/scene/log" | sort -u`], tty: false, timeout: 120, handback: "a message over bun's limit: what its client does then changes with bun's version (read-only: asked again)" });

add("pair: three slashes in the path go back", ["pair", `${DAEMON}///pair/C`], { env: scene(realPair([{ id: "s1", pair: "C" }])), after: [LOG], handback: "a path bun's fetch does not send as written (two slashes at its start)" });
add("pair: a title with a lone surrogate", ["pair", `${DAEMON}/pair/L`], { env: scene(realPair([{ hello: '{"v":1,"type":"hello","sessionId":"s1","title":"a\\ud800b"}', pair: "L" }])), after: [LOG] });
add("pair: a title with two nearest numbers", ["pair", `${DAEMON}/pair/T`], { env: scene(realPair([{ hello: '{"v":1,"type":"hello","sessionId":"s1","title":[1459077941253781.25,1152921504606847232,5e-324]}', pair: "T" }])), after: [LOG] });
add("pair: a title nested 1000 deep (as deep as this port goes)", ["pair", `${DAEMON}/pair/D`], {
  env: scene(realPair([{ hello: '{"v":1,"type":"hello","sessionId":"s1","title":@NEST:1000@}', pair: "D" }])),
  // The state file (2 MB of indentation) by its checksum; the log without
  // its lines and the daemon's.
  after: [`grep -v -e "^daemon:" -e "^ " "<ROOT>/scene/log" | cut -c1-300`, `sed -E 's/"token": "[^"]*"/"token": T/; s/:[0-9]+"/:P"/; s/"pairedAt": [0-9]+/"pairedAt": N/' "${STATE}" | cksum; wc -c < "${STATE}"`],
});
add("pair: a server answering an object with odd keys", ["pair", `${DAEMON}/pair/x`], {
  env: fakePair(200, '{"ok":true,"sessionId":"s","token":"t","title":{"k\\udc00":1,"b":2,"b":[true],"1":"one","__proto__":null}}'),
  after: [LOG],
});
// At 500 after a claim (bun's error page where the daemon's handler threw)
// the binary cannot hand back, and ends with the Rust-only message: no case.
for (const [name, status] of [["200", 200], ["404", 404]]) {
  add(`pair: a server answering an HTML page with ${name} goes back`, ["pair", `${DAEMON}/pair/x`], { env: scene({ statePath: STATE, http: { "/pair/x": { status, body: "<!doctype html>\n<html><body>Internal Server Error</body></html>\n", type: "text/html;charset=utf-8" } } }), after: [LOG_SET], handback: NOT_JSON });
}
add("pair: an HTML page from a path that is not a claim goes back", ["pair", `${DAEMON}/other`], { env: scene({ statePath: STATE, http: { "/other": { status: 200, body: "<p>hi</p>", type: "text/html" } } }), after: [LOG_SET], handback: NOT_JSON });

for (const [name, file, text, back] of [
  ["a tsconfig.json with relative paths", "tsconfig.json", '{"compilerOptions":{"paths":{"@/*":["./src/*"],"x":["../x"]},"jsxFactory":"React.createElement","importsNotUsedAsValues":"remove"}}'],
  ["a tsconfig.json with baseUrl and paths", "tsconfig.json", '{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}'],
  ["a tsconfig.json with a path that is not relative and no baseUrl", "tsconfig.json", '{"compilerOptions":{"paths":{"@/*":["src/*"]}}}', true],
  ["a tsconfig.json with a key twice", "tsconfig.json", '{"compilerOptions":{"strict":true,"strict":false}}', true],
  ["a package.json with a key twice", "package.json", '{"name":"a","name":"b"}', true],
  ["a package.json with a key twice deep inside", "package.json", '{"scripts":{"a":"x","a":"y"}}', true],
  ["a package.json with browser strings and booleans", "package.json", '{"browser":{"./a.js":"./b.js","fs":false}}'],
  ["a package.json with a browser mapping to null", "package.json", '{"browser":{"a":null}}', true],
]) {
  add(`startup: ${name}`, ["logout"], { files: { [file]: text }, after: [SHOW_STATE], ...(back ? { handback: BUN_FILES } : {}) });
}
add("startup: NO_COLOR empty and FORCE_COLOR=1 go back too", ["logout"], { env: { NO_COLOR: "", FORCE_COLOR: "1" }, after: [SHOW_STATE], normalize: PID, handback: COLOURS_BOTH });

// ═══════════════════════════ versions ═══════════════════════════
//
// `list` shows which comfy-ai the daemon and each tab run, as the daemon's
// answer says (README, "Versions"): a tab's after its age, the daemon's on
// stderr, each marked when it is older or newer than this comfy-ai. A
// version is shown only when it is plain (ts/versions.ts, plainVersion).
// @VERSION@ is this comfy-ai's own, from package.json.

const withVersion = (version, list) => sessions(list).replace(/^\{"v":1,"type":"sessions",/, `{"v":1,"type":"sessions","version":${JSON.stringify(version)},`);
const TABS = [
  { id: "same", title: "Same", openedAt: "@NOW-2000@", version: "@VERSION@" },
  { id: "older", title: "Older", openedAt: "@NOW-2000@", version: "0.0.1" },
  { id: "newer", openedAt: "@NOW-2000@", version: "999.0.0" },
  { id: "pre", title: "Pre-release", openedAt: "@NOW-2000@", version: "@VERSION@-rc.1" },
  { id: "build", title: "Build", openedAt: "@NOW-2000@", version: "@VERSION@+b.7" },
  { id: "none", title: "None", openedAt: "@NOW-2000@" },
];
add("versions: list, the daemon's and each tab's", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("@VERSION@", TABS)]), after: [LOG] });
add("versions: list, on a terminal", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("@VERSION@", TABS)]), after: [LOG], tty: true });
add("versions: list, no tabs", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("@VERSION@", [])]), after: [LOG] });
add("versions: list, a daemon older than this comfy-ai", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("0.0.1", TABS.slice(0, 2))]), after: [LOG] });
add("versions: list, a daemon newer than this comfy-ai", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("999.0.0", [])]), after: [LOG] });
add("versions: list, a daemon on a pre-release of this one", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("@VERSION@-beta.2", [])]), after: [LOG] });
add("versions: list, a newer daemon on a terminal", ["list", "--daemon", DAEMON], { env: fakeList([withVersion("999.0.0", TABS.slice(1, 3))]), after: [LOG], tty: true });
for (const [name, raw] of [
  ["a number", "1"],
  ["null", "null"],
  ["an object", '{"major":1}'],
  ["an array", '["1.2.3"]'],
  ["empty", '""'],
  ["with a v", '"v1.2.3"'],
  ["two numbers", '"1.2"'],
  ["four numbers", '"1.2.3.4"'],
  ["with white space", '" 1.2.3"'],
  ["with a line end", '"1.2.3\\n"'],
  ["an empty pre-release", '"1.2.3-"'],
  ["with an underscore", '"1.2.3-a_b"'],
  ["with a lone surrogate", '"1.2.3-\\ud800"'],
  ["non-ASCII digits", '"\\uff11.2.3"'],
  ["64 characters", `"1.2.3-${"a".repeat(58)}"`],
  ["65 characters", `"1.2.3-${"a".repeat(59)}"`],
]) {
  const list = sessions([{ id: "t", title: "T", openedAt: "@NOW-2000@", version: "%RAW%" }]).replace('"%RAW%"', raw);
  add(`versions: list, a version that is ${name}`, ["list", "--daemon", DAEMON], { env: fakeList([list.replace(/^\{"v":1,"type":"sessions",/, `{"v":1,"type":"sessions","version":${raw},`)]), after: [LOG] });
}
add("versions: list, a version given twice", ["list", "--daemon", DAEMON], {
  env: fakeList([`{"v":1,"type":"sessions","version":"0.0.1","sessions":[{"id":"t","openedAt":@NOW-2000@,"version":"999.0.0","version":"0.0.2"}],"version":"999.0.1"}`]),
  after: [LOG],
});
add("versions: list, long numbers and odd pre-release identifiers", ["list", "--daemon", DAEMON], {
  env: fakeList([withVersion("99999999999999999999.0.0", [{ id: "a", openedAt: "@NOW-2000@", version: "0.0.0-0001.x" }, { id: "b", openedAt: "@NOW-2000@", version: "@VERSION@-a..b" }])]),
  after: [LOG],
});
// The TypeScript's own daemon: it answers a tab's hello that names a version
// with its own (and the stand-in tabs that name none get nothing new), keeps
// that version, and says on stderr when it is another comfy-ai than its own;
// a tab of another protocol is not served.
const hello = (id, version) => JSON.stringify({ v: 1, type: "hello", sessionId: id, title: id, ...(version === undefined ? {} : { version }) });
add("versions: list, the TypeScript daemon and tabs that name their versions", ["list", "--daemon", DAEMON], {
  env: scene({ real: true, tabs: [{ hello: hello("same", "@VERSION@") }, { hello: hello("older", "0.0.1") }, { hello: hello("newer", "999.0.0") }, { hello: hello("odd", "v1") }, { id: "old-tab", title: "Old" }] }),
  after: [LOG],
  normalize: [["  \\+[0-9]+s(\\s)", "  +<AGE>s$1"]],
});
add("versions: list, the TypeScript daemon and a tab of another protocol", ["list", "--daemon", DAEMON], {
  env: scene({ real: true, tabs: [{ id: "s1", title: "One" }, { hello: '{"v":2,"type":"hello","sessionId":"two","version":"999.0.0"}' }] }),
  after: [LOG],
  normalize: [["  \\+[0-9]+s(\\s)", "  +<AGE>s$1"]],
});

// ═══════════════════════════ systems ═══════════════════════════
//
// The same cases run on Linux, macOS and Windows: rustify's parity runner
// reads "handback" and "skip" per system, keyed as node's process.platform
// names them. What differs is said here, for every case, rather than in each.

const WINDOWS_SKIPS = [
  [(c) => c.tty, "a terminal: the parity runner has none on Windows"],
  [(c) => (c.setup || []).some((line) => /\bln -s/.test(line)), "a symbolic link: Git Bash's ln -s copies instead"],
  [(c) => c.env?.COMFY_PARITY_UMASK || (c.after || []).some((line) => /cut -c1-10/.test(line)), "a POSIX file mode, which Git Bash reports as 644 whatever it is"],
];
for (const c of cases) {
  const why = WINDOWS_SKIPS.find(([applies]) => applies(c))?.[1];
  if (why) c.skip = { ...c.skip, win32: why };
}

// Every case that may connect names a stand-in or the closed port.
for (const c of cases) {
  const env = c.env || {};
  if (JSON.stringify(c).includes("@PORT@") && !env.COMFY_PARITY_SCENE) throw new Error(`${c.name}: @PORT@ without a scene`);
}

// ═══════════════════════════ write ═══════════════════════════

const out = {
  env: { COMFY_AI_DAEMON: "http://127.0.0.1:1" },
  // The port of a stand-in, which is new on every run.
  normalize: [["(daemon at http://(?:127\\.0\\.0\\.1|localhost)):[0-9]{4,5}", "$1:<PORT>"]],
  cases,
};
const text = JSON.stringify(out, null, 1) + "\n";
const target = path.join(HERE, "parity.json");
if (flags.has("--check")) {
  if (!fs.existsSync(target) || fs.readFileSync(target, "utf8") !== text) {
    console.error("rs/parity.json is not what rs/parity.gen.mjs writes; run `node rs/parity.gen.mjs`");
    process.exit(1);
  }
  console.error(`rs/parity.json is up to date (${cases.length} cases)`);
} else {
  fs.writeFileSync(target, text);
  const on = (system) => cases.filter((c) => !c.skip?.[system] && (typeof c.handback === "string" || c.handback?.[system])).length;
  const skipped = (system) => cases.filter((c) => c.skip?.[system]).length;
  console.error(`wrote rs/parity.json (${cases.length} cases; handed back on linux ${on("linux")}, darwin ${on("darwin")}, win32 ${on("win32")}; skipped on darwin ${skipped("darwin")}, win32 ${skipped("win32")})`);
}
