<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Laptop, Plus } from 'lucide-vue-next'
import { state } from '../bridge'
import { show, view } from '../bench'
import { confirmDialog } from '../dialog'
import { host, hosts, online, pendingHosts } from '../catalog'
import AgentStatus from './AgentStatus.vue'
import HostInfo from './HostInfo.vue'

defineProps<{ section: 'agents' | 'hosts' }>()
// 在设置中切换查看的主机，不切换工作台的项目和会话。
const selected = ref(view.hostId)
const current = computed(() => host(selected.value))
const details = ref<InstanceType<typeof HostInfo>>()
const dirty = computed(() => !!details.value?.dirty)
const busy = computed(() => !!details.value?.busy)
defineExpose({ dirty, busy })
watch(hosts, list => {
  if (!list.some(h => h.id === selected.value)) selected.value = (list.find(h => h.ready) || list[0])?.id || ''
}, { immediate: true })
async function canLeave() {
  return !busy.value && (!dirty.value || await confirmDialog('放弃这台主机尚未保存的设置？',
    { title: '未保存的主机设置', confirmText: '放弃更改', danger: true }))
}
async function selectHost(event: Event) {
  const input = event.target as HTMLSelectElement
  const next = input.value
  input.value = selected.value
  if (await canLeave() && host(next)) selected.value = next
}
async function navigate(target: 'devices' | 'pair') {
  if (await canLeave()) show(target)
}
</script>
<template>
  <div class="stack">
    <section class="stack box">
      <div class="row spread wrap">
        <strong class="row"><Laptop />开发主机</strong>
        <span class="chip">{{ section === 'agents' || !state.admin ? '只读' : '指定主机' }}</span>
      </div>
      <template v-if="current">
        <select class="control" :value="selected" :disabled="busy" aria-label="开发主机" @change="selectHost">
          <option v-for="h in hosts" :key="h.id" :value="h.id">{{ h.name }} · {{ online(h.id) ? '在线' : '离线' }}</option>
        </select>
        <div class="row wrap small muted">
          <i class="dot" :class="{ online: online(selected) }" />
          <span v-if="!state.connected">服务端离线</span>
          <span v-else-if="current.upgradeRequired">请升级此主机接入端并重新连接</span>
          <span v-else-if="online(selected)">已连接{{ current.latency != null ? ' · ' + current.latency + ' ms' : '' }}</span>
          <span v-else>{{ current.online ? '连接中' : '主机离线' }}</span>
          <span v-if="current.version">接入端 {{ current.version }}</span>
        </div>
        <p v-if="current.error" class="note error">{{ current.error }}</p>
      </template>
      <p v-else class="muted">{{ state.admin ? '尚未配对开发主机。' : '暂无可访问的主机，请联系管理员授权。' }}</p>
      <div v-if="section === 'hosts' || !current" class="row spread wrap">
        <button class="btn small" :disabled="busy" @click="navigate('devices')">设备管理</button>
        <button v-if="state.admin" class="btn small" :disabled="busy || !state.connected" @click="navigate('pair')"><Plus />{{ pendingHosts.length ? '确认主机配对' : '添加主机' }}</button>
      </div>
    </section>
    <template v-if="current">
      <AgentStatus v-if="section === 'agents'" :id="selected" />
      <HostInfo v-else :key="selected" :id="selected" ref="details" management />
    </template>
  </div>
</template>
