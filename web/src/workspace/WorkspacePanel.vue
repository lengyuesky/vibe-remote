<script setup lang="ts">
import { ref, watch } from 'vue'
import { FileSearch, Files, GitBranch } from 'lucide-vue-next'
import { online } from '../catalog'
import FileTree from './FileTree.vue'
import GitPanel from './GitPanel.vue'
import FindFiles from './FindFiles.vue'
import type { Project, WorkspaceDoc } from './types'

defineProps<{ hostId: string; path: string }>()
const emit = defineEmits<{
  open: [doc: WorkspaceDoc]
  added: [project: Project]
  removed: [path: string]
  mention: [path: string]
}>()
const tools = [
  { id: 'files', name: '文件', icon: Files },
  { id: 'search', name: '搜索', icon: FileSearch },
  { id: 'git', name: 'Git', icon: GitBranch },
] as const
const active = ref(tools.find(t => t.id === localStorage.getItem('workspace/panel'))?.id || 'files')
watch(active, id => { try { localStorage.setItem('workspace/panel', id) } catch { /* 临时浏览 */ } })
</script>

<template>
  <section class="workspace" aria-label="项目工具">
    <nav class="tabs">
      <button v-for="tool in tools" :key="tool.id" :class="{ selected: tool.id === active }" :aria-pressed="tool.id === active" @click="active = tool.id">
        <component :is="tool.icon" />{{ tool.name }}
      </button>
    </nav>
    <div v-if="!hostId || !path" class="empty muted"><Files />请选择项目</div>
    <div v-else-if="!online(hostId)" class="empty muted">接入端离线</div>
    <KeepAlive v-else>
      <FileTree v-if="active === 'files'" :host-id="hostId" :path="path" @open="emit('open', $event)" @mention="emit('mention', $event)" />
      <FindFiles v-else-if="active === 'search'" :host-id="hostId" :path="path" @open="emit('open', $event)" @mention="emit('mention', $event)" />
      <GitPanel v-else :host-id="hostId" :path="path" @open="emit('open', $event)" @added="emit('added', $event)" @removed="emit('removed', $event)" />
    </KeepAlive>
  </section>
</template>

<style scoped>
.workspace { min-width:0; height:100%; width:100%; display:flex; flex-direction:column; overflow:hidden; background:var(--panel); }
.tabs { display:flex; align-items:stretch; flex:none; height:42px; border-bottom:1px solid var(--border); background:var(--panel); padding:0 9px; }
.tabs button { display:flex; align-items:center; justify-content:center; gap:6px; position:relative; flex:1; border-radius:0; font-size:12px; font-weight:500; color:var(--muted); }
.tabs button:hover { color:var(--text); }
.tabs button.selected { color:var(--accent); font-weight:600; }
.tabs button.selected::after { position:absolute; content:''; inset:auto 6px -1px; height:2px; background:var(--accent); }
@media(max-width:760px) { .tabs { height:44px; } .tabs button { font-size:14px; } }
html[data-touch] .tabs { height:44px; }
html[data-touch] .tabs button { font-size:14px; }
</style>
