import { nextTick, ref, watch } from 'vue'
import { touch } from '../ui'

// 会话操作和发送方式共用键盘行为。只在菜单打开时监听外部点击。
export function useChatMenu() {
  const trigger = ref<HTMLButtonElement>()
  const open = ref(false)
  function close() {
    open.value = false
    if (trigger.value?.parentElement?.contains(document.activeElement)) trigger.value.focus({ preventScroll: true })
  }
  function focusItem(key: string) {
    const items = Array.from(trigger.value?.parentElement?.querySelectorAll<HTMLButtonElement>('[role=menu] button:enabled') || [])
    if (!items.length) return
    const index = items.findIndex(item => item === document.activeElement)
    const next = key === 'Home' ? 0 : key === 'End' ? -1
      : key === 'ArrowUp' ? (index <= 0 ? -1 : index - 1) : (index + 1) % items.length
    items.at(next)?.focus()
  }
  function toggle(event: MouseEvent) {
    if (open.value) return close()
    open.value = true
    // 触屏点按发送方式时保留输入框和软键盘，实体键盘打开菜单仍聚焦首项。
    if (!event.detail || !touch.value) nextTick(() => focusItem('Home'))
  }
  function keydown(event: KeyboardEvent) {
    if (event.isComposing || trigger.value?.disabled) return
    if (event.key === 'Escape' && open.value) close()
    else if (['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
      open.value = true
      nextTick(() => focusItem(event.key))
    } else return
    event.preventDefault()
    event.stopPropagation()
  }
  watch(open, (visible, _, cleanup) => {
    if (!visible) return
    function outside(event: Event) {
      if (!trigger.value?.parentElement?.contains(event.target as Node)) open.value = false
    }
    document.addEventListener('pointerdown', outside, true)
    document.addEventListener('focusin', outside)
    cleanup(() => {
      document.removeEventListener('pointerdown', outside, true)
      document.removeEventListener('focusin', outside)
    })
  })
  return { trigger, open, toggle, close, keydown }
}
