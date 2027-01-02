// The page: all accounts, or one of them with its week. It shows what altctl says, and sends what the user changes.

/// <reference path="../.orca/types/orca-frame/index.d.ts" />
import * as m from './model.ts'
import { type Account, type Answer, type Limit, NEEDED, type Platform, type Result, type Status, type Trouble, type Who, type Wish } from './protocol.ts'

const REFRESH = 10_000
const OLD_READING = 10 * 60_000
const INSTALL = 'https://github.com/Austinsuyoyo/altctl#install'

const $ = <T extends Element = HTMLElement>(selector: string) => document.querySelector<T>(selector)
const ESCAPES: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }
/** Everything that is not written here goes through this. */
const e = (text: unknown) => String(text).replace(/[&<>"']/g, (c) => ESCAPES[c]!)

let status: Status | null = null
let trouble: Trouble | null = null
let page: string | null = null
/** The draft of the page, also when nothing in it differs yet. */
let draft: m.Draft | null = null
/** The ones that differ, by account. */
let drafts: Record<string, m.Draft> = {}
/** The part that is chosen. -1: from the reset on. */
let chosen = -1
let toast: { text: string; undo?: boolean; bad?: boolean } | null = null
/** What altctl said would follow from the draft. */
let follows: { from: string; text: string; bad: boolean } | null = null
let busy = false
let signIn: string | null = null
let pressed = false

const key = (who: Who) => `${who.platform}/${who.account}`
const zone = () => status!.timezone
/** The clock of altctl, which can be one of another computer. */
const now = () => Date.parse(status!.now) + (performance.now() - seen)
let seen = 0

function find(at: string | null): { platform: Platform; account: Account } | null {
  const [name, id] = [at?.slice(0, at.indexOf('/')), at?.slice(at.indexOf('/') + 1)]
  const platform = status?.platforms.find((p) => p.key === name)
  const account = platform?.accounts.find((a) => a.id === id)
  return platform && account?.configured ? { platform, account } : null
}

const isStopped = () => status !== null && !status.run.alive

// What stands on the page.

const button = (act: string, label: string, more = '') => `<button class="btn" data-do="${act}" data-k="${act}" ${more}>${label}</button>`

function signInRow(platform: string): string {
  return `<div class="cmd"><input readonly value="altctl login ${e(platform)}" aria-label="在終端機執行"><button class="btn" data-copy data-k="copy">複製</button></div>`
}

function meter(l: Limit, usable: boolean): string {
  const used = Math.round(l.used)
  const tone = m.toneOf(l)
  const ended = tone !== 'full' ? '' : l.cap === null ? '用完' : usable ? '' : '到上限'
  const rest = ended ? ended : l.resets_at ? m.left(Date.parse(l.resets_at) - now()) : ''
  const cap = l.cap === null ? '' : `<u style="left:calc(${l.cap}% - 1px)"></u>`
  return `<span class="m n"><span class="mut">${m.lengthOf(l.minutes)}</span><span class="t"><i class="${tone}" style="width:${Math.min(100, l.used)}%"></i>${cap}</span><span>${used}<span class="cap mut">${l.cap === null ? '' : ` / ${Math.round(l.cap)}`}</span>%</span><span class="${tone === 'full' ? '' : 'mut'}">${rest}</span></span>`
}

function meters(a: Account): string {
  // A short limit of an account that nobody uses says nothing.
  return a.limits.filter((l) => a.active || l.minutes >= 1440 || l.used > 0).map((l) => meter(l, a.usable)).join('')
}

const BLOCKS: Record<string, string> = { manual: '手動', 'no-reading': '沒有用量', 'stale-reading': '用量太舊' }

function tags(p: Platform, a: Account): string {
  const all = []
  if (a.active) all.push('<span class="tag on">使用中</span>')
  else if (a.id === p.next.account && !p.held && !isStopped()) all.push('<span class="tag">下一個</span>')
  const block = BLOCKS[a.block?.why ?? '']
  if (block) all.push(`<span class="tag">${block}</span>`)
  if (a.temporary) all.push('<span class="tag">暫時</span>')
  if (drafts[key({ platform: p.key, account: a.id })]) all.push('<span class="tag">未存檔</span>')
  return all.join('')
}

function row(p: Platform, a: Account): string {
  const head = `<span class="top"><b title="${e(a.email)}">${e(a.name)}</b>${tags(p, a)}<span class="sp"></span>`
  if (a.block?.why === 'login-needed') {
    return `<div class="acc">${head}<span class="err sm">登入過期</span><button class="btn" data-sign="${e(p.key)}" data-k="sign-${e(a.id)}">登入</button></span></div>`
  }
  if (!a.configured) return `<div class="acc">${head}</span>${meters(a)}</div>`
  const at = e(key({ platform: p.key, account: a.id }))
  return `<button class="acc" data-go="${at}" data-k="go-${at}">${head}<span class="mut" aria-hidden="true">›</span></span>${meters(a)}</button>`
}

/** Only what is not as usual: that the next account takes over at a cap is what its tag says. */
function why(p: Platform): string {
  const goes = m.accountOf(p, p.decision.account)
  if (p.held) return `<span>固定中</span><button class="btn" data-release="${e(p.key)}" data-k="release-${e(p.key)}">解除</button>`
  if (goes && !isStopped()) return `<span>就要換到 ${e(goes.name)}</span>`
  if (['wait-on-fallback', 'stuck'].includes(p.decision.why) && p.accounts.length > 1) return '<span>全部到上限</span>'
  return ''
}

function section(p: Platform): string {
  const active = p.accounts.find((a) => a.active)
  const read = Math.max(...p.accounts.map((a) => (a.read_at ? Date.parse(a.read_at) : 0)))
  const age = read && now() - read > OLD_READING ? `<span class="mut sm">${m.left(now() - read)}前</span>` : ''
  const restart = p.left_behind ? '<span class="tag" title="開著的還在用舊帳號">有的要重開</span>' : ''
  const notes = [p.alert, ...p.problems].filter(Boolean).map((text) => `<p class="err sm">${e(text)}</p>`).join('')
  const list = m.inOrder(p).map((a) => {
    if (a !== active) return row(p, a)
    const line = why(p)
    return `<div class="card">${row(p, a)}${line ? `<div class="why">${line}</div>` : ''}</div>`
  })
  const add = `<button class="ico mut" data-sign="${e(p.key)}" data-k="add-${e(p.key)}" aria-label="新增 ${e(p.program)} 帳號" title="新增帳號" aria-expanded="${signIn === p.key}">+</button>`
  return `<section><div class="sec"><h2>${e(p.program)}</h2>${restart}<span class="sp"></span>${age}${add}</div>${signIn === p.key ? signInRow(p.key) : ''}${notes}${list.join('')}</section>`
}

function stopped(): string {
  return isStopped() ? `<div class="call bad" role="alert"><p><b>altctl 沒在跑</b></p><button class="btn p" data-do="start" data-k="start" ${busy ? 'disabled' : ''}>啟動</button></div>` : ''
}

function problem(t: Trouble): string {
  const link = (label: string) => button('install', label)
  if (t.code === 'missing') return `<div class="call"><p><b>找不到 altctl</b></p>${link('安裝')}</div>`
  if (t.code === 'old') return `<div class="call"><p><b>altctl ${e(t.message)} 太舊</b><br><span class="mut">要 ${NEEDED}</span></p>${link('更新')}</div>`
  return `<div class="call bad" role="alert"><p>${e(t.message)}</p></div>`
}

function home(): string {
  if (!status) return trouble ? problem(trouble) : ''
  const all = status.platforms.map(section).join('')
  return `${trouble ? problem(trouble) : ''}${stopped()}<div class="${isStopped() || trouble ? 'old' : ''}">${all || problem({ code: 'failed', message: '還沒有帳號' })}</div>`
}

const num = (value: number, name: string, label: string) =>
  `<span class="num"><button data-step="-5" data-n="${name}" data-k="minus-${name}" aria-label="${label} 減 5">−</button><input class="n" inputmode="numeric" maxlength="3" value="${value}" data-n="${name}" data-k="n-${name}" aria-label="${label}，百分比"><span class="mut">%</span><button data-step="5" data-n="${name}" data-k="plus-${name}" aria-label="${label} 加 5">+</button></span>`

/** A step of the config can change the 5h caps too. They are not for this page, but nobody shall wonder. */
function others(p: m.Part): string {
  const all = [p.five_hour === null ? '' : `5 小時 ${p.five_hour}%`, p.five_hour_work === null ? '' : `上班 ${p.five_hour_work}%`].filter(Boolean)
  return all.length ? `<small class="mut">${all.join(' · ')}</small>` : ''
}

function parts(a: Account): string {
  const week = m.weekOf(a)
  if (!week || !draft) return ''
  const d = draft
  const first = `<div class="seg ${chosen < 0 ? 'sel' : ''}" data-part="-1"><span class="n">${m.words(week.start, zone())} <span class="mut">重置</span></span><span class="sp"></span>${num(d.caps.weekly, '-1', '重置後的上限')}<span class="end"></span></div>`
  const rest = d.parts.map((p, i) => {
    const name = p.at === null ? p.from : m.words(p.at, zone())
    const option = (t: number) => `<option value="${t}" ${t === p.at ? 'selected' : ''}>${m.words(t, zone())}</option>`
    const when = p.at === null ? `<span class="mut n" title="這週用不到">${e(name)}</span>` : `<select class="f n" data-when="${i}" data-k="when-${i}" aria-label="第 ${i + 2} 段開始的時間">${m.times(d, i, week, zone()).map(option).join('')}</select>`
    const cap = p.at === null ? `<span class="mut n">${p.weekly === null ? '' : `${p.weekly}%`}</span>` : num(m.capFrom(d, i), String(i), `${e(name)} 起的上限`)
    return `<div class="seg ${i === chosen ? 'sel' : ''}" ${p.at === null ? '' : `data-part="${i}"`}><span>${when}${others(p)}</span><span class="sp"></span>${cap}<button class="ico mut" data-remove="${i}" data-k="remove-${i}" aria-label="刪除 ${e(name)}">×</button></div>`
  })
  return first + rest.join('')
}

const canSplit = () => {
  const week = m.weekOf(find(page)!.account)
  return week !== null && m.canSplit(draft!, chosen, week, zone())
}

function hold(p: Platform, a: Account): string {
  const off = busy ? 'disabled' : ''
  if (a.active && p.held) return button('release', '解除固定', off)
  const later = p.follows === false && !a.active ? 'title="重開後生效"' : ''
  return p.accounts.length > 1 || !a.active ? button('use', a.active ? '固定' : '改用這個', `${off} ${later}`) : ''
}

function detail(): string {
  const { platform: p, account: a } = find(page)!
  const d = draft!
  const long = m.long(a)
  const week = m.weekOf(a)
  const length = m.lengthOf(long?.minutes ?? 10_080)
  const days = status!.work.days.length ? `${status!.work.start}–${status!.work.end}` : ''
  const weekly = week
    ? `<svg id="chart" role="img" aria-label="一週的上限。下面的清單可以改同樣的內容。"></svg><div id="parts">${parts(a)}</div><button class="btn" data-do="split" data-k="split" style="margin-top:6px" ${canSplit() ? '' : 'disabled'}>+ 分段</button>`
    : `<div class="line"><span>上限</span><span class="sp"></span>${num(d.caps.weekly, '-1', `${length}上限`)}</div>${d.parts.length ? `<p class="mut sm">設定檔另有 ${d.parts.length} 段</p>` : ''}`
  const short = a.limits.some((l) => l.minutes < 1440) || !long
  const fives = `<h3>5 小時上限</h3><div class="line"><span>平常</span><span class="sp"></span>${num(d.caps.five_hour, 'five_hour', '平常的 5 小時上限')}</div><div class="line"><span>上班 <span class="mut sm">${e(days)}</span></span><span class="sp"></span>${num(d.caps.five_hour_work, 'five_hour_work', '上班時間的 5 小時上限')}</div>`
  const check = (name: string, label: string, on: boolean, off: boolean, title: string) =>
    `<label class="line" title="${title}"><span>${label}</span><span class="sp"></span><input class="sw" type="checkbox" role="switch" data-check="${name}" data-k="check-${name}" ${on ? 'checked' : ''} ${off ? 'disabled' : ''}></label>`
  return `<div class="top" style="min-height:32px;margin:0 0 8px -8px"><button class="ico" data-do="back" data-k="back" aria-label="回到所有帳號">‹</button><h2 class="big" title="${e(a.email)}">${e(a.name)}</h2>${p.key === 'claude' ? '' : `<span class="mut">${e(p.program)}</span>`}${a.active ? '<span class="tag on">使用中</span>' : ''}<span class="sp"></span>${hold(p, a)}</div>${trouble ? problem(trouble) : ''}${stopped()}
${a.block?.why === 'login-needed' ? `<div class="call bad"><p class="err">登入過期</p></div>${signInRow(p.key)}` : ''}<div id="other"></div>
${a.temporary ? `<div class="call"><p>暫時上限，到 ${m.words(Date.parse(a.temporary.ends_at), zone())}</p>${button('revert', '換回')}</div>` : ''}${long?.cap === null ? '<div class="call"><p>還沒套用上限</p></div>' : ''}
<h2>${length}上限</h2>${weekly}${short ? fives : ''}
<h3>選用</h3>${check('auto', '自動選用', d.auto, d.fallback, '關掉後只能手動改用')}${check('fallback', '備用帳號', d.fallback, a.role === 'fallback', a.role === 'fallback' ? '要換的話，到別的帳號打開' : '全部到上限時用它')}`
}

function chart() {
  const svg = $<SVGElement>('#chart')
  if (!svg || !draft) return
  const a = find(page)!.account
  const week = m.weekOf(a)!
  const d = draft
  const [W, H, ink] = [svg.clientWidth || 322, 142, 'var(--fg)']
  const X = (at: number) => 24 + ((at - week.start) / m.WEEK) * (W - 28)
  const Y = (cap: number) => 116 - (cap / 100) * 92
  let o = ''
  for (const c of [0, 50, 100]) o += `<line x1="24" x2="${W - 4}" y1="${Y(c)}" y2="${Y(c)}" stroke="var(--line)"/><text x="19" y="${Y(c) + 4}" text-anchor="end">${c}</text>`
  const days = [...new Set([week.start, ...m.hours(week.start, week.end, 24, zone()), week.end])]
  days.slice(0, -1).forEach((from, i) => {
    const to = days[i + 1]!
    if (i) o += `<line x1="${X(from)}" x2="${X(from)}" y1="116" y2="120" stroke="var(--mut)"/>`
    if (X(to) - X(from) >= 13) o += `<text x="${(X(from) + X(to)) / 2}" y="132" text-anchor="middle">${m.dayOf(from, zone())}</text>`
  })
  const starts = m.shown(d).map((p) => p.at)
  const all = [week.start, ...starts].map((from, i) => ({ i: i - 1, from, to: starts[i] ?? week.end, cap: m.capFrom(d, i - 1) }))
  for (const s of all) o += `<rect x="${X(s.from)}" y="${Y(s.cap)}" width="${Math.max(0, X(s.to) - X(s.from))}" height="${116 - Y(s.cap)}" fill="${ink}" opacity=".09"/>`
  const at = Math.max(week.start, Math.min(week.end, now()))
  const limit = m.long(a)!
  const used = limit.used
  const colour = { '': 'var(--ok)', near: 'var(--hot)', full: 'var(--bad)' }[m.toneOf(limit)]
  o += `<line x1="${X(at)}" x2="${X(at)}" y1="15" y2="116" stroke="${ink}" stroke-dasharray="2 3"/><circle cx="${X(at)}" cy="${Y(Math.min(100, used))}" r="4.5" fill="${colour}" stroke="var(--bg)" stroke-width="1.5"/><text x="${Math.max(48, Math.min(W - 28, X(at)))}" y="10" text-anchor="middle">用了 ${Math.round(used)}%</text>`
  for (const s of all) {
    const near = at >= s.from && at < s.to
    const middle = !near ? (X(s.from) + X(s.to)) / 2 : at - s.from > s.to - at ? (X(s.from) + X(at)) / 2 : (X(at) + X(s.to)) / 2
    const wide = X(s.to) - X(s.from)
    o += `<g class="hh" data-cap="${s.i}"><rect x="${X(s.from)}" y="${Y(s.cap) - 12}" width="${Math.max(0, wide)}" height="${128 - Y(s.cap)}" fill="transparent"/><line x1="${X(s.from)}" x2="${X(s.to)}" y1="${Y(s.cap)}" y2="${Y(s.cap)}" stroke="${ink}" stroke-width="${s.i === chosen ? 4 : 2}"/>${wide >= 18 ? `<text class="c n" x="${middle}" y="${s.cap > 86 ? Y(s.cap) + 15 : Y(s.cap) - 6}" text-anchor="middle">${s.cap}</text>` : ''}</g>`
  }
  for (const s of all.slice(1)) {
    o += `<g class="vv" data-time="${s.i}"><line x1="${X(s.from)}" x2="${X(s.from)}" y1="${Y(m.capFrom(d, s.i - 1))}" y2="${Y(s.cap)}" stroke="${ink}" stroke-width="2"/><rect x="${X(s.from) - 5}" y="18" width="10" height="106" fill="transparent"/></g>`
  }
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`)
  svg.style.height = `${H}px`
  svg.innerHTML = o
}

// The bar at the bottom. It stays and only its words change, so a press on a button is never lost.

const isDirty = () => draft !== null && m.isDirty(draft, find(page)!.account)
/** Whether "only until the reset" can be chosen. */
const canEnd = () => {
  const a = find(page)!.account
  return a.temporary_until !== null && m.matters(draft!, a, now())
}

function wish(): Wish {
  const d = { ...draft!, once: draft!.once && canEnd() }
  const { platform, account } = find(page)!
  return { platform: platform.key, account: account.id, change: m.changeOf(d, account), once: d.once, revision: status!.revision }
}

function foot() {
  const say = $('#say')!
  set(say, toast ? `<div class="foot tst">${toast.undo ? button('undo', '復原') : ''}<span class="${toast.bad ? 'err' : ''}">${e(toast.text)}</span></div>` : '')
  const box = $('#foot')!
  const dirty = page !== null && isDirty()
  if (dirty !== (box.childElementCount > 0)) {
    box.innerHTML = dirty
      ? `<div class="foot"><div aria-live="polite"><p id="f1"></p><p id="f2" class="mut"></p></div><div class="r" role="radiogroup" aria-label="改多久"><label><input type="radio" name="long" data-once="0" data-k="once-0"><span>以後都這樣</span></label><label id="only"><input type="radio" name="long" data-once="1" data-k="once-1"><span id="until"></span></label></div><div class="a">${button('cancel', '還原')}<button class="btn p" data-do="save" data-k="save">存檔</button></div></div>`
      : ''
  }
  const revert = $<HTMLButtonElement>('[data-k=revert]')
  if (revert) revert.disabled = dirty || busy
  if (!dirty) return
  const a = find(page)!.account
  const lines = m.differences(draft!, a, zone())
  const can = canEnd()
  text('#f1', lines[0] + (lines.length > 1 ? `　+${lines.length - 1}` : ''))
  $('#f1')!.title = lines.join('\n')
  const known = follows?.from === JSON.stringify(wish()) ? follows : null
  const later = isStopped() ? '啟動後生效' : known?.text ?? '…'
  text('#f2', known?.bad ? known.text : later)
  $('#f2')!.className = known?.bad ? 'err' : 'mut'
  text('#until', `只到${a.temporary_until ? m.words(Date.parse(a.temporary_until), zone()) : '重置'}`)
  $('#only')!.className = can ? '' : 'off'
  const [always, once] = [...box.querySelectorAll<HTMLInputElement>('[data-once]')] as [HTMLInputElement, HTMLInputElement]
  always.checked = !(draft!.once && can)
  once.checked = draft!.once && can
  once.disabled = !can
  for (const b of box.querySelectorAll<HTMLButtonElement>('button')) b.disabled = busy
}

function text(selector: string, words: string) {
  const at = $(selector)!
  if (at.textContent !== words) at.textContent = words
}

/** In words: what altctl says would be after the change. */
function after(result: Result): string {
  const p = result.platform
  const goes = m.accountOf(p, p.decision.account)
  if (goes) return `會換到 ${goes.name}`
  const [old, next] = [find(page)!.account, m.accountOf(p, find(page)!.account.id)]
  const [before, cap] = [m.long(old)?.cap, next && m.long(next)?.cap]
  if (typeof cap === 'number' && before !== cap) return `現在上限 ${Math.round(cap)}%`
  return m.matters(draft!, old, now()) ? '不換帳號' : '這週沒有差別'
}

let wait: ReturnType<typeof setTimeout> | undefined
/** Asks altctl what would follow, as soon as the user stops for a moment. */
function foresee() {
  clearTimeout(wait)
  if (!draft || !isDirty() || busy) return
  const asked = wish()
  const from = JSON.stringify(asked)
  if (follows?.from === from) return
  wait = setTimeout(async () => {
    const answer = await request('preview', asked)
    if (!page || !draft || JSON.stringify(wish()) !== from) return
    // Somebody else changed the rules. The next answer of `status` tells whether that is about this account.
    if (!answer.ok && answer.error.code === 'conflict') return void refresh()
    follows = { from, text: answer.ok ? after(answer.value) : answer.error.message, bad: !answer.ok }
    foot()
  }, 250)
}

// Drawing.

/** Leaves the page alone when nothing changed: whoever is about to press something must not lose it. */
const last = new WeakMap<Element, string>()
function set(at: Element, html: string) {
  if (last.get(at) === html) return false
  last.set(at, html)
  at.innerHTML = html
  return true
}

const focus = (k: string) => $(`[data-k="${CSS.escape(k)}"]`)?.focus()
const focused = () => (document.activeElement as HTMLElement | null)?.dataset?.k

function draw(to?: string) {
  const body = $('#body')!
  const [k, top] = [to ?? focused(), body.scrollTop]
  if (set(body, page ? detail() : home())) {
    body.scrollTop = top
    if (k) focus(k)
  } else if (to) focus(to)
  other()
  chart()
  foot()
}

/** Somebody else changed this account while there is a draft. */
function other() {
  const at = $('#other')
  if (!at || !draft) return
  const outdated = isDirty() && m.isOutdated(draft, find(page)!.account)
  set(at, outdated ? `<div class="call bad" role="alert"><p>設定被別處改過</p>${button('reload', '看新的')}</div>` : '')
}

/** The list can change under a finger only by what the finger does. */
function redraw(to?: string) {
  const at = $('#parts')
  if (at) set(at, parts(find(page)!.account))
  const k = to ?? focused()
  edited()
  if (k) focus(k)
}

function edited() {
  toast = null
  keep()
  const split = $<HTMLButtonElement>('[data-do=split]')
  if (split) split.disabled = !canSplit()
  // What the body was drawn from is not what it shows any more.
  last.delete($('#body')!)
  other()
  chart()
  foot()
  foresee()
}

function mark(i: number) {
  if (i === chosen) return
  chosen = i
  document.querySelectorAll<HTMLElement>('.seg').forEach((s) => s.classList.toggle('sel', s.dataset.part === String(i)))
  const at = $('#parts')
  if (at) last.delete(at)
  const split = $<HTMLButtonElement>('[data-do=split]')
  if (split) split.disabled = !canSplit()
  chart()
}

// Drafts.

let sent = ''
function keep() {
  if (page && draft) {
    if (isDirty()) drafts[page] = structuredClone(draft)
    else delete drafts[page]
  }
  const all = JSON.stringify({ page, drafts })
  if (all === sent) return
  sent = all
  orca.plugin.request('drafts.put', all).catch(() => {})
}

/** A new status: drafts of accounts that are gone, or of a week that is over, go away. */
function sweep(): boolean {
  let gone = false
  for (const [at, d] of Object.entries(drafts)) {
    const found = find(at)
    if (found && !m.isFromAnotherWeek(d, found.account)) continue
    delete drafts[at]
    gone ||= at === page
  }
  return gone
}

function open(at: string | null, to?: string) {
  page = find(at) ? at : null
  draft = page ? structuredClone(drafts[page] ?? m.draftOf(find(page)!.account)) : null
  chosen = draft ? m.shown(draft).findLastIndex((p) => p.at <= now()) : -1
  follows = null
}

function go(at: string | null, to?: string) {
  keep()
  open(at)
  toast = null
  signIn = null
  keep()
  draw(to ?? (page ? 'back' : undefined))
  $('#body')!.scrollTop = 0
  foresee()
}

// altctl.

async function request<K extends 'preview' | 'save' | 'revert' | 'undo' | 'switch' | 'release' | 'start' | 'status'>(
  name: K,
  input?: unknown
): Promise<K extends 'status' ? Answer<Status> : K extends 'switch' | 'release' | 'start' ? Answer<null> : Answer<Result>> {
  try {
    const timeoutMs = name === 'switch' ? 120_000 : 60_000
    return (await (orca.plugin.request as Function)(name, input, { timeoutMs })) as never
  } catch (error) {
    return { ok: false, error: { code: 'failed', message: (error as Error).message } } as never
  }
}

function take(answer: Answer<Status>) {
  trouble = answer.ok ? null : answer.error
  if (answer.ok) {
    status = answer.value
    seen = performance.now()
  } else if (answer.error.code !== 'failed') status = null
  // Without an answer nobody knows whether an account is gone.
  const gone = status !== null && sweep()
  if (page && (!find(page) || gone)) open(find(page) ? page : null)
  // A draft that changes nothing follows what altctl says.
  else if (page && draft && m.isOutdated(draft, find(page)!.account) && !drafts[page]) open(page)
  if (gone) say('新的一週，草稿已清掉')
  if (!status) page = draft = null
}

let asking: Promise<void> | null = null
function refresh(): Promise<void> {
  asking ??= request('status').then((answer) => {
    asking = null
    // Meanwhile a command may have changed everything: its own question comes after it.
    if (busy) return
    const show = () => {
      const clean = !page || !drafts[page]
      take(answer)
      // With a draft only what is around it changes. An input that somebody types in stays the same one.
      if (page && !clean && !trouble) {
        other()
        chart()
        foot()
      } else draw()
      foresee()
    }
    if (pressed) addEventListener('pointerup', () => setTimeout(show), { once: true })
    else show()
  })
  return asking
}

function say(words: string, more: { undo?: boolean; bad?: boolean } = {}) {
  const mine = (toast = { text: words, ...more })
  // A second press of a double press must not hit what came up under it.
  quiet = Date.now() + 500
  setTimeout(() => {
    if (toast !== mine) return
    toast = null
    foot()
  }, more.bad ? 20_000 : 8000)
}

/** Runs a command and then reads everything again. Nothing else starts meanwhile. */
async function command<T>(run: () => Promise<Answer<T>>, done: (value: T) => void, to?: string) {
  if (busy) return
  busy = true
  foot()
  for (const b of document.querySelectorAll<HTMLButtonElement>('[data-do],[data-release]')) b.disabled = true
  const answer = await run()
  const fresh = await request('status')
  busy = false
  take(fresh)
  if (answer.ok) done(answer.value)
  else say(answer.error.message, { bad: true })
  last.delete($('#body')!)
  draw(to)
  foresee()
}

/** Who was active, to say that a change moved. */
const will = (result: Result) => {
  const goes = m.accountOf(result.platform, result.platform.decision.account)
  return goes && !isStopped() ? `，會換到 ${goes.name}` : ''
}

const DO: Record<string, () => void> = {
  back: () => go(null, `go-${page}`),
  cancel: () => {
    delete drafts[page!]
    open(page)
    keep()
    last.delete($('#body')!)
    draw('back')
  },
  save: () => {
    if (!draft || !isDirty() || busy) return
    const [at, asked, before] = [page!, wish(), draft.base]
    const typed = focused()?.startsWith('n-') ? focused() : 'back'
    const save = async (): Promise<Answer<Result>> => {
      const answer = await request('save', asked)
      if (answer.ok || answer.error.code !== 'conflict') return answer
      // Perhaps it was about another account. Then this draft is as good as before.
      const fresh = await request('status')
      if (fresh.ok) take(fresh)
      const found = find(at)
      if (!found || m.draftOf(found.account).base !== before) return { ok: false, error: { code: 'conflict', message: '設定被別處改過，再存一次就會蓋掉' } }
      return request('save', { ...asked, revision: status!.revision })
    }
    void command(save, (result) => {
      delete drafts[at]
      if (page === at) open(at)
      keep()
      say(`已存檔${will(result)}`, { undo: true })
    }, typed)
  },
  undo: () => void command(() => request('undo', { revision: status!.revision }), () => {
    if (page) open(page)
    say('已復原')
  }, page ? 'back' : undefined),
  revert: () => {
    const { platform, account } = find(page)!
    void command(() => request('revert', { platform: platform.key, account: account.id, revision: status!.revision }), (result) => {
      open(page)
      say(`已換回${will(result)}`, { undo: true })
    }, 'back')
  },
  use: () => {
    const { platform, account } = find(page)!
    const later = platform.follows === false && !account.active ? '，重開後生效' : ''
    void command(() => request('switch', { platform: platform.key, account: account.id }), () => say(`${account.active ? '已固定' : `已改用 ${account.name}`}${later}`), 'release')
  },
  release: () => release(find(page)!.platform.key, 'use'),
  start: () => void command(() => request('start'), () => say('已啟動')),
  reload: () => DO.cancel!(),
  install: () => void orca.shell?.openExternal(INSTALL).catch((error: Error) => { say(error.message, { bad: true }); foot() }),
  split: () => {
    chosen = m.split(draft!, chosen, m.weekOf(find(page)!.account)!, zone())
    redraw(`when-${chosen}`)
  }
}

const release = (platform: string, to: string) => void command(() => request('release', { platform }), () => say('已解除固定'), to)

// Hands.

/** Until then a press at the same place is the second half of a double press. */
let quiet = 0
let [quietX, quietY] = [0, 0]

const valueOf = (name: string) => (/^-?\d+$/.test(name) ? m.capFrom(draft!, Number(name)) : draft!.caps[name as 'five_hour'])

function setValue(name: string, value: number): number {
  const cap = m.clamp(value)
  if (/^-?\d+$/.test(name)) {
    m.setCap(draft!, Number(name), cap)
    mark(Number(name))
  } else draft!.caps[name as 'five_hour'] = cap
  // The parts after it that set no cap of their own show the same number.
  document.querySelectorAll<HTMLInputElement>('input[data-n]').forEach((i) => {
    if (i !== document.activeElement) i.value = String(valueOf(i.dataset.n!))
  })
  edited()
  return cap
}

document.addEventListener('click', (event) => {
  const on = (selector: string) => (event.target as Element).closest<HTMLElement>(selector)
  let at: HTMLElement | null
  if ((at = on('[data-do],[data-release]'))) {
    if (event.detail > 1 || (Date.now() < quiet && Math.hypot(event.clientX - quietX, event.clientY - quietY) < 30)) return
    ;[quiet, quietX, quietY] = [Date.now() + (at.dataset.do === 'split' ? 0 : 500), event.clientX, event.clientY]
    if (at.dataset.release) release(at.dataset.release, `release-${at.dataset.release}`)
    else DO[at.dataset.do!]!()
  } else if ((at = on('[data-go]'))) go(at.dataset.go!)
  else if ((at = on('[data-sign]'))) {
    signIn = signIn === at.dataset.sign ? null : at.dataset.sign!
    draw(signIn ? 'copy' : undefined)
  } else if ((at = on('[data-copy]'))) {
    // A panel has no other clipboard.
    at.parentElement!.querySelector('input')!.select()
    const copied = document.execCommand('copy')
    at.focus()
    at.textContent = copied ? '已複製' : '按 Ctrl+C'
  } else if ((at = on('[data-step]'))) {
    const name = at.dataset.n!
    const value = setValue(name, valueOf(name) + Number(at.dataset.step))
    $<HTMLInputElement>(`input[data-n="${name}"]`)!.value = String(value)
  } else if ((at = on('[data-remove]'))) {
    const i = Number(at.dataset.remove)
    draft!.parts.splice(i, 1)
    chosen = Math.min(i, m.shown(draft!).length) - 1
    redraw(`n-${chosen}`)
  } else if ((at = on('[data-part]'))) mark(Number(at.dataset.part))
})

/** What an input held when somebody went into it. */
let was = 0
document.addEventListener('focusin', (event) => {
  const target = event.target as HTMLInputElement
  const part = target.closest<HTMLElement>('[data-part]')
  if (part) mark(Number(part.dataset.part))
  if (target.matches('input[data-n]')) {
    was = valueOf(target.dataset.n!)
    target.select()
  }
})

document.addEventListener('input', (event) => {
  const target = event.target as HTMLInputElement
  const name = target.dataset.n
  if (!name || !draft) return
  const digits = target.value.replace(/\D/g, '')
  if (digits !== target.value) target.value = digits
  setValue(name, digits === '' ? was : Number(digits))
})

document.addEventListener('change', (event) => {
  const target = event.target as HTMLInputElement
  const { n, when, check, once } = target.dataset
  // An input says this too when it goes away together with the page of its account.
  if (!draft) return
  if (n) target.value = String(valueOf(n))
  else if (when) {
    m.move(draft!, Number(when), Number(target.value), zone())
    redraw()
  } else if (check) {
    draft![check as 'auto' | 'fallback'] = target.checked
    if (check === 'fallback' && target.checked) draft!.auto = true
    edited()
    draw()
  } else if (once) {
    draft!.once = once === '1'
    edited()
  }
})

document.addEventListener('keydown', (event) => {
  const target = event.target as HTMLInputElement
  const name = target.matches('input[data-n]') ? target.dataset.n! : null
  if (event.key === 'Enter' && name) {
    event.preventDefault()
    if (!event.repeat && Date.now() >= quiet) DO.save!()
  } else if (event.key === 'Escape' && page) {
    if (name && valueOf(name) !== was) target.value = String(setValue(name, was))
    else if (!busy) DO.back!()
  } else if (name && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
    event.preventDefault()
    target.value = String(setValue(name, valueOf(name) + (event.key === 'ArrowUp' ? 1 : -1)))
  }
})

addEventListener('pointerdown', (event) => {
  pressed = true
  const grip = (event.target as Element).closest<SVGElement>('[data-cap],[data-time]')
  if (!grip || !draft || busy) return
  event.preventDefault()
  const week = m.weekOf(find(page)!.account)!
  const width = $('#chart')!.clientWidth - 28
  const { cap, time } = grip.dataset
  const i = Number(cap ?? time)
  const [x, y] = [event.clientX, event.clientY]
  const [fromCap, fromAt] = [m.capFrom(draft, i), draft.parts[i]?.at ?? 0]
  // An input would keep the number that it had.
  if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur()
  mark(i)
  // By how far the finger goes, and not where it is: nothing jumps when it goes down a little beside the line.
  const mine = draft
  const go = (e: PointerEvent) => {
    if (draft !== mine) return
    if (cap !== undefined) {
      const by = ((y - e.clientY) / 92) * 100
      if (Math.abs(by) < 2 && m.capFrom(draft!, i) === fromCap) return
      m.setCap(draft!, i, Math.round((fromCap + by) / 5) * 5)
    } else {
      const by = ((e.clientX - x) / width) * m.WEEK
      if (Math.abs(by) < 1.5 * m.HOUR && draft!.parts[i]!.at === fromAt) return
      m.drag(draft!, i, fromAt + by, week, zone())
    }
    redraw()
  }
  const stop = () => {
    removeEventListener('pointermove', go)
    removeEventListener('pointerup', stop)
    removeEventListener('pointercancel', stop)
  }
  addEventListener('pointermove', go)
  addEventListener('pointerup', stop)
  addEventListener('pointercancel', stop)
})
for (const end of ['pointerup', 'pointercancel']) addEventListener(end, () => (pressed = false))

new ResizeObserver(() => chart()).observe($('#body')!)

async function start() {
  const kept = await orca.plugin.request('drafts.get').catch(() => null)
  take(await request('status'))
  try {
    const all = JSON.parse(kept ?? '{}') as { page?: string | null; drafts?: Record<string, m.Draft> }
    drafts = all.drafts ?? {}
    sweep()
    if (status && all.page) open(all.page)
  } catch {
    drafts = {}
  }
  draw()
  foresee()
  const again = async () => {
    if (document.visibilityState === 'visible') await refresh()
    setTimeout(again, REFRESH)
  }
  setTimeout(again, REFRESH)
}
void start()
