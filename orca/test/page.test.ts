// What the page must do under real presses. The accounts are made up; the worker and altctl are the real ones.

import assert from 'node:assert/strict'
import { after, afterEach, before, test } from 'node:test'
import type { Status } from '../src/protocol.ts'
import { Browser, CHROME, Host } from './page.ts'
import { hasAltctl, type Made, USUAL, World } from './world.ts'

const skip = !CHROME ? 'needs Chrome: CHROME=<path>' : !hasAltctl ? 'needs `cargo build`' : false
const real = { skip }
const DAY = 864e5
let browser: Browser
let host: Host

before(async () => {
  if (!skip) browser = await Browser.start()
})
after(() => browser?.end())
afterEach(() => {
  host?.end()
  assert.deepEqual(browser?.errors.splice(0) ?? [], [])
})

type Options = { runs?: boolean; width?: number; prepare?: (world: World) => void; page?: string | null }

async function show(made: Made[] = USUAL, { runs = true, width = 354, prepare, page = 'claude/ann.o' }: Options = {}) {
  const world = new World(made)
  prepare?.(world)
  if (runs) await world.runs()
  host = await new Host(world).listen()
  await browser.open(host.url, width)
  if (page) await browser.click(`[data-go="${page}"]`)
  return world
}

const SAVE = '[data-k=save]'
const count = (name: string) => host.names().filter((n) => n === name).length
/** Longer than a double press takes. */
const calm = () => new Promise((next) => setTimeout(next, 520))
/** Puts a number into an input as a person does: a click chooses what is there, and the keys replace it. */
async function typeInto(name: string, text: string) {
  // A click into the input where the cursor is already would only move the cursor.
  await browser.run('document.activeElement.blur()')
  await browser.click(`[data-k="n-${name}"]`)
  if (text) await browser.type(text)
  else await browser.key('Backspace')
}

test('a typed number is saved by the first press on save', real, async () => {
  const world = await show()
  await typeInto('1', '95')
  await browser.click(SAVE)
  await browser.see('已存檔')
  assert.equal(count('save'), 1)
  // The other step kept its words and its comment.
  assert.match(world.config, /\{ from = "-5d", weekly = 55 \}, # slowly\n {2}\{ from = "-2d 18:00", five_hour_work = 97, weekly = 95 \}, # most of it/)
})

test('a double press on save does not undo', real, async () => {
  const world = await show()
  await typeInto('1', '95')
  await browser.click(SAVE, 2)
  await browser.see('已存檔')
  await browser.click('[data-k=undo]', 2)
  await browser.see('已復原')
  assert.deepEqual([count('save'), count('undo')], [1, 1])
  assert.match(world.config, /weekly = 90 \}, # most/)
})

test('leaving an account keeps the draft and its "how long"', real, async () => {
  await show()
  await typeInto('1', '95')
  await browser.click('[data-once="1"]')
  await browser.click('[data-k=back]')
  await browser.see('未存檔')
  await browser.click('[data-go="claude/bob.o"]')
  await browser.until(`document.querySelector('#foot').childElementCount === 0`)
  await calm()
  await browser.click('[data-k=back]')
  await browser.click('[data-go="claude/ann.o"]')
  const kept = async () => [await browser.value('[data-k="n-1"]'), await browser.run('document.querySelector(\'[data-once="1"]\').checked')]
  assert.deepEqual(await kept(), ['95', true])
  // Orca closes the page whenever it is hidden.
  await browser.open(host.url)
  await browser.see('還原')
  assert.deepEqual(await kept(), ['95', true])
})

test('an empty field gives the old number back', real, async () => {
  await show()
  await typeInto('1', '')
  assert.equal(await browser.value('[data-k="n-1"]'), '')
  await browser.key('Tab')
  assert.equal(await browser.value('[data-k="n-1"]'), '90')
  assert.equal(await browser.text('#foot'), '')
})

test('the fallback moves to another account and is never just switched off', real, async () => {
  const world = await show(USUAL, { page: 'claude/own.o' })
  assert.equal(await browser.run(`document.querySelector('[data-check=fallback]').disabled`), true)
  await browser.click('[data-k=back]')
  await browser.click('[data-go="claude/ann.o"]')
  await browser.click('[data-check=auto]')
  await browser.click('[data-check=fallback]')
  await browser.until(`document.querySelector('[data-check=auto]').checked && document.querySelector('[data-check=auto]').disabled`)
  await browser.click(SAVE)
  await browser.see('已存檔')
  const roles = (world.status() as Status).platforms[0]!.accounts.map((a) => [a.name, a.role]).sort()
  assert.deepEqual(roles, [['ann', 'fallback'], ['bob', 'usual'], ['cat', 'usual'], ['own', 'usual']])
})

test('an ended login of the active account is shown, with the command for a new one', real, async () => {
  await show([{ ...USUAL[0]!, ended: true }, ...USUAL.slice(1)], { page: null })
  await browser.see('登入過期')
  await browser.click('.card [data-sign=claude]')
  assert.equal(await browser.value('.cmd input'), 'altctl login claude')
  await browser.click('[data-copy]')
  await browser.until(`['已複製', '按 Ctrl+C'].includes(document.querySelector('[data-copy]').textContent)`)
})

test('a message never hides the save bar', real, async () => {
  await show()
  await typeInto('1', '95')
  await browser.click(SAVE)
  await browser.see('已存檔')
  await typeInto('1', '80')
  await browser.until(`document.querySelector('${SAVE}') && !document.querySelector('${SAVE}').disabled`)
  await calm()
  host.answers.save = () => ({ ok: false, error: { code: 'failed', message: 'the disk is full' } })
  await browser.click(SAVE)
  await browser.see('the disk is full')
  const [x, y] = await browser.at(SAVE)
  assert.ok(await browser.run(`document.elementFromPoint(${x}, ${y}).closest('${SAVE}') !== null`))
  assert.equal(await browser.value('[data-k="n-1"]'), '80')
})

test('dragging goes by how far the finger goes, and nothing jumps', real, async () => {
  await show()
  const value = () => browser.value('[data-k="n-0"]')
  const [x, y] = await browser.at('[data-cap="0"] line')
  // Ten pixels above the line: the finger need not hit it.
  await browser.drag([x - 20, y - 10], 0, 1)
  assert.equal(await value(), '55')
  await browser.drag([x - 20, y - 10], 0, -19)
  assert.equal(await value(), '75')
  const when = () => browser.run<string>(`document.querySelector('[data-k=when-0]').selectedOptions[0].textContent`)
  const before = await when()
  await browser.drag('[data-time="0"] rect', 2, 0)
  assert.equal(await when(), before)
  await browser.drag('[data-time="0"] rect', 44, 0)
  assert.notEqual(await when(), before)
  // It never passes the next one.
  await browser.drag('[data-time="0"] rect', 300, 0)
  const all = await browser.run<number[]>(`[...document.querySelectorAll('[data-when]')].map((s) => Number(s.value))`)
  assert.ok(all[0]! < all[1]!)
})

test('temporary caps are taken back, and not while something is unsaved', real, async () => {
  const world = await show()
  const before = world.config
  await typeInto('1', '95')
  await browser.click('[data-once="1"]')
  await browser.until(`document.querySelector('[data-once="1"]').checked`)
  await browser.click(SAVE)
  await browser.see('暫時上限，到')
  assert.equal(world.config, before)
  assert.equal(world.status().platforms[0]!.accounts.find((a) => a.name === 'ann')!.temporary!.steps[1]!.weekly, 95)
  const off = () => browser.run('document.querySelector("[data-k=revert]").disabled')
  await typeInto('1', '80')
  assert.equal(await off(), true)
  await browser.click('[data-k=cancel]')
  assert.equal(await off(), false)
  await browser.click('[data-k=revert]')
  await browser.see('已換回')
  assert.equal(await browser.value('[data-k="n-1"]'), '90')
})

test('the bar says what the rules of altctl would do', real, async () => {
  await show()
  const says = (words: string) => browser.until(`document.querySelector('#f2')?.textContent === '${words}'`, words)
  await typeInto('1', '50')
  await says('會換到 own')
  await typeInto('1', '80')
  await says('現在上限 80%')
  await browser.click('[data-k=cancel]')
  await typeInto('0', '45')
  await says('這週沒有差別')
  assert.equal(await browser.run(`document.querySelector('[data-once="1"]').disabled`), true)
  assert.equal(count('save'), 0)
})

test('an edit by somebody else is said, and the draft stays', real, async () => {
  const world = await show()
  await typeInto('1', '95')
  // Another account: nobody needs to hear of it, and the save works.
  spawnSet(world, 'bob', '{"weekly":61}')
  await browser.click(SAVE)
  await browser.see('已存檔')
  await typeInto('1', '80')
  spawnSet(world, 'ann', '{"five_hour":88}')
  await browser.until(`document.querySelector('${SAVE}') && !document.querySelector('${SAVE}').disabled`)
  await browser.click(SAVE)
  await browser.see('設定被別處改過')
  assert.equal(await browser.value('[data-k="n-1"]'), '80')
  await browser.click('[data-k=reload]')
  await browser.until(`document.querySelector('[data-k="n-five_hour"]').value === '88' && document.querySelector('[data-k="n-1"]').value === '95'`)
})

function spawnSet(world: World, name: string, change: string) {
  const config = world.config
  const key = JSON.parse(change) as Record<string, number>
  const [[cap, value]] = Object.entries(key) as [[string, number]]
  const entry = `email = "${name}@example.com"\n`
  world.write('.config/altctl/config.toml', config.includes(entry) ? config.replace(entry, `${entry}${cap} = ${value}\n`) : `${config}[[accounts]]\n${entry}${cap} = ${value}\n`)
}

test('everything works with the keyboard alone', real, async () => {
  const world = await show(USUAL, { page: null })
  const on = () => browser.run<string>('document.activeElement?.dataset?.k ?? ""')
  const to = async (k: string) => {
    for (let n = 0; n < 40 && (await on()) !== k; n++) await browser.key('Tab')
    assert.equal(await on(), k)
  }
  await to('go-claude/ann.o')
  await browser.key('Enter')
  assert.equal(await on(), 'back')
  await to('n-1')
  await browser.key('ArrowDown')
  await browser.key('ArrowDown')
  await browser.key('Enter')
  await browser.see('已存檔')
  assert.match(world.config, /weekly = 88 \}, # most/)
  await browser.until(`document.activeElement?.dataset?.k === 'n-1'`)
  await browser.key('ArrowDown')
  await browser.key('Escape')
  assert.equal(await browser.value('[data-k="n-1"]'), '88')
  await browser.key('Escape')
  await browser.until(`document.activeElement?.dataset?.k === 'go-claude/ann.o'`)
})

test('it splits, moves and deletes a part', real, async () => {
  const world = await show()
  const parts = (n: number) => browser.until(`document.querySelectorAll('.seg').length === ${n}`)
  await browser.click('[data-k=remove-0]')
  await parts(2)
  await browser.until(`document.querySelector('#f1').textContent === '3 段 → 2 段'`)
  await browser.click('.seg[data-part="-1"]')
  await browser.click('[data-k=split]')
  await parts(3)
  const last = await browser.run<string>(`[...document.querySelector('[data-k=when-0]').options].at(-1).value`)
  await browser.run(`(() => { const s = document.querySelector('[data-k=when-0]'); s.value = '${last}'; s.dispatchEvent(new Event('change', { bubbles: true })) })()`)
  await calm()
  await browser.click(SAVE)
  await browser.see('已存檔')
  const steps = world.status().platforms[0]!.accounts.find((a) => a.name === 'ann')!.configured!.steps
  assert.deepEqual([steps.length, steps[0]!.weekly, Date.parse(steps[0]!.at!)], [2, 45, Number(last)])
})

test('another account is used and held, and released again', real, async () => {
  const world = await show(USUAL, { page: 'claude/bob.o' })
  await browser.click('[data-k=use]')
  await browser.see('已改用 bob')
  assert.equal(world.status().platforms[0]!.held, 'bob.o')
  await browser.click('[data-k=back]')
  await browser.see('固定中')
  await browser.click('[data-release=claude]')
  await browser.see('已解除固定')
  assert.equal(world.status().platforms[0]!.held, null)
})

test('the second half of a double press does not hit the button that came up', real, async () => {
  await show(USUAL, { page: 'claude/bob.o' })
  await browser.click('[data-k=use]')
  await browser.click('[data-k=release]')
  await calm()
  assert.equal(count('release'), 0)
  await browser.click('[data-k=release]')
  await browser.see('已解除固定')
})

test('a stopped daemon is said and started', real, async () => {
  await show(USUAL, { runs: false, page: null })
  await browser.see('altctl 沒在跑')
  await browser.click('[data-k=start]')
  await browser.see('已啟動')
  await browser.until(`!document.body.innerText.includes('沒在跑')`)
})

test('no altctl, an old one, and an error of it', real, async () => {
  await show(USUAL, { page: null })
  for (const [code, message, words] of [['missing', 'x', '找不到 altctl'], ['old', '0.16.2', '要 0.17.0'], ['failed', 'config.toml: <b>line 3</b>', 'config.toml: <b>line 3</b>']]) {
    host.answers.status = () => ({ ok: false, error: { code, message } })
    await browser.open(host.url)
    await browser.see(words!)
  }
  host.answers.status = () => ({ ok: false, error: { code: 'missing', message: '' } })
  await browser.open(host.url)
  await browser.click('[data-k=install]')
  await browser.until('window.opened.length === 1')
})

test('a draft outlives an altctl that is away for a moment', real, async () => {
  await show()
  await typeInto('1', '95')
  host.answers.status = () => ({ ok: false, error: { code: 'missing', message: '' } })
  await browser.until(`document.body.innerText.includes('找不到 altctl')`)
  delete host.answers.status
  await browser.until(`document.body.innerText.includes('未存檔')`)
})

test('an account without caps is measured against all of it', real, async () => {
  // One account of Codex without an entry, with one limit of a month.
  const used = (percent: number) => (w: World) => {
    w.more()
    w.readings('codex', { 'ann.w': [[43_200, percent, 20 * DAY]] })
  }
  const meter = () => browser.run<string[]>(`(() => { const m = document.querySelector('[data-go="codex/ann.w"] .m'); return [getComputedStyle(m.querySelector('i')).backgroundColor, m.lastElementChild.textContent] })()`)
  const colours = new Set<string>()
  for (const [percent, words] of [[41, '20天'], [85, '20天'], [100, '用完']] as const) {
    const world = await show(USUAL, { page: null, prepare: used(percent) })
    assert.equal(world.status().platforms.find((p) => p.key === 'codex')!.accounts[0]!.limits[0]!.cap, null)
    const [colour, rest] = await meter()
    assert.equal(rest, words)
    colours.add(colour!)
    host.end()
  }
  host = undefined as unknown as Host
  assert.deepEqual([...colours], ['rgb(22, 163, 74)', 'rgb(217, 119, 6)', 'rgb(228, 0, 20)'])
})

test('the point in the week has the colour of the limit', real, async () => {
  // No caps: one account, and a config without an entry for it.
  const world = new World([{ name: 'eve', week: 100, days: 3 }])
  await world.runs()
  host = await new Host(world).listen()
  await browser.open(host.url)
  await browser.click('[data-go="claude/eve.o"]')
  await browser.see('還沒套用上限')
  assert.equal(await browser.run(`getComputedStyle(document.querySelector('#chart circle')).fill`), 'rgb(228, 0, 20)')
})

test('limits of other lengths, a single account, and a week that nobody knows', real, async () => {
  const world = await show([{ name: 'ann', week: 5, days: 3, unread: true }], { page: null, prepare: (w) => w.more() })
  await browser.click('[data-go="copilot/octocat"]')
  await browser.see('30 天上限')
  assert.equal(await browser.run(`document.querySelector('svg')`), null)
  await typeInto('-1', '70')
  await browser.click(SAVE)
  await browser.see('已存檔')
  assert.match(world.config, /email = "octocat"\nweekly = 70/)
  // One account of Codex without an entry: no cap counts until it has one.
  await browser.click('[data-k=back]')
  await browser.click('[data-go="codex/ann.w"]')
  await browser.see('還沒套用上限')
  await typeInto('-1', '60')
  await browser.click(SAVE)
  await browser.until(`!document.body.innerText.includes('還沒套用上限')`)
  // Nobody read the usage of this one yet.
  await browser.click('[data-k=back]')
  await browser.click('[data-go="claude/ann.o"]')
  await browser.see('設定檔另有 2 段')
  await typeInto('-1', '45')
  assert.equal(await browser.run(`document.querySelector('[data-once="1"]').disabled`), true)
})

test('at every width nothing is cut off, in the list and on the page of an account', real, async () => {
  const made = [{ ...USUAL[0]!, name: 'a-very-long-name-of-an-account-that-goes-on', week: 90 }, ...USUAL.slice(1)]
  for (const width of [280, 354, 460]) {
    await show(made, { width, page: null, prepare: (w) => w.more() })
    const wide = () => browser.run<number>('Math.max(document.body.scrollWidth - innerWidth, document.querySelector("#body").scrollWidth - document.querySelector("#body").clientWidth)')
    assert.ok((await wide()) <= 0, `the list at ${width}`)
    await browser.click('[data-go^="claude/a-very"]')
    await browser.click('[data-k=split]')
    await browser.see('存檔')
    assert.ok((await wide()) <= 0, `an account at ${width}`)
    host.end()
  }
  host = undefined as unknown as Host
})

test('a new answer does not disturb somebody who types', real, async () => {
  const world = await show()
  await typeInto('1', '9')
  world.readings('claude', { 'ann.o': [[300, 31, 7.2e6], [10_080, 77, 2.1 * DAY]] })
  await browser.until(`document.querySelector('#chart').textContent.includes('用了 77%')`)
  await browser.type('1')
  assert.equal(await browser.value('[data-k="n-1"]'), '91')
})
