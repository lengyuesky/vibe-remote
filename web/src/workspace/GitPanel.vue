<script setup lang="ts">
import { computed, onActivated, onBeforeUnmount, onDeactivated, ref } from 'vue'
import {
  ArrowUp, Check, ChevronDown, ChevronRight, FileText, FolderGit2, GitBranch, GitCommitHorizontal,
  GitFork, LoaderCircle, Minus, Plus, RefreshCw, ShieldCheck, Trash2,
} from 'lucide-vue-next'
import { rpc } from '../bridge'
import { confirmDialog } from '../dialog'
import { host, loadProjects, machines } from '../catalog'
import Modal from '../components/Modal.vue'
import { alertUser, basename, errorText, prefs } from '../ui'
import { join } from './files'
import type { Project, WorkspaceDoc } from './types'

interface Change { file: string; index: string; work: string }
interface Changes { repo: boolean; branch: string; origin?: string; head: string; indexVersion: string; files: Change[]; hidden: number }
interface Tree { path: string; branch?: string; main: boolean; locked: boolean }
const props = defineProps<{ hostId: string; path: string }>()
const emit = defineEmits<{ open: [doc: WorkspaceDoc]; added: [project: Project]; removed: [path: string] }>()
const project = computed(() => machines[props.hostId]?.projects.find(p => p.path === props.path))
const status = ref<Changes>()
const trusted = computed(() => !!project.value?.trusted && !project.value.missing)
const loading = ref(false)
const running = ref(false)
const error = ref('')
const message = ref('')
const trees = ref<Tree[]>([])
const branches = ref<string[]>([])
const branch = ref('')
const target = ref('')
const base = ref('HEAD')
const newBranch = ref(false)
const modal = ref<'branch' | 'worktree'>()
const modalError = ref('')
const openTrees = ref(false)
const changes = computed(() => status.value?.files || [])
const staged = computed(() => changes.value.filter(c => ![' ', '?'].includes(c.index)))
const unstaged = computed(() => changes.value.filter(c => c.work !== ' '))
const groups = computed(() => [
  { staged: true, title: '已暂存', action: '取消暂存', entries: staged.value },
  { staged: false, title: '工作区变更', action: '暂存', entries: unstaged.value },
])
const color: Record<string, string> = { M: 'warning', A: 'success', '?': 'success', D: 'danger', U: 'danger' }
const labels: Record<string, string> = { M: '修改', A: '新增', '?': '未跟踪', D: '删除', U: '冲突', T: '类型变化' }
function call<T = unknown>(name: string, args: Record<string, unknown> = {}) {
  return rpc<T>(props.hostId, name, { ...args, path: props.path })
}

let active = false
let timer = 0
let revision = 0
async function sync(reason: 'manual' | 'action' | 'poll' | 'activate' = 'poll') {
  if (!trusted.value) return
  // 切回面板时可以替换上一次读取。写操作尚未完成时则等待操作结束后再读取。
  if (loading.value ? reason !== 'activate' : running.value && reason !== 'action') return
  const request = ++revision
  loading.value = true
  try {
    const result = await call<Changes>('git.status')
    if (request !== revision) return
    status.value = result
    if (result.repo && openTrees.value) {
      const list = await call<Tree[]>('git.worktree.list')
      if (request !== revision) return
      trees.value = list
    }
    if (reason === 'manual') error.value = ''
  } catch (e) {
    if (request === revision) {
      error.value = errorText(e)
      status.value = undefined
    }
  } finally {
    if (request === revision) loading.value = false
  }
}

async function run(action: () => Promise<void>) {
  if (running.value) return
  running.value = true
  ++revision
  loading.value = false
  error.value = ''
  modalError.value = ''
  try {
    await action()
    modal.value = undefined
  } catch (e) {
    if (modal.value) modalError.value = errorText(e)
    else error.value = errorText(e)
  } finally {
    // A following operation must use the new HEAD and index after a commit or stage.
    if (active) await sync('action')
    running.value = false
  }
}

async function trust() {
  if (!await confirmDialog('允许在以下项目使用 Git 和 Agent？\n\n' + host(props.hostId)?.name + '\n' + props.path + '\n\n项目中的 Hooks 等本地工具可按主机用户权限运行。',
    { title: '信任项目', confirmText: '信任项目' })) return
  run(async () => {
    await call('project.trust')
    await loadProjects(props.hostId)
  })
}
function showFile(file: string, kind: 'file' | 'diff', inIndex = false) {
  emit('open', { project: props.path, path: join(props.path, file), name: basename(file), kind, file,
    staged: kind === 'diff' ? inIndex : undefined })
}
async function stage(files: Change[], undo: boolean) {
  if (prefs.gitConfirmStage) {
    const action = undo ? '取消暂存' : '暂存'
    const question = [action + '以下 ' + files.length + ' 项？', props.path, '', ...files.map(c => c.file)]
    if (!await confirmDialog(question.join('\n'), { title: action + '变更', confirmText: action })) return
  }
  run(async () => { await call(undo ? 'git.unstage' : 'git.stage', { files: files.map(c => c.file) }) })
}
function commitShortcut(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229 || !(event.metaKey || event.ctrlKey)) return
  event.preventDefault()
  if (!event.repeat) commit()
}
async function commit() {
  const { branch, indexVersion, hidden } = status.value || {}
  const note = message.value.trim()
  if (!branch || !indexVersion || hidden || !note || !staged.value.length) return
  const question = ['提交到 ' + branch + '？', props.path, '', note, '', ...staged.value.map(c => c.file)]
  if (!await confirmDialog(question.join('\n'), { title: '提交变更', confirmText: '提交' })) return
  run(async () => {
    await call('git.commit', { branch, indexVersion, message: note, confirm: true })
    message.value = ''
    alertUser('已提交到 ' + branch)
  })
}
async function push() {
  const { branch, origin, head } = status.value || {}
  if (!origin || !branch || !head) return
  if (!await confirmDialog('推送 ' + head.slice(0, 12) + ' 到 origin/' + branch + '？\n\n' + props.path + '\n' + origin,
    { title: '推送提交', confirmText: '推送' })) return
  run(async () => {
    await call('git.push', { branch, head, origin, confirm: true })
    alertUser('已推送到 origin/' + branch)
  })
}
async function showBranches() {
  try {
    branches.value = await call<string[]>('git.branches')
    branch.value = status.value?.branch || ''
    newBranch.value = false
    modalError.value = ''
    modal.value = 'branch'
  } catch (e) { error.value = errorText(e) }
}
function switchBranch() {
  if (!branch.value || (!newBranch.value && branch.value === status.value?.branch)) return
  run(async () => {
    await call('git.switch', { branch: branch.value, create: newBranch.value, confirm: true })
    alertUser('已切换到 ' + branch.value)
  })
}
function showTree() {
  branch.value = ''
  base.value = 'HEAD'
  target.value = props.path + '-'
  modalError.value = ''
  modal.value = 'worktree'
}
function addTree() {
  if (!target.value || !branch.value) return
  run(async () => {
    const project = await call<Project>('git.worktree.add', { branch: branch.value, target: target.value, base: base.value })
    emit('added', project)
  })
}
function openTree(tree: Tree) {
  run(async () => { emit('added', await rpc<Project>(props.hostId, 'project.add', { path: tree.path })) })
}
async function removeTree(tree: Tree) {
  if (!await confirmDialog('删除以下工作树目录？分支仍会保留。\n\n' + tree.path + '\n' + (tree.branch || '分离的 HEAD'),
    { title: '删除工作树', confirmText: '删除', danger: true })) return
  run(async () => {
    await call('git.worktree.remove', { target: tree.path, confirm: true })
    emit('removed', tree.path)
  })
}
function stopSync() {
  active = false
  clearInterval(timer)
}
onActivated(() => {
  active = true
  sync('activate')
  timer = window.setInterval(() => {
    if (prefs.gitRefresh === 'auto' && !document.hidden && !modal.value) sync()
  }, 4000)
})
onDeactivated(stopSync)
onBeforeUnmount(stopSync)
</script>

<template>
  <section class="git">
    <p class="note error" v-if="error" role="alert">{{ error }}</p>
    <div v-if="!trusted" class="empty">
      <ShieldCheck /><strong class="project-path">{{ path }}</strong>
      <p>确认项目信任后可使用 Git 与 Agent。</p>
      <button class="btn" :disabled="running" @click="trust">核对项目信任</button>
    </div>
    <div v-else-if="!status && loading" class="empty"><LoaderCircle class="spin" />读取变更…</div>
    <div v-else-if="!status?.repo" class="empty">
      <FolderGit2 /><p>{{ status ? '当前项目根目录没有 Git 仓库' : '无法读取仓库状态' }}</p>
      <button class="btn small" @click="sync('manual')"><RefreshCw />刷新</button>
    </div>
    <template v-else>
      <header class="row">
        <button class="row grow select-branch" :disabled="running" title="切换或新建分支" @click="showBranches">
          <GitBranch class="accent" /><strong class="ellipsis">{{ status.branch || '分离的 HEAD' }}</strong><ChevronDown class="subtle" />
        </button>
        <button class="icon" title="刷新变更" aria-label="刷新变更" :disabled="loading || running" @click="sync('manual')"><RefreshCw :class="{ spin: loading || running }" /></button>
        <button class="icon" :title="status.origin ? '推送到 ' + status.origin : '未找到可用的 origin'" aria-label="推送当前分支" :disabled="running || !status.origin || !status.branch || !status.head" @click="push"><ArrowUp /></button>
      </header>
      <div class="commit">
        <textarea class="control" v-model="message" rows="2" placeholder="输入提交说明" aria-label="提交说明" :disabled="running" @keydown.enter="commitShortcut" />
        <button class="btn primary" :disabled="running || !staged.length || !message.trim() || !status.branch || !!status.hidden" @click="commit">
          <GitCommitHorizontal />提交{{ staged.length ? '已暂存的 ' + staged.length + ' 项' : '' }}
        </button>
      </div>
      <section class="group">
        <div class="row group-head">
          <button class="row grow" :aria-expanded="openTrees" @click="openTrees = !openTrees; sync()">
            <ChevronDown v-if="openTrees" /><ChevronRight v-else />工作树
          </button>
          <button class="icon" title="新建工作树" aria-label="新建工作树" :disabled="running" @click="showTree"><GitFork /></button>
        </div>
        <template v-if="openTrees">
          <div class="row tree" v-for="tree in trees" :key="tree.path">
            <button class="grow" :title="tree.path" :disabled="running || tree.path === path" @click="openTree(tree)">
              <span class="row"><Check v-if="tree.path === path" class="accent" /><span class="ellipsis">{{ tree.branch || 'HEAD' }}</span></span>
              <span class="ellipsis small muted">{{ tree.path }}</span>
            </button>
            <button class="icon danger" title="删除工作树" aria-label="删除工作树" :disabled="running" v-if="!tree.main && !tree.locked && tree.path !== path" @click="removeTree(tree)"><Trash2 /></button>
          </div>
        </template>
      </section>
      <p v-if="status.hidden" class="note warning">有 {{ status.hidden }} 个路径无法安全展示，请在主机上检查。</p>
      <div v-if="!changes.length" class="empty"><Check class="success" /><p>工作区干净</p></div>
      <section v-for="group in groups" :key="group.title" class="group" v-show="group.entries.length">
        <div class="group-head row">
          <span class="grow">{{ group.title }} · {{ group.entries.length }}</span>
          <button class="icon" :title="group.action + '全部'" :aria-label="group.action + '全部'" :disabled="running || group.entries.length > 500" @click="stage(group.entries, group.staged)"><Minus v-if="group.staged" /><Plus v-else /></button>
        </div>
        <div v-for="item in group.entries" :key="item.file" class="row item">
          <button class="row grow file" :title="item.file + ' · 查看差异'" @click="showFile(item.file, 'diff', group.staged)">
            <span class="state mono" :class="color[group.staged ? item.index : item.work]" :title="labels[group.staged ? item.index : item.work]">{{ group.staged ? item.index : item.work }}</span>
            <span class="ellipsis" dir="auto">{{ item.file }}</span>
          </button>
          <button class="icon" title="打开文件" aria-label="打开文件" :disabled="item.work === 'D' || item.index === 'D'" @click="showFile(item.file, 'file')"><FileText /></button>
          <button class="icon" :title="group.action" :aria-label="group.action + ' ' + item.file" :disabled="running" @click="stage([item], group.staged)"><Minus v-if="group.staged" /><Plus v-else /></button>
        </div>
      </section>
    </template>
  </section>
  <Modal v-if="modal" :title="modal === 'branch' ? '切换分支' : '新建工作树'" :busy="running" @close="modal = undefined">
    <div class="stack">
      <p class="small muted project-path">{{ path }} · {{ status?.branch || 'HEAD' }}</p>
      <label class="check" v-if="modal === 'branch'"><input type="checkbox" v-model="newBranch" @change="branch = newBranch ? '' : status?.branch || ''" />创建新分支</label>
      <label class="field">分支名称
        <select v-if="modal === 'branch' && !newBranch" class="control" v-model="branch" :disabled="running"><option v-for="item in branches" :key="item">{{ item }}</option></select>
        <input v-else class="control" v-model.trim="branch" :disabled="running" placeholder="feature/example" autocapitalize="off" autocorrect="off" spellcheck="false" />
      </label>
      <template v-if="modal === 'worktree'">
        <label class="field">起始提交或分支<input class="control" v-model.trim="base" :disabled="running" placeholder="HEAD" autocapitalize="off" autocorrect="off" spellcheck="false" /></label>
        <label class="field">工作树完整路径<input class="control" v-model.trim="target" :disabled="running" autocapitalize="off" autocorrect="off" spellcheck="false" /></label>
        <p class="muted small">新目录须位于授权范围内。工作树从选定提交创建，当前目录的本地修改会留在原处。</p>
      </template>
      <p v-else-if="changes.length" class="note warning">当前工作区有 {{ changes.length }} 个文件发生变化，切换分支时 Git 可能会一并带入本地修改。</p>
      <p v-if="modalError" class="note error">{{ modalError }}</p>
    </div>
    <template #actions>
      <button class="btn" :disabled="running" @click="modal = undefined">取消</button>
      <button v-if="modal === 'branch'" class="btn primary" :disabled="running || !branch || (!newBranch && branch === status?.branch)" @click="switchBranch">确认切换</button>
      <button v-else class="btn primary" :disabled="running || !branch || !target" @click="addTree">创建并打开</button>
    </template>
  </Modal>
</template>

<style scoped>
.git { flex:1; min-height:0; overflow:auto; padding-bottom:20px; }
.project-path { overflow-wrap:anywhere; word-break:break-word; }
header { gap:2px; padding:7px; }
.select-branch { padding:6px; gap:6px; }
.select-branch:hover, .item:hover, .tree:hover { background:var(--hover); }
.commit { display:grid; padding:0 11px 12px; gap:8px; }
.commit textarea { min-height:54px; max-height:240px; }
.group { border-top:1px solid var(--border); padding:3px 5px 6px; }
.group-head { color:var(--muted); padding-left:8px; font-size:12px; font-weight:600; min-height:32px; }
.group-head .grow { text-align:left; gap:5px; }
.item { gap:0; font-size:12px; padding-left:4px; border-radius:6px; }
.file { min-height:30px; text-align:left; gap:4px; }
.file .state { width:19px; text-align:center; flex:none; }
.tree { padding:5px 4px 6px 12px; border-radius:6px; }
.tree button.grow { text-align:left; }
.tree button.grow:disabled { opacity:1; cursor:default; }
@media(max-width:760px) { .file { min-height:38px; font-size:14px; } }
html[data-touch] :is(.file, .select-branch, .group-head button.grow) { min-height:44px; font-size:14px; }
</style>
