// The only programs that this plugin runs, each with a fixed list of arguments. What comes from outside is checked
// here, goes in as one argument of its own or through stdin, and never through a shell.

import type { Change, Who } from './protocol.ts'

export type Settings = { altctl: string; distribution: string }
export type Machine = { windows: boolean; home: string; systemRoot: string }
export type Call = { file: string; args: string[]; input?: string; env?: Record<string, string> }

export class Refused extends Error {}

const PLATFORMS = ['claude', 'codex', 'copilot', 'agy']
const DEFAULT_PATH = '~/.local/bin/altctl'

function checked(what: string, text: unknown, shape: RegExp): string {
  if (typeof text !== 'string' || !shape.test(text)) throw new Refused(`${what}: ${JSON.stringify(text)}`)
  return text
}

const platform = (text: unknown) => checked('agent', text, new RegExp(`^(${PLATFORMS.join('|')})$`))
// The id of an account is a file name of altctl, so it has no other characters. It never looks like an option.
const account = (text: unknown) => checked('account', text, /^[A-Za-z0-9_][A-Za-z0-9._-]{0,300}$/)
const revision = (text: unknown) => checked('revision', text, /^[0-9a-f]{16}$/)

/** Runs a program in Linux: here, or in WSL when this is Windows. `~/` is the home of the user there. */
function linux(machine: Machine, settings: Settings, path: string, args: string[], input?: string): Call {
  if (!machine.windows) {
    return { file: path.replace(/^~(?=\/)/, machine.home), args, input }
  }
  const distribution = settings.distribution.trim()
  const which = distribution ? ['--distribution', checked('distribution', distribution, /^[\w.][\w. -]*$/)] : []
  // No login shell runs, so nothing else knows the home: WSL starts there, and the path is relative to it.
  return {
    file: `${machine.systemRoot}\\System32\\wsl.exe`,
    args: [...which, '--cd', '~', '--exec', path.replace(/^~\//, './'), ...args],
    input,
    env: { WSL_UTF8: '1' }
  }
}

export function commands(machine: Machine, settings: Settings) {
  const path = checked('path of altctl', settings.altctl.trim() || DEFAULT_PATH, /^(~\/|\/)[^\0\r\n"]+$/)
  const altctl = (args: string[], input?: string) => linux(machine, settings, path, args, input)
  return {
    version: () => altctl(['--version']),
    status: () => altctl(['status', '--json']),
    set: (who: Who, change: Change, options: { once: boolean; dry: boolean; revision: string }) =>
      altctl(
        [
          'set',
          platform(who.platform),
          account(who.account),
          ...(options.once ? ['--until-reset'] : []),
          ...(options.dry ? ['--dry-run'] : []),
          '--revision',
          revision(options.revision)
        ],
        JSON.stringify(change)
      ),
    revert: (who: Who, seen: string) =>
      altctl(['revert', platform(who.platform), account(who.account), '--revision', revision(seen)]),
    undo: (seen: string) => altctl(['undo', '--revision', revision(seen)]),
    switch: (who: Who) => altctl(['switch', platform(who.platform), account(who.account)]),
    release: (key: string) => altctl(['release', platform(key)]),
    // Not `start`: a daemon from before an update runs, and the panel does not see it.
    start: () => linux(machine, settings, '/usr/bin/systemctl', ['--user', 'restart', 'altctl.service'])
  }
}

/** Only Orca's own program can show a panel. Its folder comes first on the PATH of a worker. */
export function showPanel(windows: boolean, own: string | undefined): Call {
  const usable = own && !/\.(cmd|bat)$/i.test(own)
  return { file: usable ? own : windows ? 'orca.exe' : 'orca', args: ['plugin', 'open', 'local.altctl', '--panel', 'altctl'] }
}
