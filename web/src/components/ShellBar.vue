<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Minus, Plus, SquareTerminal } from 'lucide-vue-next'
import { currentMachine, currentProject, openSession, view } from '../bench'
import { byRecent, loadProjects, online } from '../catalog'
import { rpc } from '../bridge'
import { confirmDialog } from '../dialog'
import type { Session } from '../groups'
import { report } from '../ui'
import SessionPanel from './SessionPanel.vue'
const busy = ref(false)
const list = ref<HTMLElement>()
const shells = computed(() => currentMachine.value?.sessions.filter(s => s.agent === 'shell' && !s.archived).sort(byRecent) || [])
const shell = computed(() => shells.value.find(s => s.id === view.shell) || shells.value[0])
watch(shell, value => { view.shell = value?.id || '' })
watch([list, () => shell.value?.id], () => {
  list.value?.querySelector('.selected')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}, { flush: 'post' })
async function start() {
  const hostId = view.hostId
  const cwd = view.cwd
  if (!currentProject.value || !cwd || busy.value) return
  busy.value = true
  try {
    if (!currentProject.value.trusted) {
      if (!await confirmDialog('信任此目录并使用本机用户权限启动普通终端？\n' + cwd,
        { title: '信任项目目录', confirmText: '信任并启动' })) return
      await rpc(hostId, 'project.trust', { path: cwd })
      await loadProjects(hostId)
    }
    const result = await rpc<Session>(hostId, 'session.create', { cwd, agent: 'shell', mode: 'terminal', cols: 96, rows: 24 })
    openSession(hostId, result)
  } catch (reason) { report(reason) }
  finally { busy.value = false }
}
</script>
<template>
  <div class="shell-bar">
    <div class="row controls">
      <strong class="row small"><SquareTerminal />终端</strong>
      <div class="list row grow" ref="list">
        <button v-for="(item,i) of shells" :key="item.id" :title="item.cwd" class="small" :class="{ selected: item.id === shell?.id }" @click="view.shell = item.id">{{ item.title }} {{ i + 1 }}</button>
      </div>
      <button class="icon" title="新建普通终端" aria-label="新建普通终端" :disabled="busy || !online(view.hostId) || !currentProject" @click="start"><Plus /></button>
      <button class="icon" title="折叠终端" aria-label="折叠终端" @click="view.showShell = false"><Minus /></button>
    </div>
    <SessionPanel v-if="shell" :key="view.hostId + shell.id" :host-id="view.hostId" :id="shell.id" active shell />
    <div v-else class="empty"><button class="btn" :disabled="busy || !online(view.hostId) || !currentProject" @click="start"><Plus />在当前项目启动终端</button></div>
  </div>
</template>
<style scoped>
.shell-bar { display: flex; flex-direction: column; min-height: 0; border-top: 1px solid var(--border); }
.controls { padding: 3px 11px; background: var(--panel); border-bottom: 1px solid var(--border); }
.controls strong { margin-right: 7px; }
.list { overflow: auto; scrollbar-width: none; }
.list button { border-radius: 5px; padding: 4px 10px; color: var(--muted); white-space: nowrap; }
.list .selected { background: var(--active); color: var(--text); }
html[data-touch] .controls { padding: 2px 6px; gap: 4px; }
html[data-touch] .list { overscroll-behavior-x: contain; gap: 3px; }
html[data-touch] .list button { min-height: 40px; font-size: 13px; }
html[data-compact] .controls { padding-block: 0; }
html[data-compact] .controls strong { display: none; }
html[data-compact] .list button, html[data-compact] .controls .icon { min-height: 34px; height: 34px; }
</style>
