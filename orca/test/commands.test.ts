import assert from 'node:assert/strict'
import { test } from 'node:test'
import { commands, Refused, showPanel, type Machine } from '../src/commands.ts'

const windows: Machine = { windows: true, home: 'C:\\Users\\me', systemRoot: 'C:\\Windows' }
const linux: Machine = { windows: false, home: '/home/me', systemRoot: '' }
const none = { altctl: '', distribution: '' }
const who = { platform: 'claude', account: 'ann.o' }
const seen = '0123456789abcdef'

test('runs altctl itself on Linux, and in WSL on Windows', () => {
  assert.deepEqual(commands(linux, none).status(), { file: '/home/me/.local/bin/altctl', args: ['status', '--json'], input: undefined })
  const wsl = ['--cd', '~', '--exec', './.local/bin/altctl', 'status', '--json']
  assert.deepEqual(commands(windows, none).status(), { file: 'C:\\Windows\\System32\\wsl.exe', args: wsl, input: undefined, env: { WSL_UTF8: '1' } })
  const other = commands(windows, { altctl: '/opt/my tools/altctl', distribution: 'Ubuntu 24.04' }).release('codex')
  assert.deepEqual(other.args, ['--distribution', 'Ubuntu 24.04', '--cd', '~', '--exec', '/opt/my tools/altctl', 'release', 'codex'])
  assert.deepEqual(commands(windows, none).start().args.slice(3), ['/usr/bin/systemctl', '--user', 'restart', 'altctl.service'])
})

test('a change goes through stdin and is never an argument', () => {
  const change = { weekly: 80, steps: [{ from: '$(touch /tmp/x); "', weekly: 1 }] }
  const call = commands(windows, none).set(who, change, { once: true, dry: true, revision: seen })
  assert.deepEqual(call.args.slice(4), ['set', 'claude', 'ann.o', '--until-reset', '--dry-run', '--revision', seen])
  assert.equal(call.input, JSON.stringify(change))
})

test('refuses everything that is not what it should be', () => {
  const all = commands(linux, none)
  for (const account of ['', '-x', '--help', 'a b', 'a;b', '$(x)', '../x/y', 'a\nb', 'a"b', undefined, 7, ['ann']]) {
    assert.throws(() => all.switch({ platform: 'claude', account: account as string }), Refused, String(account))
  }
  for (const platform of ['', 'other', 'claude codex', '--x', 'claude\n']) assert.throws(() => all.release(platform), Refused, platform)
  for (const revision of ['', '--dry-run', 'xyz', `${seen}0`]) assert.throws(() => all.undo(revision), Refused, revision)
  for (const altctl of ['altctl', './altctl', '--exec', '~', '/a\nb', 'C:\\altctl', '/a"b']) assert.throws(() => commands(linux, { altctl, distribution: '' }), Refused, altctl)
  for (const distribution of ['-d', '--exec', 'a;b', 'a"b', '$x']) assert.throws(() => commands(windows, { altctl: '', distribution }).status(), Refused, distribution)
})

test('the panel is shown by the program of Orca, and never through a script', () => {
  const args = ['plugin', 'open', 'local.altctl', '--panel', 'altctl']
  assert.deepEqual(showPanel(false, '/opt/orca'), { file: '/opt/orca', args })
  assert.deepEqual(showPanel(true, 'C:\\orca\\orca.cmd'), { file: 'orca.exe', args })
  assert.deepEqual(showPanel(true, undefined), { file: 'orca.exe', args })
})
