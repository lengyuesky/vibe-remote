<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import {
  Archive, Database, Download, HardDrive, History, Laptop, Paperclip, RefreshCw, RotateCcw,
  Sparkles, Trash2, Upload,
} from 'lucide-vue-next'
import { cache, cached, rpc, state } from '../bridge'
import { host, hosts, online } from '../catalog'
import { view } from '../bench'
import { confirmDialog } from '../dialog'
import type { HostInfo, HostStorage, HostStorageMaintainResult } from '../groups'
import { exportPreferences, importPreferences } from '../preferences'
import { cacheCategories, clearCategory, measureCache, type CacheCategory } from '../secure'
import { alertUser, bytes, date, report } from '../ui'

const tab = ref<'host' | 'browser'>(hosts.value.length ? 'host' : 'browser')
const selectedHost = ref(view.settingsHostId || view.hostId || '')
const currentHost = computed(() => host(selectedHost.value))
const hostOnline = computed(() => !!selectedHost.value && online(selectedHost.value))

const storage = ref<HostStorage | null>(null)
const legacy = ref<HostInfo | null>(null)
const hostLoading = ref(false)
const hostBusy = ref(false)
const hostNotice = ref('')
const isSnapshot = ref(false)
const pruneScope = ref<'older30d' | 'older7d' | 'inactive'>('older30d')

const storageCacheKey = (id: string) => 'storage/host/' + id

watch(hosts, list => {
  if (view.settingsHostId && list.some(h => h.id === view.settingsHostId)) {
    selectedHost.value = view.settingsHostId
    tab.value = 'host'
    view.settingsHostId = ''
    return
  }
  if (!list.some(h => h.id === selectedHost.value)) {
    selectedHost.value = (list.find(h => h.ready) || list[0])?.id || ''
  }
}, { immediate: true })

watch(() => view.settingsHostId, target => {
  if (target && host(target)) {
    selectedHost.value = target
    tab.value = 'host'
    view.settingsHostId = ''
  }
})

let loadSeq = 0
async function loadHostStorage(silent = false) {
  const id = selectedHost.value
  const seq = ++loadSeq
  hostNotice.value = ''
  if (!id) {
    storage.value = null
    legacy.value = null
    isSnapshot.value = false
    return
  }
  const snap = await cached<HostStorage>(storageCacheKey(id)).catch(() => null)
  if (seq !== loadSeq) return
  if (!online(id)) {
    storage.value = snap
    legacy.value = null
    isSnapshot.value = !!snap
    return
  }
  if (snap && !storage.value) {
    storage.value = snap
    isSnapshot.value = true
  }
  hostLoading.value = true
  try {
    const data = await rpc<HostStorage>(id, 'host.storage')
    if (seq !== loadSeq) return
    storage.value = data
    legacy.value = null
    isSnapshot.value = false
    cache(storageCacheKey(id), data).catch(() => {})
  } catch (err) {
    if (seq !== loadSeq) return
    // 连接旧版接入端时平滑降级到 host.info 摘要与基础清理。
    try {
      const info = await rpc<HostInfo>(id, 'host.info')
      if (seq !== loadSeq) return
      legacy.value = info
      storage.value = null
      isSnapshot.value = false
      hostNotice.value = '此主机接入端版本较早，升级后可查看完整磁盘存储分布与分项维护。'
    } catch {
      if (seq !== loadSeq) return
      if (!silent) report(err)
      if (snap) {
        storage.value = snap
        isSnapshot.value = true
      }
    }
  } finally {
    if (seq === loadSeq) hostLoading.value = false
  }
}

watch([selectedHost, hostOnline], () => { loadHostStorage(true) }, { immediate: true })

const segmentList = computed(() => {
  const s = storage.value
  if (!s) return []
  const total = Math.max(1, s.totalBytes)
  const items = [
    { key: 'sessions', label: '会话消息库', color: 'var(--accent)', value: s.segments.sessions },
    { key: 'attachments', label: '临时附件', color: 'var(--warning)', value: s.segments.attachments },
    { key: 'runtime', label: '回执与工作区库', color: 'var(--success)', value: s.segments.runtime },
    { key: 'memoryCache', label: '内存缓存', color: '#8b5cf6', value: s.segments.memoryCache },
  ]
  return items.map(item => ({
    ...item,
    pct: s.totalBytes > 0 ? Math.max(item.value > 0 ? 2 : 0, (item.value / total) * 100) : 0,
  }))
})

const sqliteReclaimable = computed(() => {
  const d = storage.value?.databases
  if (!d) return 0
  return d.agents.walBytes + d.agents.freelistBytes
    + d.host.walBytes + d.host.freelistBytes
    + d.workspace.walBytes + d.workspace.freelistBytes
})

const pruneTarget = computed(() => {
  const s = storage.value?.sessions
  if (!s) return { sessions: 0, messages: 0, label: '' }
  if (pruneScope.value === 'older30d') {
    return { sessions: s.cleanableOlder30d, messages: s.cleanableOlder30dMessages, label: '30 天前的非活跃会话' }
  }
  if (pruneScope.value === 'older7d') {
    return { sessions: s.cleanableOlder7d, messages: s.cleanableOlder7dMessages, label: '7 天前的非活跃会话' }
  }
  return { sessions: s.cleanableInactive, messages: s.cleanableInactiveMessages, label: '全部非活跃会话' }
})

async function runMaintain(
  action: string,
  params: Record<string, unknown>,
  confirm: { title: string; message: string; confirmText: string; danger?: boolean },
  formatResult: (summary: Record<string, number | boolean>) => string,
) {
  if (!selectedHost.value || !hostOnline.value || !state.admin || hostBusy.value) return
  if (!await confirmDialog(confirm.message, {
    title: confirm.title,
    confirmText: confirm.confirmText,
    danger: confirm.danger !== false,
  })) return
  hostBusy.value = true
  try {
    const res = await rpc<HostStorageMaintainResult>(selectedHost.value, 'host.storage.maintain', { action, ...params })
    if (res?.storage) {
      storage.value = res.storage
      isSnapshot.value = false
      cache(storageCacheKey(selectedHost.value), res.storage).catch(() => {})
    } else {
      await loadHostStorage(true)
    }
    alertUser(formatResult(res?.summary || {}))
  } catch (err) {
    report(err)
  } finally {
    hostBusy.value = false
  }
}

async function clearLegacyCache() {
  if (!selectedHost.value || !hostOnline.value || !state.admin || hostBusy.value) return
  if (!await confirmDialog('清理这台主机的历史索引缓存和已结束的终端输出？已到回收时间的空闲聊天会释放进程。原生历史和会话记录会保留。',
    { title: '清理主机缓存', confirmText: '清理', danger: true })) return
  hostBusy.value = true
  try {
    await rpc(selectedHost.value, 'agent.clearCache')
    alertUser('已清理主机缓存')
    await loadHostStorage(true)
  } catch (err) { report(err) }
  finally { hostBusy.value = false }
}

function clearMemoryCache() {
  runMaintain(
    'clearCache',
    {},
    {
      title: '清理内存缓存与空闲回收',
      message: '清理这台主机的历史索引缓存和已结束终端回放，并回收已到期的空闲聊天进程？会话消息与原生历史不受影响。',
      confirmText: '清理',
    },
    s => `已清理 ${bytes(Number(s.freedBytes || 0))} 缓存` + (s.releasedIdle ? `，回收 ${s.releasedIdle} 个空闲进程` : ''),
  )
}

function clearAttachments(scope: 'expired' | 'all') {
  const a = storage.value?.attachments
  const count = scope === 'expired' ? a?.expiredFiles || 0 : a?.cleanableFiles || 0
  const size = scope === 'expired' ? a?.expiredBytes || 0 : a?.cleanableBytes || 0
  runMaintain(
    'clearAttachments',
    { scope },
    {
      title: scope === 'expired' ? '清理过期附件' : '清理未引用附件',
      message: `将移除 ${count} 个临时上传附件（共 ${bytes(size)}）。待发送队列中引用的附件会自动跳过，项目原文件不受影响。`,
      confirmText: '清理附件',
    },
    s => `已清理 ${s.removedFiles || 0} 个附件，释放 ${bytes(Number(s.freedBytes || 0))}`,
  )
}

function pruneArchived() {
  const s = storage.value?.sessions
  if (!s) return
  runMaintain(
    'pruneSessions',
    { scope: 'archived' },
    {
      title: '清理已归档会话',
      message: `将移除 ${s.cleanableArchived} 条已归档网页会话（共 ${s.cleanableArchivedMessages} 条消息）。运行中、排队、常驻会话和原版 CLI 原生历史均会保留，后续仍可在原生历史中找回。`,
      confirmText: '清理归档',
    },
    res => `已清理 ${res.removedSessions || 0} 条归档会话、${res.removedMessages || 0} 条消息`,
  )
}

function pruneByRetention() {
  const target = pruneTarget.value
  runMaintain(
    'pruneSessions',
    { scope: pruneScope.value },
    {
      title: '批量清理非活跃会话',
      message: `将移除 ${target.label} 共 ${target.sessions} 条会话（含 ${target.messages} 条消息）。运行中、待审批、有队列、后台任务和常驻会话自动跳过，原版 CLI 原生历史完好保留且可重新打开。`,
      confirmText: '确认清理',
    },
    res => `已清理 ${res.removedSessions || 0} 条会话、${res.removedMessages || 0} 条消息`,
  )
}

function clearCommands() {
  const completed = storage.value?.commands.completed || 0
  runMaintain(
    'clearCommands',
    {},
    {
      title: '清理已完成命令回执',
      message: `清空 host.sqlite3 中 ${completed} 条已完结的历史命令回执记录？进行中的命令不会受影响。`,
      confirmText: '清理回执',
    },
    res => `已清理 ${res.removedCommands || 0} 条命令回执`,
  )
}

function restoreHidden() {
  const count = storage.value?.sessions.hiddenHistory || 0
  runMaintain(
    'restoreHiddenHistory',
    {},
    {
      title: '恢复已隐藏的原生历史',
      message: `清除 ${count} 条隐藏标记，让此前删除网页记录时隐藏的原生 CLI 会话重新出现在「原生会话历史」列表中？`,
      confirmText: '恢复显示',
      danger: false,
    },
    res => `已恢复 ${res.restoredHidden || 0} 条原生历史可见性`,
  )
}

function vacuumDatabases() {
  runMaintain(
    'vacuum',
    {},
    {
      title: '压缩整理数据库',
      message: '对接入端的 agents.sqlite3、host.sqlite3、workspace.sqlite3 执行 WAL 整理与 VACUUM 压缩，归还已释放的磁盘空间？',
      confirmText: '开始压缩',
      danger: false,
    },
    res => res.vacuumed
      ? `数据库整理完成，磁盘空间减少 ${bytes(Number(res.freedBytes || 0))}`
      : '已完成 WAL 整理（磁盘剩余空间紧张，已跳过 VACUUM 副本压缩）',
  )
}

// ── 本机浏览器离线缓存与偏好导入导出 ─────────────────────────────────────────
const file = ref<HTMLInputElement>()
const categories = Object.keys(cacheCategories) as CacheCategory[]
const sizes = ref<Awaited<ReturnType<typeof measureCache>>[]>([])
const total = computed(() => sizes.value.reduce((n, item) => n + item.size, 0))
const busy = ref(false)
async function measure(clear?: CacheCategory) {
  if (busy.value) return
  if (clear && !await confirmDialog('清理此浏览器中的“' + cacheCategories[clear] + '”缓存？重新联网后可生成新缓存。',
    { title: '清理本地缓存', confirmText: '清理', danger: true })) return
  busy.value = true
  try {
    if (clear) await clearCategory(clear)
    sizes.value = await Promise.all(categories.map(measureCache))
    if (clear) alertUser('已清理本地缓存')
  } catch (err) { report(err) }
  finally { busy.value = false }
}
onMounted(() => measure())

function download() {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([exportPreferences()], { type: 'application/json' }))
  link.download = 'vibe-preferences.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 1000)
}
async function load() {
  const selected = file.value?.files?.[0]
  if (!selected || !file.value) return
  file.value.value = ''
  try {
    if (selected.size > 64 * 1024) throw new Error('偏好文件不能超过 64 KB')
    const text = await selected.text()
    if (!await confirmDialog('用文件中的偏好更新当前设置？已开启同步的账号偏好也会更新。',
      { title: '导入偏好', confirmText: '导入' })) return
    importPreferences(text)
    alertUser('已导入个人偏好')
  } catch (err) { report(err instanceof SyntaxError ? '无法解析偏好文件' : err) }
}
</script>

<template>
  <section class="stack storage-center">
    <div class="switches" role="tablist" aria-label="存储视图">
      <button role="tab" :class="{ active: tab === 'host' }" :aria-selected="tab === 'host'" @click="tab = 'host'">
        <Laptop />开发主机数据
      </button>
      <button role="tab" :class="{ active: tab === 'browser' }" :aria-selected="tab === 'browser'" @click="tab = 'browser'">
        <Database />本机浏览器
      </button>
    </div>

    <template v-if="tab === 'host'">
      <section class="box stack">
        <div class="row spread wrap">
          <strong class="row"><Laptop />开发主机</strong>
          <div class="row">
            <span class="chip">{{ state.admin ? '管理员可维护' : '只读' }}</span>
            <button v-if="currentHost" class="icon" :disabled="hostLoading || hostBusy" aria-label="刷新主机存储" @click="loadHostStorage(false)">
              <RefreshCw :class="{ spin: hostLoading }" />
            </button>
          </div>
        </div>
        <template v-if="currentHost">
          <select class="control" v-model="selectedHost" :disabled="hostBusy" aria-label="选择开发主机">
            <option v-for="h in hosts" :key="h.id" :value="h.id">{{ h.name }} · {{ online(h.id) ? '在线' : '离线' }}</option>
          </select>
          <div class="row wrap small muted">
            <i class="dot" :class="{ online: hostOnline }" />
            <span v-if="hostOnline">实时读取（端到端加密）</span>
            <span v-else-if="isSnapshot && storage">主机离线 · 显示 {{ date(storage.collectedAt) }} 加密快照（只读）</span>
            <span v-else>主机离线 · 暂无本机缓存快照</span>
          </div>
        </template>
        <p v-else class="muted">{{ state.admin ? '尚未配对开发主机。' : '暂无可访问的开发主机。' }}</p>
      </section>

      <p v-if="hostNotice" class="note warning">{{ hostNotice }}</p>

      <template v-if="storage">
        <section class="box stack overview">
          <div class="row spread wrap">
            <div>
              <div class="muted small">Vibe Remote 接入端总占用</div>
              <div class="total-bytes">{{ bytes(storage.totalBytes) }}</div>
            </div>
            <div class="overview-meta">
              <span v-if="storage.diskFree != null" class="chip"><HardDrive />磁盘可用 {{ bytes(storage.diskFree) }}</span>
              <span v-if="storage.reclaimableBytes > 0" class="chip reclaimable"><Sparkles />预计可释放 {{ bytes(storage.reclaimableBytes) }}</span>
            </div>
          </div>
          <div class="storage-bar" role="img" :aria-label="`接入端存储分布，总计 ${bytes(storage.totalBytes)}`">
            <span v-for="seg in segmentList" :key="seg.key" v-show="seg.value > 0"
              :style="{ width: seg.pct + '%', background: seg.color }"
              :title="`${seg.label}：${bytes(seg.value)}`" />
          </div>
          <div class="legend">
            <span v-for="seg in segmentList" :key="seg.key" class="legend-item small">
              <i :style="{ background: seg.color }" />
              <span class="muted">{{ seg.label }}</span>
              <strong>{{ bytes(seg.value) }}</strong>
            </span>
          </div>
        </section>

        <section class="box stack">
          <div class="row spread wrap"><strong>快速缓存</strong><span class="chip">零数据风险</span></div>
          <div class="maint-row">
            <div class="grow">
              <div class="row"><History /><strong>内存缓存与空闲进程</strong></div>
              <p class="muted small">历史索引 {{ storage.memory.indexed }} 条 · 内存占用 {{ bytes(storage.memory.bytes) }} · 可回收空闲进程 {{ storage.memory.idleReleasable }} 个</p>
            </div>
            <button v-if="state.admin" class="btn small" :disabled="hostBusy || !hostOnline" @click="clearMemoryCache">清理缓存</button>
          </div>
          <hr class="line" />
          <div class="maint-row">
            <div class="grow">
              <div class="row"><Paperclip /><strong>临时上传附件</strong></div>
              <p class="muted small">
                共 {{ storage.attachments.files }} 个（{{ bytes(storage.attachments.bytes) }}）
                <template v-if="storage.attachments.expiredFiles"> · 过期 {{ storage.attachments.expiredFiles }} 个（{{ bytes(storage.attachments.expiredBytes) }}）</template>
                <template v-if="storage.attachments.protectedFiles"> · 排队保护 {{ storage.attachments.protectedFiles }} 个</template>
              </p>
            </div>
            <div v-if="state.admin" class="row wrap">
              <button v-if="storage.attachments.expiredFiles" class="btn small" :disabled="hostBusy || !hostOnline" @click="clearAttachments('expired')">清理过期</button>
              <button class="btn small" :disabled="hostBusy || !hostOnline || !storage.attachments.cleanableFiles" @click="clearAttachments('all')">清理未引用</button>
            </div>
          </div>
        </section>

        <section class="box stack">
          <div class="row spread wrap"><strong>数据与记录</strong><span class="chip">保留原生 CLI 历史</span></div>
          <div class="maint-row">
            <div class="grow">
              <div class="row"><Archive /><strong>已归档网页会话</strong></div>
              <p class="muted small">可清理 {{ storage.sessions.cleanableArchived }} 条会话（{{ storage.sessions.cleanableArchivedMessages }} 条消息）· 活跃/常驻自动跳过</p>
            </div>
            <button v-if="state.admin" class="btn small" :disabled="hostBusy || !hostOnline || !storage.sessions.cleanableArchived" @click="pruneArchived">清理归档</button>
          </div>
          <hr class="line" />
          <div class="maint-row">
            <div class="grow stack tight">
              <div class="row"><Trash2 /><strong>按保留期清理非活跃会话</strong></div>
              <p class="muted small">总会话 {{ storage.sessions.total }}（活跃 {{ storage.sessions.active }} · 常驻 {{ storage.sessions.pinned }} · 消息 {{ storage.sessions.messages }} 条）</p>
              <div class="row wrap">
                <select class="control compact-select" v-model="pruneScope" :disabled="hostBusy" aria-label="非活跃会话清理范围">
                  <option value="older30d">30 天前（{{ storage.sessions.cleanableOlder30d }} 条）</option>
                  <option value="older7d">7 天前（{{ storage.sessions.cleanableOlder7d }} 条）</option>
                  <option value="inactive">全部非活跃（{{ storage.sessions.cleanableInactive }} 条）</option>
                </select>
                <span class="muted small">含 {{ pruneTarget.messages }} 条消息</span>
              </div>
            </div>
            <button v-if="state.admin" class="btn small danger" :disabled="hostBusy || !hostOnline || !pruneTarget.sessions" @click="pruneByRetention">按条件清理</button>
          </div>
          <hr class="line" />
          <div class="maint-row">
            <div class="grow">
              <div class="row"><Database /><strong>历史命令回执（host.sqlite3）</strong></div>
              <p class="muted small">已完成 {{ storage.commands.completed }} 条 · 进行中 {{ storage.commands.pending }} 条 · 库体积 {{ bytes(storage.databases.host.bytes) }}</p>
            </div>
            <button v-if="state.admin" class="btn small" :disabled="hostBusy || !hostOnline || !storage.commands.completed" @click="clearCommands">清理回执</button>
          </div>
          <hr class="line" />
          <div class="maint-row">
            <div class="grow">
              <div class="row"><RotateCcw /><strong>已隐藏的原生历史</strong></div>
              <p class="muted small">已隐藏 {{ storage.sessions.hiddenHistory }} 条（恢复后可在原生会话历史列表中重新查看）</p>
            </div>
            <button v-if="state.admin" class="btn small" :disabled="hostBusy || !hostOnline || !storage.sessions.hiddenHistory" @click="restoreHidden">恢复显示</button>
          </div>
        </section>

        <section class="box stack">
          <div class="row spread wrap">
            <strong>数据库维护</strong>
            <span class="chip">可回收 {{ bytes(sqliteReclaimable) }}</span>
          </div>
          <div class="db-grid">
            <div>
              <span class="muted small">agents.sqlite3</span>
              <strong>{{ bytes(storage.databases.agents.bytes) }}</strong>
              <span class="muted tiny">WAL {{ bytes(storage.databases.agents.walBytes) }} · 空闲页 {{ bytes(storage.databases.agents.freelistBytes) }}</span>
            </div>
            <div>
              <span class="muted small">host.sqlite3</span>
              <strong>{{ bytes(storage.databases.host.bytes) }}</strong>
              <span class="muted tiny">WAL {{ bytes(storage.databases.host.walBytes) }} · 空闲页 {{ bytes(storage.databases.host.freelistBytes) }}</span>
            </div>
            <div>
              <span class="muted small">workspace.sqlite3</span>
              <strong>{{ bytes(storage.databases.workspace.bytes) }}</strong>
              <span class="muted tiny">WAL {{ bytes(storage.databases.workspace.walBytes) }} · 空闲页 {{ bytes(storage.databases.workspace.freelistBytes) }}</span>
            </div>
          </div>
          <div class="row spread wrap">
            <p class="muted small grow">批量清理消息或回执后，压缩整理可执行 WAL checkpoint 与 VACUUM 归还磁盘空间。</p>
            <button v-if="state.admin" class="btn small primary" :disabled="hostBusy || !hostOnline" @click="vacuumDatabases"><Sparkles />压缩整理数据库</button>
          </div>
          <p v-if="!state.admin" class="small muted">仅管理员可执行开发主机清理与维护操作。</p>
        </section>
      </template>

      <section v-else-if="legacy" class="box stack">
        <div class="row spread wrap">
          <strong>基础缓存信息（兼容模式）</strong>
          <button v-if="state.admin" class="btn small" :disabled="hostBusy || !hostOnline" @click="clearLegacyCache">清理缓存</button>
        </div>
        <div class="row wrap small muted">
          <span v-if="legacy.indexed != null">历史索引 {{ legacy.indexed }} 条</span>
          <span v-if="legacy.cacheBytes != null">内存缓存 {{ bytes(legacy.cacheBytes) }}</span>
          <span v-if="legacy.diskFree != null">磁盘可用 {{ bytes(legacy.diskFree) }}</span>
        </div>
      </section>
    </template>

    <template v-else>
      <div class="row spread"><strong>个人偏好</strong><span class="chip">当前设备和账号</span></div>
      <p class="small muted">仅包含界面、快捷键和工具显示等偏好。凭据、双重验证、主机授权、智能体配置和会话记录均不导出。</p>
      <div class="row wrap">
        <button class="btn" @click="download"><Download />导出偏好</button>
        <button class="btn" @click="file?.click()"><Upload />导入偏好</button>
        <input hidden ref="file" type="file" accept=".json,application/json" @change="load" />
      </div>
      <hr class="line" />
      <div class="row spread wrap">
        <strong>本机离线缓存 <span v-if="sizes.length">· {{ bytes(total) }}</span></strong>
        <button class="icon" :disabled="busy" aria-label="刷新缓存用量" @click="measure()"><RefreshCw :class="{ spin: busy }" /></button>
      </div>
      <div class="box stack" v-if="sizes.length">
        <div class="row spread" v-for="item in sizes" :key="item.category">
          <div>{{ cacheCategories[item.category] }}<p class="muted small">{{ item.count }} 项 · {{ bytes(item.size) }}</p></div>
          <button class="btn small" :disabled="busy || !item.count" @click="measure(item.category)">清理</button>
        </div>
      </div>
      <p class="small muted">统计当前浏览器中上述加密缓存的大小。清理会影响下次离线查看和恢复。当前打开的内容仍保留，后续使用时会重新缓存。</p>
      <p class="note">清理会保留草稿、操作回执、登录信息和主机授权。主机文件及智能体原生历史不受影响。</p>
    </template>
  </section>
</template>

<style scoped>
.storage-center { gap: 14px; }
.total-bytes { font-size: 24px; font-weight: 650; letter-spacing: -.4px; margin-top: 2px; font-variant-numeric: tabular-nums; }
.overview-meta { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
.overview-meta .chip { display: inline-flex; align-items: center; gap: 5px; }
.overview-meta .chip svg { width: 13px; height: 13px; }
.chip.reclaimable { color: var(--accent); background: var(--accent-soft); }
.storage-bar { display: flex; gap: 2px; height: 10px; border-radius: 999px; overflow: hidden; background: var(--panel); border: 1px solid var(--border); }
.storage-bar > span { display: block; height: 100%; min-width: 4px; transition: width .2s ease; }
.legend { display: flex; flex-wrap: wrap; gap: 10px 16px; }
.legend-item { display: inline-flex; align-items: center; gap: 6px; font-variant-numeric: tabular-nums; }
.legend-item i { width: 8px; height: 8px; border-radius: 999px; flex: none; }
.maint-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
.maint-row .row svg { width: 15px; height: 15px; color: var(--muted); }
.tight { gap: 6px; }
.compact-select { width: auto; min-width: 170px; padding-block: 6px; }
.db-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
.db-grid > div { display: flex; flex-direction: column; gap: 3px; padding: 10px 12px; border-radius: 8px; background: var(--panel); font-variant-numeric: tabular-nums; }
.tiny { font-size: 11px; }
@container (max-width: 460px) {
  .db-grid { grid-template-columns: minmax(0, 1fr); }
  .maint-row { align-items: flex-start; }
  .compact-select { width: 100%; }
}
</style>
