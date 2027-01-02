<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ArrowUp, AtSign, ChevronDown, File, FileText, LoaderCircle, Paperclip, Pencil, Square, X } from 'lucide-vue-next'
import { cache, cached, rpc } from '../bridge'
import { mention } from '../bench'
import { online, updateSession } from '../catalog'
import { basename, controls, keyboardOpen, mobile, prefs, report, touch } from '../ui'
import type { Message, Session } from '../groups'
import type { Search } from '../workspace/types'
import { uploadAttachment } from '../workspace/files'
import Modal from './Modal.vue'
import { useChatMenu } from './useChatMenu'

type Suggestion = { value: string; title: string; path?: string }
type Draft = { text: string; attachments: string[] }
type ModelInfo = { defaultModel: string | null; defaultEffort: string | null }
const defaultModels = new Map<string, string | null>()
const pendingModels = new Map<string, Promise<string | null>>()
const props = defineProps<{ hostId: string; session: Session; active: boolean; trusted?: boolean; enabled: boolean; canEdit: boolean }>()
const emit = defineEmits<{ edit: [] }>()
const detectedModel = ref('')
const explicitModel = computed(() => props.session.options.model || props.session.activeModel || props.session.defaultModel || '')
const currentModel = computed(() => explicitModel.value || detectedModel.value)
const modelLabel = computed(() => [currentModel.value || '本机默认', props.session.options.effort].filter(Boolean).join(' · '))
const modelTitle = computed(() => {
  if (!props.session.options.model && currentModel.value) {
    return `当前模型：${modelLabel.value}（默认） · 切换模型与思考强度`
  }
  return `当前模型：${modelLabel.value} · 切换模型与思考强度`
})
watch([() => props.hostId, () => props.session.agent, () => props.trusted ? props.session.cwd : '', () => props.active, explicitModel, () => online(props.hostId)],
  ([host, agent, cwd, visible, known, ready], _, onCleanup) => {
    detectedModel.value = ''
    if (known || !visible || !ready || agent === 'shell') return
    const key = JSON.stringify([host, agent, cwd])
    if (defaultModels.has(key)) {
      detectedModel.value = defaultModels.get(key) || ''
      return
    }
    let stale = false
    onCleanup(() => { stale = true })
    let request = pendingModels.get(key)
    if (!request) {
      request = rpc<ModelInfo>(host, 'agent.models', { agent, cwd: cwd || undefined })
        .then(result => {
          const name = result.defaultModel || ''
          defaultModels.set(key, name || null)
          return name || null
        })
        .catch(() => null)
        .finally(() => pendingModels.delete(key))
      pendingModels.set(key, request)
    }
    request.then(name => { if (!stale && name) detectedModel.value = name })
  }, { immediate: true })
const unique = props.hostId + ':' + props.session.id
const cacheKey = 'draft/' + props.hostId + '/' + props.session.id
const field = ref<HTMLTextAreaElement>()
const file = ref<HTMLInputElement>()
const text = ref('')
const attachments = ref<string[]>([])
const { trigger: modeButton, open: selecting, toggle: toggleModes, close: closeModes, keydown: modeKey } = useChatMenu()
const sending = ref(false)
const dragDepth = ref(0)
const upload = ref<{ index: number; total: number }>()
const uploading = computed(() => !!upload.value)
const maxFiles = 16
const maxBytes = 96 * 1024
const encoder = new TextEncoder()
function textSize(value: string) { return encoder.encode(value.trim()).byteLength }
function sizeNotice(bytes: number) {
  if (bytes > maxBytes) return `正文超过 96 KiB，请减少 ${bytes - maxBytes} 字节`
  if (bytes >= maxBytes * .8) return `正文 ${(bytes / 1024).toFixed(1)} / 96 KiB`
  return ''
}
const size = computed(() => textSize(text.value))
const sizeHint = computed(() => sizeNotice(size.value))
const nearFileLimit = computed(() => attachments.value.length >= maxFiles * .8)
const canSend = computed(() => props.enabled && !sending.value && !uploading.value && size.value <= maxBytes &&
  attachments.value.length <= maxFiles && (size.value > 0 || attachments.value.length > 0))
const draftLoaded = ref(false)
const mode = ref<'steer' | 'queue' | 'interrupt'>('steer')
const modes = { steer: '尽快补充', queue: '排到下一轮', interrupt: '停止并发送' }
const suggestions = ref<Suggestion[]>([])
const selected = ref(0)
const active = computed(() => ['running', 'approval', 'question'].includes(props.session.status))
const offline = computed(() => !online(props.hostId))
const enterSends = computed(() => prefs.sendWithEnter && !mobile.value && !keyboardOpen.value)
const sendTitle = computed(() => enterSends.value ? '发送 · Enter，Shift + Enter 换行' : '发送 · Ctrl / ⌘ + Enter')
const placeholder = computed(() => {
  if (offline.value) return '离线草稿，连接恢复后手动发送'
  if (!controls(props.session)) return '接管会话后可以发送消息'
  if (active.value) return modes[mode.value] + '…'
  if (!enterSends.value) return '输入任务，回车换行，@ 引用项目文件'
  return '输入任务，@ 引用项目文件'
})
let compositionEnded = -Infinity
let searchId = 0
let timer: number
let edited = false
let disposed = false
let tokenStart = 0
let tokenEnd = 0

function save() {
  if (!edited) return
  const value = text.value || attachments.value.length ? { text: text.value, attachments: attachments.value } : null
  cache(cacheKey, value).catch(report)
}
function resize() {
  if (!field.value) return
  field.value.style.height = 'auto'
  field.value.style.height = Math.min(field.value.scrollHeight, 200) + 'px'
}
onMounted(async () => {
  const saved = await cached<Draft>(cacheKey).catch(() => null)
  draftLoaded.value = true
  if (disposed || edited || !saved) return
  text.value = saved.text
  attachments.value = saved.attachments || []
  nextTick(resize)
})
onBeforeUnmount(() => { disposed = true; clearTimeout(timer); save() })
watch([text, attachments], () => {
  edited = true
  clearTimeout(timer)
  timer = window.setTimeout(save, 300)
  nextTick(resize)
}, { deep: true })
watch(() => props.active, visible => {
  if (visible) nextTick(resize)
  else { dragDepth.value = 0; selecting.value = false }
})
watch(() => props.enabled, enabled => { if (!enabled) { dragDepth.value = 0; selecting.value = false } })
watch(mention, m => {
  if (m?.tab !== unique) return
  addAttachment(m.path)
  mention.value = undefined
  nextTick(() => field.value?.focus())
})
watch(active, running => { if (!running) { selecting.value = false; mode.value = 'steer' } })
function dismiss() { selecting.value = false; suggestions.value = []; searchId++ }
async function suggest(event?: Event) {
  if (touch.value && event instanceof InputEvent && event.isComposing) return
  const id = ++searchId
  const input = field.value
  if (!input) return
  selected.value = 0
  const prefix = text.value.slice(0, input.selectionStart)
  const match = prefix.match(/(?:^|\s)([@/])([^\s]*)$/)
  suggestions.value = []
  if (!match || offline.value) return
  const q = match[2]
  tokenEnd = input.selectionStart
  tokenStart = tokenEnd - q.length - 1
  const features = props.session.features
  if (match[1] === '/') {
    const commands = Array.from(new Set([...(features?.commands || []), ...(features?.skills || [])]))
    suggestions.value = commands.map(c => '/' + c.replace(/^\//, '')).filter(c => c.toLowerCase().includes(q.toLowerCase())).map(value => ({ value, title: value }))
    return
  }
  try {
    const results = await rpc<Search>(props.hostId, 'fs.search', { path: props.session.cwd, mode: 'name', q, limit: 30 })
    if (id === searchId) suggestions.value = results.hits.map(hit => ({ value: '@' + hit.relative, title: hit.relative, path: hit.path }))
  } catch (err) { if (q && id === searchId) report(err) }
}
function choose(item: Suggestion) {
  if (item.path && !addAttachment(item.path)) return
  text.value = text.value.slice(0, tokenStart) + item.value + ' ' + text.value.slice(tokenEnd)
  const pos = tokenStart + item.value.length + 1
  dismiss()
  nextTick(() => { field.value?.focus(); field.value?.setSelectionRange(pos, pos) })
}
function at() {
  if (!field.value) return
  const input = field.value
  const before = text.value.slice(0, input.selectionStart)
  const insertion = before && !/\s$/.test(before) ? ' @' : '@'
  text.value = before + insertion + text.value.slice(input.selectionEnd)
  const caret = before.length + insertion.length
  nextTick(() => { input.focus(); input.setSelectionRange(caret, caret); suggest() })
}
function dragEnter(event: DragEvent) {
  if (props.enabled && !uploading.value && event.dataTransfer?.types.includes('Files')) dragDepth.value++
}
function addAttachment(path: string) {
  if (attachments.value.includes(path)) return true
  const reserved = upload.value ? upload.value.total - upload.value.index + 1 : 0
  if (attachments.value.length + reserved >= maxFiles) {
    report(`每条消息最多 ${maxFiles} 个附件，请先移除部分附件。`)
    return false
  }
  attachments.value.push(path)
  return true
}
async function attach(files?: FileList | null) {
  dragDepth.value = 0
  const batch = Array.from(files || [])
  if (file.value) file.value.value = ''
  if (!batch.length || !props.enabled || uploading.value) return
  if (attachments.value.length + batch.length > maxFiles) {
    report(`每条消息最多 ${maxFiles} 个附件，本次未上传。`)
    return
  }
  try {
    for (const [i, f] of batch.entries()) {
      if (disposed || !props.enabled) break
      upload.value = { index: i + 1, total: batch.length }
      const p = await uploadAttachment(props.hostId, props.session.cwd, f)
      if (!disposed && !attachments.value.includes(p)) attachments.value.push(p)
    }
  } catch (error) { report(error) }
  finally { upload.value = undefined }
}
async function send() {
  if (!canSend.value) return
  dismiss()
  sending.value = true
  const content = text.value
  const paths = attachments.value.slice()
  try {
    await updateSession(props.hostId, props.session, 'send', { text: content, attachments: paths, mode: active.value ? mode.value : 'steer' })
    if (content === text.value) {
      text.value = ''
      attachments.value = attachments.value.filter(p => !paths.includes(p))
      save()
    }
  } catch (err) { report(err) }
  finally {
    sending.value = false
    // 触屏用户可能已收起键盘或开始编辑其他内容。
    if (!touch.value) field.value?.focus()
  }
}
function endComposition() { compositionEnded = performance.now() }
function keepInputFocus(event: MouseEvent) {
  // WebKit 会在 mousedown 后失焦并立即展开标题栏，导致 mouseup 落在另一个控件上。
  if (touch.value && document.activeElement === field.value && (event.target as Element).closest('button')) {
    event.preventDefault()
  }
}
function key(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return
  if (touch.value && event.key === 'Enter') {
    // Safari 可能先结束组词，再派发同一次选词的回车。
    if (performance.now() - compositionEnded < 50) {
      event.preventDefault()
      return
    }
    // iPad 的桌面网站也可能用软键盘。仅识别明确的实体回车键和组合键。
    const hardware = !keyboardOpen.value && (event.code === 'Enter' || event.code === 'NumpadEnter')
    if (!hardware && !event.metaKey && !event.ctrlKey) { dismiss(); return }
  }
  if (event.key === 'Escape') { dismiss(); return }
  if (suggestions.value.length) {
    if (['ArrowUp', 'ArrowDown'].includes(event.key)) {
      event.preventDefault()
      const n = suggestions.value.length
      selected.value = (selected.value + (event.key === 'ArrowDown' ? 1 : -1) + n) % n
      nextTick(() => field.value?.parentElement?.querySelector('.suggestions .chosen')?.scrollIntoView({ block: 'nearest' }))
      return
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      event.preventDefault()
      choose(suggestions.value[selected.value])
      return
    }
  }
  if (event.key === 'Enter' && !event.shiftKey && (event.metaKey || event.ctrlKey || enterSends.value)) {
    event.preventDefault()
    if (!event.repeat) send()
  }
}
const canRestore = computed(() => draftLoaded.value && !sending.value && !uploading.value)
const hasDraft = computed(() => !!text.value || !!attachments.value.length)
function restore(message: Message) {
  if (disposed || !canRestore.value) return
  dismiss()
  // 只恢复接入端明确记录的附件，不把正文中的 @路径 当成文件授权。
  const paths = message.attachments || []
  const suffix = paths.map(path => '\n@' + path).join('')
  text.value = suffix && message.text.endsWith(suffix) ? message.text.slice(0, -suffix.length) : message.text
  attachments.value = paths.slice()
  nextTick(() => {
    if (!props.active || !props.enabled) return
    field.value?.focus({ preventScroll: true })
    field.value?.setSelectionRange(text.value.length, text.value.length)
  })
}
defineExpose({ canRestore, hasDraft, restore })
const queued = ref<{ id: string; prior: string; text: string }>()
const saving = ref(false)
const queuedSize = computed(() => textSize(queued.value?.text || ''))
const queueCurrent = computed(() => props.session.queue.some(q => q.id === queued.value?.id && q.text === queued.value.prior))
const canSave = computed(() => props.enabled && !saving.value && queueCurrent.value && queuedSize.value > 0 &&
  queuedSize.value <= maxBytes && queued.value?.text.trim() !== queued.value?.prior)
async function saveQueued() {
  if (!canSave.value || !queued.value) return
  saving.value = true
  try {
    await updateSession(props.hostId, props.session, 'queue', { queueId: queued.value.id, text: queued.value.text.trim() })
    queued.value = undefined
  } catch (error) { report(error) }
  finally { saving.value = false }
}
</script>
<template>
  <div class="compose-area" @mousedown="keepInputFocus" @drop.prevent="attach($event.dataTransfer?.files)" @dragover.prevent
    @dragenter.prevent="dragEnter" @dragleave="dragDepth = Math.max(0, dragDepth - 1)" @dragend="dragDepth = 0">
    <div class="queue" v-if="session.queue.length">
      <div class="row" v-for="q in session.queue" :key="q.id">
        <span class="small muted">待发送</span><span class="grow ellipsis">{{ q.text }}</span>
        <button class="icon" title="编辑" aria-label="编辑排队消息" :disabled="!enabled" @click="queued = { id: q.id, prior: q.text, text: q.text }"><Pencil /></button>
        <button class="icon" title="取消排队" :disabled="!enabled" @click="updateSession(hostId, session, 'queue', { queueId: q.id, remove: true }).catch(report)"><X /></button>
      </div>
    </div>
    <div class="compose" @focusout="(e) => { if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)) dismiss() }">
      <div v-if="dragDepth" class="drop-hint row" role="status"><Paperclip />{{ attachments.length >= maxFiles ? '附件已达上限' : '松开以上传附件' }}</div>
      <div class="menu suggestions" v-if="suggestions.length">
        <button v-for="(item, index) in suggestions" :key="item.title" :class="{ chosen: index === selected }" @mousedown.prevent @click="choose(item)"><FileText /><span class="ellipsis">{{ item.title }}</span></button>
      </div>
      <div class="row wrap attachments" v-if="attachments.length">
        <button class="chip" v-for="path in attachments" :key="path" :title="path + ' · 移除'" @click="attachments = attachments.filter(p => p !== path)"><File /><span class="ellipsis">{{ basename(path) }}</span><X /></button>
      </div>
      <textarea v-model="text" ref="field" :rows="2" :placeholder="placeholder" aria-label="消息" :readonly="!enabled && !offline"
        :enterkeyhint="touch ? 'enter' : undefined" :autocapitalize="touch ? 'off' : undefined"
        @compositionstart="touch && dismiss()" @compositionend="endComposition"
        @input="suggest" @keydown="key" @paste="attach($event.clipboardData?.files)" />
      <input ref="file" type="file" multiple hidden @change="attach(file?.files)" />
      <div v-if="upload || sizeHint || nearFileLimit" class="compose-status row wrap small" role="status">
        <span v-if="upload" class="accent">正在上传附件 {{ upload.index }}/{{ upload.total }}</span>
        <span v-if="sizeHint" :class="size > maxBytes ? 'danger' : 'warning'">{{ sizeHint }}</span>
        <span v-if="nearFileLimit" :class="attachments.length > maxFiles ? 'danger' : 'warning'">附件 {{ attachments.length }}/{{ maxFiles }}{{ attachments.length >= maxFiles ? '，已达上限' : '' }}</span>
      </div>
      <div class="row toolbar">
        <button class="icon" title="上传附件" aria-label="上传附件" :disabled="!enabled || uploading || attachments.length >= maxFiles" @click="file?.click()"><LoaderCircle v-if="uploading" class="spin" /><Paperclip v-else /></button>
        <button class="icon" title="引用项目文件" aria-label="引用项目文件" :disabled="!enabled" @mousedown.prevent @click="at"><AtSign /></button>
        <div class="grow">
          <button class="row small muted model" :title="modelTitle" aria-label="切换模型与思考强度"
            :disabled="!canEdit || sending" @click="emit('edit')">
            <span class="ellipsis">{{ modelLabel }}</span><ChevronDown />
          </button>
        </div>
        <div class="modes" v-if="active" @keydown="modeKey">
          <button ref="modeButton" class="row small muted" aria-haspopup="menu" :aria-expanded="selecting" @click="toggleModes" :disabled="!enabled">{{ modes[mode] }}<ChevronDown /></button>
          <div v-if="selecting" class="menu" role="menu" aria-label="发送方式">
            <button v-for="(label,value) of modes" :key="value" role="menuitemradio" tabindex="-1" :aria-checked="mode === value" @click="mode = value; closeModes()">{{ label }}</button>
          </div>
        </div>
        <button class="icon stop" v-if="active" :disabled="!enabled" title="停止当前回合" aria-label="停止当前回合" @click="updateSession(hostId,session,'stop').catch(report)"><Square /></button>
        <button class="icon send" :disabled="!canSend" aria-label="发送" :title="sendTitle" @mousedown.prevent @click="send">
          <LoaderCircle v-if="sending" class="spin" /><ArrowUp v-else /><span v-if="touch">发送</span>
        </button>
      </div>
    </div>
  </div>
  <Modal v-if="queued" title="编辑排队消息" :busy="saving" @close="queued = undefined">
    <div class="stack">
      <textarea class="control queue-editor" v-model="queued.text" rows="6" autofocus aria-label="排队消息" :disabled="saving" />
      <p v-if="!queueCurrent && !saving" class="note warning">这条消息已发送、移除或更改，请重新核对队列。</p>
      <p v-if="sizeNotice(queuedSize)" class="small" :class="queuedSize > maxBytes ? 'danger' : 'warning'">{{ sizeNotice(queuedSize) }}</p>
    </div>
    <template #actions>
      <button class="btn" :disabled="saving" @click="queued = undefined">取消</button>
      <button class="btn primary" :disabled="!canSave" @click="saveQueued"><LoaderCircle v-if="saving" class="spin" />保存</button>
    </template>
  </Modal>
</template>
<style scoped>
.compose-area { max-width: 830px; width: 100%; min-width: 0; flex: none; margin: 0 auto; padding: 6px clamp(12px, 3vw, 28px) 16px; }
.compose { position: relative; background: var(--elevated); padding: 13px 13px 11px; border: 1px solid var(--outline); border-radius: 16px; box-shadow: 0 3px 14px #17294a0a, 0 1px 3px #17294a05; }
.compose:focus-within { border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-soft), var(--raised); }
.compose textarea { display: block; border: 0; background: none; resize: none; outline: none; width: 100%; min-height: 50px; padding: 0 3px; line-height: 1.6; font-size: var(--reading); }
.queue-editor { max-height: 40dvh; line-height: 1.6; }
.drop-hint { position: absolute; inset: 0; z-index: 51; pointer-events: none; justify-content: center; border: 2px dashed var(--accent); color: var(--accent); border-radius: inherit; background: color-mix(in srgb, var(--accent-soft) 90%, transparent); font-weight: 600; }
.compose-status { grid-column: 1 / -1; order: 1; margin: 3px; row-gap: 1px; }
.toolbar { margin-top: 7px; gap: 3px; }
.model { max-width: 100%; gap: 5px; padding: 6px 8px; background: var(--panel); border-radius: 8px; }
.model:enabled:hover { color: var(--text); background: var(--hover); }
.model svg { width: 13px; height: 13px; }
.toolbar .send { background: var(--primary); color: var(--on-primary); width: 33px; height: 33px; border-radius: 10px; }
.send svg { width: 19px; height: 19px; stroke-width: 2.2; }
.stop svg { width: 12px; height: 12px; fill: currentColor; }
.modes { position: relative; }
.modes > button { padding: 5px 4px; gap: 4px; }
.modes .menu { right: 0; bottom: calc(100% + 5px); }
.modes [aria-checked=true] { color: var(--accent); background: var(--accent-soft); }
.suggestions { bottom: calc(100% + 6px); left: 0; right: 0; max-height: 240px; max-width: none; }
.suggestions .chosen { background: var(--active); }
.attachments { margin-bottom: 8px; max-height: 84px; overflow: auto; }
.attachments .chip { max-width: min(95%, 220px); padding: 5px 7px; }
.chip svg { width: 13px; height: 13px; }
.queue { padding: 0 7px 3px; max-height: 105px; overflow: auto; }
html[data-density=compact]:not([data-touch]) .compose-area { padding-block: 3px 8px; }
html[data-density=compact]:not([data-touch]) .compose { padding-block: 8px 7px; }
html[data-density=compact]:not([data-touch]) .toolbar { margin-top: 3px; }
@media (max-width:760px) {
  .compose-area { padding: 5px 9px 9px; }
  .compose { padding: 10px 9px 7px; }
  .compose textarea { font-size: 16px; min-height: 36px; }
  .toolbar { margin-top: 3px; }
}
html[data-touch] .compose-area { container-type: inline-size; }
html[data-touch] .compose textarea {
  font-size: max(16px, calc(16px / var(--zoom)), var(--reading));
  min-height: 1.6em;
  max-height: clamp(1.6em, 24cqh, 200px);
  overscroll-behavior: contain;
}
html[data-touch] .toolbar .icon, html[data-touch] .queue .icon { width: 42px; height: 42px; }
html[data-touch] .model, html[data-touch] .modes > button, html[data-touch] .attachments .chip { min-height: 40px; }
html[data-touch] .toolbar .send { gap: 4px; }
.send span { display: none; }
@container session (max-width: 500px) {
  .compose-area { padding: 4px 7px 7px; }
  .compose { padding: 8px 6px 5px; }
}
@container (min-width: 380px) {
  html[data-touch] .toolbar .send { width: auto; padding-inline: 12px; font-weight: 500; }
  .send span { display: inline; }
}
@container (max-width: 330px) {
  .toolbar { gap: 1px; }
  html[data-touch] .toolbar .icon { width: 36px; }
}
html[data-touch] .suggestions { max-height: clamp(56px, 35cqh, 240px); }
@container session (max-height: 420px) {
  .compose-area { padding-block: 3px 5px; }
  .compose { padding-block: 6px 4px; }
  .toolbar { margin-top: 2px; }
  .queue, .attachments { max-height: 44px; }
}
/* 横屏软键盘上方只剩几行时，把操作按钮放到输入框右侧，给文件候选留出一整行。 */
@container session (min-width: 480px) and (max-height: 220px) {
  .compose-area { padding: 2px 6px 4px; }
  .compose {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(260px, 45cqw, 340px);
    align-items: center;
    gap: 3px 6px;
    padding: 4px 6px;
  }
  .toolbar { margin-top: 0; }
  .modes ~ .send span { display: none; }
  .attachments { grid-column: 1 / -1; margin: 0; flex-wrap: nowrap; }
  .attachments .chip { flex: none; }
  .compose:has(.suggestions) .attachments { display: none; }
}
</style>
