<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import {
  Bell, Bot, ChevronLeft, ChevronRight, CodeXml, Database, GitBranch, Info, Keyboard, Laptop,
  LogOut, MessagesSquare, Palette, Radio, RotateCcw, Search, Server, ShieldCheck, SlidersHorizontal, SquareTerminal,
} from 'lucide-vue-next'
import { logout, state } from '../bridge'
import { hosts, online } from '../catalog'
import { show, view } from '../bench'
import { confirmDialog, currentDialog } from '../dialog'
import { alertUser, prefs, report } from '../ui'
import { bindings, localFailure, resetPreferences, sections, syncError, flushPreferences } from '../preferences'
import Modal from './Modal.vue'
import AccountSettings from './AccountSettings.vue'
import GeneralSettings from './GeneralSettings.vue'
import HostSettings from './HostSettings.vue'
import NotificationSettings from './NotificationSettings.vue'
import StorageSettings from './StorageSettings.vue'
import SystemSettings from './SystemSettings.vue'
import ToolSettings from './ToolSettings.vue'
import ConnectionSettings from './ConnectionSettings.vue'

const props = defineProps<{ inline?: boolean }>()

const pages = [
  ['general', '通用', SlidersHorizontal, '启动页面 默认智能体 Agent Codex Claude Pi OpenCode 关闭确认 同步 跨设备', '#3b82f6'],
  ['appearance', '外观', Palette, '主题 字体 字号 缩放 界面密度 紧凑 减少动画 深色 浅色 布局', '#8b5cf6'],
  ['chat', '对话', MessagesSquare, '发送 Enter 换行 自动滚动 思考过程 工具调用 折叠', '#10b981'],
  ['agents', '智能体', Bot, 'Agent Codex Claude Code Pi OpenCode 能力 版本 安装状态', '#06b6d4'],
  ['terminal', '终端', SquareTerminal, '字体 字号 光标 闪烁 滚动缓冲区 复制 粘贴', '#475569'],
  ['editor', '编辑器', CodeXml, '字号 自动换行 缩进 行号', '#0ea5e9'],
  ['git', 'Git', GitBranch, '变更 差异 对比 刷新 暂存 确认', '#f97316'],
  ['notifications', '通知', Bell, '推送 提醒 声音 静音 免打扰 等待审批 等待回答 任务完成 任务失败 主机离线', '#ef4444'],
  ['shortcuts', '快捷键', Keyboard, Object.values(bindings).join(' '), '#6366f1'],
  ['account', '账号与安全', ShieldCheck, '修改用户名 改名 修改密码 双重验证 验证器 登录设备 退出登录', '#2563eb'],
  ['hosts', '主机管理', Laptop, '连接状态 并发 并行 空闲回收 历史发现 Codex Claude Code Pi OpenCode 接入端 客户端更新 检查更新 安装并重启', '#14b8a6'],
  ['system', '系统管理', Server, '站点名称 欢迎语 系统公告 有效期 配对码 授权策略 账号管理 创建 停用 恢复 重置密码 强制退出 部署信息 自动检查更新', '#64748b'],
  ['storage', '存储与数据', Database, '导入 导出 偏好 清理 离线缓存 开发主机 存储 附件 数据库 压缩', '#f59e0b'],
  ['advanced', '高级', Radio, '连接诊断 运行信息 延迟', '#64748b'],
  ['about', '关于', Info, '项目地址 版本 检查更新 GitHub', '#0284c7'],
] as const
type Page = typeof pages[number][0]
type PageEntry = typeof pages[number]

const mobileGroups: readonly { title: string; ids: readonly Page[] }[] = [
  { title: '常用偏好', ids: ['general', 'appearance', 'chat', 'notifications'] },
  { title: '工作区与工具', ids: ['agents', 'terminal', 'editor', 'git'] },
  { title: '主机与数据', ids: ['hosts', 'storage'] },
  { title: '账号与管理', ids: ['account', 'system'] },
  { title: '诊断与关于', ids: ['advanced', 'about'] },
]

const validPage = (id: string): id is Page =>
  pages.some(p => p[0] === id) && (id !== 'system' || state.admin) && (!props.inline || id !== 'shortcuts')

const search = ref('')
const active = ref<Page>(validPage(view.settingsPage) ? view.settingsPage : 'general')
const detail = computed(() => props.inline ? validPage(view.settingsPage) : true)
const current = computed(() => pages.find(p => p[0] === active.value)!)

const visible = computed(() => pages.filter(([id, name, , terms]) =>
  (id !== 'system' || state.admin)
  && (!props.inline || id !== 'shortcuts')
  && search.value.toLowerCase().trim().split(/\s+/).every(word =>
    (name + ' ' + terms + ' ' + id).toLowerCase().includes(word))))

const groupedVisible = computed(() => {
  const byId = new Map<Page, PageEntry>(visible.value.map(item => [item[0], item]))
  return mobileGroups
    .map(group => ({
      title: group.title,
      items: group.ids.map(id => byId.get(id)).filter((item): item is PageEntry => !!item),
    }))
    .filter(group => group.items.length > 0)
})

const themeLabels: Record<string, string> = { system: '跟随系统', light: '浅色', dark: '深色' }
function subtitle(id: Page) {
  if (id === 'appearance') return themeLabels[prefs.theme] || ''
  if (id === 'hosts') {
    if (!hosts.value.length) return '未配对'
    const up = hosts.value.filter(h => online(h.id)).length
    return `${up}/${hosts.value.length} 在线`
  }
  if (id === 'account') return state.username || (state.admin ? '管理员' : '')
  if (id === 'about') return state.version ? 'v' + state.version : ''
  return ''
}

const resettable = computed(() => Object.hasOwn(sections, active.value))
const editor = ref<{ dirty?: boolean; busy?: boolean }>()
const content = ref<HTMLElement>()
const busy = computed(() => !!editor.value?.busy)
const dirty = computed(() => !!editor.value?.dirty)

function allowLeave() {
  if (busy.value || currentDialog.value) return false
  if (!dirty.value) return true
  return confirmDialog('还有未保存的设置，放弃更改？', { title: '未保存的设置', confirmText: '放弃更改', danger: true })
}

// 工作台的历史返回和通知入口同步询问。先拦下跳转，让手机历史恢复原位，确认后再导航。
let settingsIndex: number | undefined
onMounted(() => { settingsIndex = history.state?.vibeRemoteRoute?.index })
watch(() => view.settingsPage, page => {
  if (validPage(page)) active.value = page
  settingsIndex = history.state?.vibeRemoteRoute?.index
}, { immediate: true })

function canLeave() {
  const allowed = allowLeave()
  if (typeof allowed === 'boolean') return allowed
  const index = history.state?.vibeRemoteRoute?.index
  const fromHistory = index !== undefined && index !== settingsIndex
  allowed.then(discard => {
    if (!discard) return
    if (props.inline && view.screen === 'settings' && view.settingsPage) {
      view.settingsPage = ''
    } else if (view.dialog === 'settings') {
      show(fromHistory ? '' : 'activity')
    }
  })
  return false
}
defineExpose({ dirty, canLeave })

async function open(id: Page) {
  if (active.value !== id && !await allowLeave()) return
  active.value = id
  if (props.inline) view.settingsPage = id
  nextTick(() => {
    content.value?.scrollTo(0, 0)
    content.value?.focus({ preventScroll: true })
  })
}
async function back() {
  if (!await allowLeave()) return
  if (props.inline) view.settingsPage = ''
}
async function close() {
  if (await allowLeave()) show('')
}
async function reset() {
  if (!resettable.value) return
  const section = active.value as keyof typeof sections
  if (!await confirmDialog('恢复「' + current.value[1] + '」的默认设置？已开启同步的账号偏好也会更新。',
    { title: '恢复默认值', confirmText: '恢复', danger: true })) return
  resetPreferences(section)
  alertUser('已恢复默认值')
}
async function signOut() {
  if (!await allowLeave()) return
  if (view.tabs.some(t => t.dirty) && !await confirmDialog('退出后将丢失编辑器中未保存的更改，继续退出？',
    { title: '退出登录', confirmText: '退出登录', danger: true })) return
  logout().catch(report)
}
watch(() => state.admin, admin => {
  if (!admin && active.value === 'system') {
    active.value = 'general'
    if (view.settingsPage === 'system') view.settingsPage = ''
  }
})
</script>

<template>
  <div v-if="inline" class="settings-inline" :class="{ detail }">
    <header v-if="detail" class="ios-nav">
      <button class="ios-back row" aria-label="返回设置列表" :disabled="busy" @click="back">
        <ChevronLeft /><span>设置</span>
      </button>
      <h2 class="ios-title ellipsis">{{ current[1] }}</h2>
      <div class="ios-trailing">
        <button v-if="resettable" class="ios-action" aria-label="恢复默认值" :disabled="busy" @click="reset">恢复默认</button>
      </div>
    </header>
    <div class="settings-layout inline" :class="{ detail }">
      <aside v-show="!detail" class="ios-list">
        <label class="filter ios-search row"><Search />
          <input v-model="search" type="search" placeholder="搜索设置" aria-label="搜索设置"
            @keydown.enter.prevent="!$event.isComposing && visible[0] && open(visible[0][0])" />
        </label>
        <nav aria-label="设置分类" class="ios-groups">
          <template v-if="search.trim()">
            <div v-if="visible.length" class="ios-group">
              <button v-for="[id, name, icon, , color] of visible" :key="id" class="ios-row" :aria-label="name"
                :disabled="busy" @click="open(id)">
                <span class="ios-badge" :style="{ '--badge': color }" aria-hidden="true"><component :is="icon" /></span>
                <span class="grow ios-label">{{ name }}</span>
                <span v-if="subtitle(id)" class="ios-meta muted small" aria-hidden="true">{{ subtitle(id) }}</span>
                <ChevronRight class="subtle ios-chevron" aria-hidden="true" />
              </button>
            </div>
            <p v-else class="empty muted">没有匹配的设置</p>
          </template>
          <template v-else>
            <div v-for="group in groupedVisible" :key="group.title" class="ios-section">
              <div class="ios-section-title">{{ group.title }}</div>
              <div class="ios-group">
                <button v-for="[id, name, icon, , color] of group.items" :key="id" class="ios-row" :aria-label="name"
                  :disabled="busy" @click="open(id)">
                  <span class="ios-badge" :style="{ '--badge': color }" aria-hidden="true"><component :is="icon" /></span>
                  <span class="grow ios-label">{{ name }}</span>
                  <span v-if="subtitle(id)" class="ios-meta muted small" aria-hidden="true">{{ subtitle(id) }}</span>
                  <ChevronRight class="subtle ios-chevron" aria-hidden="true" />
                </button>
              </div>
            </div>
            <div class="ios-section">
              <div class="ios-group">
                <button class="ios-signout" :disabled="!state.connected || busy" @click="signOut">退出登录</button>
              </div>
            </div>
          </template>
        </nav>
      </aside>
      <section v-if="detail" class="content ios-detail" ref="content" tabindex="-1" :aria-label="current[1]">
        <div class="stack">
          <p v-if="localFailure" class="note warning">无法保存浏览器偏好，请检查本地存储空间和权限。</p>
          <div v-if="syncError" class="note error"><span class="grow">偏好同步失败 · {{ syncError }}</span>
            <button class="btn small" @click="flushPreferences">重试</button>
          </div>
          <GeneralSettings v-if="active === 'general' || active === 'appearance' || active === 'chat' || active === 'shortcuts'" :key="active" :section="active" />
          <ToolSettings v-else-if="active === 'editor' || active === 'terminal' || active === 'git'" :section="active" />
          <HostSettings v-else-if="active === 'agents' || active === 'hosts'" ref="editor" :key="active" :section="active" />
          <NotificationSettings v-else-if="active === 'notifications'" ref="editor" />
          <template v-else-if="active === 'account'">
            <AccountSettings v-if="(state.username || state.admin) && state.twoFactor !== undefined" />
            <p v-else class="note warning">连接支持账号管理的服务端后可查看安全设置。</p>
            <div><button class="btn danger" :disabled="!state.connected" @click="signOut"><LogOut />退出登录</button></div>
          </template>
          <SystemSettings v-else-if="active === 'system' && state.admin" ref="editor" />
          <StorageSettings v-else-if="active === 'storage'" />
          <ConnectionSettings v-else-if="active === 'advanced' || active === 'about'" :section="active" />
        </div>
      </section>
    </div>
  </div>

  <Modal v-else title="偏好设置" :width="914" panel-class="settings-center" :busy="busy" @close="close">
    <div class="settings-layout detail">
      <aside>
        <label class="filter row"><Search />
          <input v-model="search" type="search" placeholder="搜索设置" aria-label="搜索设置"
            @keydown.enter.prevent="!$event.isComposing && visible[0] && open(visible[0][0])" />
        </label>
        <nav aria-label="设置分类">
          <button v-for="[id, name, icon] of visible" :key="id" class="row" :aria-current="id === active ? 'page' : undefined"
            :disabled="busy" @click="open(id)">
            <component :is="icon" /><span class="grow">{{ name }}</span>
          </button>
          <p v-if="!visible.length" class="empty muted">没有匹配的设置</p>
        </nav>
      </aside>
      <section class="content" ref="content" tabindex="-1" :aria-label="current[1]">
        <div class="stack">
          <div class="row spread wrap section-title">
            <h3>{{ current[1] }}</h3>
            <button v-if="resettable" class="btn small ghost" @click="reset"><RotateCcw />恢复默认值</button>
          </div>
          <p v-if="localFailure" class="note warning">无法保存浏览器偏好，请检查本地存储空间和权限。</p>
          <div v-if="syncError" class="note error"><span class="grow">偏好同步失败 · {{ syncError }}</span>
            <button class="btn small" @click="flushPreferences">重试</button>
          </div>
          <GeneralSettings v-if="active === 'general' || active === 'appearance' || active === 'chat' || active === 'shortcuts'" :key="active" :section="active" />
          <ToolSettings v-else-if="active === 'editor' || active === 'terminal' || active === 'git'" :section="active" />
          <HostSettings v-else-if="active === 'agents' || active === 'hosts'" ref="editor" :key="active" :section="active" />
          <NotificationSettings v-else-if="active === 'notifications'" ref="editor" />
          <template v-else-if="active === 'account'">
            <AccountSettings v-if="(state.username || state.admin) && state.twoFactor !== undefined" />
            <p v-else class="note warning">连接支持账号管理的服务端后可查看安全设置。</p>
            <div><button class="btn danger" :disabled="!state.connected" @click="signOut"><LogOut />退出登录</button></div>
          </template>
          <SystemSettings v-else-if="active === 'system' && state.admin" ref="editor" />
          <StorageSettings v-else-if="active === 'storage'" />
          <ConnectionSettings v-else-if="active === 'advanced' || active === 'about'" :section="active" />
        </div>
      </section>
    </div>
  </Modal>
</template>

<style>
.settings-center.veil { grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(0, 1fr); }
.settings-center > .dialog { height: min(720px, 100%); max-height: 100%; }
.settings-center > .dialog > .dialog-body { padding: 0; flex: 1; overflow: hidden; }
</style>

<style scoped>
.settings-inline { display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0; background: var(--panel); }
.ios-nav { display: grid; grid-template-columns: minmax(78px, 1fr) auto minmax(78px, 1fr); align-items: center; min-height: 48px; padding: 4px 10px; background: var(--titlebar); border-bottom: 1px solid var(--border); flex: none; gap: 6px; }
.ios-back { justify-self: start; color: var(--accent); font-size: 15px; font-weight: 500; padding: 6px 6px 6px 2px; gap: 2px; min-height: 40px; border-radius: 8px; }
.ios-back svg { width: 20px; height: 20px; }
.ios-title { font-size: 16px; font-weight: 600; text-align: center; letter-spacing: -.2px; }
.ios-trailing { justify-self: end; display: flex; align-items: center; }
.ios-action { color: var(--accent); font-size: 14px; font-weight: 500; padding: 6px 8px; min-height: 40px; border-radius: 8px; white-space: nowrap; }
.ios-back:active, .ios-action:active { background: var(--hover); }

.settings-layout { height: 100%; display: grid; grid-template-columns: 212px minmax(0,1fr); grid-template-rows: minmax(0,1fr); }
.settings-layout.inline { flex: 1; min-height: 0; grid-template-columns: minmax(0, 1fr); }
aside { display: flex; flex-direction: column; background: var(--panel); border-right: 1px solid var(--border); min-height: 0; }
.settings-layout.inline aside { border: none; }
.filter { background: var(--surface); border: 1px solid var(--border); border-radius: 9px; margin: 14px 12px 9px; padding: 0 10px; color: var(--subtle); }
.filter:focus-within { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); }
.filter input { color: var(--text); min-width: 0; width: 100%; border: 0; outline: none; padding: 8px 0; background: transparent; }
.ios-search { margin: 10px 16px 8px; border-radius: 12px; border-color: transparent; background: color-mix(in srgb, var(--surface) 88%, var(--border)); }
nav, .content { overflow: auto; overscroll-behavior: contain; }
nav { padding: 0 10px 12px; }
nav button { width: 100%; padding: 7px 12px; text-align: left; color: var(--muted); gap: 11px; min-height: 35px; margin: 1px 0; }
nav button:hover { background: var(--hover); }
nav button[aria-current] { color: var(--accent); background: var(--active); font-weight: 600; }

.ios-groups { padding: 4px 16px 24px; display: flex; flex-direction: column; gap: 18px; }
.ios-section { display: flex; flex-direction: column; gap: 6px; }
.ios-section-title { font-size: 12px; font-weight: 500; color: var(--muted); padding: 0 14px; letter-spacing: .2px; }
.ios-group { background: var(--surface); border: 1px solid var(--border); border-radius: 14px; overflow: hidden; }
.ios-row { display: flex; align-items: center; width: 100%; min-height: 48px; padding: 9px 12px 9px 14px; margin: 0; border-radius: 0; gap: 12px; color: var(--text); font-size: 15px; position: relative; }
.ios-row + .ios-row::before { content: ''; position: absolute; top: 0; left: 54px; right: 0; height: 1px; background: var(--border); opacity: .75; }
.ios-row:active { background: var(--hover); }
.ios-badge { width: 28px; height: 28px; border-radius: 7px; display: inline-flex; align-items: center; justify-content: center; flex: none; background: color-mix(in srgb, var(--badge) 16%, transparent); color: var(--badge); }
.ios-badge svg { width: 16px; height: 16px; }
.ios-label { text-align: left; font-weight: 450; }
.ios-meta { max-width: 42%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ios-chevron { width: 16px; height: 16px; flex: none; opacity: .7; }
.ios-signout { width: 100%; min-height: 48px; padding: 10px 14px; margin: 0; border-radius: 0; justify-content: center; text-align: center; color: var(--danger); font-size: 15px; font-weight: 500; }
.ios-signout:active { background: var(--hover); }

.content { outline: none; padding: 23px 30px 30px; container-type: inline-size; }
.content > .stack { gap: 18px; }
.content.ios-detail { padding: 14px 16px calc(24px + var(--safe-bottom)); background: var(--panel); }
.content.ios-detail > .stack { gap: 12px; }
.content.ios-detail :deep(.box) { border-radius: 14px; }
.content.ios-detail :deep(select.control) { overflow: hidden; text-overflow: ellipsis; }
h3 { font-size: 19px; letter-spacing: -.3px; }
html[data-touch] nav button { min-height: 44px; }
@container (max-width: 420px) {
  .content :deep(.form-grid) { grid-template-columns: minmax(0, 1fr); }
}
</style>
