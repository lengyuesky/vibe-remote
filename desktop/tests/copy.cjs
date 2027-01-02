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
      'item/commandExecution/requestApproval', 'item/fileChange/requestApproval', 'item/agentMessage/delta', 'thread/compact/start']
    const oneOf = methods.map(name => ({ properties: { method: { enum: [name] } } }))
    for (const file of ['ClientRequest', 'ServerRequest', 'ServerNotification']) {
      writeFileSync(join(out, file + '.json'), JSON.stringify({ oneOf }))
    }
    return
  }
  const send = frame => console.log(JSON.stringify(frame))
  const source = '00000000-0000-4000-8000-000000000001'
  let threadId, commandId
  const changes = [{ kind: { type: 'update' }, path: 'test.txt', diff: '@@ -1 +1 @@\n-旧内容\n+新内容' }]
  const turns = []
  function item(value, event = 'completed') {
    send({ method: 'item/' + event, params: { threadId, item: { id: randomUUID(), ...value } } })
  }
  for await (const line of createInterface({ input: process.stdin })) {
    const { id, method, params, result } = JSON.parse(line)
    if (id == null) continue
    if (id === 'review-file' || id === 'review-command') {
      assert.equal(result.decision, 'decline')
      if (id === 'review-file') {
        send({ id: 'review-command', method: 'item/commandExecution/requestApproval', params: { threadId, command: '查看文件' } })
      } else {
        item({ type: 'agentMessage', text: '核对结束' })
        send({ method: 'turn/completed', params: { threadId, turn: turns[0] } })
      }
      continue
    }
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
      if (params.input[0].text === '核对请求') {
        send({ id: 'review-file', method: 'item/fileChange/requestApproval', params: { threadId, changes, reason: '长说明\n'.repeat(80) } })
        continue
      }
      if (params.input[0].text === '流式验证') {
        const itemId = randomUUID()
        const append = delta => send({ method: 'item/agentMessage/delta', params: { threadId, itemId, delta } })
        append('**选中的前文**\n\n```js\nconst value = 1\n```\n\n[文档][ref]\n\n活跃段落')
        const signal = AbortSignal.timeout(30000)
        while (!existsSync(join(process.env.HOME, 'append-markdown'))) await delay(20, null, { signal })
        append(' **新增文本**')
        while (!existsSync(join(process.env.HOME, 'finish-markdown'))) await delay(20, null, { signal })
        append('\n\n[ref]: https://example.org/\n\n<em>原样显示</em>')
      } else {
        if (params.input[0].text === '长对话验证') {
          for (let i = 0; i < 125; i++) item({ type: 'reasoning', summary: [`摘要 ${i}`] })
        }
        item({ type: 'agentMessage', text })
      }
      const total = params.input[0].text === '分支' ? 160000 : params.input[0].text === '主线' ? 190000 : 12352
      if (params.input[0].text === '主线') await delay(80)
      const outputTokens = params.input[0].text === '主线' ? 40 : 7
      const tokenUsage = {
        last: { inputTokens: total - outputTokens, outputTokens, totalTokens: total },
        total: { inputTokens: (total - outputTokens) * 3, outputTokens: outputTokens * 3, totalTokens: total * 3 },
        modelContextWindow: 200000,
      }
      if (params.input[0].text === '下一轮' || params.input[0].text === '已修改') {
        tokenUsage.modelContextWindow = 828000
        tokenUsage.total = { inputTokens: 5494000, outputTokens: 58000, totalTokens: 5552000 }
        if (params.input[0].text === '下一轮') delete tokenUsage.last
        else tokenUsage.last = { inputTokens: 210000, outputTokens: 1000, totalTokens: 211000 }
      }
      send({ method: 'thread/tokenUsage/updated', params: { threadId, tokenUsage } })
      if (params.input[0].text === '流式验证') {
        // 让浏览器在回合仍运行时确认已被实数校准，而非等 idle 才隐藏估算。
        const signal = AbortSignal.timeout(30000)
        while (!existsSync(join(process.env.HOME, 'finish-usage'))) await delay(20, null, { signal })
      }
      send({ method: 'turn/completed', params: { threadId, turn } })
    } else if (method === 'turn/steer') {
      assert.equal(params.expectedTurnId, turns[0].id)
      item({ type: 'commandExecution', id: commandId, status: 'failed', command: '查看文件', aggregatedOutput: '未找到文件' })
      item({ type: 'webSearch', query: '测试搜索' })
      item({ type: 'fileChange', changes })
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
    } else if (method === 'model/list') {
      send({
        id,
        result: {
          data: [
            { model: 'gpt-5-codex', isDefault: true, defaultReasoningEffort: 'high', supportedReasoningEfforts: [{ reasoningEffort: 'low' }, { reasoningEffort: 'high' }] },
            { model: 'gpt-5-mini', defaultReasoningEffort: 'low', supportedReasoningEfforts: [{ reasoningEffort: 'low' }, { reasoningEffort: 'medium' }] },
          ],
        },
      })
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
  const turns = (user, total) => panel.getByText(`对话 ${user}/${total} 轮 · 助手 ${total - user}`, { exact: true }).waitFor()
  const menu = panel.getByLabel('会话操作')
  const copy = panel.locator('.copy-session')
  await panel.locator('textarea:not([readonly])').waitFor()
  await turns(0, 0)
  await panel.getByText('未启动', { exact: true }).waitFor()
  await menu.click()
  assert(await copy.isDisabled())
  await menu.click()

  step('会话菜单跳过禁用项、循环移动和 Esc 归还焦点，重命名使用内建弹窗')
  assert.equal(await menu.getAttribute('aria-haspopup'), 'menu')
  await menu.press('ArrowDown')
  const actions = panel.getByRole('menu', { name: '会话菜单' })
  await actions.waitFor()
  assert.equal(await menu.getAttribute('aria-expanded'), 'true')
  assert.equal(await actions.locator(':focus').innerText(), '复制工作目录')
  await web.keyboard.press('ArrowUp')
  assert.equal(await actions.locator(':focus').innerText(), '删除网页记录')
  await web.keyboard.press('Escape')
  assert.equal(await menu.getAttribute('aria-expanded'), 'false')
  assert(await menu.evaluate(el => document.activeElement === el))
  async function openDialog(item, name = item) {
    await menu.click()
    await actions.getByRole('menuitem', { name: item, exact: true }).click()
    const dialog = web.getByRole('dialog', { name, exact: true })
    await dialog.waitFor()
    return dialog
  }
  await (await openDialog('删除网页记录')).getByText('取消').click()
  for (const title of ['临时名称', '原会话']) {
    const rename = await openDialog('重命名', '重命名会话')
    await rename.getByLabel('会话名称').fill(title)
    await rename.getByText('保存').click()
    await panel.locator('.empty h2').filter({ hasText: title }).waitFor()
  }

  async function send(text, reply) {
    await panel.getByLabel('消息', { exact: true }).fill(text)
    await panel.getByLabel('发送', { exact: true }).click()
    await panel.getByText(reply + '回复 ' + text, { exact: true }).waitFor()
    await panel.locator('.session-status.idle').waitFor()
  }
  step('完成首轮后在手机布局复制，等待独立线程期间禁止输入')
  await send('起点', '原文')
  await turns(1, 2)
  const usage = panel.locator('.usage .grow').filter({ hasText: '输入 12.345k · 输出 0.007k · 合计 12.352k Token · 窗口 200k' })
  await usage.waitFor()
  const meter = panel.getByRole('progressbar', { name: '上下文窗口占比' })
  assert.equal(await meter.getAttribute('aria-valuenow'), '6.2')
  assert.match(await meter.getAttribute('class'), /accent/)
  step('回退轮数限制和破坏性操作取消后保留会话')
  const rollback = await openDialog('回退对话')
  await rollback.getByRole('spinbutton').fill('101')
  assert(await rollback.getByText('确认回退').isDisabled())
  await rollback.getByRole('spinbutton').fill('1')
  assert(await rollback.getByText('确认回退').isEnabled())
  await rollback.getByText('取消').click()
  for (const name of ['压缩上下文', '结束进程']) await (await openDialog(name)).getByText('取消').click()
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
  await panel.locator('.context-meter.warning[aria-valuenow="80"]').waitFor()
  await web.setViewportSize(desktop)
  const tabs = web.locator('.tabs')
  await tabs.getByText('原会话', { exact: true }).click()
  await send('主线', '原文')
  await panel.locator('.context-meter.danger[aria-valuenow="95"]').waitFor()
  await panel.locator('.usage').getByText(/tok\/s/).waitFor()
  const prompts = panel.locator('article.user .plain')
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '主线'])
  await tabs.getByText('副本 · 原会话', { exact: true }).click()
  assert.deepEqual(await prompts.allInnerTexts(), ['起点', '分支'])

  step('切回手机布局后引用临时项目文件')
  await web.setViewportSize({ width: 320, height: 568 })
  await web.locator('.mobile-title').filter({ hasText: '副本 · 原会话' }).waitFor()
  const touch = await web.evaluate(() => navigator.maxTouchPoints > 0)
  const press = touch ? node => node.tap() : node => node.click()
  const input = panel.getByLabel('消息', { exact: true })
  const submit = panel.getByLabel('发送', { exact: true })
  step('多字节正文预警、嵌套拖入不闪烁，批量上传到附件上限')
  await input.fill('字'.repeat(32768))
  await panel.getByText('正文 96.0 / 96 KiB').waitFor()
  assert(await submit.isEnabled())
  await input.fill('字'.repeat(32769))
  await panel.getByText(/超过 96 KiB/).waitFor()
  assert(await submit.isDisabled())
  await input.fill('')
  const drag = (target, type) => target.evaluate(async (el, type) => {
    const event = new Event(type, { bubbles: true, cancelable: true })
    const files = type === 'drop' ? Array.from({ length: 16 }, (_, i) => new File(['文本'], `file-${i}.txt`)) : []
    Object.assign(event, { dataTransfer: { types: ['Files'], files } })
    el.dispatchEvent(event)
    await Promise.resolve()
    return el.closest('.compose-area').querySelector('.compose-status')?.textContent
  }, type)
  const compose = panel.locator('.compose')
  await drag(compose, 'dragenter')
  await drag(input, 'dragenter')
  await drag(compose, 'dragleave')
  await panel.getByText('松开以上传附件').waitFor()
  assert.match(await drag(input, 'drop'), /正在上传附件 1\/16/)
  assert.equal(await panel.locator('.drop-hint').count(), 0)
  await panel.getByText('附件 16/16，已达上限').waitFor()
  assert(await panel.getByLabel('上传附件').isDisabled())
  await panel.locator('.attachments .chip').evaluateAll(chips => chips.forEach(chip => chip.click()))
  assert.equal(await panel.locator('.attachments .chip').count(), 0)
  await input.fill('@before')
  await press(panel.locator('.suggestions button').filter({ hasText: 'before.txt' }))
  const attachment = panel.locator('.attachments .chip').filter({ hasText: 'before.txt' })
  await attachment.waitFor()
  step('手机布局下合并连续工具，展开长标题与输出')
  await input.fill('查看工具')
  await press(submit)
  const group = panel.locator('.tool-toggle.group')
  await group.filter({ hasText: '运行中' }).waitFor()
  await turns(3, 6)
  assert.equal(await group.getAttribute('aria-expanded'), 'false')
  assert((await group.boundingBox()).height <= 44)
  await press(group)
  const items = panel.locator('.tool-item')
  assert.equal(await items.count(), 2)
  await items.nth(1).locator('.lucide-square-terminal').waitFor()
  await press(items.nth(1).locator('.tool-toggle'))
  await items.nth(1).locator('pre .accent').filter({ hasText: '$ 查看文件' }).waitFor()
  await press(items.nth(1).locator('.tool-toggle'))
  await press(items.first().locator('.tool-toggle'))
  const detail = items.first().locator('pre')
  assert((await detail.innerText()).includes('记录'.repeat(2000)))
  assert(await panel.locator('.messages').evaluate(el => el.scrollWidth <= el.clientWidth))
  step('键盘选择发送方式、排队消息多行编辑和取消排队')
  const mode = panel.locator('.modes > button')
  await mode.press('ArrowUp')
  assert.equal(await mode.getAttribute('aria-expanded'), 'true')
  assert.equal(await panel.locator('.modes :focus').innerText(), '停止并发送')
  await web.keyboard.press('Escape')
  assert.equal(await mode.getAttribute('aria-expanded'), 'false')
  await mode.press('ArrowDown')
  await web.keyboard.press('ArrowDown')
  await web.keyboard.press('Enter')
  await mode.filter({ hasText: '排到下一轮' }).waitFor()
  await input.fill('原始队列')
  await press(submit)
  const editQueued = panel.getByLabel('编辑排队消息')
  await press(editQueued)
  const queueDialog = web.getByRole('dialog', { name: '编辑排队消息' })
  await queueDialog.getByRole('textbox').fill('放弃修改')
  await press(queueDialog.getByText('取消'))
  await press(editQueued)
  assert.equal(await queueDialog.getByRole('textbox').inputValue(), '原始队列')
  await queueDialog.getByRole('textbox').fill('第一行\n第二行')
  await press(queueDialog.getByText('保存'))
  await queueDialog.waitFor({ state: 'hidden' })
  assert.equal(await panel.locator('.queue .ellipsis').textContent(), '第一行\n第二行')
  await press(panel.getByTitle('取消排队'))
  await editQueued.waitFor({ state: 'hidden' })
  if (touch) await input.tap()
  await press(mode)
  await press(panel.getByRole('menuitemradio', { name: '尽快补充' }))
  if (touch) assert(await input.evaluate(el => el === document.activeElement))
  step('流式更新不收起工具详情，失败标记保持可见')
  await input.fill('轮内补充')
  await press(submit)
  await group.filter({ hasText: '1 条失败' }).filter({ hasText: '4 条工具记录' }).waitFor()
  assert.equal(await items.count(), 4)
  await items.nth(1).locator('.tool-toggle').filter({ hasText: '查看文件' }).waitFor()
  assert(await detail.isVisible())
  await items.nth(2).locator('.lucide-search').waitFor()
  await items.last().locator('.lucide-file-pen-line').waitFor()
  await press(items.last().locator('.tool-toggle'))
  await checkDiff(items.last().locator('pre'))
  await press(group)
  await panel.locator('.session-status.idle').waitFor()
  await turns(3, 7)
  step('Codex 只上报线程累计时不占用当前窗口，不显示虚假满格和速度')
  await send('下一轮', '副本')
  await turns(4, 9)
  const unknown = panel.getByText('当前上下文未知 · 窗口 828k', { exact: true })
  await unknown.waitFor()
  assert.match(await unknown.getAttribute('title'), /会话累计：输入 5,494,000 · 输出 58,000 · 合计 5,552,000 Token/)
  assert.equal(await meter.count(), 0)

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
  step('收到有效当次用量后恢复上下文显示，进度按 211k / 828k 计算')
  await panel.locator('.usage .grow').filter({ hasText: '输入 210k · 输出 1k · 合计 211k Token · 窗口 828k' }).waitFor()
  assert.equal(await meter.getAttribute('aria-valuenow'), '25.5')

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
  await press(panel.getByLabel('切换模型'))
  await press(panel.getByRole('menuitem', { name: '模型与权限…' }))
  const options = web.getByRole('dialog', { name: '模型与权限' })
  assert.equal(await options.getByLabel(/^沙箱/).inputValue(), 'read-only')
  await press(options.getByText('取消'))
  await web.setViewportSize(desktop)
  await press(tabs.getByText('副本 · 原会话', { exact: true }))
  await turns(3, 6)
  assert.equal(await input.inputValue(), '副本草稿')

  step('审批补丁保留滚动、行首颜色与完整原文，命令可单独核对')
  await input.fill('核对请求')
  await press(submit)
  const review = panel.getByLabel('请求详情')
  await checkDiff(review)
  assert(await review.evaluate(el => el.scrollHeight > el.clientHeight && el.scrollWidth <= el.clientWidth))
  await press(panel.getByText('拒绝', { exact: true }))
  await review.locator('.accent').filter({ hasText: '$ 查看文件' }).waitFor()
  await press(panel.getByText('拒绝', { exact: true }))
  await panel.getByText('核对结束').waitFor()
  await panel.locator('.session-status.idle').waitFor()

  step('连续 Markdown 增量保留前文 DOM 与选区，引用定义回填，代码和消息分别反馈复制状态')
  await input.fill('流式验证')
  await press(submit)
  const stream = panel.locator('article.assistant').filter({ hasText: '选中的前文' })
  const prefix = await stream.getByText('选中的前文', { exact: true }).elementHandle()
  await prefix.evaluate(el => {
    const range = document.createRange()
    range.selectNodeContents(el)
    getSelection().removeAllRanges()
    getSelection().addRange(range)
  })
  step('流式生成时本步估算随输出增加，真实用量在回合结束前校准')
  const live = panel.locator('.usage .live-output')
  const firstEstimate = await live.innerText()
  assert.match(firstEstimate, /^本步输出约 0\.\d{3}k$/)
  assert.equal(await meter.getAttribute('aria-valuenow'), '25.5')
  writeFileSync(join(env.HOME, 'append-markdown'), '')
  await stream.locator('.prose strong').filter({ hasText: '新增文本' }).waitFor()
  assert(await prefix.evaluate(el => el.isConnected && getSelection().toString() === '选中的前文'))
  assert(parseFloat((await live.innerText()).split(' ')[1]) > parseFloat(firstEstimate.split(' ')[1]))
  assert.equal(await meter.getAttribute('aria-valuenow'), '25.5')
  writeFileSync(join(env.HOME, 'finish-markdown'), '')
  await stream.getByRole('link', { name: '文档' }).waitFor()
  await usage.waitFor()
  assert.equal(await live.count(), 0)
  assert.equal(await meter.getAttribute('aria-valuenow'), '6.2')
  writeFileSync(join(env.HOME, 'finish-usage'), '')
  await panel.locator('.session-status.idle').waitFor()
  assert(await prefix.evaluate(el => el.isConnected && getSelection().toString() === '选中的前文'))
  assert.equal(await stream.locator('.prose em').count(), 0)
  await stream.getByText('<em>原样显示</em>').waitFor()
  // 复制仅写入本页内存，不触碰系统剪贴板。
  await web.evaluate(() => Object.defineProperty(navigator, 'clipboard', { configurable: true,
    value: { async writeText(text) { this.text = text } } }))
  const code = stream.locator('.copy-code')
  await press(code)
  await code.filter({ hasText: '已复制 ✓' }).waitFor()
  assert.equal(await web.evaluate(() => navigator.clipboard.text), 'const value = 1')
  await press(stream.getByLabel('复制消息'))
  await stream.getByLabel('已复制').waitFor()
  assert.match(await web.evaluate(() => navigator.clipboard.text), /^\*\*选中的前文\*\*/)
  await stream.getByLabel('复制消息').waitFor()
  assert.equal(await code.innerText(), '复制')
  await web.evaluate(() => { delete navigator.clipboard })

  step('长对话先挂载末尾 120 条，加载更早消息保持定位，上翻后新消息单独计数')
  await send('长对话验证', '副本')
  const earlier = panel.getByRole('button', { name: /加载更早消息/ })
  await earlier.waitFor()
  const mounted = await panel.locator('article').count()
  if (mounted !== 120) step(`长对话预期挂载 120 条，实际 ${mounted} 条，回到底部按钮可见：${await panel.locator('.jump').isVisible()}`)
  assert.equal(mounted, 120)
  await panel.locator('.messages').evaluate(el => { el.scrollTop = 0 })
  const jump = panel.locator('.jump button')
  await jump.waitFor()
  const anchor = await panel.locator('article').first().elementHandle()
  const before = await anchor.boundingBox()
  await press(earlier)
  await earlier.waitFor({ state: 'hidden' })
  assert(Math.abs((await anchor.boundingBox()).y - before.y) < 2)
  await send('上翻时续聊', '副本')
  await jump.getByText('2 条新消息').waitFor()
  await press(jump)
  await jump.waitFor({ state: 'hidden' })
  await turns(7, 14)
  await edit('已修改')
  await press(rewind)
  await dialog.getByText(/共 5 轮/).waitFor()
  await press(dialog.getByText('取消'))

  step('标签页标题栏可直接关闭当前会话标签，侧边栏可直接归档与恢复会话')
  await press(tabs.getByText('新会话', { exact: true }))
  await panel.locator('.empty h2').filter({ hasText: '新会话' }).waitFor()
  await press(tabs.getByRole('button', { name: '关闭标签 · 新会话', exact: true }))
  await tabs.getByText('新会话', { exact: true }).waitFor({ state: 'hidden' })
  const projects = web.locator('.projects')
  const newSessionEntry = projects.locator('.entry > button.grow').filter({ hasText: '新会话' })
  if (!await projects.isVisible()) await press(web.getByLabel('切换左栏'))
  await newSessionEntry.waitFor()
  await press(newSessionEntry)
  await tabs.getByText('新会话', { exact: true }).waitFor()
  if (!await projects.isVisible()) await press(web.getByLabel('切换左栏'))
  await press(projects.getByRole('button', { name: '归档会话 · 新会话', exact: true }))
  await web.getByText('已归档会话', { exact: true }).waitFor()
  await tabs.getByText('新会话', { exact: true }).waitFor({ state: 'hidden' })
  await newSessionEntry.waitFor({ state: 'hidden' })
  await press(projects.getByRole('button', { name: '归档', exact: true }))
  await projects.getByRole('button', { name: '恢复到列表 · 新会话', exact: true }).waitFor()
  await press(projects.getByRole('button', { name: '恢复到列表 · 新会话', exact: true }))
  await web.getByText('已恢复到列表', { exact: true }).waitFor()
  await press(projects.getByRole('button', { name: '返回活动会话', exact: true }))
  await newSessionEntry.waitFor()
  await press(tabs.getByText('副本 · 原会话', { exact: true }))
  await turns(7, 14)

  step('输入框分别显示当前模型与思考强度并支持各自快捷切换，左侧项目超过 5 条会话自动折叠并可展开收起')
  if (await web.locator('.dismiss').isVisible()) await press(web.locator('.dismiss'))
  const modelPicker = panel.getByLabel('切换模型')
  const effortPicker = panel.getByLabel('切换思考强度')
  await modelPicker.filter({ hasText: 'gpt-5-codex' }).waitFor()
  await effortPicker.filter({ hasText: 'high' }).waitFor()
  await press(effortPicker)
  await press(panel.getByRole('menuitemradio', { name: '低 · low' }))
  await effortPicker.filter({ hasText: 'low' }).waitFor()
  await press(modelPicker)
  await press(panel.getByRole('menuitemradio', { name: 'gpt-5-mini' }))
  await modelPicker.filter({ hasText: 'gpt-5-mini' }).waitFor()
  await press(modelPicker)
  await press(panel.getByRole('menuitemradio', { name: /^本机默认/ }))
  await modelPicker.filter({ hasText: 'gpt-5-codex' }).waitFor()
  await press(effortPicker)
  await press(panel.getByRole('menuitemradio', { name: /^本机默认/ }))
  await effortPicker.filter({ hasText: 'high' }).waitFor()
  if (!await projects.isVisible()) await press(web.getByLabel('切换左栏'))
  const groupEntries = projects.locator('.group').first().locator('.entry')
  const extraCount = Math.max(0, 6 - await groupEntries.count())
  if (await web.locator('.dismiss').isVisible()) await press(web.locator('.dismiss'))
  for (let i = 0; i < extraCount; i++) {
    await press(panel.getByRole('button', { name: '在当前项目新建会话', exact: true }))
    await panel.locator('.empty h2').filter({ hasText: '新会话' }).waitFor()
    await press(tabs.getByRole('button', { name: '关闭标签 · 新会话', exact: true }).first())
  }
  if (!await projects.isVisible()) await press(web.getByLabel('切换左栏'))
  assert.equal(await groupEntries.count(), 5)
  const expand = projects.getByRole('button', { name: '展开其余 1 条会话', exact: true })
  await expand.waitFor()
  await press(expand)
  assert.equal(await groupEntries.count(), 6)
  const collapse = projects.getByRole('button', { name: '收起多余会话', exact: true })
  await collapse.waitFor()
  await press(collapse)
  assert.equal(await groupEntries.count(), 5)
  for (let i = 0; i < extraCount; i++) {
    await press(projects.getByRole('button', { name: '归档会话 · 新会话', exact: true }).first())
  }
  await expand.waitFor({ state: 'hidden' })
  if (await web.locator('.dismiss').isVisible()) await press(web.locator('.dismiss'))
  await press(tabs.getByText('副本 · 原会话', { exact: true }))
  await turns(7, 14)
  while (await web.locator('.notice:not([inert])').count()) {
    await press(web.locator('.notice:not([inert])').first().getByLabel('关闭通知'))
  }
  await web.waitForFunction(() => !document.querySelector('.notice'))
}

async function checkDiff(pre) {
  await pre.locator('.accent').filter({ hasText: '@@ -1 +1 @@' }).waitFor()
  await pre.locator('.danger').filter({ hasText: '-旧内容' }).waitFor()
  await pre.locator('.success').filter({ hasText: '+新内容' }).waitFor()
  assert((await pre.textContent()).includes('@@ -1 +1 @@\n-旧内容\n+新内容'))
}

if (require.main === module) codex()
module.exports = { install, test }
