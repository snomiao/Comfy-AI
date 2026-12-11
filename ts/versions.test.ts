/**
 * Which comfy-ai each side runs (README, "Versions"): the hellos, the line a
 * browser side shows, the daemon's notices and what `list` prints, with old
 * and new sides on either end. `bun test`. Daemons listen on port 0 of
 * 127.0.0.1, and every command runs with a home of its own.
 */
import { afterAll, describe, expect, test } from 'bun:test'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import {
  COMFY_AI_VERSION,
  compareVersions,
  plainVersion,
  readHello,
  takeServerHello,
  versionLine
} from './versions'

const ROOT = join(import.meta.dir, '..')
const CLI = join(ROOT, 'ts', 'cli.ts')
// The daemon the tests start: this checkout's, or with COMFY_AI_TEST_DAEMON
// another comfy-ai's dist/cli.js, to see that a tab whose hello names no
// version sees the same traffic from both (`bun test -t 'byte for byte'`).
const DAEMON = process.env.COMFY_AI_TEST_DAEMON || CLI
const OWN = plainVersion(COMFY_AI_VERSION)!
const home = mkdtempSync(join(tmpdir(), 'comfy-ai-versions-'))
afterAll(() => rmSync(home, { recursive: true, force: true }))

/** The environment of every command here: no daemon of anyone's, no update check. */
function env(extra: Record<string, string> = {}): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(process.env)) {
    if (v !== undefined && !/^COMFY_/i.test(k)) out[k] = v
  }
  return {
    ...out,
    HOME: home,
    USERPROFILE: home,
    COMFY_AI_CONFIG_DIR: join(home, 'config'),
    COMFY_AI_UPDATES: 'off',
    COMFY_AI_DAEMON: 'http://127.0.0.1:1',
    ...extra
  }
}

async function run(args: string[], extra: Record<string, string> = {}) {
  const proc = Bun.spawn([process.execPath, ...args], { env: env(extra), stdout: 'pipe', stderr: 'pipe' })
  const [out, err, code] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited
  ])
  return { out, err, code }
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

async function until(what: string, check: () => boolean | Promise<boolean>, ms = 5000): Promise<void> {
  const end = Date.now() + ms
  while (!(await check())) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`)
    await wait(10)
  }
}

/** `comfy-ai serve --port 0 --verbose`, and what it says on stderr. */
async function startDaemon() {
  const proc = Bun.spawn([process.execPath, DAEMON, 'serve', '--port', '0', '--verbose'], {
    env: env(),
    stdout: 'ignore',
    stderr: 'pipe'
  })
  const reader = proc.stderr.getReader()
  const decoder = new TextDecoder()
  let text = ''
  while (!text.includes('Press Ctrl+C to stop.')) {
    const { value, done } = await reader.read()
    if (done) throw new Error(`the daemon did not start: ${text}`)
    text += decoder.decode(value)
  }
  void (async () => {
    for (;;) {
      const { value, done } = await reader.read()
      if (done) break
      text += decoder.decode(value)
    }
  })()
  const port = Number(/listening on http:\/\/127\.0\.0\.1:(\d+)/.exec(text)![1])
  const sessions = async () =>
    ((await (await fetch(`http://127.0.0.1:${port}/health`)).json()) as { sessions: number }).sessions
  return {
    port,
    log: () => text,
    sessions,
    stop: async () => {
      proc.kill()
      await proc.exited
    }
  }
}

/**
 * A proxy on port 0 in front of the daemon's /spa that keeps every text frame
 * as it was sent: `tab> …` from the tab, `tab< …` to it.
 */
function recordingProxy(daemonPort: number) {
  const frames: string[] = []
  type Link = { upstream: WebSocket; early: string[]; tab?: { send(text: string): unknown; close(): void } }
  const server = Bun.serve<Link>({
    port: 0,
    hostname: '127.0.0.1',
    async fetch(req, srv) {
      const upstream = new WebSocket(`ws://127.0.0.1:${daemonPort}/spa`)
      await new Promise((resolve, reject) => {
        upstream.addEventListener('open', resolve, { once: true })
        upstream.addEventListener('error', reject, { once: true })
      })
      const link: Link = { upstream, early: [] }
      upstream.addEventListener('message', (ev) => {
        const text = String(ev.data)
        frames.push(`tab< ${text}`)
        if (link.tab) link.tab.send(text)
        else link.early.push(text)
      })
      upstream.addEventListener('close', () => link.tab?.close())
      return srv.upgrade(req, { data: link }) ? undefined : new Response('no', { status: 400 })
    },
    websocket: {
      open(ws) {
        ws.data.tab = ws
        for (const text of ws.data.early) ws.send(text)
      },
      message(ws, raw) {
        const text = String(raw)
        frames.push(`tab> ${text}`)
        ws.data.upstream.send(text)
      },
      close(ws) {
        ws.data.upstream.close()
      }
    }
  })
  return { port: server.port, frames, stop: () => server.stop(true) }
}

/** A browser tab on /spa that sends `hello` once open and keeps every frame it gets. */
async function openTab(port: number, hello: Record<string, unknown>) {
  const frames: string[] = []
  const ws = new WebSocket(`ws://127.0.0.1:${port}/spa`)
  ws.addEventListener('message', (ev) => frames.push(String(ev.data)))
  await new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true })
    ws.addEventListener('error', reject, { once: true })
  })
  ws.send(JSON.stringify(hello))
  return { ws, frames }
}

describe('versions', () => {
  test('plainVersion takes 1.2.3, a pre-release and build metadata, and nothing else', () => {
    for (const v of ['1.2.3', '0.0.0', '1.2.3-beta.4', '1.2.3-0.a-b.--', '1.2.3+b.5', '1.2.3-rc.1+b-1', `1.2.3-${'a'.repeat(58)}`]) {
      expect(plainVersion(v)).toBe(v)
    }
    for (const v of ['', '1.2', '1.2.3.4', 'v1.2.3', ' 1.2.3', '1.2.3\n', '1.2.3-', '1.2.3+', '1.2.3+b+c', '1.2.3-a_b', '１.2.3', '1.2.3-\ud800', `1.2.3-${'a'.repeat(59)}`, 1, null, undefined, {}, ['1.2.3']]) {
      expect(plainVersion(v)).toBeNull()
    }
  })

  test('compareVersions orders them as semver does', () => {
    const order = ['1.0.0-alpha', '1.0.0-alpha.1', '1.0.0-alpha.beta', '1.0.0-beta', '1.0.0-beta.2', '1.0.0-beta.11', '1.0.0-rc.1', '1.0.0', '1.9.9', '1.10.0', '2.0.0', '10.0.0']
    for (let i = 0; i < order.length; i++) {
      for (let j = 0; j < order.length; j++) {
        expect(compareVersions(order[i]!, order[j]!)).toBe(Math.sign(i - j))
      }
    }
    expect(compareVersions('1.2.3+a', '1.2.3+b')).toBe(0)
    expect(compareVersions('01.2.3', '1.2.3')).toBe(0)
  })

  test('readHello reads a hello of any protocol version, and nothing else', () => {
    expect(readHello('{"v":1,"type":"hello","version":"1.4.0"}')).toEqual({ v: 1, version: '1.4.0' })
    expect(readHello('{"v":2,"type":"hello"}')).toEqual({ v: 2, version: null })
    expect(readHello('{"v":1,"type":"hello","version":"v1"}')).toEqual({ v: 1, version: null })
    for (const data of ['{"v":1,"type":"send"}', '{"type":"hello"}', '{"v":"1","type":"hello"}', '{"v":1.5,"type":"hello"}', 'null', '$ ', 'not json', new ArrayBuffer(2)]) {
      expect(readHello(data)).toBeNull()
    }
  })

  test('versionLine names both versions, and which side to update and how', () => {
    const extension = { name: 'extension', update: 'reinstall or update the extension' }
    const own = { v: 1, version: '1.4.0' }
    expect(versionLine({ v: 1, version: '1.3.0' }, extension, own)).toBe(
      'The comfy-ai server (1.3.0) is older than this extension (1.4.0): update the server with `comfy-ai upgrade`, then restart `comfy-ai serve`.'
    )
    expect(versionLine({ v: 1, version: '1.5.0' }, extension, own)).toBe(
      'This extension (1.4.0) is older than the comfy-ai server (1.5.0): reinstall or update the extension.'
    )
    expect(versionLine({ v: 2, version: '2.0.0' }, extension, own)).toBe(
      'The comfy-ai server (2.0.0) speaks protocol v2 and this extension (1.4.0) v1, so they cannot work together: reinstall or update the extension.'
    )
    expect(versionLine({ v: 0, version: null }, extension, own)).toBe(
      'The comfy-ai server (version not given) speaks protocol v0 and this extension (1.4.0) v1, so they cannot work together: update the server with `comfy-ai upgrade`, then restart `comfy-ai serve`.'
    )
    expect(versionLine({ v: 1, version: '1.4.0' }, extension, own)).toBeNull()
    expect(versionLine({ v: 1, version: '1.4.0+b' }, extension, own)).toBeNull()
    expect(versionLine({ v: 1, version: null }, extension, own)).toBeNull()
    // By default the side is this build.
    expect(versionLine({ v: 1, version: OWN }, extension)).toBeNull()
  })

  test('takeServerHello keeps the hello from the terminal; any other first message reaches it', async () => {
    const server = Bun.serve<string>({
      port: 0,
      hostname: '127.0.0.1',
      fetch: (req, srv) => (srv.upgrade(req, { data: new URL(req.url).pathname }) ? undefined : new Response('no', { status: 400 })),
      websocket: {
        open(ws) {
          if (ws.data === '/comfy') ws.send('{"v":1,"type":"hello","version":"0.0.1"}')
          ws.send('$ ')
        },
        message() {}
      }
    })
    try {
      for (const [path, hellos, shown] of [
        ['/comfy', [{ v: 1, version: '0.0.1' }], ['$ ']],
        ['/pty', [], ['$ ']]
      ] as const) {
        const ws = new WebSocket(`ws://127.0.0.1:${server.port}${path}`)
        const seen: unknown[] = []
        const terminal: string[] = []
        takeServerHello(ws, (hello) => seen.push(hello))
        // What the AttachAddon does: everything else goes to the terminal.
        ws.addEventListener('message', (ev) => terminal.push(String(ev.data)))
        await until('the prompt', () => terminal.length > 0)
        expect(seen).toEqual([...hellos])
        expect(terminal).toEqual([...shown])
        ws.close()
      }
    } finally {
      server.stop(true)
    }
  })
})

describe('the daemon', () => {
  test('a tab whose hello names no version sees byte for byte the traffic it saw before (the mock SPA in its old mode)', async () => {
    const daemon = await startDaemon()
    const proxy = recordingProxy(daemon.port)
    const mock = Bun.spawn([process.execPath, join(ROOT, 'ts', 'mock-spa.ts')], {
      env: env({
        COMFY_AI_MOCK_OLD: '1',
        COMFY_AI_DAEMON: `ws://127.0.0.1:${proxy.port}`,
        COMFY_AI_SESSION: 's1',
        COMFY_AI_TITLE: 'One',
        COMFY_AI_PAIR_CODE: 'CODE1'
      }),
      stdout: 'ignore',
      stderr: 'pipe'
    })
    const at = { COMFY_AI_DAEMON: `http://127.0.0.1:${daemon.port}` }
    try {
      await until('the session', async () => (await daemon.sessions()) === 1)
      await until('the pairing code', () => proxy.frames.some((frame) => frame.includes('"pair-request"')))
      const claim = await (await fetch(`http://127.0.0.1:${daemon.port}/pair/CODE1`)).json()
      expect(claim).toMatchObject({ ok: true, sessionId: 's1', title: 'One' })
      expect(await run([CLI, 'send', 'hi', '-s', 's1'], at)).toEqual({ out: '', err: '', code: 0 })
      await until('the echo', () => proxy.frames.some((frame) => frame.includes('(mock-spa received: hi)')))
      expect(await run([CLI, 'eval', 'ls', '-s', 's1'], at)).toEqual({ out: '(mock-spa eval) ls\n', err: '', code: 0 })
      expect((await run([CLI, 'kill', 's1'], at)).code).toBe(0)
      await until('the abort', () => proxy.frames.some((frame) => frame.includes('"abort"')))
      await wait(200)
    } finally {
      mock.kill()
      await mock.exited
      proxy.stop()
      await daemon.stop()
    }
    // Each way in order, with the eval's random opId written <opId>: what
    // comfy-ai 1.3.0's daemon sends and takes, and nothing more.
    const uuid = /[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g
    const way = (prefix: string) => proxy.frames.filter((frame) => frame.startsWith(prefix)).map((frame) => frame.replace(uuid, '<opId>'))
    expect(way('tab< ')).toEqual([
      'tab< {"v":1,"type":"paired","code":"CODE1"}',
      'tab< {"v":1,"type":"send","text":"hi","source":"remote"}',
      'tab< {"v":1,"type":"eval","opId":"<opId>","script":"ls"}',
      'tab< {"v":1,"type":"abort"}'
    ])
    expect(way('tab> ')).toEqual([
      'tab> {"v":1,"type":"hello","sessionId":"s1","title":"One"}',
      'tab> {"v":1,"type":"pair-request","code":"CODE1"}',
      'tab> {"v":1,"type":"event","payload":{"kind":"message","role":"user","text":"hi"}}',
      'tab> {"v":1,"type":"event","payload":{"kind":"message","role":"assistant","text":"(mock-spa received: hi)"}}',
      'tab> {"v":1,"type":"evalResult","opId":"<opId>","stdout":"(mock-spa eval) ls\\n","stderr":"","exitCode":0}'
    ])
    const said = await new Response(mock.stderr).text()
    expect(said).toContain('[mock-spa] <- abort')
    expect(said).not.toContain('comfy-ai server')
    expect(said).not.toContain('daemon runs')
  }, 30_000)

  test('a tab that names its version gets the daemon\'s; list shows both, and the daemon says when they differ', async () => {
    const daemon = await startDaemon()
    try {
      const tabs = [
        await openTab(daemon.port, { v: 1, type: 'hello', sessionId: 'same', title: 'Same', version: OWN }),
        await openTab(daemon.port, { v: 1, type: 'hello', sessionId: 'older', version: '0.0.1' }),
        await openTab(daemon.port, { v: 1, type: 'hello', sessionId: 'newer', title: 'Newer', version: '999.0.0' }),
        await openTab(daemon.port, { v: 1, type: 'hello', sessionId: 'odd', title: 'Odd', version: 'v1' })
      ]
      const old = await openTab(daemon.port, { v: 1, type: 'hello', sessionId: 'old', title: 'Old' })
      await until('the sessions', async () => (await daemon.sessions()) === 5)
      await until("the daemon's hellos", () => tabs.every((tab) => tab.frames.length === 1))
      for (const tab of tabs) expect(JSON.parse(tab.frames[0]!)).toEqual({ v: 1, type: 'hello', version: COMFY_AI_VERSION })
      const list = await run([CLI, 'list', '--daemon', `http://127.0.0.1:${daemon.port}`])
      expect(list.code).toBe(0)
      expect(list.out.replace(/\+\d+s/g, '+Ns')).toBe(
        [
          `same  Same  +Ns  comfy-ai ${OWN}`,
          `older  (untitled)  +Ns  comfy-ai 0.0.1, older than this comfy-ai (${OWN})`,
          `newer  Newer  +Ns  comfy-ai 999.0.0, newer than this comfy-ai (${OWN})`,
          'odd  Odd  +Ns',
          'old  Old  +Ns',
          ''
        ].join('\n')
      )
      expect(list.err).toBe(`daemon: comfy-ai ${OWN}\n`)
      expect(daemon.log()).toContain(
        `comfy-ai: tab older runs comfy-ai 0.0.1, older than this server (${OWN}): reinstall or update the extension or userscript in that browser.\n`
      )
      expect(daemon.log()).toContain(
        `comfy-ai: tab newer runs comfy-ai 999.0.0, newer than this server (${OWN}): update the server with \`comfy-ai upgrade\`, then restart \`comfy-ai serve\`.\n`
      )
      for (const id of ['same', 'odd', 'old']) expect(daemon.log()).not.toContain(`tab ${id} runs`)
      // The tab whose hello named no version got nothing.
      expect(old.frames).toEqual([])
      for (const tab of [...tabs, old]) tab.ws.close()
    } finally {
      await daemon.stop()
    }
  }, 30_000)

  test('a tab of another protocol version is told so, and not served', async () => {
    const daemon = await startDaemon()
    try {
      const tab = await openTab(daemon.port, { v: 2, type: 'hello', sessionId: 'two', version: '999.0.0' })
      await until('the notice', () => daemon.log().includes('protocol v2'))
      await until("the daemon's hello", () => tab.frames.length === 1)
      expect(daemon.log()).toContain(
        'comfy-ai: a tab speaks protocol v2 and this server v1, so they cannot work together: update the server with `comfy-ai upgrade`, then restart `comfy-ai serve`.\n'
      )
      expect(await daemon.sessions()).toBe(0)
      // What a browser side of protocol v2 learns from the daemon's hello.
      const hello = readHello(tab.frames[0])!
      expect(versionLine(hello, { name: 'extension', update: 'reinstall or update the extension' }, { v: 2, version: '999.0.0' })).toBe(
        `The comfy-ai server (${OWN}) speaks protocol v1 and this extension (999.0.0) v2, so they cannot work together: update the server with \`comfy-ai upgrade\`, then restart \`comfy-ai serve\`.`
      )
      tab.ws.close()
    } finally {
      await daemon.stop()
    }
  }, 30_000)
})

describe('against an older comfy-ai', () => {
  /**
   * A daemon as comfy-ai 1.3.0 and before is: no hello of its own, a tab's
   * hello taken for its sessionId and title only, and `sessions` without
   * versions. It sends each tab an eval once the tab has said hello.
   */
  function oldDaemon() {
    const received: string[] = []
    const server = Bun.serve<string>({
      port: 0,
      hostname: '127.0.0.1',
      fetch: (req, srv) => (srv.upgrade(req, { data: new URL(req.url).pathname }) ? undefined : new Response('no', { status: 400 })),
      websocket: {
        message(ws, raw) {
          const text = String(raw)
          received.push(text)
          const msg = JSON.parse(text)
          const path = ws.data
          if (path === '/spa' && msg.type === 'hello') ws.send('{"v":1,"type":"eval","opId":"op1","script":"ls"}')
          if (path === '/ctl' && msg.type === 'list') {
            ws.send(`{"v":1,"type":"sessions","sessions":[{"id":"s1","title":"One","openedAt":${Date.now() - 2000}}]}`)
          }
        }
      }
    })
    return { server, received }
  }

  test('a new browser side works with an old daemon, and shows no line', async () => {
    const { server, received } = oldDaemon()
    const mock = Bun.spawn([process.execPath, join(ROOT, 'ts', 'mock-spa.ts')], {
      env: env({ COMFY_AI_DAEMON: `ws://127.0.0.1:${server.port}`, COMFY_AI_SESSION: 's1', COMFY_AI_TITLE: 'One' }),
      stdout: 'ignore',
      stderr: 'pipe'
    })
    try {
      await until('the eval result', () => received.some((text) => text.includes('"evalResult"')))
      const hello = JSON.parse(received[0]!)
      expect(hello).toEqual({ v: 1, type: 'hello', sessionId: 's1', title: 'One', version: COMFY_AI_VERSION })
      expect(JSON.parse(received.find((text) => text.includes('"evalResult"'))!)).toEqual({
        v: 1,
        type: 'evalResult',
        opId: 'op1',
        stdout: '(mock-spa eval) ls\n',
        stderr: '',
        exitCode: 0
      })
    } finally {
      mock.kill()
      await mock.exited
      server.stop(true)
    }
    const said = await new Response(mock.stderr).text()
    expect(said).toContain('[mock-spa] <- eval')
    expect(said).not.toContain('comfy-ai server')
    expect(said).not.toContain('daemon runs')
  }, 30_000)

  test('a browser side newer than the daemon says to update the daemon, and how', async () => {
    // A daemon on 0.0.1 that answers a hello naming a version with its own.
    const server = Bun.serve({
      port: 0,
      hostname: '127.0.0.1',
      fetch: (req, srv) => (srv.upgrade(req) ? undefined : new Response('no', { status: 400 })),
      websocket: {
        message(ws, raw) {
          if (typeof JSON.parse(String(raw)).version === 'string') ws.send('{"v":1,"type":"hello","version":"0.0.1"}')
        }
      }
    })
    const mock = Bun.spawn([process.execPath, join(ROOT, 'ts', 'mock-spa.ts')], {
      env: env({ COMFY_AI_DAEMON: `ws://127.0.0.1:${server.port}` }),
      stdout: 'ignore',
      stderr: 'pipe'
    })
    let said = ''
    const reader = mock.stderr.getReader()
    try {
      await until('the line', async () => {
        const { value } = await reader.read()
        said += new TextDecoder().decode(value)
        return said.includes('comfy-ai serve')
      })
    } finally {
      mock.kill()
      await mock.exited
      server.stop(true)
    }
    expect(said).toContain(
      `[mock-spa] The comfy-ai server (0.0.1) is older than this mock SPA (${OWN}): update the server with \`comfy-ai upgrade\`, then restart \`comfy-ai serve\`.\n`
    )
  }, 30_000)

  test('list against an old daemon lists as before, and says the daemon is older', async () => {
    const { server } = oldDaemon()
    try {
      const list = await run([CLI, 'list', '--daemon', `http://127.0.0.1:${server.port}`])
      expect(list.code).toBe(0)
      expect(list.out).toMatch(/^s1 {2}One {2}\+2s\n$/)
      expect(list.err).toBe(
        `daemon: a comfy-ai older than ${OWN}, which does not say its version: restart \`comfy-ai serve\` to run ${OWN}\n`
      )
    } finally {
      server.stop(true)
    }
  }, 30_000)
})
