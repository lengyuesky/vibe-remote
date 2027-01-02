<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  Bell, ChevronDown, FileCode2, FolderKanban, Laptop, LockKeyhole, Megaphone, MonitorSmartphone,
  PanelLeft, PanelRight, Plus, Search, Settings2, SquareTerminal, X, ArrowLeft, WifiOff,
} from 'lucide-vue-next'
import { state } from './bridge'
import { hosts, online, requests, pendingHosts, session, unread, useCatalog } from './catalog'
import {
  activate, addMention, close as closeTab, create, currentHost, currentMachine, currentProject, focused,
  openDocument, projectAdded, removeProject, show, switchHost, useLayout, view,
} from './bench'
import { useMobileHistory } from './mobileHistory'
import { date, keyboardOpen, mobile, narrow, prefs, touch } from './ui'
import { chord, shortcutLabel } from './preferences'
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
const startPage = useLayout()
const settings = ref<InstanceType<typeof Settings>>()
const hostMenu = ref(false)
const hostButton = ref<HTMLButtonElement>()
const hostList = ref<HTMLElement>()
const firstHost = computed(() => !mobile.value && !hosts.value.length && !view.tabs.length)
const layout = ref<HTMLElement>()
const panels = ref<HTMLElement>()
const width = ref(window.innerWidth * 100 / prefs.zoom)
const panelWidth = ref(0)
const panelHeight = ref(0)
const measure = new ResizeObserver(entries => {
  for (const entry of entries) {
    if (entry.target === layout.value) width.value = entry.contentRect.width
    if (entry.target === panels.value) {
      panelWidth.value = entry.contentRect.width
      panelHeight.value = entry.contentRect.height
    }
  }
})
// 分屏时按实际可用宽度收起侧栏，保留用户原来的单栏偏好。
const sideBySide = computed(() => !!view.secondary && view.split === 'horizontal')
const minCenter = computed(() => sideBySide.value ? (touch.value ? 660 : 481) : 395)
const floatLeft = computed(() => (touch.value || sideBySide.value) && !mobile.value && width.value - prefs.leftSize < minCenter.value)
const leftOverlay = ref(false)
// 按启动页临时显示项目列表，不改写平时侧栏的开关。
const startProjects = ref(startPage === 'projects' && !mobile.value)
const showProjects = computed(() => startProjects.value || (floatLeft.value ? leftOverlay.value : prefs.left))
const narrowPanel = computed(() => narrow.value || floatLeft.value || width.value - (showProjects.value ? prefs.leftSize : 0) - prefs.rightSize < minCenter.value)
const right = computed(() => mobile.value ? view.screen === 'files' : !firstHost.value && !view.maximized && (narrowPanel.value ? view.rightOverlay : prefs.right))
const left = computed(() => mobile.value ? view.screen === 'projects' : !firstHost.value && !view.maximized && showProjects.value)
const shellsAllowed = computed(() => currentMachine.value?.agents.some(a => a.id === 'shell' && a.available))
const hasShell = computed(() => !mobile.value && !view.maximized && view.showShell && shellsAllowed.value)
const showCenter = computed(() => !mobile.value || view.screen === 'view')
const split = computed(() => {
  if (mobile.value || !view.secondary || view.maximized) return false
  if (!touch.value) return true
  // 上下分屏每栏至少留出标题、输入区和一条消息的空间。保留分屏选择，旋转或收键盘后自动恢复。
  if (view.split === 'vertical') return !keyboardOpen.value && panelHeight.value >= 420
  return !keyboardOpen.value || panelHeight.value >= 220
})
const vertical = computed(() => view.split === 'vertical')
const fractions = ref({ horizontal: .5, vertical: .5 })
const axis = computed(() => vertical.value ? 'vertical' : 'horizontal')
const minFraction = computed(() => {
  const room = (vertical.value ? panelHeight.value : panelWidth.value) - 1
  const min = vertical.value ? 180 : touch.value ? 300 : 240
  return room > 0 ? Math.min(.5, min / room) : .5
})
function clampFraction(value: number) {
  return Math.max(minFraction.value, Math.min(1 - minFraction.value, value))
}
const fraction = computed(() => clampFraction(fractions.value[axis.value]))
function resizeSplit(event: PointerEvent) {
  if (event.button !== 0 || !event.isPrimary || !panels.value) return
  event.preventDefault()
  const target = event.currentTarget as HTMLElement
  const rect = panels.value.getBoundingClientRect()
  const direction = axis.value
  const start = fraction.value
  const drag = (e: PointerEvent) => {
    if (e.pointerId !== event.pointerId) return
    const delta = direction === 'vertical' ? (e.clientY - event.clientY) / rect.height : (e.clientX - event.clientX) / rect.width
    fractions.value[direction] = clampFraction(start + delta)
  }
  target.setPointerCapture(event.pointerId)
  target.addEventListener('pointermove', drag)
  target.addEventListener('lostpointercapture', () => target.removeEventListener('pointermove', drag), { once: true })
}
function resizeKey(event: KeyboardEvent) {
  const keys = vertical.value ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight']
  if (event.key === 'Enter') fractions.value[axis.value] = .5
  else if (keys.includes(event.key)) fractions.value[axis.value] = clampFraction(fraction.value + (event.key === keys[0] ? -.05 : .05))
  else return
  event.preventDefault()
}
const title = computed(() => {
  if (view.screen === 'view' && focused.value) {
    const t = focused.value
    return t.id ? session(t.hostId, t.id)?.title || t.title : t.title
  }
  return { activity: '动态', projects: '项目', view: '工作台', files: currentProject.value?.name || '项目工具', devices: '设备管理', settings: '设置' }[view.screen]
})
const showMobileTop = computed(() => !mobile.value || !(view.screen === 'settings' && view.settingsPage))
const showMobileNav = computed(() => mobile.value && view.screen !== 'view' && view.screen !== 'files' && !(view.screen === 'settings' && view.settingsPage))
watch(mobile, small => {
  if (small && view.dialog === 'settings') {
    view.dialog = ''
    view.screen = 'settings'
  } else if (!small && view.screen === 'settings') {
    view.screen = 'activity'
    view.dialog = 'settings'
  }
})
function switchMobileScreen(target: 'activity' | 'projects' | 'devices' | 'settings') {
  if (view.screen === 'settings' && view.settingsPage && settings.value && !settings.value.canLeave()) return
  if (target === 'projects') {
    view.settingsPage = ''
    view.screen = 'projects'
  } else show(target)
}
const mobileTabs = ref(false)
const returnTo = ref<'activity' | 'projects' | 'view'>('activity')
const pending = computed(() => state.admin ? requests.value.length + pendingHosts.value.length : 0)
const dismissed = ref('')
try { dismissed.value = sessionStorage.getItem('vibe.dismissedAnnouncement') || '' } catch { /* 临时浏览 */ }

const mobileBack = useMobileHistory(() => !settings.value || settings.value.canLeave())
function dismissAnnouncement() {
  dismissed.value = state.site.announcement
  try { sessionStorage.setItem('vibe.dismissedAnnouncement', dismissed.value) } catch { /* 仅本页隐藏 */ }
}
const documentTitle = computed(() => {
  const label = focused.value?.title
  return (unread.value ? '(' + unread.value + ') ' : '') + (label ? label + ' · ' : '') + state.site.name
})
watch(documentTitle, v => { document.title = v }, { immediate: true })
watch(() => view.screen, (next, prior) => {
  if (next === 'files') returnTo.value = prior === 'view' ? 'view' : 'projects'
  if (next === 'view' && prior !== 'files') returnTo.value = prior === 'projects' ? 'projects' : 'activity'
  mobileTabs.value = false
})
function dismissLeft() {
  leftOverlay.value = false
  if (floatLeft.value) startProjects.value = false
}
function dismissPanels() {
  dismissLeft()
  view.rightOverlay = false
}
watch([mobile, floatLeft, narrowPanel], () => {
  dismissPanels()
  hostMenu.value = mobileTabs.value = false
})
watch(() => view.dialog, dialog => { hostMenu.value = false; if (dialog) dismissLeft() })
function switchLeft() {
  if (mobile.value) { view.screen = 'projects'; return }
  const open = !left.value
  view.maximized = false
  startProjects.value = false
  if (floatLeft.value) {
    view.rightOverlay = false
    leftOverlay.value = open
  } else prefs.left = open
}
function switchRight() {
  dismissLeft()
  view.maximized = false
  if (mobile.value) view.screen = 'files'
  else if (narrowPanel.value) view.rightOverlay = !view.rightOverlay
  else prefs.right = !prefs.right
}
function switchTerminal() {
  view.showShell = !hasShell.value
  view.maximized = false
}
function mobileReturn() {
  if (mobileBack()) return
  view.screen = returnTo.value === 'view' && view.screen === 'view' ? 'projects' : returnTo.value
}
function chooseHost(id: string) {
  switchHost(id)
  if (mobile.value) view.screen = 'projects'
  hostMenu.value = false
  hostButton.value?.focus()
}
async function toggleHost(event: MouseEvent) {
  hostMenu.value = !hostMenu.value
  if (hostMenu.value && event.detail === 0) {
    await nextTick()
    hostList.value?.querySelector('button')?.focus()
  }
}
async function hostKey(event: KeyboardEvent) {
  if (event.key === 'Tab') { hostMenu.value = false; return }
  if (event.key === 'Escape' && hostMenu.value) {
    event.preventDefault()
    hostMenu.value = false
    hostButton.value?.focus()
    return
  }
  if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return
  event.preventDefault()
  hostMenu.value = true
  await nextTick()
  const items = Array.from(hostList.value?.querySelectorAll('button') || [])
  const current = items.findIndex(item => item === document.activeElement)
  const last = items.length - 1
  let index = 0
  if (event.key === 'End') index = last
  if (event.key === 'ArrowUp') index = current <= 0 ? last : current - 1
  if (event.key === 'ArrowDown') index = current === last ? 0 : current + 1
  items[index]?.focus()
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
  if (e.defaultPrevented || e.isComposing || e.keyCode === 229 || document.querySelector('[role="dialog"]')) return
  if (e.target instanceof Element && e.target.closest('.xterm')) return
  if (e.key === 'Escape') {
    dismissPanels()
    view.maximized = false
    hostMenu.value = false
    return
  }
  const key = chord(e)
  if (!key || e.repeat) return
  if (e.target instanceof Element && e.target.closest('input, textarea, [contenteditable=true]') &&
    (e.key === 'ArrowRight' || e.ctrlKey && e.altKey)) return
  if (key === prefs.keySearch) show('search')
  else if (key === prefs.keySettings) show('settings')
  else if (key === prefs.keyCreate) create()
  else if (key === prefs.keyLeft && !firstHost.value) switchLeft()
  else if (key === prefs.keyRight && !firstHost.value) switchRight()
  else if (key === prefs.keyTerminal && !mobile.value && shellsAllowed.value) switchTerminal()
  else if (key === prefs.keyActivity) show('activity')
  else if (/^[1-9]$/.test(key) && view.tabs[Number(key) - 1]) activate(view.tabs[Number(key) - 1])
  else return
  e.preventDefault()
}
function beforeUnload(event: BeforeUnloadEvent) {
  if (settings.value?.dirty || view.tabs.some(t => t.dirty)) { event.preventDefault(); event.returnValue = '' }
}
function openInbox() {
  if (!settings.value || settings.value.canLeave()) show('activity')
}
function notification(event: MessageEvent) { if (event.data?.type === 'notifications') openInbox() }
function hash() {
  if (location.hash === '#inbox') {
    openInbox()
    history.replaceState(history.state, '', location.pathname + location.search)
  }
}
onMounted(() => {
  document.addEventListener('click', onClick)
  if (layout.value) measure.observe(layout.value)
  if (panels.value) measure.observe(panels.value)
  window.addEventListener('keydown', shortcut)
  window.addEventListener('beforeunload', beforeUnload)
  window.addEventListener('hashchange', hash)
  navigator.serviceWorker?.addEventListener('message', notification)
  hash()
})
onUnmounted(() => {
  document.removeEventListener('click', onClick)
  measure.disconnect()
  window.removeEventListener('keydown', shortcut)
  window.removeEventListener('beforeunload', beforeUnload)
  window.removeEventListener('hashchange', hash)
  navigator.serviceWorker?.removeEventListener('message', notification)
})
</script>

<template>
  <main class="bench">
    <header v-if="showMobileTop" class="top row">
      <template v-if="mobile">
        <button v-if="view.screen === 'view' || view.screen === 'files'" class="icon" aria-label="返回" @click="mobileReturn"><ArrowLeft /></button>
        <img v-else :alt="state.site.name" src="/icon-192.png" />
        <strong class="ellipsis mobile-title">{{ title }}</strong>
      </template>
      <template v-else>
        <div class="brand row" :class="{ welcome: firstHost }"><img alt="" src="/icon-192.png" /><span class="ellipsis" :title="state.site.name">{{ state.site.name }}</span></div>
        <button v-if="!firstHost" class="icon" aria-label="切换左栏" :title="'切换左栏 · ' + shortcutLabel('keyLeft')" :aria-expanded="left" @click="switchLeft"><PanelLeft /></button>
      </template>
      <div class="host-select" v-if="!firstHost && (!mobile || view.screen === 'projects')" @keydown="hostKey">
        <button ref="hostButton" class="row host-btn" aria-label="切换主机" aria-haspopup="menu" :aria-expanded="hostMenu" :aria-controls="hostMenu ? 'host-menu' : undefined" @click.stop="toggleHost">
          <Laptop v-if="!mobile" /><i class="dot" v-if="currentHost" :class="{ online: online(view.hostId) }" />
          <span class="ellipsis">{{ currentHost?.name || '选择主机' }}</span><ChevronDown />
        </button>
        <div class="menu" v-if="hostMenu" id="host-menu" ref="hostList" role="menu" aria-label="切换主机">
          <button v-for="h of hosts" :key="h.id" role="menuitem" tabindex="-1" :aria-current="view.hostId === h.id" @click="chooseHost(h.id)"><i class="dot" :class="{ online: h.ready }" /><span class="ellipsis grow">{{ h.name }}</span><span class="muted small">{{ h.ready ? '在线' : h.online ? '连接中' : '离线' }}</span></button>
          <button v-if="state.admin" role="menuitem" tabindex="-1" @click="show('pair')"><Plus />添加主机</button>
          <button role="menuitem" tabindex="-1" @click="show('devices')"><MonitorSmartphone />设备管理</button>
        </div>
      </div>
      <span class="grow" />
      <button v-if="!mobile" class="command row" title="命令面板" aria-label="命令面板" @click="show('search')"><Search /><span class="ellipsis">搜索或输入命令</span><span class="grow" /><kbd>{{ shortcutLabel('keySearch') }}</kbd></button>
      <span class="grow" />
      <template v-if="!mobile">
        <button class="icon" v-if="shellsAllowed" :title="'普通终端 · ' + shortcutLabel('keyTerminal')" aria-label="普通终端" :class="{ on: hasShell }" @click="switchTerminal"><SquareTerminal /></button>
        <button v-if="!firstHost" class="icon" aria-label="切换右栏" :title="'切换右栏 · ' + shortcutLabel('keyRight')" :aria-expanded="right" :class="{ on: right }" @click="switchRight"><PanelRight /></button>
        <span v-if="!firstHost" class="divider" />
        <button class="icon flag" aria-label="收件箱" :title="'收件箱 · ' + shortcutLabel('keyActivity')" @click="show('activity')"><Bell /><span class="badge" v-if="unread">{{ unread }}</span></button>
        <button class="icon flag" aria-label="设备管理" title="设备管理" @click="show('devices')"><MonitorSmartphone /><span class="badge" v-if="pending">{{ pending }}</span></button>
      </template>
      <template v-else-if="view.screen === 'view' && view.tabs.length">
        <button class="icon tab-count" title="会话与文件" aria-label="会话与文件" @click="mobileTabs = true">{{ view.tabs.length }}</button>
        <button class="icon" title="文件与 Git" aria-label="文件与 Git" @click="switchRight"><FolderKanban /></button>
      </template>
      <button class="icon" v-else title="命令面板" aria-label="命令面板" @click="show('search')"><Search /></button>
      <button class="icon" v-if="!mobile || (view.screen !== 'view' && view.screen !== 'settings') || (view.screen === 'view' && !view.tabs.length)" :title="'偏好设置 · ' + shortcutLabel('keySettings')" aria-label="偏好设置" @click="show('settings')"><Settings2 /></button>
    </header>
    <div class="announcement row" v-if="state.site.announcement && state.site.announcement !== dismissed" role="status">
      <Megaphone /><span class="grow">{{ state.site.announcement }}</span>
      <button class="icon" aria-label="关闭系统公告" @click="dismissAnnouncement"><X /></button>
    </div>
    <div class="note warning offline" v-if="!state.connected"><WifiOff />连接中断，正在重连。{{ state.offlineAt ? '最近同步于 ' + date(state.offlineAt) : '' }}</div>
    <div class="note error offline" v-else-if="state.error">{{ state.error }}</div>
    <div class="layout" ref="layout">
      <section class="mobile-page" v-if="mobile" v-show="view.screen === 'activity'">
        <Activity><StartView v-if="!hosts.length && !pending" /></Activity>
      </section>
      <section class="mobile-page" v-if="mobile && view.screen === 'devices'"><Devices /></section>
      <section class="mobile-settings-page" v-if="mobile && view.screen === 'settings'"><Settings ref="settings" inline /></section>
      <Transition name="slide" :css="floatLeft && !prefs.reduceMotion">
        <aside class="left" :class="{ overlay: floatLeft }" v-show="left" :style="{ width: mobile ? '100%' : prefs.leftSize + 'px' }">
          <Projects @opened="dismissLeft" /><div class="grip" v-if="!mobile" @pointerdown="resize($event,'leftSize')" />
        </aside>
      </Transition>
      <div class="center" v-show="showCenter">
        <TabBar v-if="!mobile && !firstHost" />
        <div class="panels" ref="panels" :class="{ split, vertical }" :style="{ '--share': fraction }">
          <StartView v-if="!view.tabs.length" />
          <div v-if="split" class="splitter" role="separator" tabindex="0" aria-label="调整分屏比例" title="拖动调整分屏比例，双击复位"
            :aria-orientation="vertical ? 'horizontal' : 'vertical'" :aria-valuenow="Math.round(fraction * 100)"
            :aria-valuemin="Math.round(minFraction * 100)" :aria-valuemax="Math.round((1 - minFraction) * 100)"
            @pointerdown="resizeSplit" @keydown="resizeKey" @dblclick="fractions[axis] = .5" />
          <section class="pane" :class="{ second: t.key === view.secondary, focused: view.focus === t.key }" v-for="t in view.tabs" :key="t.key"
            v-show="split ? [view.primary,view.secondary].includes(t.key) : view.focus === t.key" @pointerdown.capture="view.focus !== t.key && activate(t)">
            <SessionPanel v-if="t.id" :id="t.id" :host-id="t.hostId" :active="showCenter && view.focus === t.key" :visible="showCenter && (split ? [view.primary, view.secondary].includes(t.key) : view.focus === t.key)" />
            <WorkspaceEditor v-else-if="t.doc" :host-id="t.hostId" :doc="t.doc" @dirty="t.dirty = $event" @open="switchHost(t.hostId, t.cwd); openDocument($event)" />
          </section>
        </div>
        <div v-if="hasShell" class="bottom-shell" :style="{ height: prefs.shellSize + 'px' }">
          <div class="grip" @pointerdown="resize($event,'shellSize')" />
          <ShellBar :key="view.hostId" />
        </div>
      </div>
      <Transition name="fade" :css="!prefs.reduceMotion">
        <div v-if="!mobile && ((right && narrowPanel) || (left && floatLeft))" class="dismiss" @click="dismissPanels" />
      </Transition>
      <Transition name="slide" :css="narrowPanel && !mobile && !prefs.reduceMotion">
        <aside v-if="right" class="right" :class="{ overlay: narrowPanel && !mobile }" :style="{ width: mobile ? '100%' : prefs.rightSize + 'px' }">
          <div v-if="!mobile" class="grip" @pointerdown="resize($event,'rightSize')" />
          <WorkspacePanel :key="JSON.stringify([view.hostId,view.cwd])" :host-id="view.hostId" :path="view.cwd" @open="openDocument" @mention="addMention" @added="projectAdded" @removed="removeProject($event, true)" />
        </aside>
      </Transition>
    </div>
    <footer class="status-line row" v-if="!mobile && !firstHost">
      <span class="row" :class="{ success: currentHost?.ready }"><LockKeyhole v-if="currentHost?.ready" /><i v-else class="dot" />{{ currentHost?.ready ? '端到端加密' : currentHost?.online ? '连接中' : '未连接主机' }}</span>
      <span class="muted" v-if="currentHost?.ready && currentHost.latency != null">{{ currentHost.latency }} ms</span>
      <span class="ellipsis grow mono" :title="view.cwd">{{ view.cwd }}</span>
      <span class="row" v-if="currentMachine?.agents.length"><span v-for="a of currentMachine.agents.filter(a => a.available && a.id !== 'shell')" :key="a.id" :title="a.version">{{ a.name }}</span></span>
      <span v-if="state.version">v{{ state.version }}</span>
    </footer>
    <nav class="mobile-nav" aria-label="主导航" v-else-if="showMobileNav">
      <button :class="{ selected: view.screen === 'activity' }" @click="switchMobileScreen('activity')"><Bell />动态<span class="badge" v-if="unread">{{ unread }}</span></button>
      <button :class="{ selected: view.screen === 'projects' }" @click="switchMobileScreen('projects')"><FolderKanban />项目</button>
      <button :class="{ selected: view.screen === 'devices' }" @click="switchMobileScreen('devices')"><MonitorSmartphone />设备管理<span class="badge" v-if="pending">{{ pending }}</span></button>
      <button :class="{ selected: view.screen === 'settings' }" @click="switchMobileScreen('settings')"><Settings2 />设置</button>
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
  <Settings v-if="!mobile && view.dialog === 'settings'" ref="settings" />
  <HistoryView v-if="view.dialog === 'history'" />
  <Palette v-if="view.dialog === 'search'" :panels="!firstHost" :shell="!!shellsAllowed" @left="switchLeft" @right="switchRight" @terminal="switchTerminal" />
</template>
<style scoped>
.bench { display: flex; height: 100%; min-height: 0; flex-direction: column; background: var(--surface); overflow: hidden; }
.top { position: relative; z-index: 62; min-height: 52px; padding: 8px 15px; flex: none; gap: 5px; background: var(--titlebar); border-bottom: 1px solid var(--border); }
.brand { margin-right: 12px; padding-right: 17px; border-right: 1px solid var(--border); font-weight: 640; font-size: 16px; letter-spacing: -.48px; max-width: min(26vw,320px); }
.brand.welcome { border: 0; }
.top .icon { width: 32px; height: 32px; }
.top img { width: 30px; height: 30px; border-radius: 9px; }
.host-select { position: relative; min-width: 0; max-width: min(200px,24vw); }
.host-btn { padding: 7px 9px; width: 100%; font-size: 13px; font-weight: 520; gap: 7px; }
.host-btn svg:last-child { color: var(--subtle); width: 14px; }
.host-btn:hover { background: var(--hover); }
.host-select .menu { left: 0; width: 230px; top: calc(100% + 7px); }
.host-select .menu button:focus-visible { outline-offset: -2px; background: var(--hover); }
.command { border: 1px solid var(--border); font-size: 12px; color: var(--muted); background: var(--panel); padding: 6px 9px 6px 12px; border-radius: 10px; width: min(27vw,390px); gap: 9px; }
.command svg { width: 14px; height: 14px; }
.command kbd { font: 11px/1.6 var(--font); padding: 0 5px; background: var(--surface); white-space: nowrap; }
.command:hover { border-color: var(--outline); background: var(--surface); box-shadow: var(--raised); }
.divider { background: var(--border); height: 18px; width: 1px; margin: 0 2px; }
.flag,.mobile-nav button { position: relative; }
.flag .badge { position: absolute; top: -4px; right: -6px; }
.offline { border-radius: 0; flex: none; padding-block: 6px; }
.announcement { flex: none; color: var(--accent); background: var(--accent-soft); padding: 3px 10px 3px 16px; font-size: 12px; }
.announcement span { white-space: pre-wrap; overflow-wrap: anywhere; max-height: min(4.5em,18dvh); overflow: auto; }
html[data-keyboard] .announcement { display: none; }
html[data-density=compact]:not([data-touch]) .top { min-height: 42px; padding-block: 4px; }
html[data-density=compact] .status-line { padding-block: 2px; }
.layout { flex: 1; min-width: 0; min-height: 0; position: relative; display: flex; align-items: stretch; }
.left,.right,.bottom-shell { position: relative; min-height: 0; min-width: 0; background: var(--panel); flex-shrink: 0; }
.left { border-right: 1px solid var(--border); }
.right { border-left: 1px solid var(--border); }
.overlay { position: absolute; top: 0; bottom: 0; z-index: 58; box-shadow: var(--shadow); max-width: 82%; }
.right.overlay { right: 0; }
.left.overlay { left: 0; }
.dismiss { position: absolute; inset: 0; z-index: 57; background: #09162829; }
@media (prefers-reduced-motion: no-preference) {
  html:not([data-reduce-motion]) .overlay:is(.slide-enter-active,.slide-leave-active) { transition: transform .16s ease-out, opacity .16s; }
  html:not([data-reduce-motion]) .dismiss:is(.fade-enter-active,.fade-leave-active) { transition: opacity .16s; }
  .overlay:is(.slide-enter-from,.slide-leave-to) { opacity: 0; transform: translateX(16px); }
  .left.overlay:is(.slide-enter-from,.slide-leave-to) { transform: translateX(-16px); }
  .fade-enter-from,.fade-leave-to { opacity: 0; }
}
.slide-leave-active,.fade-leave-active { pointer-events: none; }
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
.panels.split { --tracks: calc((100% - 1px) * var(--share)) 1px minmax(0,1fr); grid-template-columns: var(--tracks); }
.panels.split.vertical { grid-template-columns: minmax(0,1fr); grid-template-rows: var(--tracks); }
.splitter { position: relative; order: 1; z-index: 54; background: var(--border); cursor: col-resize; touch-action: none; user-select: none; }
.splitter::before { content: ''; position: absolute; inset: 0 -5px; }
.vertical .splitter { cursor: row-resize; }
.vertical .splitter::before { inset: -5px 0; }
.splitter:is(:hover,:active,:focus-visible) { background: var(--accent); box-shadow: 0 0 0 1px var(--accent); }
.pane { position: relative; min-height: 0; min-width: 0; display: flex; flex-direction: column; background: var(--surface); }
.pane.second { order: 2; }
.split .focused::after { content: ''; pointer-events: none; position: absolute; inset: 0; border: 1px solid var(--accent); opacity: .42; }
.status-line { flex: none; background: var(--titlebar); border-top: 1px solid var(--border); color: var(--muted); padding: 4px 13px; font-size: 11px; gap: 14px; }
.status-line svg { height: 12px; width: 12px; }
.mobile-page { overflow: auto; width: 100%; padding: 14px; }
.mobile-settings-page { width: 100%; height: 100%; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
.mobile-nav { display: flex; padding: 4px 6px calc(4px + var(--safe-bottom)); background: var(--titlebar); border-top: 1px solid var(--border); }
.mobile-nav button { display: flex; align-items: center; justify-content: center; flex: 1; gap: 3px; padding: 9px 0 6px; flex-direction: column; color: var(--muted); font-size: 11px; }
.mobile-nav button.selected { color: var(--accent); background: var(--accent-soft); font-weight: 550; border-radius: 12px; }
.mobile-nav button svg { height: 21px; width: 21px; }
.mobile-nav .badge { position: absolute; top: 4px; left: 54%; }
@media(max-width:760px) {
  .bench { padding-top: env(safe-area-inset-top); }
  .top { height: 50px; padding: 6px 10px; gap: 3px; }
  .top img { margin-right: 7px; width: 27px; height: 27px; }
  .mobile-title { font-size: 16px; }
  .host-select { position: static; max-width: 39vw; }
  .host-select .menu { inset-inline: 10px; margin-inline: auto; width: auto; min-width: 0; max-height: min(460px,calc(var(--app-height) - 120px - var(--safe-bottom))); }
  .tab-count { border: 1.5px solid currentColor; width: 20px; height: 20px; font-weight: 600; margin: 0 6px; border-radius: 6px; font-size: 12px; }
  .center, .right { padding-bottom: var(--safe-bottom); }
  .left, .right { border: none; }
}
@media (min-width: 761px) {
  html[data-touch] .bench { padding-block: env(safe-area-inset-top) var(--safe-bottom); }
}
html[data-touch] .top { padding: 2px 8px; gap: 3px; min-height: 48px; }
html[data-touch] .top .icon, html[data-touch] .host-btn, html[data-touch] .command { min-height: 44px; min-width: 44px; }
html[data-touch] .top .badge { top: 0; right: 0; }
html[data-touch] .tab-count { width: auto; margin: 0; border: 0; font-size: 15px; background: var(--hover); }
html[data-touch] .command { min-height: 40px; }
html[data-touch] .host-select .menu { top: 100%; }
html[data-touch] .left .grip, html[data-touch] .right .grip { width: 14px; }
html[data-touch] .left .grip { right: -7px; }
html[data-touch] .right .grip { left: -7px; }
html[data-touch] .bottom-shell .grip { top: -6px; height: 12px; }
html[data-touch] .grip:not(:active) { background: transparent; }
html[data-touch] .center { position: relative; }
html[data-touch] .command kbd, html[data-compact] .status-line, html[data-keyboard] .status-line { display: none; }
@media (max-width: 1024px) {
  html[data-touch] .brand:not(.welcome) { display: none; }
}
/* 横屏空间不足时，普通终端盖在会话上方。收起时保留原来的分屏与草稿。 */
html[data-compact] .bottom-shell, html[data-keyboard] .bottom-shell:focus-within {
  position: absolute; inset: 0; z-index: 56; height: auto !important; max-height: none;
}
html[data-compact] .bottom-shell .grip,
html[data-keyboard] .center:has(.panels :focus) .bottom-shell,
html[data-keyboard][data-compact] .bench:has(.center :focus) .top,
html[data-keyboard][data-compact] .center:focus-within > :deep(.tabs) { display: none; }
</style>
