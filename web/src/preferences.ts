import { reactive, ref, watch } from 'vue'
import { state, updatePreferences } from './bridge'
import { toolDefaults, toolAccountKeys, toolOptions, toolSections, toolLimits, validTerminalFamily } from './toolPreferences'

export const bindings = {
  keySearch: '命令面板', keySettings: '偏好设置', keyCreate: '新建会话',
  keyLeft: '项目侧栏', keyRight: '项目工具', keyTerminal: '普通终端', keyActivity: '任务收件箱',
}
export type Binding = keyof typeof bindings
export const bindingKeys = Object.keys(bindings) as Binding[]
export function chord(event: KeyboardEvent) {
  if (event.metaKey === event.ctrlKey || event.getModifierState('AltGraph')) return ''
  const key = event.code === 'Comma' ? ',' : /^Key[A-Z]$/.test(event.code) ? event.code.slice(-1) : event.key.toUpperCase()
  return (event.altKey ? 'Alt+' : '') + (event.shiftKey ? 'Shift+' : '') + key
}
export function shortcutLabel(key: Binding) {
  return (/Mac|iPad|iPhone/.test(navigator.platform) ? '⌘ ' : 'Ctrl+') + prefs[key].replace('ARROWRIGHT', '→')
}
export function validChord(value: string) {
  return /^(Alt\+)?(Shift\+)?([A-Z]|,|ARROWRIGHT)$/.test(value)
    && !/^(A|C|V|X|Z|Y|F|S|W|R|T|L|P|Q|Shift\+[VZWTNR]|ARROWRIGHT|Shift\+ARROWRIGHT)$/.test(value)
}

const defaults = {
  theme: 'system', text: 14, zoom: 100, family: 'system', density: 'normal', reduceMotion: false,
  left: true, right: true, leftSize: 252, rightSize: 296, shellSize: 250,
  startPage: 'default', defaultAgent: 'auto', confirmClose: false,
  sendWithEnter: true, autoScroll: true, collapseThinking: true, collapseTools: true,
  keySearch: 'K', keySettings: ',', keyCreate: 'N', keyLeft: 'B', keyRight: 'Alt+ARROWRIGHT',
  keyTerminal: 'J', keyActivity: 'Shift+I',
  ...toolDefaults,
}
type Preferences = typeof defaults
type Key = keyof Preferences
const allKeys = Object.keys(defaults) as Key[]
const accountKeys = ['theme', 'defaultAgent', 'sendWithEnter', 'autoScroll', 'collapseThinking', 'collapseTools',
  ...toolAccountKeys] as const satisfies readonly Key[]
const deviceKeys = allKeys.filter(k => !(accountKeys as readonly Key[]).includes(k))
export const sections = {
  general: ['startPage', 'defaultAgent', 'confirmClose'],
  appearance: ['theme', 'text', 'zoom', 'family', 'density', 'reduceMotion', 'left', 'right', 'leftSize', 'rightSize', 'shellSize'],
  chat: ['sendWithEnter', 'autoScroll', 'collapseThinking', 'collapseTools'],
  shortcuts: bindingKeys,
  ...toolSections,
} as const satisfies Record<string, readonly Key[]>
export const zooms = [85, 90, 95, 100, 110, 120, 130]
const options: Partial<Record<Key, readonly string[]>> = {
  ...toolOptions, theme: ['system', 'light', 'dark'], defaultAgent: ['auto', 'codex', 'claude', 'pi', 'opencode'],
  startPage: ['default', 'resume', 'home', 'projects', 'activity', 'devices'],
  family: ['system', 'mono'], density: ['normal', 'compact'],
}
const limits: Partial<Record<Key, [number, number]>> = {
  ...toolLimits, text: [12, 22], leftSize: [202, 410], rightSize: [280, 615], shellSize: [150, 4096],
}
function valid(key: Key, value: unknown) {
  if (typeof value !== typeof defaults[key]) return false
  if (typeof value === 'boolean') return true
  if (typeof value === 'number') {
    if (key === 'zoom') return zooms.includes(value)
    const range = limits[key]
    return range && Number.isInteger(value) && value >= range[0] && value <= range[1]
  }
  if (typeof value !== 'string') return false
  if (key === 'terminalFamily') return validTerminalFamily(value)
  if (Object.hasOwn(bindings, key)) return validChord(value)
  return options[key]?.includes(value)
}
function pick(source: unknown, keys: readonly Key[]): Partial<Preferences> {
  if (!source || typeof source !== 'object') return {}
  const record = source as Record<string, unknown>
  return Object.fromEntries(keys.filter(k => Object.hasOwn(source, k) && valid(k, record[k])).map(k => [k, record[k]]))
}
function read(key: string) {
  try { return JSON.parse(localStorage.getItem(key) || '{}') || {} } catch { return {} }
}
export const localFailure = ref(false)
function write(key: string, data: unknown) {
  try { localStorage.setItem(key, JSON.stringify(data)) } catch { localFailure.value = true }
}
const previous = pick(read('appearance'), allKeys)
if (previous.text && !previous.editorSize) previous.editorSize = previous.text
export const prefs = reactive({ ...defaults, ...previous })
function hasConflicts(data: Preferences) {
  return new Set(bindingKeys.map(k => data[k])).size !== bindingKeys.length
}
if (hasConflicts(prefs)) Object.assign(prefs, pick(defaults, bindingKeys))

export function resetPreferences(section: keyof typeof sections) {
  Object.assign(prefs, pick(defaults, sections[section]))
}
export function exportPreferences() {
  return JSON.stringify({ format: 'vibe-preferences-v1', preferences: pick(prefs, allKeys) }, null, 2)
}
export function importPreferences(text: string) {
  const data = JSON.parse(text)
  const raw = data?.preferences
  if (data?.format !== 'vibe-preferences-v1' || !raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('请选择 Vibe Remote 导出的偏好文件')
  }
  const values = pick(raw, allKeys)
  if (!Object.keys(values).length || Object.keys(values).length !== Object.keys(raw).length ||
    hasConflicts({ ...prefs, ...values })) throw new Error('包含未知设置、无效值或重复快捷键，未导入')
  Object.assign(prefs, values)
}

// 每个账号单独保留本机副本。仅发送本机实际改过的字段，避免另一台设备的修改被整份覆盖。
export const syncEnabled = ref(true)
export const syncError = ref('')
export const syncing = ref(false)
export const unsaved = ref(false)
// 旧服务端只能区分浏览器。用单独的本地副本，绝不把浏览器 ID 当作账号 ID 发送。
const browserProfile = () => 'browser.' + state.id
const currentProfile = () => state.accountId || (state.phase === 'ready' && state.id ? browserProfile() : '')
let profile = ''
let applying = false
let pending: Partial<Preferences> = {}
let timer = 0
const accountKey = (id = profile) => 'vibe.preferences.' + id
function persist() {
  unsaved.value = Object.keys(pending).length > 0
  if (profile) write(accountKey(), { sync: syncEnabled.value, values: pick(prefs, accountKeys), pending })
}
// 同一浏览器的标签页共用同步开关和待提交字段。读取本机更改时不回写。
function readLocalAccount() {
  const stored = read(accountKey())
  if (!stored.values) return
  syncEnabled.value = !!state.accountId && stored.sync !== false
  pending = syncEnabled.value ? pick(stored.pending, accountKeys) : {}
  unsaved.value = Object.keys(pending).length > 0
  if (!unsaved.value) {
    clearTimeout(timer)
    syncError.value = ''
  }
  applying = true
  Object.assign(prefs, pick(stored.values, accountKeys), pending)
  applying = false
}
window.addEventListener('storage', event => {
  if (profile && event.key === accountKey()) {
    readLocalAccount()
    schedule()
  }
  if (event.key === 'appearance') {
    const values = pick(read('appearance'), deviceKeys)
    if (!hasConflicts({ ...prefs, ...values })) Object.assign(prefs, values)
  }
})
function schedule() {
  clearTimeout(timer)
  if (state.accountId && syncEnabled.value && state.connected && unsaved.value && !syncing.value) {
    timer = window.setTimeout(flushPreferences, 220)
  }
}
export async function flushPreferences() {
  const id = state.accountId
  if (!id || profile !== id || !syncEnabled.value || !state.connected || !unsaved.value || syncing.value) return
  // 修改所在的标签页可能离线或已关闭。在线页依次核对本机队列，只发仍未确认的字段。
  async function send() {
    if (profile !== id || !state.connected) return
    if (!localFailure.value) readLocalAccount()
    if (!syncEnabled.value || !unsaved.value) return
    const sent = { ...pending }
    await updatePreferences(id, sent)
    if (profile !== id) return
    if (!localFailure.value) readLocalAccount()
    if (!syncEnabled.value) return
    for (const k of accountKeys) if (pending[k] === sent[k]) delete pending[k]
    persist()
  }
  syncing.value = true
  syncError.value = ''
  try {
    if (navigator.locks) await navigator.locks.request(accountKey(), send)
    else await send()
  } catch (e) {
    if (id === profile && syncEnabled.value) syncError.value = e instanceof Error ? e.message : '同步失败'
  } finally {
    syncing.value = false
    if (!syncError.value) schedule()
  }
}
function queueUnconfigured() {
  for (const key of accountKeys) if (!Object.hasOwn(state.preferences, key) && prefs[key] !== defaults[key]) {
    Object.assign(pending, { [key]: prefs[key] })
  }
}
function applyAccount() {
  applying = true
  if (profile !== currentProfile()) {
    profile = currentProfile()
    const stored = profile && read(accountKey())
    syncEnabled.value = !!state.accountId && stored?.sync !== false
    syncError.value = ''
    pending = syncEnabled.value ? pick(stored?.pending, accountKeys) : {}
    // 第一次登录时迁移旧版浏览器偏好，后续账号不继承。
    const saved = stored?.values || (state.accountId && read(accountKey(browserProfile())).values)
    Object.assign(prefs, pick(defaults, accountKeys), pick(saved || previous, accountKeys))
    if (profile) {
      if (!stored?.values && syncEnabled.value) queueUnconfigured()
      for (const key of accountKeys) delete previous[key]
      write('appearance', pick(prefs, deviceKeys))
    }
  }
  if (profile && syncEnabled.value) Object.assign(prefs, pick(state.preferences, accountKeys), pending)
  applying = false
  persist()
  schedule()
}
export function setSync(enabled: boolean) {
  if (!state.accountId || syncing.value) return
  pending = {}
  syncEnabled.value = enabled
  syncError.value = ''
  // 恢复同步时已同步的字段以账号为准，未设置的字段保留本机值。
  if (enabled) queueUnconfigured()
  applyAccount()
}
watch([currentProfile, () => state.preferences], () => {
  if (profile && profile === currentProfile()) {
    // 刷新可能早于另一个标签页的 storage 事件。先读取开关，避免旧页面重新开启同步。
    if (!localFailure.value) readLocalAccount()
    if (!syncEnabled.value) return
  }
  applyAccount()
})
watch(() => state.connected, schedule)
watch(() => pick(prefs, deviceKeys), values => {
  if (profile) write('appearance', values)
  else write('appearance', { ...pick(previous, accountKeys), ...values })
})
watch(() => pick(prefs, accountKeys), (values, old) => {
  if (applying || !profile) return
  if (syncEnabled.value) {
    for (const key of accountKeys) if (values[key] !== old[key]) Object.assign(pending, { [key]: values[key] })
  }
  persist()
  schedule()
}, { flush: 'sync' })
