<script setup lang="ts">
import { computed, ref } from 'vue'
import { Inbox, Laptop, ShieldCheck } from 'lucide-vue-next'
import { activity, online, pendingHosts, requests, machines } from '../catalog'
import { openSession, show } from '../bench'
import { state } from '../bridge'
import { basename, relative } from '../ui'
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
</script>
<template>
  <div class="stack activity">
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
.item { width: 100%; min-width: 0; text-align: left; border-bottom: 1px solid var(--border); border-radius: 0; display: grid; grid-template-columns: minmax(0,1fr); gap: 6px; padding: 13px 5px; }
.item:hover { background: var(--hover); }
.item > .row > svg { width: 16px; margin-inline: 1px; }
.activity .switches button { padding-inline: 5px; }
</style>
