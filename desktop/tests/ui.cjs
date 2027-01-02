// 加载实际生成的 Vue 界面，通过模拟 WebView 消息检查 IPC 约定，不启动真实更新或系统对话框。
const assert = require('node:assert/strict')
const { mkdir, mkdtemp } = require('node:fs/promises')
const { join, resolve } = require('node:path')

module.exports = async function testUI(browser, status, step) {
  const page = await browser.newPage({ viewport: { width: 940, height: 676 } })
  page.setDefaultTimeout(10000)
  const ui = name => page.getByTestId(name)
  const send = patch => page.evaluate(patch => window.pushStateChange(patch), patch)
  const requests = method => page.evaluate(method => window.requests.filter(r => r.method === method), method)
  const command = 'vibe-client connect https://example.org --code ABCDE-01234 --verify 1111-2222-3333-4444'
  let screenshots
  if (process.env.VIBE_DESKTOP_SCREENSHOTS) {
    const parent = resolve(process.env.VIBE_DESKTOP_SCREENSHOTS)
    await mkdir(parent, { recursive: true })
    screenshots = await mkdtemp(join(parent, 'vibe-'))
    console.log('本次截图保存至', screenshots)
  }

  async function capture(name) {
    await page.evaluate(() => document.fonts.ready.then(() => undefined))
    assert(await page.evaluate(() => {
      const main = document.querySelector('main')
      const scroll = document.querySelector('.scroll')
      const tools = [...document.querySelectorAll('.tool')]
      return tools.length === 4 && tools.every(tool => tool.scrollHeight <= tool.clientHeight && tool.scrollWidth <= tool.clientWidth) &&
        main.clientHeight <= innerHeight && scroll.scrollWidth === scroll.clientWidth &&
        document.documentElement.scrollWidth === innerWidth && document.querySelector('.brand img').naturalWidth > 0
    }), '窗口内容或图标异常')
    if (screenshots) await page.screenshot({ path: join(screenshots, name + '.png'), animations: 'disabled', scale: 'css' })
  }

  await page.route('**/*', route => {
    const url = new URL(route.request().url())
    if (url.origin !== 'https://desktop.invalid' ||
      !/^\/(index\.html|icon-192\.png|assets\/[\w.-]+)$/.test(url.pathname)) return route.abort()
    return route.fulfill({ path: join(__dirname, '../dist', url.pathname) })
  })
  await page.addInitScript(({ command, version }) => {
    let state = {
      phase: 'unpaired', version, config: null, hostname: '开发主机', history: [],
      tools: [{ name: 'codex', path: '/tools/codex' }, { name: 'claude', path: '' }, { name: 'pi', path: '/tools/pi' }, { name: 'opencode', path: '/tools/opencode' }],
      error: '', working: false, activeTasks: false, idleChats: 0, activityReason: '', tray: true, since: 0, retryAt: 0,
      update: { auto: true, checking: false, installing: false, ready: false, pending: false, version: '', error: '', checkedAt: 0 },
    }
    window.pushStateChange = ({ update, ...patch }) => {
      state = { ...state, ...patch, update: { ...state.update, ...update } }
      window.__vibeChange(state)
    }
    window.requests = []
    window.ipc = {
      postMessage(message) {
        const { id, method, payload } = JSON.parse(message)
        window.requests.push({ method, payload })
        let result = true
        if (method === 'snapshot') result = state
        if (method === 'preview') result = payload === command
          ? { url: 'https://example.org', verify: '1111-2222-3333-4444' } : null
        if (method === 'folders') result = ['/项目 A']
        if (method === 'auto-update') window.pushStateChange({ update: { auto: payload } })
        if (method === 'check-update') window.pushStateChange({ update: { checking: true, error: '' } })
        if (method === 'install-update') window.pushStateChange({ update: { installing: true } })
        if (id) window.__vibeReply(id, result)
      },
    }
  }, { command, version: status.version })

  step('桌面界面加载与配对输入')
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('https://desktop.invalid/index.html')
  await ui('pair-command').waitFor()
  assert.deepEqual(await page.locator('.tool .grow').allTextContents(), ['Codex', 'Claude Code', 'Pi', 'OpenCode'])
  await page.locator('.tool[title="/tools/pi"] .found').waitFor()
  await page.locator('.tool[title="/tools/opencode"] .found').waitFor()
  const iconColor = agent => page.locator('.tool .agent-icon.' + agent).evaluate(el => getComputedStyle(el).color)
  assert.equal(await iconColor('claude'), 'rgb(210, 116, 79)')
  assert.equal(await iconColor('codex'), 'rgb(36, 88, 204)')
  await capture('01-unpaired')
  await page.setViewportSize({ width: 840, height: 600 })
  await capture('01-narrow')
  await page.setViewportSize({ width: 940, height: 676 })
  await ui('pair-command').fill(command + ' --shell')
  await page.locator('.preview.invalid').waitFor()
  assert(await ui('pair-submit').isDisabled())
  await ui('pair-command').fill(command)
  await page.locator('.preview code').waitFor()
  assert(await ui('pair-submit').isDisabled())
  await ui('add-root').click()
  await ui('pair-submit').click()
  assert.deepEqual(await requests('connect'), [{
    method: 'connect', payload: { command, name: '开发主机', roots: ['/项目 A'], shell: false },
  }])

  step('未完成的编辑阻止安装，支持关闭自动更新与手动检查')
  assert.deepEqual(await requests('editing'), [{ method: 'editing', payload: true }])
  await ui('updates').click()
  assert(await ui('auto-update').isChecked())
  await send({ update: { pending: true, version: '9.8.7' } })
  assert.match(await ui('update-status').innerText(), /等待更新 v9.8.7：请先完成或取消正在编辑的设置/)
  assert(await ui('check-update').isDisabled())
  await send({ update: { pending: false, version: '' } })
  await ui('auto-update').uncheck({ force: true })
  assert.deepEqual(await requests('auto-update'), [{ method: 'auto-update', payload: false }])
  await ui('check-update').click()
  assert(await ui('check-update').isDisabled())
  assert.match(await ui('update-status').innerText(), /正在检查/)
  await send({ update: { checking: false, checkedAt: Date.now(), error: '检查失败' } })
  assert.match(await ui('update-status').innerText(), /检查失败/)
  await send({ update: { error: '', version: '9.8.7' } })
  assert.match(await ui('update-status').innerText(), /发现新版本 v9\.8\.7/)
  assert(await ui('install-update').isDisabled())
  await page.getByText('请先完成或取消正在编辑的设置。').waitFor()

  step('上线与窄窗口布局，连接期间禁止更改权限')
  const config = { ...status.config, roots: ['/项目 A'] }
  await send({ config, phase: 'starting' })
  await send({ phase: 'online', since: Date.now(), activeTasks: true })
  await ui('stop').waitFor()
  assert.equal(await ui('host-fingerprint').innerText(), config.fingerprint)
  await page.getByText('任务或终端运行中', { exact: false }).waitFor()
  assert.deepEqual((await requests('editing')).at(-1), { method: 'editing', payload: false })
  await capture('02-online')
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.setViewportSize({ width: 768, height: 556 })
  assert.equal(await iconColor('codex'), 'rgb(128, 183, 255)')
  assert.equal(await iconColor('claude'), 'rgb(210, 116, 79)')
  await capture('02-compact')
  await ui('permissions').click()
  assert(await ui('shell').isDisabled())
  assert(await ui('save-access').isDisabled())
  await capture('03-permissions')

  step('在线和重连时可直接安装，保护任务、终端和其他接入端')
  await ui('updates').click()
  await capture('04-updates')
  assert(await ui('install-update').isDisabled())
  for (const phase of ['online', 'retrying']) {
    await send({ phase, activeTasks: false })
    assert(await ui('install-update').isEnabled())
    await page.getByText('安装前会自动断开连接，重启后自动重连。').waitFor()
    await send({ activeTasks: true, idleChats: 2, activityReason: '' })
    assert(await ui('install-update').isEnabled())
    await page.getByText(/将自动释放 2 个空闲聊天进程/).waitFor()
    await send({ idleChats: 0, activityReason: '1 个对话等待审批' })
    assert(await ui('install-update').isDisabled())
    await page.getByText('1 个对话等待审批', { exact: true }).waitFor()
  }
  for (const phase of ['stopping', 'busy', 'failed', 'starting', 'loading']) {
    await send({ phase, activeTasks: false })
    assert(await ui('install-update').isDisabled())
  }
  assert.deepEqual(await requests('install-update'), [])
  await send({ phase: 'idle', activeTasks: true })
  assert(await ui('install-update').isDisabled())
  await send({ activeTasks: false })

  step('重新检查失败后撤下旧版安装入口，恢复检查后才允许安装')
  assert(await ui('install-update').isEnabled())
  await ui('check-update').click()
  assert(await ui('install-update').isDisabled())
  await send({ update: { checking: false, checkedAt: Date.now(), version: '', error: '检查失败' } })
  assert.match(await ui('update-status').innerText(), /检查失败/)
  assert.equal(await ui('install-update').count(), 0)
  assert.deepEqual(await requests('install-update'), [])
  await ui('check-update').click()
  await send({ update: { checking: false, checkedAt: Date.now(), version: '9.8.8' } })
  assert.match(await ui('update-status').innerText(), /发现新版本 v9\.8\.8/)
  await send({ phase: 'online' })
  await ui('install-update').click()
  assert.deepEqual(await requests('install-update'), [{ method: 'install-update', payload: null }])
  assert.deepEqual(await requests('stop'), [])
  assert.match(await ui('update-status').innerText(), /正在下载并校验安装包.*自动重连/)
  await ui('overview').click()
  assert(await ui('stop').isDisabled())
  await send({ activeTasks: true, activityReason: '1 个任务运行中、2 个终端未关闭', update: { ready: true } })
  assert(await ui('stop').isEnabled())
  await ui('updates').click()
  assert.match(await ui('update-status').innerText(), /等待更新 v9.8.8：1 个任务运行中、2 个终端未关闭/)
  await send({ activityReason: '1 个常驻对话需取消常驻或结束进程' })
  assert.match(await ui('update-status').innerText(), /常驻对话需取消常驻/)
  await capture('05-waiting')
  await send({ activityReason: '', idleChats: 1 })
  assert.match(await ui('update-status').innerText(), /正在释放 1 个空闲聊天进程/)
  await send({ idleChats: 0 })
  await send({ activeTasks: false })
  assert.match(await ui('update-status').innerText(), /正在断开连接.*自动重连/)
  assert(await ui('check-update').isDisabled())
  assert(await ui('auto-update').isDisabled())
  assert.equal(await ui('install-update').count(), 0)
  await page.close()
}
