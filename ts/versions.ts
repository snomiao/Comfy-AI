/**
 * Which comfy-ai each side runs (README, "Versions"). A hello carries the
 * protocol version `v` and the comfy-ai `version` of the side that sends it;
 * both are optional for the other side, and a hello without `version` is
 * taken as it always was. This file has no DOM and no node in it: the CLI,
 * the daemon, the mock SPA, the extension and the userscript all use it.
 */
import { version } from '../package.json'

import { PROTOCOL_VERSION } from './protocol'

/** The comfy-ai version this was built from. */
export const COMFY_AI_VERSION: string = version

/**
 * A version as a peer sends it (`1.2.3`, `1.2.3-beta.4`, `1.2.3+build`, at
 * most 64 characters), or null for anything else, which is shown nowhere.
 */
export function plainVersion(value: unknown): string | null {
  return typeof value === 'string' &&
    value.length <= 64 &&
    /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(value)
    ? value
    : null
}

function compareDigits(a: string, b: string): number {
  const x = a.replace(/^0+(?=\d)/, '')
  const y = b.replace(/^0+(?=\d)/, '')
  if (x.length !== y.length) return x.length > y.length ? 1 : -1
  return x === y ? 0 : x > y ? 1 : -1
}

function parts(v: string): { core: string[]; pre: string[] } {
  const bare = v.split('+')[0]!
  const dash = bare.indexOf('-')
  return {
    core: (dash < 0 ? bare : bare.slice(0, dash)).split('.'),
    pre: dash < 0 ? [] : bare.slice(dash + 1).split('.')
  }
}

/**
 * 1 when plain version `a` is newer than `b`, -1 when older, 0 when the same,
 * in semver's order (as updates.mjs compares them).
 */
export function compareVersions(a: string, b: string): number {
  const x = parts(a)
  const y = parts(b)
  for (let i = 0; i < 3; i++) {
    const c = compareDigits(x.core[i] ?? '0', y.core[i] ?? '0')
    if (c) return c
  }
  if (!x.pre.length && !y.pre.length) return 0
  if (!x.pre.length) return 1
  if (!y.pre.length) return -1
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i]
    const q = y.pre[i]
    if (p === undefined) return -1
    if (q === undefined) return 1
    const pn = /^\d+$/.test(p)
    const qn = /^\d+$/.test(q)
    if (pn && qn) {
      const c = compareDigits(p, q)
      if (c) return c
    } else if (pn !== qn) return pn ? -1 : 1
    else if (p !== q) return p > q ? 1 : -1
  }
  return 0
}

/** What a hello says: its protocol version, and its comfy-ai version if it names one. */
export interface Hello {
  v: number
  version: string | null
}

/**
 * The hello in a WebSocket message: `{ "v": <integer>, "type": "hello", … }`
 * as text, of any protocol version, or null for any other message.
 */
export function readHello(data: unknown): Hello | null {
  if (typeof data !== 'string') return null
  let msg: unknown
  try {
    msg = JSON.parse(data)
  } catch {
    return null
  }
  if (!msg || typeof msg !== 'object') return null
  const { v, type, version } = msg as Record<string, unknown>
  if (type !== 'hello' || typeof v !== 'number' || !Number.isInteger(v)) return null
  return { v, version: plainVersion(version) }
}

/** A browser side: what it is called, and how its user updates it. */
export interface BrowserSide {
  /** "extension", "userscript", … */
  name: string
  /** "reinstall or update the extension" */
  update: string
}

/** How to update the daemon. */
export const UPDATE_SERVER = 'update the server with `comfy-ai upgrade`, then restart `comfy-ai serve`'

/**
 * The line a browser side shows once the server's hello has come, or null
 * when the two run the same comfy-ai, or the server names no version. It
 * names both versions and says which side to update, and how.
 */
export function versionLine(
  server: Hello,
  side: BrowserSide,
  own: Hello = { v: PROTOCOL_VERSION, version: plainVersion(COMFY_AI_VERSION) }
): string | null {
  const theirs = server.version ?? 'version not given'
  const ours = own.version ?? 'version not given'
  if (server.v !== own.v) {
    const fix = server.v > own.v ? side.update : UPDATE_SERVER
    return `The comfy-ai server (${theirs}) speaks protocol v${server.v} and this ${side.name} (${ours}) v${own.v}, so they cannot work together: ${fix}.`
  }
  if (!server.version || !own.version) return null
  const order = compareVersions(server.version, own.version)
  if (order < 0) return `The comfy-ai server (${theirs}) is older than this ${side.name} (${ours}): ${UPDATE_SERVER}.`
  if (order > 0) return `This ${side.name} (${ours}) is older than the comfy-ai server (${theirs}): ${side.update}.`
  return null
}

/**
 * Takes the server's hello, when it is the first message on `ws`, from the
 * listeners added after this one (call it before them) and hands it to
 * `onHello`. Any other first message goes on to them as before: a server
 * that sends no hello (a terminal server, an older comfy-ai) sees no change.
 */
export function takeServerHello(ws: WebSocket, onHello: (hello: Hello) => void): void {
  let first = true
  ws.addEventListener('message', (ev) => {
    if (!first) return
    first = false
    const hello = readHello(ev.data)
    if (!hello) return
    ev.stopImmediatePropagation()
    onHello(hello)
  })
}
