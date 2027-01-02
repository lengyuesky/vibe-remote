import { reactive } from 'vue'
import { Tunnel, cache, cached, cacheKeys, channel, clearCache, credentials, decode, fingerprint, forgetHostKey, initializeKeys, localKey, sign, pinnedKey, pinHostKey } from './secure'
export { cache, cached }

// iPadOS 请求桌面网站时使用 Mac 的 UA，仍然需要从主屏幕启动才能接收推送。
export const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) ||
  (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)

export interface Host {
  id: string; name: string; key: string; fingerprint: string; version: string
  pending: boolean; online: boolean; ready: boolean; expires: number; error?: string; latency?: number
  upgradeRequired?: boolean
}
export interface Browser {
  id: string; name: string; username?: string; admin?: boolean; key: string; signer: string; fingerprint: string
  accountId?: string; disabled?: boolean; loggedIn?: boolean
  status: 'pending' | 'trusted' | 'unverified'
  hosts: string[]; expires: number; created: number
}
export interface Policy {
  name: string; welcome: string; announcement: string
  loginDays: number; pairMinutes: number; pendingHours: number; grantHours: number
  allowPermanent: boolean; autoCheck: boolean
}
export interface Account {
  id: string; username: string; admin: boolean; disabled: boolean; twoFactor: boolean
}
interface Deployment { listen: string; origin: string; tls: boolean; dataDir: string }
interface LoginDevice { id: string; name: string; current: boolean; expires: number; loggedIn: boolean }
export interface QuietHours { start: number; end: number; offset: number }
export interface Update {
  current: string; available: boolean; version?: string; source?: string; note?: string
  docker?: boolean; command?: string; auto?: boolean; installable?: boolean
}
type Phase = 'loading' | 'setup' | 'login' | 'twoFactorSetup' | 'pending' | 'ready'
export const state = reactive({
  phase: 'loading' as Phase, setupToken: '', error: '', id: '', peer: '', fingerprint: '', version: '',
  hosts: [] as Host[], browsers: [] as Browser[], connected: false, admin: false, offlineAt: 0,
  accounts: [] as Account[], loginDevices: [] as LoginDevice[],
  policy: null as Policy | null, deployment: null as Deployment | null,
  username: '', adminAccount: false, twoFactor: undefined as boolean | undefined,
  site: { name: 'Vibe Remote', welcome: '', announcement: '' }, accountId: '',
  preferences: {} as Record<string, unknown>,
  pushQuiet: null as QuietHours | null, pushSilent: undefined as boolean | undefined,
  pushSupported: false, pushReason: '', pushKinds: [] as string[], serverUpdate: null as Update | null,
})

export class TwoFactorRequired extends Error {}

async function api(action: string, body: unknown = {}) {
  const response = await fetch('/api/' + action, {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
    signal: AbortSignal.timeout(action === 'update' ? 300000 : 18000),
  })
  const result = await response.json()
  if (!response.ok) {
    if (action === 'login' && result.twoFactorRequired === true) throw new TwoFactorRequired(result.error)
    throw new Error(result.error || '请求失败')
  }
  return result
}
const hooks = new Set<(id: string, event: any) => void>()
export function onEvent(callback: (host: string, event: any) => void) {
  hooks.add(callback)
  return () => { hooks.delete(callback) }
}
function emit(host: string, event: any) {
  for (const callback of hooks) callback(host, event)
}
interface Link { tunnel: Tunnel; start: number; established: boolean }
interface Pending {
  host: string; timer: number; resolve: (data: any) => void; reject: (reason: Error) => void; accepted: boolean
  receipt?: string
}
const links = new Map<string, Link>()
const pending = new Map<string, Pending>()
let ws: WebSocket | undefined
let lastMessage = 0
const protocol = 2
let refreshGeneration = 0
let savingCodesFor = ''
let reconnectDelay = 1000
let reconnectTimer = 0

function hostById(id: string) { return state.hosts.find(h => h.id === id) }
function drop(id: string) {
  links.get(id)?.tunnel.free()
  links.delete(id)
  const host = hostById(id)
  if (host) host.ready = false
  for (const [key, task] of pending) if (task.host === id) {
    clearTimeout(task.timer)
    task.reject(new Error(task.accepted ? '主机已接收指令，重连后核实结果' : '连接中断，操作状态待核实'))
    pending.delete(key)
  }
}
function send(frame: unknown) {
  if (!ws || ws.readyState !== WebSocket.OPEN) throw new Error('服务端未连接')
  ws.send(JSON.stringify(frame))
}
function transmit(host: string, data: string, hello = false) {
  send({ type: 'frame', peer: state.peer, host, data, hello })
}

// Store only operation names and IDs. On reconnect query their outcome, never replay input.
const operations = new Map(Object.entries({
  'session.send': '发送消息', 'session.answer': '提交答复', 'session.create': '新建会话',
  'session.releaseIdle': '释放空闲进程', 'session.stop': '停止任务', 'session.end': '结束进程', 'session.mode': '切换会话模式',
  'session.fork': '复制会话', 'session.rollback': '回退会话', 'session.queue': '修改队列',
  'session.delete': '删除会话记录', 'session.compact': '压缩上下文', 'history.delete': '删除原生历史',
  'history.attach': '接入终端', 'fs.upload': '保存文件', 'fs.mkdir': '创建目录',
  'git.stage': '暂存文件', 'git.unstage': '撤回暂存', 'git.switch': '切换分支',
  'project.add': '添加项目', 'project.remove': '移除项目', 'project.trust': '确认项目信任',
  'git.commit': '提交更改', 'git.push': '推送分支', 'git.clone': '克隆仓库',
  'git.worktree.add': '创建工作树', 'git.worktree.remove': '移除工作树', 'host.update': '更新主机',
}))
async function reconcile(host: string, link: Link) {
  const keys = await cacheKeys('receipt/' + host + '/')
  let retry = false
  const reports: string[] = []
  let failed = false
  for (const key of keys) {
    if (links.get(host) !== link) return
    const id = key.split('/').pop()!
    if (pending.has(id)) continue
    const op = await cached<string>(key)
    if (!op) continue
    const result = await rpc(host, 'command.status', { id })
    if (result.pending) { retry = true; continue }
    reports.push(op + ' · ' + (result.error || '主机已处理'))
    failed ||= !!result.error
    await cache(key, null)
  }
  if (reports.length) emit(host, { type: 'receipt', message: reports.join('，'), failed })
  if (retry) checkReceipts(host, link, 3000)
}
function checkReceipts(host: string, link: Link, delay = 0) {
  window.setTimeout(() => {
    if (links.get(host) === link) reconcile(host, link).catch(() => checkReceipts(host, link, 5000))
  }, delay)
}
export async function rpc<T = any>(host: string, method: string, params: Record<string, any> = {}): Promise<T> {
  const link = links.get(host)
  if (!state.connected || !link?.established || !hostById(host)?.ready) throw new Error('主机离线或仍在确认身份')
  const id = crypto.randomUUID()
  const operation = operations.get(method)
  const receipt = operation && (method !== 'fs.upload' || params.done) && (method !== 'host.update' || params.op === 'install')
    ? 'receipt/' + host + '/' + id : undefined
  if (receipt) {
    await cache(receipt, operation)
    if (links.get(host) !== link) {
      await cache(receipt, null)
      throw new Error('主机连接已改变，请重新操作')
    }
  }
  return new Promise<T>((resolve, reject) => {
    const timeout = method.startsWith('git.') || method === 'host.update' ? 300000 : 90000
    const timer = window.setTimeout(() => {
      pending.delete(id)
      if (receipt) checkReceipts(host, link)
      reject(new Error('主机响应超时，请核实实际结果'))
    }, timeout)
    pending.set(id, { host, timer, resolve, reject, accepted: false, receipt })
    try { transmit(host, link.tunnel.seal(JSON.stringify({ id, method, params }))) }
    catch (e) {
      clearTimeout(timer)
      pending.delete(id)
      if (receipt) void cache(receipt, null).catch(() => {})
      reject(new Error(String(e)))
    }
  })
}

async function connectHost(host: Host) {
  const { id, key } = host
  if (!state.connected || host.pending || host.upgradeRequired || host.error || !host.online || links.has(id)) return
  const tunnel = channel(state.peer, id, key)
  links.set(id, { tunnel, start: performance.now(), established: false })
  transmit(id, tunnel.step(''), true)
}
function frame(packet: { host: string; data: string; peer: string; hello: boolean }) {
  const id = packet.host
  const host = hostById(id)
  const link = links.get(id)
  if (!host || !link || packet.peer !== state.peer) return
  let result
  try {
    if (packet.hello) {
      link.tunnel.step(packet.data)
      link.established = true
      host.ready = true
      host.error = undefined
      host.latency = Math.round(performance.now() - link.start)
      emit(id, { type: 'ready' })
      checkReceipts(id, link)
      return
    }
    result = JSON.parse(link.tunnel.open(packet.data))
  } catch {
    host.error = '加密通道校验失败，正在重新连接'
    drop(id)
    ws?.close()
    return
  }
  if (result.type === 'reply') {
    const task = pending.get(result.id)
    if (!task || task.host !== id) return
    if (result.accepted) { task.accepted = true; return }
    clearTimeout(task.timer)
    pending.delete(result.id)
    if (task.receipt) void cache(task.receipt, null).catch(() => {})
    if (result.error) task.reject(new Error(result.error))
    else task.resolve(result.value)
  } else if (result.type === 'resync') {
    ws?.close()
  } else emit(id, result)
}
function schedule() {
  clearTimeout(reconnectTimer)
  reconnectTimer = window.setTimeout(() => refresh().catch(schedule), reconnectDelay)
  reconnectDelay = Math.min(reconnectDelay * 1.6, 15000)
}
function disconnect() {
  const socket = ws
  ws = undefined
  socket?.close()
  state.peer = ''
  state.connected = false
  for (const id of links.keys()) drop(id)
}
function connect() {
  if (ws || state.phase !== 'ready') return
  const socket = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + `/ws?min=${protocol}&max=${protocol}`)
  ws = socket
  lastMessage = Date.now()
  socket.onclose = () => {
    if (socket !== ws) return
    disconnect()
    schedule()
  }
  socket.onmessage = event => {
    if (socket !== ws) return
    lastMessage = Date.now()
    const packet = JSON.parse(event.data)
    switch (packet.type) {
      case 'welcome':
        reconnectDelay = 1000
        state.peer = packet.peer
        state.connected = true
        refresh().catch(schedule)
        break
      case 'changed': refresh().catch(schedule); break
      case 'lost': {
        drop(packet.host)
        const host = hostById(packet.host)
        if (host) host.online = false
        break
      }
      case 'frame': frame(packet); break
    }
  }
}

export async function refresh() {
  const generation = ++refreshGeneration
  const data = await api('state')
  if (generation !== refreshGeneration) return
  if (data.protocol && (data.protocol.min > protocol || data.protocol.max < protocol)) {
    disconnect()
    state.phase = 'loading'
    state.error = '网页协议 ' + protocol + ' 与服务端 ' + data.version + '（协议 ' + data.protocol.min + '–' + data.protocol.max +
      '）不兼容。' + (data.protocol.min > protocol ? '请刷新以加载新网页。' : '请升级服务端。')
    return
  }
  // 在手机切到验证器或密码管理器再返回时，自动刷新不能跳过保存恢复码这一步。
  if (savingCodesFor && data.id === savingCodesFor && data.phase === 'ready') return
  if (data.id !== savingCodesFor) savingCodesFor = ''
  const own = (data.browsers || []).find((b: Browser) => b.id === data.id)
  if (own && own.key !== localKey()) throw new Error('站点身份不同，请重新登录')
  const hosts: Host[] = data.phase === 'ready' ? data.hosts || [] : []
  await Promise.all(hosts.map(async host => {
    host.fingerprint = await fingerprint(host.key)
    // 新浏览器也要能管理离线主机。首次见到已配对主机时记录身份，后续变化必须阻止连接和授权。
    if (host.pending || generation !== refreshGeneration) return
    if (!await pinHostKey(host.id, host.key)) host.error = '主机身份未通过本地核对，请重新配对'
  }))
  if (generation !== refreshGeneration) return
  state.error = ''
  clearTimeout(reconnectTimer)
  if (state.version !== data.version) state.serverUpdate = null
  state.version = data.version
  state.site = data.site || { name: 'Vibe Remote', welcome: '', announcement: '' }
  state.accountId = data.phase === 'ready' ? data.accountId || '' : ''
  state.preferences = data.preferences || {}
  state.pushQuiet = data.pushQuiet || null
  // 旧版只保存事件类型，缺失和明确关闭静音需要区分。
  state.pushSilent = Object.hasOwn(data, 'pushQuiet') ? data.pushSilent : undefined
  state.id = data.id || ''
  state.adminAccount = !!data.adminAccount
  state.admin = data.phase === 'ready' && !!data.admin
  state.username = data.username || ''
  state.twoFactor = data.twoFactor
  state.browsers = data.browsers || []
  state.loginDevices = data.phase === 'ready' ? data.loginDevices || [] : []
  state.accounts = state.admin ? data.accounts || [] : []
  state.policy = state.admin ? data.policy || null : null
  state.deployment = state.admin ? data.deployment || null : null
  state.pushKinds = data.pushKinds || []
  if (data.phase !== 'ready') {
    disconnect()
    state.hosts = []
    state.phase = data.phase
    // 绑定前没有 WebSocket。另一台设备完成绑定后，这里的旧登录会失效。
    if (data.phase === 'pending' || data.phase === 'twoFactorSetup') schedule()
    await cache('offline', null)
    return
  }
  for (const id of links.keys()) {
    const h = hosts.find(item => item.id === id)
    if (!h?.online || h.pending || h.upgradeRequired || h.error || h.key !== hostById(id)?.key) drop(id)
  }
  for (const host of hosts) {
    host.ready = !!links.get(host.id)?.established
    host.latency = hostById(host.id)?.latency
    host.expires = own?.expires || 0
  }
  state.hosts = hosts
  state.phase = 'ready'
  connect()
  if (state.connected) for (const host of state.hosts) {
    connectHost(host).catch(err => { host.error = String(err) })
  }
  state.offlineAt = Date.now()
  await cache('offline', { format: 2, id: state.id, accountId: state.accountId, hosts, offlineAt: state.offlineAt, version: state.version })
}

export async function init() {
  const hash = new URLSearchParams(location.hash.slice(1))
  state.setupToken = hash.get('setup') || ''
  if (state.setupToken) history.replaceState(null, '', location.pathname)
  state.fingerprint = await initializeKeys()
  const standalone = window.matchMedia('(display-mode: standalone)').matches ||
    (navigator as Navigator & { standalone?: boolean }).standalone === true
  if (ios && !standalone) {
    state.pushReason = 'iPhone/iPad 的 Safari 网页（包括“请求桌面网站”）不支持后台推送。请用“添加到主屏幕”安装 Web App，再从主屏幕图标打开。'
  } else if (!window.isSecureContext) {
    state.pushReason = '通知需要 HTTPS（或 localhost）安全环境。'
  } else if (!('serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window)) {
    state.pushReason = '当前浏览器不支持 Web Push 或 Service Worker。'
  }
  if ('serviceWorker' in navigator && import.meta.env.PROD) {
    state.pushSupported = !state.pushReason
    const build = new URL(import.meta.url).pathname.split('/').pop()!
    navigator.serviceWorker.register('/sw.js?build=' + encodeURIComponent(build)).catch(() => {
      state.pushSupported = false
      state.pushReason ||= 'Service Worker 注册失败，请确认站点使用 HTTPS 并重新加载。'
    })
  }
  window.addEventListener('online', () => refresh().catch(schedule))
  window.addEventListener('offline', disconnect)
  window.addEventListener('pageshow', e => { if (e.persisted) refresh().catch(schedule) })
  window.addEventListener('pagehide', disconnect)
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) {
      if (Date.now() - lastMessage > 45000) disconnect()
      refresh().catch(schedule)
    }
  })
  window.setInterval(() => {
    if (!ws || ws.readyState >= WebSocket.CLOSING) return
    if (Date.now() - lastMessage > 45000) { ws.close(); return }
    if (state.connected && ws.readyState === WebSocket.OPEN) send({ type: 'ping' })
    for (const [id, link] of links) {
      const host = hostById(id)
      if (!link.established && performance.now() - link.start > 10000) {
        if (host) host.error = '等待主机验证授权，请检查接入端版本和设备指纹'
        ws.close()
        return
      } else if (link.established && host) {
        const start = performance.now()
        rpc(id, 'host.ping').then(() => { host.latency = Math.round(performance.now() - start) }).catch(() => {})
      }
    }
  }, 15000)
  try { await refresh() }
  catch (error) {
    schedule()
    if (!(error instanceof TypeError || error instanceof DOMException)) throw error
    const previous = await cached('offline')
    // 旧快照可能在管理员绑定双重验证前生成。离线时只恢复新版只读目录，权限总是由服务端确认。
    if (previous?.format !== 2 || state.phase !== 'loading') throw error
    const { id, hosts, offlineAt, version } = previous
    for (const host of hosts) { host.online = false; host.ready = false }
    Object.assign(state, { id, accountId: previous.accountId || '', hosts, offlineAt, version, phase: 'ready', connected: false })
  }
}
async function authenticate(action: 'login' | 'setup', password: string, name: string, extra: { username: string; token?: string; code?: string }) {
  const { nonce } = await api('challenge')
  await api(action, { ...await credentials(nonce), password, name, ...extra })
  state.setupToken = ''
  await refresh()
}
export async function login(password: string, name: string, code?: string, username = 'admin') {
  try { await authenticate('login', password, name, { username, code }) }
  catch (error) {
    if (!(error instanceof TwoFactorRequired)) refresh().catch(schedule)
    throw error
  }
}
export function setup(password: string, name: string, token = state.setupToken, username = 'admin') {
  return authenticate('setup', password, name, { username, token })
}
async function saveSettings(action: string, body: unknown) {
  await api(action, body)
  // 更改已生效。读取最新状态失败时只重试同步，不重复提交密码或管理操作。
  await refresh().catch(schedule)
}
export function createUser(username: string, password: string) {
  return saveSettings('create-user', { username, password })
}
export function modifyUser(user: Account, op: 'enable' | 'disable' | 'logout' | 'reset', password?: string) {
  return saveSettings('manage-user', { id: user.id, previous: user.username, op, password })
}
export function changePassword(currentPassword: string, password: string) {
  return saveSettings('change-password', { currentPassword, password })
}
export function changeUsername(currentPassword: string, username: string, previous: string) {
  return saveSettings('change-username', { currentPassword, username, previous })
}
export function logoutDevice(id: string) {
  return saveSettings('logout-device', { id })
}
export function savePolicy(policy: Policy, previous: Policy) {
  return saveSettings('settings', { policy, previous })
}
export function startTwoFactor(password: string): Promise<{ secret: string; uri: string; expires: number }> {
  return api('2fa-start', { password })
}
export function startReplacement(password: string, code: string): ReturnType<typeof startTwoFactor> {
  return api('2fa-replace-start', { password, code })
}
export async function enableTwoFactor(code: string): Promise<string[]> {
  if (state.phase === 'twoFactorSetup') savingCodesFor = state.id
  try {
    const { recoveryCodes } = await api('2fa-enable', { code })
    state.twoFactor = true
    return recoveryCodes
  } catch (error) {
    savingCodesFor = ''
    throw error
  }
}
export async function finishTwoFactor() {
  savingCodesFor = ''
  if (state.phase === 'twoFactorSetup') await refresh()
}
export async function disableTwoFactor(password: string, code: string) {
  await api('2fa-disable', { password, code })
  state.twoFactor = false
}
export async function logout() {
  await api('logout')
  disconnect()
  savingCodesFor = ''
  state.admin = state.adminAccount = false
  state.twoFactor = undefined
  state.id = state.username = state.accountId = ''
  state.preferences = {}
  state.serverUpdate = null
  state.hosts = []
  state.browsers = []
  state.loginDevices = []
  state.accounts = []
  state.policy = state.deployment = null
  state.phase = 'login'
  await clearCache()
  await refresh()
}
export async function pair(): Promise<{ code: string; command: string; expires: number; siteFingerprint: string }> {
  const pair = await api('pair')
  if (!pair.authority) throw new Error('缺少站点公钥，请升级服务端')
  const siteFingerprint = await fingerprint(pair.authority)
  const command = 'vibe-client connect ' + location.origin + ' --code ' + pair.code + ' --verify ' + siteFingerprint
  return { ...pair, command, siteFingerprint }
}
export async function confirmHost(id: string) {
  const key = hostById(id)?.key
  if (!key) throw new Error('找不到待配对主机')
  if (!await pinHostKey(id, key)) throw new Error('主机身份已改变，请重新配对')
  await api('confirm', { id, key })
  await refresh()
}
export async function approve(id: string, hostIds: string[], hours = 0, replace = false) {
  const browser = state.browsers.find(b => b.id === id)
  if (!browser || browser.admin || browser.status === 'unverified' || await fingerprint(browser.key + '.' + browser.signer) !== browser.fingerprint) throw new Error('浏览器指纹无效')
  const expires = hours === -1 ? browser.expires : hours ? Date.now() + hours * 3600000 : 0
  const grants = await Promise.all(hostIds.map(async host => {
    const key = hostById(host)?.key
    if (!key || (await pinnedKey(host)) !== key) throw new Error('请先核对主机身份')
    const signature = await sign(['vibe-grant-v1', host, key, id, browser.key, browser.signer, expires].join('|'))
    return { host, signature }
  }))
  await api('approve', { id, grants, expires, replace, previous: browser.username })
  await refresh()
}
export async function revoke(id: string) {
  await api('revoke', { id })
  if (hostById(id)) await forgetHostKey(id)
  await refresh()
}
export async function rename(id: string, name: string) {
  await api('rename', { id, name })
  await refresh()
}
export async function updatePreferences(accountId: string, preferences: Record<string, unknown>) {
  await api('preferences', { accountId, preferences })
  if (state.accountId === accountId) await refresh().catch(schedule)
}
export async function push(kinds: string[], quiet: QuietHours | null = null, silent = false) {
  if (!kinds.length) {
    await api('push', { kinds })
    const registration = await navigator.serviceWorker?.getRegistration().catch(() => undefined)
    await registration?.pushManager?.getSubscription().then(s => s?.unsubscribe()).catch(() => {})
    await refresh()
    return
  }
  if (!state.pushSupported) throw new Error('当前浏览器无法订阅推送')
  if (await Notification.requestPermission() !== 'granted') throw new Error('请允许浏览器接收通知')
  const registration = await Promise.race([
    navigator.serviceWorker.ready,
    new Promise<never>((_, reject) => window.setTimeout(() => reject(new Error('推送服务尚未就绪，请刷新后重试')), 10000)),
  ])
  const manager = registration.pushManager
  let subscription = await manager.getSubscription()
  if (!subscription) {
    const { key } = await api('push-key')
    subscription = await manager.subscribe({ userVisibleOnly: true, applicationServerKey: decode(key) })
  }
  // 推送消息为空，浏览器声音选项单独保存在本机供服务工作线程读取。
  const settings = await caches.open('vibe-notifications')
  const options = state.pushSilent === undefined ? {} : { quiet, silent }
  await api('push', { kinds, ...options, endpoint: subscription.endpoint })
  await settings.put('/notification-silent', new Response(silent ? '1' : '0'))
  await refresh()
}
const versions = new Map<string, string>()
async function update(op: string, host?: string, enabled?: boolean, version?: string) {
  const args = { op, enabled, version: version ?? versions.get(host || '') }
  const result: Update = host ? await rpc(host, 'host.update', args) : await api('update', args)
  if (result.version) versions.set(host || '', result.version)
  if (!host) state.serverUpdate = result
  return result
}
export function checkUpdate(host?: string) { return update('check', host) }
export async function autoUpdate(enabled: boolean, host?: string) { await update('auto', host, enabled) }
export function installUpdate(host?: string, version?: string) { return update('install', host, undefined, version) }
