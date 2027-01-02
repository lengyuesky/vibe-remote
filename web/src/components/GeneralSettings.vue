<script setup lang="ts">
import { computed, ref } from 'vue'
import { Monitor, Moon, Sun } from 'lucide-vue-next'
import { state } from '../bridge'
import {
  bindings, bindingKeys, chord, prefs, setSync, shortcutLabel, syncEnabled, syncError, syncing, unsaved,
  validChord, zooms, type Binding,
} from '../preferences'
import { mobile } from '../ui'

defineProps<{ section: 'general' | 'appearance' | 'chat' | 'shortcuts' }>()
const appearance = [{ id: 'system', title: '跟随系统', icon: Monitor }, { id: 'light', title: '浅色', icon: Sun }, { id: 'dark', title: '深色', icon: Moon }]
const search = ref('')
const editing = ref<Binding>()
const error = ref('')
const commands = computed(() => bindingKeys.filter(k =>
  (bindings[k] + ' ' + shortcutLabel(k)).toLowerCase().includes(search.value.trim().toLowerCase())))
const syncStatus = computed(() => {
  if (!syncEnabled.value) return '仅保存在本机'
  if (syncError.value) return '同步失败'
  if (syncing.value) return '正在同步…'
  if (unsaved.value) return '等待同步'
  return state.connected ? '已同步' : '离线'
})

function record(event: KeyboardEvent, key: Binding) {
  if (editing.value !== key || event.key === 'Tab' || event.isComposing || event.keyCode === 229) return
  event.preventDefault()
  event.stopPropagation()
  if (event.key === 'Escape') { editing.value = undefined; return }
  if (['Meta', 'Control', 'Alt', 'Shift'].includes(event.key)) return
  const value = chord(event)
  const other = bindingKeys.find(k => k !== key && prefs[k] === value)
  if (!validChord(value)) error.value = '请按 ⌘ 或 Ctrl 加字母、逗号或右方向键，避开常用编辑与浏览器快捷键。'
  else if (other) error.value = '已用于「' + bindings[other] + '」，请选择其他组合。'
  else { prefs[key] = value; editing.value = undefined }
}
</script>

<template>
  <div class="stack">
    <template v-if="section === 'general'">
      <section class="stack box">
        <div class="row spread"><strong>打开工作台时</strong><span class="chip">当前设备</span></div>
        <label class="field">启动页面
          <select class="control" v-model="prefs.startPage">
            <option value="default">按设备默认</option><option value="resume">继续上次的工作台</option>
            <option value="home">工作台首页</option><option value="projects">项目列表</option>
            <option value="activity">任务收件箱</option><option value="devices">设备管理</option>
          </select>
        </label>
        <p class="muted small" v-if="['home','projects'].includes(prefs.startPage)">下次启动时不恢复已打开的标签。主机上的会话仍会保留。</p>
        <label class="check"><input type="checkbox" v-model="prefs.confirmClose" />关闭标签前确认</label>
      </section>
      <section class="stack box">
        <div class="row spread"><strong>新建会话</strong><span class="chip">当前账号</span></div>
        <label class="field">默认选择的智能体
          <select class="control" v-model="prefs.defaultAgent">
            <option value="auto">上次使用的智能体（不可用时自动选择）</option><option value="codex">Codex</option><option value="claude">Claude Code</option><option value="pi">Pi</option><option value="opencode">OpenCode</option>
          </select>
        </label>
        <p class="muted small">此浏览器按主机和项目记住上次新建会话的配置。指定智能体后优先选择它；与上次相同时，会预填会话模式、模型、思考强度、权限和沙箱。</p>
      </section>
      <section class="stack box">
        <div class="row spread"><strong>跨设备同步</strong><span class="chip">当前设备</span></div>
        <label class="row" v-if="state.accountId">
          <span class="check grow"><input type="checkbox" :checked="syncEnabled" :disabled="syncing || !state.connected" @change="setSync(!syncEnabled)" />同步当前账号的偏好</span>
          <span class="small muted" role="status">{{ syncStatus }}</span>
        </label>
        <span v-else class="muted">连接支持同步的服务端后可启用。</span>
        <p class="muted small">只同步标有“当前账号”的选项。关闭后，本机单独保存这些偏好。重新开启时，已同步的选项以服务端为准。</p>
      </section>
    </template>
    <template v-else-if="section === 'appearance'">
      <section class="stack box">
        <div class="row spread"><strong>主题</strong><span class="chip">当前账号</span></div>
        <div class="switches">
          <button v-for="a of appearance" :key="a.id" :class="{ active: prefs.theme === a.id }" :aria-pressed="prefs.theme === a.id" @click="prefs.theme = a.id"><component :is="a.icon" />{{ a.title }}</button>
        </div>
      </section>
      <section class="stack box">
        <div class="row spread"><strong>界面与布局</strong><span class="chip">当前设备</span></div>
        <div class="form-grid">
          <label class="field">界面字体<select v-model="prefs.family" class="control"><option value="system">Geist · 系统默认</option><option value="mono">等宽字体</option></select></label>
          <label class="field" v-if="!mobile">界面缩放<select v-model.number="prefs.zoom" class="control"><option v-for="n in zooms" :value="n" :key="n">{{ n }}%</option></select></label>
          <label class="field">界面密度<select v-model="prefs.density" class="control"><option value="normal">标准</option><option value="compact">紧凑</option></select></label>
          <label class="field">正文字号 · {{ prefs.text }} px<input type="range" min="12" max="22" v-model.number="prefs.text" /></label>
        </div>
        <label class="check"><input type="checkbox" v-model="prefs.reduceMotion" />减少动画</label>
        <p class="muted small">恢复外观默认值也会重置侧栏和终端面板的大小与显隐。</p>
      </section>
    </template>
    <template v-else-if="section === 'chat'">
      <section class="stack box">
        <div class="row spread"><strong>发送消息</strong><span class="chip">当前账号</span></div>
        <label class="check"><input type="checkbox" v-model="prefs.sendWithEnter" />按 Enter 发送，Shift + Enter 换行</label>
        <p class="small muted">可随时按 ⌘ / Ctrl + Enter 发送。手机软键盘的回车键始终换行。</p>
      </section>
      <section class="stack box">
        <div class="row spread"><strong>消息显示</strong><span class="chip">当前账号</span></div>
        <label class="check"><input type="checkbox" v-model="prefs.autoScroll" />自动滚动到新消息</label>
        <label class="check"><input type="checkbox" v-model="prefs.collapseThinking" />默认折叠思考过程</label>
        <label class="check"><input type="checkbox" v-model="prefs.collapseTools" />默认折叠工具调用</label>
        <p class="small muted">只改变消息的显示方式。需要审批或回答的请求仍需手动处理。</p>
      </section>
    </template>
    <template v-else>
      <div class="row spread"><strong>工作台快捷键</strong><span class="chip">当前设备</span></div>
      <input class="control" type="search" v-model="search" aria-label="搜索快捷键" placeholder="搜索操作或组合键" />
      <p class="small muted">选择一个组合键后按下新快捷键，可加 Shift 或 Alt。按 Esc 取消。部分组合键可能被系统或浏览器占用。</p>
      <div class="box">
        <p class="muted" v-if="!commands.length">没有匹配的快捷键</p>
        <div v-for="key of commands" :key="key" class="shortcut">
          <div class="row spread">
            {{ bindings[key] }}
            <button class="btn small" :class="{ primary: editing === key }" :aria-label="'修改快捷键 · ' + bindings[key]"
              @click="editing = key; error = ''; ($event.currentTarget as HTMLElement).focus()" @blur="editing = undefined"
              @keydown="record($event, key)">{{ editing === key ? '请按组合键…' : shortcutLabel(key) }}</button>
          </div>
          <p class="danger small" role="alert" v-if="editing === key && error">{{ error }}</p>
        </div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.shortcut { padding: 8px 0; }
.shortcut + .shortcut { border-top: 1px solid var(--border); }
.shortcut button { min-width: 90px; font-family: var(--mono); }
.switches button { padding-inline: 4px; }
input[type=range] { min-height: 30px; }
</style>
