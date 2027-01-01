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
  import GeneralSettings from './components/GeneralSettings.vue'
  import NewSession from './components/NewSession.vue'
  import ToolSettings from './components/ToolSettings.vue'
  import TerminalView from './components/TerminalView.vue'
  import WorkspaceEditor from './workspace/WorkspaceEditor.vue'
  import GitPanel from './workspace/GitPanel.vue'
  import { openDocument, view } from './bench'
  import { machines } from './catalog'
  import { prefs, resetPreferences, importPreferences } from './preferences'
  const section = ref('terminal')
  const showGit = ref(true)
  Object.assign(window, { prefs, resetPreferences, importPreferences, section, showGit, calls: [], copied: [] })
  Object.defineProperty(navigator, 'clipboard', { value: { writeText: text => window.copied.push(text) } })
  const codex = { id: 'codex', name: 'Codex', available: true, capabilities: ['chat'] }
  const claude = { id: 'claude', name: 'Claude Code', available: true, capabilities: ['chat'] }
  const pi = { id: 'pi', name: 'Pi', available: true, capabilities: ['chat', 'terminal'] }
  machines.local = { sessions: [], agents: [codex], projects: [{ path: '/test', trusted: true }] }
  machines.other = { sessions: [], removedIds: new Set(), agents: [codex, claude, pi],
    projects: [{ name: 'Other project', path: '/other', trusted: true }] }
  const doc = { name: 'example.txt', file: 'example.txt', path: '/test/example.txt', project: '/test' }
  view.hostId = 'local'
  openDocument({ ...doc, kind: 'file' })
  openDocument({ ...doc, kind: 'diff', staged: false })
  window.diffLine = 'new'
  const session = { id: 'one', epoch: 1, controller: 'browser', status: 'idle' }
  createApp({ render: () => [
    h('aside', section.value === 'session' ? h(NewSession) :
      h(['general', 'shortcuts'].includes(section.value) ? GeneralSettings : ToolSettings, { section: section.value })),
    h(TerminalView, { hostId: 'local', session, content: 'terminal', reset: 0, offset: 0, active: true, loaded: true }),
    ...view.tabs.filter(tab => tab.doc).map(tab => h(WorkspaceEditor, { key: tab.key, hostId: tab.hostId, doc: tab.doc })),
    h(KeepAlive, () => showGit.value ? h(GitPanel, { hostId: 'local', path: '/test', onOpen: openDocument }) : null),
  ] }).mount('#app')
`
const bridge = `
  export const state = { peer: 'browser', connected: true, hosts: [
    { id: 'local', name: 'Local', ready: true }, { id: 'other', name: 'Other', ready: true },
  ] }
  export function cache() {} export function cached() {} export function onEvent() {} export function updatePreferences() {}
  export async function rpc(host, method, args) {
    window.calls.push([method, args])
    if (method === 'agent.models') {
      if (args.agent !== 'pi') return { models: [] }
      return {
        defaultModel: 'local/standard', defaultEffort: 'low',
        models: [{ model: 'local/standard', efforts: ['off', 'low', 'high'] },
          { model: 'local/fast', efforts: [] }, { model: 'other/large', efforts: null }],
      }
    }
    if (method === 'session.create') return { ...args, id: 'created', status: 'idle', approvals: [] }
    if (method === 'fs.read') return { version: '1', size: 3, data: btoa('abc') }
    if (method === 'git.status') {
      const branch = window.branch || 'main'
      await window.holdStatus
      return { repo: true, branch, files: [{ file: 'example.txt', index: 'M', work: 'M' }] }
    }
    if (method === 'git.diff') {
      const line = window.diffLine
      await window.holdDiff
      return { text: '--- a/file\\n+++ b/file\\n@@ -1,2 +1,2 @@\\n same\\n-old\\n\\\\ No newline at end of file\\n+' + line }
    }
  }
`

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
    page.once('dialog', dialog => { prompt = dialog.message(); return dialog.dismiss() })
    await paste()
    assert.match(prompt, /换行/)
    assert.equal(await count('terminal.input'), 0)
    page.once('dialog', dialog => dialog.accept())
    await paste()
    assert.equal(await count('terminal.input'), 1)
    await reset()
    assert.equal(await scrollback.inputValue(), '6000')
    await paste()
    assert.equal(await count('terminal.input'), 2)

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
    const diff = page.locator('.diff.wrapped .split')
    const before = await diff.locator('.removed').boundingBox()
    const after = await diff.locator('.added').boundingBox()
    assert(before.x < after.x && before.y === after.y)
    assert.match(await diff.locator('.removed').textContent(), /No newline at end of file/)
    page.once('dialog', dialog => { prompt = dialog.message(); return dialog.dismiss() })
    await page.getByLabel('暂存 example.txt', { exact: true }).click()
    assert.match(prompt, /暂存以下 1 项/)
    assert.equal(await count('git.stage'), 0)
    page.once('dialog', dialog => { prompt = dialog.message(); return dialog.dismiss() })
    await page.getByLabel('取消暂存全部').click()
    assert.match(prompt, /取消暂存以下 1 项/)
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
    assert.equal(await diff.locator('.added').textContent(), '+updated')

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
    page.once('dialog', dialog => dialog.accept())
    await page.getByLabel('暂存 example.txt', { exact: true }).click()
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
    assert.equal(await count('agent.configure'), 0)
    assert.deepEqual(errors, [])
    console.log('已验证终端、编辑器、Git 和快捷键偏好与分类恢复，跨主机智能体预选及 Pi 权限提示、模型和强度切换')
  } finally { await browser.close() }
}

run().catch(error => { console.error(error); process.exitCode = 1 })
