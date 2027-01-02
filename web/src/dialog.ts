import { shallowRef } from 'vue'

interface DialogOptions {
  confirmText?: string
  cancelText?: string
  danger?: boolean
}
interface PromptOptions extends DialogOptions {
  message?: string
  label?: string
  initialValue?: string
  placeholder?: string
  multiline?: boolean
  validate?: (value: string) => string | undefined
}
interface DialogRequest extends DialogOptions {
  title: string
  message?: string
  input?: PromptOptions
  id: number
  resolve: (result: string | null) => void
}

// 批量关闭多个未保存的标签时，逐个询问，保证每个调用方都能收到结果。
const pending: DialogRequest[] = []
let nextId = 0
export const currentDialog = shallowRef<DialogRequest>()
function ask(options: Omit<DialogRequest, 'id' | 'resolve'>) {
  return new Promise<string | null>(resolve => {
    const request = { ...options, id: ++nextId, resolve }
    if (currentDialog.value) pending.push(request)
    else currentDialog.value = request
  })
}
export async function confirmDialog(message: string, options: DialogOptions & { title?: string } = {}) {
  return await ask({ title: '确认操作', ...options, message }) !== null
}
export function promptDialog(title: string, options: PromptOptions = {}) {
  return ask({ ...options, title, input: options })
}
export function finishDialog(result: string | null) {
  const request = currentDialog.value
  currentDialog.value = pending.shift()
  request?.resolve(result)
}
export function cancelDialogs() {
  while (currentDialog.value) finishDialog(null)
}
