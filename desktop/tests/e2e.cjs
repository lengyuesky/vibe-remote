// 先构建 debug 版的两端并安装 desktop 依赖。VIBE_DESKTOP_APP 可指定打包后的可执行文件。
// node desktop/tests/e2e.cjs [--server-only | --tray | --x11-tray] [--workbench] [--sandbox]
// --workbench 默认使用 Chrome，可通过 VIBE_DESKTOP_CHROMIUM 指定系统 Chromium。
// 可选 VIBE_DESKTOP_SCREENSHOTS 指定截图父目录，配对命令输入期间不截图。
const assert = require('node:assert/strict')
const { execFileSync, spawn } = require('node:child_process')
const { generateKeyPairSync, randomBytes, sign } = require('node:crypto')
const { once } = require('node:events')
const { mkdtemp, mkdir, readFile, realpath, rm, rmdir } = require('node:fs/promises')
const { createServer } = require('node:net')
const { tmpdir } = require('node:os')
const { join, resolve, toNamespacedPath } = require('node:path')
const { setTimeout: delay } = require('node:timers/promises')

const desktop = resolve(__dirname, '..')
const packaged = process.env.VIBE_DESKTOP_APP
const binary = name => resolve(desktop, '../target/debug', process.platform === 'win32' ? name + '.exe' : name)
const x11Tray = process.argv.includes('--x11-tray')
const testTray = !!packaged || x11Tray || process.argv.includes('--tray')
const testWorkbench = process.argv.includes('--workbench')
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

// 仅在专用 X11 会话中启用，按进程和窗口属性定位测试应用的控件。
function x11(cmd, ...args) {
  return execFileSync(cmd, args, {
    encoding: 'utf8', timeout: 3000, stdio: ['ignore', 'pipe', 'pipe']
  }).trim()
}

function x11Windows(pid, type) {
  const windows = x11('xdotool', 'search', '--onlyvisible', '--pid', String(pid)).split('\n')
  return windows.filter(id => {
    const property = type === 'icon' ? '_XEMBED_INFO' : '_NET_WM_WINDOW_TYPE'
    const value = x11('xprop', '-id', id, property)
    return type === 'icon' ? value.startsWith('_XEMBED_INFO(') : value.endsWith('_NET_WM_WINDOW_TYPE_' + type)
  })
}

async function clickTrayIcon(pid, action) {
  const icons = x11Windows(pid, 'icon')
  assert.equal(icons.length, 1, '应仅有一个可见的 XEmbed 托盘图标')
  // GtkStatusIcon 忽略直接发送到窗口的合成事件，需在虚拟屏幕上实际移动指针。
  const geometry = x11('xdotool', 'getwindowgeometry', '--shell', icons[0])
  const { WIDTH, HEIGHT } = Object.fromEntries(geometry.split('\n').map(line => line.split('=')))
  assert(WIDTH > 0 && HEIGHT > 0)
  x11('xdotool', 'mousemove', '--window', icons[0], String(WIDTH >> 1), String(HEIGHT >> 1), 'click', action ? '3' : '1')
  if (!action) return
  await waitFor(() => x11Windows(pid, 'POPUP_MENU').length === 1, 4000)
  // 从首个可选项「显示主窗口」向下选择「连接主机／断开连接」。
  const keys = { show: ['Home'], connection: ['Home', 'Down'], quit: ['End'] }
  x11('xdotool', 'key', ...keys[action], 'Return')
}

async function cancelX11Dialog(pid) {
  const id = await waitFor(() => {
    const [dialog] = x11Windows(pid, 'DIALOG')
    return dialog && x11('xdotool', 'getactivewindow') === dialog && dialog
  }, 5000)
  x11('xdotool', 'key', 'Escape')
  await waitFor(() => !x11Windows(pid, 'DIALOG').includes(id), 5000)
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
  const clientEnv = { ...env, VIBE_DATA_DIR: clientDir }
  const profile = join(dir, 'profile')
  const appArgs = ['--user-data-dir=' + profile, '--disable-background-networking']
  if (!packaged) appArgs.unshift(desktop)
  const roots = [join(dir, '项目 A'), join(dir, '项目 B')]
  for (const path of [env.HOME, ...roots]) await mkdir(path)
  const address = await loopbackAddress()
  const origin = 'http://' + address
  let server, cli, app, page, cookie, screenshots, browser, web

  async function startServer(first) {
    let token, failed = false
    server = spawn(binary('vibe-server'), ['--listen', address, '--data-dir', join(dir, 'server')], {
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
    if (action === 'setup') cookie = res.headers.get('set-cookie').split(';')[0]
    return res.json()
  }

  async function pairingCommand(token) {
    if (testWorkbench) {
      // 使用临时浏览器配置和独立的本地服务，不触碰系统剪贴板。
      const executablePath = process.env.VIBE_DESKTOP_CHROMIUM
      browser = await require('playwright-core').chromium.launch({
        ...(executablePath ? { executablePath } : { channel: 'chrome' }),
        headless: true, chromiumSandbox,
      })
      web = await browser.newPage()
      web.setDefaultTimeout(15000)
      await web.goto(origin + '/#setup=' + token)
      await web.getByPlaceholder('例如，个人 Mac').fill('E2E')
      await web.locator('[autocomplete=new-password]').fill(randomBytes(32).toString('hex'))
      await web.getByRole('button', { name: '创建并进入工作台' }).click()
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
    await api('setup', { nonce, token, key, signer, proof, name: 'E2E', password: randomBytes(32).toString('hex') })
    const state = await api('state')
    assert(state.admin && state.hosts.length === 0)
    const { fingerprint } = state.browsers.find(b => b.id === state.id)
    const { code } = await api('pair')
    assert(code && fingerprint)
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

  async function launch(mode = '1') {
    const { _electron } = require('playwright-core')
    app = await _electron.launch({
      executablePath: packaged || require('electron'), args: [...appArgs], chromiumSandbox,
      cwd: dir, timeout: 20000, env: {
        ...clientEnv, ...(!packaged && { VIBE_CLIENT_BIN: binary('vibe-client'), VIBE_DESKTOP_TEST: mode }),
        ...(mode === 'tray' && !packaged && { VIBE_DATA_DIR: './client' })
      }
    })
    page = await app.firstWindow({ timeout: 15000 })
    assert.equal(await app.evaluate(({ app }) => app.isPackaged), !!packaged)
    if (chromiumSandbox) assert(!await app.evaluate(({ app }) => app.commandLine.hasSwitch('no-sandbox')))
    assert.equal(await realpath(await app.evaluate(({ app }) => app.getPath('userData'))), await realpath(profile))
    page.setDefaultTimeout(15000)
  }

  const ui = name => page.getByTestId(name)
  const phase = value => page.locator(`[data-testid="state"][data-phase="${value}"]`).waitFor({ state: 'attached' })
  const config = async () => JSON.parse(await readFile(join(clientDir, 'client.json'), 'utf8'))
  async function capture(name) {
    await page.evaluate(() => document.fonts.ready.then(() => undefined))
    assert(await page.evaluate(() => {
      const main = document.querySelector('main')
      const scroll = document.querySelector('.scroll')
      return main.clientHeight <= innerHeight && scroll.scrollWidth === scroll.clientWidth &&
        document.documentElement.scrollWidth === innerWidth && document.querySelector('.brand img').naturalWidth > 0
    }), '窗口内容或图标异常')
    if (!screenshots) return
    await page.screenshot({ path: join(screenshots, name + '.png'), animations: 'disabled', scale: 'css' })
  }
  async function addRoot(path) {
    await app.evaluate(({ dialog }, path) => {
      dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] })
    }, path)
    await ui('add-root').click()
  }
  async function checkAccess(expectedRoots, shell) {
    const saved = await config()
    assert.deepEqual(saved.roots.map(toNamespacedPath).sort(), expectedRoots.map(toNamespacedPath).sort())
    assert.equal(saved.shell, shell)
  }
  async function closeWindow(quit = false) {
    const child = app.process()
    if (quit && x11Tray) await clickTrayIcon(child.pid, 'quit')
    else if (quit) await app.close()
    else await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].close())
    await waitFor(() => child.exitCode !== null || child.signalCode !== null)
    assert.equal(child.exitCode, 0)
    app = null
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
    await page.getByText('任务或终端运行中', { exact: false }).waitFor()

    async function writePid(file) {
      const command = process.platform === 'win32'
        ? 'Set-Content -Encoding ASCII ' + file + ' $PID'
        : 'echo $$ > ' + file
      await terminal.pressSequentially(command)
      await terminal.press('Enter')
      return waitFor(async () => {
        const text = await readFile(join(roots[0], file), 'utf8').catch(() => '')
        return /^\d+$/.test(text.trim()) && text.trim()
      })
    }
    step = '记录终端进程，验证中继断线时仍保护活动终端'
    const pid = await writePid('before.txt')
    await stopProcess(server)
    await phase('retrying')
    assert(await page.evaluate(async () => (await window.desktop.snapshot()).activeTasks))
    if (!x11Tray) await app.evaluate(({ dialog }) => {
      dialog.prompts = []
      dialog.originalPrompt = dialog.showMessageBoxSync
      dialog.showMessageBoxSync = (_, options) => {
        dialog.prompts.push([options.buttons[1], options.defaultId, options.cancelId])
        return 0
      }
    })
    async function cancelAction(trigger, count) {
      if (x11Tray) {
        await Promise.all([trigger(), cancelX11Dialog(app.process().pid)])
      } else {
        await trigger()
        await waitFor(() => app.evaluate(({ dialog }, n) => dialog.prompts.length === n, count))
      }
    }
    await cancelAction(() => ui('stop').click(), 1)
    await phase('retrying')
    step = '活动终端重连后在工作台重新取得控制'
    await startServer(false)
    await phase('online')
    await web.getByText('端到端加密', { exact: true }).waitFor()
    // 服务端重启后网页获得新的连接身份，原终端仍存活，输入权须显式取回。
    const take = web.getByRole('button', { name: '取得控制', exact: true })
    await take.click()
    await take.waitFor({ state: 'hidden' })
    await web.locator('.session-panel [aria-label="重新同步"]:enabled').waitFor()
    step = '在线时取消断开和退出，原终端仍可写入授权目录'
    await cancelAction(() => ui('stop').click(), 2)
    await cancelAction(() => x11Tray ? clickTrayIcon(app.process().pid, 'quit')
      : page.getByRole('button', { name: '退出接入端' }).click(), 3)
    if (!x11Tray) assert.deepEqual(await app.evaluate(({ dialog }) => dialog.prompts),
      [['断开连接', 0, 0], ['断开连接', 0, 0], ['退出应用', 0, 0]])
    await phase('online')
    await hostState(true, host)
    assert.equal(await writePid('after.txt'), pid)
    step = '结束终端后恢复空闲，不再弹出退出确认'
    await terminal.pressSequentially('exit')
    await terminal.press('Enter')
    await waitFor(() => page.evaluate(async () => !(await window.desktop.snapshot()).activeTasks))
    if (!x11Tray) await app.evaluate(({ dialog }) => {
      dialog.showMessageBoxSync = dialog.originalPrompt
    })
  }

  try {
    step = '启动本地服务端、初始化并生成配对命令'
    const command = await pairingCommand(await startServer(true))
    if (process.argv.includes('--server-only')) {
      console.log('已验证临时服务端初始化及配对命令生成')
      return
    }
    if (process.env.VIBE_DESKTOP_SCREENSHOTS) {
      const parent = resolve(process.env.VIBE_DESKTOP_SCREENSHOTS)
      await mkdir(parent, { recursive: true })
      screenshots = await mkdtemp(join(parent, 'vibe-'))
      console.log('本次截图保存至', screenshots)
    }
    step = '启动全新桌面端'
    await launch()
    await phase('unpaired')
    await ui('pair-command').waitFor()
    await page.locator('.host input').fill('开发主机')
    assert.equal(await page.locator('.host input').inputValue(), '开发主机')
    await capture('01-unpaired')
    step = '验证配对命令格式与目录选择限制'
    await ui('pair-command').fill(command + ' --shell')
    await page.locator('.preview.invalid').waitFor()
    assert(await ui('pair-submit').isDisabled())
    step = '输入配对命令并选择授权目录'
    await ui('pair-command').fill(command)
    await page.locator('.preview code').waitFor()
    assert(await ui('pair-submit').isDisabled())
    await addRoot(roots[0])
    step = '无效配对码显示具体原因，保留已选目录并允许重新提交'
    const invalidCommand = command.replace(/(--code )([0-9a-f])/i, (_, prefix, first) =>
      prefix + (first === '0' ? '1' : '0'))
    assert(invalidCommand !== command)
    await ui('pair-command').fill(invalidCommand)
    await ui('pair-submit').click()
    await ui('error').waitFor()
    await phase('unpaired')
    assert.match(await ui('error').innerText(), /配对码无效.*已过期.*重新复制/)
    assert(await ui('error').evaluate(el => el.getBoundingClientRect().top >= 0))
    assert(!(await ui('error').innerText()).includes(invalidCommand.split('--code ')[1].split(' ')[0]))
    await ui('pair-command').fill(command)
    await page.locator('.preview code').waitFor()
    assert(await ui('pair-submit').isEnabled())
    await ui('pair-submit').click()
    step = '核对首次上线与主机指纹'
    await phase('online')
    const host = await hostState(true)
    assert.equal(host.name, '开发主机')
    assert(host.pending)
    assert.equal((await ui('host-fingerprint').innerText()).trim(), host.fingerprint)
    const { token, secret } = await config()
    const visible = await page.locator('body').innerText()
    for (const value of [token, secret, command.split('--code ')[1].split(' ')[0]]) {
      assert(value && !visible.includes(value))
    }
    await capture('02-online')
    await page.emulateMedia({ colorScheme: 'dark' })
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(768, 556))
    await page.waitForFunction(() => innerWidth <= 768)
    await capture('02-compact')
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(940, 676))
    await page.emulateMedia({ colorScheme: null })
    await page.waitForFunction(() => innerWidth > 768)
    if (web) {
      assert.equal(await web.locator('code.fingerprint').innerText(), host.fingerprint)
      await web.getByRole('button', { name: '指纹一致，确认配对' }).click()
      await web.getByRole('dialog', { name: '核对主机指纹' }).waitFor({ state: 'hidden' })
    } else await api('confirm', { id: host.id, key: host.key })
    await hostState(true, host)
    await checkAccess([roots[0]], false)

    step = '连接期间禁止修改权限'
    await ui('permissions').click()
    assert(await ui('shell').isDisabled())
    assert(await ui('save-access').isDisabled())
    await ui('overview').click()
    step = '停止连接并核对服务端离线状态'
    await ui('stop').click()
    await phase('idle')
    await hostState(false, host)
    step = '拒绝未经目录选择器授权的路径'
    await assert.rejects(page.evaluate(path => window.desktop.configure({ roots: [path], shell: true }), env.HOME),
      /请重新选择授权目录/)
    await checkAccess([roots[0]], false)
    step = '增加目录并开启普通 Shell'
    await ui('permissions').click()
    await addRoot(roots[1])
    await ui('shell').check({ force: true })
    await capture('03-permissions')
    step = '模拟保存前目录被删除，核对原配置完整并重试'
    await rmdir(roots[1])
    await ui('save-access').click()
    await ui('error').waitFor()
    await checkAccess([roots[0]], false)
    assert(await ui('shell').isChecked())
    await mkdir(roots[1])
    await ui('save-access').click()
    await ui('start').waitFor()
    await checkAccess(roots, true)
    await closeWindow(!!packaged)

    step = '命令行运行时，桌面端识别占用且保留原连接'
    cli = spawn(binary('vibe-client'), ['--data-dir', clientDir, 'run'], {
      cwd: dir, env: clientEnv, stdio: 'ignore'
    })
    await once(cli, 'spawn')
    await hostState(true, host)
    await launch(testTray ? 'tray' : '1')
    await phase('busy')
    await ui('refresh').waitFor()
    await capture('04-busy')
    assert.equal(cli.exitCode, null)
    assert.equal(cli.signalCode, null)
    await hostState(true, host)
    await checkAccess(roots, true)
    step = '命令行退出后刷新，核对原绑定与权限'
    await stopProcess(cli)
    await hostState(false, host)
    await ui('refresh').click()
    await phase('idle')
    await ui('host-fingerprint').waitFor()
    assert.equal((await ui('host-fingerprint').innerText()).trim(), host.fingerprint)
    await ui('permissions').click()
    assert(await ui('shell').isChecked())
    await checkAccess(roots, true)
    if (testTray) {
      step = '取消重新配对后保留原主机身份与授权目录'
      await page.getByRole('button', { name: '重新配对' }).click()
      await ui('pair-command').fill(command)
      await page.locator('.preview code').waitFor()
      assert(await ui('pair-submit').isDisabled())
      await addRoot(roots[1])
      if (!x11Tray) await app.evaluate(({ dialog }) => {
        dialog.showMessageBox = async (_, options) => {
          dialog.replacePrompt = [options.buttons[1], options.defaultId, options.cancelId]
          return { response: 0 }
        }
      })
      if (x11Tray) {
        await Promise.all([ui('pair-submit').click(), cancelX11Dialog(app.process().pid)])
      } else {
        await ui('pair-submit').click()
        await waitFor(() => app.evaluate(({ dialog }) => dialog.replacePrompt))
        assert.deepEqual(await app.evaluate(({ dialog }) => dialog.replacePrompt), ['重新配对', 0, 0])
      }
      await waitFor(() => ui('pair-submit').isEnabled())
      await phase('idle')
      await checkAccess(roots, true)
      await hostState(false, host)
      step = '在重新配对页启动原绑定，恢复概览'
      if (x11Tray) await clickTrayIcon(app.process().pid, 'connection')
      else assert(await page.evaluate(() => window.desktop.start()))
    } else {
      step = '从概览再次连接原主机'
      await ui('overview').click()
      await ui('start').click()
    }
    await phase('online')
    await ui('stop').waitFor()
    assert.equal(await ui('pair-command').count(), 0)
    await hostState(true, host)

    step = '临时服务端中断后自动重连'
    await stopProcess(server)
    await phase('retrying')
    await capture('05-retrying')
    await startServer(false)
    await phase('online')
    await hostState(true, host)
    if (testTray) {
      step = '关闭到托盘后保持在线，再次打开原窗口'
      const isVisible = () => app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].isVisible())
      async function hideWindow() {
        await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].close())
        await waitFor(async () => !(await isVisible()))
        await hostState(true, host)
      }
      assert(await page.evaluate(async () => (await window.desktop.snapshot()).tray))
      if (x11Tray) {
        step = '点击 X11 托盘图标恢复原窗口'
        await hideWindow()
        await clickTrayIcon(app.process().pid)
        await waitFor(isVisible)
        step = '从托盘右键菜单显示已隐藏的主窗口'
        await hideWindow()
        await clickTrayIcon(app.process().pid, 'show')
        await waitFor(isVisible)
        await phase('online')
      }
      step = '窗口隐藏后再次启动，恢复原窗口'
      await hideWindow()
      if (x11Tray && chromiumSandbox) {
        // 第二进程必须复用隔离的 Electron 用户目录，通知原实例后正常退出。
        execFileSync(packaged || require('electron'), appArgs, {
          cwd: dir, env: clientEnv, timeout: 10000, killSignal: 'SIGKILL', stdio: 'ignore'
        })
      } else {
        await app.evaluate(({ app }) => app.emit('second-instance', {}, [], process.cwd()))
      }
      await waitFor(isVisible)
      await phase('online')
      await hostState(true, host)
    }
    if (web) await testActiveTerminal(host)
    step = '撤销第二个目录与普通 Shell 权限后重新上线'
    if (x11Tray) await clickTrayIcon(app.process().pid, 'connection')
    else await ui('stop').click()
    await phase('idle')
    await hostState(false, host)
    await ui('permissions').click()
    await page.locator('.entry').filter({ hasText: '项目 B' }).getByRole('button').click()
    await ui('shell').uncheck({ force: true })
    await ui('save-access').click()
    await ui('start').click()
    await phase('online')
    await hostState(true, host)
    await checkAccess([roots[0]], false)
    step = '在线时退出并核对主机离线'
    await closeWindow(testTray)
    await hostState(false, host)
    console.log('通过桌面端配对、指纹确认、断开、授权限制、权限保存失败恢复与撤销、CLI 互斥、自动重连' +
      (testTray ? '、取消换绑、关闭到托盘与二次唤起' : '') + (x11Tray ? '、X11 托盘图标及右键菜单、原生确认框' : '') +
      (web ? '、工作台终端跨重连保持同一进程、取消断开与退出' : '') + '、退出后离线检查')
  } finally {
    if (app && x11Tray) {
      // 失败时主进程可能仍阻塞在原生对话框内，不再通过它执行清理脚本。
      await stopProcess(app.process())
    } else if (app) {
      await app.evaluate(({ dialog }) => { dialog.showMessageBoxSync = () => 1 }).catch(() => {})
      await app.close().catch(() => app.process().kill())
    }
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
  const line = error.stack?.match(/e2e\.cjs:\d+:\d+/)?.[0] || ''
  console.error('桌面端回归失败：%s (%s %s)', step, error.name, line)
  process.exitCode = 1
})
