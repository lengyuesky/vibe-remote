<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import {
  ArrowLeft, Bell, Bot, ChevronRight, CodeXml, Database, GitBranch, Info, Keyboard, Laptop,
  LogOut, MessagesSquare, Palette, Radio, RotateCcw, Search, Server, ShieldCheck, SlidersHorizontal, SquareTerminal,
} from 'lucide-vue-next'
import { logout, state } from '../bridge'
import { show, view } from '../bench'
import { confirmDialog, currentDialog } from '../dialog'
import { alertUser, mobile, report } from '../ui'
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

const pages = [
  ['general', '通用', SlidersHorizontal, '启动页面 默认智能体 Agent Codex Claude Pi OpenCode 关闭确认 同步 跨设备'],
  ['appearance', '外观', Palette, '主题 字体 字号 缩放 界面密度 紧凑 减少动画 深色 浅色 布局'],
  ['chat', '对话', MessagesSquare, '发送 Enter 换行 自动滚动 思考过程 工具调用 折叠'],
  ['agents', '智能体', Bot, 'Agent Codex Claude Code Pi OpenCode 能力 版本 安装状态'],
  ['terminal', '终端', SquareTerminal, '字体 字号 光标 闪烁 滚动缓冲区 复制 粘贴'],
  ['editor', '编辑器', CodeXml, '字号 自动换行 缩进 行号'],
  ['git', 'Git', GitBranch, '变更 差异 对比 刷新 暂存 确认'],
  ['notifications', '通知', Bell, '推送 提醒 声音 静音 免打扰 等待审批 等待回答 任务完成 任务失败 主机离线'],
  ['shortcuts', '快捷键', Keyboard, Object.values(bindings).join(' ')],
  ['account', '账号与安全', ShieldCheck, '修改用户名 改名 修改密码 双重验证 验证器 登录设备 退出登录'],
  ['hosts', '主机管理', Laptop, '连接状态 并发 并行 空闲回收 历史发现 Codex Claude Code Pi OpenCode 接入端 客户端更新 检查更新 安装并重启'],
  ['system', '系统管理', Server, '站点名称 欢迎语 系统公告 有效期 配对码 授权策略 账号管理 创建 停用 恢复 重置密码 强制退出 部署信息 自动检查更新'],
  ['storage', '存储与数据', Database, '导入 导出 偏好 清理 离线缓存'],
  ['advanced', '高级', Radio, '连接诊断 运行信息 延迟'],
  ['about', '关于', Info, '项目地址 版本 检查更新 GitHub'],
] as const
type Page = typeof pages[number][0]
const search = ref('')
const active = ref<Page>('general')
const detail = ref(!mobile.value)
const current = computed(() => pages.find(p => p[0] === active.value)!)
const visible = computed(() => pages.filter(([id, name, , terms]) =>
  (id !== 'system' || state.admin) && search.value.toLowerCase().trim().split(/\s+/).every(word =>
    (name + ' ' + terms + ' ' + id).toLowerCase().includes(word))))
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
function canLeave() {
  const allowed = allowLeave()
  if (typeof allowed === 'boolean') return allowed
  const index = history.state?.vibeRemoteRoute?.index
  const fromHistory = index !== undefined && index !== settingsIndex
  allowed.then(discard => {
    if (discard && view.dialog === 'settings') show(fromHistory ? '' : 'activity')
  })
  return false
}
defineExpose({ dirty, canLeave })
async function open(id: Page) {
  if (active.value !== id && !await allowLeave()) return
  active.value = id
  detail.value = true
  nextTick(() => {
    content.value?.scrollTo(0, 0)
    content.value?.focus({ preventScroll: true })
  })
}
async function back() {
  if (await allowLeave()) detail.value = false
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
watch(mobile, small => { if (!small) detail.value = true })
watch(() => state.admin, admin => { if (!admin && active.value === 'system') active.value = 'general' })
</script>

<template>
  <Modal title="偏好设置" :width="914" panel-class="settings-center" :busy="busy" @close="close">
    <template #heading>
      <div class="row">
        <button v-if="mobile && detail" class="icon" aria-label="返回设置列表" :disabled="busy" @click="back"><ArrowLeft /></button>
        <h2>{{ mobile && detail ? current[1] : '偏好设置' }}</h2>
      </div>
    </template>
    <div class="settings-layout" :class="{ detail }">
      <aside v-show="!mobile || !detail">
        <label class="filter row"><Search />
          <input v-model="search" type="search" placeholder="搜索设置" aria-label="搜索设置"
            @keydown.enter.prevent="!$event.isComposing && visible[0] && open(visible[0][0])" />
        </label>
        <nav aria-label="设置分类">
          <button v-for="[id, name, icon] of visible" :key="id" class="row" :aria-current="!mobile && id === active ? 'page' : undefined"
            :disabled="busy" @click="open(id)">
            <component :is="icon" /><span class="grow">{{ name }}</span>
            <ChevronRight v-if="mobile" class="subtle" />
          </button>
          <p v-if="!visible.length" class="empty muted">没有匹配的设置</p>
        </nav>
      </aside>
      <section v-if="!mobile || detail" class="content" ref="content" tabindex="-1" :aria-label="current[1]">
        <div class="stack">
          <div v-if="!mobile || resettable" class="row spread wrap section-title">
            <h3 v-if="!mobile">{{ current[1] }}</h3>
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
@media (max-width: 760px) {
  html .settings-center.veil { padding: 0; }
  .settings-center > .dialog { height: 100%; border: none; border-radius: 0; padding-top: env(safe-area-inset-top); }
}
</style>

<style scoped>
.settings-layout { height: 100%; display: grid; grid-template-columns: 212px minmax(0,1fr); grid-template-rows: minmax(0,1fr); }
aside { display: flex; flex-direction: column; background: var(--panel); border-right: 1px solid var(--border); min-height: 0; }
.filter { background: var(--surface); border: 1px solid var(--border); border-radius: 9px; margin: 14px 12px 9px; padding: 0 10px; color: var(--subtle); }
.filter:focus-within { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); }
.filter input { color: var(--text); min-width: 0; width: 100%; border: 0; outline: none; padding: 8px 0; background: transparent; }
nav, .content { overflow: auto; overscroll-behavior: contain; }
nav { padding: 0 10px 12px; }
nav button { width: 100%; padding: 7px 12px; text-align: left; color: var(--muted); gap: 11px; min-height: 35px; margin: 1px 0; }
nav button:hover { background: var(--hover); }
nav button[aria-current] { color: var(--accent); background: var(--active); font-weight: 600; }
.content { outline: none; padding: 23px 30px 30px; container-type: inline-size; }
.content > .stack { gap: 18px; }
h3 { font-size: 19px; letter-spacing: -.3px; }
html[data-touch] nav button { min-height: 43px; }
@container (max-width: 420px) {
  .content :deep(.form-grid) { grid-template-columns: minmax(0, 1fr); }
}
@media (max-width: 760px) {
  .settings-layout { grid-template-columns: minmax(0,1fr); }
  aside { border: none; }
  nav button { font-size: 15px; min-height: 46px; color: var(--text); }
  nav button > :first-child { color: var(--accent); }
  .section-title { justify-content: flex-end; }
  .content { padding: 14px 16px 24px; }
  .content > .stack { gap: 12px; }
  /* WebKit 会将长选项的文字计入外层弹窗的滚动宽度。 */
  .content :deep(select.control) { overflow: hidden; text-overflow: ellipsis; }
}
</style>
