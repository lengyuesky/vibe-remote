<script setup lang="ts">
import { computed, ref } from 'vue'
import { Inbox, Laptop, LoaderCircle, ShieldCheck, Square } from 'lucide-vue-next'
import { activity, online, pendingHosts, requests, machines, updateSession } from '../catalog'
import { openSession, show } from '../bench'
import { state } from '../bridge'
import { alertUser, basename, controls, relative, report } from '../ui'
import Status from './Status.vue'
import AgentIcon from './AgentIcon.vue'
const filter = ref('all')
const filters = { all: '全部', pending: '待处理', unread: '未读', running: '运行中' }
const items = computed(() => activity.value.filter(({ session: s }) => {
  if (filter.value === 'pending') return s.approvals.length
  if (filter.value === 'unread') return s.unread
  if (filter.value === 'running') return s.status === 'running'
  return true
}))
const idleSessions = computed(() => activity.value.filter(({ host: h, session: s }) =>
  s.status === 'idle' && s.mode === 'chat' && !!s.pid && !!s.nativeId && !s.pinned &&
  !s.queue.length && !s.approvals.length && online(h.id) && controls(s) &&
  machines[h.id]?.agents.some(a => a.id === s.agent && a.capabilities.includes('releaseIdle')),
))
const stoppingIdle = ref(false)
async function stopIdleSessions() {
  const targets = idleSessions.value
  if (!targets.length || stoppingIdle.value) return
  if (!confirm(`确定停止 ${targets.length} 个空闲对话的后台进程？会话记录和原生历史会保留，常驻会话不会被处理。`)) return
  stoppingIdle.value = true
  try {
    const results = await Promise.allSettled(targets.map(({ host: h, session: s }) =>
      updateSession(h.id, s, 'releaseIdle'),
    ))
    const failed = results.filter(result => result.status === 'rejected').length
    const stopped = results.length - failed
    if (failed) alertUser(`已停止 ${stopped} 个空闲对话，${failed} 个会话状态已变化或操作失败。`, true)
    else alertUser(`已停止 ${stopped} 个空闲对话`)
  } catch (error) {
    report(error)
  } finally {
    stoppingIdle.value = false
  }
}
</script>
<template>
  <div class="stack activity">
    <div class="activity-head row spread wrap">
      <div>
        <strong>任务动态</strong>
        <p v-if="idleSessions.length" class="small muted">可停止当前设备控制的空闲聊天进程，记录和历史不会删除。</p>
      </div>
      <button v-if="idleSessions.length" class="btn small danger" :disabled="stoppingIdle" @click="stopIdleSessions">
        <LoaderCircle v-if="stoppingIdle" class="spin" /><Square v-else />一键停止空闲对话（{{ idleSessions.length }}）
      </button>
    </div>
    <button class="note warning" v-if="state.admin && (requests.length || pendingHosts.length)" @click="show('devices')"><ShieldCheck />有 {{ requests.length + pendingHosts.length }} 个设备等待确认，前往设备管理</button>
    <div class="switches"><button v-for="(name,key) of filters" :key="key" :class="{ active: filter === key }" @click="filter = key">{{ name }}</button></div>
    <div>
      <button v-for="{ host: h, session: s } in items" :key="h.id + s.id" class="item" @click="openSession(h.id, s)">
        <span class="row"><AgentIcon :id="s.agent" /><strong class="grow ellipsis">{{ s.title }}</strong><Status :session="s" text /></span>
        <span class="row small muted"><Laptop /><span class="ellipsis grow">{{ h.name }} / {{ basename(s.cwd) }}</span><span>{{ relative(s.updatedAt) }}</span></span>
        <span v-if="s.approvals.length" class="ellipsis small warning">{{ s.approvals[0].title }}</span>
        <span v-if="!online(h.id)" class="small subtle">主机离线 · {{ relative(machines[h.id]?.updatedAt) }}同步</span>
      </button>
      <div v-if="!items.length" class="empty"><Inbox /><p>{{ filter === 'all' ? '会话动态会在这里汇总' : '暂无相应动态' }}</p></div>
    </div>
  </div>
</template>
<style scoped>
.activity-head { gap: 10px; padding: 2px 5px 4px; }
.activity-head p { margin-top: 2px; }
.activity-head .btn { flex: none; }
.activity-head .btn svg { width: 14px; height: 14px; }
.item { width: 100%; min-width: 0; text-align: left; border-bottom: 1px solid var(--border); border-radius: 0; display: grid; grid-template-columns: minmax(0,1fr); gap: 6px; padding: 13px 5px; }
.item:hover { background: var(--hover); }
.item > .row > svg { width: 16px; margin-inline: 1px; }
.activity .switches button { padding-inline: 5px; }
</style>
