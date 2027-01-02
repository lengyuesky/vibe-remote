<script setup lang="ts">
import { computed, ref, shallowRef, watch } from 'vue'
import { History as HistoryIcon, LoaderCircle, RefreshCw, Trash2 } from 'lucide-vue-next'
import { rpc } from '../bridge'
import { confirmDialog } from '../dialog'
import type { History, Session } from '../groups'
import { currentMachine, openSession, show, view } from '../bench'
import { online, loadProjects, session } from '../catalog'
import { date, errorText } from '../ui'
import AgentIcon from './AgentIcon.vue'
import Modal from './Modal.vue'
const rows = shallowRef<History[]>([])
const filter = ref('')
const agent = ref(view.historyAgent)
const scope = ref(view.cwd ? 'project' : 'all')
const busy = ref(false)
const error = ref('')
const filtered = computed(() => {
  const query = filter.value.toLowerCase().trim()
  return query ? rows.value.filter(r => [r.title, r.cwd, r.nativeId].join(' ').toLowerCase().includes(query)) : rows.value
})
const batch = 60
const limit = ref(batch)
const list = ref<HTMLElement>()
const visible = computed(() => filtered.value.slice(0, limit.value))
watch([filter, rows, agent, scope], () => {
  limit.value = batch
  if (list.value) list.value.scrollTop = 0
})
function onScroll() {
  const el = list.value
  if (el && limit.value < filtered.value.length && el.scrollHeight - el.scrollTop - el.clientHeight < 160) limit.value += batch
}
const sources = computed(() => currentMachine.value?.agents.filter(a => a.capabilities.includes('history')) || [])
let request = 0
async function load(refresh = false) {
  const id = ++request
  busy.value = true
  error.value = ''
  try {
    const found = await rpc<History[]>(view.hostId, 'history.list', {
      cwd: scope.value === 'all' ? undefined : view.cwd,
      agent: agent.value || undefined, refresh,
    })
    if (id === request) rows.value = found
  } catch (err) { if (id === request) error.value = errorText(err) }
  finally { if (id === request) busy.value = false }
}
watch([agent, scope], () => load())
load(!!view.historyAgent)
function canDelete(row: History) {
  return !row.active && !row.sessionId && sources.value.some(a => a.id === row.agent && a.capabilities.includes('delete'))
}
async function run(row: History, action: 'open' | 'attach' | 'delete') {
  const hostId = view.hostId
  if (action === 'open' && row.sessionId) {
    const existing = session(hostId, row.sessionId)
    if (existing) { openSession(hostId, existing); return }
  }
  if (action === 'delete' && !await confirmDialog('从主机删除原生历史？该操作会影响原版 CLI。\n' + row.cwd + '\n' + row.title + '\n' + row.nativeId,
    { title: '删除原生历史', confirmText: '删除', danger: true })) return
  busy.value = true
  error.value = ''
  try {
    if (action === 'attach' && !currentMachine.value?.projects.some(p => p.path === row.cwd && p.trusted)) {
      if (!await confirmDialog('信任该目录并使用本机权限接入原生终端？\n' + row.cwd,
        { title: '信任项目目录', confirmText: '信任并接入' })) return
      await rpc(hostId, 'project.trust', { path: row.cwd })
      await loadProjects(hostId)
    }
    const result = await rpc<Session>(hostId, 'history.' + action, {
      agent: row.agent, nativeId: row.nativeId, cwd: row.cwd, confirm: action === 'delete',
    })
    if (action === 'delete') await load(true)
    else openSession(hostId, result)
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>
<template>
  <Modal title="原生会话历史" :width="630" @close="show('')">
    <div class="stack history">
      <div class="row">
        <select class="control grow" aria-label="历史来源" v-model="agent"><option value="">所有 Agent</option><option v-for="a of sources" :key="a.id" :value="a.id">{{ a.name }}</option></select>
        <select class="control grow" aria-label="目录范围" v-model="scope"><option value="all">全部授权目录</option><option value="project" v-if="view.cwd">当前项目</option></select>
        <button class="icon" title="刷新记录" :disabled="busy || !online(view.hostId)" @click="load(true)"><RefreshCw :class="{ spin: busy }" /></button>
      </div>
      <input v-model="filter" class="control" placeholder="搜索名称、路径或原生 ID" autofocus />
      <p v-if="view.historyAgent" class="small muted">请按标题和时间选择刚在原生终端使用的会话。完成首轮对话后，CLI 才会保存记录。</p>
      <p v-else class="small muted">打开时读取本机记录。续聊前请先结束正在写入同一会话的本地进程。</p>
      <p class="note error" v-if="error">{{ error }}</p>
      <div class="empty" v-if="busy && !rows.length"><LoaderCircle class="spin" />正在查询本机历史…</div>
      <div class="empty" v-else-if="!filtered.length"><HistoryIcon />暂无可见历史</div>
      <div class="history-list" v-else ref="list" @scroll.passive="onScroll">
        <div class="history-row row" v-for="row of visible" :key="row.agent + ':' + row.nativeId + ':' + row.cwd">
          <button class="history-entry grow" :disabled="busy" @click="run(row,'open')">
            <span class="row"><AgentIcon :id="row.agent" /><strong class="ellipsis">{{ row.title || row.nativeId }}</strong></span>
            <span class="small muted ellipsis" :title="row.cwd">{{ row.cwd }}</span>
            <span class="small subtle">{{ date(row.updatedAt) }} · {{ row.sessionId ? '已导入' : row.active ? '原生进程活跃' : '查看历史' }}</span>
          </button>
          <button class="btn small" v-if="row.attachable" :disabled="busy" @click="run(row,'attach')">接入终端</button>
          <button class="icon danger" v-if="canDelete(row)" :disabled="busy" title="删除原生历史" @click="run(row,'delete')"><Trash2 /></button>
        </div>
      </div>
      <button v-if="limit < filtered.length" class="btn ghost" @click="limit += batch">加载更多（{{ visible.length }} / {{ filtered.length }}）</button>
    </div>
  </Modal>
</template>
<style scoped>
.history-list { max-height: 50dvh; overflow-y: auto; }
.history-row { padding: 8px 4px; border-bottom: 1px solid var(--border); }
.history-row:hover { background: var(--hover); }
.history-entry { display: grid; grid-template-columns: minmax(0,1fr); gap: 3px; text-align: left; }
</style>
