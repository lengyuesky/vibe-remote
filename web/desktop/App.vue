<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  Activity, ArrowRight, Check, ChevronRight, CircleAlert, CircleCheck, CircleHelp,
  ClipboardPaste, Copy, ExternalLink, Fingerprint, Folder, History, Laptop, Link2,
  Download, LoaderCircle, Monitor, Pause, Play, Power, RefreshCw, Server, ShieldCheck, Unplug,
} from 'lucide-vue-next'
import AgentIcon from '../src/components/AgentIcon.vue'
import { agentNames } from '../src/groups'
import AccessEditor from './AccessEditor.vue'
import LinkArt from './LinkArt.vue'
import { desktop, phases, type Pairing, type State } from './bridge'

type View = 'overview' | 'permissions' | 'history' | 'pair' | 'updates'
const state = shallowRef<State>()
const config = computed(() => state.value?.config)
const phase = computed(() => state.value?.phase ?? 'loading')
const view = ref<View>('overview')
const content = ref<HTMLElement>()
const command = ref('')
const name = ref('')
const preview = ref<Pairing | null>(null)
const roots = ref<string[]>([])
const shell = ref(false)
const now = ref(Date.now())
const pending = ref(false)
const localError = ref('')
const notice = ref('')
const verify = ref(false)
const update = computed(() => state.value?.update)
const pairing = computed(() => view.value === 'pair' || (view.value === 'overview' && !config.value &&
  ['unpaired', 'starting', 'stopping'].includes(phase.value)))
const running = computed(() => ['online', 'starting', 'retrying', 'stopping'].includes(phase.value))
const locked = computed(() => pending.value || !!state.value?.working || !!update.value?.installing)
const canEdit = computed(() => phase.value === 'idle' && !locked.value)
const headings = { overview: '连接概览', permissions: '访问权限', history: '活动记录', pair: '重新配对', updates: '软件更新' }
const editing = computed(() => view.value === 'pair' || (!config.value && !!state.value &&
  !!(command.value || roots.value.length || shell.value || name.value !== state.value.hostname)) ||
  (view.value === 'permissions' && !!config.value && (shell.value !== config.value.shell ||
    JSON.stringify(roots.value) !== JSON.stringify(config.value.roots))))
watch(editing, value => desktop.editing(value))
const connected = computed(() => phase.value === 'online' || phase.value === 'retrying')
const stopDisabled = computed(() => phase.value === 'stopping' ||
  (update.value?.installing && !(update.value.ready && state.value?.activeTasks)))
const tasks = computed(() => {
  const s = state.value
  if (!s?.activeTasks) return ''
  return s.activityReason || (s.idleChats ? '' : '仍有任务或终端运行中')
})
const waitReason = computed(() => {
  if (editing.value) return '请先完成或取消正在编辑的设置。'
  if (phase.value === 'busy') return '请先停止其他接入端，再刷新状态。'
  if (phase.value === 'failed') return '未能读取配置，请刷新状态。'
  if (phase.value === 'loading') return '正在读取本机配置。'
  if (phase.value === 'starting') return '正在建立连接。'
  if (phase.value === 'stopping') return '正在断开连接。'
  if (state.value?.working) return '正在保存本机配置。'
  return tasks.value
})
const installHint = computed(() => {
  if (waitReason.value) return waitReason.value
  if (state.value?.idleChats) return `将自动释放 ${state.value.idleChats} 个空闲聊天进程，保留历史，重启后自动重连。`
  if (connected.value) return '安装前会自动断开连接，重启后自动重连。'
  return '安装完成后，桌面版将自动重启。'
})
const updateStatus = computed(() => {
  const u = update.value
  if ((u?.pending || u?.ready) && waitReason.value) return `等待更新 v${u.version}：${waitReason.value}`
  if (u?.ready && state.value?.idleChats) return `正在释放 ${state.value.idleChats} 个空闲聊天进程…`
  if (u?.ready && connected.value) return '正在断开连接，重启后将自动重连…'
  if (u?.ready) return '正在安装更新，完成后将自动重启…'
  if (u?.installing && connected.value) return '正在下载并校验安装包，安装后将自动重连…'
  if (u?.installing) return '正在下载并校验安装包，完成后将自动重启…'
  if (u?.checking) return '正在检查更新…'
  if (u?.error) return u.error
  if (u?.version) return '发现新版本 v' + u.version
  return u?.checkedAt ? '已是最新版本' : '尚未检查更新'
})

async function copyFingerprint() {
  const fingerprint = config.value?.fingerprint
  if (!fingerprint) return false
  if (navigator.clipboard) {
    try { await navigator.clipboard.writeText(fingerprint); return true } catch { /* 系统 WebView 可能限制剪贴板 */ }
  }
  const input = document.createElement('textarea')
  input.value = fingerprint
  document.body.appendChild(input)
  input.select()
  try {
    if (!document.execCommand('copy')) throw new Error()
    return true
  } finally { input.remove() }
}
const message = computed(() => localError.value || state.value?.error)
watch(message, text => {
  if (text && pairing.value) content.value?.scrollTo(0, 0)
}, { flush: 'post' })
const elapsed = computed(() => {
  const seconds = Math.max(0, Math.floor((now.value - (state.value?.since || now.value)) / 1000))
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(value => String(value).padStart(2, '0')).join(':')
})
const summary = computed(() => {
  switch (phase.value) {
    case 'idle': return '绑定已保存，连接后可在网页访问这台电脑。'
    case 'online': return (tasks.value ? '任务或终端运行中' : '已连接服务端') + ' · ' + elapsed.value
    case 'busy': return '请先停止命令行或后台接入端，再刷新状态。'
    case 'retrying': {
      const seconds = Math.max(0, Math.ceil(((state.value?.retryAt || 0) - now.value) / 1000))
      return seconds ? seconds + ' 秒后自动重试，详见活动记录。' : '正在尝试恢复连接…'
    }
    case 'starting': return '正在与服务端建立连接…'
    case 'stopping': return '正在结束本机连接…'
    default: return ''
  }
})

let noticeTimer: number
function notify(text: string) {
  notice.value = text
  clearTimeout(noticeTimer)
  noticeTimer = window.setTimeout(() => { notice.value = '' }, 2400)
}

function editAccess() {
  roots.value = [...(config.value?.roots || [])]
  shell.value = config.value?.shell || false
}

function navigate(next: View) {
  localError.value = ''
  if (view.value === 'pair' && next !== 'pair') {
    command.value = ''
    preview.value = null
  }
  if (next === 'permissions') editAccess()
  if (next === 'pair') {
    roots.value = []
    shell.value = false
    command.value = ''
    name.value = config.value?.name || state.value?.hostname || ''
  }
  view.value = next
  content.value?.scrollTo(0, 0)
}

function applyState(value: State) {
  if (!name.value) name.value = value.hostname
  const previous = config.value
  state.value = value
  if (value.config && previous?.fingerprint !== value.config.fingerprint) {
    verify.value = value.phase === 'starting' || value.phase === 'stopping'
    command.value = ''
    preview.value = null
    navigate('overview')
  }
  if (!value.config && ['permissions', 'pair'].includes(view.value)) navigate('overview')
  // 也可能从托盘启动原绑定，此时不再显示重新配对表单。
  if (view.value === 'pair' && ['busy', 'online', 'retrying'].includes(value.phase)) navigate('overview')
  if (view.value === 'permissions' && (running.value || value.phase === 'busy' ||
    previous?.shell !== value.config?.shell || JSON.stringify(previous?.roots) !== JSON.stringify(value.config?.roots))) {
    editAccess()
  }
}

const unsubscribe = desktop.onChange(applyState)
desktop.snapshot().then(value => { if (!state.value) applyState(value) }).catch(() => {
  localError.value = '无法读取接入端状态，请重新打开应用。'
})
const timer = window.setInterval(() => { now.value = Date.now() }, 1000)
onUnmounted(() => { unsubscribe(); clearInterval(timer); clearTimeout(noticeTimer) })

watch(command, async text => {
  preview.value = null
  if (!text) return
  const parsed = await desktop.preview(text).catch(() => null)
  if (text === command.value) preview.value = parsed
})

async function perform(action: () => Promise<boolean>, success?: string) {
  if (pending.value) return false
  pending.value = true
  localError.value = ''
  try {
    const ok = await action()
    if (ok && success) notify(success)
    return ok
  } catch {
    localError.value = '操作未完成，请核对当前状态后重试。'
    return false
  } finally { pending.value = false }
}

async function connect() {
  if (!preview.value || !roots.value.length || locked.value) return
  if (!name.value.trim() || /\p{Cc}/u.test(name.value.trim()) || new TextEncoder().encode(name.value.trim()).length > 200) {
    localError.value = '主机名称不能包含控制字符，最长为 200 字节。'
    return
  }
  await perform(() => desktop.connect({
    name: name.value.trim(), command: command.value, roots: [...roots.value], shell: shell.value,
  }))
}
async function save() {
  const saved = await perform(() => desktop.configure({ roots: [...roots.value], shell: shell.value }), '访问权限已保存')
  if (saved) navigate('overview')
}
function time(value: number) {
  return new Date(value).toLocaleTimeString('zh-CN', { hour12: false })
}
</script>

<template>
  <div class="layout" data-testid="state" :data-phase="phase">
    <aside>
      <div class="brand"><img :src="'./icon-192.png'" alt=""><strong>Vibe Remote</strong></div>
      <nav aria-label="接入端">
        <button data-testid="overview" :aria-current="view === 'overview' || view === 'pair' ? 'page' : undefined" @click="navigate('overview')">
          <Monitor/>连接概览
        </button>
        <button data-testid="permissions" :disabled="!config" :aria-current="view === 'permissions' ? 'page' : undefined" @click="navigate('permissions')">
          <ShieldCheck/>访问权限
        </button>
        <button :aria-current="view === 'history' ? 'page' : undefined" @click="navigate('history')"><History/>活动记录</button>
        <button data-testid="updates" :aria-current="view === 'updates' ? 'page' : undefined" @click="navigate('updates')">
          <Download/>软件更新<span v-if="update?.version || update?.error" class="dot" :class="update.error ? 'warning' : 'info'"/>
        </button>
      </nav>
      <div class="tools" v-if="state?.tools.length">
        <h3>本机工具</h3>
        <div class="row tool" v-for="tool in state?.tools" :key="tool.name" :title="tool.path || '请检查本机安装和 PATH 环境变量'">
          <AgentIcon :id="tool.name"/><span class="grow">{{ agentNames[tool.name] || tool.name }}</span>
          <CircleCheck v-if="tool.path" class="found" aria-label="已找到"/>
          <span v-else class="missing">未找到</span>
        </div>
      </div>
      <div class="row version">
        <span class="grow">接入端 <span v-if="state?.version">v{{ state.version }}</span></span>
        <button class="icon" title="退出 Vibe Remote" aria-label="退出接入端" @click="desktop.quit"><Power/></button>
      </div>
    </aside>

    <main>
      <header class="row">
        <h1 class="grow">{{ headings[view] }}</h1>
        <span v-if="view !== 'overview' && view !== 'pair' && config" class="row connection"><i class="dot"/>{{ phases[phase] }}</span>
        <button v-if="view !== 'updates' && !running && phase !== 'busy' && phase !== 'failed'" class="icon" :disabled="locked"
          title="刷新状态" aria-label="刷新状态" @click="perform(desktop.refresh)"><RefreshCw :class="{ spin: locked }"/></button>
        <button v-if="config" class="button compact" @click="perform(desktop.openWorkbench)">打开工作台<ExternalLink/></button>
      </header>
      <div class="scroll" ref="content">
        <div class="page">
          <div data-testid="error" role="alert" v-if="message" class="row alert"><CircleAlert/>{{ message }}</div>
          <template v-if="view === 'updates' && state && update">
            <section class="section-title row">
              <span class="section-icon"><Download/></span>
              <div>
                <h2>Vibe Remote <span class="version-label">v{{ state.version }}</span></h2>
                <p>桌面界面和本机接入端会一起更新，保留现有绑定和授权目录。</p>
              </div>
            </section>
            <div class="box details updates">
              <div class="row">
                <RefreshCw v-if="update.checking || update.installing" class="spin"/>
                <CircleAlert v-else-if="update.error" class="failed"/>
                <CircleCheck v-else-if="update.checkedAt && !update.version" class="found"/>
                <RefreshCw v-else/>
                <span class="grow" role="status" data-testid="update-status">
                  <strong>{{ updateStatus }}</strong>
                  <small v-if="(update.pending || update.ready) && waitReason">等待条件解除后自动安装并重启{{ connected ? '，恢复当前连接' : '' }}。</small>
                  <small v-if="update.checkedAt">上次检查 {{ new Date(update.checkedAt).toLocaleString('zh-CN') }}</small>
                </span>
                <button class="button compact" data-testid="check-update" :disabled="update.checking || update.installing || update.pending" @click="perform(desktop.checkUpdate)">检查更新</button>
              </div>
              <label class="row">
                <Download/>
                <span class="grow"><strong>自动更新</strong>
                  <small>启动时和每 6 小时检查 GitHub 稳定版。校验后释放可续聊的空闲进程，等待任务和终端结束，再自动安装、重启并恢复原连接。</small>
                </span>
                <input type="checkbox" role="switch" aria-label="自动更新" class="toggle" data-testid="auto-update"
                  :checked="update.auto" :disabled="update.installing" @change="perform(() => desktop.autoUpdate(!update!.auto))">
              </label>
            </div>
            <div v-if="update.version && !update.installing && !update.pending" class="row actions">
              <p class="grow">{{ installHint }}</p>
              <button class="button primary" data-testid="install-update" :disabled="locked || update.checking || !!waitReason"
                @click="perform(desktop.installUpdate)">安装并重启</button>
            </div>
          </template>
          <template v-else-if="view === 'history'">
            <section class="section-title row">
              <span class="section-icon"><History/></span>
              <div><h2>本次运行</h2><p>最多保留 100 条，退出后清除。</p></div>
            </section>
            <div v-if="state?.history.length" class="box">
              <div v-for="(line,i) in state.history" :key="i" class="row log">
                <time>{{ time(line.time) }}</time><span class="dot" :class="line.kind"/><span class="grow">{{ line.text }}</span>
              </div>
            </div>
            <div class="empty" v-else><Activity/><strong>暂无活动</strong><p>连接和权限变更会显示在这里。</p></div>
          </template>

          <template v-else-if="view === 'permissions' && config">
            <section class="section-title row">
              <span class="section-icon"><ShieldCheck/></span>
              <div>
                <h2>本机访问范围</h2>
                <p>授权目录限制网页文件操作。各智能体沿用本机权限和沙箱设置，Pi 默认不逐次请求审批。</p>
              </div>
            </section>
            <div v-if="phase !== 'idle'" class="row info">
              <CircleHelp/>{{ phase === 'busy' ? '其他接入端正在运行，请停止后在概览中刷新。' : '先断开连接，再修改访问权限。' }}
              <button v-if="running" class="link" :disabled="stopDisabled" @click="perform(desktop.stop)">断开连接</button>
            </div>
            <AccessEditor v-model:roots="roots" v-model:shell="shell" :disabled="!canEdit" @error="localError = $event"/>
            <p v-if="config.programs.length">保留命令行版登记的额外程序：{{ config.programs.join('、') }}</p>
            <div class="row actions">
              <button class="link" :disabled="!canEdit" @click="navigate('pair')"><Link2/>重新配对</button>
              <span class="grow"/>
              <button class="button" @click="navigate('overview')">返回概览</button>
              <button data-testid="save-access" class="button primary" :disabled="!canEdit || !roots.length" @click="save">保存权限</button>
            </div>
          </template>

          <form v-else-if="pairing" @submit.prevent="connect">
            <div class="banner intro">
              <div class="banner-text"><h2>{{ config ? '连接新的工作台' : '接入这台电脑' }}</h2>
                <p>在工作台点「添加主机」，复制完整的接入命令。<br>配对码仅可使用一次，请在网页倒计时结束前接入。</p>
              </div>
              <LinkArt/>
            </div>
            <div class="fields">
              <label class="grow">接入命令
                <span class="field"><ClipboardPaste/>
                  <input type="password" autocomplete="off" spellcheck="false" maxlength="4096" data-testid="pair-command"
                    v-model="command" :disabled="locked" placeholder="粘贴 vibe-client connect …">
                </span>
              </label>
              <label class="host">主机名称
                <span class="field"><Laptop/><input v-model="name" maxlength="200" :disabled="locked" placeholder="这台电脑的名称"></span>
              </label>
            </div>
            <p class="preview" v-if="preview"><Check/>{{ preview.url }} <span>站点指纹</span><code>{{ preview.verify }}</code></p>
            <p class="preview invalid" v-else-if="command">请粘贴网页生成的完整命令，保留配对码和指纹，不要添加参数。</p>
            <AccessEditor v-model:roots="roots" v-model:shell="shell" :disabled="locked" @error="localError = $event"/>
            <div class="row actions">
              <button type="button" v-if="config && !running" class="button" @click="navigate('overview')">取消</button>
              <span class="grow"/>
              <button type="button" v-if="running" class="button" :disabled="stopDisabled" @click="perform(desktop.stop)">取消连接</button>
              <button type="submit" data-testid="pair-submit" class="button primary" :disabled="!preview || !roots.length || !name.trim() || locked || running">
                <LoaderCircle class="spin" v-if="running"/>{{ running ? '正在配对' : '配对并连接' }}<ArrowRight v-if="!running"/>
              </button>
            </div>
          </form>

          <div v-else-if="phase === 'loading' || phase === 'failed'" class="empty">
            <LoaderCircle class="spin" v-if="phase === 'loading'"/><Unplug v-else/>
            <strong>{{ phases[phase] }}</strong>
            <button v-if="phase === 'failed'" class="button" data-testid="refresh" @click="perform(desktop.refresh)">重新读取</button>
          </div>

          <template v-else>
            <section class="banner hero">
              <div class="banner-text">
                <h2 aria-live="polite"><span class="dot"/>{{ phases[phase] }}</h2>
                <p>{{ summary }}</p>
                <button v-if="phase === 'busy'" class="button primary" data-testid="refresh" :disabled="locked" @click="perform(desktop.refresh)"><RefreshCw/>刷新状态</button>
                <button v-else-if="phase === 'idle'" class="button primary" data-testid="start" :disabled="locked" @click="perform(desktop.start)"><Play/>开始连接</button>
                <button v-else class="button" data-testid="stop" :disabled="stopDisabled" @click="perform(desktop.stop)"><Pause/>断开连接</button>
              </div>
              <LinkArt/>
            </section>
            <section v-if="config">
              <h3>主机信息</h3>
              <div class="box details">
                <div class="row"><Laptop/><span>主机名称</span><strong class="selectable">{{ config.name }}</strong></div>
                <div class="row"><Server/><span>服务端</span><span class="selectable">{{ config.url }}</span></div>
                <div class="row"><Fingerprint/><span>主机指纹</span><code class="selectable" data-testid="host-fingerprint">{{ config.fingerprint }}</code>
                  <button class="icon" title="复制指纹" aria-label="复制指纹" @click="perform(copyFingerprint, '主机指纹已复制')"><Copy/></button>
                </div>
                <div v-if="verify" class="row verify"><ShieldCheck/>请在网页核对主机指纹，一致后确认配对。<button class="link" @click="verify = false">知道了</button></div>
                <button class="row access-link" @click="navigate('permissions')">
                  <Folder/><span>访问权限</span><div class="grow">{{ config.roots.length }} 个目录<span class="separator">·</span>普通 Shell {{ config.shell ? '已开启' : '已关闭' }}</div><ChevronRight/>
                </button>
              </div>
            </section>
            <p class="tray-note" v-if="state?.tray"><CircleHelp/>关闭窗口后，接入端会留在菜单栏或系统托盘。选择「退出」可结束运行。</p>
          </template>
        </div>
      </div>
      <div role="status" v-if="notice" class="toast"><Check/>{{ notice }}</div>
    </main>
  </div>
</template>
