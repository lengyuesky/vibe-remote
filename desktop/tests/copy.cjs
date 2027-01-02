// 仅在临时 HOME 中安装 Codex 协议夹具，整个工作台测试无需原生 CLI 或模型服务。
const assert = require('node:assert/strict')
const { randomUUID } = require('node:crypto')
const { existsSync, readFileSync, writeFileSync } = require('node:fs')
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
      'thread/resume', 'thread/fork', 'thread/revert', 'turn/start', 'turn/steer', 'turn/interrupt', 'turn/started', 'turn/completed',
      'item/commandExecution/requestApproval', 'item/fileChange/requestApproval']
    const oneOf = methods.map(name => ({ properties: { method: { enum: [name] } } }))
    for (const file of ['ClientRequest', 'ServerRequest', 'ServerNotification']) {
      writeFileSync(join(out, file + '.json'), JSON.stringify({ oneOf }))
    }
    return
  }
  const send = frame => console.log(JSON.stringify(frame))
  const source = '00000000-0000-4000-8000-000000000001'
  let threadId, commandId
  const turns = []
  function item(value, event = 'completed') {
    send({ method: 'item/' + event, params: { threadId, item: { id: randomUUID(), ...value } } })
  }
  for await (const line of createInterface({ input: process.stdin })) {
    const { id, method, params } = JSON.parse(line)
    if (id == null) continue
    // 休眠后的预检和续聊会分别启动新进程，按原 ID 校验首次启动的目录。
    const saved = join(process.env.HOME, 'source-thread.json')
    if (method === 'thread/read' || method === 'thread/resume') {
      const thread = JSON.parse(readFileSync(saved, 'utf8'))
      assert.equal(params.threadId, thread.id)
      threadId = thread.id
      send({ id, result: { thread } })
    } else if (method === 'thread/start' || method === 'thread/fork') {
      if (method === 'thread/fork') {
        assert.equal(params.threadId, source)
        const signal = AbortSignal.timeout(15000)
        while (!existsSync(join(process.env.HOME, 'finish-copy'))) await delay(20, null, { signal })
      }
      threadId = method === 'thread/start' ? source : randomUUID()
      const thread = { id: threadId, cwd: params.cwd }
      if (method === 'thread/start') writeFileSync(saved, JSON.stringify(thread))
      send({ id, result: { thread } })
    } else if (method === 'turn/start') {
      assert.equal(params.threadId, threadId)
      const text = (threadId === source ? '原文' : '副本') + '回复 ' + params.input[0].text
      const turn = { id: randomUUID(), status: 'completed' }
      turns.unshift(turn)
      send({ id, result: { turn } })
      if (params.input[0].text === '等待更新测试') {
        const signal = AbortSignal.timeout(60000)
        while (!existsSync(join(process.env.HOME, 'finish-update-task'))) await delay(20, null, { signal })
      }
      if (params.input[0].text === '查看工具') {
        commandId = randomUUID()
        item({ type: 'mcpToolCall', server: '测试', tool: '长名称'.repeat(60), result: { text: '记录'.repeat(2000) } })
        item({ type: 'commandExecution', id: commandId, status: 'inProgress', command: '查看文件' }, 'started')
        continue
      }
      item({ type: 'agentMessage', text })
      send({ method: 'thread/tokenUsage/updated', params: { threadId, tokenUsage: {
        total: { inputTokens: 12345, outputTokens: 7, totalTokens: 12352 }, modelContextWindow: 200000,
      } } })
      send({ method: 'turn/completed', params: { threadId, turn } })
    } else if (method === 'turn/steer') {
      assert.equal(params.expectedTurnId, turns[0].id)
      item({ type: 'commandExecution', id: commandId, status: 'failed', command: '查看文件', aggregatedOutput: '未找到文件' })
      item({ type: 'webSearch', query: '测试搜索' })
      send({ id, result: {} })
      item({ type: 'agentMessage', text: '完成补充' })
      send({ method: 'turn/completed', params: { threadId, turn: turns[0] } })
    } else if (method === 'thread/turns/list') {
      assert.equal(params.sortDirection, 'desc')
      send({ id, result: { data: turns.slice(0, params.limit) } })
    } else if (method === 'thread/revert') {
      assert.equal(params.beforeTurnId, turns[1].id)
      turns.splice(0, 2)
      send({ id, result: {} })
    } else send({ id, result: { data: [] } })
  }
}

async function test(web, env, step) {
  step('主机重连后按上次新建配置预选 Shell，切换到 Codex 新建聊天')
  await web.getByTitle('折叠终端').click()
  const create = web.locator('.tabs').getByTitle('新建会话')
  const form = web.locator('#create-session')
  await create.click()
  await form.locator('.agent.active:enabled').filter({ hasText: 'Shell' }).waitFor()
  await form.locator('.agent').filter({ hasText: 'Codex' }).click()
  await form.locator('summary').click()
  await form.getByLabel(/^沙箱/).selectOption('read-only')
  await web.getByPlaceholder('可选', { exact: true }).fill('原会话')
  await web.getByRole('button', { name: '创建会话', exact: true }).click()
  await form.waitFor({ state: 'hidden' })
  step('同一浏览器重新打开工作台，新建自动选回 Codex 和只读沙箱，不复用名称')
  const reopened = await web.context().newPage()
  reopened.setDefaultTimeout(15000)
  try {
    await reopened.goto(new URL(web.url()).origin)
    await reopened.getByText('端到端加密', { exact: true }).waitFor()
    await reopened.getByTitle('在项目中新建会话').click()
    const again = reopened.locator('#create-session')
    await again.locator('.agent.active:enabled').filter({ hasText: 'Codex' }).waitFor()
    await again.locator('summary').filter({ hasText: 'read-only' }).waitFor()
    assert.equal(await again.getByLabel('会话名称').inputValue(), '')
  } finally { await reopened.close() }
  step('空白会话禁止复制')
  const panel = web.locator('.pane.focused')
  const turns = (user, total) => panel.getByText(`对话 ${user}/${total} 轮`, { exact: true }).waitFor()
  const menu = panel.getByLabel('会话操作')
  const copy = panel.locator('.copy-session')
  await panel.locator('textarea:not([readonly])').waitFor()
  await turns(0, 0)
  await panel.getByText('未启动', { exact: true }).waitFor()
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
  await turns(1, 2)
  const usage = panel.getByText('输入 12.345k · 输出 0.007k · 合计 12.352k Token · 窗口 200k', { exact: true })
  await usage.waitFor()
  const desktop = web.viewportSize()
  await web.setViewportSize({ width: 320, height: 568 })
  await web.locator('.mobile-title').filter({ hasText: '原会话' }).waitFor()
  await usage.waitFor()
  assert(await panel.locator('.usage').evaluate(el => el.scrollWidth <= el.clientWidth))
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
  await turns(1, 2)
  await send('分支', '副本')
  await turns(2, 4)
  await web.setViewportSize(desktop)
  const tabs = web.locator('.tabs')
  await tabs.getByText('原会话', { exact: true }).click()
  await send('主线', '原文')
  const prompts = panel.locator('article.user .plain')
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '主线'])
  await tabs.getByText('副本 · 原会话', { exact: true }).click()
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '分支'])

  step('切回手机布局后引用临时项目文件')
  await web.setViewportSize({ width: 320, height: 568 })
  await web.locator('.mobile-title').filter({ hasText: '副本 · 原会话' }).waitFor()
  const press = await web.evaluate(() => navigator.maxTouchPoints) ? node => node.tap() : node => node.click()
  const input = panel.getByLabel('消息', { exact: true })
  const submit = panel.getByLabel('发送', { exact: true })
  await input.fill('@before')
  await press(panel.locator('.suggestions button').filter({ hasText: 'before.txt' }))
  const attachment = panel.locator('.attachments .chip').filter({ hasText: 'before.txt' })
  await attachment.waitFor()
  step('手机布局下合并连续工具，展开长标题与输出')
  await input.fill('查看工具')
  await press(submit)
  const group = panel.locator('.tool-toggle.group')
  await group.filter({ hasText: '运行中' }).waitFor()
  await turns(3, 5)
  assert.equal(await group.getAttribute('aria-expanded'), 'false')
  assert((await group.boundingBox()).height <= 44)
  await press(group)
  const items = panel.locator('.tool-item')
  assert.equal(await items.count(), 2)
  await press(items.first().locator('.tool-toggle'))
  const detail = items.first().locator('pre')
  assert((await detail.innerText()).includes('记录'.repeat(2000)))
  assert(await panel.locator('.messages').evaluate(el => el.scrollWidth <= el.clientWidth))
  step('流式更新不收起工具详情，失败标记保持可见')
  await input.fill('轮内补充')
  await press(submit)
  await group.filter({ hasText: '1 条失败' }).filter({ hasText: '3 条工具记录' }).waitFor()
  assert.equal(await items.count(), 3)
  await items.nth(1).locator('.tool-toggle').filter({ hasText: '查看文件' }).waitFor()
  assert(await detail.isVisible())
  await press(group)
  await panel.locator('.session-status.idle').waitFor()
  await turns(3, 6)
  await send('下一轮', '副本')
  await turns(4, 8)

  step('轮内补充仅能保留历史编辑，取消不替换草稿')
  const edit = text => press(panel.locator('article.user').filter({ hasText: text }).getByRole('button', { name: '编辑', exact: true }))
  const dialog = web.getByRole('dialog', { name: '编辑已发消息' })
  await input.fill('尚未发送')
  await edit('轮内补充')
  await dialog.getByText(/替换输入框/).waitFor()
  assert.equal(await dialog.getByRole('checkbox').count(), 0)
  await press(dialog.getByText('取消'))
  assert.equal(await input.inputValue(), '尚未发送')
  await edit('轮内补充')
  await press(dialog.getByText('放入输入框'))
  assert.equal(await input.inputValue(), '轮内补充')
  assert.deepEqual((await prompts.allInnerTexts()).map(text => text.split('\n')[0]), ['起点', '分支', '查看工具', '轮内补充', '下一轮'])
  assert.equal(await attachment.count(), 0)

  step('按原生轮次回退两轮，补充不单独计数，原文放回输入框后由用户手动发送')
  await edit('查看工具')
  const rewind = dialog.getByLabel('回退到这条消息之前')
  assert(!await rewind.isChecked())
  await press(rewind)
  await dialog.getByText(/共 2 轮/).waitFor()
  await press(dialog.getByRole('button', { name: '回退并编辑' }))
  await panel.getByText(/已回退 2 轮对话/).waitFor()
  await turns(2, 4)
  assert.equal(await input.inputValue(), '查看工具')
  await attachment.waitFor()
  assert.equal(await attachment.count(), 1)
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '分支'])
  assert.equal(await panel.locator('article.tool').count(), 0)
  await send('已修改', '副本')
  await attachment.waitFor({ state: 'hidden' })
  await turns(3, 6)

  step('会话栏一键新建沿用当前项目与上次只读沙箱，原标签草稿和轮数保持不变')
  await input.fill('副本草稿')
  const quick = panel.getByRole('button', { name: '在当前项目新建会话', exact: true })
  const bar = panel.locator('.session-bar')
  assert(await bar.evaluate(el => el.scrollWidth <= el.clientWidth))
  await press(quick)
  await web.locator('.mobile-title').filter({ hasText: '新会话' }).waitFor()
  await turns(0, 0)
  assert.equal(await form.count(), 0)
  assert.equal(await input.inputValue(), '')
  assert.equal(await prompts.count(), 0)
  await panel.locator('.empty .path').filter({ hasText: '项目 A' }).waitFor()
  await press(panel.getByLabel('切换模型与思考强度'))
  const options = web.getByRole('dialog', { name: '模型与权限' })
  assert.equal(await options.getByLabel(/^沙箱/).inputValue(), 'read-only')
  await press(options.getByText('取消'))
  await web.setViewportSize(desktop)
  await press(tabs.getByText('副本 · 原会话', { exact: true }))
  await turns(3, 6)
  assert.equal(await input.inputValue(), '副本草稿')
}

if (require.main === module) codex()
module.exports = { install, test }
