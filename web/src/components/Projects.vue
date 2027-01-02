<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Archive, ArchiveRestore, ChevronDown, ChevronRight, ChevronUp, Ellipsis, FolderClosed, FolderOpen, FolderPlus, History, LoaderCircle, Pin, Plus, Search, SquarePen, Trash2 } from 'lucide-vue-next'
import { close, create, currentMachine, currentHost, openSession, removeProject, show, switchHost, tabFor, view } from '../bench'
import { byRecent, online, syncMachine, updateSession } from '../catalog'
import { confirmDialog } from '../dialog'
import type { Session } from '../groups'
import { alertUser, basename, controls, relative, report, mobile } from '../ui'
import { shortcutLabel } from '../preferences'
import Status from './Status.vue'
import AgentIcon from './AgentIcon.vue'
import Modal from './Modal.vue'
const emit = defineEmits<{ opened: [] }>()
const maxVisible = 5
const filter = ref('')
const archive = ref(false)
const collapsed = ref<string[]>([])
const expanded = ref<string[]>([])
const managing = ref('')
const archiving = ref('')
watch([archive, () => view.hostId], () => { expanded.value = [] })
const sessions = computed(() => currentMachine.value?.sessions || [])
const enabled = computed(() => online(view.hostId))
const entries = computed(() => {
  const query = filter.value.trim().toLowerCase()
  const projects = currentMachine.value?.projects || []
  const map = new Map<string, { name: string; path: string; missing: boolean; history: boolean; items: Session[] }>()
  for (const p of projects) map.set(p.path, { ...p, history: false, items: [] })
  for (const s of sessions.value) {
    if (s.archived !== archive.value) continue
    if (query && ![s.cwd, s.title, s.agent].join(' ').toLowerCase().includes(query)) continue
    if (!map.has(s.cwd)) map.set(s.cwd, { path: s.cwd, name: basename(s.cwd), history: true, missing: false, items: [] })
    map.get(s.cwd)?.items.push(s)
  }
  const result = Array.from(map.values()).filter(p => p.items.length || (!archive.value && (!query || p.path.toLowerCase().includes(query))))
  for (const p of result) p.items.sort((a, b) => Number(b.pinned) - Number(a.pinned) || byRecent(a, b))
  return result
})
function toggle(path: string) {
  if (view.cwd === path && !collapsed.value.includes(path)) collapsed.value.push(path)
  else collapsed.value = collapsed.value.filter(s => s !== path)
  switchHost(view.hostId, path)
}
function isExpanded(path: string) {
  return !!filter.value.trim() || expanded.value.includes(path)
}
function visibleItems(path: string, items: Session[]) {
  return isExpanded(path) || items.length <= maxVisible ? items : items.slice(0, maxVisible)
}
function toggleExpand(path: string) {
  if (expanded.value.includes(path)) expanded.value = expanded.value.filter(p => p !== path)
  else expanded.value.push(path)
}
function openManagement(path: string) {
  switchHost(view.hostId, path)
  managing.value = path
}
function remove() {
  const path = managing.value
  managing.value = ''
  removeProject(path)
}
function openFiles() {
  managing.value = ''
  view.screen = 'files'
}
async function toggleArchive(s: Session) {
  const hostId = view.hostId
  if (!enabled.value || s.forkPending || archiving.value) return
  const next = !s.archived
  if (s.controller && !controls(s)) {
    const label = next ? '归档会话' : '恢复到列表'
    if (!await confirmDialog(`“${s.title}”正由另一台设备控制，接管并${label}？接管后，另一台设备将切换到观察模式。`,
      { title: label, confirmText: '接管并' + (next ? '归档' : '恢复') })) return
  }
  archiving.value = s.id
  try {
    let target = s
    if (!controls(target)) target = await updateSession(hostId, target, 'take')
    await updateSession(hostId, target, 'update', { archived: next })
    if (next) {
      const opened = tabFor(hostId, s.id)
      if (opened) close(opened, true)
    }
    alertUser(next ? '已归档会话' : '已恢复到列表')
  } catch (reason) {
    report(reason)
  } finally {
    archiving.value = ''
  }
}
</script>
<template>
  <div class="projects">
    <button class="btn primary new" v-if="!mobile" :disabled="!enabled" @click="create()"><SquarePen />新建会话 <kbd class="ellipsis">{{ shortcutLabel('keyCreate') }}</kbd></button>
    <div class="finder row" v-if="sessions.length || entries.length || filter">
      <Search /><input type="search" placeholder="筛选项目与会话" v-model="filter" aria-label="筛选项目与会话" />
    </div>
    <div class="caption row">
      <strong class="grow">{{ archive ? '已归档' : '项目' }}</strong>
      <button class="icon" title="原生会话历史" aria-label="原生会话历史" :disabled="!enabled" @click="show('history')"><History /></button>
      <button class="icon" title="添加项目" aria-label="添加项目" :disabled="!enabled" @click="show('project')"><FolderPlus /></button>
    </div>
    <div class="project-list">
      <div v-if="currentHost?.error || currentMachine?.error" class="stack sync-error"><p class="note error">{{ currentHost?.error || currentMachine?.error }}</p><button v-if="enabled" class="btn small" @click="syncMachine(view.hostId, true)">重试</button></div>
      <div class="group" v-for="p of entries" :key="p.path">
        <div class="project row" :class="{ selected: p.path === view.cwd }" @contextmenu.prevent="openManagement(p.path)">
          <button class="grow row" :title="p.path" @click="toggle(p.path)">
            <ChevronRight class="arrow" v-if="collapsed.includes(p.path)" /><ChevronDown class="arrow" v-else />
            <FolderOpen v-if="p.path === view.cwd" /><FolderClosed v-else />
            <strong class="ellipsis">{{ p.name }}</strong><span class="small warning" v-if="p.missing">失效</span>
          </button>
          <button class="icon options" title="项目操作" aria-label="项目操作" @click="openManagement(p.path)"><Ellipsis /></button>
          <button v-if="!archive && !p.history" class="icon" :disabled="!enabled || p.missing" title="在项目中新建会话" aria-label="在项目中新建会话" @click="create(view.hostId, p.path)"><Plus /></button>
        </div>
        <template v-if="!collapsed.includes(p.path) || filter">
          <div class="entry row" v-for="s in visibleItems(p.path, p.items)" :key="s.id" :class="{ selected: view.focus === view.hostId + ':' + s.id }">
            <button class="grow row" :title="s.title" @click="openSession(view.hostId, s); emit('opened')">
              <AgentIcon :id="s.agent" />
              <span class="grow ellipsis">{{ s.title }}</span>
              <Pin v-if="s.pinned" class="pin" />
              <Status :session="s" />
              <span v-if="s.status === 'idle' && !s.unread" class="stamp">{{ relative(s.updatedAt) }}</span>
            </button>
            <button
              class="icon archive-action"
              :title="s.archived ? '恢复到列表' : '归档会话'"
              :aria-label="(s.archived ? '恢复到列表' : '归档会话') + ' · ' + s.title"
              :disabled="!enabled || !!s.forkPending || archiving === s.id"
              @click="toggleArchive(s)"
            >
              <LoaderCircle v-if="archiving === s.id" class="spin" />
              <ArchiveRestore v-else-if="s.archived" />
              <Archive v-else />
            </button>
          </div>
          <button
            v-if="!filter.trim() && p.items.length > maxVisible"
            class="more-sessions row small subtle"
            :aria-expanded="expanded.includes(p.path)"
            @click="toggleExpand(p.path)"
          >
            <ChevronUp v-if="expanded.includes(p.path)" /><ChevronDown v-else />
            <span>{{ expanded.includes(p.path) ? '收起多余会话' : `展开其余 ${p.items.length - maxVisible} 条会话` }}</span>
          </button>
          <p v-if="!p.items.length && !filter" class="no-sessions small subtle">暂无会话</p>
        </template>
      </div>
      <div class="empty" v-if="!entries.length && !currentMachine?.error">
        <span class="small muted">{{ filter ? '没有匹配的内容' : archive ? '暂无归档' : currentMachine?.loading ? '同步中…' : !currentHost ? '请先接入主机' : enabled ? '添加项目以开始工作' : '主机未连接' }}</span>
        <button v-if="enabled && !archive && !filter && !currentMachine?.loading" class="link" @click="show('project')">添加项目</button>
      </div>
    </div>
    <div class="row bottom">
      <button class="row muted" :class="{ archived: archive }" @click="archive = !archive"><Archive />{{ archive ? '返回活动会话' : '归档' }}</button>
      <span class="grow" />
      <span class="small subtle" v-if="currentMachine?.updatedAt && !enabled">{{ relative(currentMachine.updatedAt) }}同步</span>
    </div>
    <Modal title="项目操作" v-if="managing" @close="managing = ''" :width="410">
      <div class="stack">
        <code class="small muted path">{{ managing }}</code>
        <button v-if="mobile" class="btn" @click="openFiles">浏览文件与 Git</button>
        <button class="btn" :disabled="!enabled" @click="managing = ''; show('history')"><History />浏览项目历史</button>
        <button class="btn danger" :disabled="!enabled" @click="remove"><Trash2 />移除项目登记</button>
      </div>
    </Modal>
  </div>
</template>
<style scoped>
.projects { width: 100%; display: flex; flex-direction: column; min-height: 0; height: 100%; min-width: 0; background: var(--panel); }
.new { margin: 15px 13px 6px; justify-content: flex-start; padding: 9px 12px; gap: 9px; }
html[data-touch] .new kbd { display: none; }
.new kbd { margin-left: auto; background: #0002; border: none; color: inherit; font-size: 10px; opacity: .9; }
.finder { margin: 6px 13px; background: var(--surface); padding: 8px 10px; border: 1px solid var(--border); border-radius: 9px; color: var(--subtle); }
.finder:focus-within { border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-soft); }
.finder input { outline: none; background: none; padding: 0; border: 0; min-width: 0; width: 100%; font-size: 12px; color: var(--text); }
.finder svg { width: 14px; height: 14px; }
.caption { margin: 9px 10px 5px 17px; color: var(--subtle); font-size: 12px; gap: 2px; }
.project-list { min-height: 0; flex: 1; overflow: auto; padding: 0 9px; }
.sync-error { margin: 4px 3px 10px; gap: 6px; }
.group { margin-bottom: 9px; }
.project { border-radius: 6px; padding-right: 3px; gap: 0; }
.project > button.grow { text-align: left; padding: 8px 0 8px 5px; gap: 6px; }
.project .arrow { width: 13px; height: 13px; color: var(--muted); }
.project.selected > button.grow > svg:not(.arrow) { color: var(--accent); }
.project:hover, .entry:hover { background: var(--hover); }
.project .icon { width: 25px; height: 25px; }
.entry { border-radius: 8px; padding-right: 3px; gap: 0; color: var(--muted); }
.entry > button.grow { text-align: left; padding: 8px 4px 8px 20px; gap: 6px; border-radius: 8px; }
.entry.selected, .entry.selected:hover { background: var(--active); color: var(--accent); font-weight: 550; }
.entry .stamp { font-weight: 400; flex: none; }
.entry .pin { width: 12px; height: 12px; flex: none; }
.entry .archive-action { width: 24px; height: 24px; color: var(--subtle); opacity: .72; }
.entry .archive-action svg { width: 13px; height: 13px; }
.entry:hover .archive-action, .entry:focus-within .archive-action, .entry.selected .archive-action { opacity: 1; }
.entry .archive-action:enabled:hover { color: var(--accent); background: color-mix(in srgb, var(--text) 8%, transparent); }
.stamp { font-size: 11px; color: var(--subtle); }
.more-sessions { width: 100%; text-align: left; padding: 6px 10px 6px 20px; gap: 6px; border-radius: 8px; }
.more-sessions svg { width: 13px; height: 13px; }
.more-sessions:hover { background: var(--hover); color: var(--text); }
.no-sessions { margin-left: 40px; padding: 5px; }
.bottom { padding: 8px 13px; border-top: 1px solid var(--border); }
.bottom button { padding: 4px; font-size: 12px; }
.bottom button:hover, .bottom button.archived { color: var(--accent); }
.path { overflow-wrap: anywhere; }
html[data-density=compact] .new { margin-block: 8px 3px; padding-block: 6px; }
html[data-density=compact] .caption { margin-block: 4px 2px; }
html[data-density=compact] .group { margin-bottom: 4px; }
html[data-density=compact]:not([data-touch]) .project > button.grow,
html[data-density=compact]:not([data-touch]) .entry > button.grow { padding-block: 4px; }
@media(hover:hover) { html:not([data-touch]) .project:not(:hover):not(:focus-within) .options { opacity: 0; } }
html[data-touch] .project > button, html[data-touch] .entry > button, html[data-touch] .more-sessions, html[data-touch] .bottom button { min-height: 44px; }
html[data-touch] .project .icon, html[data-touch] .entry .archive-action { width: 40px; opacity: 1; }
html[data-touch] .bottom { padding-block: 0; }
html[data-touch] .entry > button.grow { font-size: 14px; padding-left: 12px; }
html[data-touch] .more-sessions { padding-left: 12px; font-size: 13px; }
html[data-touch] .project-list { overscroll-behavior: contain; }
html[data-compact] .new, html[data-keyboard][data-compact] .bottom { display: none; }
html[data-keyboard][data-compact] .caption { margin-block: 0; }
@media(max-width:760px) {
  .finder { margin-top: 14px; padding-block: 8px; }
  .finder input { font-size: 16px; }
  .project > button.grow { padding-block: 12px; font-size: 14px; }
  .project .icon { width: 36px; height: 36px; }
  .entry > button.grow { padding: 12px 6px 12px 24px; font-size: 14px; }
  .entry .archive-action { width: 36px; height: 36px; opacity: 1; }
}
</style>
