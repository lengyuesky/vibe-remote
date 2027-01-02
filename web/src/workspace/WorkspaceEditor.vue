<script setup lang="ts">
import { Compartment, EditorState, Prec } from '@codemirror/state'
import { EditorView, keymap } from '@codemirror/view'
import { indentUnit, LanguageDescription } from '@codemirror/language'
import { indentWithTab } from '@codemirror/commands'
import { languages } from '@codemirror/language-data'
import { oneDark } from '@codemirror/theme-one-dark'
import { basicSetup } from 'codemirror'
import { ArrowDownToLine, ChevronDown, ChevronUp, Columns2, Copy, FileCode2, FileSymlink, LoaderCircle, RefreshCw, Save, WrapText, X } from 'lucide-vue-next'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { rpc } from '../bridge'
import Modal from '../components/Modal.vue'
import { alertUser, bytes, copyText, errorText, mobile, prefs, theme } from '../ui'
import { parseDiff } from './diff'
import { download, receive, upload } from './files'
import type { WorkspaceDoc } from './types'

const props = defineProps<{ hostId: string; doc: WorkspaceDoc }>()
const emit = defineEmits<{ dirty: [value: boolean]; open: [doc: WorkspaceDoc] }>()
const editorRoot = ref<HTMLElement>()
const image = ref('')
const binary = ref(false)
const loading = ref(false)
const saving = ref(false)
const error = ref('')
const progress = ref('')
const mode = ref('')
const conflict = ref(false)
const external = shallowRef<string>()
const source = shallowRef<string>()
const changed = ref(false)
const confirmReload = ref(false)
const delta = ref('')
const location = ref('')
const panel = ref<HTMLDivElement>()
const diff = computed(() => props.doc.kind === 'diff')
const defaultWrap = computed(() => diff.value ? prefs.gitWrap : prefs.editorWrap)
const wrapped = ref(defaultWrap.value)
const panelWidth = ref(0)
let measure: ResizeObserver | undefined
const split = computed(() => prefs.gitDiff === 'split' && !mobile.value && panelWidth.value >= 640)
const patch = computed(() => parseDiff(delta.value))
const lines = computed(() => split.value ? patch.value.split : patch.value.unified)
const hunk = ref(-1)
watch(delta, () => { hunk.value = -1 })
const mime: Record<string, string> = {
  jpg: 'image/jpeg', jpeg: 'image/jpeg', webp: 'image/webp', png: 'image/png', gif: 'image/gif', avif: 'image/avif',
}
const coloring = new Compartment()
const wrapping = new Compartment()
const indentation = new Compartment()
const grammar = new Compartment()
const lifetime = new AbortController()
const editor = shallowRef<EditorView>()
const maxSize = 8 * 1024 * 1024
let version: string | undefined
let timer = 0
let syncing = false
let queuedDiff = false
let original: Blob | undefined
let bom = false
let separator = '\n'

watch(changed, value => emit('dirty', value))
watch(theme, value => editor.value?.dispatch({ effects: coloring.reconfigure(value === 'dark' ? oneDark : []) }))
watch(defaultWrap, value => { wrapped.value = value })
watch(wrapped, value => editor.value?.dispatch({ effects: wrapping.reconfigure(value ? EditorView.lineWrapping : []) }))
watch(() => prefs.editorIndent, value => editor.value?.dispatch({ effects: indentation.reconfigure(indent(value)) }))
watch([() => prefs.editorSize, () => prefs.editorLines], () => editor.value?.requestMeasure(), { flush: 'post' })
watch(() => props.doc.line, line => goTo(line))
watch(() => props.doc, doc => { if (doc.kind === 'diff') refreshDiff() })

function indent(width: number) {
  return [EditorState.tabSize.of(width), indentUnit.of(' '.repeat(width))]
}

function goTo(n?: number) {
  const view = editor.value
  if (!view || !n) return
  const line = view.state.doc.line(Math.max(1, Math.min(view.state.doc.lines, n)))
  view.dispatch({ selection: { anchor: line.from }, effects: EditorView.scrollIntoView(line.from, { y: 'center' }) })
}

function createEditor(text: string) {
  if (!editorRoot.value) return
  const description = LanguageDescription.matchFilename(languages, props.doc.name)
  mode.value = description?.name || '纯文本'
  const view = new EditorView({
    parent: editorRoot.value,
    doc: text,
    extensions: [
      basicSetup,
      EditorState.lineSeparator.of(separator),
      EditorView.contentAttributes.of({ 'aria-label': '代码编辑器', spellcheck: 'false', autocapitalize: 'off', autocorrect: 'off' }),
      coloring.of(theme.value === 'dark' ? oneDark : []),
      wrapping.of(wrapped.value ? EditorView.lineWrapping : []),
      indentation.of(indent(prefs.editorIndent)),
      grammar.of([]),
      keymap.of([indentWithTab]),
      Prec.high(keymap.of([{ key: 'Mod-s', run: () => { save(); return true } }])),
      EditorView.updateListener.of(update => {
        if (update.docChanged) changed.value = update.state.sliceDoc() !== source.value
        if (update.selectionSet || update.docChanged) {
          const pos = update.state.selection.main.head
          const line = update.state.doc.lineAt(pos)
          location.value = line.number + ' 行 ' + (pos - line.from + 1) + ' 列'
        }
      }),
    ],
  })
  editor.value = view
  description?.load().then(support => {
    if (view === editor.value) view.dispatch({ effects: grammar.reconfigure(support) })
  }).catch(() => { mode.value = '纯文本' })
  goTo(props.doc.line)
}

function release() {
  editor.value?.destroy()
  editor.value = undefined
  if (image.value) URL.revokeObjectURL(image.value)
  image.value = ''
}

function transferring(done: number, total: number) { progress.value = bytes(done) + ' / ' + bytes(total) }

async function refreshDiff() {
  if (syncing) {
    queuedDiff = true
    return
  }
  syncing = true
  queuedDiff = false
  const doc = props.doc
  try {
    const result = await rpc<{ text: string }>(props.hostId, 'git.diff', {
      path: doc.project, file: doc.file, staged: doc.staged,
    })
    if (queuedDiff || doc !== props.doc) return
    delta.value = result.text
    error.value = ''
  } catch (e) {
    if (!queuedDiff && doc === props.doc) error.value = errorText(e)
  } finally {
    syncing = false
    // 读取期间的多次重开或手动刷新只补读最后一次。
    if (queuedDiff && diff.value && !lifetime.signal.aborted) refreshDiff()
  }
}

async function load() {
  if (loading.value || saving.value) return
  confirmReload.value = false
  loading.value = true
  error.value = ''
  try {
    if (diff.value) return await refreshDiff()
    const file = await receive(props.hostId, props.doc.path, {
      max: maxSize, signal: lifetime.signal, onProgress: transferring,
    })
    const bytes = await file.blob.arrayBuffer()
    const mimeType = mime[props.doc.name.split('.').pop()?.toLowerCase() || '']
    if (lifetime.signal.aborted) return
    release()
    version = file.version
    original = file.blob
    external.value = undefined
    conflict.value = false
    changed.value = false
    binary.value = false
    source.value = undefined
    if (mimeType) {
      image.value = URL.createObjectURL(file.blob.slice(0, file.blob.size, mimeType))
      return
    }
    const raw = new Uint8Array(bytes)
    if (raw.includes(0)) { binary.value = true; return }
    let text: string
    try { text = new TextDecoder('utf-8', { fatal: true }).decode(raw) }
    catch { binary.value = true; return }
    bom = raw[0] === 0xef && raw[1] === 0xbb && raw[2] === 0xbf
    separator = text.includes('\r\n') && !text.replaceAll('\r\n', '').includes('\n') ? '\r\n' : '\n'
    source.value = text
    await nextTick()
    createEditor(text)
  } catch (e) { error.value = errorText(e) }
  finally { loading.value = false; progress.value = '' }
}

function contents(text: string) {
  return new Blob([bom ? '\ufeff' : '', text], { type: 'text/plain;charset=utf-8' })
}

async function save() {
  if (!editor.value || !changed.value || !version || saving.value || loading.value) return
  saving.value = true
  error.value = ''
  const text = editor.value.state.sliceDoc()
  const file = contents(text)
  try {
    const result = await upload(props.hostId, props.doc.path, file, {
      version, onProgress: done => transferring(done, file.size),
    })
    version = result.version
    original = file
    source.value = text
    changed.value = editor.value?.state.sliceDoc() !== text
    conflict.value = false
    external.value = undefined
    alertUser('已保存 ' + props.doc.name)
  } catch (e) {
    error.value = errorText(e)
    conflict.value = true
  } finally { saving.value = false; progress.value = '' }
}

async function compare() {
  try {
    const file = await receive(props.hostId, props.doc.path, { max: maxSize, signal: lifetime.signal })
    external.value = await file.blob.text()
  } catch (e) { error.value = errorText(e) }
}

async function downloadFile() {
  if (editor.value) { download(contents(editor.value.state.sliceDoc()), props.doc.name); return }
  if (original) { download(original, props.doc.name); return }
  loading.value = true
  try {
    const file = await receive(props.hostId, props.doc.path, { onProgress: transferring, signal: lifetime.signal })
    download(file.blob, props.doc.name)
  } catch (e) { error.value = errorText(e) }
  finally { loading.value = false; progress.value = '' }
}

function jump(step: number) {
  const count = patch.value.hunks.length
  if (!count) return
  const from = hunk.value < 0 && step < 0 ? 0 : hunk.value
  hunk.value = (from + count + step) % count
  panel.value?.querySelector(`[data-hunk="${hunk.value}"]`)?.scrollIntoView({ block: 'start', inline: 'nearest' })
}

function openFile() {
  const { project, path, name } = props.doc
  emit('open', { kind: 'file', project, path, name, line: patch.value.hunks[hunk.value] })
}

function beforeUnload(event: BeforeUnloadEvent) {
  if (changed.value) event.preventDefault()
}

onMounted(() => {
  window.addEventListener('beforeunload', beforeUnload)
  load()
  if (diff.value && panel.value) {
    measure = new ResizeObserver(([entry]) => {
      if (entry.contentRect.width) panelWidth.value = entry.contentRect.width
    })
    measure.observe(panel.value)
    timer = window.setInterval(() => {
      if (!syncing && prefs.gitRefresh === 'auto' && !document.hidden && panel.value?.getClientRects().length) refreshDiff()
    }, 4000)
  }
})
onBeforeUnmount(() => {
  measure?.disconnect()
  clearInterval(timer)
  lifetime.abort()
  release()
  window.removeEventListener('beforeunload', beforeUnload)
})
defineExpose({ save })
</script>

<template>
  <div ref="panel" class="workspace-editor">
    <header class="row">
      <FileCode2 class="subtle" />
      <span class="ellipsis grow mono" :title="doc.path">{{ doc.file || doc.name }}</span>
      <LoaderCircle v-if="loading || saving" class="spin subtle" />
      <template v-if="diff">
        <button class="icon" title="上一处变更" aria-label="上一处变更" :disabled="!patch.hunks.length" @click="jump(-1)"><ChevronUp /></button>
        <small v-if="patch.hunks.length" class="hunk-count muted" aria-live="polite">{{ hunk < 0 ? '–' : hunk + 1 }}/{{ patch.hunks.length }}</small>
        <button class="icon" title="下一处变更" aria-label="下一处变更" :disabled="!patch.hunks.length" @click="jump(1)"><ChevronDown /></button>
        <button class="icon" title="打开原文件" aria-label="打开原文件" @click="openFile"><FileSymlink /></button>
      </template>
      <button class="icon" title="复制完整路径" aria-label="复制完整路径" @click="copyText(doc.path)"><Copy /></button>
      <button class="icon" title="从磁盘重新加载" aria-label="重新加载" :disabled="loading || saving" @click="changed ? confirmReload = true : load()"><RefreshCw /></button>
      <button v-if="editor || diff" class="icon" :class="{ on: wrapped }" title="自动换行" aria-label="自动换行" @click="wrapped = !wrapped"><WrapText /></button>
      <button v-if="!diff" class="icon" title="下载当前内容" aria-label="下载当前内容" :disabled="loading" @click="downloadFile"><ArrowDownToLine /></button>
      <button v-if="editor" class="btn small" :class="{ primary: changed }" :disabled="loading || saving || !changed" @click="save"><Save />保存</button>
    </header>
    <div v-if="error" class="note error row wrap">
      <span class="grow">{{ error }}</span>
      <button v-if="conflict" class="btn small" @click="compare"><Columns2 />查看磁盘版本</button>
    </div>
    <div v-if="diff && delta" class="diff mono" :class="{ wrapped }">
      <div class="diff-body" :class="{ split }" :style="{ '--digits': patch.digits + 'ch' }">
        <template v-for="(row, n) in lines" :key="n">
          <div v-if="'full' in row" class="full" :class="row.kind" :data-hunk="row.hunk" :aria-current="row.hunk === hunk || undefined">{{ row.full || ' ' }}</div>
          <template v-else>
            <div v-for="(line, side) in row.cells" :key="side" class="diff-line" :class="line?.kind">
              <span v-if="!split || side === 0" class="number old" aria-hidden="true">{{ line?.old }}</span>
              <span v-if="!split || side === 1" class="number new" aria-hidden="true">{{ line?.next }}</span>
              <span v-if="line" class="content">
                <template v-if="line.parts">
                  <template v-for="(part, i) in line.parts" :key="i">
                    <mark v-if="part.changed">{{ part.text }}</mark><template v-else>{{ part.text }}</template>
                  </template>
                </template>
                <template v-else>{{ line.text }}</template>
                <span v-if="line.marker" class="marker muted">{{ line.marker }}</span>
              </span>
            </div>
          </template>
        </template>
      </div>
    </div>
    <div v-else-if="diff && !loading && !error" class="empty muted">该文件没有可显示的变更</div>
    <div v-else-if="image" class="preview"><img :src="image" :alt="doc.name" @error="error = '无法显示此图片'" /></div>
    <div v-else-if="binary" class="empty"><p>二进制文件或其他编码</p><button class="btn" @click="downloadFile">下载文件</button></div>
    <div v-show="source !== undefined" class="panes" :style="{ '--editor-size': prefs.editorSize + 'px' }">
      <div ref="editorRoot" class="code" :class="{ 'hide-numbers': !prefs.editorLines }" />
      <div v-if="external !== undefined" class="disk">
        <div class="row"><span class="grow">磁盘版本 · 只读</span><button class="icon" aria-label="关闭磁盘版本" @click="external = undefined"><X /></button></div>
        <pre>{{ external }}</pre>
      </div>
    </div>
    <footer class="row muted small">
      <span class="ellipsis grow">{{ progress || (changed ? '未保存' : '') }}</span>
      <template v-if="editor"><span>{{ location }}</span><span>{{ separator === '\n' ? 'LF' : 'CRLF' }}</span><span>UTF-8</span><span>{{ mode }}</span></template>
      <span v-if="diff">{{ doc.staged ? '已暂存' : '工作区' }}</span>
    </footer>
  </div>
  <Modal v-if="confirmReload" title="重新加载文件" :width="400" @close="confirmReload = false">
    <p>重新加载将放弃“{{ doc.name }}”未保存的修改，确定继续吗？</p>
    <template #actions>
      <button class="btn" autofocus @click="confirmReload = false">取消</button>
      <button class="btn danger" @click="load">放弃修改并重新加载</button>
    </template>
  </Modal>
</template>

<style scoped>
.workspace-editor { display:flex; flex-direction:column; width:100%; height:100%; min-width:0; min-height:0; background:var(--surface); }
header, footer { flex:none; padding:5px 10px; border-bottom:1px solid var(--border); gap:4px; font-size:12px; }
header { overflow-x:auto; }
header > span { margin-left: 3px; }
.hunk-count { font-variant-numeric:tabular-nums; white-space:nowrap; }
footer { border:0; border-top:1px solid var(--border); gap:15px; margin-top:auto; padding-block:3px; font-variant-numeric: tabular-nums; }
.panes, .code, .disk { display:flex; flex:1; min-width:0; min-height:0; overflow:hidden; }
.disk { flex-direction:column; border-left:1px solid var(--border); }
.disk .row { padding: 4px 10px; border-bottom:1px solid var(--border); color:var(--muted); }
.disk pre { overflow:auto; padding:8px; font-size:var(--editor-size); }
.code :deep(.cm-editor) { flex:1; min-width:0; height:100%; background:var(--surface); color:var(--text); outline:none; }
.code :deep(.cm-scroller) { font-family:var(--mono); font-size:var(--editor-size); line-height:1.65; }
/* CodeMirror 的 .cm-gutter 使用 display:flex !important。保留其余折叠栏。 */
.code.hide-numbers :deep(.cm-lineNumbers) { display:none !important; }
.code :deep(.cm-gutters) { background:var(--panel); color:var(--subtle); border-color:var(--border); }
.code :deep(.cm-activeLine), .code :deep(.cm-activeLineGutter) { background:color-mix(in srgb,var(--hover),transparent 35%); }
.code :deep(.cm-panel) { background:var(--panel); color:var(--text); }
.code :deep(.cm-content) { caret-color:var(--accent); }
.preview { flex:1; min-height:0; display:grid; place-items:center; padding:20px; overflow:auto; }
.preview img { max-width:100%; max-height:100%; }
.diff { flex:1; min-width:0; overflow:auto; white-space:pre; line-height:1.65; tab-size:4; font-size:var(--reading); }
.diff-body { min-width:100%; width:max-content; }
.diff-body > div { color:var(--muted); }
.full { padding:0 14px; }
.diff-line { display:flex; min-width:0; }
.number { flex:none; width:calc(var(--digits) + 1.2em); padding:0 .6em; text-align:right; font-variant-numeric:tabular-nums; user-select:none; color:var(--subtle); border-right:1px solid var(--border); }
.content { min-width:0; padding-inline:8px 14px; }
.marker { display:block; font-style:italic; }
.diff mark { color:inherit; background:color-mix(in srgb,currentColor 23%,transparent); border-radius:2px; }
.diff-body.split { display:grid; grid-template-columns:1fr 1fr; column-gap:1px; background:linear-gradient(var(--border),var(--border)) center/1px 100% no-repeat; }
.split > .full { grid-column:1/-1; background:var(--surface); }
.diff.wrapped { white-space:pre-wrap; overflow-wrap:anywhere; }
.diff.wrapped .diff-body { width:100%; grid-template-columns:repeat(2,minmax(0,1fr)); }
.diff .added { background:color-mix(in srgb,var(--success),transparent 87%); color:var(--success); }
.diff .removed { background:color-mix(in srgb,var(--danger),transparent 88%); color:var(--danger); }
.diff .hunk { background:var(--accent-soft); color:var(--accent); }
.diff .hunk[aria-current] { box-shadow:inset 3px 0 var(--accent); background:var(--active); }
.diff .filename { color:var(--text); }
@media(max-width:760px) { .panes { flex-direction:column; } .disk { border-top:1px solid var(--border); } }
html[data-touch] header { gap:0; padding:2px 5px; }
html[data-touch] header .btn { min-height:40px; }
html[data-touch] .code :deep(.cm-scroller) { font-size:max(16px, calc(16px / var(--zoom)), var(--editor-size)); }
html[data-keyboard] footer { display:none; }
</style>
