// What `altctl status --json` says, and what the panel and the worker say to each other.

export type Time = string
export type Caps = { five_hour: number; five_hour_work: number; weekly: number }
export type CapKey = keyof Caps
/** `at`: when it starts in this week. Null: not in this week, or nobody knows when the week ends. */
export type Step = { from: string; at: Time | null } & { [K in CapKey]: number | null }
/** The caps from the weekly reset on, and the steps after it. */
export type Rules = { caps: Caps; steps: Step[] }
export type Limit = { minutes: number; used: number; cap: number | null; resets_at: Time | null }

export type Account = {
  id: string
  email: string
  name: string
  active: boolean
  role: 'usual' | 'fallback' | 'manual'
  usable: boolean
  block: { why: 'manual' | 'login-needed' | 'no-reading' | 'stale-reading' | 'cap'; minutes?: number } | null
  read_at: Time | null
  limits: Limit[]
  caps: Caps | null
  configured: (Rules & { own: boolean; own_steps: boolean }) | null
  temporary: (Rules & { ends_at: Time }) | null
  temporary_until: Time | null
  login_ends_at: Time | null
}

export type Choice = { account: string | null; why: string }

export type Platform = {
  key: string
  program: string
  rules: boolean
  follows: boolean | null
  active: string | null
  held: string | null
  decision: Choice
  next: Choice
  left_behind: boolean
  alert: string | null
  problems: string[]
  accounts: Account[]
}

export type Status = {
  schema: number
  altctl: string
  now: Time
  timezone: string
  work: { days: string[]; start: string; end: string }
  revision: string
  run: { alive: boolean; last_round: Time | null }
  platforms: Platform[]
}

export type Change = Partial<Caps> & {
  steps?: ({ from: string } & Partial<Caps>)[]
  auto?: boolean
  fallback?: boolean
}

/** What `altctl set`, `revert` and `undo` answer. */
export type Result = { saved: boolean; changed: boolean; revision: string; platform: Platform }

/** `missing`: there is no altctl. `old`: it is there, and cannot do this. */
export type Trouble = { code: 'missing' | 'old' | 'conflict' | 'unknown-reset' | 'failed'; message: string }
export type Answer<T> = { ok: true; value: T } | { ok: false; error: Trouble }

export type Who = { platform: string; account: string }
export type Wish = Who & { change: Change; once: boolean; revision: string }

export const NEEDED = '0.17.0'
export const SCHEMA = 1

declare module 'orca' {
  interface PluginRequests {
    status: { output: Answer<Status> }
    /** What would follow. Writes nothing. */
    preview: { input: Wish; output: Answer<Result> }
    save: { input: Wish; output: Answer<Result> }
    revert: { input: Who & { revision: string }; output: Answer<Result> }
    undo: { input: { revision: string }; output: Answer<Result> }
    switch: { input: Who; output: Answer<null> }
    release: { input: { platform: string }; output: Answer<null> }
    start: { output: Answer<null> }
    /** The page goes away whenever it is hidden, so the worker keeps what is not saved. */
    'drafts.get': { output: string | null }
    'drafts.put': { input: string; output: null }
  }
}
