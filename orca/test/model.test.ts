import assert from 'node:assert/strict'
import { test } from 'node:test'
import * as m from '../src/model.ts'
import type { Account, Step } from '../src/protocol.ts'

const ZONE = 'Asia/Taipei'
// Monday 18:00 in Taipei.
const END = Date.parse('2027-01-11T10:00:00Z')
const at = (text: string) => new Date(`${text}+08:00`).toISOString()
const step = (from: string, when: string | null, weekly: number | null, five: number | null = null): Step => ({ from, at: when && at(when), weekly, five_hour: five, five_hour_work: null })

function account(more: Partial<Account> = {}, steps = [step('wed', '2027-01-06T00:00', 55), step('-3d 18:00', '2027-01-08T18:00', 90)]): Account {
  const caps = { five_hour: 97, five_hour_work: 70, weekly: 40 }
  return {
    id: 'ann.o', email: 'ann@example.com', name: 'ann', active: true, role: 'usual', usable: true, block: null, read_at: at('2027-01-09T17:00'),
    limits: [{ minutes: 300, used: 31, cap: 97, resets_at: null }, { minutes: 10_080, used: 52, cap: 90, resets_at: new Date(END).toISOString() }],
    caps: { ...caps, weekly: 90 }, configured: { caps, steps, own: true, own_steps: true }, temporary: null,
    temporary_until: new Date(END).toISOString(), login_ends_at: null, ...more
  }
}

const now = Date.parse(at('2027-01-09T17:00'))

test('a draft without a change sends nothing', () => {
  const a = account()
  const d = m.draftOf(a)
  assert.ok(!m.isDirty(d, a) && !m.matters(d, a, now))
  assert.deepEqual(m.changeOf(d, a), {})
})

test('a part keeps its words until it moves', () => {
  const a = account()
  const week = m.weekOf(a)!
  const d = m.draftOf(a)
  m.setCap(d, 1, 95)
  assert.deepEqual(m.changeOf(d, a), { steps: [{ from: 'wed', weekly: 55 }, { from: '-3d 18:00', weekly: 95 }] })
  assert.deepEqual(m.differences(d, a, ZONE), ['週五 18:00 90 → 95%'])
  m.move(d, 1, Date.parse(at('2027-01-09T21:00')), ZONE)
  assert.deepEqual(m.changeOf(d, a).steps![1], { from: 'sat 21:00', weekly: 95 })
  // Never past a neighbour or the week.
  m.drag(d, 1, 0, week, ZONE)
  assert.equal(d.parts[1]!.from, 'wed 03:00')
  m.drag(d, 1, END * 2, week, ZONE)
  assert.equal(d.parts[1]!.from, 'mon 15:00')
})

test('times that are no full hours stay possible', () => {
  const a = account({}, [step('wed 07:35', '2027-01-06T07:35', 55)])
  const all = m.times(m.draftOf(a), 0, m.weekOf(a)!, ZONE).map((t) => m.words(t, ZONE))
  assert.ok(all.includes('週三 07:35') && all.includes('週三 06:00') && all.includes('週三 09:00') && !all.includes('週三 07:00'))
  assert.equal(m.words(Date.parse('2027-01-05T18:15:00Z'), 'Asia/Kathmandu'), '週三 00:00')
  assert.ok(m.hours(now, now + m.WEEK, 24, 'Asia/Kathmandu').length === 7)
})

test('a part that sets other caps keeps them, and one without 7d follows the one before', () => {
  const a = account({}, [step('wed', '2027-01-06T00:00', null, 50), step('-0d 23:00', null, 99)])
  const d = m.draftOf(a)
  assert.equal(m.capFrom(d, 0), 40)
  m.setCap(d, -1, 45)
  assert.equal(m.capFrom(d, 0), 45)
  assert.deepEqual(m.changeOf(d, a), { weekly: 45 })
  m.setCap(d, 0, 60)
  assert.deepEqual(m.changeOf(d, a).steps, [{ from: 'wed', five_hour: 50, weekly: 60 }, { from: '-0d 23:00', weekly: 99 }])
  // The one that this week has not is no part of the picture.
  assert.equal(m.shown(d).length, 1)
})

test('a split takes a round time in the middle, and ends at some size', () => {
  const a = account()
  const week = m.weekOf(a)!
  const d = m.draftOf(a)
  assert.equal(m.split(d, 1, week, ZONE), 2)
  assert.deepEqual([d.parts[2]!.from, d.parts[2]!.weekly], ['sun 06:00', 95])
  m.split(d, 2, week, ZONE)
  m.split(d, 0, week, ZONE)
  assert.ok(m.shown(d).every((p, i, all) => i === 0 || p.at > all[i - 1]!.at))
  m.split(d, -1, week, ZONE)
  assert.ok(d.parts.length === 6 && !m.canSplit(d, 2, week, ZONE))
})

test('a change to a part that is over makes no difference in this week', () => {
  const a = account()
  const d = m.draftOf(a)
  m.setCap(d, 0, 60)
  assert.ok(m.isDirty(d, a) && !m.matters(d, a, now))
  m.setCap(d, 1, 80)
  assert.ok(m.matters(d, a, now))
})

test('lasting caps are compared with the config and not with the temporary ones', () => {
  const caps = { five_hour: 97, five_hour_work: 70, weekly: 60 }
  const a = account({ temporary: { caps, steps: [], ends_at: new Date(END).toISOString() } })
  const d = m.draftOf(a)
  assert.ok(d.once && d.caps.weekly === 60)
  m.setCap(d, -1, 65)
  assert.deepEqual(m.changeOf(d, a), { weekly: 65 })
  d.once = false
  assert.deepEqual(m.changeOf(d, a), { five_hour: 97, five_hour_work: 70, weekly: 65, steps: [] })
  // Back to what the config says: altctl must still hear of a cap to end the temporary ones.
  Object.assign(d, { caps: { ...a.configured!.caps }, parts: m.draftOf(account()).parts })
  assert.deepEqual(m.changeOf(d, a), a.configured!.caps)
})

test('an edit by somebody else shows, and the time that goes by does not', () => {
  const a = account()
  const d = m.draftOf(a)
  const later = account({ limits: [], read_at: null }, [step('wed', '2027-01-13T00:00', 55), step('-3d 18:00', '2027-01-15T18:00', 90)])
  assert.ok(!m.isOutdated(d, later) && m.isFromAnotherWeek(d, later))
  assert.ok(m.isOutdated(d, account({ role: 'manual' })))
  assert.ok(m.isOutdated(d, account({}, [step('wed', '2027-01-06T00:00', 56)])))
})

test('without a known end, or with a limit of a month, there is no week to draw', () => {
  const limit = (minutes: number, resets_at: string | null) => account({ limits: [{ minutes, used: 1, cap: 80, resets_at }] })
  assert.equal(m.weekOf(limit(10_080, null)), null)
  assert.equal(m.weekOf(limit(43_200, at('2027-01-20T00:00'))), null)
  const d = m.draftOf(limit(43_200, null))
  m.setCap(d, -1, 70)
  assert.deepEqual(m.differences(d, limit(43_200, null), ZONE), ['30 天 40 → 70%'])
})

test('the colour of a limit follows its cap, or all of it without one', () => {
  const tone = (used: number, cap: number | null) => m.toneOf({ minutes: 300, used, cap, resets_at: null })
  assert.deepEqual([tone(39, 50), tone(40, 50), tone(50, 50)], ['', 'near', 'full'])
  assert.deepEqual([tone(79, null), tone(80, null), tone(100, null)], ['', 'near', 'full'])
  assert.equal(tone(0, 0), 'full')
})
