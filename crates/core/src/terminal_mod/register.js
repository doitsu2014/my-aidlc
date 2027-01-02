// The chat mod of dtech-aidlc. It hands messages of the hub's chat to this session with the
// documented call $.prompt.submit, so no key is ever typed, and it ends a reply for Stop. The hub
// speaks through a helper process: one JSON value per line, in both directions. Nothing here may
// throw into Claude Code: what fails is answered to the hub, or dropped when the hub is gone.
let token // of the helper process
let turn = null
let waiting = null // the one message kept until the turn ends
const held = new Set() // ids of messages that Claude Code has and did not start yet
let running = 0 // Bash calls of the turn
let left = [] // commands that a stopped turn left in the background

const textOf = (error) => String(error?.message ?? error)

async function say($, line) {
  try {
    await $.process.send({ token, text: JSON.stringify(line) + '\n' })
  } catch {}
}

async function submit($, { id, text }) {
  if (turn) {
    if (waiting) return say($, { id, drop: 'one message already waits' })
    waiting = { id, text }
    return say($, { id, waits: true })
  }
  held.add(id)
  let answer
  try {
    const taken = await $.prompt.submit({ text, asUser: true })
    answer = taken.drop ? { id, drop: String(taken.drop) } : { id, entered: taken.text }
  } catch (error) {
    answer = { id, drop: textOf(error) }
  }
  held.delete(id)
  await say($, answer)
}

async function stop($, { id }) {
  const back = waiting
  waiting = null
  if (back) await say($, { id: back.id, back: true })
  let stopped = false
  if (turn) {
    left = []
    try {
      await $.turn.abort({ turnId: turn })
      stopped = true
    } catch {}
  }
  await say($, { id, stopped, held: [...held] })
  if (stopped) await say($, { id, ended: await endCommands($) })
}

// The abort moves a running command to the background; Stop must end it.
async function endCommands($) {
  const ended = []
  try {
    for (let i = 0; running > 0 && i < 40; i++) await $.clock.sleep(50)
    for (const task of left) {
      const done = await $.tool.call({ tool: 'TaskStop', task_id: task })
      ended.push({ task, ok: !done.deny && !done.isError })
    }
  } catch {}
  return ended
}

async function link($) {
  const helper = await $.env.get('DTECH_AIDLC_ASSISTANT_LINK')
  const opened = await $.process.open({ argv: [helper, 'assistant-link'] })
  token = opened.token
  let rest = ''
  for (;;) {
    const piece = await $.process.read({ token })
    if (piece.text === undefined) return
    const lines = (rest + piece.text).split('\n')
    rest = lines.pop()
    for (const line of lines) {
      const message = JSON.parse(line)
      void (message.stop ? stop($, message) : submit($, message)).catch(() => {})
    }
  }
}

export function register(on) {
  let linked = false
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    if (!linked) {
      linked = true
      void link($).catch(() => {})
    }
    return started
  })
  on('tool.call', { tool: 'Bash' }, async ($, e, next) => {
    if (e.agentId !== undefined) return next(e)
    running++
    try {
      const ran = await next(e)
      if (ran?.result?.backgroundTaskId) left.push(ran.result.backgroundTaskId)
      return ran
    } finally {
      running--
    }
  }).catch(($, e, next) => next(e)) // it only watches, so the call goes on
  on('turn.start', ($, e, next) => {
    if (e.agentId === undefined) {
      turn = e.turnId
      void say($, { turn: true })
    }
    return next(e)
  })
  on('turn.complete', async ($, e, next) => {
    const done = await next(e)
    if (e.agentId === undefined) {
      turn = null
      void say($, { turn: false })
      const kept = waiting
      waiting = null
      if (kept) void submit($, kept)
    }
    return done
  })
}
