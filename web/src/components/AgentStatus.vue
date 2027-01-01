<script setup lang="ts">
import { computed } from 'vue'
import { RefreshCw } from 'lucide-vue-next'
import { machines, online, syncMachine } from '../catalog'
import { report } from '../ui'
import AgentIcon from './AgentIcon.vue'

const props = defineProps<{ id: string }>()
const machine = computed(() => machines[props.id])
const levels = ['当前不可用', '原生终端', '部分兼容', '完整兼容']
const labels: Record<string, string> = {
  chat: '聊天', terminal: '原生终端', stream: '流式输出', resume: '续聊', history: '历史', images: '图片',
  approval: '审批', queue: '消息队列', steer: '插入消息', compact: '压缩', fork: '复制会话', rollback: '回退',
  delete: '删除历史', attach: '附着进程',
}
</script>
<template>
  <section class="stack">
    <div class="row spread wrap">
      <strong>接入能力</strong>
      <button class="btn small" :disabled="!online(id) || machine?.loading" @click="syncMachine(id, true).catch(report)">
        <RefreshCw :class="{ spin: machine?.loading }" />重新检测
      </button>
    </div>
    <p class="small muted">仅展示主机检测到的程序和能力。模型、权限和登录信息由各自的原生程序管理。</p>
    <p v-if="!online(id)" class="note warning">主机当前离线。{{ machine?.agents.length ? '以下是上次检测结果。' : '连接后可检测接入能力。' }}</p>
    <p v-else-if="machine?.error" role="alert" class="note error">主机同步异常，检测结果可能已过期。{{ machine.error }}</p>
    <p v-else-if="!machine?.agents.length" class="muted small">{{ machine?.loading ? '正在检测…' : '暂无检测结果，请重新检测。' }}</p>
    <article v-for="a in machine?.agents" :key="a.id" class="box stack">
      <div class="row wrap">
        <AgentIcon :id="a.id" /><strong class="grow">{{ a.name }}</strong>
        <span class="small" :class="a.available ? 'success' : 'warning'">{{ a.available ? '已检测到' : '未检测到' }}</span>
      </div>
      <div v-if="a.available || a.version" class="row wrap small muted">
        <code v-if="a.version">{{ a.version }}</code>
        <span v-else-if="a.available">版本未知</span>
        <span v-if="a.available">· {{ levels[a.level] || '兼容性未知' }}</span>
      </div>
      <div v-if="a.capabilities.length" class="row wrap">
        <span class="chip" v-for="c in a.capabilities" :key="c">{{ labels[c] || c }}</span>
      </div>
      <p v-if="a.error" class="small warning">{{ a.error }}</p>
    </article>
  </section>
</template>
<style scoped>
article { gap: 9px; overflow-wrap: anywhere; }
article .row { gap: 6px; }
</style>
