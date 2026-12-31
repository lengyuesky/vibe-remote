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

test('取消配对后同步已保存的绑定，忽略迟到的上线事件', async t => {
  const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stdin: new PassThrough() })
  t.mock.method(require('node:child_process'), 'spawn', () => child)
  const { Client } = require('../client.cjs')
  const client = new Client('fixture')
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
