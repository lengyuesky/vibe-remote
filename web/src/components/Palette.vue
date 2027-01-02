<script setup lang="ts">
import { computed, ref, watch, type Component } from 'vue'
import {
  Bell, Columns2, FileCode, FolderPlus, GitCompareArrows, History, Laptop, MessageSquare,
  MonitorSmartphone, Moon, PanelLeft, PanelRight, Plus, Search, Server, Settings2, SquareTerminal, Sun,
} from 'lucide-vue-next'
import { activity, hosts, online } from '../catalog'
import { activate, create, openSession, show, split, switchHost, view } from '../bench'
import { state } from '../bridge'
import { mobile, prefs, theme } from '../ui'
import { shortcutLabel } from '../preferences'
import MatchText from './MatchText.vue'
import Modal from './Modal.vue'
const props = defineProps<{ panels: boolean; shell: boolean }>()
const emit = defineEmits<{ left: []; right: []; terminal: [] }>()
const query = ref('')
const cursor = ref(0)
const list = ref<HTMLElement>()
interface Item { group: string; icon: Component; label: string; subtitle: string; exec: () => void }
const actions = computed(() => {
  const items: Item[] = []
  const q = query.value.trim().toLowerCase()
  let group = '常用命令'
  function add(icon: Component, label: string, subtitle: string, exec: () => void) {
    if (items.length < 80 && (label.toLowerCase().includes(q) || subtitle.toLowerCase().includes(q))) {
      items.push({ group, icon, label, subtitle, exec })
    }
  }
  if (online(view.hostId)) {
    add(Plus, '新建会话', shortcutLabel('keyCreate'), () => create())
    add(FolderPlus, '添加项目', '项目', () => show('project'))
    add(History, '原生会话历史', '会话', () => show('history'))
  }
  if (state.admin) add(Server, '添加主机', '设备', () => show('pair'))
  add(Bell, '任务收件箱', '动态 · ' + shortcutLabel('keyActivity'), () => show('activity'))
  add(MonitorSmartphone, '设备管理', '主机与浏览器', () => show('devices'))
  add(Settings2, '偏好设置', shortcutLabel('keySettings'), () => show('settings'))

  group = '工作台操作'
  const dark = theme.value === 'dark'
  add(dark ? Sun : Moon, dark ? '切换到浅色主题' : '切换到深色主题', '外观', () => { prefs.theme = dark ? 'light' : 'dark' })
  if (!mobile.value) {
    if (view.tabs.length > 1) add(Columns2, '切换分屏查看', view.secondary ? '结束分屏' : '开启分屏', () => split())
    if (props.panels) {
      add(PanelLeft, '切换左栏', shortcutLabel('keyLeft'), () => emit('left'))
      add(PanelRight, '切换右栏', shortcutLabel('keyRight'), () => emit('right'))
    }
    if (props.shell && online(view.hostId)) add(SquareTerminal, '切换普通终端', shortcutLabel('keyTerminal'), () => emit('terminal'))
  }
  group = '主机'
  for (const h of hosts.value) add(Laptop, h.name, '切换主机', () => { switchHost(h.id); if (mobile.value) view.screen = 'projects' })
  group = '已打开的文件'
  for (const t of view.tabs) if (t.doc) add(t.doc.kind === 'diff' ? GitCompareArrows : FileCode, t.title, t.doc.path, () => activate(t))
  group = '会话'
  for (const { host, session: s } of activity.value) {
    add(s.mode === 'terminal' ? SquareTerminal : MessageSquare, s.title || '新会话', host.name + ' / ' + s.agent, () => openSession(host.id, s))
  }
  return items
})
watch(query, () => { cursor.value = 0; list.value?.scrollTo(0, 0) })
watch(actions, items => { if (cursor.value >= items.length) cursor.value = 0 })
watch(cursor, () => { list.value?.querySelector('.highlighted')?.scrollIntoView({ block: 'nearest' }) }, { flush: 'post' })
function move(step:number) {
  const len = actions.value.length
  cursor.value = len === 0 ? 0 : (cursor.value + len + step) % len
}
function navigate(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return
  if (event.key === 'Enter') run(actions.value[cursor.value])
  else if (event.key === 'ArrowDown') move(1)
  else if (event.key === 'ArrowUp') move(-1)
  else return
  event.preventDefault()
}
function run(item?: Item) {
  if (!item) return
  show('')
  item.exec()
}
</script>
<template>
  <Modal title="命令面板" :width="550" @close="show('')">
    <div class="stack">
      <label class="row"><Search /><input v-model="query" class="control" placeholder="搜索命令、会话、主机或已打开的文件" @keydown="navigate" autofocus /></label>
      <div class="results" ref="list">
        <template v-for="(item,i) of actions" :key="i">
          <h3 v-if="item.group !== actions[i - 1]?.group" class="muted small">{{ item.group }}</h3>
          <button class="menu-item" :class="{ highlighted: i === cursor }" @click="run(item)">
            <component :is="item.icon" class="subtle" />
            <span class="ellipsis grow"><MatchText :text="item.label" :query="query" /></span>
            <span class="ellipsis muted small"><MatchText :text="item.subtitle" :query="query" /></span>
          </button>
        </template>
        <p class="muted" v-if="!actions.length">未找到匹配项</p>
      </div>
    </div>
  </Modal>
</template>
<style scoped>
.results { max-height: 50dvh; overflow: auto; }
.results h3 { padding: 4px 9px; }
.results h3:not(:first-child) { border-top: 1px solid var(--border); margin-top: 7px; padding-top: 9px; }
.highlighted :deep(svg) { color: var(--accent); }
.highlighted { background: var(--active); }
.results button > span:last-child { max-width: 46%; }
</style>
