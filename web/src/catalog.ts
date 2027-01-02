import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { cache, cached, onEvent, rpc, state } from './bridge'
import type { Agent, Message, Session } from './groups'
import type { Project } from './workspace/types'
import { controls, errorText, report } from './ui'

interface Machine {
  agents: Agent[]
  sessions: Session[]
  projects: Project[]
  updatedAt: number
  error: string
  loading: boolean
  generation: number
  removedIds: Set<string>
}
export const machines = reactive<Record<string, Machine>>({})
export const hosts = computed(() => state.hosts.filter(h => !h.pending))
export const activeHosts = computed(() => hosts.value.filter(h => h.ready && state.connected))
export const requests = computed(() => state.browsers.filter(b => b.status === 'pending' && !b.admin))
export const pendingHosts = computed(() => state.hosts.filter(h => h.pending))
export function host(id: string) { return hosts.value.find(h => h.id === id) }
export function online(id: string) { return !!host(id)?.ready && state.connected }
export function session(hostId: string, id: string) { return machines[hostId]?.sessions.find(s => s.id === id) }
export function byRecent(a: Session, b: Session) { return b.updatedAt - a.updatedAt }
export const activity = computed(() => hosts.value.flatMap(h =>
  (machines[h.id]?.sessions || []).filter(s => !s.archived || s.approvals?.length).map(s => ({ host: h, session: s })),
).sort((a, b) => priority(a.session) - priority(b.session) || byRecent(a.session, b.session)))
function priority(s: Session) {
  if (s.approvals?.length) return 0
  if (s.status === 'error' && s.unread) return 1
  if (s.unread) return 2
  if (s.status === 'running') return 3
  return 4
}
export const unread = computed(() => activity.value.filter(({ session: s }) => s.approvals?.length || s.unread).length)
const timers = new Map<string, number>()
const projectReads = new Map<string, number>()
export function storeLater(key: string, value: () => unknown, delay = 500) {
  if (timers.has(key)) return
  timers.set(key, window.setTimeout(() => {
    timers.delete(key)
    if (state.phase === 'ready') cache(key, value()).catch(report)
  }, delay))
}
function saveMachine(id: string) {
  storeLater('catalog/' + id, () => {
    const m = machines[id]
    return m ? { projects: m.projects, sessions: m.sessions, agents: m.agents, updatedAt: m.updatedAt } : null
  })
}
async function loadMachine(id: string) {
  const existing = machines[id]
  if (existing) return
  machines[id] = {
    agents: [], sessions: [], projects: [], updatedAt: 0, error: '', loading: false,
    generation: 0, removedIds: new Set(),
  }
  const m = machines[id]
  const local = await cached<Machine>('catalog/' + id).catch(() => null)
  if (local && machines[id] === m && !m.updatedAt && !m.generation && !m.removedIds.size) Object.assign(m, local)
}
// 接管改变 epoch，同一控制者处理审批、更新队列等操作则递增 revision。
function newer(incoming: Session, current: Session) {
  if (incoming.epoch !== current.epoch) return incoming.epoch > current.epoch
  if (incoming.revision != null && current.revision != null) return incoming.revision > current.revision
  return incoming.updatedAt >= current.updatedAt
}
export function upsert(id: string, s: Session) {
  const m = machines[id]
  if (!m || !s?.id || m.removedIds.has(s.id)) return
  const index = m.sessions.findIndex(item => item.id === s.id)
  if (index < 0) m.sessions.unshift(s)
  else if (newer(s, m.sessions[index])) m.sessions[index] = s
  else return
  m.updatedAt = Date.now()
  saveMachine(id)
}
export async function loadProjects(id: string) {
  const generation = (projectReads.get(id) || 0) + 1
  projectReads.set(id, generation)
  const machine = machines[id]
  const projects = await rpc<Project[]>(id, 'project.list')
  if (machine && machines[id] === machine && projectReads.get(id) === generation) {
    machine.projects = projects
    saveMachine(id)
  }
  return projects
}
export async function syncMachine(id: string, refresh = false) {
  await loadMachine(id)
  const m = machines[id]
  if (!m || !online(id)) return
  m.loading = true
  m.error = ''
  const generation = ++m.generation
  const initial = new Set(m.sessions)
  const results = await Promise.allSettled([
    rpc<Session[]>(id, 'session.list').then(sessions => {
      if (generation !== m.generation) return
      const entries = new Map(sessions.filter(s => !m.removedIds.has(s.id)).map(s => [s.id, s]))
      for (const current of m.sessions) {
        const entry = entries.get(current.id)
        if (entry ? !newer(entry, current) : !initial.has(current)) entries.set(current.id, current)
      }
      m.sessions = [...entries.values()]
    }),
    rpc<Agent[]>(id, 'agent.list', { refresh }).then(agents => {
      if (generation === m.generation) m.agents = agents
    }),
    loadProjects(id),
  ])
  if (generation !== m.generation || m !== machines[id]) return
  m.loading = false
  m.error = results.flatMap(r => r.status === 'rejected' ? [errorText(r.reason)] : []).join(' · ')
  if (!m.error) m.updatedAt = Date.now()
  saveMachine(id)
}
export async function updateSession(hostId: string, s: Session, method: string, params: Record<string, unknown> = {}) {
  if (!online(hostId)) throw new Error('主机离线，连接恢复后可继续操作')
  if (method !== 'take' && method !== 'read' && !controls(s)) throw new Error('请先接管会话')
  const result = await rpc<Session>(hostId, 'session.' + method, { id: s.id, epoch: s.epoch, ...params })
  upsert(hostId, result)
  return result
}
export const removed = ref<{ hostId: string; id: string }>()
export function useCatalog() {
  watch(() => hosts.value.map(h => h.id), ids => {
    for (const id of ids) loadMachine(id)
    for (const id of Object.keys(machines)) {
      if (!ids.includes(id)) {
        delete machines[id]
        projectReads.delete(id)
        cache('catalog/' + id, null).catch(report)
      }
    }
  }, { immediate: true })
  watch(() => activeHosts.value.map(h => h.id), (ids, old = []) => {
    for (const id of ids) if (!old.includes(id)) syncMachine(id).catch(report)
  }, { immediate: true })
  const unsubscribe = onEvent((hostId, e) => {
    if (e.type === 'projects' && online(hostId)) loadProjects(hostId).catch(report)
    if (e.type === 'session') upsert(hostId, e.session)
    if (e.type === 'removed' && machines[hostId]) {
      const m = machines[hostId]
      m.removedIds.add(e.id)
      m.sessions = m.sessions.filter(s => s.id !== e.id)
      removed.value = { hostId, id: e.id }
      for (const k of ['trace/', 'draft/']) cache(k + hostId + '/' + e.id, null).catch(report)
      saveMachine(hostId)
    }
  })
  onUnmounted(() => {
    unsubscribe()
    for (const id of Object.keys(machines)) delete machines[id]
    for (const timer of timers.values()) clearTimeout(timer)
    timers.clear()
    projectReads.clear()
  })
}

interface Trace {
  messages: Message[]
  turns?: number
  assistantTurns?: number
  totalTurns?: number
  partialTurns?: boolean
}
function countTurns(list: Message[]) {
  let turns = 0
  let replies = 0
  const seen = new Set<string>()
  let fallback: 'none' | 'explicit' | 'reasoning' | 'assistant' | 'tool' = 'none'
  for (const m of list) {
    if (m.role === 'user') {
      if (!m.supplement) {
        turns++
        fallback = 'none'
      }
      continue
    }
    if (m.role !== 'assistant' && m.role !== 'reasoning' && m.role !== 'tool') continue
    if (m.assistantTurn) {
      if (!seen.has(m.assistantTurn)) {
        seen.add(m.assistantTurn)
        replies++
      }
      fallback = 'explicit'
      continue
    }
    if (m.role === 'reasoning') {
      if (fallback !== 'reasoning') {
        replies++
        fallback = 'reasoning'
      }
    } else if (m.role === 'assistant') {
      if (fallback !== 'reasoning') replies++
      fallback = 'assistant'
    } else if (m.role === 'tool') {
      if (fallback === 'none') {
        replies++
        fallback = 'tool'
      } else if (fallback !== 'explicit') {
        fallback = 'tool'
      }
    }
  }
  return { turns, replies }
}
interface Snapshot extends Trace {
  session: Session
  terminal: string
  seq: number
}
interface Delta {
  id: string
  seq: number
  type: 'message' | 'terminal'
  message: Message
  data: string
}

// 快照加载期间缓存增量，先应用快照再按序补齐，避免重连时重复输出。
export function useTrace(hostId: string, id: string) {
  const key = 'trace/' + hostId + '/' + id
  const messages = ref<Message[]>([])
  const baseTurns = ref(0)
  const baseReplies = ref(0)
  const visibleCounts = computed(() => countTurns(messages.value))
  const turns = computed(() => baseTurns.value + visibleCounts.value.turns)
  const assistantTurns = computed(() => baseReplies.value + visibleCounts.value.replies)
  const totalTurns = computed(() => turns.value + assistantTurns.value)
  const partialTurns = ref(false)
  function restore(trace: Trace) {
    messages.value = trace.messages
    const visible = countTurns(trace.messages)
    const fullTurns = trace.turns ?? visible.turns
    const legacyReplies = trace.totalTurns != null ? Math.max(0, trace.totalTurns - fullTurns) : 0
    const fullReplies = trace.assistantTurns != null
      ? trace.assistantTurns
      : Math.max(visible.replies, legacyReplies)
    baseTurns.value = Math.max(0, fullTurns - visible.turns)
    baseReplies.value = Math.max(0, fullReplies - visible.replies)
    // 旧接入端不返回 assistantTurns；尾部快照和离线缓存不保证包含全部回复。
    partialTurns.value = trace.assistantTurns == null || !!trace.partialTurns
  }
  const terminal = ref('')
  const terminalOffset = ref(0)
  const reset = ref(0)
  const lastSync = ref(0)
  const loading = ref(false)
  const error = ref('')
  const sequence = ref(-1)
  let disposed = false
  let pending: Delta[] = []
  let retryTimer: number | undefined
  let repeat = false
  function persist() {
    storeLater(key, () => session(hostId, id) ? {
      messages: messages.value.slice(-160), turns: turns.value, assistantTurns: assistantTurns.value,
      totalTurns: totalTurns.value, partialTurns: partialTurns.value, lastSync: lastSync.value,
    } : null)
  }
  function apply(e: Delta) {
    if (e.seq <= sequence.value) return
    if (e.seq > sequence.value + 1) { buffer(e); scheduleSync(); return }
    if (e.type === 'message') {
      const idx = messages.value.findIndex(m => m.id === e.message.id)
      if (idx < 0) messages.value.push(e.message)
      else messages.value[idx] = e.message
      persist()
    } else {
      const text = terminal.value + e.data
      const clipped = Math.max(0, text.length - 512 * 1024)
      terminalOffset.value += clipped
      terminal.value = text.slice(clipped)
    }
    lastSync.value = Date.now()
    sequence.value = e.seq
  }
  function buffer(e: Delta) {
    if (pending.length < 2000) pending.push(e)
    else repeat = true
  }
  function scheduleSync() {
    if (disposed || retryTimer !== undefined || !online(hostId)) return
    retryTimer = window.setTimeout(() => { retryTimer = undefined; sync() }, 350)
  }
  async function sync() {
    if (disposed || !online(hostId)) return
    if (loading.value) { repeat = true; return }
    clearTimeout(retryTimer)
    retryTimer = undefined
    loading.value = true
    repeat = false
    error.value = ''
    try {
      const snapshot = await rpc<Snapshot>(hostId, 'session.get', { id })
      if (disposed) return
      restore(snapshot)
      terminal.value = snapshot.terminal || ''
      terminalOffset.value = 0
      reset.value++
      sequence.value = snapshot.seq
      lastSync.value = Date.now()
      upsert(hostId, snapshot.session)
      const buffered = pending.sort((a, b) => a.seq - b.seq)
      pending = []
      for (const e of buffered) apply(e)
      persist()
    } catch (reason) { error.value = errorText(reason) }
    finally {
      loading.value = false
      if (repeat) scheduleSync()
    }
  }
  const unsubscribe = onEvent((machine, e) => {
    if (machine !== hostId || e.id !== id || !['message', 'terminal'].includes(e.type)) return
    if (loading.value || sequence.value < 0) {
      buffer(e)
      return
    }
    apply(e)
  })
  onMounted(async () => {
    const local = await cached<Trace & { lastSync: number }>(key).catch(() => null)
    if (local && !lastSync.value) {
      restore(local)
      lastSync.value = local.lastSync
    }
    sync()
  })
  watch(() => online(hostId), ready => { if (ready) sync() })
  onUnmounted(() => { disposed = true; unsubscribe(); clearTimeout(retryTimer) })
  return { messages, turns, assistantTurns, totalTurns, partialTurns, terminal, terminalOffset, reset, lastSync, loading, error, sync, sequence }
}
