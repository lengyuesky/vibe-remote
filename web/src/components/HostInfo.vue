<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { RefreshCw, RotateCcw, Cpu, MemoryStick, HardDrive, Activity, Database, History, ChevronRight } from 'lucide-vue-next'
import { rpc, state } from '../bridge'
import { openSettingsPage } from '../bench'
import { confirmDialog } from '../dialog'
import { machines, online } from '../catalog'
import type { HostInfo, HostStorage, Settings } from '../groups'
import { alertUser, bytes, report } from '../ui'
import AgentStatus from './AgentStatus.vue'
import UpdatePanel from './UpdatePanel.vue'

const props = defineProps<{ id: string; management?: boolean }>()
const defaults: Settings = { idleMinutes: 30, maxParallel: 8, codexHistory: true, claudeHistory: true, piHistory: true, opencodeHistory: true }
const keys = Object.keys(defaults) as (keyof Settings)[]
const info = ref<HostInfo>()
const storage = ref<HostStorage>()
const base = ref<Settings>()
const settings = ref<Settings>()
const busy = ref(false)
const loading = ref(false)
const supported = computed(() => keys.filter(k => base.value?.[k] !== undefined))
const changes = computed(() => supported.value.filter(k => settings.value?.[k] !== base.value?.[k]))
const dirty = computed(() => changes.value.length > 0)
defineExpose({ dirty, busy })
let sequence = 0
async function metrics() {
  const n = ++sequence
  const [data, hostStorage] = await Promise.all([
    rpc<HostInfo>(props.id, 'host.info'),
    rpc<HostStorage>(props.id, 'host.storage').catch(() => undefined),
  ])
  if (n === sequence) {
    info.value = data
    storage.value = hostStorage
  }
}
function setSettings(config: Settings, patch: Partial<Settings> = {}) {
  base.value = config
  settings.value = { ...config, ...patch }
}
async function load(reload = false) {
  if (!online(props.id) || busy.value || loading.value) return
  if (reload && dirty.value && !await confirmDialog('放弃未保存的设置并重新读取主机配置？',
    { title: '刷新主机信息', confirmText: '放弃并刷新', danger: true })) return
  loading.value = true
  try {
    await Promise.all([
      metrics().catch(report),
      rpc<Settings>(props.id, 'agent.settings').then(config => {
        // 重连时保留未提交的修改，同步其他字段。
        setSettings(config, reload ? {} : changedSettings())
      }).catch(report),
    ])
  } finally { loading.value = false }
}
function changedSettings() {
  return Object.fromEntries(changes.value.map(k => [k, settings.value?.[k]]))
}
async function configure(reset = false) {
  if (busy.value || loading.value || !state.admin || !settings.value || !online(props.id)) return
  if (reset && !await confirmDialog('将这台主机的空闲回收时间恢复为 30 分钟、并发上限恢复为 8，并开启所有支持的智能体历史发现？',
    { title: '恢复主机默认设置', confirmText: '恢复', danger: true })) return
  busy.value = true
  try {
    const patch = reset ? Object.fromEntries(supported.value.map(k => [k, defaults[k]])) : changedSettings()
    setSettings(await rpc<Settings>(props.id, 'agent.configure', patch))
    alertUser(reset ? '已恢复主机默认设置' : '已保存主机设置')
    metrics().catch(report)
  } catch (err) { report(err) }
  finally { busy.value = false }
}
async function clear() {
  if (busy.value || !state.admin || !online(props.id)) return
  if (!await confirmDialog('清理这台主机的历史索引缓存和已结束的终端输出？已到回收时间的空闲聊天会释放进程。原生历史和会话记录会保留。',
    { title: '清理主机缓存', confirmText: '清理', danger: true })) return
  busy.value = true
  try {
    await rpc(props.id, 'agent.clearCache')
    alertUser('已清理缓存')
    metrics().catch(report)
  } catch (err) { report(err) }
  finally { busy.value = false }
}
const interval = window.setInterval(() => {
  if (!document.hidden && online(props.id) && !busy.value && !loading.value) metrics().catch(() => {})
}, 12_000)
onUnmounted(() => clearInterval(interval))
watch(() => online(props.id), ready => { if (ready) load() }, { immediate: true })
</script>
<template>
  <div class="stack host-info" :class="{ details: !management }" v-if="online(id)">
    <form v-if="settings" class="box stack" @submit.prevent="configure()">
      <div class="row spread wrap"><strong>运行与历史发现</strong><span class="chip">{{ state.admin ? '指定主机' : '只读' }}</span></div>
      <fieldset class="stack" :disabled="busy || loading || !state.admin">
        <div class="form-grid">
          <label class="field">空闲回收时间（分钟）<input class="control" type="number" inputmode="numeric" v-model.number="settings.idleMinutes" min="1" max="10080" required /></label>
          <label class="field">最大并行任务数<input class="control" type="number" inputmode="numeric" v-model.number="settings.maxParallel" min="1" max="128" required /></label>
        </div>
        <p class="small muted">只回收 Vibe Remote 启动且可续聊的空闲聊天进程。终端和外部进程不受影响。如需保留某个聊天进程，请在会话菜单中选择「保持常驻」。</p>
        <div class="row wrap">
          <label class="check"><input type="checkbox" v-model="settings.codexHistory" />发现 Codex 历史</label>
          <label class="check"><input type="checkbox" v-model="settings.claudeHistory" />发现 Claude 历史</label>
          <label class="check" v-if="base?.piHistory !== undefined"><input type="checkbox" v-model="settings.piHistory" />发现 Pi 历史</label>
          <label class="check" v-if="base?.opencodeHistory !== undefined"><input type="checkbox" v-model="settings.opencodeHistory" />发现 OpenCode 历史</label>
        </div>
        <p class="small muted">仅在授权目录内查找历史。关闭后保留原生记录和已导入的会话。</p>
        <div v-if="state.admin" class="row spread wrap">
          <button type="button" class="btn small ghost" @click="configure(true)"><RotateCcw />恢复默认值</button>
          <button class="btn primary small" :disabled="!dirty">保存设置</button>
        </div>
      </fieldset>
    </form>
    <div class="row spread wrap">
      <strong>{{ info ? info.platform + ' · ' + info.arch : '环境信息' }}</strong>
      <button class="btn small" :disabled="busy || loading" @click="load(true)"><RefreshCw :class="{ spin: loading }" />刷新主机信息</button>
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
      <div class="row wrap muted small"><span>会话 {{ machines[id]?.sessions.length || 0 }}</span><span>运行实例 {{ machines[id]?.sessions.filter(s => s.pid).length || 0 }}</span><span>活动终端 {{ machines[id]?.sessions.filter(s => s.mode === 'terminal' && s.pid).length || 0 }}</span>
        <button v-if="state.admin" type="button" class="btn small" :disabled="busy || loading" @click="clear">清理缓存</button>
      </div>
      <div class="storage-summary row spread wrap">
        <div class="small">
          <strong class="row"><Database />接入端数据</strong>
          <p class="muted small" v-if="storage">总占用 {{ bytes(storage.totalBytes) }} · 消息 {{ storage.sessions.messages }} 条 · 附件 {{ storage.attachments.files }} 个<span v-if="storage.reclaimableBytes"> · 可释放 {{ bytes(storage.reclaimableBytes) }}</span></p>
          <p class="muted small" v-else>缓存 {{ info.cacheBytes != null ? bytes(info.cacheBytes) : '—' }} · 查看与维护主机数据</p>
        </div>
        <button type="button" class="btn small" :disabled="busy" @click="openSettingsPage('storage', id)">管理数据<ChevronRight /></button>
      </div>
      <div class="stack tight"><strong>授权根目录</strong><code v-for="path of info.roots" :key="path">{{ path }}</code><span class="muted">普通 Shell 由主机{{ info.shell ? '启用' : '关闭' }}</span></div>
    </template>
    <AgentStatus v-if="!management" :id="id" />
    <details v-if="info?.diagnostics?.length"><summary>诊断记录</summary><pre>{{ info.diagnostics.join('\n') }}</pre></details>
    <UpdatePanel v-if="state.admin" :host-id="id" :version="info?.version" />
    <span v-else-if="info" class="muted small">接入端 {{ info.version }} · 主机设置由管理员管理</span>
  </div>
  <p v-else class="muted">主机上线后可读取实时资源和配置。</p>
</template>
<style scoped>
.host-info { overflow-wrap: anywhere; }
.details { padding-top: 13px; border-top: 1px solid var(--border); }
fieldset { padding: 0; margin: 0; border: none; min-width: 0; }
.stats { display: grid; grid-template-columns: repeat(2,minmax(0,1fr)); gap: 8px; }
.stats > div { padding: 10px 12px; background: var(--panel); border-radius: 8px; font-size: 13px; font-weight: 500; }
.stats span { font-size: 12px; color: var(--muted); font-weight: 400; margin-bottom: 6px; }
.tight { gap: 5px; }
.storage-summary { padding: 10px 12px; border-radius: 10px; background: var(--panel); border: 1px solid var(--border); gap: 8px; }
.storage-summary strong svg { width: 14px; height: 14px; color: var(--accent); }
pre { margin: 10px 0; white-space: pre-wrap; font-size: 12px; }
summary { cursor: pointer; }
</style>
