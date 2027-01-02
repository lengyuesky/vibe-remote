<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowReactive } from 'vue'
import {
  ArrowDownToLine, AtSign, Braces, ChevronDown, ChevronRight, CodeXml, Copy, Ellipsis, File,
  FilePlus2, FileText, Folder, FolderOpen, FolderPlus, Image, Link2, LoaderCircle, RefreshCw, Upload,
} from 'lucide-vue-next'
import { rpc } from '../bridge'
import Modal from '../components/Modal.vue'
import { alertUser, basename, bytes, copyText, errorText, report, touch } from '../ui'
import { childPath, download, receive, upload } from './files'
import type { Entry, Listing, WorkspaceDoc } from './types'

const props = defineProps<{ hostId: string; path: string }>()
const emit = defineEmits<{ open: [doc: WorkspaceDoc]; mention: [path: string] }>()
const expanded = shallowReactive(new Set<string>([props.path]))
const pending = shallowReactive(new Set<string>())
const listing = shallowReactive(new Map<string, Listing>())
const error = ref('')
const selected = ref<string>()
const progress = ref('')
const fileInput = ref<HTMLInputElement>()
const create = ref<'file' | 'folder'>()
const name = ref('')
const destination = ref(props.path)
const creating = ref(false)
const createError = ref('')
const menu = ref<{ row: Entry; left: number; top: number }>()
const popup = ref<HTMLElement>()
const lifetime = new AbortController()

interface Row extends Entry { depth: number; parent: string; more?: boolean }
const rows = computed(() => {
  const output: Row[] = []
  function append(folder: string, parents: string[]) {
    const page = listing.get(folder)
    if (!page || parents.includes(folder) || parents.length > 64) return
    for (const item of page.entries) {
      output.push({ ...item, depth: parents.length, parent: folder })
      if (expanded.has(item.path) && item.dir) append(item.path, [...parents, folder])
    }
    if (page.total > page.entries.length) {
      output.push({ path: folder, dir: true, name: '加载更多', depth: parents.length, parent: folder, link: false, more: true })
    }
  }
  append(props.path, [])
  return output
})

async function load(path: string, more = false) {
  if (pending.has(path)) return
  pending.add(path)
  error.value = ''
  try {
    const earlier = more ? listing.get(path)?.entries || [] : []
    const page = await rpc<Listing>(props.hostId, 'fs.list', { path, offset: earlier.length })
    listing.set(path, { ...page, entries: earlier.concat(page.entries) })
  } catch (reason) { error.value = errorText(reason) }
  finally { pending.delete(path) }
}

async function refresh() {
  await load(props.path)
  const folders = rows.value.filter(row => row.dir && expanded.has(row.path) && !row.more)
  for (const folder of folders) await load(folder.path)
}

function open(row: Row) {
  if (row.more) { load(row.path, true); return }
  selected.value = row.path
  if (row.dir) {
    if (expanded.has(row.path)) expanded.delete(row.path)
    else { expanded.add(row.path); load(row.path) }
  } else emit('open', { name: row.name, path: row.path, kind: 'file', project: props.path })
}

async function context(event: MouseEvent, row: Entry) {
  menu.value = { row, left: 0, top: 0 }
  await nextTick()
  if (!menu.value || !popup.value) return
  if (!touch.value) {
    const rect = popup.value.getBoundingClientRect()
    // Teleport 后由遮罩单独应用 zoom。先在视口坐标内限制边界，再换算为遮罩内的 CSS 坐标。
    const zoom = Number(getComputedStyle(popup.value).getPropertyValue('--zoom')) || 1
    menu.value.left = Math.max(4, Math.min(innerWidth - rect.width - 6, event.clientX)) / zoom
    menu.value.top = Math.max(4, Math.min(innerHeight - rect.height - 6, event.clientY)) / zoom
  }
  popup.value.focus({ preventScroll: true })
}

function startCreate(type: 'file' | 'folder', folder: string) {
  destination.value = folder
  name.value = ''
  createError.value = ''
  create.value = type
}

async function add() {
  if (creating.value) return
  creating.value = true
  createError.value = ''
  try {
    const path = childPath(destination.value, name.value)
    if (create.value === 'folder') await rpc(props.hostId, 'fs.mkdir', { path })
    else await upload(props.hostId, path, new Blob())
    expanded.add(destination.value)
    await load(destination.value)
    if (create.value === 'file') emit('open', { name: basename(path), path, project: props.path, kind: 'file' })
    create.value = undefined
  } catch (reason) { createError.value = errorText(reason) }
  finally { creating.value = false }
}

function startUpload(folder: string) {
  destination.value = folder
  fileInput.value?.click()
}

async function putFiles() {
  const files = Array.from(fileInput.value?.files || [])
  if (!files.length || progress.value) return
  const folder = destination.value
  try {
    for (const file of files) {
      progress.value = file.name
      await upload(props.hostId, childPath(folder, file.name), file, {
        onProgress: done => { progress.value = file.name + ' · ' + bytes(done) + ' / ' + bytes(file.size) },
      })
    }
    alertUser('已上传 ' + files.length + ' 个文件')
  } catch (reason) { report(reason) }
  finally {
    if (fileInput.value) fileInput.value.value = ''
    progress.value = ''
    expanded.add(folder)
    await load(folder)
  }
}

async function saveFile(row: Entry) {
  if (progress.value) return
  progress.value = row.name
  try {
    const file = await receive(props.hostId, row.path, {
      signal: lifetime.signal,
      onProgress: (done, total) => { progress.value = row.name + ' · ' + bytes(done) + ' / ' + bytes(total) },
    })
    download(file.blob, row.name)
  } catch (reason) { if (!lifetime.signal.aborted) report(reason) }
  finally { progress.value = '' }
}

function fileIcon(row: Entry) {
  if (row.dir) return expanded.has(row.path) ? FolderOpen : Folder
  if (/\.(png|jpe?g|gif|webp|avif|svg|ico)$/i.test(row.name)) return Image
  if (/\.(json|yml|yaml|toml)$/i.test(row.name)) return Braces
  if (/\.(rs|go|h|cpp|c|ts|tsx|js|jsx|vue|sh|html|css|py|swift|java|rb)$/i.test(row.name)) return CodeXml
  if (/\.(md|txt|log)$/i.test(row.name)) return FileText
  return File
}

load(props.path)
onBeforeUnmount(() => lifetime.abort())
</script>

<template>
  <section class="browser">
    <header class="row">
      <strong class="ellipsis grow" :title="path">{{ basename(path) }}</strong>
      <button class="icon" title="新建文件" aria-label="新建文件" @click="startCreate('file', path)"><FilePlus2 /></button>
      <button class="icon" title="新建文件夹" aria-label="新建文件夹" @click="startCreate('folder', path)"><FolderPlus /></button>
      <button class="icon" title="上传文件" aria-label="上传文件" :disabled="!!progress" @click="startUpload(path)"><Upload /></button>
      <button class="icon" title="刷新文件树" aria-label="刷新文件树" :disabled="!!pending.size" @click="refresh"><RefreshCw :class="{ spin: pending.size }" /></button>
      <input ref="fileInput" type="file" hidden multiple @change="putFiles" />
    </header>
    <p v-if="progress" class="ellipsis transferring">{{ progress }}</p>
    <p v-if="error" class="note error">{{ error }}</p>
    <div v-if="rows.length" class="tree">
      <div v-for="row in rows" :key="row.parent + '/' + row.name + '/' + !!row.more" class="row item"
        :style="{ paddingLeft: Math.min(96, 6 + row.depth * 15) + 'px' }" :class="{ selected: row.path === selected && !row.more }"
        @contextmenu.prevent="!row.more && context($event, row)">
        <button class="row grow entry" :title="row.path" :aria-expanded="row.dir ? expanded.has(row.path) : undefined" @click="open(row)">
          <span class="arrow"><LoaderCircle v-if="pending.has(row.path)" class="spin" /><component v-else-if="row.dir && !row.more" :is="expanded.has(row.path) ? ChevronDown : ChevronRight" /></span>
          <component v-if="!row.more" :is="fileIcon(row)" :class="row.dir ? 'accent' : 'subtle'" />
          <span class="ellipsis">{{ row.name }}</span><Link2 v-if="row.link" class="subtle" />
        </button>
        <button v-if="!row.more" class="icon more" :aria-label="row.name + ' 更多操作'" @click="context($event, row)"><Ellipsis /></button>
      </div>
    </div>
    <div v-else-if="!error && !pending.size" class="empty"><FolderOpen /><p>目录为空</p><button class="btn small" @click="startCreate('file', path)">新建文件</button></div>
  </section>
  <Teleport to="body">
    <div v-if="menu" class="backdrop" :class="{ veil: touch }" @click="menu = undefined" @contextmenu.prevent="menu = undefined" @keydown.esc.stop="menu = undefined">
      <div class="menu" tabindex="-1" ref="popup" :style="touch ? undefined : { left: menu.left + 'px', top: menu.top + 'px' }">
        <div class="menu-caption ellipsis">{{ menu.row.name }}</div>
        <template v-if="menu.row.dir">
          <button @click="startCreate('file', menu.row.path)"><FilePlus2 />新建文件</button>
          <button @click="startCreate('folder', menu.row.path)"><FolderPlus />新建文件夹</button>
          <button :disabled="!!progress" @click="startUpload(menu.row.path)"><Upload />上传到此处</button>
        </template>
        <template v-else>
          <button @click="emit('mention', menu.row.path)"><AtSign />引用到聊天</button>
          <button :disabled="!!progress" @click="saveFile(menu.row)"><ArrowDownToLine />下载文件</button>
        </template>
        <button @click="copyText(menu.row.path)"><Copy />复制路径</button>
      </div>
    </div>
  </Teleport>
  <Modal v-if="create" :title="create === 'file' ? '新建文件' : '新建文件夹'" :busy="creating" @close="create = undefined">
    <div class="stack">
      <div class="row"><Folder class="accent" /><code class="destination">{{ destination }}</code></div>
      <input class="control" v-model="name" autofocus aria-label="名称" :placeholder="create === 'file' ? 'example.txt' : '文件夹名称'"
        autocapitalize="off" autocorrect="off" spellcheck="false" @keydown.enter="!$event.isComposing && $event.keyCode !== 229 && add()" />
      <p class="note error" v-if="createError">{{ createError }}</p>
    </div>
    <template #actions><button class="btn primary" :disabled="creating || !name.trim()" @click="add">创建</button></template>
  </Modal>
</template>

<style scoped>
.browser { display:flex; flex-direction:column; min-height:0; flex:1; }
header { padding:7px 6px 6px 13px; gap:0; font-size:12px; }
header strong { padding-right:5px; }
.tree { min-height:0; overflow:auto; padding:0 5px 20px; }
.item { gap:0; border-radius:7px; }
.item:hover { background:var(--hover); }
.item.selected { background:var(--active); color:var(--accent); }
.entry { height:32px; gap:7px; text-align:left; }
.arrow { width:12px; display:flex; align-items:center; color:var(--muted); flex:none; }
.arrow svg.lucide { width:12px; height:12px; }
.backdrop { z-index:170; }
.backdrop:not(.veil) { position:fixed; inset:0; zoom:var(--zoom); }
.backdrop:not(.veil) .menu { max-width:min(300px,calc(90vw / var(--zoom))); max-height:min(460px,calc(90dvh / var(--zoom))); }
.backdrop .menu { max-width:min(300px,90vw); outline:none; }
.backdrop.veil { grid-template-rows:minmax(0,1fr); align-items:center; }
.veil .menu { position:static; width:100%; max-height:100%; overscroll-behavior:contain; }
.destination { overflow-wrap:anywhere; }
.transferring { color:var(--accent); font-size:12px; padding:4px 12px; }
@media(hover:hover) { html:not([data-touch]) .item:not(:hover):not(:focus-within) .more { opacity:0; } }
@media(max-width:760px) { .entry { height:39px; } }
html[data-touch] .entry, html[data-touch] .more { height:44px; font-size:14px; }
html[data-touch] .more { width:44px; }
</style>
