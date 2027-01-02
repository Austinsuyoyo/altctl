// The item in the status bar: the account that Claude Code uses, and how near its caps are.

import { toneOf } from './model.ts'
import type { Answer, Status } from './protocol.ts'

export type Bar = { text: string; tone: 'neutral' | 'warning' | 'danger'; tooltip: string }

const length = (minutes: number) => (minutes % 1440 ? `${Math.round(minutes / 60)}h` : `${minutes / 1440}d`)

export function bar(answer: Answer<Status>): Bar {
  if (!answer.ok) {
    const text = { missing: '找不到 altctl', old: 'altctl 太舊' }[answer.error.code as string] ?? 'altctl 出錯'
    return { text, tone: 'warning', tooltip: answer.error.message.slice(0, 250) }
  }
  const { platforms, run } = answer.value
  const platform = platforms.find((p) => p.key === 'claude')
  const account = platform?.accounts.find((a) => a.active)
  if (!run.alive) return { text: 'altctl 沒在跑', tone: 'warning', tooltip: '帳號不會自動換' }
  if (!platform || !account) return { text: 'altctl', tone: 'neutral', tooltip: 'altctl' }
  const name = account.name.length > 20 ? `${account.name.slice(0, 19)}…` : account.name
  const tooltip = `${platform.program} · ${account.email}`.slice(0, 250)
  if (account.block?.why === 'login-needed') return { text: `${name} 登入過期`, tone: 'danger', tooltip }
  const limits = account.limits.map((l) => `${length(l.minutes)} ${Math.round(l.used)}${l.cap === null ? '' : `/${Math.round(l.cap)}`}%`)
  const tones = account.limits.map(toneOf)
  const tone = tones.includes('full') ? 'danger' : tones.includes('near') ? 'warning' : 'neutral'
  // Without a cap beside it the number does not say that this is the end.
  const ended = account.limits.some((l) => l.cap === null && toneOf(l) === 'full') ? ['用完'] : []
  return { text: [name, ...limits, ...ended].join(' ').slice(0, 64), tone, tooltip }
}
