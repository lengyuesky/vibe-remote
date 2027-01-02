<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { Check, ChevronDown, ChevronRight, Copy, Globe, Laptop, Pencil, Plus, RefreshCw, ShieldAlert, Trash2 } from 'lucide-vue-next'
import { approve, refresh, rename, revoke, state } from '../bridge'
import { hosts, pendingHosts, requests } from '../catalog'
import { show, view } from '../bench'
import { confirmDialog, promptDialog } from '../dialog'
import { alertUser, copyText, date, report } from '../ui'
import HostInfo from './HostInfo.vue'
import DeviceTopology from './DeviceTopology.vue'
const expanded = ref('')
const authorizing = ref('')
const approvalUser = ref<string>()
const selected = ref<string[]>([])
const hours = ref(0)
const busy = ref(false)
const editing = ref(false)
const permanent = computed(() => state.policy?.allowPermanent !== false)
const defaultHours = computed(() => state.policy?.grantHours ?? 0)
const durations = computed(() => {
  const choices = new Set([1, 24, 168, defaultHours.value])
  if (permanent.value) choices.add(0)
  return [...choices].sort((a, b) => a - b)
})
function durationLabel(value: number) {
  const label = value === 0 ? '长期有效' : value === 168 ? '7 天' : value + ' 小时'
  return state.policy && value === defaultHours.value ? label + '（默认）' : label
}
// 授权面板打开时，站点策略或账号状态也可能在其他设备上修改。
watch(durations, choices => {
  if (hours.value !== -1 && !choices.includes(hours.value)) hours.value = defaultHours.value
})
watch(() => state.browsers, browsers => {
  const target = browsers.find(b => b.id === authorizing.value)
  if (!target || target.disabled || target.username !== approvalUser.value || (target.status === 'trusted') !== editing.value) authorizing.value = ''
})
function expand(id: string) { expanded.value = expanded.value === id ? '' : id }
function selectNode(id: string) {
  if (requests.value.some(b => b.id === id)) beginApproval(id)
  else expand(id)
  nextTick(() => document.getElementById('device-' + id)?.scrollIntoView({ block: 'nearest' }))
}
function beginApproval(id: string) {
  const browser = state.browsers.find(b => b.id === id)
  if (!browser || browser.disabled) return
  approvalUser.value = browser.username
  selected.value = [...browser.hosts]
  editing.value = browser.status === 'trusted'
  // 新授权采用站点默认值，调整已有授权时优先保留原截止时间。
  hours.value = editing.value && browser.expires ? -1 : editing.value && permanent.value ? 0 : defaultHours.value
  authorizing.value = authorizing.value === id ? '' : id
  if (authorizing.value && editing.value) {
    nextTick(() => document.getElementById('edit-grant')?.scrollIntoView({ block: 'nearest' }))
  }
}
async function run(action: () => Promise<void>) {
  busy.value = true
  try { await action() }
  catch (err) { report(err) }
  finally { busy.value = false }
}
async function edit(id: string, current: string) {
  const name = (await promptDialog('重命名设备', {
    label: '设备名称', initialValue: current, confirmText: '保存',
    validate(value) {
      const text = value.trim()
      if (!text) return '请输入设备名称'
      if (/\p{Cc}/u.test(text)) return '设备名称不能包含控制字符'
      if (new TextEncoder().encode(text).length > 200) return '设备名称不能超过 200 字节'
    },
  }))?.trim()
  if (name && name !== current) run(() => rename(id, name))
}
async function remove(id: string, name: string) {
  if (await confirmDialog('撤销“' + name + '”的访问权限并断开连接？',
    { title: '撤销设备访问权限', confirmText: '撤销', danger: true })) run(() => revoke(id))
}
function confirmBrowser(id: string) {
  const browser = state.browsers.find(b => b.id === id)
  if (!state.admin || !browser || browser.disabled || browser.username !== approvalUser.value || (!permanent.value && hours.value === 0)) return
  run(async () => {
    await approve(id, selected.value, hours.value, editing.value)
    authorizing.value = ''
    alertUser('授权已提交，等待主机同步')
  })
}
</script>
<template>
  <div class="stack devices">
    <div class="row spread wrap devices-toolbar">
      <span class="row muted"><i class="dot" :class="{ online: state.connected }" />{{ state.connected ? '已连接服务端' : '服务端离线' }}</span>
      <div class="row">
        <button class="icon" title="刷新设备" aria-label="刷新设备" :disabled="busy" @click="run(refresh)"><RefreshCw :class="{ spin: busy }" /></button>
        <button v-if="state.admin" class="btn primary small" :disabled="!state.connected" @click="show('pair')"><Plus />{{ pendingHosts.length ? '确认主机配对' : '添加主机' }}</button>
      </div>
    </div>
    <DeviceTopology :hosts="hosts" :browsers="state.browsers" :selected="authorizing || expanded" @select="selectNode" />
    <template v-if="state.admin">
      <strong v-if="authorizing && editing" class="row">调整主机授权</strong>
      <strong v-else-if="requests.length" class="row warning"><ShieldAlert />等待授权的浏览器</strong>
      <div class="box stack" v-for="b in state.browsers.filter(b => !b.admin && (b.status === 'pending' || b.id === authorizing))" :key="b.id" :id="b.status === 'pending' ? 'device-' + b.id : undefined">
        <div class="row"><Globe /><strong class="grow ellipsis">{{ b.name }}</strong><button v-if="b.status === 'pending'" class="btn small danger" :disabled="busy" @click="remove(b.id,b.name)">拒绝</button><button class="btn small" :disabled="busy || b.disabled" @click="beginApproval(b.id)">{{ authorizing === b.id ? '收起' : '核对指纹' }}</button></div>
        <span v-if="b.username" class="small muted">所属账号 · {{ b.username }}</span>
        <span v-if="b.disabled" class="small warning">账号已停用，暂时无法授权。</span>
        <template v-else-if="authorizing === b.id">
          <p id="edit-grant" class="small muted">{{ b.status === 'pending' ? '与新浏览器显示的指纹核对一致后，选择允许访问的主机。' : '保存后该浏览器会重新连接，只能访问选中的主机。' }}</p>
          <code class="accent">{{ b.fingerprint }}</code>
          <div>
            <label v-for="h in hosts" :key="h.id" class="check"><input type="checkbox" v-model="selected" :value="h.id" />{{ h.name }}</label>
            <span v-if="!hosts.length" class="muted">请先添加一台主机。</span>
          </div>
          <p class="small muted" v-if="editing && !b.expires && !permanent">现有长期授权仍然有效。重新授权时需设置有效期。</p>
          <div class="row">
            <select class="control grow" aria-label="有效期" v-model.number="hours" :disabled="busy">
              <option v-if="editing && b.expires" :value="-1">至 {{ date(b.expires) }}</option>
              <option v-for="duration of durations" :value="duration" :key="duration">{{ durationLabel(duration) }}</option>
            </select>
            <button class="btn primary" :disabled="busy || !selected.length || !state.connected" @click="confirmBrowser(b.id)"><Check />确认授权</button>
          </div>
        </template>
      </div>
    </template>
    <strong>开发主机 · {{ hosts.length }}</strong>
    <p class="muted small" v-if="!hosts.length">{{ state.admin ? '添加安装有 Agent 的主机后即可开始开发。' : '等待管理员对主机授权。' }}</p>
    <div class="box stack" v-for="h in hosts" :key="h.id" :id="'device-' + h.id">
      <div class="row">
        <button class="row grow expand" @click="expand(h.id)">
          <Laptop /><strong class="ellipsis">{{ h.name }}</strong><i class="dot" :class="{ online: h.ready }" />
          <span class="small muted">{{ h.upgradeRequired ? '需升级' : h.ready ? (h.latency != null ? h.latency + ' ms' : '在线') : h.online ? '连接中' : '离线' }}</span>
          <ChevronDown v-if="expanded === h.id" /><ChevronRight v-else />
        </button>
        <template v-if="state.admin">
          <button class="icon" :disabled="!state.connected" title="重命名" @click="edit(h.id,h.name)"><Pencil /></button>
          <button class="icon danger" :disabled="!state.connected" title="移除主机" @click="remove(h.id,h.name)"><Trash2 /></button>
        </template>
      </div>
      <div v-if="h.upgradeRequired" class="note warning">请升级此主机的 Vibe Remote 接入端并重新连接，以支持多设备管理。</div>
      <div v-if="h.error" class="note error">{{ h.error }}</div>
      <template v-if="expanded === h.id">
        <div class="row"><code class="grow muted small">{{ h.fingerprint }}</code><button class="icon" title="复制指纹" @click="copyText(h.fingerprint)"><Copy /></button></div>
        <span v-if="h.expires" class="small muted">授权至 {{ date(h.expires) }}</span>
        <HostInfo :id="h.id" />
      </template>
    </div>
    <strong>浏览器设备</strong>
    <div class="box stack" v-for="b in state.browsers.filter(item => item.status === 'trusted' || (state.admin && item.status === 'unverified'))" :key="b.id" :id="'device-' + b.id">
      <div class="row">
        <button class="row grow expand" @click="expand(b.id)"><Globe /><strong class="ellipsis">{{ b.name }}</strong><span v-if="state.id === b.id" class="chip">当前浏览器</span><ChevronDown v-if="expanded === b.id" /><ChevronRight v-else /></button>
        <template v-if="state.admin">
          <button class="icon" :disabled="!state.connected" title="重命名" @click="edit(b.id,b.name)"><Pencil /></button>
          <button v-if="state.id !== b.id" class="icon danger" :disabled="!state.connected" title="撤销浏览器" @click="remove(b.id,b.name)"><Trash2 /></button>
        </template>
      </div>
      <span v-if="b.username" class="small muted">所属账号 · {{ b.username }}{{ b.admin ? ' · 管理员' : '' }}</span>
      <span v-if="b.disabled" class="small warning">账号已停用，主机授权已暂停。</span>
      <span v-if="b.status === 'unverified'" class="small warning">尚未完成双重验证，请在该浏览器重新登录。</span>
      <div v-if="expanded === b.id" class="stack small muted">
        <div class="row"><code class="grow">{{ b.fingerprint }}</code><button class="icon" title="复制指纹" @click="copyText(b.fingerprint)"><Copy /></button></div>
        <span v-if="b.admin && b.status === 'trusted'">可管理所有主机</span>
        <span v-else-if="!b.admin && b.hosts?.length">已授权 {{ b.hosts.map(id => hosts.find(h => h.id === id)?.name || id).join('、') }}</span>
        <span>{{ date(b.created) }} 添加<template v-if="!b.admin"> · {{ b.expires ? '授权至 ' + date(b.expires) : '长期有效' }}</template></span>
        <button v-if="state.admin && !b.admin && b.status === 'trusted' && b.id !== state.id" class="btn small" :disabled="busy || !state.connected || b.disabled" @click="beginApproval(b.id)">调整主机授权</button>
      </div>
    </div>
    <div v-if="!state.browsers.some(b => b.id === state.id)" :id="'device-' + state.id" class="box stack"><span class="row"><Globe />当前浏览器</span><code>{{ state.fingerprint }}</code></div>
    <button v-if="view.screen === 'devices' && view.dialog !== 'devices'" class="btn" @click="show('settings')">偏好设置与通知</button>
  </div>
</template>
<style scoped>
.devices { overflow-wrap: anywhere; gap: 16px; }
.devices-toolbar { padding: 4px 3px 0; }
.devices > strong { display: flex; align-items: center; gap: 7px; font-size: 14px; letter-spacing: -.1px; }
.devices > strong::before { content: ''; width: 4px; height: 17px; border-radius: 4px; background: var(--accent); }
.expand { text-align: left; padding: 5px 0; }
.expand:hover { color: var(--accent); }
.expand > .small { white-space: nowrap; }
.devices .box { gap: 9px; padding: 10px 13px; }
</style>
