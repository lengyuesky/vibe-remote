<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { Box, ChevronDown, Copy, Ellipsis, FlaskConical, GitFork, Hand, LoaderCircle, MessageSquare, Pencil, Pin, Plus, RefreshCw, SquareTerminal } from 'lucide-vue-next'
import { rpc } from '../bridge'
import { host, loadProjects, machines, online, session, updateSession, useTrace } from '../catalog'
import { openSession, quickCreate, show, switchHost } from '../bench'
import { basename, canChange, controls, copyText, date, prefs, report } from '../ui'
import { agentNames, piPermissions, type Message, type Options, type Session } from '../groups'
import ToolGroup from './ToolGroup.vue'
import Status from './Status.vue'
import AgentIcon from './AgentIcon.vue'
import AgentOptions from './AgentOptions.vue'
import Modal from './Modal.vue'
import Composer from './Composer.vue'
import ApprovalCard from './ApprovalCard.vue'
const Markdown = defineAsyncComponent(() => import('./Markdown.vue'))
const TerminalView = defineAsyncComponent(() => import('./TerminalView.vue'))
const props = defineProps<{ hostId: string; id: string; active: boolean; shell?: boolean }>()
const machine = computed(() => machines[props.hostId])
const s = computed(() => session(props.hostId, props.id))
const { messages, turns: turnCount, totalTurns, partialTurns, terminal, terminalOffset, reset, lastSync, loading, error, sync, sequence } = useTrace(props.hostId, props.id)
function tokens(value: number) {
  return Number.isFinite(value) && value >= 0 ? `${value / 1000}k` : '—'
}
const timeline = computed(() => {
  const items: { msg: Message; tools?: Message[] }[] = []
  for (const msg of messages.value) {
    const previous = items.at(-1)
    if (msg.role !== 'tool') items.push({ msg })
    else if (previous?.tools) previous.tools.push(msg)
    else items.push({ msg, tools: [msg] })
  }
  return items
})
const scroller = ref<HTMLElement>()
const content = ref<HTMLElement>()
const bottom = ref(true)
const visible = ref(!document.hidden)
const more = ref(false)
const editing = ref(false)
const options = ref<Options>({})
const working = ref(false)
const loaded = computed(() => !!lastSync.value && !loading.value && !error.value)
const connected = computed(() => online(props.hostId))
const owns = computed(() => s.value && controls(s.value))
const canManage = computed(() => !!owns.value && connected.value && loaded.value)
const writable = computed(() => canManage.value && !s.value?.forkPending)
const canEdit = computed(() => writable.value && s.value?.mode === 'chat' && (s.value.agent === 'codex' || canChange(s.value)))
const composer = ref<InstanceType<typeof Composer>>()
const selected = ref<{ msg: Message; seq: number; turns: number }>()
const rewind = ref(false)
const rollingBack = ref(false)
const needsRestart = computed(() => {
  const current = s.value
  if (!current?.pid) return false
  const prev = current.options
  const next = options.value
  return current.agent !== 'codex' || (prev.permission || '') !== (next.permission || '') ||
    (prev.sandbox || '') !== (next.sandbox || '')
})
const agent = computed(() => machine.value?.agents.find(a => a.id === s.value?.agent))
const caps = computed(() => agent.value?.capabilities || [])
const trusted = computed(() => machine.value?.projects.some(p => p.path === s.value?.cwd && p.trusted && !p.missing))
const copyBlocked = computed(() => {
  const current = s.value
  if (!connected.value) return '主机离线'
  if (!owns.value) return '请先取得控制权'
  if (!loaded.value) return '请先同步会话'
  if (!caps.value.includes('fork')) return '当前版本不支持复制'
  if (!trusted.value) return '请先核对工作目录'
  if (!current?.nativeId) return '请先完成一轮对话'
  if (!canChange(current) || current.approvals.length || current.queue.length) return '请等任务和队列结束'
  return ''
})
const features = computed(() => Object.entries(s.value?.features || {}).filter(([, list]) => list?.length))
const canRestore = computed(() => writable.value && trusted.value && composer.value?.canRestore && !working.value && !rollingBack.value)
const rollbackBlocked = computed(() => {
  const current = s.value
  if (!caps.value.includes('rollback')) return '当前智能体或版本不支持原生回退。'
  if (!current?.nativeId || !selected.value?.msg.turnId) return '只有能确定原生轮次的首条消息可以回退。'
  if (!canChange(current) || current.queue.length || current.approvals.length) return '请等任务和队列结束后再回退。'
  if (selected.value.seq !== sequence.value) return '对话已变化，回退前请重新选择消息。'
  if (selected.value.turns > 100) return '一次最多回退 100 轮对话。'
  return ''
})
function selectMessage(msg: Message) {
  if (!canRestore.value) return
  const start = messages.value.findIndex(m => m.id === msg.id)
  const turns = messages.value.slice(start).filter(m => m.turnId).length
  selected.value = { msg, seq: sequence.value, turns }
  rewind.value = false
}
async function restoreMessage() {
  const target = selected.value
  if (!target || !canRestore.value || !s.value || !composer.value) return
  if (rewind.value) {
    if (rollbackBlocked.value) return
    const accepted = await action('rollback', { messageId: target.msg.id, seq: target.seq })
    if (!accepted) return
  }
  composer.value?.restore(target.msg)
  selected.value = undefined
  nextTick(jump)
}
// RPC 只表示接入端已受理。原生进程完成并刷新历史之前不能把草稿送进队列。
watch([rollingBack, () => s.value?.status], ([pending, status]) => {
  if (!pending || !s.value || !canChange(s.value)) return
  rollingBack.value = false
  if (status !== 'idle') report('回退未完成，请检查会话记录再发送。')
  sync()
})
let lastTop = 0
function jump() {
  const el = scroller.value
  if (!el?.clientHeight) return
  el.scrollTop = el.scrollHeight
  lastTop = el.scrollTop
  bottom.value = true
}
const observer = new ResizeObserver(() => {
  if (prefs.autoScroll && bottom.value) jump()
  else if (scroller.value?.clientHeight) {
    const el = scroller.value
    bottom.value = el.scrollHeight - el.clientHeight - el.scrollTop < 60
  }
})
function scrolled() {
  const el = scroller.value
  if (!el?.clientHeight) return
  // 异步渲染的 Markdown 可能在上次滚动事件送达前撑高正文。仅向上浏览时取消跟随。
  if (el.scrollHeight - el.clientHeight - el.scrollTop < 60) bottom.value = true
  else if (el.scrollTop < lastTop) bottom.value = false
  lastTop = el.scrollTop
}
function visibility() { visible.value = !document.hidden }
function outside() { more.value = false }
onMounted(() => {
  document.addEventListener('visibilitychange', visibility)
  document.addEventListener('click', outside)
})
onUnmounted(() => {
  observer.disconnect()
  document.removeEventListener('visibilitychange', visibility)
  document.removeEventListener('click', outside)
})
watch([content, scroller], ([node, viewport]) => {
  observer.disconnect()
  if (node) observer.observe(node)
  if (viewport) observer.observe(viewport)
})
watch([reset, () => props.active], () => { if (props.active && bottom.value && prefs.autoScroll) nextTick(jump) })
watch([visible, () => props.active, () => s.value?.unread, connected], () => {
  if (visible.value && props.active && s.value?.unread && connected.value) updateSession(props.hostId, s.value, 'read').catch(report)
}, { immediate: true })
watch(() => s.value?.mode, () => sync())
async function action(method: string, args: Record<string, unknown> = {}) {
  if (working.value || !s.value) return
  working.value = true
  more.value = false
  try {
    const result = await updateSession(props.hostId, s.value, method, args)
    if (method === 'rollback') rollingBack.value = true
    if (method === 'fork') openSession(props.hostId, result)
    if (method === 'update') editing.value = false
    if (method === 'take') await sync()
    return result
  } catch (reason) { report(reason) }
  finally { working.value = false }
}
const creating = ref(false)
async function newSession() {
  if (creating.value || !connected.value || !s.value) return
  creating.value = true
  try { await quickCreate(props.hostId, s.value.cwd) }
  catch (reason) { report(reason) }
  finally { creating.value = false }
}
function take() {
  if (s.value?.controller && !confirm('接管后，另一台设备将切换到观察模式。继续？')) return
  action('take')
}
function edit() {
  if (!s.value || !canEdit.value || working.value) return
  more.value = false
  options.value = Object.fromEntries(Object.entries(s.value.options).filter(([, value]) => !!value))
  editing.value = true
}
function rename() {
  const title = prompt('会话名称', s.value?.title)?.trim()
  if (title) action('update', { title })
}
function end() {
  if (confirm('结束当前进程及其关联工作？')) action('end')
}
function remove() {
  if (confirm('从 Vibe Remote 移除此会话及其本地缓存？原生历史由 CLI 管理。')) action('delete')
}
function compact() {
  if (confirm('由原生 Agent 压缩当前会话的上下文？后续对话将使用压缩后的内容，部分细节可能丢失。')) action('compact')
}
function rollback() {
  const turns = Number(prompt('从原生会话中回退最近几轮对话？', '1'))
  if (!Number.isSafeInteger(turns) || turns <= 0) return
  if (turns > 100) { report('一次最多回退 100 轮对话。'); return }
  if (confirm('确认回退“' + s.value?.title + '”最近 ' + turns + ' 轮对话？这会改变 CLI 历史，工作目录中的文件会保留。')) action('rollback', { turns })
}
function switchMode(current: Session) {
  if (current.mode === 'terminal' && !current.nativeId) {
    more.value = false
    switchHost(props.hostId, current.cwd)
    show('history', current.agent)
    return
  }
  const next = current.mode === 'chat' ? 'terminal' : 'chat'
  if (current.pid && !confirm('切换模式将释放当前进程。可能仍在运行的后台任务会随之结束，继续？')) return
  action('mode', { mode: next, rows: 28, cols: 96 })
}
async function trust() {
  if (!s.value || !confirm('允许 ' + s.value.agent + ' 在以下目录运行，使用本机权限并加载项目配置？\n' + host(props.hostId)?.name + '\n' + s.value.cwd)) return
  try {
    await rpc(props.hostId, 'project.trust', { path: s.value.cwd })
    await loadProjects(props.hostId)
  } catch (reason) { report(reason) }
}
</script>
<template>
  <div class="session-panel" v-if="s">
    <div class="session-bar row" :class="{ shell }">
      <AgentIcon :id="s.agent" />
      <span class="agent-title ellipsis" :title="s.title">{{ agent?.name || agentNames[s.agent] || s.agent }}</span>
      <span v-if="!shell" class="location muted small ellipsis" :title="s.cwd">{{ host(hostId)?.name }} / {{ basename(s.cwd) }}</span>
      <Pin v-if="s.pinned" class="muted pin" />
      <span class="grow" />
      <Status v-if="connected" :session="s" text />
      <button v-if="!owns && connected" class="btn small" :disabled="working" @click="take"><Hand />{{ s.controller ? '接管' : '取得控制' }}</button>
      <button v-if="!shell" class="icon quick-create" title="在当前项目新建会话 · 沿用上次配置" aria-label="在当前项目新建会话"
        :disabled="!connected || creating" @click="newSession">
        <LoaderCircle v-if="creating" class="spin" /><Plus v-else /><span>新建</span>
      </button>
      <button class="icon" :disabled="loading || !connected" title="重新同步" aria-label="重新同步" @click="sync"><RefreshCw :class="{ spin: loading }" /></button>
      <div class="more">
        <button class="icon" title="会话操作" aria-label="会话操作" :disabled="working" @click.stop="more = !more"><LoaderCircle v-if="working" class="spin" /><Ellipsis v-else /></button>
        <div class="menu" v-if="more">
          <div class="menu-caption">{{ connected ? (owns ? '当前设备控制中' : '观察模式') : '接入端离线' }}</div>
          <button v-if="s.mode === 'chat' && !s.forkPending" class="copy-session" :disabled="!!copyBlocked" @click="action('fork')">
            <GitFork /><span>复制会话<small class="muted">{{ copyBlocked || '共用工作目录，独立续聊' }}</small></span>
          </button>
          <button @click="copyText(s.cwd)">复制工作目录</button>
          <button v-if="s.nativeId" @click="copyText(s.nativeId)">复制原生会话 ID</button>
          <button :disabled="!writable" @click="rename">重命名</button>
          <button :disabled="!writable" @click="action('update', { pinned: !s.pinned })">{{ s.pinned ? '取消常驻' : '保持常驻' }}</button>
          <button :disabled="!writable" @click="action('update', { archived: !s.archived })">{{ s.archived ? '恢复到列表' : '归档会话' }}</button>
          <button v-if="s.mode === 'chat'" :disabled="!canEdit || working" @click="edit">模型与权限</button>
          <button v-if="s.mode === 'terminal' && !s.pid && !s.nativeId && caps.includes('history')" :disabled="!connected" @click="switchMode(s)"><MessageSquare />选择原生历史续聊</button>
          <button v-else-if="caps.includes('chat') && caps.includes('terminal')" :disabled="!writable || !trusted || !!s.claudeFork || (s.mode === 'chat' ? !canChange(s) : !!s.pid)" @click="switchMode(s)">
            <SquareTerminal v-if="s.mode === 'chat'" /><MessageSquare v-else />{{ s.mode === 'chat' ? '切换到原生终端' : s.pid ? '结束进程后可切回聊天' : '切换到聊天' }}
          </button>
          <template v-if="s.mode === 'chat' && (caps.includes('compact') || caps.includes('rollback'))">
            <div class="menu-caption">原生会话 · 影响 CLI</div>
            <button v-if="caps.includes('compact')" :disabled="!writable || !s.pid || !s.nativeId || !canChange(s)" @click="compact">压缩上下文</button>
            <button v-if="caps.includes('rollback')" :disabled="!writable || !trusted || !s.nativeId || !canChange(s) || !!s.queue.length || !!s.approvals.length" @click="rollback">回退对话</button>
            <hr class="line" />
          </template>
          <button :disabled="!canManage || !s.pid" class="danger" @click="end">结束进程</button>
          <button :disabled="!canManage || !!s.pid || !!s.queue.length" class="danger" @click="remove">删除网页记录</button>
        </div>
      </div>
    </div>
    <div v-if="!connected" class="note warning">主机离线 · {{ lastSync ? '最近同步于 ' + date(lastSync) : '尚无本地记录' }}</div>
    <div v-else-if="error" class="note error">{{ error }}</div>
    <div v-else-if="s.forkPending" class="note" :class="{ error: !s.pid }" role="status">
      <template v-if="s.approvals.length">复制会话需要先处理下方请求。</template>
      <template v-else-if="s.pid"><LoaderCircle class="spin" />正在复制会话，完成后即可独立续聊。</template>
      <template v-else>复制未完成，请回到原会话重新复制。可在「会话操作」中删除此副本。</template>
    </div>
    <div v-else-if="!trusted && !machine?.loading" class="note warning row spread">续聊前需要确认工作目录的信任状态<button class="btn small" @click="trust">核对目录</button></div>
    <div v-else-if="s.claudeFork && !s.pid" class="note" role="status">已保留复制时的对话。首次发送会创建独立的 Claude Code 会话，此前请保留原生历史。</div>
    <div v-else-if="s.agent === 'pi' && s.mode === 'chat' && !s.pid" class="note warning" role="status">{{ piPermissions }}<span v-if="s.nativeId">续聊前请先退出使用该会话的其他 Pi 进程。</span></div>
    <template v-if="s.mode === 'chat'">
      <div ref="scroller" class="messages" @scroll.passive="scrolled">
        <div ref="content" class="message-list">
          <div v-if="!messages.length && !s.approvals.length" class="empty">
            <LoaderCircle v-if="loading" class="spin" />
            <template v-else-if="connected && !error">
              <AgentIcon :id="s.agent" />
              <h2>{{ s.title }}</h2>
              <p class="mono small path">{{ s.cwd }}</p>
              <p v-if="!s.nativeId && !s.forkPending">发送第一条消息后启动 {{ agent?.name || s.agent }}</p>
            </template>
          </div>
          <article v-for="{ msg, tools } of timeline" :key="msg.id" :class="msg.role">
            <ToolGroup v-if="tools" :tools="tools" @expand="bottom = false" />
            <details v-else-if="msg.role === 'reasoning'" :open="!prefs.collapseThinking">
              <summary><FlaskConical /><span class="ellipsis">{{ msg.title || '思考摘要' }}</span><ChevronDown /></summary>
              <pre>{{ msg.text }}</pre>
            </details>
            <template v-else>
              <header v-if="msg.role === 'assistant'" class="row"><AgentIcon :id="s.agent" /><strong>{{ agentNames[s.agent] || s.agent }}</strong></header>
              <Markdown v-if="msg.role === 'assistant'" :text="msg.text" />
              <div v-else class="plain">{{ msg.text }}</div>
              <div class="message-meta row" v-if="msg.role !== 'system'">
                <time class="small muted">{{ date(msg.createdAt) }}</time>
                <button class="icon" title="复制消息" aria-label="复制消息" @click="copyText(msg.text)"><Copy /></button>
                <template v-if="msg.role === 'user' && owns && !s.forkPending">
                  <button class="small muted row edit-message" :disabled="!canRestore" @click="selectMessage(msg)"><Pencil />编辑</button>
                  <button v-if="writable && canChange(s)" class="small muted" :disabled="!canRestore" @click="action('send', { text: msg.text })">重新发送</button>
                </template>
              </div>
            </template>
          </article>
          <div v-if="s.status === 'running' && connected && !s.forkPending" class="row small muted"><LoaderCircle class="spin" />{{ rollingBack ? '正在回退对话…' : '处理中…' }}</div>
          <ApprovalCard v-for="req in s.approvals" :key="req.id" :host-id="hostId" :session="s" :request="req" :enabled="canManage" />
        </div>
      </div>
      <div v-if="!bottom" class="jump"><button class="btn small" @click="jump"><ChevronDown />{{ s.approvals.length ? '查看待处理请求' : '回到底部' }}</button></div>
      <details v-if="features.length" class="features">
        <summary class="row"><Box />工具与扩展<ChevronDown /></summary>
        <p v-for="[label, list] of features" :key="label"><strong>{{ label }}</strong> {{ list.join(' · ') }}</p>
      </details>
      <div class="usage row muted small">
        <span class="turn-count"
          :title="partialTurns ? '用户轮数 / 已知总轮数，旧版接入端或缓存可能缺少部分回复' : '用户轮数 / 总轮数（用户发起的轮次加助手回复条数）'"
          :aria-label="`用户 ${turnCount} 轮，${partialTurns ? '已知' : ''}总计 ${totalTurns} 轮`"
        >对话 {{ turnCount }}/{{ totalTurns }} 轮</span>
        <span v-if="s.usage?.total" class="grow">输入 {{ tokens(s.usage.input) }} · 输出 {{ tokens(s.usage.output) }} · 合计 {{ tokens(s.usage.total) }} Token<span v-if="s.usage.context"> · 窗口 {{ tokens(s.usage.context) }}</span></span>
      </div>
      <Composer v-if="!s.forkPending" ref="composer" :session="s" :host-id="hostId" :active="active" :enabled="writable && trusted && !rollingBack" :can-edit="canEdit && !working" @edit="edit" />
    </template>
    <TerminalView v-else :host-id="hostId" :session="s" :content="terminal" :offset="terminalOffset" :reset="reset" :active="active" :loaded="loaded" />
  </div>
  <div v-else class="empty"><p>{{ error || (machine?.loading ? '正在同步会话…' : '此会话已不可用') }}</p><button class="btn small" :disabled="!connected || loading" @click="sync">重新同步</button></div>
  <Modal v-if="selected && s" title="编辑已发消息" :busy="working" @close="selected = undefined">
    <div class="stack">
      <div class="box plain edit-preview">{{ selected.msg.text }}</div>
      <p class="small muted">将原文放回输入框，修改后再手动发送。</p>
      <p v-if="composer?.hasDraft" class="note warning">这会替换输入框中尚未发送的草稿和附件。</p>
      <p v-if="rollbackBlocked" class="small muted">{{ rollbackBlocked }}原对话会保留。</p>
      <template v-else>
        <label class="check"><input type="checkbox" v-model="rewind" :disabled="working" />回退到这条消息之前</label>
        <p v-if="rewind" class="note warning">将从原生历史中移除这条消息及之后的对话（共 {{ selected.turns }} 轮），无法撤销。工作目录中的文件不会回退。</p>
        <p v-else class="small muted">不勾选则保留全部对话，修改后作为新消息发送。</p>
      </template>
    </div>
    <template #actions>
      <button class="btn" :disabled="working" @click="selected = undefined">取消</button>
      <button class="btn primary" :disabled="!canRestore || (rewind && !!rollbackBlocked)" @click="restoreMessage">{{ rewind ? '回退并编辑' : '放入输入框' }}</button>
    </template>
  </Modal>
  <Modal v-if="editing && s" title="模型与权限" :busy="working" @close="editing = false">
    <div class="stack">
      <AgentOptions :host-id="hostId" :agent="s.agent" :cwd="trusted ? s.cwd : undefined" v-model="options" :models="s.features?.models" :running="!canChange(s)" />
      <p v-if="s.agent === 'pi'" class="small warning">{{ piPermissions }}</p>
      <p v-if="needsRestart && (!canChange(s) || s.queue.length)" class="small warning">此更改需要重新加载原生会话，请等当前任务和队列结束后再保存。</p>
      <p v-else-if="needsRestart" class="small muted">更改后将释放当前进程，下一轮从原会话继续。仅影响此会话。</p>
      <p v-else class="small muted">仅影响此会话，从下一轮开始生效。</p>
    </div>
    <template #actions>
      <button class="btn" :disabled="working" @click="editing = false">取消</button>
      <button class="btn primary" :disabled="working || !canEdit || (needsRestart && (!canChange(s) || !!s.queue.length))" @click="action('update', { options })">保存</button>
    </template>
  </Modal>
</template>
<style scoped>
.session-panel { position: relative; display: flex; flex-direction: column; flex: 1; width: 100%; min-height: 0; min-width: 0; height: 100%; overflow: hidden; background: var(--surface); }
.session-bar { min-height: 43px; flex: none; padding: 4px 10px 4px 16px; border-bottom: 1px solid var(--border); }
.session-bar.shell { min-height: 30px; padding: 1px 10px; }
.agent-title { font-weight: 500; flex: none; max-width: 140px; }
.location { margin-left: 6px; }
.pin { width: 12px; }
.more { position: relative; }
.more .menu { top: calc(100% + 4px); right: 0; max-height: min(515px, 48dvh); }
.menu .copy-session:disabled { color: var(--muted); opacity: 1; }
.copy-session small { display: block; margin-top: 2px; white-space: nowrap; }
.shell .more .menu { top: auto; bottom: auto; max-height: 125px; }
.messages { flex: 1; overflow: auto; min-height: 0; overscroll-behavior: contain; }
.message-list { display: flex; flex-direction: column; gap: 18px; margin: 0 auto; padding: 23px clamp(16px,3vw,30px); max-width: 830px; width: 100%; min-height: 100%; }
article { min-width: 0; }
article > header { margin-bottom: 9px; font-size: 13px; }
article > header .agent-icon { background: var(--panel); width: 27px; height: 27px; border-radius: 8px; }
.plain { font-size: var(--reading); line-height: 1.72; white-space: pre-wrap; overflow-wrap: anywhere; }
.user { margin-left: auto; max-width: min(88%, 690px); }
.user .plain { border-radius: 16px 16px 5px 16px; padding: 11px 16px; background: var(--accent-soft); }
.message-meta { color: var(--subtle); min-height: 24px; margin-top: 4px; gap: 6px; }
.message-meta .icon { width: 23px; height: 23px; }
.message-meta svg { width: 13px; height: 13px; }
.message-meta time { font-size: 11px; }
article:hover .message-meta { color: var(--muted); }
.user .message-meta { justify-content: flex-end; flex-wrap: wrap; }
.user .message-meta button { flex: none; white-space: nowrap; }
.user .message-meta .edit-message { gap: 3px; }
.user .message-meta button:enabled:hover { color: var(--accent); }
.edit-preview { max-height: min(22dvh, 160px); overflow: auto; font-size: 14px; }
.system .plain { border-left: 2px solid var(--border); color: var(--muted); font-size: 12px; padding-left: 10px; }
article details { border-radius: 9px; padding: 8px 12px; background: var(--panel); border: 1px solid var(--border); }
summary { display: flex; align-items: center; gap: 8px; color: var(--muted); cursor: pointer; font-size: 12px; overflow-wrap: anywhere; }
summary svg:last-child { margin-left: auto; width: 14px; }
details[open] summary svg:last-child { transform: rotate(180deg); }
article pre { margin-top: 9px; line-height: 1.65; max-height: 44dvh; overflow: auto; font-size: 12px; white-space: pre-wrap; overflow-wrap: anywhere; }
.empty { max-width: 100%; }
.empty .agent-icon { width: 54px; height: 54px; background: var(--panel); border-radius: 16px; margin-bottom: 4px; }
.empty .agent-icon :deep(svg) { width: 30px; height: 30px; }
.empty .path, .empty h2 { max-width: 100%; overflow-wrap: anywhere; }
.features, .usage { color: var(--muted); font-size: 11px; margin: 0 auto; max-width: 830px; width: 100%; padding: 3px clamp(16px,3vw,30px); max-height: 90px; overflow: auto; overflow-wrap: anywhere; }
.usage { flex-wrap: wrap; row-gap: 2px; text-align: right; font-variant-numeric: tabular-nums; }
.turn-count { flex: none; white-space: nowrap; }
.session-panel { container: session / inline-size; }
.session-bar .quick-create { width: auto; gap: 3px; padding: 0 8px; color: var(--accent); background: var(--accent-soft); font-size: 12px; }
.jump { position: relative; }
.jump button { position: absolute; top: -40px; left: 50%; transform: translateX(-50%); box-shadow: var(--shadow); }
.session-panel > .note { border-radius: 0; padding-block: 6px; }
html[data-density=compact] .message-list { gap: 9px; padding-block: 12px; }
html[data-density=compact] .user .plain { padding: 7px 12px; }
html[data-density=compact] .message-meta { margin-top: 0; }
html[data-density=compact] article > header { margin-bottom: 5px; }
html[data-density=compact]:not([data-touch]) .session-bar:not(.shell) { min-height: 35px; padding-block: 2px; }
html[data-density=compact]:not([data-touch]) article details { padding-block: 5px; }
html[data-touch] article summary { min-height: 32px; }
@media(max-width:760px) {
  .session-bar { padding: 3px 7px; gap: 5px; }
  .agent-title { display: none; }
  .message-list { gap: 12px; padding: 14px 15px; }
}
html[data-touch] .session-panel { container: session / size; }
html[data-touch] .session-bar { gap: 4px; padding: 2px 6px; }
html[data-touch] .session-bar .more .menu {
  max-height: min(560px, calc(100cqh - 52px));
  max-width: calc(100cqw - 15px);
}
html[data-touch] .copy-session small { white-space: normal; }
html[data-touch] .message-meta .icon, html[data-touch] .message-meta button { min-height: 40px; min-width: 40px; }
html[data-touch] .user .message-meta { gap: 4px; }
html[data-touch] .user .edit-message { justify-content: center; min-width: 48px; }
html[data-touch] .features summary { min-height: 36px; }
html[data-touch] .messages { overflow-anchor: none; }
@container session (max-width: 500px) {
  .agent-title, .location { display: none; }
  .message-list { padding: 12px; gap: 12px; }
}
@container session (max-width: 380px) {
  .session-bar:has(.btn) .quick-create span, .session-bar .pin { display: none; }
  .session-bar:has(.btn) .quick-create { min-width: 40px; padding: 0; }
}
@container session (max-height: 350px) {
  .features, .usage { display: none; }
  .session-panel > .note { max-height: 25cqh; overflow: auto; }
}
html[data-keyboard][data-compact] .session-panel:focus-within > .session-bar { display: none; }
</style>
