<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { Box, Check, ChevronDown, Copy, Ellipsis, FlaskConical, GitFork, Hand, LoaderCircle, MessageSquare, Pencil, Pin, Plus, RefreshCw, SquareTerminal } from 'lucide-vue-next'
import { rpc } from '../bridge'
import { host, loadProjects, machines, online, session, updateSession, useTrace } from '../catalog'
import { openSession, quickCreate, show, switchHost } from '../bench'
import { basename, canChange, controls, copyText, date, prefs, report } from '../ui'
import { agentNames, opencodePermissions, piPermissions, type Message, type Options, type Session } from '../groups'
import ToolGroup from './ToolGroup.vue'
import Status from './Status.vue'
import AgentIcon from './AgentIcon.vue'
import AgentOptions from './AgentOptions.vue'
import Modal from './Modal.vue'
import Composer from './Composer.vue'
import ApprovalCard from './ApprovalCard.vue'
import { useChatMenu } from './useChatMenu'
import { useCopyFeedback } from './useCopyFeedback'
const Markdown = defineAsyncComponent(() => import('./Markdown.vue'))
const TerminalView = defineAsyncComponent(() => import('./TerminalView.vue'))
const props = defineProps<{ hostId: string; id: string; active: boolean; visible?: boolean; shell?: boolean }>()
const machine = computed(() => machines[props.hostId])
const s = computed(() => session(props.hostId, props.id))
const { messages, turns: turnCount, assistantTurns, totalTurns, partialTurns, terminal, terminalOffset, reset, lastSync, loading, error, sync, sequence } = useTrace(props.hostId, props.id)
function tokens(value: number) {
  return Number.isFinite(value) && value >= 0 ? `${Math.round(value / 1000)}k` : '—'
}
function exactTokens(value: number) {
  return Number.isFinite(value) && value >= 0 ? value.toLocaleString('zh-CN') : '—'
}
function formatSpeed(value?: number) {
  if (value == null || !Number.isFinite(value) || value <= 0) return ''
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} tok/s`
}
const tokenSpeed = computed(() => formatSpeed(s.value?.usage?.speed))
const usageTitle = computed(() => {
  const u = s.value?.usage
  if (!u?.total) return ''
  const parts = [
    `输入 ${exactTokens(u.input)}`,
    `输出 ${exactTokens(u.output)}`,
    `合计 ${exactTokens(u.total)} Token`,
  ]
  if (u.context) parts.push(`窗口 ${exactTokens(u.context)}`)
  if (tokenSpeed.value) parts.push(`速度 ${tokenSpeed.value}`)
  let text = parts.join(' · ')
  if (u.cumulative?.total && u.cumulative.total !== u.total) {
    text += `（会话累计：输入 ${exactTokens(u.cumulative.input)} · 输出 ${exactTokens(u.cumulative.output)} · 合计 ${exactTokens(u.cumulative.total)} Token）`
  }
  return text
})
const contextPercent = computed(() => {
  const usage = s.value?.usage
  if (!usage?.context || usage.context <= 0 || !Number.isFinite(usage.total)) return null
  return Math.max(0, usage.total / usage.context * 100)
})
const batchSize = 120
const first = ref(0)
let expandedHistory = false
const unseen = ref(0)
const timeline = computed(() => {
  const items: { msg: Message; tools?: Message[] }[] = []
  for (const msg of messages.value.slice(first.value)) {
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
const { trigger: moreButton, open: more, toggle: toggleMore, close: closeMore, keydown: menuKey } = useChatMenu()
const copy = useCopyFeedback()
const copied = ref('')
function copyMessage(msg: Message) {
  copy(msg.text, ok => { copied.value = ok ? msg.id : '' })
}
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
// 只限制已挂载的消息；编辑、回退和轮数始终使用完整的 trace。
watch([messages, () => messages.value.length], ([list, length], [previous, count]) => {
  if (list !== previous) {
    // 离线缓存切换为在线快照时，尽可能保留正在阅读的起始消息。
    const anchor = previous[first.value]?.id
    const index = anchor && (!bottom.value || expandedHistory) ? list.findIndex(m => m.id === anchor) : -1
    first.value = index >= 0 ? index : Math.max(0, length - batchSize)
    if (index < 0) expandedHistory = false
    if (!bottom.value && count) {
      const last = list.findIndex(m => m.id === previous[count - 1].id)
      unseen.value = last < 0 ? 0 : unseen.value + length - last - 1
    }
  } else if (!bottom.value) unseen.value += Math.max(0, length - count)
  else if (!expandedHistory) first.value = Math.max(0, length - batchSize)
})
watch(bottom, atEnd => { if (atEnd) unseen.value = 0 })
// 滑动窗口移除顶部元素会让浏览器自动减小 scrollTop，且总高度可能不变。
// 在滚动事件派发前校正跟随位置，避免将这种变化当成用户向上浏览。
watch(first, () => { if (bottom.value && prefs.autoScroll) jump() }, { flush: 'post' })
async function loadEarlier() {
  const el = scroller.value
  if (!el || !first.value) return
  const top = el.scrollTop
  const height = el.scrollHeight
  expandedHistory = true
  bottom.value = false
  first.value = Math.max(0, first.value - batchSize)
  await nextTick()
  el.scrollTop = top + el.scrollHeight - height
  lastTop = el.scrollTop
}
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
onMounted(() => {
  document.addEventListener('visibilitychange', visibility)
})
onUnmounted(() => {
  observer.disconnect()
  document.removeEventListener('visibilitychange', visibility)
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
  if (s.value?.controller) ask('take')
  else action('take')
}
function edit() {
  if (!s.value || !canEdit.value || working.value) return
  more.value = false
  options.value = Object.fromEntries(Object.entries(s.value.options).filter(([, value]) => !!value))
  editing.value = true
}
function switchMode(current: Session) {
  if (current.mode === 'terminal' && !current.nativeId) {
    more.value = false
    switchHost(props.hostId, current.cwd)
    show('history', current.agent)
    return
  }
  if (current.pid) ask('mode')
  else changeMode(current)
}
function changeMode(current: Session) {
  return action('mode', { mode: current.mode === 'chat' ? 'terminal' : 'chat', rows: 28, cols: 96 })
}
const dialogs = {
  take: { title: '接管会话', submit: '接管', detail: '接管后，另一台设备将切换到观察模式。' },
  rename: { title: '重命名会话', submit: '保存', detail: '' },
  rollback: { title: '回退对话', submit: '确认回退', detail: '这会改变 CLI 历史，无法撤销。工作目录中的文件会保留。' },
  end: { title: '结束进程', submit: '结束进程', detail: '当前进程及其关联工作都将结束。' },
  delete: { title: '删除网页记录', submit: '确认删除', detail: '将从 Vibe Remote 移除此会话及其本地缓存。原生历史由 CLI 管理。' },
  compact: { title: '压缩上下文', submit: '确认压缩', detail: '原生 Agent 将压缩当前会话的上下文。后续对话将使用压缩后的内容，部分细节可能丢失。' },
  mode: { title: '切换模式', submit: '确认切换', detail: '切换模式将释放当前进程，仍在运行的后台任务会随之结束。' },
  trust: { title: '信任工作目录', submit: '信任目录', detail: '' },
}
type RequestKind = keyof typeof dialogs
const pending = ref<{ kind: RequestKind; epoch: number; pid?: number; seq: number; cwd: string }>()
const newTitle = ref('')
const revertTurns = ref(1)
const validTurns = computed(() => Number.isSafeInteger(revertTurns.value) && revertTurns.value > 0 && revertTurns.value <= 100)
const allowed = computed(() => {
  const current = s.value
  if (!current || !connected.value) return
  return {
    take: !owns.value, trust: !trusted.value, rename: writable.value,
    end: canManage.value && !!current.pid,
    delete: canManage.value && !current.pid && !current.queue.length,
    mode: writable.value && trusted.value && !current.claudeFork && (current.mode === 'chat' ? canChange(current) : !current.pid),
    compact: writable.value && !!current.pid && !!current.nativeId && canChange(current),
    rollback: writable.value && trusted.value && !!current.nativeId && canChange(current) && !current.queue.length && !current.approvals.length,
  }
})
function ask(kind: RequestKind) {
  const current = s.value
  if (working.value || !current || !allowed.value?.[kind]) return
  newTitle.value = current.title
  revertTurns.value = 1
  pending.value = { kind, epoch: current.epoch, pid: current.pid, seq: sequence.value, cwd: current.cwd }
}
// 弹窗开启期间仍会收到远端事件。控制权、进程或回退目标变化后不可继续确认。
const stale = computed(() => {
  const p = pending.value
  const current = s.value
  if (!p || !current || !allowed.value?.[p.kind] || current.cwd !== p.cwd) return true
  if (p.kind === 'trust') return false
  return current.epoch !== p.epoch || current.pid !== p.pid || (p.kind === 'rollback' && p.seq !== sequence.value)
})
const canConfirm = computed(() => !working.value && !stale.value && (pending.value?.kind !== 'rename' || !!newTitle.value.trim()) &&
  (pending.value?.kind !== 'rollback' || validTurns.value))
async function confirmRequest() {
  const request = pending.value
  if (!request || !s.value || !canConfirm.value) return
  const { kind } = request
  if (kind === 'trust') {
    working.value = true
    try {
      await rpc(props.hostId, 'project.trust', { path: request.cwd })
      await loadProjects(props.hostId)
    } catch (reason) { report(reason); return }
    finally { working.value = false }
  } else {
    const result = kind === 'rename' ? await action('update', { title: newTitle.value.trim() })
      : kind === 'rollback' ? await action('rollback', { turns: revertTurns.value })
      : kind === 'mode' ? await changeMode(s.value) : await action(kind)
    if (!result) return
  }
  pending.value = undefined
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
      <div class="more" @keydown="menuKey">
        <button ref="moreButton" class="icon" title="会话操作" aria-label="会话操作" aria-haspopup="menu" :aria-expanded="more" :disabled="working" @click.stop="toggleMore"><LoaderCircle v-if="working" class="spin" /><Ellipsis v-else /></button>
        <div class="menu" v-if="more" role="menu" aria-label="会话菜单" @click="closeMore">
          <div class="menu-caption">{{ connected ? (owns ? '当前设备控制中' : '观察模式') : '接入端离线' }}</div>
          <button role="menuitem" tabindex="-1" v-if="s.mode === 'chat' && !s.forkPending" class="copy-session" :disabled="!!copyBlocked" @click="action('fork')">
            <GitFork /><span>复制会话<small class="muted">{{ copyBlocked || '共用工作目录，独立续聊' }}</small></span>
          </button>
          <button role="menuitem" tabindex="-1" @click="copyText(s.cwd)">复制工作目录</button>
          <button role="menuitem" tabindex="-1" v-if="s.nativeId" @click="copyText(s.nativeId)">复制原生会话 ID</button>
          <button role="menuitem" tabindex="-1" :disabled="!writable" @click="ask('rename')">重命名</button>
          <button role="menuitem" tabindex="-1" :disabled="!writable" @click="action('update', { pinned: !s.pinned })">{{ s.pinned ? '取消常驻' : '保持常驻' }}</button>
          <button role="menuitem" tabindex="-1" :disabled="!writable" @click="action('update', { archived: !s.archived })">{{ s.archived ? '恢复到列表' : '归档会话' }}</button>
          <button role="menuitem" tabindex="-1" v-if="s.mode === 'chat'" :disabled="!canEdit || working" @click="edit">模型与权限</button>
          <button role="menuitem" tabindex="-1" v-if="s.mode === 'terminal' && !s.pid && !s.nativeId && caps.includes('history')" :disabled="!connected" @click="switchMode(s)"><MessageSquare />选择原生历史续聊</button>
          <button role="menuitem" tabindex="-1" v-else-if="caps.includes('chat') && caps.includes('terminal')" :disabled="!allowed?.mode" @click="switchMode(s)">
            <SquareTerminal v-if="s.mode === 'chat'" /><MessageSquare v-else />{{ s.mode === 'chat' ? '切换到原生终端' : s.pid ? '结束进程后可切回聊天' : '切换到聊天' }}
          </button>
          <template v-if="s.mode === 'chat' && (caps.includes('compact') || caps.includes('rollback'))">
            <div class="menu-caption">原生会话 · 影响 CLI</div>
            <button role="menuitem" tabindex="-1" v-if="caps.includes('compact')" :disabled="!allowed?.compact" @click="ask('compact')">压缩上下文</button>
            <button role="menuitem" tabindex="-1" v-if="caps.includes('rollback')" :disabled="!allowed?.rollback" @click="ask('rollback')">回退对话</button>
            <hr class="line" />
          </template>
          <button role="menuitem" tabindex="-1" :disabled="!allowed?.end" class="danger" @click="ask('end')">结束进程</button>
          <button role="menuitem" tabindex="-1" :disabled="!allowed?.delete" class="danger" @click="ask('delete')">删除网页记录</button>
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
    <div v-else-if="!trusted && !machine?.loading" class="note warning row spread">续聊前需要确认工作目录的信任状态<button class="btn small" :disabled="working" @click="ask('trust')">核对目录</button></div>
    <div v-else-if="s.claudeFork && !s.pid" class="note" role="status">已保留复制时的对话。首次发送会创建独立的 Claude Code 会话，此前请保留原生历史。</div>
    <div v-else-if="s.agent === 'pi' && s.mode === 'chat' && !s.pid" class="note warning" role="status">{{ piPermissions }}<span v-if="s.nativeId">续聊前请先退出使用该会话的其他 Pi 进程。</span></div>
    <div v-else-if="s.agent === 'opencode' && s.mode === 'chat' && !s.pid && s.nativeId" class="note warning" role="status">续聊前请先退出使用同一会话的其他 OpenCode 进程。</div>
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
          <button v-if="first" class="earlier btn small" @click="loadEarlier">加载更早消息（还有 {{ first }} 条）</button>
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
                <button class="icon" :title="copied === msg.id ? '已复制' : '复制消息'" :aria-label="copied === msg.id ? '已复制' : '复制消息'" @click="copyMessage(msg)">
                  <Check v-if="copied === msg.id" class="success" /><Copy v-else />
                </button>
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
      <div v-if="!bottom" class="jump"><button class="btn small" @click="jump"><ChevronDown />{{ s.approvals.length ? '查看待处理请求' : '回到底部' }}<span v-if="unseen" class="badge" role="status">{{ unseen }} 条新消息</span></button></div>
      <details v-if="features.length" class="features">
        <summary class="row"><Box />工具与扩展<ChevronDown /></summary>
        <p v-for="[label, list] of features" :key="label"><strong>{{ label }}</strong> {{ list.join(' · ') }}</p>
      </details>
      <div class="usage row muted small">
        <span class="turn-count"
          :title="partialTurns ? `用户 ${turnCount} 轮 · 已知助手 ${assistantTurns} 轮（含工具调用）· 合计 ${totalTurns} 轮，旧版接入端或缓存可能缺少部分历史` : `用户 ${turnCount} 轮 · 助手 ${assistantTurns} 轮（含工具调用）· 合计 ${totalTurns} 轮`"
          :aria-label="`用户 ${turnCount} 轮，${partialTurns ? '已知' : ''}助手 ${assistantTurns} 轮，总计 ${totalTurns} 轮`"
        >对话 {{ turnCount }}/{{ totalTurns }} 轮 · 助手 {{ assistantTurns }}</span>
        <span v-if="s.usage?.total" class="grow" :title="usageTitle">输入 {{ tokens(s.usage.input) }} · 输出 {{ tokens(s.usage.output) }} · 合计 {{ tokens(s.usage.total) }} Token<span v-if="s.usage.context"> · 窗口 {{ tokens(s.usage.context) }}</span><span v-if="tokenSpeed"> · {{ tokenSpeed }}</span></span>
        <span v-if="contextPercent != null" class="context-meter" :class="contextPercent >= 95 ? 'danger' : contextPercent >= 80 ? 'warning' : 'accent'"
          role="progressbar" aria-label="上下文窗口占比" :aria-valuenow="Math.min(100, Number(contextPercent.toFixed(1)))" :title="`当前上下文 Token / 上下文窗口：${contextPercent.toFixed(1)}%`">
          <i :style="{ width: Math.min(100, contextPercent) + '%' }" />
        </span>
      </div>
      <Composer v-if="!s.forkPending" ref="composer" :session="s" :host-id="hostId" :active="active" :visible="visible ?? active" :trusted="!!trusted" :enabled="writable && trusted && !rollingBack" :can-edit="canEdit && !working" @edit="edit" />
    </template>
    <TerminalView v-else :host-id="hostId" :session="s" :content="terminal" :offset="terminalOffset" :reset="reset" :active="active" :loaded="loaded" />
  </div>
  <div v-else class="empty"><p>{{ error || (machine?.loading ? '正在同步会话…' : '此会话已不可用') }}</p><button class="btn small" :disabled="!connected || loading" @click="sync">重新同步</button></div>
  <Modal v-if="pending && s" :title="dialogs[pending.kind].title" :busy="working" @close="pending = undefined">
    <div class="stack request">
      <label v-if="pending.kind === 'rename'" class="field">会话名称
        <input class="control" autofocus v-model="newTitle" :disabled="working" @keydown.enter="!$event.isComposing && confirmRequest()" />
      </label>
      <template v-else-if="pending.kind === 'trust'">
        <p>允许 {{ s.agent }} 在以下目录运行，使用本机权限并加载项目配置？</p>
        <div class="box">{{ host(hostId)?.name }}<p class="mono" dir="ltr">{{ pending.cwd }}</p></div>
      </template>
      <template v-else>
        <strong>{{ s.title }}</strong>
        <template v-if="pending.kind === 'rollback'">
          <label class="field">回退最近几轮对话？
            <input class="control" type="number" min="1" max="100" step="1" inputmode="numeric" autofocus v-model="revertTurns" :disabled="working" />
          </label>
          <p v-if="!validTurns" class="danger small">请输入 1 至 100 之间的整数。</p>
        </template>
        <p :class="{ 'note warning': pending.kind === 'rollback' }">{{ dialogs[pending.kind].detail }}</p>
      </template>
      <p v-if="stale && !working" class="note warning">会话状态已变化，请关闭后重新核对。</p>
    </div>
    <template #actions>
      <button class="btn" :disabled="working" @click="pending = undefined">取消</button>
      <button class="btn" :class="['rollback', 'end', 'delete'].includes(pending.kind) ? 'danger' : 'primary'" :disabled="!canConfirm" @click="confirmRequest">
        <LoaderCircle v-if="working" class="spin" />{{ dialogs[pending.kind].submit }}
      </button>
    </template>
  </Modal>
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
      <p v-if="s.agent === 'opencode'" class="small muted">{{ opencodePermissions }}</p>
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
.earlier { align-self: center; color: var(--muted); }
.request { overflow-wrap: anywhere; }
.request .mono { white-space: pre-wrap; }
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
@media (hover: hover) and (pointer: fine) and (min-width: 761px) {
  html:not([data-touch]) article:not(:hover):not(:focus-within) .message-meta { opacity: .38; }
}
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
.context-meter { width: clamp(28px, 8cqw, 56px); height: 4px; flex: none; background: var(--border); border-radius: 2px; overflow: hidden; }
.context-meter i { display: block; height: 100%; background: currentColor; border-radius: inherit; }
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
  .session-bar .quick-create span, .session-bar .pin { display: none; }
  .session-bar .quick-create { min-width: 34px; padding: 0; }
  .session-bar .icon { width: 34px; height: 34px; }
}
@container session (max-height: 350px) {
  .features, .usage { display: none; }
  .session-panel > .note { max-height: 25cqh; overflow: auto; }
}
html[data-keyboard][data-compact] .session-panel:focus-within > .session-bar { display: none; }
</style>
