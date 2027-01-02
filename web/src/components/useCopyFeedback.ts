import { onBeforeUnmount } from 'vue'
import { alertUser } from '../ui'

// 聊天中的复制只在原按钮上提示成功；拒绝写入时保留手动复制提示。
export function useCopyFeedback() {
  let timer: number | undefined
  let clear: (() => void) | undefined
  let request = 0
  onBeforeUnmount(() => { request++; clearTimeout(timer) })
  return async (text: string, feedback: (copied: boolean) => void) => {
    const id = ++request
    clearTimeout(timer)
    clear?.()
    clear = undefined
    try { await navigator.clipboard.writeText(text) }
    catch {
      if (id === request) alertUser('复制失败，请手动选择内容复制', true)
      return
    }
    if (id !== request) return
    feedback(true)
    clear = () => feedback(false)
    timer = window.setTimeout(() => { clear?.(); clear = undefined }, 1500)
  }
}
