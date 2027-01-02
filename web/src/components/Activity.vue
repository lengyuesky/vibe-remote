<script setup lang="ts">
import { computed, ref, useId } from 'vue'
import { Inbox, Laptop, LoaderCircle, ShieldCheck, Square } from 'lucide-vue-next'
import { activity, hosts, online, pendingHosts, requests, machines, updateSession } from '../catalog'
import { openSession, show } from '../bench'
import { state } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, basename, controls, relative, report } from '../ui'
import Status from './Status.vue'
import AgentIcon from './AgentIcon.vue'
const hintId = useId()
const filter = ref('all')
const filters = { all: '全部', pending: '待处理', unread: '未读', running: '运行中' }
const items = computed(() => activity.value.filter(({ session: s }) => {
  if (filter.value === 'pending') return s.approvals.length
  if (filter.value === 'unread') return s.unread
  if (filter.value === 'running') return s.status === 'running'
  return true
}))
// 批量操作始终覆盖所有主机，不跟随下方的动态筛选。每个进程只计入一个原因。
const stoppingIdle = ref(false)
const idle = computed(() => {
  const targets: typeof activity.value = []
  const reasons = new Map<string, number>()
  const copying = new Set(activity.value.filter(({ session: s }) => s.copyingFrom)
    .map(({ host: h, session: s }) => `${h.id}/${s.copyingFrom}`))
  for (const item of activity.value) {
    const { host: h, session: s } = item
    if (s.mode !== 'chat' || s.archived || !s.pid) continue
    const agent = machines[h.id]?.agents.find(a => a.id === s.agent)
    let reason = ''
    if (!online(h.id)) reason = '主机离线'
    else if (s.forkPending || copying.has(`${h.id}/${s.id}`)) reason = '正在复制'
    else if (s.status === 'question') reason = '等待回答'
    else if (s.approvals.length || s.status === 'approval') reason = '等待审批'
    else if (s.status === 'running') reason = '任务运行中'
    else if (s.queue.length) reason = '有排队消息'
    else if (s.background) reason = '有后台任务'
    else if (s.pinned) reason = '已设为常驻'
    else if (s.status !== 'idle' || !s.nativeId) reason = '无法安全续聊'
    else if (!agent?.available || !agent.capabilities.includes('releaseIdle')) reason = '接入端或工具不支持安全释放'
    else if (!controls(s)) reason = '需先取得控制'
    if (reason) reasons.set(reason, (reasons.get(reason) || 0) + 1)
    else targets.push(item)
  }
  return { targets, reasons }
})
const idleSessions = computed(() => idle.value.targets)
const idleHint = computed(() => {
  if (stoppingIdle.value) return '正在释放空闲聊天进程…'
  if (idleSessions.value.length) return '仅释放当前设备控制的空闲聊天进程。会话休眠后，发送消息即可续聊。'
  if (!state.connected) return '工作台连接中断，正在重连。'
  if (!hosts.value.length) return pendingHosts.value.length ? '主机尚未确认配对。' : '尚未接入主机。'
  if (!hosts.value.some(h => online(h.id))) return '没有在线主机，请先连接接入端。'
  if (idle.value.reasons.size) return [...idle.value.reasons].map(([reason, n]) => `${n} 个${reason}`).join('、') + '。'
  if (hosts.value.some(h => online(h.id) && machines[h.id]?.loading)) return '正在同步主机会话…'
  if (hosts.value.some(h => online(h.id) && machines[h.id]?.error)) return '主机会话同步失败，请刷新后重试。'
  return '没有正在运行的聊天进程，终端不参与批量停止。'
})
async function stopIdleSessions() {
  const targets = idleSessions.value
  if (!targets.length || stoppingIdle.value) return
  if (!await confirmDialog(`确定释放 ${targets.length} 个空闲聊天进程？会话记录和原生历史会保留，常驻会话不会被处理。`,
    { title: '释放空闲进程', confirmText: '释放', danger: true })) return
  stoppingIdle.value = true
  try {
    const results = await Promise.allSettled(targets.map(({ host: h, session: s }) =>
      updateSession(h.id, s, 'releaseIdle'),
    ))
    const failed = results.filter(result => result.status === 'rejected').length
    const stopped = results.length - failed
    if (failed) alertUser(`已释放 ${stopped} 个空闲进程，${failed} 个会话状态已变化或操作失败。`, true)
    else alertUser(`已释放 ${stopped} 个空闲进程。会话已休眠，发送消息时自动恢复。`)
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
        <p :id="hintId" class="small muted" role="status">{{ idleHint }}</p>
      </div>
      <button class="btn small danger" :aria-describedby="hintId" :disabled="stoppingIdle || !idleSessions.length" @click="stopIdleSessions">
        <LoaderCircle v-if="stoppingIdle" class="spin" /><Square v-else />一键释放空闲进程（{{ idleSessions.length }}）
      </button>
    </div>
    <button class="note warning" v-if="state.admin && (requests.length || pendingHosts.length)" @click="show('devices')"><ShieldCheck />有 {{ requests.length + pendingHosts.length }} 个设备等待确认，前往设备管理</button>
    <slot>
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
    </slot>
  </div>
</template>
<style scoped>
.activity-head { gap: 10px; padding: 2px 5px 4px; }
.activity-head > div { flex: 1 1 190px; }
.activity-head p { margin-top: 2px; }
.activity-head .btn { flex: none; }
.activity-head .btn svg { width: 14px; height: 14px; }
.item { width: 100%; min-width: 0; text-align: left; border-bottom: 1px solid var(--border); border-radius: 0; display: grid; grid-template-columns: minmax(0,1fr); gap: 6px; padding: 13px 5px; }
.item:hover { background: var(--hover); }
.item > .row > svg { width: 16px; margin-inline: 1px; }
.activity .switches button { padding-inline: 5px; }
</style>
