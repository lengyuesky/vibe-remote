import { computed, onUnmounted, reactive, ref, watch } from 'vue'
import { cache, cached, rpc, state } from './bridge'
import { confirmDialog } from './dialog'
import { fingerprint } from './secure'
import type { Project, WorkspaceDoc } from './workspace/types'
import { hosts, host, loadProjects, machines, online, removed, session, upsert } from './catalog'
import type { Session } from './groups'
import { mobile, prefs, report } from './ui'

export type Screen = 'activity' | 'devices' | 'projects' | 'settings' | 'view' | 'files'
export type Dialog = 'pair' | 'devices' | 'settings' | 'create' | 'history' | 'project' | 'search' | 'activity' | ''
export type Tab = {
  key: string
  hostId: string
  cwd: string
  title: string
  id?: string
  doc?: WorkspaceDoc
  dirty?: boolean
}
export const view = reactive({
  screen: 'activity' as Screen, dialog: '' as Dialog, hostId: '', cwd: '', historyAgent: '',
  settingsPage: '', settingsHostId: '',
  tabs: [] as Tab[], primary: '', secondary: '', focus: '', split: 'horizontal',
  maximized: false, shell: '', showShell: false, rightOverlay: false,
})
export const focused = computed(() => view.tabs.find(t => t.key === view.focus))
export const currentHost = computed(() => host(view.hostId))
export const currentMachine = computed(() => machines[view.hostId])
export const currentProject = computed(() => currentMachine.value?.projects.find(p => p.path === view.cwd))
export const mention = ref<{ tab: string; path: string }>()
export function tabFor(hostId: string, id: string) {
  return view.tabs.find(t => t.hostId === hostId && t.id === id)
}
export function switchHost(id: string, cwd?: string) {
  view.hostId = id
  const projects = machines[id]?.projects
  view.cwd = cwd || projects?.find(p => !p.missing)?.path || ''
}
export function show(dialog: Dialog, historyAgent = '') {
  view.historyAgent = historyAgent
  if (mobile.value && (dialog === 'devices' || dialog === 'activity' || dialog === 'settings')) {
    view.dialog = ''
    if (dialog === 'settings' && view.screen !== 'settings') view.settingsPage = ''
    else if (dialog !== 'settings') view.settingsPage = ''
    view.screen = dialog
  } else {
    if (dialog !== 'settings') view.settingsPage = ''
    view.dialog = dialog
  }
}
export function openSettingsPage(page = '', hostId = '') {
  if (hostId) view.settingsHostId = hostId
  if (mobile.value) {
    view.dialog = ''
    view.screen = 'settings'
    view.settingsPage = page
  } else {
    view.settingsPage = page
    view.dialog = 'settings'
  }
}
export function create(hostId = view.hostId, cwd = view.cwd) {
  switchHost(hostId, cwd)
  if (!hostId) { show(state.admin ? 'pair' : 'devices'); return }
  if (!online(hostId)) { show('devices'); return }
  show(!view.cwd ? 'project' : 'create')
}
export type SessionPreset = Pick<Session, 'agent' | 'mode' | 'options'>
export async function presetKey(profile: string, hostId: string, cwd: string) {
  // 缓存内容加密，索引也不直接写入项目路径。
  return 'layout/new-session/' + await fingerprint(JSON.stringify([profile, hostId, cwd]))
}
export function createProjectSession(hostId: string, cwd: string, preset: SessionPreset, title?: string) {
  return rpc<Session>(hostId, 'session.create', {
    ...preset, cwd, title: title?.trim() || undefined, cols: 96, rows: 28,
  })
}
export async function quickCreate(hostId: string, cwd: string) {
  const profile = state.accountId || state.id
  const previous = profile && await presetKey(profile, hostId, cwd)
    .then(key => cached<SessionPreset>(key)).catch(() => null)
  if (profile !== (state.accountId || state.id) || !online(hostId)) return
  const machine = machines[hostId]
  const project = machine?.projects.find(p => p.path === cwd)
  const agent = previous && machine?.agents.find(a => a.id === previous.agent && a.available)
  // 快捷入口只复用已确认过的组合，不能静默切换智能体、模式或信任目录。
  if (!previous || !project?.trusted || project.missing || !agent || !agent.capabilities.includes(previous.mode)) {
    create(hostId, cwd)
    return
  }
  const created = await createProjectSession(hostId, cwd, previous)
  if (profile === (state.accountId || state.id)) openSession(hostId, created)
}
export function activate(tab: Tab) {
  if (tab.key !== view.primary && tab.key !== view.secondary) {
    if (view.secondary && view.focus === view.secondary) view.secondary = tab.key
    else view.primary = tab.key
  }
  view.focus = tab.key
  switchHost(tab.hostId, tab.cwd)
  view.dialog = ''
  view.screen = 'view'
  view.rightOverlay = false
}
function add(tab: Tab) {
  const existing = view.tabs.find(t => t.key === tab.key)
  if (!existing) view.tabs.push(tab)
  else if (tab.doc) existing.doc = tab.doc
  activate(tab)
}
export function openSession(hostId: string, s: Session) {
  upsert(hostId, s)
  if (s.agent === 'shell' && !mobile.value) {
    switchHost(hostId, s.cwd)
    view.shell = s.id
    view.showShell = true
    view.maximized = false
    view.dialog = ''
    return
  }
  add({ key: hostId + ':' + s.id, hostId, cwd: s.cwd, title: s.title, id: s.id })
}
export function openDocument(doc: WorkspaceDoc) {
  const key = JSON.stringify([view.hostId, doc.project, doc.path, doc.kind, doc.staged])
  const title = doc.kind === 'file' ? doc.name : doc.name + (doc.staged ? ' · 已暂存' : ' · Diff')
  add({ key, hostId: view.hostId, cwd: doc.project, title, doc })
}
export function split(key?: string) {
  if (view.secondary && !key) {
    view.primary = view.focus
    view.secondary = ''
    return
  }
  const candidate = key ? view.tabs.find(t => t.key === key) : view.tabs.find(t => t.key !== view.focus)
  if (!candidate || candidate.key === view.focus) return
  view.primary = view.focus
  view.secondary = candidate.key
  view.maximized = false
  activate(candidate)
}
export async function close(tab: Tab, automatic = false) {
  if (!view.tabs.includes(tab)) return
  const title = tab.id ? session(tab.hostId, tab.id)?.title || tab.title : tab.title
  if (!automatic && !tab.dirty && prefs.confirmClose && !await confirmDialog('关闭“' + title + '”标签？' + (tab.id ? '正在运行的任务将继续。' : ''),
    { title: '关闭标签', confirmText: '关闭标签' })) return
  if (tab.dirty && !await confirmDialog('“' + title + '”有未保存的修改，确定放弃并关闭吗？',
    { title: '未保存的修改', confirmText: '放弃并关闭', danger: true })) return
  // 等待选择时，主机同步可能已经移除或重排了标签。
  const index = view.tabs.indexOf(tab)
  if (index < 0) return
  view.tabs.splice(index, 1)
  if (tab.key === view.secondary) view.secondary = ''
  else if (tab.key === view.primary) {
    view.primary = view.secondary || view.tabs[Math.min(index, view.tabs.length - 1)]?.key || ''
    view.secondary = ''
  }
  if (tab.key === view.focus) {
    view.focus = view.primary
    if (focused.value) activate(focused.value)
  }
  if (view.tabs.length === 0) view.maximized = false
}
export function moveTab(sourceKey: string, destinationKey: string) {
  const src = view.tabs.findIndex(t => t.key === sourceKey)
  const dst = view.tabs.findIndex(t => t.key === destinationKey)
  if (src >= 0 && dst >= 0 && src !== dst) view.tabs.splice(dst, 0, ...view.tabs.splice(src, 1))
}
export async function projectAdded(project: Project) {
  const id = view.hostId
  view.dialog = ''
  try {
    await loadProjects(id)
    if (view.hostId === id) {
      switchHost(id, project.path)
      if (mobile.value) view.screen = 'projects'
    }
  } catch (err) { report(err) }
}
export async function removeProject(path: string, external = false) {
  const id = view.hostId
  const tabs = view.tabs.filter(t => t.hostId === id && t.cwd === path)
  if (!external && !await confirmDialog('移除项目登记？本机目录和原生历史将保留。\n' + path,
    { title: '移除项目', confirmText: '移除', danger: true })) return
  try {
    if (!external) await rpc(id, 'project.remove', { path })
    await loadProjects(id)
    for (const tab of tabs) if (!tab.dirty) close(tab, true)
    if (view.hostId === id && view.cwd === path) switchHost(id)
  } catch (err) { report(err) }
}
export function addMention(path: string) {
  const chat = [focused.value, ...view.tabs].find(t => t && t.id && t.hostId === view.hostId && t.cwd === view.cwd && session(t.hostId, t.id)?.mode === 'chat')
  if (chat) {
    activate(chat)
    mention.value = { tab: chat.key, path }
  } else {
    report('请先在该项目中打开聊天会话')
  }
}
export function useLayout() {
  // 从通知进入时，收件箱优先于设备上的启动偏好。
  const startPage = location.hash === '#inbox' ? 'activity' : prefs.startPage
  if (startPage === 'devices' || startPage === 'activity') show(startPage)
  if (startPage === 'projects') view.screen = 'projects'
  if (startPage === 'home' || startPage === 'resume') view.screen = 'view'
  let disposed = false
  let restored = false
  function snapshot() {
    return {
      hostId: view.hostId, cwd: view.cwd, tabs: view.tabs.filter(t => !t.dirty).map(t => ({ ...t, dirty: false })),
      primary: view.primary, secondary: view.secondary, focus: view.focus, split: view.split,
      shell: view.shell, showShell: view.showShell,
    }
  }
  const key = mobile.value ? 'layout/mobile' : 'layout/desktop'
  cached<ReturnType<typeof snapshot>>(key).then(layout => {
    if (disposed || !layout || view.tabs.length || !host(layout.hostId)) return
    if (startPage === 'home' || startPage === 'projects') {
      switchHost(layout.hostId, layout.cwd)
      return
    }
    const tabs = layout.tabs.filter(t => host(t.hostId))
    Object.assign(view, layout, { tabs })
    if (!tabs.some(t => t.key === view.primary)) view.primary = tabs[0]?.key || ''
    if (view.secondary === view.primary || !tabs.some(t => t.key === view.secondary)) view.secondary = ''
    if (!focused.value) view.focus = view.primary
  }).catch(report).finally(() => { restored = true })
  watch(() => hosts.value.map(h => h.id), ids => {
    if (!ids.includes(view.hostId)) switchHost(ids[0] || '')
    for (const tab of [...view.tabs]) if (!ids.includes(tab.hostId)) { tab.dirty = false; close(tab, true) }
  }, { immediate: true })
  watch(() => currentMachine.value?.projects, projects => {
    if (!view.cwd && projects?.length) switchHost(view.hostId)
  }, { immediate: true })
  watch(removed, info => {
    if (!info) return
    const tab = tabFor(info.hostId, info.id)
    if (tab) close(tab, true)
  })
  let saveTimer: number
  watch(snapshot, () => {
    if (!restored) return
    clearTimeout(saveTimer)
    saveTimer = window.setTimeout(() => cache(key, snapshot()).catch(report), 250)
  }, { deep: true })
  onUnmounted(() => {
    disposed = true
    clearTimeout(saveTimer)
    Object.assign(view, { screen: 'activity', dialog: '', hostId: '', cwd: '', settingsPage: '', settingsHostId: '', tabs: [], primary: '', secondary: '', focus: '', shell: '', showShell: false, maximized: false, rightOverlay: false })
  })
  return startPage
}
