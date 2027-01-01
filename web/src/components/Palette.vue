<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Search } from 'lucide-vue-next'
import { activity, hosts, online } from '../catalog'
import { activate, create, openSession, show, switchHost, view } from '../bench'
import { state } from '../bridge'
import { mobile } from '../ui'
import { shortcutLabel } from '../preferences'
import Modal from './Modal.vue'
const query = ref('')
const cursor = ref(0)
const list = ref<HTMLElement>()
interface Item { label: string; subtitle: string; exec: () => void }
const actions = computed(() => {
  const items: Item[] = []
  if (online(view.hostId)) {
    items.push({ label: '新建会话', subtitle: shortcutLabel('keyCreate'), exec: () => create() })
    items.push({ label: '添加项目', subtitle: '项目', exec: () => show('project') })
    items.push({ label: '原生会话历史', subtitle: '会话', exec: () => show('history') })
  }
  if (state.admin) items.push({ label: '添加主机', subtitle: '设备', exec: () => show('pair') })
  items.push({ label: '任务收件箱', subtitle: '动态 · ' + shortcutLabel('keyActivity'), exec: () => show('activity') },
    { label: '设备管理', subtitle: '主机与浏览器', exec: () => show('devices') },
    { label: '偏好设置', subtitle: shortcutLabel('keySettings'), exec: () => show('settings') })
  for (const h of hosts.value) items.push({ label: h.name, subtitle: '切换主机', exec: () => { switchHost(h.id); if (mobile.value) view.screen = 'projects' } })
  for (const t of view.tabs.filter(t => t.doc)) items.push({ label: t.title, subtitle: '打开的文件', exec: () => activate(t) })
  for (const { host, session: s } of activity.value) items.push({ label: s.title, subtitle: host.name + ' / ' + s.agent, exec: () => openSession(host.id, s) })
  const q = query.value.trim().toLowerCase()
  return items.filter(i => (i.label + i.subtitle).toLowerCase().includes(q)).slice(0,80)
})
watch(query, () => { cursor.value = 0 })
watch(cursor, v => { list.value?.children[v]?.scrollIntoView({ block: 'nearest' }) }, { flush: 'post' })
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
        <button v-for="(item,i) of actions" :key="i" class="menu-item" :class="{ highlighted: i === cursor }" @click="run(item)"><span class="ellipsis grow">{{ item.label }}</span><span class="ellipsis muted small">{{ item.subtitle }}</span></button>
        <p class="muted" v-if="!actions.length">未找到匹配项</p>
      </div>
    </div>
  </Modal>
</template>
<style scoped>
.results { max-height: 50dvh; overflow: auto; }
.highlighted { background: var(--active); }
.results button > span:last-child { max-width: 46%; }
</style>
