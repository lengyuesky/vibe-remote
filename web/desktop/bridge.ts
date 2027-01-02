export interface Access {
  roots: string[]
  shell: boolean
}

interface Config extends Access {
  name: string
  url: string
  fingerprint: string
  programs: string[]
}

export const phases = {
  loading: '正在读取', unpaired: '等待配对', idle: '未连接', starting: '正在连接',
  online: '已连接', retrying: '正在重连', stopping: '正在断开', busy: '其他接入端运行中', failed: '读取失败',
}

export interface State {
  phase: keyof typeof phases
  config: Config | null
  version: string
  hostname: string
  tools: { name: string, path: string }[]
  history: { text: string, time: number, kind: 'info' | 'success' | 'warning' | 'error' }[]
  error: string
  working: boolean
  activeTasks: boolean
  idleChats: number
  activityReason: string
  tray: boolean
  since: number
  retryAt: number
  update: {
    auto: boolean
    checking: boolean
    installing: boolean
    ready: boolean
    pending: boolean
    version: string
    error: string
    checkedAt: number
  }
}

export interface Pairing { url: string, verify: string }

declare global {
  interface Window {
    ipc: { postMessage(message: string): void }
    __vibeChange?: (state: State) => void
    __vibeReply(id: number, result: unknown, error?: string): void
  }
}

let nextId = 0
const pending = new Map<number, (result: unknown, error?: string) => void>()
window.__vibeReply = (id, result, error) => {
  const reply = pending.get(id)
  pending.delete(id)
  reply?.(result, error)
}

function invoke<T = boolean>(method: string, payload: unknown = null) {
  return new Promise<T>((resolve, reject) => {
    const id = ++nextId
    pending.set(id, (result, error) => error ? reject(new Error(error)) : resolve(result as T))
    try {
      window.ipc.postMessage(JSON.stringify({ id, method, payload }))
    } catch (error) {
      pending.delete(id)
      reject(error)
    }
  })
}

export const desktop = {
  snapshot: () => invoke<State>('snapshot'),
  onChange(callback: (state: State) => void) {
    window.__vibeChange = callback
    return () => { delete window.__vibeChange }
  },
  preview: (text: string) => invoke<Pairing | null>('preview', text),
  folders: () => invoke<string[]>('folders'),
  connect: (options: Access & { name: string, command: string }) => invoke('connect', options),
  configure: (options: Access) => invoke('configure', options),
  start: () => invoke('start'),
  stop: () => invoke('stop'),
  refresh: () => invoke('refresh'),
  openWorkbench: () => invoke('open-workbench'),
  checkUpdate: () => invoke('check-update'),
  installUpdate: () => invoke('install-update'),
  autoUpdate: (enabled: boolean) => invoke('auto-update', enabled),
  editing: (active: boolean) => invoke('editing', active),
  quit: () => window.ipc.postMessage(JSON.stringify({ id: 0, method: 'quit', payload: null })),
}
