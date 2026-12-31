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
  tray: boolean
  since: number
  retryAt: number
}

export interface Pairing { url: string, verify: string }

interface Desktop {
  platform: string
  snapshot(): Promise<State>
  onChange(callback: (state: State) => void): () => void
  preview(text: string): Promise<Pairing | null>
  folders(): Promise<string[]>
  connect(options: Access & { name: string, command: string }): Promise<boolean>
  configure(options: Access): Promise<boolean>
  start(): Promise<boolean>
  stop(): Promise<boolean>
  refresh(): Promise<boolean>
  openWorkbench(): Promise<boolean>
  copyFingerprint(): Promise<boolean>
  quit(): void
}

declare global {
  interface Window { desktop: Desktop }
}

export const desktop = window.desktop
