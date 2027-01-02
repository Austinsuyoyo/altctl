// A draft of the caps of one account: what it looks like in its week, and what to send to altctl. It knows nothing of
// the rules that choose an account: what follows from a change is what altctl answers to a dry run.

import type { Account, CapKey, Caps, Change, Limit, Platform, Rules } from './protocol.ts'

export const HOUR = 3_600_000
export const WEEK = 168 * HOUR
const DAYS = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat']
const NAMES = '日一二三四五六'
const KEYS: CapKey[] = ['five_hour', 'five_hour_work', 'weekly']

/** `at`: null when it does not start in this week. `from`: the words of the config, until it moves. */
export type Part = { from: string; at: number | null } & { [K in CapKey]: number | null }
export type Draft = {
  caps: Caps
  parts: Part[]
  auto: boolean
  fallback: boolean
  /** Only until the week ends. */
  once: boolean
  /** What it started from, to notice an edit by somebody else. */
  base: string
  end: number | null
}
export type Week = { start: number; end: number }

export const clamp = (n: number) => Math.max(0, Math.min(100, Math.round(n)))

// Times, in the time zone of the config.

const formats = new Map<string, Intl.DateTimeFormat>()

function local(at: number, zone: string) {
  let format = formats.get(zone)
  if (!format) {
    const options = { timeZone: zone, weekday: 'short', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' } as const
    format = new Intl.DateTimeFormat('en-US', options)
    formats.set(zone, format)
  }
  const of = (type: string) => format.formatToParts(at).find((p) => p.type === type)?.value ?? ''
  return { day: DAYS.indexOf(of('weekday').toLowerCase()), hour: Number(of('hour')), minute: Number(of('minute')), clock: `${of('hour')}:${of('minute')}` }
}

export const dayOf = (at: number, zone: string) => NAMES[local(at, zone).day]!
export const words = (at: number, zone: string) => `週${dayOf(at, zone)} ${local(at, zone).clock}`
/** As the config says it. It comes once between two resets. */
export const fromOf = (at: number, zone: string) => `${DAYS[local(at, zone).day]} ${local(at, zone).clock}`

export function left(ms: number): string {
  const minutes = Math.max(0, Math.round(ms / 60_000))
  const [d, h, m] = [Math.floor(minutes / 1440), Math.floor(minutes / 60) % 24, minutes % 60]
  return d ? `${d}天${h ? `${h}時` : ''}` : h ? `${h}時${m ? `${m}分` : ''}` : `${m}分`
}

/** The full hours of a clock between two moments, every so many of them. */
export function hours(from: number, to: number, every: number, zone: string): number[] {
  const all: number[] = []
  // Some zones are not whole hours away from UTC.
  for (let at = Math.ceil(from / 900_000) * 900_000; at <= to; at += 900_000) {
    const { hour, minute } = local(at, zone)
    if (minute === 0 && hour % every === 0) all.push(at)
  }
  return all
}

// An account.

export const long = (a: Account): Limit | undefined => a.limits.findLast((l) => l.minutes >= 1440)

export function lengthOf(minutes: number): string {
  return minutes % 1440 === 0 ? `${minutes / 1440} 天` : minutes % 60 === 0 ? `${minutes / 60} 小時` : `${minutes} 分`
}

/** How near a limit is to its end: its cap, or all of it when the account has none. */
export function toneOf({ used, cap }: Limit): '' | 'near' | 'full' {
  const end = cap ?? 100
  return used >= end ? 'full' : used >= end * 0.8 ? 'near' : ''
}

/** The week to draw. Null: nobody knows when it ends, or the limit is not one of a week. */
export function weekOf(a: Account): Week | null {
  const limit = long(a)
  const end = limit?.minutes === 7 * 1440 && limit.resets_at ? Date.parse(limit.resets_at) : null
  return end === null ? null : { start: end - WEEK, end }
}

/** What holds now. */
export const rulesOf = (a: Account): Rules | null => a.temporary ?? a.configured

const basis = (a: Account) => JSON.stringify([a.configured, a.temporary, a.role].map(withoutTimes))
/** A step that is the same one in another week did not change. */
function withoutTimes(value: unknown): unknown {
  return JSON.parse(JSON.stringify(value, (key, v) => (key === 'at' ? undefined : v)) ?? 'null')
}

export function draftOf(a: Account): Draft {
  const rules = rulesOf(a)!
  const parts = rules.steps.map((s) => ({ ...s, at: s.at === null ? null : Date.parse(s.at) }))
  // Of two at the same moment the later one in the file wins, and a sort keeps that order.
  parts.sort((p, q) => (p.at ?? Infinity) - (q.at ?? Infinity))
  return {
    caps: { ...rules.caps },
    parts,
    auto: a.role !== 'manual',
    fallback: a.role === 'fallback',
    once: a.temporary !== null,
    base: basis(a),
    end: weekOf(a)?.end ?? null
  }
}

export const isOutdated = (d: Draft, a: Account) => d.base !== basis(a)
/** The moments in it are those of another week. A server can move a reset by some minutes. */
export const isFromAnotherWeek = (d: Draft, a: Account) => Math.abs((d.end ?? 0) - (weekOf(a)?.end ?? 0)) > HOUR

/** The parts that this week has, in their order. They come first in `parts`. */
export const shown = (d: Draft) => d.parts.filter((p) => p.at !== null) as (Part & { at: number })[]

/** What a part sets, or what it leaves from the one before. -1 is the reset. */
export function capFrom(d: Draft, index: number, key: CapKey = 'weekly'): number {
  return d.parts.slice(0, index + 1).findLast((p) => p[key] !== null)?.[key] ?? d.caps[key]
}

export function capAt(d: Draft, at: number, key: CapKey = 'weekly'): number {
  return capFrom(d, shown(d).findLastIndex((p) => p.at <= at), key)
}

const plain = (p: { from: string } & { [K in CapKey]: number | null }) => {
  const step: { from: string } & Partial<Caps> = { from: p.from }
  for (const key of KEYS) if (p[key] !== null) step[key] = p[key]
  return step
}
const sorted = (parts: Part[] | Rules['steps']) =>
  JSON.stringify(parts.map(plain).sort((p, q) => (p.from < q.from ? -1 : p.from > q.from ? 1 : 0)))

function sameRules(d: Draft, rules: Rules): boolean {
  return KEYS.every((key) => d.caps[key] === rules.caps[key]) && sorted(d.parts) === sorted(rules.steps)
}

const rolesChange = (d: Draft, a: Account) => d.auto !== (a.role !== 'manual') || d.fallback !== (a.role === 'fallback')

export const isDirty = (d: Draft, a: Account) => rolesChange(d, a) || !sameRules(d, rulesOf(a)!)

/** Does it make a difference before the week ends? If not, "only this week" means nothing. */
export function matters(d: Draft, a: Account, now: number): boolean {
  const old = draftOf(a)
  const moments = [now, ...[...shown(d), ...shown(old)].map((p) => p.at).filter((at) => at > now)]
  return moments.some((at) => KEYS.some((key) => capAt(d, at, key) !== capAt(old, at, key)))
}

/** What to send. Lasting caps are compared with the config and not with the temporary ones that they replace. */
export function changeOf(d: Draft, a: Account): Change {
  const rules = d.once ? rulesOf(a)! : a.configured!
  const change: Change = {}
  // To end temporary caps, altctl needs to hear of a cap.
  const all = !d.once && a.temporary !== null && !sameRules(d, a.temporary)
  for (const key of KEYS) if (all || d.caps[key] !== rules.caps[key]) change[key] = d.caps[key]
  if (sorted(d.parts) !== sorted(rules.steps)) change.steps = d.parts.map(plain)
  if (d.auto !== (a.role !== 'manual')) change.auto = d.auto
  if (d.fallback !== (a.role === 'fallback')) change.fallback = d.fallback
  return change
}

/** One line for each difference to what holds now. */
export function differences(d: Draft, a: Account, zone: string): string[] {
  const old = draftOf(a)
  const lines: string[] = []
  const week = weekOf(a)
  const name = (p: Part) => (p.at === null ? p.from : words(p.at, zone))
  if (d.caps.weekly !== old.caps.weekly) lines.push(`${week ? words(week.start, zone) : lengthOf(long(a)?.minutes ?? 10_080)} ${old.caps.weekly} → ${d.caps.weekly}%`)
  if (d.parts.length === old.parts.length) {
    d.parts.forEach((p, i) => {
      const was = old.parts[i]!
      if (p.from !== was.from) lines.push(`${name(was)} → ${name(p)}`)
      const [from, to] = [capFrom(old, i), capFrom(d, i)]
      if (p.weekly !== was.weekly && from !== to) lines.push(`${name(p)} ${from} → ${to}%`)
    })
  } else {
    lines.push(`${old.parts.length + 1} 段 → ${d.parts.length + 1} 段`)
  }
  if (d.caps.five_hour !== old.caps.five_hour) lines.push(`5 小時 ${old.caps.five_hour} → ${d.caps.five_hour}%`)
  if (d.caps.five_hour_work !== old.caps.five_hour_work) lines.push(`上班 ${old.caps.five_hour_work} → ${d.caps.five_hour_work}%`)
  if (d.auto !== old.auto) lines.push(d.auto ? '自動選用' : '不自動選用')
  if (d.fallback !== old.fallback) lines.push(d.fallback ? '改成備用帳號' : '不再是備用帳號')
  return lines
}

// Changes of the draft. A part never passes its neighbours, so it keeps its place.

function between(d: Draft, i: number, week: Week): [number, number] {
  const parts = shown(d)
  return [parts[i - 1]?.at ?? week.start, parts[i + 1]?.at ?? week.end]
}

/** The times that a part can have, with the one that it has. */
export function times(d: Draft, i: number, week: Week, zone: string): number[] {
  const [low, high] = between(d, i, week)
  const now = shown(d)[i]!.at
  return [...new Set([...hours(low + 1, high - 1, 3, zone), now])].sort((a, b) => a - b)
}

export function move(d: Draft, i: number, at: number, zone: string): void {
  const part = d.parts[i]!
  if (part.at === at) return
  part.at = at
  part.from = fromOf(at, zone)
}

/** Puts a part where a finger is: the nearest time that it can have. */
export function drag(d: Draft, i: number, at: number, week: Week, zone: string): void {
  const near = times(d, i, week, zone).reduce((best, t) => (Math.abs(t - at) < Math.abs(best - at) ? t : best))
  move(d, i, near, zone)
}

export function setCap(d: Draft, i: number, cap: number): void {
  if (i < 0) d.caps.weekly = clamp(cap)
  else d.parts[i]!.weekly = clamp(cap)
}

/** Where a split of this part would be. Null: it is too short, or there are enough. */
function middle(d: Draft, i: number, week: Week, zone: string): number | null {
  const start = i < 0 ? week.start : shown(d)[i]!.at
  const end = shown(d)[i + 1]?.at ?? week.end
  if (end - start < 12 * HOUR || d.parts.length >= 6) return null
  const half = (start + end) / 2
  const all = hours(start + 1, end - 1, 6, zone)
  return (all.length ? all : hours(start + 1, end - 1, 1, zone)).reduce((best, t) => (Math.abs(t - half) < Math.abs(best - half) ? t : best), Infinity)
}

export const canSplit = (d: Draft, i: number, week: Week, zone: string) => middle(d, i, week, zone) !== null

/** Returns the place of the new part. */
export function split(d: Draft, i: number, week: Week, zone: string): number {
  const at = middle(d, i, week, zone)
  if (at === null) return i
  const cap = capFrom(d, i)
  d.parts.splice(i + 1, 0, { from: fromOf(at, zone), at, five_hour: null, five_hour_work: null, weekly: clamp(cap >= 95 ? cap - 5 : cap + 5) })
  return i + 1
}

// The list of a platform.

export const accountOf = (p: Platform, id: string | null) => p.accounts.find((a) => a.id === id)

/** The active one, the next one, the others in the order of the rules, and the ones that need a sign-in last. */
export function inOrder(p: Platform): Account[] {
  const weight = (a: Account) => (a.active ? 0 : a.block?.why === 'login-needed' ? 3 : a.id === p.next.account ? 1 : 2)
  return p.accounts.map((a, i) => ({ a, i })).sort((x, y) => weight(x.a) - weight(y.a) || x.i - y.i).map((x) => x.a)
}
