<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { Columns2, FileCode, GitCompareArrows, Maximize2, Minimize2, Plus, Rows2, X } from 'lucide-vue-next'
import { activate, close, create, moveTab, split, view, type Tab } from '../bench'
import { online, session } from '../catalog'
import AgentIcon from './AgentIcon.vue'
import Modal from './Modal.vue'
const menu = ref<Tab>()
const scroll = ref<HTMLDivElement>()
function drop(event: DragEvent, key: string) {
  const source = event.dataTransfer?.getData('vibe/tab')
  if (source) moveTab(source, key)
}
function scrollToFocus() {
  nextTick(() => scroll.value?.querySelector('.focused')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }))
}
watch(() => view.focus, scrollToFocus, { immediate: true })
function closeOthers(tab: Tab) {
  for (const t of [...view.tabs]) if (t.key !== tab.key) close(t)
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
    <div class="scroll grow" ref="scroll" @wheel="e => { if (scroll && Math.abs(e.deltaY) > Math.abs(e.deltaX)) scroll.scrollLeft += e.deltaY }">
      <div v-for="t of view.tabs" class="tab row" :class="{ focused: view.focus === t.key, visible: view.primary === t.key || view.secondary === t.key }" :key="t.key" draggable="true" @dragstart="e => e.dataTransfer?.setData('vibe/tab', t.key)" @dragover.prevent @drop.prevent="drop($event,t.key)" @contextmenu.prevent="menu = t" @auxclick.middle="close(t)">
        <button class="target row" :title="t.cwd" @click="activate(t)">
          <AgentIcon v-if="t.id" :id="session(t.hostId, t.id)?.agent || ''" />
          <GitCompareArrows v-else-if="t.doc?.kind === 'diff'" /><FileCode v-else />
          <span class="ellipsis">{{ t.id ? session(t.hostId, t.id)?.title || t.title : t.title }}</span>
        </button>
        <button class="icon x" aria-label="关闭标签" title="关闭标签" @click="close(t)"><i class="dot" v-if="t.dirty" /><X v-else /></button>
      </div>
      <button class="icon plus" title="新建会话" :disabled="!online(view.hostId)" @click="create()"><Plus /></button>
    </div>
    <div class="tools row" v-if="view.tabs.length">
      <button class="icon" :class="{ on: view.secondary }" :disabled="view.tabs.length < 2" :title="view.secondary ? '结束分屏' : '分屏查看'" @click="split()"><Columns2 /></button>
      <button class="icon" v-if="view.secondary" title="切换分屏方向" @click="view.split = view.split === 'horizontal' ? 'vertical' : 'horizontal'"><Rows2 /></button>
      <button class="icon" title="最大化或还原" @click="view.maximized = !view.maximized"><Minimize2 v-if="view.maximized" /><Maximize2 v-else /></button>
    </div>
  </div>
  <Modal v-if="menu" :title="menu.title" :width="340" @close="menu = undefined">
    <div class="stack">
      <button class="btn" :disabled="view.tabs.length < 2" @click="splitTab(menu)">分屏打开</button>
      <button class="btn" @click="close(menu); menu = undefined">关闭标签</button>
      <button class="btn" :disabled="view.tabs.length < 2" @click="closeOthers(menu)">关闭其他标签</button>
    </div>
  </Modal>
</template>
<style scoped>
.tabs { display: flex; height: 38px; flex: none; align-items: stretch; background: var(--panel); border-bottom: 1px solid var(--border); }
.scroll { display: flex; align-items: stretch; overflow-x: auto; scrollbar-width: none; }
.tab { min-width: 90px; max-width: 210px; flex: none; gap: 4px; padding: 0 7px 0 11px; color: var(--muted); border-right: 1px solid var(--border); }
.tab:hover { background: var(--hover); }
.tab.visible { background: var(--surface); color: var(--text); }
.tab.focused { box-shadow: inset 0 2px var(--accent); }
.target { height: 100%; min-width: 0; font-size: 12px; cursor: default; flex: 1; text-align: left; }
.x { width: 21px; height: 21px; }
.x svg { width: 13px; height: 13px; }
.tools { gap: 0; margin: 4px 5px; }
.plus { margin: auto 5px; }
</style>
