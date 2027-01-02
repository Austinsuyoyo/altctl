import assert from 'node:assert/strict'
import { chmodSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, test } from 'node:test'
import type { Answer, Result, Status } from '../src/protocol.ts'
import { run } from '../src/run.ts'
import { FakeOrca } from './orca.ts'
import { ALTCTL, hasAltctl, World } from './world.ts'

const real = { skip: hasAltctl ? false : 'needs `cargo build`' }
let world: World
let orca: FakeOrca

function start(altctl = ALTCTL, made = new World()) {
  world = made
  process.env.HOME = world.home
  orca = new FakeOrca({ altctl, distribution: '' })
}

/** A program in the home that is no altctl of today. */
function program(text: string): string {
  const made = new World()
  made.write('altctl', `#!/bin/sh\n${text}\n`)
  const path = join(made.home, 'altctl')
  chmodSync(path, 0o755)
  start(path, made)
  return path
}

afterEach(() => {
  orca?.end()
  world?.end()
})

const last = () => orca.bars.at(-1)

test('the bar has the account of Claude Code, and its tone says how near a cap is', real, async () => {
  start(ALTCTL, new World([{ name: 'ann', five: 31, week: 52, days: 2.1 }]))
  const answer = await orca.request<Answer<Status>>('status')
  assert.ok(answer.ok)
  assert.equal(last()?.text, 'altctl 沒在跑')
  await world.runs()
  await orca.request('status')
  assert.deepEqual(last(), { id: 'active', text: 'ann 5h 31/97% 7d 52/90%', tone: 'neutral', tooltip: 'Claude Code · ann@example.com' })
  world.readings('claude', { 'ann.o': [[300, 31, 7.2e6], [10_080, 80, 2.1 * 864e5]] })
  await orca.request('status')
  assert.equal(last()?.tone, 'warning')
  world.readings('claude', { 'ann.o': [[300, 97, 7.2e6], [10_080, 80, 2.1 * 864e5]] })
  await orca.request('status')
  assert.equal(last()?.tone, 'danger')
})

test('the bar measures an account without caps against all of it', real, async () => {
  for (const [week, tone] of [[41, 'neutral'], [85, 'warning'], [100, 'danger']] as const) {
    start(ALTCTL, new World([{ name: 'eve', week, days: 2.1 }]))
    await world.runs()
    const status = await orca.request<Answer<Status>>('status')
    assert.ok(status.ok && status.value.platforms[0]!.accounts[0]!.limits[1]!.cap === null)
    assert.deepEqual([last()?.text, last()?.tone], [`eve 5h 0% 7d ${week}%${week === 100 ? ' 用完' : ''}`, tone])
    orca.end()
    world.end()
  }
})

test('a change is saved only for the rules that the page saw', real, async () => {
  start()
  const status = await orca.request<Answer<Status>>('status')
  assert.ok(status.ok)
  const wish = { platform: 'claude', account: 'bob.o', change: { weekly: 66 }, once: false, revision: status.value.revision }
  const dry = await orca.request<Answer<Result>>('preview', wish)
  assert.ok(dry.ok && !dry.value.saved && dry.value.platform.accounts.find((a) => a.name === 'bob')?.caps?.weekly === 66)
  assert.ok(!world.config.includes('bob'))
  const saved = await orca.request<Answer<Result>>('save', wish)
  assert.ok(saved.ok && world.config.includes('weekly = 66'))
  const again = await orca.request<Answer<Result>>('save', { ...wish, change: { weekly: 67 } })
  assert.equal(!again.ok && again.error.code, 'conflict')
  const undone = await orca.request<Answer<Result>>('undo', { revision: saved.value.revision })
  assert.ok(undone.ok && !world.config.includes('bob'))
})

test('nothing but the known commands runs', real, async () => {
  start()
  for (const [name, input] of [['switch', { platform: 'claude', account: '--help' }], ['release', { platform: '; rm -rf x' }], ['undo', { revision: '$(x)' }]] as const) {
    const answer = await orca.request<Answer<null>>(name, input)
    assert.equal(answer.ok, false, name)
  }
  await assert.rejects(orca.request('remove', { platform: 'claude', account: 'bob.o' }), /unknown_method/)
})

test('it tells no altctl, an old one and a broken one apart', async () => {
  start('/nowhere/altctl')
  const code = async () => {
    const answer = await orca.request<Answer<Status>>('status')
    return answer.ok ? 'ok' : [answer.error.code, answer.error.message]
  }
  assert.equal((await code())[0], 'missing')
  assert.equal(last()?.text, '找不到 altctl')
  orca.end()
  world.end()
  // As version 0.16.2 answers.
  program('[ "$1" = --version ] && echo "altctl 0.16.2" && exit; echo "altctl: status takes nothing more" >&2; exit 1')
  assert.deepEqual(await code(), ['old', '0.16.2'])
  assert.equal(last()?.text, 'altctl 太舊')
  orca.end()
  world.end()
  // As `wsl.exe --exec` says it.
  program('echo "<3>WSL (12) ERROR: CreateProcessCommon:818: execvpe(./.local/bin/altctl) failed: No such file or directory" >&2; exit 1')
  assert.equal((await code())[0], 'missing')
  orca.end()
  world.end()
  program('echo "altctl: config.toml: no" >&2; echo "{\\"schema\\":1,\\"error\\":{\\"code\\":\\"failed\\",\\"message\\":\\"config.toml: no\\"}}"; exit 1')
  assert.deepEqual(await code(), ['failed', 'config.toml: no'])
  orca.end()
  world.end()
  program('echo "{\\"schema\\":2}"')
  assert.deepEqual(await code(), ['failed', 'schema 2'])
})

test('questions do not overlap', async () => {
  const path = program('echo x >> "$HOME/asked"; sleep 0.3; echo "{\\"schema\\":1,\\"platforms\\":[],\\"run\\":{\\"alive\\":true}}"')
  assert.ok(path)
  await Promise.all([1, 2, 3, 4].map(() => orca.request('status')))
  assert.equal(world.read('asked'), 'x\n')
  await orca.request('status')
  assert.equal(world.read('asked'), 'x\nx\n')
})

test('an answer from before a command is not taken for one after it', async () => {
  program('[ "$1" = release ] && echo now > "$HOME/released" && exit; was=$(cat "$HOME/released" 2>/dev/null); sleep 0.3; echo "{\\"schema\\":1,\\"revision\\":\\"$was\\",\\"platforms\\":[],\\"run\\":{\\"alive\\":true}}"')
  const early = orca.request<Answer<Status>>('status')
  await new Promise((next) => setTimeout(next, 100))
  await orca.request('release', { platform: 'claude' })
  const late = await orca.request<Answer<Status>>('status')
  assert.ok(late.ok && late.value.revision === 'now')
  await early
})

test('a program that hangs is ended, also when a child of it holds on', async () => {
  const start = Date.now()
  const ended = await run({ file: '/bin/sh', args: ['-c', 'sleep 30 & sleep 30'] }, 0.3)
  assert.ok(ended.late && Date.now() - start < 3000)
})

test('the page finds its drafts again', async () => {
  start('/nowhere/altctl')
  assert.equal(await orca.request('drafts.get'), null)
  await orca.request('drafts.put', '{"page":null}')
  assert.equal(await orca.request('drafts.get'), '{"page":null}')
})
