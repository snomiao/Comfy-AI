/**
 * Test helper: connects to the daemon as if it were a browser SPA.
 * Replies to `eval` requests by echoing the script as stdout, and
 * accepts `send` messages by emitting an "event" back so a `tail` shows
 * activity. Useful for local development without the real frontend.
 * Its hello names its comfy-ai version, and it says so when the daemon's
 * hello names another one (README, "Versions"). With COMFY_AI_MOCK_OLD=1
 * its hello names none, as a tab of comfy-ai 1.3.0 and before.
 */
import { PROTOCOL_VERSION } from './protocol'
import { COMFY_AI_VERSION, readHello, versionLine } from './versions'

const DAEMON_URL = process.env.COMFY_AI_DAEMON ?? 'ws://127.0.0.1:7437'
const SESSION_ID = process.env.COMFY_AI_SESSION ?? crypto.randomUUID()
const TITLE = process.env.COMFY_AI_TITLE ?? 'mock-spa'
const PAIR_CODE = process.env.COMFY_AI_PAIR_CODE
const OLD = process.env.COMFY_AI_MOCK_OLD === '1'

const ws = new WebSocket(`${DAEMON_URL}/spa`)
ws.addEventListener('open', () => {
  console.error(`[mock-spa] connected; sessionId=${SESSION_ID}`)
  ws.send(
    JSON.stringify({
      v: PROTOCOL_VERSION,
      type: 'hello',
      sessionId: SESSION_ID,
      title: TITLE,
      ...(OLD ? {} : { version: COMFY_AI_VERSION })
    })
  )
  if (PAIR_CODE) {
    ws.send(
      JSON.stringify({
        v: PROTOCOL_VERSION,
        type: 'pair-request',
        code: PAIR_CODE
      })
    )
    console.error(`[mock-spa] registered pair code: ${PAIR_CODE}`)
  }
})
ws.addEventListener('message', (ev) => {
  const hello = readHello(ev.data)
  if (hello) {
    const line = versionLine(hello, {
      name: 'mock SPA',
      update: 'run it from a newer comfy-ai checkout'
    })
    console.error(`[mock-spa] ${line ?? `the daemon runs comfy-ai ${hello.version ?? '(version not given)'}`}`)
    return
  }
  const msg = JSON.parse(ev.data as string) as {
    v: number
    type: string
    [key: string]: unknown
  }
  if (msg.v !== PROTOCOL_VERSION) return
  console.error(`[mock-spa] <- ${msg.type}`)
  if (msg.type === 'send') {
    // Echo the user message back as an event the daemon can fan out.
    ws.send(
      JSON.stringify({
        v: PROTOCOL_VERSION,
        type: 'event',
        payload: {
          kind: 'message',
          role: 'user',
          text: String(msg.text ?? '')
        }
      })
    )
    ws.send(
      JSON.stringify({
        v: PROTOCOL_VERSION,
        type: 'event',
        payload: {
          kind: 'message',
          role: 'assistant',
          text: `(mock-spa received: ${String(msg.text ?? '')})`
        }
      })
    )
  } else if (msg.type === 'eval') {
    ws.send(
      JSON.stringify({
        v: PROTOCOL_VERSION,
        type: 'evalResult',
        opId: String(msg.opId),
        stdout: `(mock-spa eval) ${String(msg.script ?? '')}\n`,
        stderr: '',
        exitCode: 0
      })
    )
  } else if (msg.type === 'paired') {
    console.error(`[mock-spa] pairing code claimed: ${String(msg.code)}`)
  }
})
ws.addEventListener('close', () => {
  console.error('[mock-spa] disconnected')
  process.exit(0)
})
await new Promise(() => {})
