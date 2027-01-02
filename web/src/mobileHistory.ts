import { computed, onMounted, onUnmounted, watch } from 'vue'
import { view } from './bench'
import { ios } from './bridge'
import { mobile } from './ui'

// 只将位置写入浏览器历史。刷新或切换账号后不能从旧记录重新打开配对、新建等弹窗。
export function useMobileHistory(canLeave: () => boolean) {
  const enabled = computed(() => mobile.value || ios)
  const route = () => ({ screen: view.screen, dialog: view.dialog, historyAgent: view.historyAgent, settingsPage: view.settingsPage })
  const pages: ReturnType<typeof route>[] = []
  let id = ''
  let index = 0
  let start: { x: number; y: number } | undefined

  function record(push: boolean) {
    if (push) {
      index++
      pages.length = index
    }
    pages[index] = route()
    const state = { ...history.state, vibeRemoteRoute: { id, index } }
    if (push) history.pushState(state, '')
    else history.replaceState(state, '')
  }
  function reset() {
    pages.length = 0
    index = 0
    if (!enabled.value) return
    id = crypto.randomUUID()
    record(false)
  }
  function back() {
    if (!enabled.value || !index || history.state?.vibeRemoteRoute?.id !== id) return false
    history.back()
    return true
  }
  function pop(event: PopStateEvent) {
    start = undefined
    const next = event.state?.vibeRemoteRoute
    if (!enabled.value || next?.id !== id || index === next.index || !pages[next.index]) return
    if ((view.dialog || (view.screen === 'settings' && view.settingsPage)) && !canLeave()) {
      history.go(index - next.index)
      return
    }
    index = next.index
    Object.assign(view, pages[index])
  }
  watch(enabled, reset)
  watch([() => view.screen, () => view.dialog, () => view.settingsPage], ([screen, dialog, settingsPage]) => {
    const current = pages[index]
    if (!current || (screen === current.screen && dialog === current.dialog && settingsPage === current.settingsPage)) return
    // 关闭弹窗或从设置详情返回列表时退回原历史项，避免产生重复返回记录。
    const previous = pages[index - 1]
    if (current.dialog && !dialog && previous?.screen === screen && !previous.dialog && previous.settingsPage === settingsPage && back()) return
    if (current.screen === 'settings' && current.settingsPage && screen === 'settings' && !settingsPage && previous?.screen === 'settings' && !previous.settingsPage && back()) return
    record(!current.dialog)
  })

  // Safari 的原生边缘手势会触发 touchcancel；未被系统接管时才补一次返回。
  function cancel() { start = undefined }
  function begin(event: TouchEvent) {
    cancel()
    if (!enabled.value || event.touches.length !== 1 || !index) return
    const touch = event.touches[0]
    if (touch.clientX > 28) return
    if (event.target instanceof Element && event.target.closest('input, textarea, select, [contenteditable], .xterm, pre, [data-no-back-swipe]')) return
    start = { x: touch.clientX, y: touch.clientY }
  }
  function end(event: TouchEvent) {
    const from = start
    cancel()
    if (!from || event.changedTouches.length !== 1 || event.touches.length) return
    const touch = event.changedTouches[0]
    const dx = touch.clientX - from.x
    if (dx > 72 && dx > Math.abs(touch.clientY - from.y) * 1.35) back()
  }
  onMounted(() => {
    reset()
    window.addEventListener('popstate', pop)
    window.addEventListener('touchstart', begin, { passive: true })
    window.addEventListener('touchcancel', cancel, { passive: true })
    window.addEventListener('touchend', end, { passive: true })
  })
  onUnmounted(() => {
    window.removeEventListener('popstate', pop)
    window.removeEventListener('touchstart', begin)
    window.removeEventListener('touchcancel', cancel)
    window.removeEventListener('touchend', end)
  })
  return back
}
