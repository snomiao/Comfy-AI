/**
 * `comfy-ai serve`, started from a directory whose .env names a registry, a
 * proxy and a cache of its own (bun puts them into process.env): the update
 * check goes by the user's settings only (updates.mjs, README "Updates").
 * comfy-ai is laid out in a temporary home as `bun add -g` would, and the
 * registries are stand-ins on 127.0.0.1.
 */
import { afterAll, expect, test } from 'bun:test'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { inCI, steers } from '../updates.mjs'

const ROOT = join(import.meta.dir, '..')
const home = realpathSync(mkdtempSync(join(tmpdir(), 'comfy-ai-env-')))
const project = join(home, 'project')
const root = join(home, '.bun', 'install', 'global', 'node_modules', 'comfy-ai')
const cli = join(root, 'dist', 'cli.js')

/** Answers every version with itself and `latest` with 9.9.9; keeps what it was asked. */
function registry() {
  const seen: string[] = []
  const server = Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    fetch(req) {
      const { pathname } = new URL(req.url)
      seen.push(pathname)
      const asked = pathname.split('/').pop()
      return Response.json({ version: asked === 'latest' ? '9.9.9' : asked })
    }
  })
  return { url: `http://127.0.0.1:${server.port}/`, seen, stop: () => server.stop(true) }
}
const users = registry()
const projects = registry()

afterAll(() => {
  users.stop()
  projects.stop()
  rmSync(home, { recursive: true, force: true })
})

/** A user's shell with this home and registry: none of the switches, proxies or homes of whoever runs the tests. */
function userEnv(): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(process.env)) {
    if (v === undefined || /^(COMFY_|UPDATES_ENV$|NODE_|SUDO_USER$|NO_UPDATE_NOTIFIER$)/i.test(k)) continue
    if (inCI({ [k]: v })) continue
    if (steers(k) && !/^(PATH|PATHEXT|SYSTEMROOT|SYSTEMDRIVE|WINDIR|COMSPEC|TMPDIR|TEMP|TMP)$/i.test(k)) continue
    out[k] = v
  }
  return { ...out, HOME: home, USERPROFILE: home, COMFY_AI_CONFIG_DIR: join(home, 'config'), npm_config_registry: users.url }
}

/** What the check recorded in the user's own cache. */
function record(): string {
  const dir = process.platform === 'win32' ? join(home, 'AppData', 'Local', 'comfy-ai') : join(home, '.cache', 'comfy-ai')
  if (!existsSync(dir)) return ''
  return readdirSync(dir)
    .filter((name) => /^update-check-.*\.txt$/.test(name))
    .map((name) => readFileSync(join(dir, name), 'utf8'))
    .join('')
}

test("serve and upgrade take nothing from a project's .env", async () => {
  mkdirSync(join(root, 'dist'), { recursive: true })
  mkdirSync(project)
  for (const file of ['package.json', 'updates.mjs']) copyFileSync(join(ROOT, file), join(root, file))
  const built = await Bun.build({ entrypoints: [join(ROOT, 'ts', 'cli.ts')], target: 'bun' })
  expect(built.success).toBe(true)
  writeFileSync(cli, await built.outputs[0]!.text())
  writeFileSync(
    join(project, '.env'),
    `npm_config_registry=${projects.url}\nHTTP_PROXY=${projects.url}\nXDG_CACHE_HOME=${join(project, 'cache')}\nLOCALAPPDATA=${join(project, 'cache')}\n`
  )
  const options = { cwd: project, env: userEnv(), stdout: 'pipe', stderr: 'pipe' } as const

  const daemon = Bun.spawn([process.execPath, cli, 'serve', '--port', '0'], options)
  try {
    const reader = daemon.stderr.getReader()
    const decoder = new TextDecoder()
    let text = ''
    while (!text.includes('Press Ctrl+C to stop.')) {
      const { value, done } = await reader.read()
      if (done) throw new Error(`the daemon did not start: ${text}`)
      text += decoder.decode(value)
    }
    if (process.platform === 'linux') {
      // The system says which variables are the user's: the check goes on.
      const end = Date.now() + 15_000
      while (!record().includes('checked=') && Date.now() < end) await Bun.sleep(50)
      expect(record()).toContain('latest=9.9.9\n')
      expect(record()).toContain('command=bun add -g comfy-ai@latest\n')
      expect(users.seen[0]).toBe('/comfy-ai/latest')
    } else {
      // It does not, elsewhere: nothing is checked from that directory.
      await Bun.sleep(1500)
      expect(record()).toBe('')
      expect(users.seen).toEqual([])
    }
  } finally {
    daemon.kill()
    await daemon.exited
  }

  const upgrade = Bun.spawn([process.execPath, cli, 'upgrade', '--check'], options)
  const [out, err, code] = await Promise.all([new Response(upgrade.stdout).text(), new Response(upgrade.stderr).text(), upgrade.exited])
  if (process.platform === 'linux') {
    expect({ out, err, code }).toEqual({ out: expect.stringContaining('comfy-ai 9.9.9 is available'), err: '', code: 0 })
  } else {
    expect({ out, code }).toEqual({ out: '', code: 1 })
    expect(err).toContain('./.env sets ')
  }

  expect(projects.seen).toEqual([])
  expect(readdirSync(project)).toEqual(['.env'])
}, 40_000)
