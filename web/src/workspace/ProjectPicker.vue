<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ArrowRight, ArrowUp, ChevronRight, Folder, FolderOpen, FolderPlus, GitFork, HardDrive, LoaderCircle } from 'lucide-vue-next'
import { rpc } from '../bridge'
import { host } from '../catalog'
import Modal from '../components/Modal.vue'
import { basename, errorText } from '../ui'
import { childPath } from './files'
import type { Listing, Project } from './types'

const props = defineProps<{ hostId: string }>()
const emit = defineEmits<{ close: []; added: [project: Project] }>()
const mode = ref<'open' | 'create' | 'clone'>('open')
const current = ref<Listing>()
const roots = ref<string[]>([])
const path = ref('')
const name = ref('')
const url = ref('')
const busy = ref(false)
const error = ref('')
const valid = computed(() => path.value.trim() && (mode.value === 'open' || name.value.trim()) && (mode.value !== 'clone' || url.value.trim()))
const label = computed(() => mode.value === 'open' ? '添加项目' : mode.value === 'create' ? '创建并添加' : '克隆并添加')

async function browse(folder: string, append = false) {
  if (busy.value || !folder.trim()) return
  busy.value = true
  error.value = ''
  try {
    const previous = append ? current.value?.entries || [] : []
    const page = await rpc<Listing>(props.hostId, 'fs.list', { path: folder, folders: true, offset: previous.length })
    current.value = { ...page, entries: previous.concat(page.entries) }
    path.value = page.path
  } catch (e) { error.value = errorText(e) }
  finally { busy.value = false }
}

watch(() => props.hostId, async hostId => {
  try {
    const result = await rpc<{ roots: string[] }>(hostId, 'host.info')
    if (hostId !== props.hostId) return
    roots.value = result.roots
    if (roots.value.length) await browse(roots.value[0])
    else error.value = '请先在接入端添加一个授权目录'
  } catch (e) { error.value = errorText(e) }
}, { immediate: true })

let suggestion = ''
watch(url, input => {
  if (name.value && name.value !== suggestion) return
  suggestion = basename(input.trim()).split(':').at(-1)?.replace(/\.git$/, '') || ''
  name.value = suggestion
})

async function submit() {
  if (!valid.value || busy.value) return
  busy.value = true
  error.value = ''
  const id = props.hostId
  try {
    const target = mode.value === 'open' ? path.value : childPath(path.value, name.value)
    if (mode.value === 'create') await rpc(id, 'fs.mkdir', { path: target })
    const result = await rpc<Project>(id, mode.value === 'clone' ? 'git.clone' : 'project.add', {
      path: target, url: mode.value === 'clone' ? url.value.trim() : undefined,
    })
    emit('added', result)
  } catch (e) { error.value = errorText(e) }
  finally { busy.value = false }
}
</script>

<template>
  <Modal title="添加项目" :width="530" :busy="busy" @close="emit('close')">
    <div class="stack">
      <div class="switches">
        <button :class="{ active: mode === 'open' }" :disabled="busy" @click="mode = 'open'"><FolderOpen />已有目录</button>
        <button :class="{ active: mode === 'create' }" :disabled="busy" @click="mode = 'create'"><FolderPlus />新建目录</button>
        <button :class="{ active: mode === 'clone' }" :disabled="busy" @click="mode = 'clone'"><GitFork />克隆仓库</button>
      </div>
      <label v-if="mode === 'clone'" class="field">仓库地址
        <input class="control" v-model="url" placeholder="HTTPS、SSH 或主机上的仓库路径" :disabled="busy" autocapitalize="off" autocorrect="off" spellcheck="false" />
      </label>
      <div class="stack directory">
        <div class="row muted small"><HardDrive /> <span class="ellipsis">{{ host(hostId)?.name }} · {{ mode === 'open' ? '项目位置' : '保存到' }}</span></div>
        <select v-if="roots.length > 1" class="control" aria-label="切换授权根" :disabled="busy" @change="browse(($event.target as HTMLSelectElement).value)">
          <option v-for="root in roots" :key="root" :value="root">{{ root }}</option>
        </select>
        <div class="row location">
          <button class="icon" title="上一级" aria-label="上一级" :disabled="busy || !current?.parent" @click="current?.parent && browse(current.parent)"><ArrowUp /></button>
          <input class="grow control mono" :disabled="busy" v-model="path" aria-label="完整路径" placeholder="输入完整路径" autocapitalize="off" autocorrect="off" spellcheck="false" @keydown.enter="!$event.isComposing && $event.keyCode !== 229 && browse(path)" />
          <button class="icon" :disabled="busy || !path" aria-label="前往路径" title="前往路径" @click="browse(path)"><ArrowRight /></button>
        </div>
        <section class="folders" :key="current?.path">
          <button v-for="entry in current?.entries" :key="entry.name" class="row" :disabled="busy" @click="browse(entry.path)">
            <Folder class="accent" /><span class="ellipsis grow">{{ entry.name }}</span><ChevronRight class="subtle" />
          </button>
          <button v-if="current && current.entries.length < current.total" class="link more" :disabled="busy" @click="browse(current.path, true)">加载更多文件夹</button>
          <div v-else-if="busy && !current" class="empty muted"><LoaderCircle class="spin" />读取目录…</div>
          <div v-else-if="current && !current.total" class="empty muted">此处没有子目录</div>
        </section>
      </div>
      <label v-if="mode !== 'open'" class="field">新目录名称
        <input v-model="name" class="control" placeholder="my-project" :disabled="busy" autocapitalize="off" autocorrect="off" spellcheck="false" @keydown.enter="!$event.isComposing && $event.keyCode !== 229 && submit()" />
      </label>
      <p v-if="error" role="alert" class="note error">{{ error }}</p>
    </div>
    <template #actions>
      <button class="btn ghost" :disabled="busy" @click="emit('close')">取消</button>
      <button class="btn primary" :disabled="busy || !valid" @click="submit"><LoaderCircle v-if="busy" class="spin" />{{ label }}</button>
    </template>
  </Modal>
</template>

<style scoped>
.directory { gap: 8px; }
.location { gap: 4px; }
.folders { border: 1px solid var(--border); border-radius: 9px; padding: 5px; height: min(224px, 32dvh); overflow: auto; }
.folders button { width: 100%; text-align: left; padding: 7px 9px; }
.folders button:hover { background: var(--hover); }
.folders .more { text-align: center; }
.switches button { padding-inline: 4px; }
@media(max-width: 360px) { .switches svg { display: none; } }
html[data-touch] .folders button { min-height:44px; }
</style>
