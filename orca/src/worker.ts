// Runs altctl for the panel, and keeps the item in the status bar up to date. It holds no rules and sees no login.

import { homedir } from 'node:os'
import type { OrcaWorkerApi } from 'orca/worker'
import { bar } from './bar.ts'
import { type Call, type Settings, commands, showPanel } from './commands.ts'
import { type Answer, NEEDED, type Result, SCHEMA, type Status, type Trouble } from './protocol.ts'
import { type Ended, run } from './run.ts'

const MINUTE = 60_000
/** The first call can have to start WSL. */
const QUICK = 25
const WRITE = 30
/** altctl may try out a new version of the agent before it switches. */
const SWITCH = 110
const LONGEST_DRAFTS = 200_000

const failed = (message: string, code: Trouble['code'] = 'failed') => ({ ok: false as const, error: { code, message } })

function older(version: string, than: string): boolean {
  const [a, b] = [version, than].map((v) => v.split('.').map(Number))
  const at = [0, 1, 2].find((i) => a![i] !== b![i])
  return at !== undefined && (a![at] ?? 0) < (b![at] ?? 0)
}

/** What went wrong, in the words of the program. */
function words(ended: Ended): string {
  if (ended.late) return '太久沒有回應'
  return ended.err.replaceAll('\0', '').trim().replace(/^altctl: /, '').slice(0, 600) || `exit ${ended.code}`
}

function json(text: string): Record<string, unknown> | null {
  try {
    const value: unknown = JSON.parse(text)
    return value && typeof value === 'object' ? (value as Record<string, unknown>) : null
  } catch {
    return null
  }
}

let stop = () => {}

export function deactivate(): void {
  stop()
}

export default function activate(orca: OrcaWorkerApi): void {
  const machine = { windows: process.platform === 'win32', home: homedir(), systemRoot: process.env.SYSTEMROOT ?? 'C:\\Windows' }
  let drafts: string | null = null
  let asking: Promise<Answer<Status>> | null = null
  let timer: NodeJS.Timeout | undefined
  let stopped = false
  stop = () => {
    stopped = true
    clearTimeout(timer)
  }

  async function known() {
    const { altctl, distribution } = await orca.settings.get()
    const settings: Settings = { altctl: String(altctl ?? ''), distribution: String(distribution ?? '') }
    return commands(machine, settings)
  }

  /** Why an answer is no JSON: no altctl, an old one, or something else. */
  async function trouble(ended: Ended): Promise<Trouble> {
    if (ended.late) return { code: 'failed', message: words(ended) }
    const version = ended.missing ? ended : await run((await known()).version(), QUICK)
    const found = /^altctl (\d+\.\d+\.\d+)/.exec(version.out)?.[1]
    if (found && older(found, NEEDED)) return { code: 'old', message: found }
    const gone = version.missing || (!found && /execv|no such file|not found/i.test(version.err))
    return { code: gone ? 'missing' : 'failed', message: words(found ? ended : version) }
  }

  async function ask<T>(call: (all: Awaited<ReturnType<typeof known>>) => Call, seconds: number): Promise<Answer<T>> {
    try {
      const ended = await run(call(await known()), seconds)
      const value = json(ended.out)
      if (!value) return { ok: false, error: await trouble(ended) }
      const error = value.error as Trouble | undefined
      if (error) return failed(error.message, error.code)
      if (value.schema !== SCHEMA) return failed(`schema ${String(value.schema)}`)
      return { ok: true, value: value as T }
    } catch (error) {
      return failed((error as Error).message)
    }
  }

  /** For a command whose answer is a text for people. */
  async function act(call: (all: Awaited<ReturnType<typeof known>>) => Call, seconds: number): Promise<Answer<null>> {
    try {
      const ended = await run(call(await known()), seconds)
      asking = null
      return ended.code === 0 ? { ok: true, value: null } : failed(words(ended))
    } catch (error) {
      return failed((error as Error).message)
    }
  }

  /** One question at a time: who comes meanwhile gets the same answer, unless a command changed something since. */
  function status(): Promise<Answer<Status>> {
    if (asking) return asking
    const mine = ask<Status>((all) => all.status(), QUICK).then((answer) => {
      if (asking === mine) asking = null
      show(answer)
      return answer
    })
    return (asking = mine)
  }

  /** The panel asks more often than this. Then the bar needs no question of its own. */
  function show(answer: Answer<Status>) {
    if (stopped) return
    clearTimeout(timer)
    timer = setTimeout(() => void status(), MINUTE)
    orca.host.call('statusBar.update', { id: 'active', ...bar(answer) }).catch((error: Error) => orca.log(`status bar: ${error.message}`))
  }

  async function write(call: (all: Awaited<ReturnType<typeof known>>) => Call): Promise<Answer<Result>> {
    const answer = await ask<Result>(call, WRITE)
    asking = null
    return answer
  }

  orca.panels.handle('status', status)
  orca.panels.handle('preview', ({ change, once, revision, ...who }) =>
    ask<Result>((all) => all.set(who, change, { once, dry: true, revision }), QUICK)
  )
  orca.panels.handle('save', ({ change, once, revision, ...who }) =>
    write((all) => all.set(who, change, { once, dry: false, revision }))
  )
  orca.panels.handle('revert', ({ revision, ...who }) => write((all) => all.revert(who, revision)))
  orca.panels.handle('undo', ({ revision }) => write((all) => all.undo(revision)))
  orca.panels.handle('switch', (who) => act((all) => all.switch(who), SWITCH))
  orca.panels.handle('release', ({ platform }) => act((all) => all.release(platform), WRITE))
  orca.panels.handle('start', () => act((all) => all.start(), WRITE))
  orca.panels.handle('drafts.get', () => drafts)
  orca.panels.handle('drafts.put', (text) => {
    if (typeof text === 'string' && text.length <= LONGEST_DRAFTS) drafts = text
    return null
  })
  orca.commands.register('show', async () => {
    const ended = await run(showPanel(machine.windows, process.env.ORCA_CLI_COMMAND), QUICK)
    if (ended.code !== 0) {
      orca.log(`show: ${words(ended)}`)
      throw new Error(words(ended))
    }
  })
  orca.settings.onDidChange(() => void status())
  void status()
}
