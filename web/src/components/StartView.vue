<script setup lang="ts">
import { computed } from 'vue'
import { ArrowRight, Command, FolderPlus, History, Laptop, LoaderCircle, MonitorSmartphone, ShieldCheck, SquarePen } from 'lucide-vue-next'
import { state } from '../bridge'
import { create, currentHost, currentMachine, currentProject, openSession, show, view } from '../bench'
import { byRecent, online, pendingHosts, requests } from '../catalog'
import { basename, relative } from '../ui'
import { shortcutLabel } from '../preferences'
import AgentIcon from './AgentIcon.vue'
import RemoteLandscape from './RemoteLandscape.vue'
const recent = computed(() => currentMachine.value?.sessions.filter(s => !s.archived && s.cwd === view.cwd).sort(byRecent).slice(0,4) || [])
const ready = computed(() => online(view.hostId))
</script>
<template>
  <div class="start-view" :class="{ welcome: !currentHost }">
    <div v-if="!currentHost" class="scenery"><RemoteLandscape /></div>
    <section class="start stack">
      <button class="note warning" v-if="state.admin && (requests.length || pendingHosts.length)" @click="show(pendingHosts.length ? 'pair' : 'devices')"><ShieldCheck />有新的设备请求待确认<ArrowRight /></button>
      <template v-if="!currentHost">
        <div class="symbol"><MonitorSmartphone /></div>
        <h1>接入开发主机</h1>
        <p>{{ state.admin ? '配对开发电脑，远程管理项目，继续 Codex、Claude Code、Pi 和 OpenCode 会话。' : '等待管理员选择你可以访问的主机。' }}</p>
        <button class="btn primary" v-if="state.admin" :disabled="!state.connected" @click="show('pair')">添加主机<ArrowRight /></button>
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
        <div class="row small muted host"><i class="dot online" /><span class="ellipsis">{{ currentHost.name }}</span></div>
        <h1>{{ currentProject.name || basename(view.cwd) }}</h1>
        <p class="mono small path">{{ view.cwd }}</p>
        <div class="row wrap"><button class="btn primary" @click="create()"><SquarePen />新建会话</button><button class="btn" @click="show('history')"><History />原生历史</button></div>
        <div class="recent" v-if="recent.length">
          <strong class="muted small">最近会话</strong>
          <button v-for="s of recent" :key="s.id" class="row" @click="openSession(view.hostId, s)"><AgentIcon :id="s.agent" /><span class="ellipsis grow">{{ s.title }}</span><span class="small subtle">{{ relative(s.updatedAt) }}</span></button>
        </div>
        <button class="small muted row palette" @click="show('search')"><Command />命令面板 <kbd>{{ shortcutLabel('keySearch') }}</kbd></button>
      </template>
    </section>
  </div>
</template>
<style scoped>
.start-view { display: flex; height: 100%; overflow: auto; background: var(--surface); }
.welcome {
  position: relative;
  isolation: isolate;
  background: linear-gradient(var(--surface) 40%, var(--accent-soft));
  align-items: safe center;
}
.scenery {
  position: absolute;
  inset: 0;
  overflow: hidden;
  pointer-events: none;
  z-index: -1;
}
.scenery .landscape {
  position: absolute;
  width: 100%;
  height: auto;
  bottom: min(0px, calc(30vh - 36vw));
  opacity: .64;
}
.welcome .start { margin: auto; padding-block: 26px clamp(26px, 15vh, 165px); }
.welcome p { text-wrap: balance; }
.welcome .btn { padding: 10px 22px; gap: 12px; }
.welcome .start .symbol { width: 60px; height: 60px; border-radius: 18px; }
.welcome .symbol svg { width: 30px; height: 30px; }
.host { max-width: 100%; }
.start .row.wrap { justify-content: center; }
.start { width: min(465px, 96%); padding: 24px; margin: auto; align-items: center; gap: 16px; overflow-wrap: anywhere; text-align: center; }
.start .symbol { display: grid; place-items: center; background: var(--accent-soft); color: var(--accent); border-radius: 15px; width: 50px; height: 50px; }
.symbol svg { width: 25px; height: 25px; }
h1 { font-size: clamp(22px, 2vw, 28px); line-height: 1.3; max-width: 100%; font-weight: 620; letter-spacing: -.35px; }
p { color: var(--muted); font-size: 14px; line-height: 1.8; max-width: 100%; margin: -4px 0 6px; }
p.path { font-size: 12px; margin-top: -6px; }
.recent { width: 100%; margin-top: 14px; text-align: left; }
.recent button { padding: 11px 8px; text-align: left; width: 100%; border-bottom: 1px solid var(--border); border-radius: 7px; }
.recent strong { display: block; margin: 0 8px 6px; }
.recent button:last-child { border-bottom: none; }
html[data-touch] .recent button { min-height: 46px; }
html[data-touch] .palette kbd { display: none; }
.recent button:hover { background: var(--hover); }
.palette { margin-top: 10px; }
.palette:hover { color: var(--accent); }
@media (max-width: 760px) {
  .start { width: 100%; max-width: 420px; padding-inline: 18px; }
  .welcome { border-radius: 16px; min-height: min(430px, 68dvh); }
  .scenery .landscape { bottom: 0; }
}
@media (max-height: 520px) {
  .scenery { display: none; }
  .welcome .start, .start { padding-block: 14px; gap: 11px; }
  .start .symbol { display: none; }
}
</style>
