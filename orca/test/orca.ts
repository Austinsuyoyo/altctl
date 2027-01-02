// A stand-in for Orca: the part of its worker API that the worker uses.

import type { OrcaWorkerApi } from 'orca/worker'
import activate, { deactivate } from '../src/worker.ts'

type Handler = (input: unknown) => unknown

export class FakeOrca {
  readonly bars: Record<string, unknown>[] = []
  readonly logs: string[] = []
  readonly commands = new Map<string, () => unknown>()
  private handlers = new Map<string, Handler>()
  private listeners: (() => void)[] = []

  private values: Record<string, string>

  constructor(values: Record<string, string>) {
    this.values = values
    const orca = {
      settings: { get: async () => this.values, onDidChange: (listener: () => void) => this.listeners.push(listener) },
      panels: { handle: (name: string, handler: Handler) => this.handlers.set(name, handler) },
      commands: { register: (name: string, handler: () => unknown) => this.commands.set(name, handler) },
      host: { call: async (_: string, item: Record<string, unknown>) => void this.bars.push(item) },
      log: (text: string) => this.logs.push(text)
    }
    activate(orca as unknown as OrcaWorkerApi)
  }

  set(values: Record<string, string>) {
    this.values = values
    this.listeners.forEach((listener) => listener())
  }

  /** As over the wire: only JSON comes through. */
  async request<T>(name: string, input?: unknown): Promise<T> {
    const handler = this.handlers.get(name)
    if (!handler) throw new Error(`unknown_method ${name}`)
    return JSON.parse(JSON.stringify((await handler(input)) ?? null)) as T
  }

  end() {
    deactivate()
  }
}
