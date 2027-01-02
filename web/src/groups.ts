export const agentNames: Record<string, string> = { codex: 'Codex', claude: 'Claude Code', pi: 'Pi', opencode: 'OpenCode', shell: 'Shell' }
export const opencodePermissions = 'OpenCode 沿用主机的权限规则。网页仅处理原生审批请求，批准只对本次操作生效。'
export const piPermissions = 'Pi 按主机当前用户的权限执行命令和修改文件，默认不逐次请求审批。'

export type Options = { model?: string; effort?: string; permission?: string; sandbox?: string }
export interface Agent {
  id: string
  name: string
  version: string
  level: number
  available: boolean
  capabilities: string[]
  error?: string
}
export interface Approval {
  id: string
  title: string
  detail: string
  questions: { id: string; text: string; options: string[]; multi: boolean }[]
}
export interface Session {
  id: string
  title: string
  cwd: string
  agent: string
  mode: 'chat' | 'terminal'
  nativeId: string | null
  forkPending?: boolean
  copyingFrom?: string
  background?: number
  claudeFork?: [string, string]
  updatedAt: number
  archived: boolean
  pinned: boolean
  unread: boolean
  controller: string | null
  epoch: number
  revision?: number
  options: Options
  defaultModel?: string
  defaultEffort?: string
  activeModel?: string
  activeEffort?: string
  status: 'idle' | 'running' | 'approval' | 'question' | 'error' | 'interrupted' | 'ended'
  approvals: Approval[]
  queue: { id: string; text: string; attachments: string[] }[]
  usage?: {
    input: number
    output: number
    total: number
    context?: number
    speed?: number
    cumulative?: { input: number; output: number; total: number }
  }
  pid?: number
  features?: { models?: string[]; commands?: string[]; skills?: string[]; mcp?: string[] }
}
export interface Message {
  id: string
  role: 'user' | 'assistant' | 'reasoning' | 'tool' | 'system'
  text: string
  createdAt: number
  title?: string
  turnId?: string
  assistantTurn?: string
  supplement?: boolean
  attachments?: string[]
}
export interface History {
  nativeId: string
  agent: string
  title: string
  cwd: string
  updatedAt: number
  active: boolean
  sessionId?: string
  attachable?: boolean
}
export interface Settings {
  idleMinutes: number
  maxParallel: number
  codexHistory: boolean
  claudeHistory: boolean
  piHistory?: boolean
  opencodeHistory?: boolean
}
export interface HostInfo {
  platform: string
  arch: string
  version: string
  roots: string[]
  shell: boolean
  cpu: number
  memory: number
  memoryTotal: number
  diskFree: number
  uptime: number
  indexed?: number
  cacheBytes?: number
  diagnostics: string[]
}
