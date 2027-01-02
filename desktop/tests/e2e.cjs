// 构建两端和 desktop/dist 并安装 desktop 依赖后，运行 node desktop/tests/e2e.cjs [--workbench | --touch | --settings | --remote-update | --auto-update] [--native-restart] [--sandbox]。
// --server-only 仅测站点 API。其余默认使用 Chrome，或设置 VIBE_DESKTOP_CHROMIUM / VIBE_DESKTOP_WEBKIT。
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const { createHash, createHmac, generateKeyPairSync, randomBytes, sign } = require('node:crypto')
const { once } = require('node:events')
const { mkdtemp, mkdir, readFile, realpath, rm, rmdir, writeFile } = require('node:fs/promises')
const { createServer } = require('node:net')
const { tmpdir } = require('node:os')
const { join, toNamespacedPath } = require('node:path')
const { setTimeout: delay } = require('node:timers/promises')

const { clientBinary, serverBinary, start, onceOnly } = require('./pipe.cjs')
const touch = process.argv.includes('--touch') && require('./touch.cjs')
const settings = process.argv.includes('--settings') && require('./settings.cjs')
const automatic = process.argv.includes('--auto-update')
const remoteUpdate = (automatic || process.argv.includes('--remote-update')) && require('./remote-update.cjs')
const testWorkbench = touch || settings || remoteUpdate || process.argv.includes('--workbench')
const copy = testWorkbench && !settings && !remoteUpdate && process.platform !== 'win32' && require('./copy.cjs')
const chromiumSandbox = process.argv.includes('--sandbox')
let step = '准备测试目录'

async function waitFor(check, timeout = 15000) {
  const deadline = Date.now() + timeout
  do {
    const value = await check()
    if (value) return value
    await delay(100)
  } while (Date.now() < deadline)
  throw new Error('timeout')
}

async function loopbackAddress() {
  const socket = createServer().listen(0, '127.0.0.1')
  await once(socket, 'listening')
  const { port } = socket.address()
  socket.close()
  await once(socket, 'close')
  return '127.0.0.1:' + port
}

// 只用于临时站点的验证器，按默认 TOTP 参数生成 6 位动态码。
function totp(base32) {
  assert(/^[A-Z2-7]{32}$/.test(base32))
  const bits = Array.from(base32, c =>
    'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'.indexOf(c).toString(2).padStart(5, '0')).join('')
  const key = Buffer.from(bits.match(/.{8}/g).map(byte => parseInt(byte, 2)))
  const counter = Buffer.alloc(8)
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000)))
  const digest = createHmac('sha1', key).update(counter).digest()
  const value = digest.readUInt32BE(digest.at(-1) & 15) & 0x7fffffff
  return String(value % 1000000).padStart(6, '0')
}

function isolatedEnvironment(dir) {
  const home = join(dir, 'home')
  const env = {
    HOME: home, USERPROFILE: home, APPDATA: home, LOCALAPPDATA: home,
    XDG_CONFIG_HOME: home, XDG_DATA_HOME: home, XDG_CACHE_HOME: home,
    CODEX_HOME: join(home, '.codex'), CLAUDE_CONFIG_DIR: join(home, '.claude'),
    TMPDIR: dir, TEMP: dir, TMP: dir, NO_PROXY: '127.0.0.1,localhost',
    PATH: process.platform === 'win32' ? process.env.SystemRoot + '\\System32' : '/usr/bin:/bin'
  }
  for (const key of ['SystemRoot', 'ComSpec', 'DISPLAY', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'XAUTHORITY', 'LANG']) {
    if (process.env[key]) env[key] = process.env[key]
  }
  return env
}

async function test(dir) {
  const env = isolatedEnvironment(dir)
  const clientDir = join(dir, 'client')
  const roots = [join(dir, '项目 A'), join(dir, '项目 B')]
  for (const path of [env.HOME, ...roots]) await mkdir(path)
  if (copy) copy.install(env)
  const address = await loopbackAddress()
  const origin = 'http://' + address
  const passphrase = randomBytes(32).toString('hex')
  let server, cli, client, cookie, browser, web, recoveryCode
  let disconnects = 0

  async function startServer(first) {
    let token, failed = false
    server = spawn(serverBinary, ['--listen', address, '--data-dir', join(dir, 'server')], {
      cwd: dir, env, stdio: ['ignore', 'pipe', 'ignore']
    })
    server.on('error', () => { failed = true })
    let output = ''
    server.stdout.setEncoding('utf8').on('data', chunk => {
      output = (output + chunk).slice(-4096)
      token ||= output.match(/#setup=([a-f0-9]+)\r?\n/)?.[1]
    })
    await waitFor(async () => {
      assert(!failed && server.exitCode === null && server.signalCode === null)
      if (first && !token) return false
      const res = await fetch(origin + '/healthz', { signal: AbortSignal.timeout(1500) }).catch(() => null)
      return res?.ok && (await res.text()).trim() === 'ok'
    })
    return token
  }

  async function stopProcess(child) {
    if (child?.pid && child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit')
      child.kill()
      const timer = setTimeout(() => child.kill('SIGKILL'), 5000)
      try { await exited } finally { clearTimeout(timer) }
    }
  }

  async function api(action, body = {}) {
    const headers = { 'Content-Type': 'application/json', Origin: origin }
    if (cookie) headers.Cookie = cookie
    const res = await fetch(origin + '/api/' + action, {
      method: 'POST', headers, body: JSON.stringify(body), redirect: 'error', signal: AbortSignal.timeout(15000)
    })
    assert(res.ok, action)
    if (res.headers.has('set-cookie')) cookie = res.headers.get('set-cookie').split(';')[0]
    return res.json()
  }

  async function bindAuthenticator() {
    step = '两台设备同时等待首次绑定，均不能进入工作台'
    const start = web.getByRole('button', { name: '开启双重验证', exact: true })
    await start.waitFor()
    const waiting = await browser.newPage({ viewport: { width: 320, height: 568 }, isMobile: true, hasTouch: true })
    waiting.setDefaultTimeout(15000)
    await waiting.goto(origin)
    await waiting.getByPlaceholder('例如，个人 Mac').fill('Waiting')
    const login = waiting.getByPlaceholder('输入登录密码')
    await login.fill(passphrase)
    await waiting.getByRole('button', { name: '登录', exact: true }).click()
    await waiting.getByRole('button', { name: '开启双重验证', exact: true }).waitFor()
    assert.equal(await waiting.getByRole('navigation').count(), 0)

    step = '管理员首次进入工作台前必须绑定双重验证'
    await start.click()
    await web.locator('#two-factor input[type=password]').fill(passphrase)
    await web.getByRole('button', { name: '下一步' }).click()
    const binding = await web.locator('#two-factor .secret code').innerText()
    await web.locator('#verification-code').fill(totp(binding))
    await web.getByRole('button', { name: '确认开启' }).click()
    const codes = web.locator('.codes code')
    recoveryCode = await codes.first().innerText()
    step = '绑定成功时另一台未验证设备自动退回登录，当前设备仍可保存恢复码'
    await login.waitFor()
    await waiting.close()
    assert.equal(await codes.count(), 8)
    await web.getByRole('button', { name: '我已保存恢复码' }).click()
  }

  async function launchBrowser() {
    if (browser) return
    const { chromium, webkit } = require('playwright-core')
    const webkitPath = process.env.VIBE_DESKTOP_WEBKIT
    const executablePath = process.env.VIBE_DESKTOP_CHROMIUM
    browser = webkitPath ? await webkit.launch({ executablePath: webkitPath, headless: true }) : await chromium.launch({
      ...(executablePath ? { executablePath } : { channel: 'chrome' }),
      headless: true, chromiumSandbox,
    })
  }

  async function pairingCommand(token) {
    if (testWorkbench) {
      // 使用临时浏览器配置和独立的本地服务，不触碰系统剪贴板。
      await launchBrowser()
      const context = await browser.newContext(touch ? { viewport: { width: 1024, height: 768 }, hasTouch: true, isMobile: true } : {})
      web = await context.newPage()
      // 更新失败后旧版可能立即重连，轮询 /state 会漏掉短暂离线。
      if (remoteUpdate) web.on('websocket', socket => socket.on('framereceived', ({ payload }) => {
        if (JSON.parse(payload).type === 'lost') disconnects++
      }))
      web.setDefaultTimeout(15000)
      await web.goto(origin + '/#setup=' + token)
      await web.getByPlaceholder('例如，个人 Mac').fill('E2E')
      await web.getByPlaceholder('至少 10 个字符').fill(passphrase)
      await web.getByRole('button', { name: '创建并绑定验证器' }).click()
      await bindAuthenticator()
      step = '首次接入只显示引导，插画不产生额外滚动，快捷键不改变隐藏的侧栏'
      const welcome = web.locator('.start-view.welcome')
      await welcome.getByRole('button', { name: '添加主机' }).waitFor()
      await web.getByRole('dialog').waitFor({ state: 'hidden' })
      assert.equal(await web.locator('.left:visible, .right:visible, .tabs:visible, .status-line:visible').count(), 0)
      assert(await welcome.evaluate(el => el.scrollHeight === el.clientHeight && el.scrollWidth === el.clientWidth))
      await web.keyboard.press('Control+b')
      await web.keyboard.press('Control+Alt+ArrowRight')
      step = '从工作台生成临时配对命令'
      await web.locator('.start-view').getByRole('button', { name: '添加主机' }).click()
      const command = await web.locator('.command code').innerText()
      cookie = (await web.context().cookies(origin)).map(c => c.name + '=' + c.value).join('; ')
      return command
    }
    const { nonce } = await api('challenge')
    const key = generateKeyPairSync('x25519').publicKey.export({ format: 'jwk' }).x
    const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' })
    const { x, y } = publicKey.export({ format: 'jwk' })
    const signer = Buffer.concat([Buffer.of(4), Buffer.from(x, 'base64url'), Buffer.from(y, 'base64url')]).toString('base64url')
    const proof = sign('sha256', Buffer.from(`vibe-login-v1|${nonce}|${key}`), {
      key: privateKey, dsaEncoding: 'ieee-p1363'
    }).toString('base64url')
    await api('setup', { nonce, token, key, signer, proof, username: 'e2e-admin', name: 'E2E', password: passphrase })
    step = '验证自定义管理员账号需完成双重验证'
    const setup = await api('state')
    assert(setup.phase === 'twoFactorSetup' && setup.adminAccount && !setup.admin)
    const binding = await api('2fa-start', { password: passphrase })
    const { recoveryCodes } = await api('2fa-enable', { code: totp(binding.secret) })
    assert.equal(recoveryCodes.length, 8)
    const state = await api('state')
    assert(state.phase === 'ready' && state.admin && state.twoFactor && state.hosts.length === 0)
    const { code, authority } = await api('pair')
    assert(code && authority)
    const fingerprint = createHash('sha256').update(authority).digest('hex')
      .slice(0, 16).toUpperCase().match(/.{4}/g).join('-')
    return `vibe-client connect ${origin} --code ${code} --verify ${fingerprint}`
  }

  async function hostState(online, original) {
    return waitFor(async () => {
      const { hosts } = await api('state')
      assert(hosts.length <= 1)
      const host = hosts[0]
      if (!host || host.online !== online) return false
      if (original) assert(!host.pending && host.id === original.id && host.key === original.key)
      return host
    })
  }

  async function testMobileAdmin(host) {
    step = '同一管理员账号在独立手机浏览器完成双重验证'
    const mobile = await browser.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
    mobile.setDefaultTimeout(15000)
    try {
      // 模拟 iPadOS 请求桌面网站的普通标签页；不使用系统推送权限。
      if (!settings) await mobile.addInitScript(() => {
        Object.defineProperty(navigator, 'platform', { value: 'MacIntel' })
        Object.defineProperty(navigator, 'maxTouchPoints', { value: 5 })
      })
      await mobile.goto(origin)
      await mobile.getByPlaceholder('例如，个人 Mac').fill('Mobile')
      await mobile.getByPlaceholder('输入登录密码').fill(passphrase)
      const login = mobile.getByRole('button', { name: '登录', exact: true })
      await login.click()
      // 刚刚绑定用过的时间步不能重用。用临时站点生成的恢复码，以免等待下一个时间步。
      await mobile.getByRole('button', { name: '使用恢复码' }).click()
      await mobile.locator('#verification-code').fill(recoveryCode)
      await login.click()
      if (settings) {
        await settings({ web, mobile, browser, origin, host, api, step: text => { step = text } })
        return
      }
      step = '手机底栏、设备拓扑和 iOS 桌面网站通知提示，返回不重复打开设置'
      const nav = mobile.getByRole('navigation', { name: '主导航' })
      await nav.waitFor()
      assert.deepEqual(await nav.getByRole('button').allInnerTexts(), ['动态', '项目', '设备管理', '设置'])
      const idle = mobile.getByRole('button', { name: '一键释放空闲进程（0）' })
      await idle.waitFor()
      assert(await idle.isDisabled())
      await mobile.getByText(/没有正在运行的聊天进程/).waitFor()
      await nav.getByRole('button', { name: '项目' }).tap()
      await nav.getByRole('button', { name: '设备管理' }).tap()
      const topology = mobile.locator('.topology')
      await topology.getByRole('button', { name: /Mobile，当前在线/ }).waitFor()
      assert(await topology.evaluate(el => el.scrollWidth <= el.clientWidth))
      await nav.getByRole('button', { name: '设置' }).tap()
      const settingsPanel = mobile.locator('.settings-inline')
      await settingsPanel.waitFor()
      assert(await nav.isVisible())
      await settingsPanel.getByRole('button', { name: '通知', exact: true }).tap()
      await settingsPanel.getByText(/请求桌面网站.*添加到主屏幕/).waitFor()
      assert(!await nav.isVisible())
      await mobile.goBack()
      await nav.waitFor()
      await mobile.goBack()
      await topology.waitFor()
      step = '系统返回时取消放弃未保存设置，保留当前输入和历史位置'
      await nav.getByRole('button', { name: '设置' }).tap()
      await settingsPanel.getByRole('button', { name: '主机管理', exact: true }).tap()
      const draft = settingsPanel.getByLabel('空闲回收时间（分钟）')
      await draft.fill('43')
      const position = await mobile.evaluate(() => history.state.vibeRemoteRoute.index)
      const discard = mobile.getByRole('dialog', { name: '未保存的设置' })
      await mobile.goBack()
      await discard.getByRole('button', { name: '取消' }).tap()
      await mobile.waitForFunction(i => history.state.vibeRemoteRoute.index === i, position)
      assert.equal(await draft.inputValue(), '43')
      await mobile.goBack()
      await discard.getByRole('button', { name: '放弃更改' }).tap()
      await nav.waitFor()
      await mobile.waitForFunction(i => history.state.vibeRemoteRoute.index === i - 1, position)
      await mobile.goBack()
      await topology.waitFor()
      step = '左侧边缘右滑返回项目页'
      await topology.evaluate(el => {
        for (const [type, x] of [['touchstart', 8], ['touchend', 132]]) {
          const event = new Event(type, { bubbles: true })
          const points = [{ clientX: x, clientY: 110 }]
          Object.assign(event, { touches: type === 'touchstart' ? points : [], changedTouches: points })
          el.dispatchEvent(event)
        }
      })
      await mobile.locator('.mobile-title').filter({ hasText: '项目' }).waitFor()
      await nav.getByRole('button', { name: '设备管理' }).tap()

      step = '手机管理员看到撤销入口，能重命名原浏览器'
      const devices = mobile.locator('.devices')
      const original = devices.locator('.box').filter({ has: mobile.getByText('E2E', { exact: true }) })
      await original.getByTitle('撤销浏览器').waitFor()
      await original.getByTitle('重命名').click()
      const rename = mobile.getByRole('dialog', { name: '重命名设备' })
      const name = rename.getByLabel('设备名称')
      assert.equal(await name.inputValue(), 'E2E')
      assert(await name.evaluate(el => document.activeElement === el))
      await name.dispatchEvent('keydown', { key: 'Enter', isComposing: true })
      assert(await rename.isVisible())
      await name.fill('   ')
      await name.press('Enter')
      await rename.getByRole('alert').filter({ hasText: '请输入设备名称' }).waitFor()
      await name.fill('设备'.repeat(34))
      await rename.getByRole('button', { name: '保存' }).tap()
      await rename.getByText(/不能超过 200 字节/).waitFor()
      await rename.getByRole('button', { name: '取消' }).tap()
      await original.getByTitle('重命名').click()
      assert.equal(await name.inputValue(), 'E2E')
      await name.fill('Desktop')
      await name.press('Enter')
      await topology.getByRole('button', { name: /^Desktop，/ }).waitFor()
      const state = await api('state')
      assert(state.admin && state.browsers.some(b => b.id === state.id && b.name === 'Desktop'))
      const phone = state.browsers.find(b => b.name === 'Mobile')
      assert(phone?.admin && phone.id !== state.id)

      step = '手机管理员可通过加密通道修改原浏览器配对的主机设置'
      const machine = topology.getByRole('button', { name: host.name })
      await machine.click()
      await devices.getByText(host.fingerprint, { exact: true }).waitFor()
      const minutes = devices.getByLabel('空闲回收时间（分钟）')
      await minutes.fill('42')
      await devices.getByRole('button', { name: '保存设置', exact: true }).click()
      await mobile.getByText('已保存主机设置', { exact: true }).waitFor()
      await machine.click()
      await minutes.waitFor({ state: 'hidden' })
      await machine.click()
      assert.equal(await minutes.inputValue(), '42')

      step = '手机管理员通过服务端检查桌面更新，确认选中的版本并收到回执'
      const update = devices.locator('.update')
      await update.getByRole('button', { name: '检查更新' }).click()
      const check = await client.next(['update'])
      assert.equal(check.op, 'check')
      client.replyUpdate(check.id, { current: host.version, available: true, version: '9.8.7' })
      await update.getByText('发现新版本 9.8.7').waitFor()
      const install = update.getByRole('button', { name: '安装并重启' })
      const confirmation = mobile.getByRole('dialog', { name: '安装更新' })
      await install.click()
      await confirmation.getByText(/安装 9\.8\.7 并重启这台主机的客户端/).waitFor()
      await confirmation.getByRole('button', { name: '取消' }).tap()
      assert(await install.isEnabled())
      await install.click()
      await confirmation.getByRole('button', { name: '安装并重启' }).tap()
      const request = await client.next(['update'])
      assert.equal(request.op, 'install')
      assert.equal(request.version, '9.8.7')
      assert.notEqual(check.id, request.id)
      client.replyUpdate(request.id, { note: '客户端已接受更新请求' })
      await mobile.getByText('客户端已接受更新请求', { exact: true }).waitFor()
      await install.waitFor({state: 'hidden'})

      step = '手机管理员可生成新的配对命令'
      await devices.getByRole('button', { name: '添加主机' }).click()
      await mobile.locator('.command code').waitFor()

      step = '撤销手机浏览器后该设备返回登录页，电脑仍可管理主机'
      await api('revoke', { id: phone.id })
      await mobile.getByPlaceholder('输入登录密码').waitFor()
      await hostState(true, host)
    } finally {
      await mobile.close()
    }
  }

  async function restartRelay() {
    await stopProcess(server)
    await client.next(['retry'])
    await startServer(false)
    // 有的系统在服务端完成启动前会再重试一次。
    for (let i = 0; i < 4; i++) {
      if ((await client.next(['retry', 'online'])).event === 'online') return
    }
    assert.fail('中继重启后未能恢复连接')
  }

  async function testActiveTerminal(host) {
    step = '从工作台添加已授权目录并启动普通终端'
    const start = web.locator('.start-view')
    await start.getByRole('button', { name: '添加项目' }).click()
    await web.getByText('此处没有子目录').waitFor()
    const root = await web.getByLabel('完整路径').inputValue()
    assert.equal(toNamespacedPath(root), toNamespacedPath(roots[0]))
    await web.getByRole('dialog').getByRole('button', { name: '添加项目' }).click()
    await start.getByRole('button', { name: '新建会话' }).click()
    await web.locator('#create-session .agent').filter({ hasText: 'Shell' }).click()
    await web.locator('#create-session input[type=checkbox]').check()
    await web.getByRole('button', { name: '启动终端' }).click()
    const terminal = web.locator('.xterm-helper-textarea')
    await terminal.waitFor({ state: 'attached' })
    const activity = await client.next(['activity'])
    assert.equal(activity.active, true)
    assert.equal(activity.reason, '1 个终端未关闭')
    if (touch) await touch.terminal(web, text => { step = text })

    async function writePid(file) {
      const command = process.platform === 'win32'
        ? 'Set-Content -Encoding ASCII ' + file + ' $PID'
        : 'echo $$ > ' + file
      // WebKit 可能在终端内容回放完成前就创建输入控件，此时最初的按键会被忽略。
      await web.locator('.session-panel [aria-label="重新同步"]:enabled').waitFor()
      await web.waitForFunction(() => !!document.querySelector('.xterm-rows')?.textContent.trim())
      await terminal.pressSequentially(command, { delay: 15 })
      await web.waitForFunction(text => document.querySelector('.xterm-rows')?.textContent.includes(text), command)
      await terminal.press('Enter')
      return waitFor(async () => {
        const text = await readFile(join(roots[0], file), 'utf8').catch(() => '')
        return /^\d+$/.test(text.trim()) && text.trim()
      })
    }
    step = '记录终端进程，验证中继断线时仍保护活动终端'
    const pid = await writePid('before.txt')
    await restartRelay()
    step = '活动终端重连后在工作台重新取得控制'
    await web.getByText('端到端加密', { exact: true }).waitFor()
    // 服务端重启后网页获得新的连接身份，原终端仍存活，输入权须显式取回。
    const take = web.getByRole('button', { name: '取得控制', exact: true })
    if (touch) {
      await take.waitFor()
      assert.equal(await web.locator('.terminal-keys').count(), 0)
    }
    await take.click()
    await take.waitFor({ state: 'hidden' })
    await web.locator('.session-panel [aria-label="重新同步"]:enabled').waitFor()
    await hostState(true, host)
    step = '更新等待活动终端，同一进程仍可接收输入'
    client.requestUpdate()
    assert.equal(await writePid('after.txt'), pid)
    step = '结束终端后允许更新'
    await terminal.pressSequentially('exit')
    await terminal.press('Enter')
    assert.equal((await client.next(['activity'])).active, false)
  }

  try {
    step = '启动本地服务端、初始化并生成配对命令'
    const command = await pairingCommand(await startServer(true))
    if (process.argv.includes('--server-only')) {
      console.log('已验证临时服务端初始化、管理员双重验证及配对命令生成')
      return
    }

    step = '检查未绑定状态和无效配对码'
    const status = () => onceOnly(dir, env, { action: 'status' })
    assert.equal((await status()).config, null)
    const [, , url, , code, , verify] = command.split(' ')
    assert.equal(url, origin)
    const pair = { action: 'connect', url, code, verify, name: '开发主机', roots: [roots[0]], shell: false }
    const invalid = { ...pair, code: (code[0] === '0' ? '1' : '0') + code.slice(1) }
    const error = await onceOnly(dir, env, invalid, 'error')
    assert.match(error.message, /配对码无效.*已过期.*重新复制.*倒计时/)
    assert(!JSON.stringify(error).includes(invalid.code))

    step = '通过桌面管道配对、核对首次上线与主机指纹'
    client = start(dir, env, { ...pair, managed: true })
    const first = await client.next(['status'])
    await client.next(['online'])
    const host = await hostState(true)
    assert.equal(host.name, pair.name)
    assert(host.pending)
    assert.equal(first.config.fingerprint, host.fingerprint)
    const saved = JSON.parse(await readFile(join(clientDir, 'client.json'), 'utf8'))
    for (const value of [saved.token, saved.secret, code]) assert(value && !JSON.stringify(first).includes(value))
    if (web) {
      assert.equal(await web.locator('code.fingerprint').innerText(), host.fingerprint)
      await web.getByRole('button', { name: '指纹一致，确认配对' }).click()
      await web.getByRole('dialog', { name: '核对主机指纹' }).waitFor({ state: 'hidden' })
      step = '首次配对后按可用宽度恢复工作台侧栏'
      await web.locator('.status-line').waitFor()
      assert(await web.locator('.left').isVisible())
      assert.equal(await web.locator('.right').isVisible(), !touch)
    } else await api('confirm', { id: host.id, key: host.key })
    await hostState(true, host)
    if (remoteUpdate) {
      await client.stop()
      await hostState(false, host)
      await remoteUpdate({ dir, env, web, host, hostState, automatic, losses: () => disconnects, waitFor, step: text => { step = text } })
      return
    }
    if (web) await testMobileAdmin(host)
    if (settings) {
      console.log('通过设置中心桌面与手机布局、账号同步、偏好导入导出、分类清理、站点策略与普通账号授权')
      return
    }
    await client.stop()
    await hostState(false, host)

    step = '保存权限失败时保留旧值，目录恢复后允许重试'
    const edit = { action: 'configure', roots, shell: true }
    await rmdir(roots[1])
    await onceOnly(dir, env, edit, 'error')
    assert.deepEqual((await status()).config, first.config)
    await mkdir(roots[1])
    const configured = await onceOnly(dir, env, edit)
    assert.deepEqual(configured.config.roots.map(toNamespacedPath), roots.map(toNamespacedPath))
    assert.equal(configured.config.shell, true)

    step = '桌面端识别 CLI 占用，保留原连接及权限'
    cli = spawn(clientBinary, ['--data-dir', clientDir, 'run'], { cwd: dir, env, stdio: 'ignore' })
    await once(cli, 'spawn')
    await hostState(true, host)
    assert((await status()).busy)
    assert((await onceOnly(dir, env, edit, 'error')).busy)
    await hostState(true, host)
    await stopProcess(cli)
    await hostState(false, host)
    assert.deepEqual(await status(), configured)

    step = '连接原主机，断线后自动重连'
    client = start(dir, env, { action: 'run' })
    assert.deepEqual(await client.next(['status']), configured)
    await client.next(['online'])
    await hostState(true, host)
    if (web) await testActiveTerminal(host)
    else {
      await restartRelay()
      client.requestUpdate()
    }
    step = '接入端为更新自行退出，新进程用原绑定重新上线'
    await hostState(false, host)
    await client.stop()
    if (process.argv.includes('--native-restart')) {
      // 仅在图形桌面显式启用。使用相同的临时绑定，禁止访问在线更新源。
      const desktop = join(clientDir, 'desktop')
      await mkdir(desktop, { recursive: true })
      await writeFile(join(desktop, 'auto-update.json'), 'false')
      for (const restart of ['1', 'reconnect']) {
        step = restart === '1' ? '原生应用更新后保持离线' : '原生应用更新后自动重连'
        const app = spawn(clientBinary, ['--gui'], {
          cwd: dir, stdio: 'ignore', env: { ...env, VIBE_DATA_DIR: clientDir, VIBE_DESKTOP_RESTART: restart },
        })
        try {
          await once(app, 'spawn')
          if (restart === '1') await delay(2000)
          await hostState(restart === 'reconnect', host)
          assert.equal(app.exitCode, null)
          assert.equal(app.signalCode, null)
        } finally {
          await stopProcess(app)
        }
        await hostState(false, host)
      }
      console.log('通过原生桌面应用重启后保持离线和自动重连验证')
    }
    client = start(dir, env, { action: 'run' })
    assert.deepEqual(await client.next(['status']), configured)
    await client.next(['online'])
    await hostState(true, host)
    if (web) await web.getByText('端到端加密', { exact: true }).waitFor()
    if (copy) await copy.test(web, env, text => { step = text })
    if (touch && copy) await touch.workbench(web, text => { step = text })
    if (copy && !touch) {
      step = '一键停止只释放可续聊的空闲进程，排除常驻和空白会话，取消不生效'
      const pane = web.locator('.pane.focused')
      await pane.getByLabel('会话操作').click()
      await pane.getByText('保持常驻', { exact: true }).click()
      await pane.getByLabel('会话操作').click()
      await pane.getByText('取消常驻', { exact: true }).waitFor()
      await pane.getByLabel('会话操作').click()
      await web.getByLabel('收件箱', { exact: true }).click()
      const inbox = web.getByRole('dialog', { name: '任务收件箱' })
      const stop = inbox.getByRole('button', { name: '一键释放空闲进程（1）' })
      const confirmation = web.getByRole('dialog', { name: '释放空闲进程' })
      await stop.click()
      await confirmation.getByText(/确定释放 1 个空闲聊天进程/).waitFor()
      const release = confirmation.getByRole('button', { name: '释放', exact: true })
      assert(await release.evaluate(el => el.matches('.primary.danger:focus')))
      await web.keyboard.press('Tab')
      assert(await confirmation.getByLabel('关闭').evaluate(el => el === document.activeElement))
      await web.keyboard.press('Shift+Tab')
      assert(await release.evaluate(el => el === document.activeElement))
      await web.keyboard.press('Escape')
      await confirmation.waitFor({ state: 'hidden' })
      assert(await stop.evaluate(el => !el.disabled && el === document.activeElement))
      await stop.click()
      await confirmation.waitFor()
      await web.keyboard.press('Enter')
      await web.getByText('已释放 1 个空闲进程。会话已休眠，发送消息时自动恢复。', { exact: true }).waitFor()
      const disabled = inbox.getByRole('button', { name: '一键释放空闲进程（0）' })
      await disabled.waitFor()
      assert(await disabled.isDisabled())
      await inbox.getByText('1 个已设为常驻。').waitFor()
      await inbox.getByText('常驻', { exact: true }).waitFor()
      const original = inbox.locator('.item').filter({ has: web.getByText('原会话', { exact: true }) })
      await original.getByText('已休眠', { exact: true }).waitFor()
      await original.click()
      await pane.getByText('已休眠', { exact: true }).waitFor()
      await pane.getByText('原文回复 主线', { exact: true }).waitFor()
      step = '休眠后沿用原会话继续发送，恢复空闲并保留历史和轮数'
      await pane.getByLabel('消息', { exact: true }).fill('唤醒')
      await pane.getByLabel('发送', { exact: true }).click()
      await pane.getByText('原文回复 唤醒', { exact: true }).waitFor()
      await pane.getByText('空闲', { exact: true }).waitFor()
      await pane.getByText('对话 3/6 轮 · 助手 3', { exact: true }).waitFor()
    }
    await hostState(true, host)
    await client.stop()
    await hostState(false, host)

    step = '撤销第二个目录与普通 Shell 权限'
    const restored = await onceOnly(dir, env, { action: 'configure', roots: [roots[0]], shell: false })
    assert.deepEqual(restored, first)

    step = '桌面界面与 WebView 消息协议'
    await launchBrowser()
    await require('./ui.cjs')(browser, first, text => { step = text })
    console.log('通过桌面接入管道配对、指纹核对、权限保存与撤销、CLI 互斥、自动重连、更新前安全断开与原绑定恢复、退出后离线' +
      (web ? '、管理员双重验证与手机跨设备管理、拓扑和手势返回、工作台终端跨重连保持同一进程' : '') +
      (copy ? '、工作台复制会话与独立续聊（临时 Codex 夹具）' : '') +
      (copy && !touch ? '、停止空闲对话与常驻保护' : '') +
      (touch ? '、宽屏触控与可视视口适配' : '') +
      '、桌面界面配对与软件更新交互（模拟 WebView 消息）')
  } finally {
    await client?.stop().catch(() => {})
    await browser?.close()
    await stopProcess(cli)
    await stopProcess(server)
  }
}

async function main() {
  const dir = await realpath(await mkdtemp(join(tmpdir(), 'vibe-desktop-')))
  try {
    await test(dir)
  } finally {
    await rm(dir, { recursive: true, force: true, maxRetries: 5 })
  }
}

main().catch(error => {
  // Playwright 的错误上下文可能带有填入的配对码。仅输出阶段、错误类型和测试行号。
  const line = error.stack?.match(/(?:e2e|ui|pipe|copy|touch|settings|remote-update|certificates)\.cjs:\d+:\d+/)?.[0] || ''
  console.error('桌面端回归失败：%s (%s %s)', step, error.name, line)
  process.exitCode = 1
})
