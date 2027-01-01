<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { Columns2, Ellipsis, FileCode, GitCompareArrows, List, Maximize2, Minimize2, Plus, Rows2, X } from 'lucide-vue-next'
import { activate, close, create, moveTab, split, view, type Tab } from '../bench'
import { online, session } from '../catalog'
import { prefs, touch } from '../ui'
import AgentIcon from './AgentIcon.vue'
import Modal from './Modal.vue'
const menu = ref<Tab>()
const showTabs = ref(false)
const mouse = ref(false)
const scroll = ref<HTMLDivElement>()
function title(t: Tab) {
  return t.id ? session(t.hostId, t.id)?.title || t.title : t.title
}
function drop(event: DragEvent, key: string) {
  const source = event.dataTransfer?.getData('vibe/tab')
  if (source) moveTab(source, key)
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
  if (prefs.confirmClose && !confirm('关闭其他 ' + others.length + ' 个标签？正在运行的任务将继续。')) return
  for (const t of others) close(t, true)
  menu.value = undefined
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
    <div class="scroll grow" ref="scroll" @pointerdown.capture="mouse = $event.pointerType === 'mouse'" @wheel="e => { if (scroll && Math.abs(e.deltaY) > Math.abs(e.deltaX)) scroll.scrollLeft += e.deltaY }">
      <div v-for="t of view.tabs" class="tab row" :class="{ focused: view.focus === t.key, visible: view.primary === t.key || view.secondary === t.key }" :key="t.key" :draggable="!touch || mouse" @dragstart="e => e.dataTransfer?.setData('vibe/tab', t.key)" @dragover.prevent @drop.prevent="drop($event,t.key)" @contextmenu.prevent="menu = t" @auxclick.middle="close(t)">
        <button class="target row" :title="t.cwd" @click="activate(t)">
          <AgentIcon v-if="t.id" :id="session(t.hostId, t.id)?.agent || ''" />
          <GitCompareArrows v-else-if="t.doc?.kind === 'diff'" /><FileCode v-else />
          <span class="ellipsis">{{ title(t) }}</span>
          <i v-if="touch && t.dirty" class="dot" />
        </button>
        <button v-if="touch" class="icon" :aria-label="'标签操作 · ' + title(t)" title="标签操作" @click="menu = t"><Ellipsis /></button>
        <button v-else class="icon x" aria-label="关闭标签" title="关闭标签" @click="close(t)"><i class="dot" v-if="t.dirty" /><X v-else /></button>
      </div>
      <button v-if="!touch || !view.tabs.length" class="icon plus" title="新建会话" :disabled="!online(view.hostId)" @click="create()"><Plus /></button>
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
</template>
<style scoped>
.tabs { display: flex; height: 42px; flex: none; align-items: stretch; background: var(--panel); border-bottom: 1px solid var(--border); }
.scroll { display: flex; align-items: stretch; overflow-x: auto; scrollbar-width: none; }
.tab { min-width: 108px; max-width: 210px; flex: none; gap: 4px; padding: 0 7px 0 11px; color: var(--muted); border-right: 1px solid var(--border); }
.tab:hover { background: var(--hover); }
.tab.visible { background: var(--surface); color: var(--text); }
.tab.focused { color: var(--accent); font-weight: 550; box-shadow: inset 0 -2px var(--accent); }
.target { height: 100%; min-width: 0; font-size: 13px; cursor: pointer; flex: 1; text-align: left; }
.x { width: 23px; height: 23px; border-radius: 6px; }
.x svg { width: 13px; height: 13px; }
.tools { gap: 0; margin: 4px 5px; }
.plus { margin: auto 5px; }
.tab-entry [aria-current="true"] { background: var(--hover); color: var(--accent); }
html[data-density=compact]:not([data-touch]) .tabs { height: 35px; }
html[data-touch] .tabs { height: 46px; -webkit-touch-callout: none; user-select: none; }
html[data-touch] .tab { min-width: 130px; padding-right: 0; }
html[data-touch] .target { font-size: 14px; }
html[data-touch] .tools { flex: none; margin: 0 3px; }
html[data-touch] .tabs .icon, html[data-touch] .tab-entry .icon { width: 44px; height: 44px; }
html[data-touch] .tab-actions .btn { min-height: 44px; }
</style>
