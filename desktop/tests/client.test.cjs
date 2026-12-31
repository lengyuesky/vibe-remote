const assert = require('node:assert/strict')
const { test } = require('node:test')
const { EventEmitter } = require('node:events')
const { PassThrough } = require('node:stream')
const { parseCommand, validOrigin } = require('../pairing.cjs')

test('只接受工作台生成的命令和站点根地址', () => {
  const command = 'vibe-client connect https://example.org --code abcde-01234 --verify 1111-2222-3333-4444'
  assert.deepEqual(parseCommand(' ' + command + '\n'), {
    url: 'https://example.org', code: 'ABCDE-01234', verify: '1111-2222-3333-4444',
  })
  for (const suffix of [' --shell', ' --root /', ' ; echo', '\nextra']) {
    assert.equal(parseCommand(command + suffix), null)
  }
  assert.equal(parseCommand(command.split(' --verify')[0]), null)
  for (const url of ['http://example.org', 'https://example.org/p', 'https://user@example.org',
    'file:///home', 'https://example.org?q=1', 'https://example.org#fragment']) {
    assert.equal(validOrigin(url), false)
    assert.equal(parseCommand(command.replace('https://example.org', url)), null)
  }
  for (const url of ['http://localhost:8900', 'http://[::1]', 'http://127.0.0.1:8787']) {
    assert.equal(validOrigin(url), true)
  }
})

function fakeClient(t, resolveProxy) {
  const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stdin: new PassThrough() })
  t.mock.method(require('node:child_process'), 'spawn', () => child)
  const { Client } = require('../client.cjs')
  t.after(() => { delete require.cache[require.resolve('../client.cjs')] })
  return { child, client: new Client('fixture', resolveProxy) }
}

test('取消配对后同步已保存的绑定，忽略迟到的上线事件', async t => {
  const { child, client } = fakeClient(t)
  await client.request({ action: 'connect' })
  const stopping = client.stop()
  const config = { name: '主机', url: 'https://example.org' }
  child.stdout.write(JSON.stringify({ event: 'status', config }) + '\n')
  child.stdout.write('{"event":"online"}\n')
  assert.equal(client.state.phase, 'stopping')
  assert.equal(client.state.working, true)
  child.stdout.end()
  child.emit('close', 0)
  await stopping
  assert.equal(client.state.phase, 'idle')
  assert.deepEqual(client.state.config, config)
  assert.equal(client.state.error, '')
})

test('等待系统代理时可取消，迟到的结果不会再次提交配对', async t => {
  let resolveRoute
  const pending = new Promise(resolve => { resolveRoute = resolve })
  const { child, client } = fakeClient(t, () => pending)
  await client.request({ action: 'connect', url: 'https://example.org' })
  const stopping = client.stop()
  resolveRoute('PROXY 127.0.0.1:12345')
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(child.stdin.read().toString(), '{"action":"stop"}\n')
  child.emit('close', 0)
  await stopping
  assert.equal(client.state.error, '')
})

test('本机工作台保持直连，忽略请求自带的代理', async t => {
  const { child, client } = fakeClient(t, () => assert.fail('回环地址不应请求代理解析'))
  await client.request({ action: 'connect', url: 'http://127.0.0.1:8787', proxy: 'invalid' })
  assert.deepEqual(JSON.parse(child.stdin.read()), { action: 'connect', url: 'http://127.0.0.1:8787' })
  child.emit('close', 1)
})

test('不支持的代理不会静默改为直连，也不回显代理内容', async t => {
  const { child, client } = fakeClient(t, async () => 'SOCKS5 internal-proxy:9000; DIRECT')
  await client.request({ action: 'connect', url: 'https://example.org' })
  await new Promise(resolve => setImmediate(resolve))
  assert(child.stdin.writableEnded)
  assert.equal(child.stdin.read(), null)
  child.emit('close', 0)
  assert.match(client.state.error, /系统代理/)
  assert(!JSON.stringify(client.state).includes('internal-proxy'))
})
