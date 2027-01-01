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
// 请求桌面网站、连接触控板都不应取消触控入口。
const coarse = media('(any-pointer: coarse)')
export const touch = computed(() => coarse.value || navigator.maxTouchPoints > 0)
export const keyboardOpen = ref(false)

// Safari 弹出键盘时可能只移动、缩小可视视口，布局视口仍是整屏。
// 保留用户的双指缩放，也兼容初始缩放小于 1 的桌面网站。
watch(touch, (enabled, _, cleanup) => {
  const root = document.documentElement
  root.toggleAttribute('data-touch', enabled)
  if (!enabled) return
  const viewport = window.visualViewport
  let frame = 0
  let width = window.innerWidth
  let fullHeight = window.innerHeight
  function sync() {
    frame = 0
    if (viewport && (viewport.height <= 0 || viewport.width < root.clientWidth - 2)) return
    const height = Math.round(viewport?.height ?? window.innerHeight)
    const editing = document.activeElement?.matches('input, textarea, [contenteditable="true"]')
    if (!editing || width !== window.innerWidth) fullHeight = window.innerHeight
    width = window.innerWidth
    keyboardOpen.value = !!editing && Math.max(fullHeight, window.innerHeight) - height > 90
    root.toggleAttribute('data-keyboard', keyboardOpen.value)
    root.toggleAttribute('data-compact', height < 480)
    root.style.setProperty('--app-height', height + 'px')
    root.style.setProperty('--app-top', Math.max(0, viewport?.offsetTop ?? 0) + 'px')
  }
  function schedule() { if (!frame) frame = requestAnimationFrame(sync) }
  sync()
  const events = ['resize', 'pageshow', 'focusin', 'focusout']
  for (const event of events) window.addEventListener(event, schedule)
  viewport?.addEventListener('resize', schedule)
  viewport?.addEventListener('scroll', schedule)
  cleanup(() => {
    cancelAnimationFrame(frame)
    for (const event of events) window.removeEventListener(event, schedule)
    viewport?.removeEventListener('resize', schedule)
    viewport?.removeEventListener('scroll', schedule)
    keyboardOpen.value = false
    root.removeAttribute('data-keyboard')
    root.removeAttribute('data-compact')
    root.style.removeProperty('--app-height')
    root.style.removeProperty('--app-top')
  })
}, { immediate: true })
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
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', theme.value === 'dark' ? '#161e2b' : '#ffffff')
  try { localStorage.setItem('appearance', JSON.stringify(prefs)) } catch { /* 临时浏览 */ }
}, { immediate: true, deep: true })
