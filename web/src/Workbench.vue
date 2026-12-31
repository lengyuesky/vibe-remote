<script setup lang="ts">
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  Bell, ChevronDown, CirclePlus, Command, FileCode2, FolderKanban, Laptop, LockKeyhole, MonitorSmartphone,
  PanelLeft, PanelRight, Plus, Search, Settings2, SquareTerminal, X, ArrowLeft, WifiOff,
} from 'lucide-vue-next'
import { state } from './bridge'
import { hosts, online, requests, pendingHosts, session, unread, useCatalog } from './catalog'
import {
  activate, addMention, close as closeTab, create, currentHost, currentMachine, currentProject, focused,
  openDocument, projectAdded, removeProject, show, switchHost, useLayout, view,
} from './bench'
import { date, mobile, narrow, prefs } from './ui'
import TabBar from './components/TabBar.vue'
import Projects from './components/Projects.vue'
import Modal from './components/Modal.vue'
import StartView from './components/StartView.vue'
import Activity from './components/Activity.vue'
import Devices from './components/Devices.vue'
import SessionPanel from './components/SessionPanel.vue'
import ShellBar from './components/ShellBar.vue'
import NewSession from './components/NewSession.vue'
import Settings from './components/Settings.vue'
import Palette from './components/Palette.vue'
import HistoryView from './components/HistoryView.vue'
import PairHost from './components/PairHost.vue'
const ProjectPicker = defineAsyncComponent(() => import('./workspace/ProjectPicker.vue'))
const WorkspacePanel = defineAsyncComponent(() => import('./workspace/WorkspacePanel.vue'))
const WorkspaceEditor = defineAsyncComponent(() => import('./workspace/WorkspaceEditor.vue'))

useCatalog()
useLayout()
const hostMenu = ref(false)
const width = ref(window.innerWidth)
const narrowPanel = computed(() => narrow.value || width.value * 100 / prefs.zoom - (prefs.left ? prefs.leftSize : 0) - prefs.rightSize < 395)
const right = computed(() => mobile.value ? view.screen === 'files' : !view.maximized && (narrowPanel.value ? view.rightOverlay : prefs.right))
const left = computed(() => mobile.value ? view.screen === 'projects' : !view.maximized && prefs.left)
const shellsAllowed = computed(() => currentMachine.value?.agents.some(a => a.id === 'shell' && a.available))
const hasShell = computed(() => !mobile.value && !view.maximized && view.showShell && shellsAllowed.value)
const showCenter = computed(() => !mobile.value || view.screen === 'view')
const split = computed(() => !mobile.value && !!view.secondary && !view.maximized)
const title = computed(() => {
  if (view.screen === 'view' && focused.value) {
    const t = focused.value
    return t.id ? session(t.hostId, t.id)?.title || t.title : t.title
  }
  return { activity: '动态', projects: '项目', view: '工作台', files: currentProject.value?.name || '项目工具', devices: '设备' }[view.screen]
})
const mobileTabs = ref(false)
const returnTo = ref<'activity' | 'projects' | 'view'>('activity')
const pending = computed(() => state.admin ? requests.value.length + pendingHosts.value.length : 0)
const documentTitle = computed(() => {
  const label = focused.value?.title
  return (unread.value ? '(' + unread.value + ') ' : '') + (label ? label + ' · ' : '') + 'Vibe Remote'
})
watch(documentTitle, v => { document.title = v }, { immediate: true })
watch(() => view.screen, (next, prior) => {
  if (next === 'files') returnTo.value = prior === 'view' ? 'view' : 'projects'
  if (next === 'view' && prior !== 'files') returnTo.value = prior === 'projects' ? 'projects' : 'activity'
  mobileTabs.value = false
})
watch(() => view.dialog, () => { hostMenu.value = false })
function onResize() { width.value = window.innerWidth }
function switchRight() {
  if (mobile.value) view.screen = 'files'
  else if (narrowPanel.value) view.rightOverlay = !view.rightOverlay
  else prefs.right = !prefs.right
}
function chooseHost(id: string) {
  switchHost(id)
  if (mobile.value) view.screen = 'projects'
  hostMenu.value = false
}
function onClick() { hostMenu.value = false }
function resize(e: PointerEvent, side: 'leftSize' | 'rightSize' | 'shellSize') {
  if (e.button !== 0) return
  e.preventDefault()
  const target = e.currentTarget as HTMLElement
  target.setPointerCapture(e.pointerId)
  const initial = prefs[side]
  const drag = (event: PointerEvent) => {
    const shell = side === 'shellSize'
    const delta = shell ? e.clientY - event.clientY : (event.clientX - e.clientX) * (side === 'leftSize' ? 1 : -1)
    const max = shell ? window.innerHeight * 0.7 : side === 'leftSize' ? 410 : 615
    prefs[side] = Math.round(Math.max(shell ? 150 : side === 'leftSize' ? 202 : 280, Math.min(max, initial + delta * 100 / prefs.zoom)))
  }
  function stop() {
    target.removeEventListener('pointermove', drag)
    target.removeEventListener('lostpointercapture', stop)
  }
  target.addEventListener('pointermove', drag)
  target.addEventListener('lostpointercapture', stop)
}
function shortcut(e: KeyboardEvent) {
  if (e.defaultPrevented || e.isComposing || document.querySelector('[role="dialog"]')) return
  if (e.key === 'Escape') {
    view.rightOverlay = false
    view.maximized = false
    hostMenu.value = false
    return
  }
  if (!e.metaKey && !e.ctrlKey) return
  const key = e.key.toLowerCase()
  if (key === 'k') show('search')
  else if (key === ',' ) show('settings')
  else if (key === 'n') create()
  else if (key === 'b') prefs.left = !prefs.left
  else if (key === 'j' && shellsAllowed.value) view.showShell = !view.showShell
  else if (key === 'i' && e.shiftKey) show('activity')
  else if (e.altKey && e.key === 'ArrowRight') switchRight()
  else if (/^[1-9]$/.test(key) && view.tabs[Number(key) - 1]) activate(view.tabs[Number(key) - 1])
  else return
  e.preventDefault()
}
function beforeUnload(event: BeforeUnloadEvent) {
  if (view.tabs.some(t => t.dirty)) { event.preventDefault(); event.returnValue = '' }
}
function notification(event: MessageEvent) { if (event.data?.type === 'notifications') show('activity') }
function hash() {
  if (location.hash === '#inbox') {
    show('activity')
    history.replaceState(null, '', location.pathname)
  }
}
onMounted(() => {
  document.addEventListener('click', onClick)
  window.addEventListener('resize', onResize)
  window.addEventListener('keydown', shortcut)
  window.addEventListener('beforeunload', beforeUnload)
  window.addEventListener('hashchange', hash)
  navigator.serviceWorker?.addEventListener('message', notification)
  hash()
})
onUnmounted(() => {
  document.title = 'Vibe Remote'
  document.removeEventListener('click', onClick)
  window.removeEventListener('resize', onResize)
  window.removeEventListener('keydown', shortcut)
  window.removeEventListener('beforeunload', beforeUnload)
  window.removeEventListener('hashchange', hash)
  navigator.serviceWorker?.removeEventListener('message', notification)
})
</script>

<template>
  <main class="bench">
    <header class="top row">
      <template v-if="mobile">
        <button v-if="view.screen === 'view' || view.screen === 'files'" class="icon" aria-label="返回" @click="view.screen = returnTo === 'view' && view.screen === 'view' ? 'projects' : returnTo"><ArrowLeft /></button>
        <img v-else alt="Vibe Remote" src="/icon-192.png" />
        <strong class="ellipsis mobile-title">{{ title }}</strong>
      </template>
      <template v-else>
        <div class="brand row"><img alt="" src="/icon-192.png" />Vibe Remote</div>
        <button class="icon" aria-label="切换左栏" title="切换左栏" @click="prefs.left = !prefs.left"><PanelLeft /></button>
      </template>
      <div class="host-select" v-if="!mobile || view.screen === 'projects'">
        <button class="row host-btn" aria-label="切换主机" @click.stop="hostMenu = !hostMenu">
          <Laptop v-if="!mobile" /><i class="dot" v-if="currentHost" :class="{ online: online(view.hostId) }" />
          <span class="ellipsis">{{ currentHost?.name || '选择主机' }}</span><ChevronDown />
        </button>
        <div class="menu" v-if="hostMenu">
          <button v-for="h of hosts" :key="h.id" @click="chooseHost(h.id)"><i class="dot" :class="{ online: h.ready }" /><span class="ellipsis grow">{{ h.name }}</span><span class="muted small">{{ h.ready ? '在线' : h.online ? '连接中' : '离线' }}</span></button>
          <button v-if="state.admin" @click="show('pair')"><Plus />添加主机</button>
          <button @click="show('devices')"><MonitorSmartphone />管理设备</button>
        </div>
      </div>
      <span class="grow" />
      <button v-if="!mobile" class="command row" title="命令面板" @click="show('search')"><Search />搜索或输入命令<span class="grow" /><kbd>⌘ K</kbd></button>
      <span class="grow" />
      <template v-if="!mobile">
        <button class="icon" v-if="shellsAllowed" title="普通终端" aria-label="普通终端" :class="{ on: hasShell }" @click="view.showShell = !hasShell; view.maximized = false"><SquareTerminal /></button>
        <button class="icon" aria-label="切换右栏" title="切换右栏" :class="{ on: right }" @click="switchRight"><PanelRight /></button>
        <span class="divider" />
        <button class="icon flag" aria-label="收件箱" title="收件箱" @click="show('activity')"><Bell /><span class="badge" v-if="unread">{{ unread }}</span></button>
        <button class="icon flag" aria-label="设备管理" title="设备管理" @click="show('devices')"><MonitorSmartphone /><span class="badge" v-if="pending">{{ pending }}</span></button>
      </template>
      <template v-else-if="view.screen === 'view'">
        <button class="icon tab-count" title="会话与文件" aria-label="会话与文件" @click="mobileTabs = true">{{ view.tabs.length }}</button>
        <button class="icon" title="文件与 Git" aria-label="文件与 Git" @click="switchRight"><FolderKanban /></button>
      </template>
      <button class="icon" v-else title="命令面板" aria-label="命令面板" @click="show('search')"><Search /></button>
      <button class="icon" v-if="!mobile || view.screen !== 'view'" title="偏好设置" aria-label="偏好设置" @click="show('settings')"><Settings2 /></button>
    </header>
    <div class="note warning offline" v-if="!state.connected"><WifiOff />连接中断，正在重连。{{ state.offlineAt ? '最近同步于 ' + date(state.offlineAt) : '' }}</div>
    <div class="note error offline" v-else-if="state.error">{{ state.error }}</div>
    <div class="layout">
      <section class="mobile-page" v-if="mobile" v-show="view.screen === 'activity'">
        <Activity v-if="hosts.length || pending" /><StartView v-else />
      </section>
      <section class="mobile-page" v-if="mobile && view.screen === 'devices'"><Devices /></section>
      <aside class="left" v-show="left" :style="{ width: mobile ? '100%' : prefs.leftSize + 'px' }">
        <Projects /><div class="grip" v-if="!mobile" @pointerdown="resize($event,'leftSize')" />
      </aside>
      <div class="center" v-show="showCenter">
        <TabBar v-if="!mobile" />
        <div class="panels" :class="{ split, vertical: view.split === 'vertical' }">
          <StartView v-if="!view.tabs.length" />
          <section class="pane" :class="{ second: t.key === view.secondary, focused: view.focus === t.key }" v-for="t in view.tabs" :key="t.key"
            v-show="split ? [view.primary,view.secondary].includes(t.key) : view.focus === t.key" @pointerdown.capture="view.focus !== t.key && activate(t)">
            <SessionPanel v-if="t.id" :id="t.id" :host-id="t.hostId" :active="showCenter && view.focus === t.key" />
            <WorkspaceEditor v-else-if="t.doc" :host-id="t.hostId" :doc="t.doc" @dirty="t.dirty = $event" />
          </section>
        </div>
        <div v-if="hasShell" class="bottom-shell" :style="{ height: prefs.shellSize + 'px' }">
          <div class="grip" @pointerdown="resize($event,'shellSize')" />
          <ShellBar :key="view.hostId" />
        </div>
      </div>
      <div v-if="right && narrowPanel && !mobile" class="dismiss" @click="view.rightOverlay = false" />
      <aside v-if="right" class="right" :class="{ overlay: narrowPanel && !mobile }" :style="{ width: mobile ? '100%' : prefs.rightSize + 'px' }">
        <div v-if="!mobile" class="grip" @pointerdown="resize($event,'rightSize')" />
        <WorkspacePanel :key="JSON.stringify([view.hostId,view.cwd])" :host-id="view.hostId" :path="view.cwd" @open="openDocument" @mention="addMention" @added="projectAdded" @removed="removeProject($event, true)" />
      </aside>
    </div>
    <footer class="status-line row" v-if="!mobile">
      <span class="row" :class="{ success: currentHost?.ready }"><LockKeyhole v-if="currentHost?.ready" /><i v-else class="dot" />{{ currentHost?.ready ? '端到端加密' : currentHost?.online ? '连接中' : '未连接主机' }}</span>
      <span class="muted" v-if="currentHost?.ready && currentHost.latency != null">{{ currentHost.latency }} ms</span>
      <span class="ellipsis grow mono" :title="view.cwd">{{ view.cwd }}</span>
      <span class="row" v-if="currentMachine?.agents.length"><span v-for="a of currentMachine.agents.filter(a => a.available && a.id !== 'shell')" :key="a.id" :title="a.version">{{ a.name }}</span></span>
      <span v-if="state.version">v{{ state.version }}</span>
    </footer>
    <nav class="mobile-nav" aria-label="主导航" v-else-if="view.screen !== 'view' && view.screen !== 'files'">
      <button :class="{ selected: view.screen === 'activity' }" @click="show('activity')"><Bell />动态<span class="badge" v-if="unread">{{ unread }}</span></button>
      <button :class="{ selected: view.screen === 'projects' }" @click="view.screen = 'projects'"><FolderKanban />项目</button>
      <button @click="create()"><CirclePlus />新建</button>
      <button :class="{ selected: view.screen === 'devices' }" @click="show('devices')"><MonitorSmartphone />设备<span class="badge" v-if="pending">{{ pending }}</span></button>
    </nav>
  </main>
  <Modal v-if="view.dialog === 'devices'" title="设备管理" :width="570" @close="show('')"><Devices /></Modal>
  <Modal v-if="view.dialog === 'activity'" title="任务收件箱" :width="540" @close="show('')"><Activity /></Modal>
  <Modal v-if="mobileTabs" title="会话与文件" @close="mobileTabs = false">
    <div class="row" v-for="t of view.tabs" :key="t.key">
      <button class="menu-item grow" @click="activate(t); mobileTabs = false"><FileCode2 /><span class="ellipsis">{{ t.id ? session(t.hostId,t.id)?.title || t.title : t.title }}</span><i v-if="t.dirty" class="dot" /></button>
      <button class="icon" aria-label="关闭标签" @click="closeTab(t)"><X /></button>
    </div>
  </Modal>
  <PairHost v-if="view.dialog === 'pair'" />
  <ProjectPicker v-if="view.dialog === 'project'" :host-id="view.hostId" @close="show('')" @added="projectAdded" />
  <NewSession v-if="view.dialog === 'create'" />
  <Settings v-if="view.dialog === 'settings'" />
  <HistoryView v-if="view.dialog === 'history'" />
  <Palette v-if="view.dialog === 'search'" />
</template>
<style scoped>
.bench { display: flex; height: 100%; min-height: 0; flex-direction: column; background: var(--surface); overflow: hidden; }
.top { position: relative; z-index: 62; min-height: 48px; padding: 6px 12px; flex: none; gap: 6px; background: var(--titlebar); border-bottom: 1px solid var(--border); }
.brand { margin-right: 14px; font-weight: 600; font-size: 15px; letter-spacing: -.45px; flex: none; }
.top img { width: 29px; height: 29px; border-radius: 8px; }
.host-select { position: relative; min-width: 0; max-width: min(200px,24vw); }
.host-btn { padding: 5px 8px; width: 100%; font-size: 12px; font-weight: 500; }
.host-btn:hover { background: var(--hover); }
.host-select .menu { left: 0; width: 230px; top: calc(100% + 7px); }
.command { border: 1px solid var(--border); font-size: 12px; color: var(--muted); background: var(--surface); padding: 5px 8px; width: min(23vw,360px); gap: 7px; }
.command svg { width: 14px; height: 14px; }
.command kbd { font: 11px var(--font); padding: 0 4px; }
.command:hover { border-color: var(--subtle); }
.divider { background: var(--border); height: 18px; width: 1px; margin: 0 2px; }
.flag,.mobile-nav button { position: relative; }
.flag .badge { position: absolute; top: -4px; right: -6px; }
.offline { border-radius: 0; flex: none; padding-block: 6px; }
.layout { flex: 1; min-width: 0; min-height: 0; position: relative; display: flex; align-items: stretch; }
.left,.right,.bottom-shell { position: relative; min-height: 0; min-width: 0; background: var(--panel); flex-shrink: 0; }
.left { border-right: 1px solid var(--border); }
.right { border-left: 1px solid var(--border); }
.right.overlay { position: absolute; top: 0; right: 0; bottom: 0; z-index: 58; box-shadow: var(--shadow); max-width: 82%; }
.dismiss { position: absolute; inset: 0; z-index: 57; background: #09162829; }
.grip { position: absolute; z-index: 55; touch-action: none; }
.grip:hover, .grip:active { background: var(--accent); opacity: .58; }
.left .grip,.right .grip { top: 0; bottom: 0; width: 5px; cursor: col-resize; }
.left .grip { right: -3px; }
.right .grip { left: -3px; }
.bottom-shell { max-height: calc(100% - 116px); }
.bottom-shell .grip { top: -2px; left: 0; right: 0; height: 5px; cursor: row-resize; }
.bottom-shell > :deep(.shell-bar) { height: 100%; }
.center { display: flex; flex-direction: column; flex: 1; min-width: 0; min-height: 0; }
.panels { display: grid; flex: 1; min-width: 0; min-height: 0; grid-template-columns: minmax(0,1fr); grid-template-rows: minmax(0,1fr); }
.panels.split { grid-template-columns: repeat(2,minmax(0,1fr)); background: var(--border); gap: 1px; }
.panels.split.vertical { grid-template-columns: minmax(0,1fr); grid-template-rows: repeat(2,minmax(0,1fr)); }
.pane { position: relative; min-height: 0; min-width: 0; display: flex; flex-direction: column; background: var(--surface); }
.pane.second { order: 2; }
.split .focused::after { content: ''; pointer-events: none; position: absolute; inset: 0; border: 1px solid var(--accent); opacity: .42; }
.status-line { flex: none; background: var(--titlebar); border-top: 1px solid var(--border); color: var(--muted); padding: 4px 13px; font-size: 11px; gap: 14px; }
.status-line svg { height: 12px; width: 12px; }
.mobile-page { overflow: auto; width: 100%; padding: 14px; }
.mobile-nav { display: flex; padding-bottom: env(safe-area-inset-bottom); background: var(--panel); border-top: 1px solid var(--border); }
.mobile-nav button { display: flex; align-items: center; justify-content: center; flex: 1; gap: 3px; padding: 9px 0 6px; flex-direction: column; color: var(--muted); font-size: 11px; }
.mobile-nav button.selected { color: var(--accent); }
.mobile-nav button svg { height: 21px; width: 21px; }
.mobile-nav .badge { position: absolute; top: 4px; left: 54%; }
@media(max-width:760px) {
  .bench { height: 100dvh; padding-top: env(safe-area-inset-top); }
  .top { height: 50px; padding: 6px 10px; gap: 3px; }
  .top img { margin-right: 7px; width: 27px; height: 27px; }
  .mobile-title { font-size: 16px; }
  .host-select { max-width: 39vw; }
  .host-select .menu { left: -77px; }
  .tab-count { border: 1.5px solid currentColor; width: 20px; height: 20px; font-weight: 600; margin: 0 6px; border-radius: 6px; font-size: 12px; }
  .mobile-page, .center, .right { padding-bottom: env(safe-area-inset-bottom); }
  .left, .right { border: none; }
}
</style>
