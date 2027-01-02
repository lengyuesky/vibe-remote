<script setup lang="ts">
import { onActivated, onBeforeUnmount, ref, watch } from 'vue'
import { AtSign, FileText, LoaderCircle, Search as SearchIcon } from 'lucide-vue-next'
import { rpc } from '../bridge'
import MatchText from '../components/MatchText.vue'
import { errorText, touch } from '../ui'
import type { Search, WorkspaceDoc } from './types'

const props = defineProps<{ hostId: string; path: string }>()
const emit = defineEmits<{ open: [doc: WorkspaceDoc]; mention: [path: string] }>()
const mode = ref<'name' | 'text'>('text')
const term = ref('')
const entry = ref<HTMLInputElement>()
const results = ref<Search>()
const error = ref('')
const loading = ref(false)
let request = 0
let timer = 0
async function search() {
  clearTimeout(timer)
  const id = ++request
  const q = term.value.trim()
  if (!q) return
  loading.value = true
  error.value = ''
  try {
    const result = await rpc<Search>(props.hostId, 'fs.search', { q, path: props.path, mode: mode.value, limit: 160 })
    if (id === request) results.value = result
  } catch (e) { if (id === request) error.value = errorText(e) }
  finally { if (id === request) loading.value = false }
}
watch([term, mode], () => {
  ++request
  results.value = undefined
  loading.value = false
  error.value = ''
  clearTimeout(timer)
  timer = window.setTimeout(search, 450)
})
onActivated(() => { if (!touch.value) entry.value?.focus() })
onBeforeUnmount(() => { ++request; clearTimeout(timer) })
</script>

<template>
  <section class="find">
    <div class="controls">
      <div class="switches">
        <button :class="{ active: mode === 'text' }" @click="mode = 'text'">全文</button>
        <button :class="{ active: mode === 'name' }" @click="mode = 'name'">文件名</button>
      </div>
      <form class="row" @submit.prevent="search">
        <input ref="entry" class="control" type="search" aria-label="搜索项目" :placeholder="mode === 'name' ? '输入文件或路径' : '搜索项目中的文本'" v-model="term" autocapitalize="off" autocorrect="off" spellcheck="false" />
        <button class="icon" aria-label="搜索" :disabled="loading || !term.trim()"><LoaderCircle v-if="loading" class="spin" /><SearchIcon v-else /></button>
      </form>
    </div>
    <p v-if="error" class="note error">{{ error }}</p>
    <p v-else-if="!term.trim()" class="hint muted small">全文搜索忽略 Git 排除项与大于 2 MB 的文件。</p>
    <div v-if="results" class="hits">
      <p class="hint muted small">{{ results.hits.length }} 个结果{{ results.truncated ? ' · 请缩小搜索范围' : '' }}</p>
      <div v-for="hit in results.hits" :key="hit.path + ':' + hit.line" class="row match">
        <button class="hit grow" :title="hit.path" @click="emit('open', { kind: 'file', project: path, name: hit.name, path: hit.path, line: hit.line })">
          <span class="row"><FileText class="subtle" /><span class="ellipsis"><MatchText :text="hit.name" :query="term" /></span><span class="subtle" v-if="hit.line">{{ hit.line }}</span></span>
          <code v-if="hit.preview" class="ellipsis"><MatchText :text="hit.preview" :query="term" /></code>
          <span v-if="hit.relative !== hit.name" class="ellipsis small muted"><MatchText :text="hit.relative" :query="term" /></span>
        </button>
        <button class="icon" title="引用到聊天" aria-label="引用到聊天" @click="emit('mention', hit.path)"><AtSign /></button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.find { display:flex; flex-direction:column; min-height:0; flex:1; }
.controls { display:grid; gap:9px; padding:12px; }
.hint { padding:0 12px 10px; }
.hits { overflow:auto; padding-bottom:12px; }
.match { border-top:1px solid var(--border); padding:0 8px 0 12px; }
.match:hover { background:var(--hover); }
.hit { text-align:left; padding:10px 0; }
.hit code { margin:5px 0; white-space:pre; font-size:12px; }
.hit span + span { margin-top:3px; }
html[data-keyboard] .find { overflow:auto; }
html[data-keyboard] .hits { flex:none; }
</style>
