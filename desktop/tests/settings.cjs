// node desktop/tests/e2e.cjs --settings 仅使用临时站点、隔离主机和三个独立的浏览器配置。
const assert = require('node:assert/strict')
const { randomBytes } = require('node:crypto')
const { readFile } = require('node:fs/promises')

const button = (scope, name) => scope.getByRole('button', { name, exact: true })
const choose = (page, title, action) => button(page.getByRole('dialog', { name: title, exact: true }), action).click()
const pages = ['通用', '外观', '对话', '智能体', '终端', '编辑器', 'Git', '通知', '快捷键',
  '账号与安全', '主机管理', '系统管理', '存储与数据', '高级', '关于']
const mobilePages = ['通用', '外观', '对话', '通知', '智能体', '终端', '编辑器', 'Git',
  '主机管理', '存储与数据', '账号与安全', '系统管理', '高级', '关于']

async function openSettings(page, phone = false) {
  if (phone) {
    const nav = page.getByRole('navigation', { name: '主导航' })
    if (await nav.isVisible()) await nav.getByRole('button', { name: '设置', exact: true }).tap()
    else await button(page, '偏好设置').tap()
    const panel = page.locator('.settings-inline')
    await panel.waitFor()
    return panel
  }
  await button(page, '偏好设置').click()
  const dialog = page.getByRole('dialog', { name: '偏好设置' })
  await dialog.waitFor()
  return dialog
}

async function layouts({ web, mobile, step }) {
  await mobile.setViewportSize({ width: 320, height: 568 })
  for (const page of [web, mobile]) {
    const phone = page === mobile
    const panel = await openSettings(page, phone)
    const nav = panel.getByRole('navigation', { name: '设置分类' })
    const expected = phone ? mobilePages : pages
    if (phone) {
      step('手机设置为主屏 iOS 分组列表，保留底栏且隐藏纯桌面快捷键项')
      assert.equal(await page.getByRole('dialog', { name: '偏好设置' }).count(), 0)
      assert(await page.getByRole('navigation', { name: '主导航' }).isVisible())
      assert.deepEqual(await nav.locator('.ios-row .ios-label').allInnerTexts(), expected)
      assert.equal(await button(nav, '退出登录').count(), 1)
    } else {
      assert.deepEqual(await nav.getByRole('button').allInnerTexts(), expected)
    }
    for (const name of expected) {
      step((phone ? '手机' : '桌面') + '设置可访问且无横向溢出 · ' + name)
      if (phone) await button(nav, name).tap()
      else await button(nav, name).click()
      const content = panel.getByRole('region', { name, exact: true })
      await content.waitFor()
      assert.equal(await nav.isVisible(), !phone)
      if (phone) assert(!await page.getByRole('navigation', { name: '主导航' }).isVisible())
      if (name === '主机管理') await content.getByLabel('最大并行任务数').waitFor()
      if (name === '智能体') {
        await content.getByText('Codex', { exact: true }).waitFor()
        assert.equal(await content.locator('input,textarea').count(), 0)
      }
      if (name === '高级') {
        await button(content, '连接诊断').click()
        await content.getByText(/服务端响应 \d+ ms/).waitFor()
      }
      assert(await content.evaluate(el => el.scrollWidth <= el.clientWidth + 1))
      if (phone) await button(panel, '返回设置列表').tap()
    }
    step('设置搜索同时匹配多个词，回车打开首个匹配项')
    const search = panel.getByLabel('搜索设置')
    await search.fill('字号 缩放')
    if (phone) assert.deepEqual(await nav.locator('.ios-row .ios-label').allInnerTexts(), ['外观'])
    else assert.deepEqual(await nav.getByRole('button').allInnerTexts(), ['外观'])
    await search.press('Enter')
    await panel.getByLabel('界面密度').waitFor()
    if (!phone) await search.fill('')
  }
}

async function preferences({ web, mobile, api, step }) {
  step('桌面主题同步至手机，密度仅限本机')
  const desk = web.getByRole('dialog', { name: '偏好设置' })
  const phone = mobile.locator('.settings-inline')
  const back = button(phone, '返回设置列表')
  const sync = phone.getByRole('checkbox', { name: /同步当前账号的偏好/ })
  const active = (scope, name) => scope.getByRole('button', { name, pressed: true, exact: true }).waitFor()
  await desk.getByLabel('界面密度').selectOption('compact')
  await button(desk, '深色').click()
  await active(phone, '深色')
  assert.equal(await phone.getByLabel('界面密度').inputValue(), 'normal')
  assert.deepEqual((await api('state')).preferences, { theme: 'dark' })

  step('手机关闭同步后保留本机主题，重载仍然生效')
  await back.tap()
  await phone.getByLabel('搜索设置').fill('')
  await button(phone, '通用').tap()
  await sync.uncheck()
  await phone.getByText('仅保存在本机').waitFor()
  await back.tap()
  await button(phone, '外观').tap()
  await button(phone, '浅色').tap()
  await mobile.reload()
  await openSettings(mobile, true)
  await button(phone, '外观').tap()
  await active(phone, '浅色')
  await back.tap()
  await button(phone, '通用').tap()
  assert(!await sync.isChecked())
  assert.deepEqual((await api('state')).preferences, { theme: 'dark' })
  await sync.check()
  await back.tap()
  await button(phone, '外观').tap()
  await active(phone, '深色')
  await back.tap()

  step('偏好导出仅含个人设置，恢复外观不改变终端')
  await button(desk, '终端').click()
  await desk.getByLabel('光标样式').selectOption('bar')
  await button(desk, '存储与数据').click()
  await desk.getByRole('tab', { name: '本机浏览器' }).click()
  const [download] = await Promise.all([web.waitForEvent('download'), button(desk, '导出偏好').click()])
  const data = JSON.parse(await readFile(await download.path(), 'utf8'))
  assert.deepEqual(Object.keys(data).sort(), ['format', 'preferences'])
  assert.equal(data.format, 'vibe-preferences-v1')
  assert.equal(data.preferences.theme, 'dark')
  assert.equal(data.preferences.density, 'compact')
  assert.equal(data.preferences.terminalCursor, 'bar')
  assert.deepEqual(Object.keys(data.preferences).sort(), [
    'theme', 'text', 'zoom', 'family', 'density', 'reduceMotion', 'left', 'right', 'leftSize', 'rightSize', 'shellSize',
    'startPage', 'defaultAgent', 'confirmClose', 'sendWithEnter', 'autoScroll', 'collapseThinking', 'collapseTools',
    'keySearch', 'keySettings', 'keyCreate', 'keyLeft', 'keyRight', 'keyTerminal', 'keyActivity',
    'terminal', 'terminalFamily', 'terminalCursor', 'terminalBlink', 'terminalScrollback', 'terminalCopy', 'terminalPaste',
    'editorSize', 'editorWrap', 'editorIndent', 'editorLines', 'gitDiff', 'gitWrap', 'gitRefresh', 'gitConfirmStage',
  ].sort())
  await button(desk, '外观').click()
  await button(desk, '恢复默认值').click()
  await choose(web, '恢复默认值', '恢复')
  await active(desk, '跟随系统')
  assert.equal(await desk.getByLabel('界面密度').inputValue(), 'normal')
  await button(desk, '终端').click()
  assert.equal(await desk.getByLabel('光标样式').inputValue(), 'bar')

  step('导入拒绝未知字段且不部分生效，原始导出文件可还原')
  async function load(file, result) {
    await button(desk, '存储与数据').click()
    await desk.getByRole('tab', { name: '本机浏览器' }).click()
    await desk.locator('input[type=file]').setInputFiles({
      name: 'preferences.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(file)),
    })
    await choose(web, '导入偏好', '导入')
    await web.getByText(result).waitFor()
  }
  await load({ ...data, preferences: { ...data.preferences, policy: {} } }, /未导入/)
  await button(desk, '外观').click()
  await active(desk, '跟随系统')
  await load(data, '已导入个人偏好')
  step('通知同时保留成功和错误，超过三条淘汰最早一条，手动关闭不影响其余通知')
  const success = web.getByRole('status').filter({ hasText: '已导入个人偏好' })
  const failure = web.getByRole('alert').filter({ hasText: '未导入' })
  assert.equal(await success.getAttribute('aria-live'), 'polite')
  assert.equal(await failure.getAttribute('aria-live'), 'assertive')
  const oversized = web.getByRole('alert').filter({ hasText: '偏好文件不能超过' })
  for (let i = 0; i < 2; i++) {
    await desk.locator('input[type=file]').setInputFiles({
      name: 'large.json', mimeType: 'application/json', buffer: Buffer.alloc(65537),
    })
    await oversized.nth(i).waitFor()
  }
  await failure.waitFor({ state: 'hidden' })
  assert.equal(await button(web, '关闭通知').count(), 3)
  await button(success, '关闭通知').click()
  await success.waitFor({ state: 'hidden' })
  assert.equal(await oversized.count(), 2)
  await button(oversized.first(), '关闭通知').click()
  await button(oversized, '关闭通知').click()
  await button(desk, '外观').click()
  await active(desk, '深色')
  assert.equal(await desk.getByLabel('界面密度').inputValue(), 'compact')
}

async function sharedTabs({ web, origin, api, step }) {
  step('同一浏览器打开两个标签页，关闭同步后修改仅保存在本机')
  const desk = web.getByRole('dialog')
  await button(desk, '通用').click()
  await desk.getByText('已同步', { exact: true }).waitFor()
  const other = await web.context().newPage()
  other.setDefaultTimeout(15000)
  await other.goto(origin)
  const panel = await openSettings(other)
  const sync = scope => scope.getByRole('checkbox', { name: /同步当前账号的偏好/ })
  await sync(desk).uncheck()
  await panel.getByText('仅保存在本机').waitFor()
  await button(panel, '外观').click()
  await button(panel, '浅色').click()
  await panel.getByLabel('界面密度').selectOption('normal')
  await button(desk, '外观').click()
  await desk.getByRole('button', { name: '浅色', pressed: true }).waitFor()
  await web.waitForFunction(() => document.documentElement.dataset.density === 'normal')
  await button(desk, '高级').click()
  await button(desk, '连接诊断').click()
  await desk.getByText(/服务端响应 \d+ ms/).waitFor()
  await button(desk, '通用').click()
  assert.equal(await sync(desk).isChecked(), false)
  assert.equal((await api('state')).preferences.theme, 'dark')
  await sync(desk).check()
  await panel.getByRole('button', { name: '深色', pressed: true }).waitFor()
  step('离线标签页修改偏好后关闭，由仍在线的标签页接着同步')
  await other.evaluate(() => window.dispatchEvent(new Event('offline')))
  await button(panel, '通用').click()
  await panel.getByText('离线', { exact: true }).waitFor()
  const saved = web.waitForResponse(res => res.url() === origin + '/api/preferences' && res.ok())
  await panel.getByLabel('默认选择的智能体').selectOption('claude')
  await other.close()
  await saved
  await desk.getByText('已同步', { exact: true }).waitFor()
  assert.equal(await desk.getByLabel('默认选择的智能体').inputValue(), 'claude')
  assert.equal((await api('state')).preferences.defaultAgent, 'claude')

  step('通知跟随订阅变化，未保存的通知草稿保留并提示重新载入')
  await button(desk, '通知').click()
  // 临时站点仅保存占位订阅，不请求系统权限，也不产生任何推送事件。
  const endpoint = 'https://web.push.apple.com/test'
  const quiet = { start: 1320, end: 420, offset: 480 }
  await api('push', { kinds: ['question'], endpoint, quiet, silent: true })
  const question = desk.getByRole('checkbox', { name: '等待回答' })
  await desk.getByLabel('开始时间').waitFor()
  assert(await question.isChecked())
  assert.equal(await desk.getByLabel('开始时间').inputValue(), '22:00')
  assert.equal(await desk.getByLabel('结束时间').inputValue(), '07:00')
  assert(!await desk.getByLabel('允许通知声音').isChecked())
  const editable = await question.isEnabled()
  if (editable) await desk.getByLabel('等待审批').check()
  await api('push', { kinds: ['question'], endpoint, silent: false })
  if (editable) {
    await button(desk, '重新载入').waitFor()
    assert(await desk.getByLabel('等待审批').isChecked())
    assert(await button(desk, '保存通知设置').isDisabled())
    await button(desk, '重新载入').click()
  }
  await desk.getByLabel('开始时间').waitFor({ state: 'hidden' })
  assert(await desk.getByLabel('允许通知声音').isChecked())
  await api('push', { kinds: [] })
  await desk.getByRole('checkbox', { name: '等待回答', checked: false }).waitFor()
}

async function legacyPreferences({ web, origin, api, step }) {
  step('旧服务端没有账号标识时按浏览器保存偏好，刷新后仍可用')
  const previous = (await api('state')).preferences
  const page = await web.context().newPage()
  page.setDefaultTimeout(15000)
  try {
    // WebKit 在已有 Service Worker 时不会把所有请求交给 Playwright 路由。
    await page.addInitScript(() => {
      const fetch = window.fetch.bind(window)
      window.fetch = async (...args) => {
        const response = await fetch(...args)
        if (!response.ok || new URL(response.url).pathname !== '/api/state') return response
        const data = await response.json()
        delete data.accountId
        delete data.preferences
        delete data.pushQuiet
        delete data.pushSilent
        return Response.json(data)
      }
    })
    await page.goto(origin)
    const dialog = await openSettings(page)
    await dialog.getByText('连接支持同步的服务端后可启用。').waitFor()
    await button(dialog, '编辑器').click()
    await dialog.getByLabel('缩进宽度').selectOption('6')
    await button(dialog, 'Git').click()
    await dialog.getByLabel('刷新方式').selectOption('manual')
    await page.reload()
    await openSettings(page)
    await button(dialog, '编辑器').click()
    assert.equal(await dialog.getByLabel('缩进宽度').inputValue(), '6')
    await button(dialog, 'Git').click()
    assert.equal(await dialog.getByLabel('刷新方式').inputValue(), 'manual')
    assert.deepEqual((await api('state')).preferences, previous)
    step('旧服务端保留事件订阅入口，隐藏无法保存的通知选项')
    await button(dialog, '通知').click()
    await dialog.getByText('请升级服务端以设置通知声音和定时免打扰。').waitFor()
    await dialog.getByLabel('等待审批').waitFor()
    assert.equal(await dialog.getByLabel('允许通知声音').count(), 0)
    assert.equal(await dialog.getByLabel('定时免打扰').count(), 0)
  } finally { await page.close() }
}

// 仅给临时浏览器的缓存区写入占位数据。检查键是否保留，无需解密任何记录。
async function cacheKeys(page, seed = false) {
  return page.evaluate(async seed => {
    const db = await new Promise((resolve, reject) => {
      const req = indexedDB.open('vibe')
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => reject(req.error)
    })
    try {
      const store = db.transaction('vault', seed ? 'readwrite' : 'readonly').objectStore('vault')
      if (seed) {
        for (const key of ['catalog', 'trace', 'layout', 'draft', 'receipt']) {
          store.add({ iv: new Uint8Array(12), body: new ArrayBuffer(48) }, 'cache/' + key + '/test')
        }
      }
      const keys = store.getAllKeys()
      await new Promise((resolve, reject) => {
        store.transaction.oncomplete = resolve
        store.transaction.onabort = () => reject(store.transaction.error)
      })
      return keys.result
    } finally { db.close() }
  }, seed)
}

async function storage({ web, host, step }) {
  const dialog = web.getByRole('dialog')
  step('从主机管理快捷入口直达开发主机数据可视化与压缩整理')
  await button(dialog, '主机管理').click()
  await dialog.getByText('接入端数据', { exact: true }).waitFor()
  await button(dialog, '管理数据').click()
  await dialog.getByText('Vibe Remote 接入端总占用', { exact: true }).waitFor()
  await dialog.locator('.storage-bar').waitFor()
  await button(dialog, '压缩整理数据库').click()
  await choose(web, '压缩整理数据库', '开始压缩')
  await button(web.getByRole('status').filter({ hasText: /数据库整理完成|已完成 WAL 整理/ }), '关闭通知').click()

  await cacheKeys(web, true)
  await dialog.getByRole('tab', { name: '本机浏览器' }).click()
  const remaining = new Set(['catalog', 'trace', 'layout', 'draft', 'receipt'])
  for (const [key, name] of [['catalog', '项目与会话目录'], ['trace', '会话消息与终端快照'], ['layout', '工作台标签与布局']]) {
    step('清理' + name + '，保留其他分类、草稿、回执和信任信息')
    await button(dialog.locator('.row').filter({ hasText: name }), '清理').click()
    await choose(web, '清理本地缓存', '清理')
    await button(web.getByRole('status').filter({ hasText: '已清理本地缓存' }), '关闭通知').click()
    const keys = await cacheKeys(web)
    remaining.delete(key)
    assert.deepEqual(keys.filter(k => k.endsWith('/test')).sort(), [...remaining].map(k => 'cache/' + k + '/test').sort())
    for (const k of ['identity', 'cache/offline', 'pin/' + host.id]) assert(keys.includes(k))
  }
}

async function policy({ web, mobile, api, step }) {
  step('未保存的站点设置可以取消离开，同步时不覆盖手机草稿')
  const { loginDevices } = await api('state')
  const desk = web.getByRole('dialog')
  const phone = await openSettings(mobile, true)
  await button(phone, '系统管理').tap()
  await phone.getByLabel('站点名称').fill('手机草稿')
  await button(desk, '系统管理').click()
  await desk.getByLabel('站点名称').fill('临时工作台')
  await button(desk, '通用').click()
  await choose(web, '未保存的设置', '取消')
  assert.equal(await desk.getByLabel('站点名称').inputValue(), '临时工作台')
  await desk.getByLabel('登录页欢迎语').fill('欢迎进入临时工作台')
  await desk.getByLabel('系统公告').fill('临时测试公告')
  await desk.getByLabel('登录有效期（天）').fill('2')
  await desk.getByLabel('配对码有效期（分钟）').fill('9')
  await desk.getByLabel('待授权设备保留时间（小时）').fill('4')
  await desk.getByLabel('允许普通账号长期授权').uncheck()
  await desk.getByLabel('默认授权期限（小时）').fill('7')
  await button(desk, '保存站点设置').click()
  await web.getByText('站点设置已保存').waitFor()
  await button(phone, '重新载入').waitFor()
  assert.equal(await phone.getByLabel('站点名称').inputValue(), '手机草稿')
  assert(await button(phone, '保存站点设置').isDisabled())
  await button(phone, '重新载入').tap()
  assert.equal(await phone.getByLabel('站点名称').inputValue(), '临时工作台')
  await button(phone, '返回设置列表').tap()

  step('新策略仅改变新登录和配对的有效期')
  const current = await api('state')
  assert.deepEqual(current.loginDevices, loginDevices)
  assert.equal(current.policy.pendingHours, 4)
  const start = Date.now()
  const { expires } = await api('pair')
  assert(expires >= start + 9 * 60000 && expires <= Date.now() + 9 * 60000)
}

async function account({ web, browser, origin, host, step }) {
  step('创建普通账号，独立浏览器看到站点内容且需要授权')
  const desk = web.getByRole('dialog', { name: '偏好设置' })
  const password = randomBytes(24).toString('hex')
  await button(desk, '创建账号').click()
  const creation = web.getByRole('dialog', { name: '创建账号' })
  await creation.getByLabel('用户名').fill('访客')
  await creation.getByLabel('登录密码').fill(password)
  await button(creation, '确认创建').click()
  await desk.getByText('访客', { exact: true }).waitFor()
  await button(desk, '关闭').click()
  const guest = await browser.newPage()
  guest.setDefaultTimeout(15000)
  const login = async (password, username = '访客') => {
    await guest.getByLabel('用户名').fill(username)
    await guest.getByPlaceholder('例如，个人 Mac').fill('Guest')
    await guest.getByPlaceholder('输入登录密码').fill(password)
    await button(guest, '登录').click()
  }
  await guest.goto(origin)
  await guest.getByText('欢迎进入临时工作台').waitFor()
  await guest.getByText('临时测试公告').waitFor()
  assert.equal(await guest.title(), '临时工作台')
  const beforeLogin = Date.now()
  await login(password)
  await guest.getByText('核对浏览器身份').waitFor()
  assert.equal(await button(guest, '修改用户名').count(), 0)
  const fingerprint = await guest.locator('.fingerprint code').innerText()
  const afterLogin = Date.now()

  step('核对设备身份、按站点默认值授权，禁止长期授权时不显示长期选项')
  await button(web, '设备管理').click()
  const devices = web.getByRole('dialog', { name: '设备管理' })
  await button(devices, '核对指纹').click()
  await devices.getByText(fingerprint, { exact: true }).waitFor()
  assert(await devices.evaluate((el, id) => {
    const ids = [...el.querySelectorAll('[id]')].map(node => node.id)
    return new Set(ids).size === ids.length && document.getElementById('device-' + id)?.matches('.box')
  }, host.id))
  const duration = devices.getByLabel('有效期')
  assert.equal(await duration.inputValue(), '7')
  assert.equal(await duration.locator('option[value="0"]').count(), 0)
  await devices.getByRole('checkbox', { name: host.name }).check()
  const beforeGrant = Date.now()
  await button(devices, '确认授权').click()
  await web.getByText('授权已提交，等待主机同步').waitFor()
  const afterGrant = Date.now()
  await button(devices, '关闭').click()
  await guest.getByText('端到端加密', { exact: true }).waitFor()

  step('普通账号看不到系统管理或部署信息，主机设置只读')
  const guestState = () => guest.evaluate(async () => {
    const response = await fetch('/api/state', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' })
    return response.json()
  })
  const state = await guestState()
  assert.equal(state.admin, false)
  for (const key of ['policy', 'deployment', 'accounts']) assert(!Object.hasOwn(state, key))
  assert.deepEqual(state.preferences, {})
  assert.equal(state.browsers.length, 1)
  const loginTime = state.loginDevices[0].expires - 2 * 86400000
  const grantTime = state.browsers[0].expires - 7 * 3600000
  assert(loginTime >= beforeLogin && loginTime <= afterLogin)
  assert(grantTime >= beforeGrant && grantTime <= afterGrant)
  const panel = await openSettings(guest)
  assert.equal(await button(panel, '系统管理').count(), 0)
  await button(panel, '主机管理').click()
  await panel.getByLabel('最大并行任务数').waitFor()
  assert(await panel.getByLabel('最大并行任务数').isDisabled())
  assert.equal(await panel.getByRole('button', { name: '检查更新' }).count(), 0)
  assert.equal(await button(panel, '保存设置').count(), 0)
  await button(panel, '存储与数据').click()
  await panel.getByText('Vibe Remote 接入端总占用', { exact: true }).waitFor()
  await panel.getByText('仅管理员可执行开发主机清理与维护操作。', { exact: true }).waitFor()
  assert.equal(await button(panel, '压缩整理数据库').count(), 0)

  step('普通账号改名时拒绝同名，成功后已有授权不变，管理员同步看到新用户名')
  await openSettings(web)
  await button(desk, '系统管理').click()
  await desk.getByText('访客', { exact: true }).click()
  await button(desk, '重置密码').click()
  const reset = web.getByRole('dialog', { name: '重置密码' })
  await reset.waitFor()
  await button(panel, '账号与安全').click()
  await button(panel, '修改用户名').click()
  const rename = guest.getByRole('dialog', { name: '修改用户名' })
  const username = rename.getByLabel('新用户名')
  const submit = button(rename, '确认修改')
  assert.equal(await username.inputValue(), '访客')
  assert(await submit.isDisabled())
  await username.fill('admin')
  await rename.getByLabel('当前密码').fill(password)
  await submit.click()
  await rename.getByText('用户名已存在').waitFor()
  assert.equal(await rename.getByLabel('当前密码').inputValue(), '')
  const newName = '访客.New-2'
  await username.fill(newName)
  await rename.getByLabel('当前密码').fill(password)
  await submit.click()
  await panel.getByText('当前账号 · ' + newName).waitFor()
  await reset.getByText('用户名已更改，请关闭后重新核对。').waitFor()
  assert(await button(reset, '确认重置').isDisabled())
  await button(reset, '取消').click()
  await desk.getByText(newName, { exact: true }).waitFor()
  const updated = await guestState()
  for (const key of ['id', 'accountId', 'loginDevices', 'preferences']) assert.deepEqual(updated[key], state[key])
  assert.equal(updated.hosts[0].id, host.id)
  assert.equal(updated.browsers[0].expires, state.browsers[0].expires)

  step('用户修改密码，管理员强制退出后可用新用户名和新密码重新登录')
  const changed = randomBytes(24).toString('hex')
  await button(panel, '修改密码').click()
  const edit = guest.getByRole('dialog', { name: '修改密码' })
  await edit.getByLabel('当前密码').fill(password)
  await edit.getByLabel('新密码', { exact: true }).fill(changed)
  await edit.getByLabel('确认新密码').fill(changed)
  await button(edit, '确认修改').click()
  await guest.getByText('已修改密码，其他设备需要重新登录').waitFor()
  for (const action of ['强制退出', '停用账号', '恢复账号']) {
    step('普通账号管理 · ' + action)
    await button(desk, action).click()
    await choose(web, action, action)
    if (action === '停用账号') await button(desk, '恢复账号').waitFor()
    else await button(desk, '停用账号').waitFor()
    if (action !== '恢复账号') await guest.getByPlaceholder('输入登录密码').waitFor()
    if (action !== '停用账号') {
      await login(changed, newName)
      await guest.getByText('端到端加密', { exact: true }).waitFor()
    }
  }
  await guest.close()
}

module.exports = async context => {
  await layouts(context)
  await preferences(context)
  await sharedTabs(context)
  await legacyPreferences(context)
  await storage(context)
  await policy(context)
  await account(context)
}
