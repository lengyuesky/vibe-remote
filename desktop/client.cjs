// The desktop process owns exactly one Rust child. No local port or shell command.
const { spawn } = require('node:child_process')
const { createInterface } = require('node:readline')
const { EventEmitter } = require('node:events')
const { constants, accessSync, statSync } = require('node:fs')
const { homedir, hostname } = require('node:os')
const { delimiter, isAbsolute, join, resolve } = require('node:path')
const { validOrigin } = require('./pairing.cjs')

function environment() {
  const env = { ...process.env }
  // Resolve before spawning in the home directory so the CLI and GUI use the same lock.
  if (env.VIBE_DATA_DIR) env.VIBE_DATA_DIR = resolve(env.VIBE_DATA_DIR)
  for (const key of ['VIBE_UPDATE_URL', 'VIBE_UPDATE_PUBLIC_KEY', 'VIBE_RESTART', 'VIBE_CLIENT_BIN', 'VIBE_DESKTOP_TEST']) {
    delete env[key]
  }
  const pathKey = Object.keys(env).find(key => key.toUpperCase() === 'PATH') || 'PATH'
  // Finder does not inherit the interactive shell's search path.
  const paths = (env[pathKey] || '').split(delimiter).filter(dir => isAbsolute(dir))
  if (process.platform !== 'win32') {
    paths.push(join(homedir(), '.local/bin'), join(homedir(), '.cargo/bin'),
      '/opt/homebrew/bin', '/usr/local/bin', '/usr/bin', '/bin')
  }
  env[pathKey] = [...new Set(paths)].join(delimiter)
  const tools = ['codex', 'claude'].map(name => {
    const file = process.platform === 'win32' ? name + '.exe' : name
    const path = paths.map(dir => join(dir, file)).find(candidate => {
      try {
        accessSync(candidate, constants.X_OK)
        return statSync(candidate).isFile()
      } catch { return false }
    })
    return { name, path: path || '' }
  })
  return { env, tools }
}

// Resolve in the main process only. A pairing command cannot select a proxy.
async function route(origin, resolveProxy) {
  if (!resolveProxy || !validOrigin(origin) || !origin.startsWith('https://')) return
  const { hostname } = new URL(origin)
  if (['localhost', '127.0.0.1', '[::1]'].includes(hostname)) return
  const first = (await resolveProxy(origin)).split(';', 1)[0].trim()
  if (first === 'DIRECT') return
  const proxy = /^PROXY (\[[a-f\d:]+\]|[a-z\d.-]+):(\d{1,5})$/i.exec(first)
  if (!proxy || +proxy[2] < 1 || +proxy[2] > 65535) throw new Error('unsupported proxy')
  return proxy[1] + ':' + proxy[2]
}

class Client extends EventEmitter {
  constructor(binary, resolveProxy) {
    super()
    this.binary = binary
    this.resolveProxy = resolveProxy
    this.state = {
      phase: 'loading', config: null, version: '', hostname: hostname(), tools: [],
      history: [], error: '', since: 0, retryAt: 0, working: false, tray: false, activeTasks: false,
    }
  }

  update(patch, message, kind = 'info') {
    Object.assign(this.state, patch)
    if (message) {
      this.state.history.unshift({ text: message, kind, time: Date.now() })
      this.state.history.length = Math.min(this.state.history.length, 100)
    }
    this.emit('change', this.state)
  }

  request(request) {
    if (this.child) throw new Error('接入端正在运行，请先停止连接')
    const { action } = request
    const persistent = action === 'connect' || action === 'run'
    const { env, tools } = environment()
    const child = spawn(this.binary, ['desktop'], {
      env, cwd: homedir(), windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
    })
    this.child = child
    this.update({ working: true, tools, error: '', ...(persistent && { phase: 'starting' }) },
      persistent ? (action === 'run' ? '正在连接服务端' : '正在验证配对信息') : '')
    let ready = false
    let error = ''
    let busy = false
    const output = createInterface({ input: child.stdout, crlfDelay: Infinity })
    const invalid = () => {
      error ||= '接入端响应异常，请检查程序版本'
      child.kill()
    }
    child.on('error', () => { error = '无法启动接入端，请检查程序和执行权限' })
    child.stdin.on('error', () => {}) // An early exit is reported once, on close.
    output.on('line', line => {
      let event
      try { event = JSON.parse(line) } catch { return invalid() }
      if (!event || typeof event.event !== 'string') return invalid()
      // A pairing may already have been atomically saved when the user presses stop.
      const stopping = this.state.phase === 'stopping'
      if (stopping && event.event !== 'status') return
      switch (event.event) {
        case 'status': {
          busy = !!event.busy
          const config = event.config
          if (config && !validOrigin(config.url)) return invalid()
          ready = true
          const message = { connect: '已登记主机，请在网页核对指纹', configure: '访问权限已保存' }[action]
          this.update({ version: event.version, config, working: stopping || !persistent }, message, 'success')
          break
        }
        case 'activity': {
          this.update({ activeTasks: event.active })
          break
        }
        case 'online':
          this.update({ phase: 'online', since: Date.now(), retryAt: 0, working: false }, '已连接服务端', 'success')
          break
        case 'retry':
          this.update({ phase: 'retrying', since: 0, retryAt: Date.now() + event.delay * 1000, working: false },
            event.message + '，' + event.delay + ' 秒后重试', 'warning')
          break
        case 'error':
          busy = !!event.busy
          error = event.message || '接入端发生错误'
          break
        default: invalid()
      }
    })
    const done = new Promise(resolve => {
      child.once('close', code => {
        const stopped = this.state.phase === 'stopping'
        this.child = null
        if (!stopped && !error && (code !== 0 || !ready || persistent)) {
          error = '接入端意外退出，请刷新状态或检查程序版本'
        }
        if (action === 'status' && !ready) this.state.config = null
        const phase = busy ? 'busy' : error && !ready && action === 'status' ? 'failed'
          : this.state.config ? 'idle' : 'unpaired'
        this.update({ phase, error, since: 0, retryAt: 0, working: false, activeTasks: false },
          error || (stopped ? '已停止连接' : ''), error ? 'error' : 'info')
        resolve(!error)
      })
    })
    this.done = done
    if (persistent) {
      const origin = action === 'connect' ? request.url : this.state.config?.url
      // Reserve the child before awaiting the system resolver so stop and quit still work.
      route(origin, this.resolveProxy).then(proxy => {
        if (this.child !== child || !child.stdin.writable || this.state.phase === 'stopping') return
        child.stdin.write(JSON.stringify({ ...request, proxy }) + '\n')
      }).catch(() => {
        if (this.child !== child || this.state.phase === 'stopping') return
        error = '无法使用系统代理，请检查代理设置。目前支持直连和 HTTP 代理。'
        child.stdin.end()
      })
    } else child.stdin.end(JSON.stringify(request) + '\n')
    return persistent ? Promise.resolve(true) : done
  }

  async stop() {
    const child = this.child
    if (!child) return
    if (this.state.phase === 'stopping') return this.done
    this.update({ phase: 'stopping', working: true })
    if (!child.stdin.writableEnded) child.stdin.end('{"action":"stop"}\n')
    const timer = setTimeout(() => child.kill(), 3500)
    const force = setTimeout(() => child.kill('SIGKILL'), 6500)
    try { await this.done } finally { clearTimeout(timer); clearTimeout(force) }
  }
}

module.exports = { Client }
