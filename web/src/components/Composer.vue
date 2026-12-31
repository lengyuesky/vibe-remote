<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ArrowUp, AtSign, ChevronDown, File, FileText, LoaderCircle, Paperclip, Pencil, Square, X } from 'lucide-vue-next'
import { cache, cached, rpc } from '../bridge'
import { mention } from '../bench'
import { online, updateSession } from '../catalog'
import { basename, controls, mobile, prefs, report } from '../ui'
import type { Session } from '../groups'
import type { Search } from '../workspace/types'
import { uploadAttachment } from '../workspace/files'

type Suggestion = { value: string; title: string; path?: string }
type Draft = { text: string; attachments: string[] }
const props = defineProps<{ hostId: string; session: Session; active: boolean; enabled: boolean; canEdit: boolean }>()
const emit = defineEmits<{ edit: [] }>()
const modelLabel = computed(() => [props.session.options.model || '本机默认', props.session.options.effort].filter(Boolean).join(' · '))
const unique = props.hostId + ':' + props.session.id
const cacheKey = 'draft/' + props.hostId + '/' + props.session.id
const field = ref<HTMLTextAreaElement>()
const file = ref<HTMLInputElement>()
const text = ref('')
const attachments = ref<string[]>([])
const selecting = ref(false)
const sending = ref(false)
const uploading = ref(false)
const mode = ref<'steer' | 'queue' | 'interrupt'>('steer')
const modes = { steer: '尽快补充', queue: '排到下一轮', interrupt: '停止并发送' }
const suggestions = ref<Suggestion[]>([])
const selected = ref(0)
const active = computed(() => ['running', 'approval', 'question'].includes(props.session.status))
const offline = computed(() => !online(props.hostId))
const placeholder = computed(() => {
  if (offline.value) return '离线草稿，连接恢复后手动发送'
  if (!controls(props.session)) return '接管会话后可以发送消息'
  if (active.value) return modes[mode.value] + '…'
  return '输入任务，@ 引用项目文件'
})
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
watch(() => props.active, visible => { if (visible) nextTick(resize) })
watch(mention, m => {
  if (m?.tab !== unique) return
  if (!attachments.value.includes(m.path)) attachments.value.push(m.path)
  mention.value = undefined
  nextTick(() => field.value?.focus())
})
watch(active, running => { if (!running) { selecting.value = false; mode.value = 'steer' } })
function dismiss() { selecting.value = false; suggestions.value = []; searchId++ }
async function suggest() {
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
  text.value = text.value.slice(0, tokenStart) + item.value + ' ' + text.value.slice(tokenEnd)
  if (item.path && !attachments.value.includes(item.path)) attachments.value.push(item.path)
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
async function attach(files?: FileList | null) {
  if (!files?.length || !props.enabled || uploading.value) return
  uploading.value = true
  try {
    for (const f of Array.from(files)) {
      const p = await uploadAttachment(props.hostId, props.session.cwd, f)
      if (!disposed && !attachments.value.includes(p)) attachments.value.push(p)
    }
  } catch (error) { report(error) }
  finally { uploading.value = false; if (file.value) file.value.value = '' }
}
async function send() {
  if (!props.enabled || sending.value || uploading.value || (!text.value.trim() && !attachments.value.length)) return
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
  finally { sending.value = false; field.value?.focus() }
}
function key(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return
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
  if (event.key === 'Enter' && !event.shiftKey && (event.metaKey || event.ctrlKey || (prefs.sendWithEnter && !mobile.value))) {
    event.preventDefault()
    send()
  }
}
function editQueued(id: string, prior: string) {
  const next = prompt('编辑排队消息', prior)?.trim()
  if (next && next !== prior) updateSession(props.hostId, props.session, 'queue', { queueId: id, text: next }).catch(report)
}
</script>
<template>
  <div class="compose-area" @drop.prevent="attach($event.dataTransfer?.files)" @dragover.prevent>
    <div class="queue" v-if="session.queue.length">
      <div class="row" v-for="q in session.queue" :key="q.id">
        <span class="small muted">待发送</span><span class="grow ellipsis">{{ q.text }}</span>
        <button class="icon" title="编辑" :disabled="!enabled" @click="editQueued(q.id,q.text)"><Pencil /></button>
        <button class="icon" title="取消排队" :disabled="!enabled" @click="updateSession(hostId, session, 'queue', { queueId: q.id, remove: true }).catch(report)"><X /></button>
      </div>
    </div>
    <div class="compose" @focusout="(e) => { if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)) dismiss() }">
      <div class="menu suggestions" v-if="suggestions.length">
        <button v-for="(item, index) in suggestions" :key="item.title" :class="{ chosen: index === selected }" @mousedown.prevent @click="choose(item)"><FileText /><span class="ellipsis">{{ item.title }}</span></button>
      </div>
      <div class="row wrap attachments" v-if="attachments.length">
        <button class="chip" v-for="path in attachments" :key="path" :title="path + ' · 移除'" @click="attachments = attachments.filter(p => p !== path)"><File /><span class="ellipsis">{{ basename(path) }}</span><X /></button>
      </div>
      <textarea v-model="text" ref="field" :rows="2" :placeholder="placeholder" aria-label="消息" :readonly="!enabled && !offline" @input="suggest" @keydown="key" @paste="attach($event.clipboardData?.files)" />
      <input ref="file" type="file" multiple hidden @change="attach(file?.files)" />
      <div class="row toolbar">
        <button class="icon" title="上传附件" aria-label="上传附件" :disabled="!enabled || uploading" @click="file?.click()"><LoaderCircle v-if="uploading" class="spin" /><Paperclip v-else /></button>
        <button class="icon" title="引用项目文件" aria-label="引用项目文件" :disabled="!enabled" @click="at"><AtSign /></button>
        <div class="grow">
          <button class="row small muted model" :title="modelLabel + ' · 切换模型与思考强度'" aria-label="切换模型与思考强度"
            :disabled="!canEdit || sending" @click="emit('edit')">
            <span class="ellipsis">{{ modelLabel }}</span><ChevronDown />
          </button>
        </div>
        <div class="modes" v-if="active">
          <button class="row small muted" @click="selecting = !selecting" :disabled="!enabled">{{ modes[mode] }}<ChevronDown /></button>
          <div v-if="selecting" class="menu"><button v-for="(label,value) of modes" :key="value" @click="mode = value; selecting = false">{{ label }}</button></div>
        </div>
        <button class="icon stop" v-if="active" :disabled="!enabled" title="停止当前回合" aria-label="停止当前回合" @click="updateSession(hostId,session,'stop').catch(report)"><Square /></button>
        <button class="icon send" :disabled="!enabled || uploading || sending || (!text.trim() && !attachments.length)" aria-label="发送" title="发送" @click="send"><LoaderCircle v-if="sending" class="spin" /><ArrowUp v-else /></button>
      </div>
    </div>
  </div>
</template>
<style scoped>
.compose-area { max-width: 830px; width: 100%; min-width: 0; flex: none; margin: 0 auto; padding: 6px clamp(12px, 3vw, 28px) 16px; }
.compose { position: relative; background: var(--elevated); padding: 12px 12px 10px; border: 1px solid color-mix(in srgb, var(--muted), var(--border) 80%); border-radius: 14px; box-shadow: 0 3px 9px #07162606; }
.compose:focus-within { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); }
textarea { display: block; border: 0; background: none; resize: none; outline: none; width: 100%; min-height: 50px; padding: 0 3px; line-height: 1.6; font-size: var(--reading); }
.toolbar { margin-top: 7px; gap: 3px; }
.model { max-width: 100%; gap: 3px; padding: 6px; }
.model:enabled:hover { color: var(--text); background: var(--hover); }
.model svg { width: 13px; height: 13px; }
.toolbar .send { background: var(--primary); color: var(--on-primary); width: 31px; height: 31px; border-radius: 9px; }
.send svg { width: 19px; height: 19px; stroke-width: 2.2; }
.stop svg { width: 12px; height: 12px; fill: currentColor; }
.modes { position: relative; }
.modes > button { padding: 5px 4px; gap: 4px; }
.modes .menu { right: 0; bottom: calc(100% + 5px); }
.suggestions { bottom: calc(100% + 6px); left: 0; right: 0; max-height: 240px; max-width: none; }
.suggestions .chosen { background: var(--active); }
.attachments { margin-bottom: 8px; max-height: 84px; overflow: auto; }
.attachments .chip { max-width: min(95%, 220px); padding: 5px 7px; }
.chip svg { width: 13px; height: 13px; }
.queue { padding: 0 7px 3px; max-height: 105px; overflow: auto; }
@media (max-width:760px) {
  .compose-area { padding: 5px 9px 9px; }
  .compose { padding: 10px 9px 7px; }
  textarea { font-size: 16px; min-height: 36px; }
  .toolbar { margin-top: 3px; }
}
</style>
