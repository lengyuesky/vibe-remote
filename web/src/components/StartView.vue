<script setup lang="ts">
import { computed } from 'vue'
import { ArrowRight, Command, FolderPlus, History, Laptop, LoaderCircle, MonitorSmartphone, ShieldCheck, SquarePen } from 'lucide-vue-next'
import { state } from '../bridge'
import { create, currentHost, currentMachine, currentProject, openSession, show, view } from '../bench'
import { byRecent, online, pendingHosts, requests } from '../catalog'
import { basename, relative } from '../ui'
import AgentIcon from './AgentIcon.vue'
const recent = computed(() => currentMachine.value?.sessions.filter(s => !s.archived && s.cwd === view.cwd).sort(byRecent).slice(0,4) || [])
const ready = computed(() => online(view.hostId))
</script>
<template>
  <div class="start-view">
    <section class="start stack">
      <button class="note warning" v-if="state.admin && (requests.length || pendingHosts.length)" @click="show(pendingHosts.length ? 'pair' : 'devices')"><ShieldCheck />有新的设备请求待确认<ArrowRight /></button>
      <template v-if="!currentHost">
        <div class="symbol"><MonitorSmartphone /></div>
        <h1>接入开发主机</h1>
        <p>{{ state.admin ? '在安装有 Codex 或 Claude Code 的电脑上连接接入端，即可从此处管理项目和会话。' : '等待管理员选择你可以访问的主机。' }}</p>
        <button class="btn primary" v-if="state.admin" :disabled="!state.connected" @click="show('pair')"><MonitorSmartphone />添加主机</button>
      </template>
      <template v-else-if="!ready">
        <div class="symbol"><Laptop /></div>
        <h1>{{ currentHost.name }}</h1>
        <p>{{ currentHost.error || (currentHost.online ? '正在建立端到端加密连接…' : '主机离线，可从侧栏查看已同步的会话。') }}</p>
        <button class="btn" @click="show('devices')">设备详情</button>
      </template>
      <template v-else-if="currentMachine?.loading && !currentMachine.updatedAt">
        <LoaderCircle class="spin" /><p>正在同步主机环境…</p>
      </template>
      <template v-else-if="!currentProject || currentProject.missing">
        <div class="symbol"><FolderPlus /></div>
        <h1>{{ currentProject?.missing ? '工作目录已失效' : '选择工作目录' }}</h1>
        <p>在 {{ currentHost.name }} 的授权范围内添加文件夹或克隆仓库。</p>
        <div class="row wrap"><button class="btn primary" @click="show('project')"><FolderPlus />添加项目</button><button class="btn ghost" @click="show('history')"><History />原生历史</button></div>
      </template>
      <template v-else>
        <div class="row small muted"><i class="dot online" />{{ currentHost.name }}</div>
        <h1>{{ currentProject.name || basename(view.cwd) }}</h1>
        <p class="mono small path">{{ view.cwd }}</p>
        <div class="row wrap"><button class="btn primary" @click="create()"><SquarePen />新建会话</button><button class="btn" @click="show('history')"><History />原生历史</button></div>
        <div class="recent" v-if="recent.length">
          <strong class="muted small">最近会话</strong>
          <button v-for="s of recent" :key="s.id" class="row" @click="openSession(view.hostId, s)"><AgentIcon :id="s.agent" /><span class="ellipsis grow">{{ s.title }}</span><span class="small subtle">{{ relative(s.updatedAt) }}</span></button>
        </div>
        <button class="small muted row palette" @click="show('search')"><Command /> 命令面板 <kbd>⌘ K</kbd></button>
      </template>
    </section>
  </div>
</template>
<style scoped>
.start-view { display: flex; height: 100%; overflow: auto; background-color: var(--surface); background-image: radial-gradient(color-mix(in srgb,var(--muted),transparent 88%) .7px,transparent .7px); background-size: 22px 22px; }
.start { width: min(410px, 92%); padding: 24px; margin: auto; align-items: flex-start; gap: 15px; overflow-wrap: anywhere; }
.start .symbol { display: grid; place-items: center; background: var(--accent-soft); color: var(--accent); border-radius: 14px; width: 50px; height: 50px; }
.symbol svg { width: 25px; height: 25px; }
h1 { font-size: 25px; line-height: 1.3; max-width: 100%; }
p { color: var(--muted); font-size: 14px; line-height: 1.85; max-width: 100%; }
p.path { font-size: 12px; margin-top: -6px; }
.recent { width: 100%; margin-top: 14px; }
.recent button { padding: 9px 7px; text-align: left; width: 100%; border-bottom: 1px solid var(--border); border-radius: 0; }
.recent button:hover { background: var(--hover); }
.palette { margin-top: 10px; }
.palette:hover { color: var(--accent); }
</style>
