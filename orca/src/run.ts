// Runs one program to its end, or to the end of its time.

import { spawn } from 'node:child_process'
import type { Call } from './commands.ts'

export type Ended = { code: number | null; out: string; err: string; missing: boolean; late: boolean }

const MOST = 1 << 20

export function run(call: Call, seconds: number): Promise<Ended> {
  return new Promise((resolve) => {
    const child = spawn(call.file, call.args, {
      shell: false,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...process.env, ...call.env }
    })
    const ended: Ended = { code: null, out: '', err: '', missing: false, late: false }
    const timer = setTimeout(() => {
      ended.late = true
      child.kill()
      // It may not listen, or a child of its own may hold the pipes.
      setTimeout(() => done(null), 1000)
    }, seconds * 1000)
    function done(code: number | null) {
      clearTimeout(timer)
      // Somebody else may still hold the other ends.
      child.stdout.destroy()
      child.stderr.destroy()
      resolve({ ...ended, code })
    }
    for (const [stream, name] of [[child.stdout, 'out'], [child.stderr, 'err']] as const) {
      stream.setEncoding('utf8')
      stream.on('data', (text: string) => {
        if (ended[name].length + text.length > MOST) child.kill()
        else ended[name] += text
      })
    }
    child.on('error', (error: NodeJS.ErrnoException) => {
      ended.missing = error.code === 'ENOENT'
      ended.err ||= error.message
      done(null)
    })
    child.on('close', done)
    // A program that ends before it reads closes this.
    child.stdin.on('error', () => {})
    child.stdin.end(call.input ?? '')
  })
}
