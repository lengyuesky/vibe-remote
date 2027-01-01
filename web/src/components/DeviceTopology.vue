<script setup lang="ts">
import { computed } from 'vue'
import {
  CheckCircle2, CircleAlert, CircleDashed, Cloud, Globe2, Laptop, Network, Server,
  Smartphone, WifiOff,
} from 'lucide-vue-next'
import { state } from '../bridge'
import type { Browser, Host } from '../bridge'

type BrowserNode = Pick<Browser, 'id' | 'name' | 'status' | 'disabled' | 'loggedIn'> & { current?: boolean }

const props = defineProps<{
  hosts: Host[]
  browsers: Browser[]
  selected?: string
}>()
const emit = defineEmits<{ select: [id: string] }>()

const browserNodes = computed<BrowserNode[]>(() => {
  const nodes: BrowserNode[] = props.browsers
    .filter(browser => browser.status === 'trusted' || (state.admin && (browser.status !== 'pending' || !browser.admin)))
    .map(browser => ({
      id: browser.id, name: browser.name, status: browser.status, disabled: browser.disabled,
      loggedIn: browser.loggedIn, current: browser.id === state.id,
    }))
  if (!nodes.some(browser => browser.current) && state.id) {
    nodes.unshift({
      id: state.id, name: '当前浏览器', status: 'trusted', disabled: false, loggedIn: true, current: true,
    })
  }
  return nodes.sort((a, b) => Number(!!b.current) - Number(!!a.current))
})
const browserLabel = computed(() => `${browserNodes.value.length} 个浏览器`)
const hostLabel = computed(() => `${props.hosts.length} 台开发主机`)

function browserState(browser: BrowserNode) {
  if (browser.disabled) return { label: '已停用', tone: 'danger' }
  if (browser.status === 'pending') return { label: '待授权', tone: 'warning' }
  if (browser.status === 'unverified') return { label: '待验证', tone: 'warning' }
  if (browser.current) return state.connected ? { label: '当前在线', tone: 'success' } : { label: '已断开', tone: 'muted' }
  return browser.loggedIn ? { label: '已登录', tone: 'accent' } : { label: '未登录', tone: 'muted' }
}
function hostState(host: Host) {
  if (host.upgradeRequired) return { label: '需升级', tone: 'warning' }
  if (!state.connected) return { label: '状态未知', tone: 'muted' }
  if (host.ready) return { label: host.latency == null ? '在线' : `${host.latency} ms`, tone: 'success' }
  if (host.error) return { label: '连接失败', tone: 'warning' }
  if (host.online) return { label: '连接中', tone: 'accent' }
  return { label: '离线', tone: 'muted' }
}
</script>

<template>
  <section class="topology" aria-labelledby="topology-title">
    <div class="topology-head row spread wrap">
      <div>
        <strong id="topology-title" class="row"><Network />设备网络拓扑</strong>
        <p class="small muted">服务端是安全中继，浏览器和开发主机通过加密通道接入。</p>
      </div>
      <span class="chip">{{ browserLabel }} · {{ hostLabel }}</span>
    </div>
    <div class="topology-canvas" role="group" aria-label="设备网络拓扑图，点击节点查看详情">
      <div class="topology-core">
        <div class="topology-node service-node">
          <span class="node-icon"><Cloud /></span>
          <span class="node-copy"><strong>Vibe Remote</strong><small>服务端中继</small></span>
          <span class="node-state" :class="state.connected ? 'success' : 'danger'"><CheckCircle2 v-if="state.connected" /><WifiOff v-else />{{ state.connected ? '在线' : '离线' }}</span>
        </div>
      </div>
      <div class="topology-connector" aria-hidden="true" />
      <div class="topology-groups">
        <section class="topology-group browser-group" aria-labelledby="browser-group-title">
          <div class="group-label" id="browser-group-title"><Globe2 /><span>浏览器设备</span><span class="muted">{{ browserNodes.length }}</span></div>
          <div class="topology-nodes">
            <button v-for="browser of browserNodes" :key="browser.id" class="topology-node client-node" :title="browser.name" :class="{ selected: selected === browser.id, current: browser.current }"
              :aria-label="browser.name + '，' + browserState(browser).label" :aria-pressed="selected === browser.id" @click="emit('select', browser.id)">
              <span class="node-icon"><Smartphone v-if="browser.current" /><Globe2 v-else /></span>
              <span class="node-copy"><strong class="ellipsis">{{ browser.name }}</strong><small>{{ browser.current ? '当前浏览器' : '其他浏览器' }}</small></span>
              <span class="node-state" :class="browserState(browser).tone"><CheckCircle2 v-if="browserState(browser).tone === 'success'" /><CircleAlert v-else-if="browserState(browser).tone === 'warning' || browserState(browser).tone === 'danger'" /><CircleDashed v-else />{{ browserState(browser).label }}</span>
            </button>
            <div v-if="!browserNodes.length" class="topology-empty">暂无浏览器设备</div>
          </div>
        </section>
        <section class="topology-group host-group" aria-labelledby="host-group-title">
          <div class="group-label" id="host-group-title"><Server /><span>开发主机</span><span class="muted">{{ hosts.length }}</span></div>
          <div class="topology-nodes">
            <button v-for="host of hosts" :key="host.id" class="topology-node client-node host-node" :title="host.name" :class="{ selected: selected === host.id }"
              :aria-label="host.name + '，' + hostState(host).label" :aria-pressed="selected === host.id" @click="emit('select', host.id)">
              <span class="node-icon"><Laptop /></span>
              <span class="node-copy"><strong class="ellipsis">{{ host.name }}</strong><small>Agent 接入端</small></span>
              <span class="node-state" :class="hostState(host).tone"><CheckCircle2 v-if="hostState(host).tone === 'success'" /><CircleAlert v-else-if="hostState(host).tone === 'warning'" /><CircleDashed v-else />{{ hostState(host).label }}</span>
            </button>
            <div v-if="!hosts.length" class="topology-empty">暂无开发主机</div>
          </div>
        </section>
      </div>
    </div>
    <details class="topology-table">
      <summary>查看连接清单</summary>
      <div class="table-scroll">
        <table>
          <thead><tr><th>节点</th><th>角色</th><th>状态</th><th>连接关系</th></tr></thead>
          <tbody>
            <tr><td>Vibe Remote</td><td>服务端中继</td><td>{{ state.connected ? '在线' : '离线' }}</td><td>中心节点</td></tr>
            <tr v-for="browser of browserNodes" :key="'browser-' + browser.id"><td>{{ browser.name }}</td><td>{{ browser.current ? '当前浏览器' : '浏览器设备' }}</td><td>{{ browserState(browser).label }}</td><td>→ Vibe Remote</td></tr>
            <tr v-for="host of hosts" :key="'host-' + host.id"><td>{{ host.name }}</td><td>开发主机</td><td>{{ hostState(host).label }}</td><td>→ Vibe Remote</td></tr>
          </tbody>
        </table>
      </div>
    </details>
  </section>
</template>

<style scoped>
.topology { display: flex; flex-direction: column; gap: 12px; padding: 15px; border: 1px solid var(--border); border-radius: 14px; background: linear-gradient(145deg, var(--surface), var(--panel)); box-shadow: var(--raised); overflow: hidden; }
.topology-head { gap: 10px; }
.topology-head strong { gap: 7px; font-size: 14px; }
.topology-head strong svg { color: var(--accent); width: 17px; }
.topology-head p { margin-top: 2px; }
.topology-canvas { position: relative; display: flex; flex-direction: column; min-width: 0; padding: 4px 1px 1px; }
.topology-core { display: flex; justify-content: center; position: relative; z-index: 1; }
.topology-connector { height: 18px; width: 2px; margin: 0 auto; background: var(--muted); }
.topology-groups { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; position: relative; padding-top: 14px; }
.topology-groups::before { content: ''; position: absolute; top: 0; inset-inline: calc(25% - 3px); height: 14px; border: 2px solid var(--muted); border-bottom: 0; border-radius: 7px 7px 0 0; }
.topology-group { position: relative; min-width: 0; padding: 13px 10px 10px; border: 1px solid var(--border); border-radius: 11px; background: color-mix(in srgb, var(--surface), transparent 15%); }
.group-label { display: flex; align-items: center; gap: 6px; margin-bottom: 9px; color: var(--muted); font-size: 12px; font-weight: 600; }
.group-label svg { width: 15px; height: 15px; color: var(--accent); }
.group-label .muted { margin-left: auto; font-weight: 400; }
.topology-nodes { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 190px), 1fr)); gap: 7px; position: relative; }
.topology-node { min-width: 0; }
.service-node { display: flex; align-items: center; gap: 8px; width: min(100%, 270px); padding: 10px 12px; border: 1px solid color-mix(in srgb, var(--accent), var(--border) 55%); border-radius: 11px; background: var(--surface); box-shadow: 0 0 0 4px var(--accent-soft); }
.service-node .node-state { margin-left: auto; }
.client-node { position: relative; display: grid; grid-template-columns: auto minmax(0, 1fr); grid-template-rows: auto auto; column-gap: 8px; align-items: center; text-align: left; padding: 9px 10px; border: 1px solid var(--border); border-radius: 9px; background: var(--surface); }
.client-node:hover, .client-node.selected { border-color: var(--accent); }
.client-node.selected { box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent), transparent 78%); }
.node-icon { grid-row: 1 / span 2; display: grid; place-items: center; width: 29px; height: 29px; border-radius: 8px; color: var(--accent); background: var(--accent-soft); }
.node-icon svg { width: 17px; height: 17px; }
.node-copy { min-width: 0; line-height: 1.35; }
.node-copy strong, .node-copy small { display: block; min-width: 0; }
.node-copy strong { font-size: 12px; }
.node-copy small { color: var(--muted); font-size: 12px; }
.node-state { display: inline-flex; align-items: center; gap: 3px; grid-column: 2; font-size: 12px; white-space: nowrap; }
.node-state svg { width: 12px; height: 12px; }
.node-state.accent { color: var(--accent); }
.node-state.muted { color: var(--muted); }
.topology-empty { padding: 12px 6px; color: var(--muted); font-size: 12px; text-align: center; }
.topology-table { border-top: 1px solid var(--border); padding-top: 10px; }
.topology-table summary { color: var(--muted); cursor: pointer; font-size: 12px; }
.table-scroll { overflow-x: auto; margin-top: 9px; }
table { border-collapse: collapse; width: 100%; min-width: 480px; font-size: 12px; }
th, td { padding: 7px 8px; text-align: left; border-bottom: 1px solid var(--border); white-space: nowrap; }
th { color: var(--muted); font-weight: 550; }
td:last-child { color: var(--muted); }
@media (max-width: 560px) {
  .topology { padding: 12px; border-radius: 12px; }
  .topology-group { padding: 10px 6px 6px; }
  .client-node { grid-template-columns: minmax(0, 1fr); padding: 8px; gap: 4px; }
  .client-node .node-state { grid-column: 1; }
  .client-node .node-icon { display: none; }
  .group-label { gap: 3px; }
  .topology-node { min-height: 52px; }
}
html[data-touch] .topology-node { min-height: 56px; }
@media (forced-colors: active) {
  .topology-connector { background: CanvasText; }
  .topology-groups::before { border-color: CanvasText; }
  .client-node { border: 1px solid CanvasText; }
}
</style>
