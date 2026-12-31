const { app, BrowserWindow, Menu, Tray, nativeImage, dialog, ipcMain, shell, clipboard } = require('electron')
const { join, resolve } = require('node:path')
const { pathToFileURL } = require('node:url')
const { Client } = require('./client.cjs')
const { parseCommand, validOrigin } = require('./pairing.cjs')

const mac = process.platform === 'darwin'
const testMode = !app.isPackaged && process.env.VIBE_DESKTOP_TEST
const executable = process.platform === 'win32' ? 'vibe-client.exe' : 'vibe-client'
const client = new Client(app.isPackaged ? join(process.resourcesPath, executable)
  : process.env.VIBE_CLIENT_BIN || resolve(__dirname, '../target/debug', executable),
  origin => win.webContents.session.resolveProxy(origin))
const index = join(__dirname, 'dist', 'index.html')
const icon = join(__dirname, 'dist', 'icon-192.png')
const phases = {
  loading: '正在读取', unpaired: '未配对', idle: '未连接', busy: '其他接入端运行中',
  starting: '正在连接', online: '已连接', retrying: '正在重连', stopping: '正在断开', failed: '无法读取配置',
}
let win, tray, quitting = false
const selected = new Set()

function showWindow() {
  if (!win || win.isDestroyed() || quitting) return
  if (win.isMinimized()) win.restore()
  win.show()
  win.focus()
}

function running() {
  return ['starting', 'online', 'retrying'].includes(client.state.phase)
}

function confirmStop(action) {
  if (!client.state.activeTasks) return true
  showWindow()
  return dialog.showMessageBoxSync(win, {
    type: 'warning', buttons: ['取消', action], cancelId: 0, defaultId: 0,
    message: '仍有任务或终端正在运行',
    detail: action + '会中断这些任务并关闭终端。请先保存工作。' +
      (tray ? '如需保持连接，可以只关闭窗口。' : ''),
  }) === 1
}

async function stopConnection() {
  if (!running() || !confirmStop('断开连接')) return false
  await client.stop()
  return true
}

function refresh() {
  if (client.child || quitting) return false
  return client.request({ action: 'status' })
}

function start() {
  if (client.child || quitting || client.state.phase !== 'idle') return false
  return client.request({ action: 'run' })
}

async function openWorkbench() {
  const url = client.state.config?.url
  if (!validOrigin(url)) return false
  await shell.openExternal(url)
  return true
}

function updateTray() {
  if (!tray) return
  const { phase, config, working } = client.state
  tray.setToolTip('Vibe Remote · ' + phases[phase])
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: phases[phase], enabled: false },
    { label: '显示主窗口', click: showWindow },
    { type: 'separator' },
    running()
      ? { label: '断开连接', click: stopConnection }
      : { label: '连接主机', enabled: phase === 'idle' && !working, click: start },
    { label: '打开工作台', enabled: !!config, click: () => openWorkbench().catch(showWindow) },
    { type: 'separator' },
    { label: '退出 Vibe Remote', click: () => app.quit() },
  ]))
}

function bindRequests() {
  function trusted(event) {
    return !quitting && event.sender === win.webContents &&
      event.senderFrame === win.webContents.mainFrame && event.senderFrame.url === pathToFileURL(index).href
  }
  function handle(channel, handler) {
    ipcMain.handle(channel, (event, argument) => {
      if (!trusted(event)) throw new Error('请求来源无效')
      return handler(argument)
    })
  }
  function access(options) {
    const allowed = new Set(selected)
    if (!options.command) {
      for (const root of client.state.config?.roots || []) allowed.add(root)
    }
    const { roots, shell } = options
    if (!Array.isArray(roots) || !roots.length || !roots.every(path => allowed.has(path)) ||
      typeof shell !== 'boolean') throw new Error('请重新选择授权目录')
    return { roots: [...new Set(roots)], shell }
  }
  handle('snapshot', () => client.state)
  handle('refresh', refresh)
  handle('start', start)
  handle('stop', stopConnection)
  handle('preview', text => {
    const parsed = parseCommand(text)
    return parsed && { url: parsed.url, verify: parsed.verify }
  })
  handle('folders', async () => {
    const result = await dialog.showOpenDialog(win, {
      title: '选择要授权的项目目录', buttonLabel: '添加目录',
      properties: ['openDirectory', 'multiSelections'],
    })
    if (result.canceled) return []
    for (const dir of result.filePaths) selected.add(dir)
    return result.filePaths
  })
  handle('configure', options => {
    if (client.child || client.state.phase !== 'idle') return false
    return client.request({ action: 'configure', ...access(options) })
  })
  handle('connect', async options => {
    const command = parseCommand(options.command)
    const name = options.name?.trim()
    if (!command || !name || Buffer.byteLength(name) > 200 || /[\x00-\x1f\x7f]/.test(name)) return false
    const replace = client.state.phase === 'idle'
    if (client.child || (!replace && client.state.phase !== 'unpaired')) return false
    const permissions = access(options)
    if (replace) {
      const result = await dialog.showMessageBox(win, {
        type: 'warning', buttons: ['取消', '重新配对'], cancelId: 0, defaultId: 0,
        message: '替换这台电脑的现有绑定？',
        detail: '新服务端 ' + command.url + '\n配对后将替换本机身份、目录和额外程序设置。请在原工作台移除旧主机。',
      })
      if (result.response !== 1 || client.child || quitting) return false
    }
    return client.request({ action: 'connect', ...command, name, replace, ...permissions })
  })
  handle('open-workbench', openWorkbench)
  handle('copy-fingerprint', () => {
    const fingerprint = client.state.config?.fingerprint
    if (fingerprint) clipboard.writeText(fingerprint)
    return !!fingerprint
  })
  ipcMain.on('quit', event => { if (trusted(event)) app.quit() })
  let lastFingerprint
  client.on('change', state => {
    if (quitting) return
    if (lastFingerprint !== state.config?.fingerprint) {
      selected.clear()
      lastFingerprint = state.config?.fingerprint
    }
    if (!win.isDestroyed()) win.webContents.send('change', state)
    updateTray()
  })
}

function createWindow() {
  Menu.setApplicationMenu(mac ? Menu.buildFromTemplate([
    { role: 'appMenu' }, { role: 'editMenu' }, { role: 'windowMenu' },
  ]) : null)
  win = new BrowserWindow({
    width: 940, height: 676, minWidth: 768, minHeight: 556, show: false,
    title: 'Vibe Remote', backgroundColor: '#f5f7fb', icon,
    ...(mac && { titleBarStyle: 'hidden', trafficLightPosition: { x: 18, y: 16 } }),
    webPreferences: {
      contextIsolation: true, nodeIntegration: false, sandbox: true, webviewTag: false,
      preload: join(__dirname, 'preload.cjs'), devTools: !app.isPackaged, spellcheck: false,
    },
  })
  const contents = win.webContents
  contents.setWindowOpenHandler(() => ({ action: 'deny' }))
  contents.on('will-navigate', event => event.preventDefault())
  contents.session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false))
  contents.session.setPermissionCheckHandler(() => false)
  contents.on('context-menu', (_, params) => {
    if (params.isEditable || params.selectionText) {
      const items = params.isEditable ? ['cut', 'copy', 'paste', 'selectAll'] : ['copy']
      Menu.buildFromTemplate(items.map(role => ({ role }))).popup({ window: win })
    }
  })
  if (testMode !== '1') {
    try {
      const size = mac ? 18 : 24
      tray = new Tray(nativeImage.createFromPath(icon).resize({ width: size, height: size }))
      tray.on('click', showWindow)
      client.state.tray = true
    } catch {
      client.state.tray = false
    }
  }
  win.on('close', event => {
    if (quitting) return
    event.preventDefault()
    if (tray) win.hide()
    else app.quit()
  })
  win.once('ready-to-show', showWindow)
  bindRequests()
  refresh()
  win.loadFile(index).catch(() => {
    dialog.showErrorBox('Vibe Remote', '桌面界面加载失败，请检查安装包是否完整。')
    app.quit()
  })
}

if (!app.requestSingleInstanceLock()) {
  app.quit()
} else {
  app.on('second-instance', showWindow)
  app.on('activate', showWindow)
  app.on('before-quit', event => {
    if (quitting && !client.child) return
    event.preventDefault()
    if (quitting || !confirmStop('退出应用')) return
    quitting = true
    tray?.destroy()
    client.stop().finally(() => app.quit())
  })
  app.whenReady().then(createWindow)
}
