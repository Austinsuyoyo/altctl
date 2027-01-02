// The page in a real browser without a window, with the real worker and the real altctl behind it. Only Orca itself is
// a stand-in: it gives the page its `orca` and its colours. `node test/page.ts` serves it for a browser of your own.

import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { createServer, type Server } from 'node:http'
import { stripTypeScriptTypes } from 'node:module'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { join, normalize } from 'node:path'
import { FakeOrca } from './orca.ts'
import { ALTCTL, ROOT, World } from './world.ts'

const COLOURS = {
  light: {
    background: '#ffffff', foreground: '#0a0a0a', card: '#ffffff', 'card-foreground': '#0a0a0a', primary: '#171717', 'primary-foreground': '#fafafa',
    secondary: '#f5f5f5', 'secondary-foreground': '#171717', 'muted-foreground': '#737373', accent: '#f5f5f5', 'accent-foreground': '#171717',
    destructive: '#e40014', border: '#e5e5e5', input: '#e5e5e5', ring: '#a1a1a1'
  },
  dark: {
    background: '#0a0a0a', foreground: '#fafafa', card: '#171717', 'card-foreground': '#fafafa', primary: '#e5e5e5', 'primary-foreground': '#171717',
    secondary: '#262626', 'secondary-foreground': '#fafafa', 'muted-foreground': '#a1a1a1', accent: '#404040', 'accent-foreground': '#fafafa',
    destructive: '#ff6568', border: '#2e2e2e', input: '#3a3a3a', ring: '#737373'
  }
}

function shell(theme: 'light' | 'dark'): string {
  const css = Object.entries(COLOURS[theme])
    .map(([name, value]) => `--orca-${name}:${value}`)
    .join(';')
  return `<style>:root{${css}}</style><script>
document.documentElement.classList.add('${theme}')
window.opened = []
window.orca = {
  plugin: { request: async (name, input) => {
    const answer = await fetch('/request', { method: 'POST', body: JSON.stringify({ name, input }) })
    if (!answer.ok) throw new Error(await answer.text())
    return answer.json()
  } },
  shell: { openExternal: async (url) => { window.opened.push(url); return { opened: true } } }
}
</script>`
}

/** What the page asked for, and a place to answer in the name of the worker. */
export class Host {
  readonly asked: { name: string; input: unknown }[] = []
  readonly orca: FakeOrca
  url = ''
  /** Milliseconds between two questions of the page. */
  refresh = 1000
  /** Instead of the worker. */
  answers: Record<string, (input: never) => unknown> = {}
  readonly world: World
  private server: Server

  constructor(world: World) {
    this.world = world
    process.env.HOME = world.home
    this.orca = new FakeOrca({ altctl: ALTCTL, distribution: '' })
    // Never the real one of this computer.
    this.answers.start = async () => {
      await world.runs()
      return { ok: true, value: null }
    }
    this.server = createServer((request, response) => {
      const { pathname, searchParams } = new URL(request.url!, 'http://x')
      if (pathname === '/request') {
        let text = ''
        request.on('data', (chunk) => (text += chunk))
        request.on('end', async () => {
          try {
            const { name, input } = JSON.parse(text)
            this.asked.push({ name, input })
            const answer = this.answers[name]
            response.end(JSON.stringify((answer ? await answer(input as never) : await this.orca.request(name, input)) ?? null))
          } catch (error) {
            response.writeHead(500).end((error as Error).message)
          }
        })
        return
      }
      const file = normalize(join(ROOT, pathname))
      if (!file.startsWith(ROOT) || !existsSync(file)) return void response.writeHead(404).end()
      const source = readFileSync(file, 'utf8')
      if (file.endsWith('.ts')) {
        response.writeHead(200, { 'content-type': 'text/javascript' }).end(stripTypeScriptTypes(source.replace('REFRESH = 10_000', `REFRESH = ${this.refresh}`)))
      } else {
        const theme = searchParams.get('theme') === 'dark' ? 'dark' : 'light'
        response.writeHead(200, { 'content-type': 'text/html' }).end(source.replace('<head>', `<head>${shell(theme)}`))
      }
    })
  }

  async listen(port = 0) {
    await new Promise<void>((done) => this.server.listen(port, '127.0.0.1', done))
    this.url = `http://127.0.0.1:${(this.server.address() as AddressInfo).port}/panel.html`
    return this
  }

  names = () => this.asked.map((a) => a.name)

  end() {
    this.orca.end()
    this.server.closeAllConnections()
    this.server.close()
    this.world.end()
  }
}

const BROWSERS = [process.env.CHROME, '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser']
export const CHROME = BROWSERS.find((path) => path && existsSync(path))

type Waiting = { done: (value: never) => void; fail: (error: Error) => void }

/** Chrome over its own protocol: no package is needed for so little. */
export class Browser {
  readonly errors: string[] = []
  private next = 1
  private waiting = new Map<number, Waiting>()
  private session = ''
  private process: ChildProcess
  private folder: string
  private socket: WebSocket

  private constructor(process: ChildProcess, folder: string, socket: WebSocket) {
    this.process = process
    this.folder = folder
    this.socket = socket
    socket.addEventListener('message', ({ data }) => {
      const { id, result, error, method, params } = JSON.parse(data as string)
      if (method === 'Runtime.exceptionThrown') this.errors.push(params.exceptionDetails.exception?.description ?? params.exceptionDetails.text)
      const waits = this.waiting.get(id)
      this.waiting.delete(id)
      if (error) waits?.fail(new Error(error.message))
      else waits?.done(result as never)
    })
  }

  static async start(): Promise<Browser> {
    const folder = mkdtempSync(join(tmpdir(), 'altctl-chrome-'))
    const args = ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${folder}`, '--no-first-run', '--no-sandbox', '--disable-gpu', '--disable-dev-shm-usage', 'about:blank']
    const child = spawn(CHROME!, args, { stdio: ['ignore', 'ignore', 'pipe'] })
    const url = await new Promise<string>((done, fail) => {
      let text = ''
      child.stderr!.on('data', (chunk) => {
        text += chunk
        const found = /DevTools listening on (\S+)/.exec(text)?.[1]
        if (found) done(found)
      })
      child.on('exit', () => fail(new Error(text)))
    })
    const socket = new WebSocket(url)
    await new Promise((done) => socket.addEventListener('open', done, { once: true }))
    return new Browser(child, folder, socket)
  }

  call<T = never>(method: string, params: object = {}): Promise<T> {
    const id = this.next++
    this.socket.send(JSON.stringify({ id, method, params, ...(this.session && { sessionId: this.session }) }))
    return new Promise((done, fail) => this.waiting.set(id, { done: done as never, fail }))
  }

  async open(url: string, width = 354, height = 700) {
    this.session = ''
    const { targetId } = await this.call<{ targetId: string }>('Target.createTarget', { url: 'about:blank' })
    this.session = (await this.call<{ sessionId: string }>('Target.attachToTarget', { targetId, flatten: true })).sessionId
    await this.call('Runtime.enable')
    await this.call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 2, mobile: false })
    await this.call('Page.navigate', { url })
    await this.until(`document.querySelector('#body')?.childElementCount > 0`)
  }

  async run<T>(expression: string): Promise<T> {
    type Answer = { result: { value: T }; exceptionDetails?: { exception?: { description?: string } } }
    const { result, exceptionDetails } = await this.call<Answer>('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })
    if (exceptionDetails) throw new Error(`${expression}: ${exceptionDetails.exception?.description}`)
    return result.value
  }

  async until(expression: string, what = expression) {
    const end = Date.now() + 8000
    while (!(await this.run<boolean>(`!!(${expression})`))) {
      if (Date.now() > end) throw new Error(`waited for ${what}: ${await this.run('document.body?.innerText')} ${this.errors.join()}`)
      await new Promise((next) => setTimeout(next, 20))
    }
  }

  text = (selector = 'body') => this.run<string>(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ''`)
  value = (selector: string) => this.run<string>(`document.querySelector(${JSON.stringify(selector)}).value`)
  see = (words: string) => this.until(`document.body.innerText.includes(${JSON.stringify(words)})`, words)

  /** The middle of an element, after it came into view. */
  async at(selector: string): Promise<[number, number]> {
    const element = `document.querySelector(${JSON.stringify(selector)})`
    await this.until(element)
    return this.run(`(() => { const e = ${element}; e.scrollIntoView({ block: 'nearest' }); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2] })()`)
  }

  mouse(type: 'Pressed' | 'Moved' | 'Released', [x, y]: [number, number], clickCount = 1) {
    return this.call('Input.dispatchMouseEvent', { type: `mouse${type}`, x, y, button: 'left', buttons: type === 'Released' ? 0 : 1, clickCount })
  }

  async click(selector: string, times = 1) {
    const at = await this.at(selector)
    for (let n = 1; n <= times; n++) {
      await this.mouse('Pressed', at, n)
      await this.mouse('Released', at, n)
    }
    return at
  }

  /** From the middle of an element, or from a place, by so many pixels. */
  async drag(from: string | [number, number], x: number, y: number) {
    const at = typeof from === 'string' ? await this.at(from) : from
    await this.mouse('Pressed', at)
    for (let n = 1; n <= 5; n++) await this.mouse('Moved', [at[0] + (x * n) / 5, at[1] + (y * n) / 5])
    await this.mouse('Released', [at[0] + x, at[1] + y])
  }

  type = (text: string) => this.call('Input.insertText', { text })

  async key(key: 'Enter' | 'Escape' | 'Tab' | 'ArrowUp' | 'ArrowDown' | 'Backspace' | ' ') {
    const code = { Enter: 13, Escape: 27, Tab: 9, ArrowUp: 38, ArrowDown: 40, Backspace: 8, ' ': 32 }[key]
    const text = key === 'Enter' ? '\r' : key === ' ' ? ' ' : undefined
    await this.call('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', key, windowsVirtualKeyCode: code, text })
    await this.call('Input.dispatchKeyEvent', { type: 'keyUp', key, windowsVirtualKeyCode: code })
  }

  async end() {
    const gone = new Promise((done) => this.process.once('exit', done))
    this.session = ''
    await this.call('Browser.close')
    await gone
    this.socket.close()
    // Its helpers can write a moment longer than it lives.
    rmSync(this.folder, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 })
  }
}

if (process.argv[1] === import.meta.filename) {
  const world = new World()
  world.more()
  await world.runs()
  const host = await new Host(world).listen(Number(process.argv[2] ?? 0))
  console.log(`${host.url}\n${host.url}?theme=dark`)
  for (const signal of ['SIGINT', 'SIGTERM'] as const) process.on(signal, () => (host.end(), process.exit()))
}
