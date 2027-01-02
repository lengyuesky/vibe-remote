// 安装 web、desktop 依赖后运行 node desktop/tests/tool-settings.cjs。主机 RPC 和剪贴板均在内存中模拟。
const assert = require('node:assert/strict')
const { createRequire } = require('node:module')
const { resolve } = require('node:path')
const { chromium, webkit } = require('playwright-core')
const root = resolve(__dirname, '../../web')
const fromWeb = createRequire(resolve(root, 'package.json'))

const fixture = `
  import { createApp, h, KeepAlive, ref } from 'vue'
  import './style.css'
  import ConfirmDialog from './components/ConfirmDialog.vue'
  import HistoryView from './components/HistoryView.vue'
  import { confirmDialog, promptDialog } from './dialog'
  import { alertUser, toasts } from './ui'
  import GeneralSettings from './components/GeneralSettings.vue'
  import NewSession from './components/NewSession.vue'
  import ToolSettings from './components/ToolSettings.vue'
  import TerminalView from './components/TerminalView.vue'
  import TabBar from './components/TabBar.vue'
  import Palette from './components/Palette.vue'
  import FindFiles from './workspace/FindFiles.vue'
  import FileTree from './workspace/FileTree.vue'
  import WorkspaceEditor from './workspace/WorkspaceEditor.vue'
  import GitPanel from './workspace/GitPanel.vue'
  import { openDocument, quickCreate, view } from './bench'
  import { machines } from './catalog'
  import { state } from './bridge'
  import { prefs, resetPreferences, importPreferences } from './preferences'
  const section = ref('terminal')
  const showGit = ref(true)
  Object.assign(window, { prefs, resetPreferences, importPreferences, section, showGit, state, view, machines, quickCreate, calls: [], copied: [] })
  Object.assign(window, { confirmDialog, promptDialog, alertUser, toasts })
  Object.defineProperty(navigator, 'clipboard', { value: { writeText: text => window.copied.push(text) } })
  const codex = { id: 'codex', name: 'Codex', available: true, capabilities: ['chat'] }
  const claude = { id: 'claude', name: 'Claude Code', available: true, capabilities: ['chat'] }
  const opencode = { id: 'opencode', name: 'OpenCode', available: true, capabilities: ['chat', 'terminal', 'approval'] }
  const pi = { id: 'pi', name: 'Pi', available: true, capabilities: ['chat', 'terminal'] }
  machines.local = { sessions: [], agents: [codex], projects: [{ path: '/test', trusted: true }] }
  machines.other = { sessions: [], removedIds: new Set(), agents: [codex, claude, pi, opencode],
    projects: [{ name: 'Other project', path: '/other', trusted: true }] }
  const doc = { name: 'example.txt', file: 'example.txt', path: '/test/example.txt', project: '/test' }
  view.hostId = 'local'
  openDocument({ ...doc, kind: 'file' })
  openDocument({ ...doc, kind: 'diff', staged: false })
  window.diffLine = 'new'
  const session = { id: 'one', epoch: 1, controller: 'browser', status: 'idle' }
  createApp({ render: () => section.value === 'workspace' ? [
    h('div', { style: 'min-width:0' }, [h(TabBar)]),
    h(FileTree, { hostId: 'local', path: '/test' }),
    h(FindFiles, { hostId: 'local', path: '/test' }),
    view.dialog === 'search' ? h(Palette, { panels: true, shell: false }) : null,
    h(ConfirmDialog),
  ] : [
    h('aside', section.value === 'session' ? h(NewSession) :
      h(['general', 'shortcuts'].includes(section.value) ? GeneralSettings : ToolSettings, { section: section.value })),
    h(TerminalView, { hostId: 'local', session, content: 'terminal', reset: 0, offset: 0, active: true, loaded: true }),
    ...view.tabs.filter(tab => tab.doc).map(tab => h(WorkspaceEditor, { key: tab.key, hostId: tab.hostId, doc: tab.doc, onOpen: openDocument })),
    h(KeepAlive, () => showGit.value ? h(GitPanel, { hostId: 'local', path: '/test', onOpen: openDocument }) : null),
    h(ConfirmDialog),
    view.dialog === 'history' ? h(HistoryView) : null,
  ] }).mount('#app')
`
const bridge = `
  export const state = { peer: 'browser', accountId: 'first', connected: true, hosts: [
    { id: 'local', name: 'Local', ready: true }, { id: 'other', name: 'Other', ready: true },
  ] }
  const saved = new Map()
  export async function cache(key, data) { saved.set(key, JSON.stringify(data)) }
  export async function cached(key) { return JSON.parse(saved.get(key) || 'null') }
  export function onEvent() {} export function updatePreferences() {}
  export async function rpc(host, method, args) {
    window.calls.push([method, args])
    if (method === 'history.list') return Array.from({ length: 2000 }, (_, i) => ({
      title: '历史 ' + (i + 1), nativeId: 'record-' + (i + 1), cwd: '/test', agent: 'codex', updatedAt: 1,
    }))
    if (method === 'agent.models') {
      if (args.agent === 'opencode') return { models: [{ model: 'local/chat', efforts: null }] }
      if (args.agent !== 'pi') return { models: [] }
      return {
        defaultModel: 'local/standard', defaultEffort: 'low',
        models: [{ model: 'local/standard', efforts: ['off', 'low', 'high'] },
          { model: 'local/fast', efforts: [] }, { model: 'other/large', efforts: null }],
      }
    }
    if (method === 'session.create') {
      if (window.failCreate) throw new Error('模拟创建失败')
      return { ...args, id: 'created-' + window.calls.length, status: 'idle', approvals: [] }
    }
    if (method === 'fs.read') return { version: '1', size: 3, data: btoa('abc') }
    if (method === 'fs.list') return { entries: [{ path: '/test/example.txt', name: 'example.txt' }], total: 1 }
    if (method === 'fs.search') return { hits: [{ path: '/test/a[1].txt', name: 'a[1].txt', relative: 'dir/a[1].txt',
      preview: args.mode === 'text' ? '<b>A[1]</b> + a[1]' : undefined }] }
    if (method === 'git.status') {
      const branch = window.branch || 'main'
      await window.holdStatus
      return { repo: true, branch, files: [{ file: 'example.txt', index: 'M', work: 'M' }] }
    }
    if (method === 'git.diff') {
      const line = window.diffLine
      await window.holdDiff
      return { text: '--- a/file\\n+++ b/file\\n@@ -1,2 +1,2 @@\\n same\\n-old\\n\\\\ No newline at end of file\\n+' + line +
        '\\n@@ -12,21 +16,21 @@ data\\n' + ' same\\n'.repeat(20) + '-abc😀 101 xx\\n+abc🙂 151 xx' }
    }
  }
`

async function feedback(page) {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.evaluate(() => {
    window.answers = Promise.all([
      promptDialog('编辑备注', { initialValue: '初始值', multiline: true }),
      confirmDialog('第二个请求', { cancelText: '返回编辑' }),
    ])
  })
  const prompt = page.getByRole('dialog', { name: '编辑备注' })
  const input = prompt.getByRole('textbox')
  const animations = dialog => dialog.evaluate(el => [el.parentElement, el].map(node => getComputedStyle(node).animationName))
  assert.deepEqual(await animations(prompt), ['none', 'none'])
  assert.equal(await input.inputValue(), '初始值')
  await input.fill('第一行')
  await input.press('Enter')
  await page.keyboard.insertText('第二行')
  await page.evaluate(() => { prefs.reduceMotion = true })
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await input.press('Control+Enter')
  const next = page.getByRole('dialog', { name: '确认操作' })
  await next.getByText('第二个请求').waitFor()
  assert.deepEqual(await animations(next), ['none', 'none'])
  await page.evaluate(() => { prefs.reduceMotion = false })
  await page.emulateMedia({ reducedMotion: null })
  assert.equal(await page.getByRole('dialog').count(), 1)
  // 自定义的具有 tabindex 的元素也在首尾焦点循环内。
  await next.evaluate(el => {
    const last = document.createElement('span')
    last.tabIndex = 0
    last.textContent = '详情'
    el.append(last)
  })
  await next.getByLabel('关闭').press('Shift+Tab')
  assert(await next.getByText('详情').evaluate(el => el === document.activeElement))
  await page.keyboard.press('Tab')
  assert(await next.getByLabel('关闭').evaluate(el => el === document.activeElement))
  await next.getByRole('button', { name: '返回编辑' }).click()
  assert.deepEqual(await page.evaluate(() => answers), ['第一行\n第二行', false])

  await page.evaluate(() => { alertUser('错误', true); alertUser('成功') })
  await page.clock.fastForward(3100)
  assert.deepEqual(await page.evaluate(() => toasts.value.map(t => t.message)), ['错误'])
  await page.clock.fastForward(3500)
  assert.equal(await page.evaluate(() => toasts.value.length), 0)

  await page.evaluate(() => { view.dialog = 'history' })
  const history = page.getByRole('dialog', { name: '原生会话历史' })
  const entries = history.locator('.history-row')
  await history.getByText('加载更多（60 / 2000）').waitFor()
  assert.equal(await entries.count(), 60)
  await history.locator('.history-list').evaluate(el => { el.scrollTop = el.scrollHeight })
  await history.getByText('加载更多（120 / 2000）').waitFor()
  assert.equal(await entries.count(), 120)
  await history.getByRole('button', { name: /加载更多/ }).click()
  assert.equal(await entries.count(), 180)
  const search = history.getByRole('textbox')
  await search.fill('record-2000')
  assert.equal(await entries.count(), 1)
  await history.getByText('历史 2000', { exact: true }).waitFor()
  await search.fill('')
  assert.equal(await entries.count(), 60)
  assert.equal(await history.locator('.history-list').evaluate(el => el.scrollTop), 0)
  await page.keyboard.press('Escape')
  await history.waitFor({ state: 'hidden' })
}

async function workspace(page) {
  await page.evaluate(() => {
    const docs = view.tabs.filter(tab => tab.doc)
    for (let i = 0; i < 6; i++) docs.push({ ...docs[0], key: 'tab' + i, title: '标签 ' + i })
    Object.assign(view, { tabs: docs, primary: docs[0].key, focus: docs[0].key, secondary: '', dialog: 'search' })
    machines.local.sessions.push({ title: '<i>demo[1]</i>', agent: 'codex', id: 'demo' })
    prefs.confirmClose = true
    window.section.value = 'workspace'
  })
  const panel = page.getByRole('dialog', { name: '命令面板' })
  await panel.waitFor()
  assert.deepEqual(await panel.locator('h3').allTextContents(), ['常用命令', '工作台操作', '主机', '已打开的文件', '会话'])
  assert.equal(await panel.locator('.menu-item:not(:has(svg))').count(), 0)
  assert.equal(await panel.getByText('切换普通终端').count(), 0)
  const query = panel.locator('input')
  await query.fill('DEMO[1]')
  assert.equal(await panel.locator('mark').textContent(), 'demo[1]')
  assert.equal(await panel.locator('.results i').count(), 0)
  await query.fill('切换')
  await query.press('ArrowUp')
  assert.match(await panel.locator('.highlighted').innerText(), /切换主机/)
  await query.press('ArrowDown')
  assert.match(await panel.locator('.highlighted').innerText(), /主题/)
  const initialTheme = await page.locator('html').getAttribute('data-theme')
  await query.press('Enter')
  await panel.waitFor({ state: 'hidden' })
  assert.notEqual(await page.locator('html').getAttribute('data-theme'), initialTheme)

  const search = page.getByLabel('搜索项目')
  await search.fill('a[1]')
  await search.press('Enter')
  const preview = page.locator('.hit code')
  await preview.waitFor()
  assert.deepEqual(await preview.locator('mark').allTextContents(), ['A[1]', 'a[1]'])
  assert.equal(await preview.textContent(), '<b>A[1]</b> + a[1]')
  assert.equal(await preview.locator('b').count(), 0)
  await page.getByText('文件名', { exact: true }).click()
  await search.press('Enter')
  await page.locator('.hit mark').first().waitFor()
  assert.deepEqual(await page.locator('.hit mark').allTextContents(), ['a[1]', 'a[1]'])

  const row = page.locator('.tree .item')
  const popup = page.locator('.backdrop .menu')
  for (const zoom of [85, 130]) {
    await page.evaluate(value => { prefs.zoom = value }, zoom)
    const rect = await row.boundingBox()
    await row.click({ button: 'right', position: { x: 12, y: 12 } })
    const menu = await popup.boundingBox()
    assert(Math.abs(menu.x - rect.x - 12) <= 2 && Math.abs(menu.y - rect.y - 12) <= 2)
    await page.keyboard.press('Escape')
    await row.dispatchEvent('contextmenu', { clientX: 1278, clientY: 718 })
    const edge = await popup.boundingBox()
    assert(edge.x + edge.width <= 1280 && edge.y + edge.height <= 720)
    await page.keyboard.press('Escape')
  }
  await page.evaluate(() => { prefs.zoom = 100 })

  const tabs = page.locator('.tabs')
  await tabs.locator('.fade-right').waitFor()
  await tabs.locator('.scroll').evaluate(el => { el.scrollLeft = el.scrollWidth })
  await tabs.locator('.fade-left:not(.fade-right)').waitFor()
  await tabs.locator('.scroll').evaluate(el => { el.scrollLeft = 0 })
  await tabs.locator('.fade-right:not(.fade-left)').waitFor()
  const tab = tabs.locator('.tab')
  const transfer = await page.evaluateHandle(() => new DataTransfer())
  const second = await tab.nth(1).boundingBox()
  await tab.first().dispatchEvent('dragstart', { dataTransfer: transfer })
  await tab.nth(1).dispatchEvent('dragover', { dataTransfer: transfer, clientX: second.x + second.width - 5 })
  await tabs.locator('.insert-after').waitFor()
  await tab.nth(1).dispatchEvent('drop', { dataTransfer: transfer })
  assert.equal(await tab.first().locator('.target').textContent(), 'example.txt · Diff')
  assert.equal(await tabs.locator('.insert-after').count(), 0)
  for (const action of ['取消', '关闭其他标签']) {
    await tab.first().click({ button: 'right' })
    await page.getByRole('button', { name: '关闭其他标签' }).click()
    const modal = page.getByRole('dialog', { name: '关闭其他标签' })
    await modal.getByRole('button', { name: action, exact: true }).click()
    assert.equal(await tab.count(), action === '取消' ? 8 : 1)
  }
}

async function run() {
  const { output } = await fromWeb('vite').build({
    root, configFile: false, logLevel: 'error',
    plugins: [fromWeb('@vitejs/plugin-vue').default(), {
      name: 'tool-settings',
      load(id) {
        if (id.endsWith('/src/main.ts')) return fixture
        if (id.endsWith('/src/bridge.ts')) return bridge
      },
    }],
    build: { write: false, rollupOptions: { input: resolve(root, 'src/main.ts') } },
  })
  const browser = process.env.VIBE_DESKTOP_WEBKIT
    ? await webkit.launch({ executablePath: process.env.VIBE_DESKTOP_WEBKIT })
    : await chromium.launch(process.env.VIBE_DESKTOP_CHROMIUM ? { executablePath: process.env.VIBE_DESKTOP_CHROMIUM } : { channel: 'chrome' })
  try {
    const page = await browser.newPage()
    await page.clock.install()
    page.setDefaultTimeout(10000)
    const errors = []
    page.on('pageerror', e => errors.push(e.message))
    await page.route('**/*', route => {
      const { pathname } = new URL(route.request().url())
      if (pathname === '/') return route.fulfill({ contentType: 'text/html', body: `<!doctype html><meta charset="utf-8">
        <link rel="stylesheet" href="/${output.find(a => a.fileName.endsWith('.css')).fileName}">
        <style>#app{display:grid;grid-template-columns:35% 35% 30%;grid-template-rows:50% 50%}aside{grid-row:span 2;padding:16px}</style>
        <div id="app"></div><script type="module" src="/${output.find(a => a.isEntry).fileName}"></script>` })
      const asset = output.find(a => '/' + a.fileName === pathname)
      if (!asset) return route.abort()
      return route.fulfill({ contentType: asset.code ? 'text/javascript' : 'text/css', body: asset.code || asset.source })
    })
    await page.goto('https://tools.invalid/')
    const field = text => page.locator('aside').getByLabel(text)
    const section = value => page.evaluate(value => { window.section.value = value }, value)
    const reset = () => page.evaluate(() => resetPreferences(window.section.value))
    const count = method => page.evaluate(method => calls.filter(c => c[0] === method).length, method)
    await page.getByText('terminal', { exact: true }).first().waitFor()
    await feedback(page)
    const family = field('终端字体')
    const fonts = '"JetBrains Mono", Menlo, monospace'
    await family.fill(fonts)
    assert.match(await page.locator('.xterm-rows').evaluate(el => getComputedStyle(el).fontFamily), /JetBrains Mono/)
    await family.fill('Menlo; color: red')
    await family.blur()
    assert.equal(await family.inputValue(), fonts)
    await assert.rejects(page.evaluate(() => importPreferences(JSON.stringify({
      format: 'vibe-preferences-v1', preferences: { terminalFamily: 'Menlo; color: red' },
    }))), /未导入/)
    await field('选中文本后自动复制').check()
    await page.waitForFunction(() => calls.some(c => c[0] === 'terminal.resize'))
    await page.locator('.xterm-screen').dblclick({ position: { x: 20, y: 6 } })
    await page.waitForFunction(() => copied.length > 0)
    assert.deepEqual(await page.evaluate(() => copied), ['terminal'])
    const scrollback = field('滚动缓冲区')
    await scrollback.fill('0')
    await scrollback.blur()
    assert.equal(await page.evaluate(() => prefs.terminalScrollback), 0)
    await scrollback.fill('50001')
    await scrollback.blur()
    assert.equal(await scrollback.inputValue(), '0')
    await field('光标样式').selectOption('bar')
    await field('粘贴含换行').check()
    const paste = () => page.locator('.xterm-helper-textarea').evaluate(target => {
      const paste = new Event('paste', { cancelable: true, bubbles: true })
      Object.defineProperty(paste, 'clipboardData', { value: { getData: () => 'test\n' } })
      target.dispatchEvent(paste)
    })
    let prompt = ''
    const pasteDialog = page.getByRole('dialog', { name: '确认粘贴到终端' })
    await paste()
    await pasteDialog.getByText(/换行/).waitFor()
    await pasteDialog.getByText('取消').click()
    assert.equal(await count('terminal.input'), 0)
    await paste()
    await pasteDialog.getByText('继续粘贴', { exact: true }).click()
    assert.equal(await count('terminal.input'), 1)
    assert.equal(await page.evaluate(() => calls.find(c => c[0] === 'terminal.input')[1].data), 'test\r')
    await reset()
    assert.equal(await scrollback.inputValue(), '6000')
    await paste()
    assert.equal(await count('terminal.input'), 2)

    // 使用模拟时钟检查长按的重复次数、松手后的 click 去重和取消后的停发。
    await page.setViewportSize({ width: 740, height: 800 })
    const keys = page.locator('.terminal-keys')
    const key = text => keys.getByText(text, { exact: true })
    const inputData = () => page.evaluate(() => calls.filter(c => c[0] === 'terminal.input').slice(2).map(c => c[1].data).join(''))
    await key('Ctrl').click()
    assert.equal(await key('Ctrl').getAttribute('aria-pressed'), 'true')
    await page.locator('.xterm-helper-textarea').press('a')
    assert.equal(await key('Ctrl').getAttribute('aria-pressed'), 'false')
    for (const text of ['Ctrl D', 'Ctrl L', '/', 'Enter']) await key(text).click()
    assert.equal(await inputData(), '\x01\x04\x0c/\r')
    const arrow = key('↓')
    const press = () => arrow.dispatchEvent('pointerdown', { pointerType: 'touch', isPrimary: true })
    await press()
    await page.clock.runFor(570)
    await arrow.dispatchEvent('pointerup')
    await arrow.dispatchEvent('click', { detail: 1 })
    const repeated = await inputData()
    assert.match(repeated, /(?:\x1b\[B){3,}$/)
    await press()
    await arrow.dispatchEvent('pointercancel')
    await page.clock.runFor(500)
    assert.equal(await inputData(), repeated)
    await page.setViewportSize({ width: 1280, height: 720 })

    await section('editor')
    await field('缩进宽度').selectOption('4')
    await field('自动换行').check()
    await field('显示行号').uncheck()
    await field('编辑器字号').press('End')
    const code = page.locator('.cm-content')
    const editorSize = () => page.locator('.cm-scroller').evaluate(el => getComputedStyle(el).fontSize)
    assert.equal(await editorSize(), '24px')
    assert(await page.locator('.cm-lineNumbers').isHidden())
    assert(await page.locator('.cm-lineWrapping').isVisible())
    await code.press('Tab')
    assert.equal(await code.textContent(), '    abc')
    await reset()
    assert.equal(await editorSize(), '14px')
    assert(await page.locator('.cm-lineNumbers').isVisible())
    assert.equal(await code.textContent(), '    abc')

    await section('git')
    await field('差异展示').selectOption('split')
    await field('差异自动换行').check()
    await field('刷新方式').selectOption('manual')
    await field('暂存和取消暂存').check()
    const unified = page.locator('.diff-body:not(.split)')
    await unified.waitFor()
    assert.deepEqual(await unified.locator('.context').first().locator('.number').allTextContents(), ['1', '1'])
    assert.deepEqual(await unified.locator('.removed').last().locator('.number').allTextContents(), ['32', ''])
    assert.deepEqual(await unified.locator('.added').last().locator('.number').allTextContents(), ['', '36'])
    assert.deepEqual(await unified.locator('.added').last().locator('mark').allTextContents(), ['🙂', '5'])
    await page.setViewportSize({ width: 2000, height: 800 })
    const diff = page.locator('.diff.wrapped .split')
    const before = await diff.locator('.removed').first().boundingBox()
    const after = await diff.locator('.added').first().boundingBox()
    assert(before.x < after.x && before.y === after.y)
    assert.match(await diff.locator('.removed').first().textContent(), /No newline at end of file/)
    assert.deepEqual(await diff.locator('.added .number').allTextContents(), ['2', '36'])
    assert.deepEqual(await diff.locator('.removed').last().locator('mark').allTextContents(), ['😀', '0'])
    const activeHunk = diff.locator('.hunk[aria-current=true]')
    await page.getByLabel('下一处变更').click()
    assert.match(await activeHunk.innerText(), /-1,2/)
    await page.getByLabel('上一处变更').click()
    assert.match(await activeHunk.innerText(), /-12,21/)
    assert(await page.locator('.diff').evaluate(el => el.scrollTop > 0))
    await page.getByLabel('下一处变更').click()
    assert.match(await activeHunk.innerText(), /-1,2/)
    await page.getByLabel('打开原文件').click()
    assert.equal(await page.evaluate(() => view.tabs.find(tab => tab.key === view.focus).doc.kind), 'file')
    assert.equal(await code.textContent(), '    abc')
    const stage = page.getByRole('dialog', { name: '暂存变更', exact: true })
    const unstage = page.getByRole('dialog', { name: '取消暂存变更' })
    await page.getByLabel('暂存 example.txt', { exact: true }).click()
    await stage.getByText(/暂存以下 1 项/).waitFor()
    await stage.getByRole('button', { name: '取消' }).click()
    assert.equal(await count('git.stage'), 0)
    await page.getByLabel('取消暂存全部').click()
    await unstage.getByText(/取消暂存以下 1 项/).waitFor()
    await page.keyboard.press('Escape')
    assert.equal(await count('git.unstage'), 0)
    const reads = await count('git.status')
    const diffs = await count('git.diff')
    await page.clock.fastForward(4200)
    assert.equal(await count('git.status'), reads)
    assert.equal(await count('git.diff'), diffs)
    const work = page.locator('.git .group').filter({ hasText: '工作区变更' })
    const reopen = work.getByTitle('example.txt · 查看差异')
    await page.evaluate(() => { window.diffLine = 'updated' })
    await reopen.click()
    assert.equal(await count('git.diff'), diffs + 1)
    assert.equal(await diff.locator('.added .content').first().textContent(), '+updated')

    // 已发出的读取还未返回时再次打开，最终仍应显示最新版本。
    await page.evaluate(() => { window.holdDiff = new Promise(resolve => { window.releaseDiff = resolve }) })
    await reopen.click()
    await reopen.click()
    await page.evaluate(() => { window.diffLine = 'latest' })
    await reopen.click()
    assert.equal(await count('git.diff'), diffs + 2)
    await page.evaluate(() => window.releaseDiff())
    await diff.getByText('+latest', { exact: true }).waitFor()
    assert.equal(await count('git.diff'), diffs + 3)

    // 从列表重开后紧接着手动刷新，不能丢掉后一次读取。
    await page.evaluate(() => { window.holdDiff = new Promise(resolve => { window.releaseDiff = resolve }) })
    await reopen.click()
    await page.evaluate(() => { window.diffLine = 'manual' })
    await page.locator('.workspace-editor').filter({ has: diff }).getByLabel('重新加载').click()
    assert.equal(await count('git.diff'), diffs + 4)
    await page.evaluate(() => window.releaseDiff())
    await diff.getByText('+manual', { exact: true }).waitFor()
    assert.equal(await count('git.diff'), diffs + 5)

    const fileReads = await count('fs.read')
    await work.getByTitle('打开文件').click()
    assert.equal(await count('fs.read'), fileReads)
    assert.equal(await code.textContent(), '    abc')
    assert.equal(await count('git.diff'), diffs + 5)
    await page.getByLabel('刷新变更').click()
    assert.equal(await count('git.status'), reads + 1)
    await page.getByLabel('暂存 example.txt', { exact: true }).click()
    await stage.getByRole('button', { name: '暂存' }).click()
    assert.equal(await count('git.stage'), 1)
    assert.equal(await count('git.status'), reads + 2)

    // 切走再回到 Git 面板时，旧请求即使最后返回也不能覆盖新分支。
    await page.evaluate(() => { window.holdStatus = new Promise(resolve => { window.releaseStatus = resolve }) })
    await page.getByLabel('刷新变更').click()
    await page.evaluate(() => { showGit.value = false })
    await page.locator('.git').waitFor({ state: 'hidden' })
    await page.evaluate(() => { window.holdStatus = null; window.branch = 'new-branch'; showGit.value = true })
    const branch = page.locator('.git .select-branch')
    await branch.getByText('new-branch').waitFor()
    await page.evaluate(() => window.releaseStatus())
    await page.clock.fastForward(4200)
    assert.equal(await branch.innerText(), 'new-branch')
    assert.equal(await count('git.status'), reads + 4)
    await reset()
    assert(await page.locator('.diff-body.split').isHidden())
    await page.clock.fastForward(4200)
    assert(await count('git.status') > reads + 4)
    assert(await count('git.diff') > diffs + 5)

    const reload = page.locator('.workspace-editor').filter({ has: code }).getByLabel('重新加载')
    await reload.click()
    const confirmReload = page.getByRole('dialog', { name: '重新加载文件' })
    await confirmReload.getByText('取消').click()
    assert.equal(await code.textContent(), '    abc')
    await reload.click()
    await confirmReload.getByText('放弃修改并重新加载').click()
    await page.waitForFunction(() => document.querySelector('.cm-content')?.textContent === 'abc')
    assert.equal(await code.textContent(), 'abc')
    await page.setViewportSize({ width: 1280, height: 720 })

    await section('shortcuts')
    await field('搜索快捷键').fill('命令面板')
    const shortcut = field('修改快捷键 · 命令面板')
    await shortcut.click()
    await shortcut.press('Control+b')
    assert.match(await page.getByRole('alert').innerText(), /已用于/)
    await shortcut.press('Control+s')
    assert.match(await page.getByRole('alert').innerText(), /浏览器/)
    await shortcut.press('Control+Shift+K')
    assert.equal(await page.evaluate(() => prefs.keySearch), 'Shift+K')
    await assert.rejects(page.evaluate(() => importPreferences(JSON.stringify({
      format: 'vibe-preferences-v1', preferences: { keySearch: 'B' },
    }))), /重复快捷键/)
    await reset()
    assert.equal(await page.evaluate(() => prefs.keySearch), 'K')

    await page.evaluate(() => { prefs.defaultAgent = 'claude' })
    await section('session')
    const currentAgent = page.locator('#create-session .agent.active')
    const host = page.locator('#create-session').getByLabel(/^主机/)
    assert.equal(await currentAgent.innerText(), 'Codex')
    await host.selectOption('other')
    assert.equal(await currentAgent.innerText(), 'Claude Code')
    await page.getByRole('button', { name: 'Codex', exact: true }).click()
    await host.selectOption('local')
    await host.selectOption('other')
    assert.equal(await currentAgent.innerText(), 'Codex')
    assert.equal(await page.evaluate(() => prefs.defaultAgent), 'claude')

    // 主机没有 Pi 时暂时回退，在支持 Pi 的主机上应用首选项。
    await section('general')
    await field('默认选择的智能体').selectOption('pi')
    await section('session')
    assert.equal(await currentAgent.innerText(), 'Codex')
    await host.selectOption('other')
    assert.equal(await currentAgent.innerText(), 'Pi')
    const form = page.locator('#create-session')
    const warning = form.getByText(/默认不逐次请求审批/)
    const summary = form.locator('summary')
    const model = form.getByLabel('模型', { exact: true })
    const effort = form.getByLabel('思考强度', { exact: true })
    const permission = form.getByLabel(/^权限模式/)
    const sandbox = form.getByLabel(/^沙箱/)
    await warning.waitFor()
    await form.getByRole('button', { name: '原生终端' }).click()
    assert(await warning.isVisible())
    assert.equal(await summary.count(), 0)
    await form.getByRole('button', { name: '聊天' }).click()
    assert.equal(await count('agent.models'), 0)
    await summary.click()
    await model.waitFor()
    assert.deepEqual(await page.evaluate(() => calls.find(c => c[0] === 'agent.models')[1]), { agent: 'pi', cwd: '/other' })
    assert.equal(await permission.count(), 0)
    assert.equal(await sandbox.count(), 0)
    assert.match(await model.locator('option:checked').textContent(), /本机默认 · local\/standard/)
    assert.deepEqual(await effort.locator('option').allTextContents(), ['本机默认 · low', '关闭 · off', '低 · low', '高 · high'])
    await effort.selectOption('high')
    await model.selectOption('local/fast')
    assert(await effort.isDisabled())
    assert.equal(await summary.innerText(), '模型与权限 · local/fast')
    await model.selectOption('other/large')
    await effort.selectOption('off')
    assert.equal(await summary.innerText(), '模型与权限 · other/large · off')

    // 双向切换都要清空上一个智能体的参数，尤其不能把沙箱或审批选项传给 Pi。
    await form.getByRole('button', { name: 'Codex', exact: true }).click()
    assert.equal(await warning.count(), 0)
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await permission.selectOption('on-request')
    await sandbox.selectOption('read-only')
    await form.getByRole('button', { name: 'OpenCode', exact: true }).click()
    await form.getByText(/批准只对本次操作生效/).waitFor()
    assert.equal(await permission.count(), 0)
    assert.equal(await sandbox.count(), 0)
    await model.selectOption('local/chat')
    await effort.selectOption('medium')
    assert.equal(await summary.innerText(), '模型与权限 · local/chat · medium')
    await form.getByRole('button', { name: 'Pi', exact: true }).click()
    await warning.waitFor()
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await model.selectOption('other/large')
    await effort.selectOption('off')
    assert.equal(await count('session.create'), 0)
    await page.getByRole('button', { name: '创建会话', exact: true }).click()
    assert.equal(await count('session.create'), 1)
    const created = await page.evaluate(() => calls.find(c => c[0] === 'session.create')[1])
    assert.equal(created.agent, 'pi')
    assert.equal(created.mode, 'chat')
    assert.deepEqual(created.options, { model: 'other/large', effort: 'off' })

    const ready = () => form.locator('fieldset:enabled').waitFor()
    const reopenSession = async () => {
      await section('general')
      await section('session')
      await ready()
    }
    const selectAgent = name => form.getByRole('button', { name, exact: true }).click()
    const submit = page.locator('[form=create-session]')
    await page.evaluate(() => { prefs.defaultAgent = 'auto' })
    await reopenSession()
    assert.equal(await currentAgent.innerText(), 'Pi')
    assert.equal(await summary.innerText(), '模型与权限 · other/large · off')
    await summary.click()
    assert.equal(await model.inputValue(), 'other/large')
    assert.equal(await effort.inputValue(), 'off')
    // 改动后取消、创建失败都不能更新记录，指定首选程序也不能继承别人的参数。
    await model.selectOption('local/fast')
    await page.getByRole('button', { name: '取消', exact: true }).click()
    await reopenSession()
    assert.equal(await summary.innerText(), '模型与权限 · other/large · off')
    await page.evaluate(() => { prefs.defaultAgent = 'codex'; window.failCreate = true })
    await reopenSession()
    assert.equal(await currentAgent.innerText(), 'Codex')
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await submit.click()
    await form.getByText('模拟创建失败').waitFor()
    await page.evaluate(() => { prefs.defaultAgent = 'auto'; window.failCreate = false })
    await reopenSession()
    assert.equal(await currentAgent.innerText(), 'Pi')
    assert.equal(await summary.innerText(), '模型与权限 · other/large · off')

    await selectAgent('Codex')
    await summary.click()
    await model.selectOption('-')
    await form.getByLabel('模型名称').fill('manual-model')
    await effort.selectOption('high')
    await permission.selectOption('on-request')
    await sandbox.selectOption('read-only')
    await form.getByLabel('会话名称').fill('仅此一次')
    await submit.click()
    await reopenSession()
    assert.equal(await form.getByLabel('会话名称').inputValue(), '')
    assert.equal(await summary.innerText(), '模型与权限 · manual-model · high · on-request · read-only')
    await summary.click()
    assert.equal(await model.inputValue(), 'manual-model')
    assert.equal(await effort.inputValue(), 'high')
    assert.equal(await permission.inputValue(), 'on-request')
    assert.equal(await sandbox.inputValue(), 'read-only')
    // 当前工作台即使选中了另一台主机，快捷新建也以点击的会话为准。
    await page.evaluate(async () => {
      view.hostId = 'local'
      view.cwd = '/test'
      prefs.defaultAgent = 'pi'
      await quickCreate('other', '/other')
      prefs.defaultAgent = 'auto'
    })
    const lastCreation = () => page.evaluate(() => calls.filter(c => c[0] === 'session.create').at(-1)[1])
    const fast = await lastCreation()
    assert.equal(fast.cwd, '/other')
    assert.equal(fast.agent, 'codex')
    assert.equal(fast.title, undefined)
    assert.deepEqual(fast.options, { model: 'manual-model', effort: 'high', permission: 'on-request', sandbox: 'read-only' })
    await selectAgent('Pi')
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await selectAgent('Codex')
    assert.equal(await sandbox.inputValue(), 'read-only')

    // 不同目录、主机和账号互不继承；重新要求信任的项目必须手动勾选。
    await page.evaluate(() => {
      machines.other.projects.push({ name: 'Second', path: '/second', trusted: false })
      machines.local.projects = [{ name: 'Same path', path: '/other', trusted: true }]
    })
    const directory = form.getByLabel(/^项目目录/)
    await directory.selectOption('/second')
    await ready()
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await form.getByRole('checkbox').check()
    await directory.selectOption('/other')
    await ready()
    assert.equal(await sandbox.inputValue(), 'read-only')
    await directory.selectOption('/second')
    await ready()
    assert(!await form.getByRole('checkbox').isChecked())
    await host.selectOption('local')
    await ready()
    assert.equal(await directory.inputValue(), '/other')
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await page.evaluate(() => { state.accountId = 'second' })
    await reopenSession()
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    await page.evaluate(() => { state.accountId = 'first' })
    await reopenSession()
    assert.match(await summary.innerText(), /read-only/)

    await selectAgent('Pi')
    await form.getByRole('button', { name: '原生终端' }).click()
    await submit.click()
    await reopenSession()
    assert.equal(await currentAgent.innerText(), 'Pi')
    assert.equal(await form.locator('.switches .active').innerText(), '原生终端')
    assert.equal(await summary.count(), 0)
    await page.evaluate(() => quickCreate('other', '/other'))
    assert.equal((await lastCreation()).mode, 'terminal')
    const createdCount = await count('session.create')
    await page.evaluate(async () => {
      state.accountId = 'second'
      await quickCreate('other', '/other')
      state.accountId = 'first'
      await quickCreate('local', '/other')
      machines.other.projects[0].trusted = false
      await quickCreate('other', '/other')
      machines.other.projects[0].trusted = true
      machines.other.agents.find(a => a.id === 'pi').capabilities = ['chat']
      await quickCreate('other', '/other')
    })
    assert.equal(await count('session.create'), createdCount)
    assert.equal(await count('project.trust'), 0)
    assert.equal(await page.evaluate(() => view.dialog), 'create')
    await reopenSession()
    assert.equal(await form.locator('.switches .active').innerText(), '聊天')
    await page.evaluate(() => { machines.other.agents.find(a => a.id === 'pi').available = false })
    await reopenSession()
    assert.equal(await currentAgent.innerText(), 'Codex')
    assert.equal(await summary.innerText(), '模型与权限 · 沿用本机设置')
    assert.equal(await count('agent.configure'), 0)
    await workspace(page)
    assert.deepEqual(errors, [])
    console.log('已验证弹窗队列与多行输入、焦点循环、通知计时、历史分批渲染、工具偏好、快捷键、智能体预选、会话配置恢复、取消与失败保护、账号及主机和项目隔离、终端模式与不可用回退、终端辅助键、Diff、搜索、命令面板、标签与缩放菜单')
  } finally { await browser.close() }
}

run().catch(error => { console.error(error); process.exitCode = 1 })
