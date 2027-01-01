<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { RefreshCw, Cpu, MemoryStick, HardDrive, Activity, Database, History } from 'lucide-vue-next'
import { rpc, state } from '../bridge'
import { machines, online, syncMachine } from '../catalog'
import type { HostInfo, Settings } from '../groups'
import { alertUser, bytes, report } from '../ui'
import AgentIcon from './AgentIcon.vue'
import UpdatePanel from './UpdatePanel.vue'

const props = defineProps<{ id: string }>()
const info = ref<HostInfo>()
const settings = ref<Settings>()
const busy = ref(false)
const levels = ['当前不可用', '原生终端', '部分兼容', '完整兼容']
const labels: Record<string, string> = {
  chat: '聊天', terminal: '原生终端', stream: '流式输出', resume: '续聊', history: '历史', images: '图片',
  approval: '审批', queue: '消息队列', steer: '插入消息', compact: '压缩', fork: '复制会话', rollback: '回退',
  delete: '删除历史', attach: '附着进程',
}
let sequence = 0
async function metrics() {
  const n = ++sequence
  const data = await rpc<HostInfo>(props.id, 'host.info')
  if (n === sequence) info.value = data
}
async function load(refresh = false) {
  if (!online(props.id)) return
  busy.value = true
  try {
    const [, config] = await Promise.all([
      metrics(), rpc<Settings>(props.id, 'agent.settings'),
      refresh ? syncMachine(props.id, true) : Promise.resolve(),
    ])
    settings.value = config
  } catch (err) { report(err) }
  finally { busy.value = false }
}
async function configure() {
  if (busy.value || !state.admin || !settings.value) return
  busy.value = true
  try {
    settings.value = await rpc<Settings>(props.id, 'agent.configure', settings.value)
    alertUser('已保存主机设置')
    await metrics()
  } catch (err) { report(err) }
  finally { busy.value = false }
}
async function clear() {
  if (busy.value || !state.admin) return
  if (!confirm('清理这台主机上可释放的会话缓存？')) return
  busy.value = true
  try {
    await rpc(props.id, 'agent.clearCache')
    alertUser('已清理缓存')
    await metrics()
  } catch (err) { report(err) }
  finally { busy.value = false }
}
const interval = window.setInterval(() => {
  if (!document.hidden && online(props.id) && !busy.value) metrics().catch(() => {})
}, 12_000)
onUnmounted(() => clearInterval(interval))
onMounted(() => load())
watch(() => online(props.id), ready => { if (ready) load() })
</script>
<template>
  <div class="details stack" v-if="online(id)">
    <div class="row spread wrap">
      <strong>{{ info ? info.platform + ' · ' + info.arch : '环境信息' }}</strong>
      <button class="btn small" :disabled="busy" @click="load(true)"><RefreshCw :class="{ spin: busy }" />重新检测</button>
    </div>
    <template v-if="info">
      <div class="stats">
        <div><span class="row"><Cpu />CPU</span>{{ Math.round(info.cpu) }}%</div>
        <div><span class="row"><MemoryStick />内存</span>{{ bytes(info.memory) }} / {{ bytes(info.memoryTotal) }}</div>
        <div><span class="row"><HardDrive />磁盘可用</span>{{ bytes(info.diskFree) }}</div>
        <div><span class="row"><Activity />运行时间</span>{{ Math.floor(info.uptime / 3600) }} 小时 {{ Math.floor(info.uptime / 60) % 60 }} 分钟</div>
        <div v-if="info.indexed != null"><span class="row"><History />历史索引</span>{{ info.indexed }} 条</div>
        <div v-if="info.cacheBytes != null"><span class="row"><Database />缓存占用</span>{{ bytes(info.cacheBytes) }}</div>
      </div>
      <div class="row wrap muted small"><span>会话 {{ machines[id]?.sessions.length || 0 }}</span><span>运行实例 {{ machines[id]?.sessions.filter(s => s.pid).length || 0 }}</span><span>活动终端 {{ machines[id]?.sessions.filter(s => s.mode === 'terminal' && s.pid).length || 0 }}</span></div>
      <div class="stack tight"><strong>授权根目录</strong><code v-for="path of info.roots" :key="path">{{ path }}</code><span class="muted">普通 Shell 由主机{{ info.shell ? '启用' : '关闭' }}</span></div>
    </template>
    <div v-for="a in machines[id]?.agents" :key="a.id" class="stack tight">
      <div class="row"><AgentIcon :id="a.id" /><strong>{{ a.name }}</strong><span class="muted small grow">{{ a.version }}</span><span class="chip">{{ levels[a.level] }}</span></div>
      <small v-if="a.error" class="warning">{{ a.error }}</small>
      <span v-if="a.capabilities.length" class="small muted">{{ a.capabilities.map(c => labels[c] || c).join(' · ') }}</span>
    </div>
    <form v-if="settings" class="stack" @submit.prevent="configure">
      <fieldset class="stack" :disabled="busy || !state.admin">
        <div class="form-grid">
          <label class="field">空闲回收时间（分钟）<input class="control" type="number" v-model.number="settings.idleMinutes" min="1" max="10080" required /></label>
          <label class="field">最大并行任务数<input class="control" type="number" v-model.number="settings.maxParallel" min="1" max="128" required /></label>
        </div>
        <div class="row wrap">
          <label class="check"><input type="checkbox" v-model="settings.codexHistory" />发现 Codex 历史</label>
          <label class="check"><input type="checkbox" v-model="settings.claudeHistory" />发现 Claude 历史</label>
        </div>
        <div v-if="state.admin" class="row spread"><button type="button" class="btn small" @click="clear">清理缓存</button><button class="btn primary small">保存设置</button></div>
      </fieldset>
    </form>
    <details v-if="info?.diagnostics?.length"><summary>诊断记录</summary><pre>{{ info.diagnostics.join('\n') }}</pre></details>
    <UpdatePanel v-if="state.admin" :host-id="id" :version="info?.version" />
    <span v-else-if="info" class="muted small">接入端 {{ info.version }} · 主机设置由管理员管理</span>
  </div>
  <p v-else class="muted">主机上线后可读取实时资源和配置。</p>
</template>
<style scoped>
.details { padding-top: 13px; border-top: 1px solid var(--border); overflow-wrap: anywhere; }
fieldset { padding: 0; margin: 0; border: none; }
.stats { display: grid; grid-template-columns: repeat(2,minmax(0,1fr)); gap: 8px; }
.stats > div { padding: 10px 12px; background: var(--panel); border-radius: 8px; font-size: 13px; font-weight: 500; }
.stats span { font-size: 12px; color: var(--muted); font-weight: 400; margin-bottom: 6px; }
.tight { gap: 5px; }
pre { margin: 10px 0; white-space: pre-wrap; font-size: 12px; }
summary { cursor: pointer; }
</style>
