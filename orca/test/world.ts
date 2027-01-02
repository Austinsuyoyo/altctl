// A made-up home with the real altctl in it, and a stand-in for Orca around the real worker. No account is real, and
// nothing listens where altctl would ask a provider.

import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Status } from '../src/protocol.ts'

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
/** `cargo build` makes it. */
export const ALTCTL = process.env.ALTCTL ?? join(ROOT, '../target/debug/altctl')
export const hasAltctl = existsSync(ALTCTL)

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR
const time = (at: number) => `${new Date(Math.round(at / MINUTE) * MINUTE).toISOString().slice(0, 16)}:00Z`

export type Made = { name: string; five?: number; week: number; days: number; ended?: boolean; unread?: boolean }

const CONFIG = `timezone = "Asia/Taipei"
[work]
days = ["mon", "tue", "wed", "thu", "fri"]
start = "09:00"
end = "18:00"
[default]
five_hour = 97
five_hour_work = 70
weekly = 50
steps = [{ from = "-1d", weekly = 90 }]
[[accounts]]
email = "ann@example.com"
weekly = 40
steps = [
  { from = "-5d", weekly = 55 }, # slowly
  { from = "-2d 18:00", five_hour_work = 97, weekly = 90 }, # most of it
]
[[accounts]]
email = "own@example.com"
fallback = true
weekly = 100
steps = []
`

export class World {
  readonly home = mkdtempSync(join(tmpdir(), 'altctl-panel-'))
  private daemon: ChildProcess | null = null

  constructor(accounts: Made[] = USUAL, config = CONFIG) {
    this.write('.config/altctl/config.toml', config)
    accounts.forEach((a, i) => {
      const login = { accessToken: 'at', refreshToken: 'rt', expiresAt: Date.now() + DAY, refreshTokenExpiresAt: Date.now() + (a.ended ? -DAY : 20 * DAY), accountUuid: a.name, organizationUuid: 'o' }
      const account = { accountUuid: a.name, emailAddress: `${a.name}@example.com`, organizationUuid: 'o' }
      if (i === 0) {
        this.write('.claude/.credentials.json', JSON.stringify({ claudeAiOauth: login }))
        this.write('.claude.json', JSON.stringify({ oauthAccount: account }))
      } else this.write(`.local/share/altctl/claude/${a.name}.o.json`, JSON.stringify({ login, account }))
    })
    this.readings('claude', Object.fromEntries(accounts.filter((a) => !a.unread).map((a) => [`${a.name}.o`, [[300, a.five ?? 0, 2 * HOUR], [10_080, a.week, a.days * DAY]]])))
  }

  write(file: string, text: string) {
    const path = join(this.home, file)
    mkdirSync(dirname(path), { recursive: true })
    writeFileSync(path, text)
  }

  read(file: string): string {
    return readFileSync(join(this.home, file), 'utf8')
  }

  get config() {
    return this.read('.config/altctl/config.toml')
  }

  /** Minutes, percent, and milliseconds until the reset. */
  readings(platform: string, all: Record<string, [number, number, number | null][]>) {
    const now = Date.now()
    const spans = (rows: [number, number, number | null][]) => rows.map(([minutes, used, left]) => ({ minutes, used, resets_at: left === null ? null : time(now + left) }))
    const notes = Object.entries(all).map(([id, rows]) => [id, { read_at: time(now), spans: spans(rows), retry_at: null }])
    this.write(`.local/state/altctl/${platform}/readings.json`, JSON.stringify(Object.fromEntries(notes)))
  }

  /** Two accounts of Codex, and Copilot CLI with a limit of a month. */
  more() {
    const codex = (name: string) => {
      const auth = { chatgpt_user_id: name, chatgpt_account_id: 'w' }
      const claims = Buffer.from(JSON.stringify({ email: `${name}@example.com`, exp: 4e9, 'https://api.openai.com/auth': auth })).toString('base64url')
      return { auth_mode: 'chatgpt', tokens: { id_token: `e30.${claims}.x`, access_token: `e30.${claims}.x`, refresh_token: 'r', account_id: 'w' } }
    }
    this.write('.codex/auth.json', JSON.stringify(codex('ann')))
    this.readings('codex', { 'ann.w': [[300, 22, 2 * HOUR], [10_080, 41, 3.2 * DAY]] })
    const user = { host: 'https://github.com', login: 'octocat' }
    this.write('.copilot/config.json', JSON.stringify({ authTokens: { 'https://github.com:octocat': { token: 'g' } }, loggedInUsers: [user], lastLoggedInUser: user }))
    this.readings('copilot', { octocat: [[43_200, 17, 20 * DAY]] })
    this.write('.config/altctl/config.toml', `${this.config}[[accounts]]\nplatform = "copilot"\nemail = "octocat"\nweekly = 80\nsteps = []\n`)
  }

  altctl(...args: string[]) {
    const env = { HOME: this.home, PATH: '/usr/bin:/bin', ALTCTL_TEST_API: 'http://127.0.0.1:1' }
    return spawnSync(ALTCTL, args, { env, encoding: 'utf8' })
  }

  status(): Status {
    return JSON.parse(this.altctl('status', '--json').stdout) as Status
  }

  /** Something that looks like `altctl run` and never changes an account: it only holds the lock. */
  async runs() {
    this.write('.local/state/altctl/run.lock', '')
    this.daemon = spawn('flock', [join(this.home, '.local/state/altctl/run.lock'), 'sleep', '600'], { stdio: 'ignore', detached: true })
    while (!this.status().run.alive) await new Promise((next) => setTimeout(next, 20))
  }

  stops() {
    if (this.daemon?.pid) process.kill(-this.daemon.pid)
    this.daemon = null
  }

  end() {
    this.stops()
    rmSync(this.home, { recursive: true, force: true })
  }
}

/** ann is in use, and bob comes next. */
export const USUAL: Made[] = [
  { name: 'ann', five: 31, week: 52, days: 2.1 },
  { name: 'bob', five: 8, week: 11, days: 5.9 },
  { name: 'own', five: 12, week: 38, days: 3 },
  { name: 'cat', week: 2, days: 6.8 }
]
