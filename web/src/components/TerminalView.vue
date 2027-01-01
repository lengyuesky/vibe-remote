<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { Keyboard } from 'lucide-vue-next'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { rpc } from '../bridge'
import { online } from '../catalog'
import type { Session } from '../groups'
import { validTerminalFamily } from '../toolPreferences'
import { controls, copyText, mobile, prefs, report, theme, touch } from '../ui'

const props = defineProps<{
  hostId: string; session: Session; content: string; offset: number; reset: number; active: boolean; loaded: boolean
}>()
const container = ref<HTMLElement>()
const touchKeys = computed(() => mobile.value || touch.value)
const canWrite = computed(() => online(props.hostId) && props.loaded && controls(props.session) && !['ended', 'interrupted', 'error'].includes(props.session.status))
const palette = computed(() => theme.value === 'dark'
  ? { background: '#15181d', foreground: '#d6dce7', cursor: '#81bfff', selectionBackground: '#354f75' }
  : { background: '#ffffff', foreground: '#1d2736', cursor: '#246adb', selectionBackground: '#cbddff' })
const options = computed(() => ({
  fontFamily: (validTerminalFamily(prefs.terminalFamily) && prefs.terminalFamily.trim()) || 'SFMono-Regular, Consolas, Menlo, monospace',
  fontSize: prefs.terminal,
  theme: palette.value,
  cursorStyle: prefs.terminalCursor,
  cursorBlink: prefs.terminalBlink,
  scrollback: prefs.terminalScrollback,
}))
const keys = [
  { key: 'Esc', data: '\x1b' }, { key: 'Tab', data: '\t' }, { key: 'Ctrl C', data: '\x03' },
  { key: '↑', data: '\x1b[A' }, { key: '↓', data: '\x1b[B' }, { key: '←', data: '\x1b[D' }, { key: '→', data: '\x1b[C' },
]
const fitAddon = new FitAddon()
let term: Terminal | undefined
let resizeTimer: number
let lastSize = ''
let replaying = false
let writing = false
let buffered = ''
let disposed = false

function toggleKeyboard() {
  if (!term || !canWrite.value) return
  if (document.activeElement === term.textarea) term.blur()
  else term.focus()
}

function checkPaste(event: ClipboardEvent) {
  if (!prefs.terminalPaste || !canWrite.value) return
  const text = event.clipboardData?.getData('text/plain') || ''
  if (/[\r\n]/.test(text) && !confirm('粘贴内容包含换行，可能立即执行命令。继续粘贴到终端？')) {
    event.preventDefault()
    event.stopPropagation()
  }
}

async function input(data: string) {
  if (!canWrite.value || replaying || disposed) return
  buffered += data
  if (writing) return
  const { id, epoch } = props.session
  writing = true
  try {
    while (buffered && !disposed && canWrite.value && epoch === props.session.epoch) {
      const limit = 16 * 1024
      const splitPair = buffered.length > limit && /[\uD800-\uDBFF]/.test(buffered[limit - 1])
      const packet = buffered.slice(0, splitPair ? limit - 1 : limit)
      buffered = buffered.slice(packet.length)
      await rpc(props.hostId, 'terminal.input', { id, epoch, data: packet })
    }
  } catch (error) { report(error) }
  finally { writing = false; buffered = '' }
}
function fit() {
  if (!term || !container.value?.clientWidth || !container.value.clientHeight) return
  if (canWrite.value) fitAddon.fit()
  if (!canWrite.value) {
    const dims = fitAddon.proposeDimensions()
    if (dims) term.resize(dims.cols, dims.rows)
    return
  }
  const { cols, rows } = term
  const { id, epoch } = props.session
  const next = [epoch, cols, rows].join(':')
  if (lastSize === next || cols < 2 || rows < 2) return
  lastSize = next
  rpc(props.hostId, 'terminal.resize', { id, epoch, cols, rows }).catch(err => {
    if (canWrite.value && !disposed) { lastSize = ''; report(err) }
  })
}
function scheduleFit() {
  clearTimeout(resizeTimer)
  resizeTimer = window.setTimeout(fit, 90)
}
const observer = new ResizeObserver(scheduleFit)
function replay() {
  if (!term) return
  replaying = true
  term.reset()
  term.write(props.content, () => { replaying = false })
  lastSize = ''
  scheduleFit()
}
onMounted(() => {
  if (!container.value) return
  term = new Terminal({
    ...options.value, cols: 96, rows: 28, disableStdin: !canWrite.value, allowProposedApi: false,
  })
  term.loadAddon(fitAddon)
  term.open(container.value)
  term.onData(input)
  term.onSelectionChange(() => {
    if (prefs.terminalCopy && props.active && term?.hasSelection()) copyText(term.getSelection())
  })
  observer.observe(container.value)
  replay()
  if (props.active && canWrite.value && !touchKeys.value) term.focus()
})
watch([() => props.content, () => props.offset, () => props.reset], ([content, offset, id], [prior, oldOffset, oldId]) => {
  if (!term) return
  // 主机滚动保留最近的终端内容。越过缓存上限时仅输出新增片段。
  const from = oldOffset + prior.length - offset
  if (id !== oldId || from < 0 || from > content.length) replay()
  else term.write(content.slice(from))
})
watch([canWrite, () => props.active], () => {
  if (!term) return
  term.options.disableStdin = !canWrite.value
  if (!canWrite.value) { lastSize = ''; buffered = '' }
  if (!canWrite.value || !props.active) term.blur()
  else if (!touchKeys.value) term.focus()
  scheduleFit()
})
watch(options, value => {
  if (!term) return
  term.options = value
  scheduleFit()
})
onBeforeUnmount(() => {
  disposed = true
  clearTimeout(resizeTimer)
  observer.disconnect()
  term?.dispose()
  term = undefined
})
</script>
<template>
  <div class="terminal-area" :style="{ background: palette.background }">
    <div ref="container" class="terminal-container" @paste.capture="checkPaste" />
    <!-- 保留终端焦点。阻止 pointerdown 会让 WebKit 跳过轻点后的 click。 -->
    <div class="terminal-keys" v-if="touchKeys && canWrite" role="group" aria-label="终端辅助键" @mousedown.prevent>
      <button class="icon" aria-label="终端键盘" title="显示或收起键盘" @click="toggleKeyboard"><Keyboard /></button>
      <button v-for="key in keys" :key="key.key" @click="input(key.data)">{{ key.key }}</button>
    </div>
  </div>
</template>
<style scoped>
.terminal-area { display: flex; flex: 1; min-width: 0; min-height: 0; flex-direction: column; overflow: hidden; }
.terminal-container { margin: 8px 5px 6px 9px; min-height: 0; flex: 1; overflow: hidden; }
html[data-touch] .terminal-container :deep(.xterm-helper-textarea) { font-size: max(16px, calc(16px / var(--zoom))); }
.terminal-keys { display: flex; flex: none; overflow-x: auto; overscroll-behavior-x: contain; background: var(--panel); gap: 3px; padding: 3px; }
.terminal-keys button { flex: 1 0 auto; min-width: 44px; height: 44px; background: var(--hover); padding: 0 5px; white-space: nowrap; user-select: none; -webkit-touch-callout: none; }
.terminal-keys button:active { background: var(--active); }
html[data-compact] .terminal-container { margin-block: 2px; }
html[data-compact] .terminal-keys button { height: 36px; }
</style>
