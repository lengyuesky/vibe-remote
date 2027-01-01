import { ref, reactive, watch, computed } from 'vue'
import { state } from './bridge'
import type { Session } from './groups'

export const statusLabel: Record<Session['status'], string> = {
  idle: '空闲', running: '运行中', approval: '等待审批', question: '等待回答',
  error: '出错', interrupted: '已中断', ended: '已结束',
}
export const agentNames: Record<string, string> = { codex: 'Codex', claude: 'Claude Code', shell: 'Shell' }
export function canChange(s: Session) {
  return !['running', 'approval', 'question'].includes(s.status)
}
export function controls(s: Session) {
  return !!state.peer && state.peer === s.controller
}
export function basename(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() || path
}
export function date(ms: number, time = true) {
  return ms ? new Date(ms).toLocaleString('zh-CN', {
    year: 'numeric', month: 'numeric', day: 'numeric',
    ...(time ? { hour: '2-digit', minute: '2-digit' } : {}),
  }) : ''
}
export function bytes(value: number) {
  if (!Number.isFinite(value) || value < 0) return '未知'
  const i = Math.max(0, Math.min(4, Math.floor(Math.log2(value) / 10)))
  return (value / 1024 ** i).toFixed(i >= 2 ? 1 : 0) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB'][i]
}
export const now = ref(Date.now())
setInterval(() => { now.value = Date.now() }, 30_000)
export function relative(ms: number) {
  if (!ms) return ''
  const minutes = Math.floor((now.value - ms) / 60_000)
  if (minutes < 1) return '刚刚'
  if (minutes < 60) return minutes + ' 分钟前'
  if (minutes < 1440) return Math.floor(minutes / 60) + ' 小时前'
  return new Date(ms).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' })
}
export function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error)
}
export const toast = ref<{ message: string; error: boolean }>()
// 授权通过时页面会从登录页切换至工作台，保存恢复码的弹窗需要跨页面保留。
export const showTwoFactor = ref(false)
watch(() => state.id, () => { showTwoFactor.value = false })
let toastTimer: number
export function alertUser(message: string, error = false) {
  clearTimeout(toastTimer)
  toast.value = { message, error }
  toastTimer = window.setTimeout(() => { toast.value = undefined }, error ? 6500 : 3000)
}
export function report(error: unknown) { alertUser(errorText(error), true) }
export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    alertUser('已复制到剪贴板')
  } catch { alertUser('复制失败，请手动选择内容复制', true) }
}
export function media(query: string) {
  const mediaQuery = window.matchMedia(query)
  const matches = ref(mediaQuery.matches)
  mediaQuery.addEventListener('change', () => { matches.value = mediaQuery.matches })
  return matches
}
export const mobile = media('(max-width: 760px)')
export const narrow = media('(max-width: 1050px)')
const prefersDark = media('(prefers-color-scheme: dark)')
const defaults = {
  theme: 'system', text: 14, terminal: 14, zoom: 100,
  family: 'system', terminalFamily: '', sendWithEnter: true,
  left: true, right: true, leftSize: 252, rightSize: 296, shellSize: 250,
}
function preferences() {
  try { return { ...defaults, ...JSON.parse(localStorage.getItem('appearance') || '{}') } as typeof defaults }
  catch { return { ...defaults } }
}
export const prefs = reactive(preferences())
export const theme = computed(() => prefs.theme === 'system' ? (prefersDark.value ? 'dark' : 'light') : prefs.theme)
watch([prefs, theme, mobile], () => {
  const root = document.documentElement
  root.dataset.theme = theme.value
  root.style.setProperty('--zoom', String(mobile.value ? 1 : prefs.zoom / 100))
  root.style.setProperty('--reading', prefs.text + 'px')
  root.style.setProperty('--font', prefs.family === 'mono' ? 'var(--mono)' : 'var(--sans)')
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', theme.value === 'dark' ? '#15181d' : '#f6f7f9')
  try { localStorage.setItem('appearance', JSON.stringify(prefs)) } catch { /* 临时浏览 */ }
}, { immediate: true, deep: true })
