<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { Columns2, Ellipsis, FileCode, GitCompareArrows, List, Maximize2, Minimize2, Plus, Rows2, X } from 'lucide-vue-next'
import { activate, close, create, moveTab, split, view, type Tab } from '../bench'
import { online, session } from '../catalog'
import { prefs, touch } from '../ui'
import AgentIcon from './AgentIcon.vue'
import Modal from './Modal.vue'
const menu = ref<Tab>()
const pendingClose = ref<Tab[]>()
const showTabs = ref(false)
const mouse = ref(false)
const scroll = ref<HTMLDivElement>()
const track = ref<HTMLDivElement>()
const fadeLeft = ref(false)
const fadeRight = ref(false)
const dragging = ref('')
const insertion = ref<{ key: string; after: boolean }>()
function updateFades() {
  const el = scroll.value
  if (!el) return
  fadeLeft.value = el.scrollLeft > 1
  fadeRight.value = el.scrollLeft + el.clientWidth < el.scrollWidth - 1
}
const measure = new ResizeObserver(updateFades)
onMounted(() => {
  if (scroll.value) measure.observe(scroll.value)
  if (track.value) measure.observe(track.value)
})
onBeforeUnmount(() => measure.disconnect())
function title(t: Tab) {
  return t.id ? session(t.hostId, t.id)?.title || t.title : t.title
}
function startDrag(event: DragEvent, key: string) {
  if (!event.dataTransfer) return
  dragging.value = key
  event.dataTransfer.effectAllowed = 'move'
  event.dataTransfer.setData('vibe/tab', key)
}
function over(event: DragEvent, key: string) {
  if (!dragging.value) return
  event.preventDefault()
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  insertion.value = { key, after: event.clientX >= rect.left + rect.width / 2 }
}
function endDrag() {
  dragging.value = ''
  insertion.value = undefined
}
function drop() {
  const target = insertion.value
  if (target) {
    const src = view.tabs.findIndex(t => t.key === dragging.value)
    const dst = view.tabs.findIndex(t => t.key === target.key)
    // moveTab 使用移除源标签后的索引。
    const index = dst + Number(target.after) - Number(src < dst)
    if (src >= 0 && dst >= 0 && src !== dst && view.tabs[index]) moveTab(dragging.value, view.tabs[index].key)
  }
  endDrag()
  scrollToFocus()
}
function scrollToFocus() {
  nextTick(() => scroll.value?.querySelector('.focused')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }))
}
function shiftTab(tab: Tab, direction: number) {
  const other = view.tabs[view.tabs.indexOf(tab) + direction]
  if (other) moveTab(tab.key, other.key)
  menu.value = undefined
  scrollToFocus()
}
watch(() => view.focus, scrollToFocus, { immediate: true })
function closeOthers(tab: Tab) {
  const others = view.tabs.filter(t => t.key !== tab.key)
  menu.value = undefined
  if (prefs.confirmClose) pendingClose.value = others
  else closeTabs(others)
}
function closeTabs(tabs: Tab[]) {
  pendingClose.value = undefined
  for (const t of tabs) close(t, true)
}
function splitTab(tab: Tab) {
  if (view.focus === tab.key) {
    if (view.secondary) view.secondary = ''
    split()
  } else split(tab.key)
  menu.value = undefined
}
</script>
<template>
  <div class="tabs">
    <div class="strip grow" :class="{ 'fade-left': fadeLeft, 'fade-right': fadeRight }">
      <div class="scroll" ref="scroll" @scroll="updateFades" @pointerdown.capture="mouse = $event.pointerType === 'mouse'" @wheel="e => { if (scroll && Math.abs(e.deltaY) > Math.abs(e.deltaX)) scroll.scrollLeft += e.deltaY }">
        <div class="track" ref="track" @dragend="endDrag">
          <div v-for="t of view.tabs" class="tab row" :key="t.key" :draggable="!touch || mouse"
            :class="{ focused: view.focus === t.key, visible: view.primary === t.key || view.secondary === t.key,
              'insert-before': insertion?.key === t.key && !insertion.after, 'insert-after': insertion?.key === t.key && insertion.after }"
            @dragstart="startDrag($event, t.key)" @dragover="over($event, t.key)" @dragleave="insertion?.key === t.key && (insertion = undefined)"
            @drop.prevent="drop" @contextmenu.prevent="menu = t" @auxclick.middle="close(t)">
            <button class="target row" :title="t.cwd" @click="activate(t)">
              <AgentIcon v-if="t.id" :id="session(t.hostId, t.id)?.agent || ''" />
              <GitCompareArrows v-else-if="t.doc?.kind === 'diff'" /><FileCode v-else />
              <span class="ellipsis">{{ title(t) }}</span>
              <i v-if="touch && t.dirty" class="dot" />
            </button>
            <button v-if="touch" class="icon tab-menu" :aria-label="'标签操作 · ' + title(t)" title="标签操作" @click="menu = t"><Ellipsis /></button>
            <button class="icon x" :aria-label="'关闭标签 · ' + title(t)" title="关闭标签" @click="close(t)"><i class="dot" v-if="!touch && t.dirty" /><X v-else /></button>
          </div>
          <button v-if="!touch || !view.tabs.length" class="icon plus" title="新建会话" :disabled="!online(view.hostId)" @click="create()"><Plus /></button>
        </div>
      </div>
    </div>
    <div class="tools row" v-if="view.tabs.length">
      <button v-if="touch" class="icon" title="新建会话" :disabled="!online(view.hostId)" @click="create()"><Plus /></button>
      <button v-if="touch" class="icon" title="全部标签" aria-label="全部标签" @click="showTabs = true"><List /></button>
      <button class="icon" :class="{ on: view.secondary }" :disabled="view.tabs.length < 2" :title="view.secondary ? '结束分屏' : '分屏查看'" @click="split()"><Columns2 /></button>
      <button class="icon" v-if="view.secondary" title="切换分屏方向" @click="view.split = view.split === 'horizontal' ? 'vertical' : 'horizontal'"><Rows2 /></button>
      <button class="icon" title="最大化或还原" @click="view.maximized = !view.maximized"><Minimize2 v-if="view.maximized" /><Maximize2 v-else /></button>
    </div>
  </div>
  <Modal v-if="showTabs" title="全部标签" @close="showTabs = false">
    <div class="row tab-entry" v-for="t of view.tabs" :key="t.key">
      <button class="menu-item grow" :aria-current="view.focus === t.key" @click="activate(t); showTabs = false; scrollToFocus()">
        <span class="grow"><span class="ellipsis">{{ title(t) }}</span><small class="muted ellipsis">{{ t.doc?.path || t.cwd }}</small></span>
        <i v-if="t.dirty" class="dot" />
      </button>
      <button class="icon" :aria-label="'标签操作 · ' + title(t)" @click="showTabs = false; menu = t"><Ellipsis /></button>
      <button class="icon x" :aria-label="'关闭标签 · ' + title(t)" title="关闭标签" @click="close(t)"><X /></button>
    </div>
  </Modal>
  <Modal v-if="menu" :title="title(menu)" :width="340" @close="menu = undefined">
    <div class="stack tab-actions">
      <button class="btn" :disabled="view.tabs.length < 2" @click="splitTab(menu)">分屏打开</button>
      <div class="row" v-if="touch && view.tabs.length > 1">
        <button class="btn grow" :disabled="view.tabs[0] === menu" @click="shiftTab(menu,-1)">向左移</button>
        <button class="btn grow" :disabled="view.tabs.at(-1) === menu" @click="shiftTab(menu,1)">向右移</button>
      </div>
      <button class="btn" @click="close(menu); menu = undefined">关闭标签</button>
      <button class="btn" :disabled="view.tabs.length < 2" @click="closeOthers(menu)">关闭其他标签</button>
    </div>
  </Modal>
  <Modal v-if="pendingClose" title="关闭其他标签" :width="380" @close="pendingClose = undefined">
    <p>关闭其他 {{ pendingClose.length }} 个标签？正在运行的任务将继续。</p>
    <template #actions>
      <button class="btn" autofocus @click="pendingClose = undefined">取消</button>
      <button class="btn danger" @click="closeTabs(pendingClose)">关闭其他标签</button>
    </template>
  </Modal>
</template>
<style scoped>
.tabs { display: flex; height: 42px; flex: none; align-items: stretch; background: var(--panel); border-bottom: 1px solid var(--border); }
.strip { position: relative; }
.fade-left::before,.fade-right::after { content: ''; pointer-events: none; position: absolute; inset-block: 0; width: 20px; z-index: 1; background: linear-gradient(to right, color-mix(in srgb,var(--text) 16%,transparent), transparent); }
.fade-left::before { left: 0; }
.fade-right::after { right: 0; transform: scaleX(-1); }
.scroll { height: 100%; overflow-x: auto; scrollbar-width: none; }
.track { display: flex; height: 100%; width: max-content; }
.tab { position: relative; min-width: 108px; max-width: 210px; flex: none; gap: 4px; padding: 0 7px 0 11px; color: var(--muted); border-right: 1px solid var(--border); }
.insert-before::before,.insert-after::after { content: ''; position: absolute; inset-block: 3px; width: 3px; background: var(--accent); border-radius: 3px; pointer-events: none; }
.insert-before::before { left: 0; }
.insert-after::after { right: 0; }
.tab:hover { background: var(--hover); }
.tab.visible { background: var(--surface); color: var(--text); }
.tab.focused { color: var(--accent); font-weight: 550; box-shadow: inset 0 -2px var(--accent); }
.target { height: 100%; min-width: 0; font-size: 13px; cursor: pointer; flex: 1; text-align: left; }
.x { width: 23px; height: 23px; border-radius: 6px; }
.x:enabled:hover { color: var(--danger); }
.x svg { width: 13px; height: 13px; }
.tools { gap: 0; margin: 4px 5px; }
.plus { margin: auto 5px; }
.tab-entry [aria-current="true"] { background: var(--hover); color: var(--accent); }
html[data-density=compact]:not([data-touch]) .tabs { height: 35px; }
html[data-touch] .tabs { height: 46px; -webkit-touch-callout: none; user-select: none; }
html[data-touch] .tab { min-width: 152px; max-width: 240px; gap: 2px; padding: 0 3px 0 11px; }
html[data-touch] .target { font-size: 14px; }
html[data-touch] .tools { flex: none; margin: 0 3px; }
html[data-touch] .tabs .icon, html[data-touch] .tab-entry .icon { width: 44px; height: 44px; }
html[data-touch] .tab .icon { width: 34px; height: 44px; }
html[data-touch] .tab .x svg { width: 15px; height: 15px; }
html[data-touch] .tab-actions .btn { min-height: 44px; }
</style>
