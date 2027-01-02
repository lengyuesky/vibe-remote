<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { AlertTriangle, Check, FolderPlus, LoaderCircle, MessageSquare, ShieldCheck, SquareTerminal } from 'lucide-vue-next'
import { activeHosts, machines, loadProjects } from '../catalog'
import { createProjectSession, openSession, presetKey, show, switchHost, view, type SessionPreset } from '../bench'
import { opencodePermissions, piPermissions, type Options, type Session } from '../groups'
import { cache, cached, rpc, state } from '../bridge'
import { errorText, prefs, report } from '../ui'
import AgentIcon from './AgentIcon.vue'
import AgentOptions from './AgentOptions.vue'
import Modal from './Modal.vue'
const hostId = ref(view.hostId)
const path = ref(view.cwd)
const machine = computed(() => machines[hostId.value])
const project = computed(() => machine.value?.projects.find(p => p.path === path.value))
const available = computed(() => machine.value?.agents?.filter(a => a.available) || [])
const previous = ref<SessionPreset>()
const restoring = ref(false)
let currentKey = ''
const preferredAgent = prefs.defaultAgent
const selectedAgent = ref('')
// 手动选择和账号指定的智能体优先；不可用时再回退，不改写任何偏好。
const agent = computed(() => {
  const list = available.value
  return list.find(a => a.id === selectedAgent.value) || list.find(a => a.id === preferredAgent) ||
    list.find(a => a.id === previous.value?.agent) || list.find(a => a.capabilities.includes('chat')) || list[0]
})
const agentId = computed(() => agent.value?.id || '')
const canChat = computed(() => !!agent.value?.capabilities.includes('chat'))
const canTerminal = computed(() => !!agent.value?.capabilities.includes('terminal'))
const mode = ref<Session['mode']>('chat')
const title = ref('')
const options = ref<Options>({})
const expanded = ref(false)
const trusted = ref(false)
const busy = ref(false)
const error = ref('')
const others = computed(() => machine.value?.sessions.filter(s => s.cwd === path.value && (s.status === 'running' || s.approvals.length > 0)) || [])
watch(hostId, () => { path.value = machine.value?.projects.find(p => !p.missing)?.path || '' })
watch([hostId, path, () => state.accountId || state.id], async ([host, cwd, profile], _, onCleanup) => {
  trusted.value = false
  error.value = ''
  previous.value = undefined
  currentKey = ''
  restoring.value = !!(profile && host && cwd)
  if (!restoring.value) return
  let stale = false
  onCleanup(() => { stale = true })
  try {
    const key = await presetKey(profile, host, cwd)
    if (stale) return
    currentKey = key
    const saved = await cached<SessionPreset>(key)
    if (!stale && saved) previous.value = saved
  } catch {
    // 无法读取本地记录时仍可按原生默认值新建。
  } finally {
    if (!stale) restoring.value = false
  }
}, { immediate: true })
watch([hostId, path, agentId, canChat, canTerminal, previous], () => {
  const saved = previous.value?.agent === agentId.value ? previous.value : undefined
  mode.value = !canChat.value || (saved?.mode === 'terminal' && canTerminal.value) ? 'terminal' : 'chat'
  options.value = saved?.mode === 'chat' && canChat.value ? { ...saved.options } : {}
}, { immediate: true })
watch(mode, () => { expanded.value = false })
function addProject() { switchHost(hostId.value); show('project') }
async function submit() {
  if (!agent.value || !project.value || project.value.missing || busy.value || restoring.value) return
  error.value = ''
  busy.value = true
  const host = hostId.value, cwd = path.value, key = currentKey
  const preset: SessionPreset = {
    agent: agentId.value, mode: mode.value, options: mode.value === 'chat' ? { ...options.value } : {},
  }
  try {
    if (!project.value.trusted) {
      if (!trusted.value) return
      await rpc(host, 'project.trust', { path: cwd })
      await loadProjects(host)
    }
    const s = await createProjectSession(host, cwd, preset, title.value)
    if (key) await cache(key, preset).catch(() => report('会话已创建，但未能保存本次配置'))
    openSession(host, s)
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>
<template>
  <Modal title="新建会话" :busy="busy" :width="540" @close="show('')">
    <form id="create-session" class="stack" @submit.prevent="submit">
      <fieldset class="stack" :disabled="busy || restoring">
        <div class="form-grid">
          <label class="field">主机<select class="control" v-model="hostId"><option v-for="h of activeHosts" :key="h.id" :value="h.id">{{ h.name }}</option></select></label>
          <label class="field">项目目录
            <span class="row"><select class="control grow" v-model="path"><option v-for="p of machine?.projects" :key="p.path" :value="p.path" :disabled="p.missing">{{ p.name }}</option></select><button type="button" class="icon" title="添加项目" @click="addProject"><FolderPlus /></button></span>
          </label>
        </div>
        <code v-if="path" class="muted small path">{{ path }}</code>
        <p v-if="others.length" class="note warning"><AlertTriangle />同一目录有 {{ others.length }} 个活动会话。需要隔离改动时，可从 Git 面板创建独立工作树。</p>
        <div class="agents">
          <button v-for="a of machine?.agents" :key="a.id" class="agent row" :title="a.error || a.version" :disabled="!a.available" type="button" :class="{ active: agentId === a.id }" @click="selectedAgent = a.id">
            <AgentIcon :id="a.id" /><span class="grow ellipsis">{{ a.name }}</span><Check v-if="agentId === a.id" /><small v-else-if="!a.available">不可用</small>
          </button>
        </div>
        <p v-if="!available.length && !machine?.loading" class="note warning">这台主机暂无可用的 Agent。请在设备管理中检测安装环境。</p>
        <div class="switches" v-if="agent">
          <button type="button" class="row" :class="{ active: mode === 'chat' }" :disabled="!canChat" @click="mode = 'chat'"><MessageSquare />聊天</button>
          <button type="button" class="row" :class="{ active: mode === 'terminal' }" :disabled="!canTerminal" @click="mode = 'terminal'"><SquareTerminal />{{ agent.id === 'shell' ? '普通终端' : '原生终端' }}</button>
        </div>
        <label class="field">会话名称<input v-model="title" class="control" maxlength="120" placeholder="可选" /></label>
        <details v-if="mode === 'chat' && agent" @toggle="expanded = ($event.target as HTMLDetailsElement).open">
          <summary>模型与权限 · {{ [options.model, options.effort, options.permission, options.sandbox].filter(Boolean).join(' · ') || '沿用本机设置' }}</summary>
          <AgentOptions v-if="expanded" :key="agentId" :host-id="hostId" :agent="agentId" :cwd="project?.trusted ? path : undefined" v-model="options" />
        </details>
        <p v-if="agentId === 'pi'" class="note warning" role="status"><AlertTriangle />{{ piPermissions }}</p>
        <p v-if="agentId === 'opencode' && mode === 'chat'" class="note" role="status">{{ opencodePermissions }}</p>
        <div class="note warning" v-if="project && !project.trusted">
          <ShieldCheck />
          <div>
            项目配置可能在启动时执行命令或加载 MCP。请核对主机、路径与权限。
            <label class="check"><input type="checkbox" v-model="trusted" required />我信任此项目，允许在该目录启动</label>
          </div>
        </div>
      </fieldset>
      <p v-if="error" class="note error">{{ error }}</p>
    </form>
    <template #actions>
      <button class="btn" :disabled="busy" @click="show('')">取消</button>
      <button class="btn primary" type="submit" form="create-session" :disabled="busy || restoring || !agent || !project || project.missing || (!project.trusted && !trusted)"><LoaderCircle class="spin" v-if="busy" />{{ mode === 'chat' ? '创建会话' : '启动终端' }}</button>
    </template>
  </Modal>
</template>
<style scoped>
fieldset { border: 0; padding: 0; margin: 0; }
.path { overflow-wrap: anywhere; margin-top: -8px; }
.agents { display: grid; grid-template-columns: repeat(auto-fit,minmax(140px,1fr)); gap: 8px; }
.agent { border: 1px solid var(--border); padding: 11px; text-align: left; font-weight: 500; background: var(--surface); }
.agent.active { border-color: var(--accent); color: var(--accent); background: var(--accent-soft); }
.agent:enabled:hover { border-color: var(--accent); }
summary { cursor: pointer; font-weight: 500; overflow-wrap: anywhere; }
details[open] summary { margin-bottom: 10px; }
.check { margin-top: 7px; font-size: 13px; }
</style>
