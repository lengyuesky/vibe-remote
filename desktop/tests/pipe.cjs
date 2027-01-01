// 只经匿名管道传入本次测试生成的配对材料，始终使用临时数据目录。
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const { once } = require('node:events')
const { join, resolve } = require('node:path')
const { createInterface } = require('node:readline')

const binary = name => join(__dirname, '../../target/debug', process.platform === 'win32' ? name + '.exe' : name)
const clientBinary = resolve(process.env.VIBE_CLIENT_BIN || process.env.VIBE_DESKTOP_APP || binary('vibe-client'))
const serverBinary = resolve(process.env.VIBE_SERVER_BIN || binary('vibe-server'))

async function limited(promise) {
  let timer
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error('等待接入端超时')), 15000)
    })])
  } finally {
    clearTimeout(timer)
  }
}

function start(dir, env, request) {
  const child = spawn(clientBinary, ['desktop'], {
    cwd: dir, env: { ...env, VIBE_DATA_DIR: join(dir, 'client') },
    windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
  })
  const closed = once(child, 'close').then(([code]) => code, () => null)
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]()
  child.stdin.on('error', () => {}) // 子进程提前退出时通过管道关闭和退出码判断。
  child.stdin.write(JSON.stringify(request) + '\n')

  async function next(expected) {
    const { done, value } = await limited(lines.next())
    assert(!done, '接入端意外退出')
    let data
    try { data = JSON.parse(value) } catch { assert.fail('无法解析接入端输出') }
    assert(expected.includes(data.event), '接入端事件顺序不符，期待 ' + expected.join(' 或 '))
    return data
  }

  async function stop(code = 0) {
    child.stdin.end()
    try {
      assert.equal(await limited(closed), code)
    } finally {
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
    }
  }
  function requestUpdate() {
    // 保持 stdin 打开，确认是更新请求而非 EOF 触发了退出。
    child.stdin.write(JSON.stringify({ action: 'update' }) + '\n')
  }
  function replyUpdate(id, result) {
    child.stdin.write(JSON.stringify({ action: 'updatereply', id, result }) + '\n')
  }
  return { next, stop, requestUpdate, replyUpdate }
}

async function onceOnly(dir, env, request, expected = 'status') {
  const pipe = start(dir, env, request)
  try {
    return await pipe.next([expected])
  } finally {
    await pipe.stop(expected === 'error' ? 1 : 0)
  }
}

module.exports = { clientBinary, serverBinary, start, onceOnly }
