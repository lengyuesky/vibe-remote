// 仅在临时 HOME 中安装 Codex 协议夹具，整个工作台测试无需原生 CLI 或模型服务。
const assert = require('node:assert/strict')
const { randomUUID } = require('node:crypto')
const { existsSync, writeFileSync } = require('node:fs')
const { join } = require('node:path')
const { createInterface } = require('node:readline')
const { setTimeout: delay } = require('node:timers/promises')

function install(env) {
  env.VIBE_TEST_NODE = process.execPath
  env.VIBE_TEST_CODEX = __filename
  env.PATH = env.HOME + ':' + env.PATH
  writeFileSync(join(env.HOME, 'codex'), '#!/bin/sh\nexec "$VIBE_TEST_NODE" "$VIBE_TEST_CODEX" "$@"\n', { mode: 0o700 })
}

async function codex() {
  const [, , action, command, , out] = process.argv
  if (action === '--version') return console.log('codex-cli 1.0.0')
  if (action === '--help') return console.log('app-server')
  assert.equal(action, 'app-server')
  if (command === 'generate-json-schema') {
    const methods = ['initialize', 'thread/start', 'thread/list', 'thread/read', 'thread/turns/list',
      'thread/resume', 'thread/fork', 'turn/start', 'turn/interrupt', 'turn/started', 'turn/completed',
      'item/commandExecution/requestApproval', 'item/fileChange/requestApproval']
    const oneOf = methods.map(name => ({ properties: { method: { enum: [name] } } }))
    for (const file of ['ClientRequest', 'ServerRequest', 'ServerNotification']) {
      writeFileSync(join(out, file + '.json'), JSON.stringify({ oneOf }))
    }
    return
  }
  const send = frame => console.log(JSON.stringify(frame))
  const source = '00000000-0000-4000-8000-000000000001'
  let threadId
  for await (const line of createInterface({ input: process.stdin })) {
    const { id, method, params } = JSON.parse(line)
    if (!id) continue
    if (method === 'thread/start' || method === 'thread/fork') {
      if (method === 'thread/fork') {
        assert.equal(params.threadId, source)
        const signal = AbortSignal.timeout(15000)
        while (!existsSync(join(process.env.HOME, 'finish-copy'))) await delay(20, null, { signal })
      }
      threadId = method === 'thread/start' ? source : randomUUID()
      send({ id, result: { thread: { id: threadId } } })
    } else if (method === 'turn/start') {
      assert.equal(params.threadId, threadId)
      const text = (threadId === source ? '原文' : '副本') + '回复 ' + params.input[0].text
      const turn = { id: randomUUID(), status: 'completed' }
      send({ id, result: { turn } })
      send({ method: 'item/completed', params: { threadId, item: { id: randomUUID(), type: 'agentMessage', text } } })
      send({ method: 'turn/completed', params: { threadId, turn } })
    } else send({ id, result: { data: [] } })
  }
}

async function test(web, env, step) {
  step('从工作台新建聊天，空白会话禁止复制')
  await web.getByTitle('折叠终端').click()
  await web.locator('.tabs').getByTitle('新建会话').click()
  await web.locator('#create-session .agent').filter({ hasText: 'Codex' }).click()
  await web.getByPlaceholder('可选', { exact: true }).fill('原会话')
  await web.getByRole('button', { name: '创建会话', exact: true }).click()
  const panel = web.locator('.pane.focused')
  const menu = panel.getByLabel('会话操作')
  const copy = panel.locator('.copy-session')
  await panel.locator('textarea:not([readonly])').waitFor()
  await menu.click()
  assert(await copy.isDisabled())
  await menu.click()

  async function send(text, reply) {
    await panel.getByLabel('消息', { exact: true }).fill(text)
    await panel.getByLabel('发送', { exact: true }).click()
    await panel.getByText(reply + '回复 ' + text, { exact: true }).waitFor()
    await panel.locator('.session-status.idle').waitFor()
  }
  step('完成首轮后在手机布局复制，等待独立线程期间禁止输入')
  await send('起点', '原文')
  const desktop = web.viewportSize()
  await web.setViewportSize({ width: 320, height: 568 })
  await web.locator('.mobile-title').filter({ hasText: '原会话' }).waitFor()
  await menu.click()
  await copy.waitFor()
  const bounds = await copy.boundingBox()
  assert(bounds && bounds.x >= 0 && bounds.x + bounds.width <= 320)
  await copy.click()
  await web.locator('.mobile-title').filter({ hasText: '副本 · 原会话' }).waitFor()
  await panel.getByText('正在复制会话', { exact: false }).waitFor()
  assert.equal(await panel.locator('textarea').count(), 0)
  writeFileSync(join(env.HOME, 'finish-copy'), '')

  step('副本继承首轮，原会话和副本分别续聊')
  await panel.getByText('原文回复 起点', { exact: true }).waitFor()
  await send('分支', '副本')
  await web.setViewportSize(desktop)
  const tabs = web.locator('.tabs')
  await tabs.getByText('原会话', { exact: true }).click()
  await send('主线', '原文')
  const prompts = panel.locator('article.user .plain')
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '主线'])
  await tabs.getByText('副本 · 原会话', { exact: true }).click()
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '分支'])
}

if (require.main === module) codex()
module.exports = { install, test }
