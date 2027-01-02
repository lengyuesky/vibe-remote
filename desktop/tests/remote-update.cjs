// macOS 图形桌面：node desktop/tests/e2e.cjs --remote-update 或 --auto-update
// 仅在测试目录编译两个版本，不给正式应用增加可配置的下载源或跳过校验的开关。
const assert = require('node:assert/strict')
const { execFileSync, spawn } = require('node:child_process')
const { createHash } = require('node:crypto')
const { once } = require('node:events')
const { chmodSync, cpSync, mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } = require('node:fs')
const { createServer } = require('node:https')
const { join, resolve } = require('node:path')
const certificates = require('./certificates.cjs')
const { onceOnly } = require('./pipe.cjs')

const root = resolve(__dirname, '../..')
const current = require('../package.json').version
const next = '12345.0.0'
const app = 'Vibe Remote.app'
const executable = join(app, 'Contents/MacOS/Vibe Remote')
const archive = version => `vibe-desktop-v${version}-macos-${process.arch}.zip`
const sha = bytes => createHash('sha256').update(bytes).digest('hex')
const read = path => readFileSync(path, 'utf8')

function fixtures(dir, env, origin, install) {
  const src = join(dir, 'source')
  const build = join(dir, 'build')
  const out = join(dir, 'packages')
  for (const file of ['Cargo.toml', 'Cargo.lock', 'crates', 'desktop/dist', 'desktop/package.json',
    'desktop/package.mjs', 'web/public/icon-512.png']) {
    cpSync(join(root, file), join(src, file), { recursive: true })
  }
  const updates = join(src, 'crates/vibe-client/src/gui/updates.rs')
  const source = read(updates)
  const local = source.replace('const API: &str = "https://api.github.com";', `const API: &str = "${origin}";`)
    .replace('const DOWNLOAD: &str = "https://github.com";', `const DOWNLOAD: &str = "${origin}";`)
  assert.equal(local.split(origin).length, 3, '两个下载地址均应固定到本次回环端口')
  writeFileSync(updates, local)

  function buildApp(version) {
    execFileSync('cargo', ['build', '--locked', '--offline', '--quiet', '--target-dir', build,
      '-p', 'vibe-client', '--features', 'gui'], {
      cwd: src, env: { ...process.env, CARGO_PROFILE_DEV_DEBUG: '0' }, stdio: ['ignore', 'ignore', 'inherit'],
    })
    execFileSync(process.execPath, [join(src, 'desktop/package.mjs'), join(build, 'debug')], {
      cwd: src, env: { ...env, VIBE_DESKTOP_OUT: out }, stdio: 'pipe',
    })
    return join(out, archive(version))
  }

  // 只在旧版 WebView 首次加载时按一次「开始连接」。不预设重启标记，新版必须自行恢复连接。
  const html = join(src, 'desktop/dist/index.html')
  const original = read(html)
  const click = join(src, 'desktop/dist/start-test.js')
  writeFileSync(click, `const timer = setInterval(() => {
    const start = document.querySelector('[data-testid=start]:enabled')
    if (start) { clearInterval(timer); start.click() }
  }, 100)`)
  writeFileSync(html, original.replace('</body>', '<script src="./start-test.js"></script></body>'))
  mkdirSync(install)
  execFileSync('/usr/bin/tar', ['-xf', buildApp(current), app], { cwd: install, env })
  writeFileSync(html, original)
  unlinkSync(click)
  const manifest = join(src, 'desktop/package.json')
  writeFileSync(manifest, JSON.stringify({ ...JSON.parse(read(manifest)), version: next }))
  for (const file of ['Cargo.toml', 'Cargo.lock']) {
    const path = join(src, file)
    const text = read(path)
    const version = `version = "${current}"`
    const updated = file === 'Cargo.toml' ? text.replace(version, `version = "${next}"`)
      : text.replace(/(name = "vibe-[^"]+"\n)version = "[^"]+"/g, `$1version = "${next}"`)
    writeFileSync(path, updated)
  }
  return readFileSync(buildApp(next))
}

// 先让两个独立聊天进程进入空闲、运行中两种状态，再返回自动检查结果。
async function startChats(web) {
  const start = web.locator('.start-view')
  await start.getByRole('button', { name: '添加项目' }).click()
  await web.getByText('此处没有子目录').waitFor()
  await web.getByRole('dialog').getByRole('button', { name: '添加项目' }).click()
  await start.getByRole('button', { name: '新建会话' }).click()
  const form = web.locator('#create-session')
  await form.locator('.agent').filter({ hasText: 'Codex' }).click()
  await form.locator('input[type=checkbox]').check()
  await web.getByRole('button', { name: '创建会话', exact: true }).click()
  const pane = web.locator('.pane.focused')
  async function send(text) {
    await pane.getByLabel('消息', { exact: true }).fill(text)
    await pane.getByLabel('发送', { exact: true }).click()
  }
  await send('空闲更新测试')
  await pane.getByText('原文回复 空闲更新测试', { exact: true }).waitFor()
  await pane.locator('.session-status.idle').waitFor()
  await pane.getByRole('button', { name: '在当前项目新建会话', exact: true }).click()
  await pane.getByText('对话 0/0 轮 · 助手 0', { exact: true }).waitFor()
  await send('等待更新测试')
  await pane.locator('.session-status.running').waitFor()
  await web.getByLabel('收件箱', { exact: true }).click()
  const inbox = web.getByRole('dialog', { name: '任务收件箱' })
  await inbox.getByRole('button', { name: '一键释放空闲进程（1）' }).waitFor()
  return inbox
}

module.exports = async function remoteUpdate({ dir, env, web, host, hostState, automatic, losses, waitFor, step }) {
  step('创建 macOS 隔离更新源，需普通用户、图形桌面、OpenSSL 和已缓存的 Rust 依赖')
  assert(process.platform === 'darwin' && process.getuid() !== 0)
  assert.equal(host.version, current)
  const install = join(dir, 'Applications')
  const binary = join(install, executable)
  const clientDir = join(dir, 'client')
  const auto = join(clientDir, 'desktop/auto-update.json')
  mkdirSync(join(clientDir, 'desktop'), { recursive: true })
  writeFileSync(auto, String(automatic))
  if (automatic) require('./copy.cjs').install(env)
  const site = createServer(certificates(dir))
  let desktop
  try {
    await once(site.listen(0, '127.0.0.1'), 'listening')
    step('离线编译、签名并自检两个临时桌面应用')
    const bytes = fixtures(dir, env, `https://127.0.0.1:${site.address().port}`, install)
    const name = archive(next)
    const hash = sha(bytes)
    const sums = `${hash}  ${name}\n`
    const meta = JSON.stringify({ tag_name: `v${next}`, draft: false, prerelease: false, assets: [
      { name, digest: 'sha256:' + hash }, { name: 'SHA256SUMS', digest: 'sha256:' + sha(sums) },
    ] })
    const repo = '/lengyuesky/vibe-remote/releases'
    const download = `${repo}/download/v${next}`
    let checks = 0, lists = 0, pending, firstCheck, published = meta
    site.on('request', (req, res) => {
      if (req.url === `/repos${repo}/latest`) {
        checks++
        if (automatic && checks === 1) firstCheck = res
        else res.end(published)
      }
      else if (req.url === `${download}/SHA256SUMS`) { lists++; res.end(sums) }
      else if (req.url === `${download}/${name}` && !pending) pending = res
      else res.writeHead(404).end()
    })

    step('原生旧版从临时绑定上线，进入工作台主机管理')
    const before = await onceOnly(dir, env, { action: 'status' })
    desktop = spawn(binary, [], { cwd: dir, detached: true, stdio: 'ignore',
      env: { ...env, SSL_CERT_FILE: join(dir, 'ca.pem'), VIBE_DATA_DIR: clientDir } })
    await once(desktop, 'spawn')
    await hostState(true, host)
    if (automatic) {
      const previous = losses()
      step('启动时自动检查，准备一个空闲聊天和一个运行中的聊天')
      const inbox = await startChats(web)
      await waitFor(() => firstCheck)
      firstCheck.end(meta)
      await waitFor(() => pending)
      assert.equal(checks, 2)
      assert.equal(lists, 1)
      step('校验完成后只回收空闲进程，保持运行中的任务和原连接')
      pending.end(bytes)
      await inbox.getByText('1 个任务运行中。').waitFor()
      assert(await inbox.getByRole('button', { name: '一键释放空闲进程（0）' }).isDisabled())
      assert.equal(losses(), previous)
      assert.equal(desktop.exitCode, null)
      step('管理员检查等待原因不会重置自动更新，也不会再次下载')
      await web.keyboard.press('Escape')
      await inbox.waitFor({ state: 'hidden' })
      await web.getByRole('button', { name: '偏好设置', exact: true }).click()
      const settings = web.getByRole('dialog', { name: '偏好设置' })
      await settings.getByRole('button', { name: '主机管理', exact: true }).click()
      await settings.locator('.update').getByRole('button', { name: '检查更新' }).click()
      await settings.getByText(/客户端等待更新：1 个任务运行中/).waitFor()
      assert.equal(checks, 2)
      assert.equal(lists, 1)
      await web.keyboard.press('Escape')
      await settings.waitFor({ state: 'hidden' })
      step('最后一轮任务完成后无须手动安装，自动替换程序并重连')
      writeFileSync(join(env.HOME, 'finish-update-task'), '')
      await waitFor(() => desktop.exitCode !== null)
      assert.equal(desktop.exitCode, 0)
      assert.equal((await hostState(true, host)).version, next)
      const after = await onceOnly(dir, env, { action: 'status' })
      assert(after.busy && !before.busy)
      assert.deepEqual(after.config, before.config)
      await web.getByText('端到端加密', { exact: true }).waitFor()
      await web.locator('.pane.focused').getByText('原文回复 等待更新测试', { exact: true }).waitFor()
      await web.locator('.pane.focused').getByText('对话 1/2 轮 · 助手 1', { exact: true }).waitFor()
      assert.equal(read(auto), 'true')
      console.log('自动更新通过：空闲进程释放、运行中任务完成、旧版退出、新版恢复绑定并保留回复和轮数')
      return
    }
    await web.getByRole('button', { name: '偏好设置', exact: true }).click()
    const dialog = web.getByRole('dialog', { name: '偏好设置' })
    await dialog.getByRole('button', { name: '主机管理', exact: true }).click()
    const panel = dialog.locator('.update')
    const check = panel.getByRole('button', { name: '检查更新' })
    const screenshot = async name => {
      const dest = process.env.VIBE_DESKTOP_TEST_SCREENSHOTS
      if (dest) writeFileSync(join(dest, name + '.png'), await panel.screenshot(), { flag: 'wx' })
    }
    async function online(version) {
      assert.equal((await hostState(true, host)).version, version)
      await dialog.getByText(`接入端 ${version}`, { exact: true }).waitFor()
      await panel.getByText(`客户端更新 ${version}`, { exact: true }).waitFor()
      assert.equal(execFileSync(binary, ['--version'], { env, encoding: 'utf8' }).trim(), `vibe-desktop ${version}`)
      assert.equal(read(auto), 'false')
    }
    await online(current)
    assert.equal(checks, 0)

    // 暂停响应正文，确定「已接受」只代表受理，下载期间仍是原主机在线。
    async function accept(changeRelease = false) {
      const start = { checks, lists, losses: losses() }
      await check.click()
      await panel.getByText(`发现新版本 ${next}`, { exact: true }).waitFor()
      assert.equal(checks, start.checks + 1)
      if (!start.checks) await screenshot('available')
      // 检查到确认之间，同一版本的附件被替换。复核摘要时必须在下载前停止。
      if (changeRelease) published = meta.replace(hash, sha('changed'))
      await panel.getByRole('button', { name: '安装并重启' }).click()
      const confirmation = web.getByRole('dialog', { name: '安装更新' })
      await confirmation.getByText(`确认安装 ${next} 并重启这台主机的客户端？`).waitFor()
      await confirmation.getByRole('button', { name: '安装并重启' }).click()
      const receipt = web.getByRole('status').filter({ hasText: '客户端已接受更新请求' })
      await receipt.getByRole('button', { name: '关闭通知' }).click()
      if (changeRelease) {
        await waitFor(() => checks > start.checks + 1 && readdirSync(install).length === 1)
        published = meta
        assert.equal(lists, start.lists)
      } else {
        await waitFor(() => pending)
        assert.equal(lists, start.lists + 1)
      }
      assert.equal(checks, start.checks + 2)
      await online(current)
      assert.equal(losses(), start.losses)
      const response = pending
      pending = undefined
      return response
    }

    step('管理员确认前同版本附件摘要变化，客户端拒绝下载')
    const initial = losses()
    await accept(true)
    console.log('发布摘要变化，未下载附件，原连接保持在线')

    step('模拟损坏的下载包，校验失败后原连接不中断，可重新发起更新')
    const broken = await accept()
    broken.end('broken')
    await waitFor(() => readdirSync(install).length === 1)
    await online(current)
    assert.equal(losses(), initial)
    console.log('损坏包被拒绝，旧版保持在线')

    step('准备完成后安装目录只读，原程序恢复连接并允许重试')
    const blocked = await accept()
    chmodSync(install, 0o500)
    try {
      blocked.end(bytes)
      await waitFor(() => losses() > initial)
      await online(current)
      assert.equal(desktop.exitCode, null)
    } finally { chmodSync(install, 0o700) }
    console.log('替换失败，旧版自动恢复原绑定')

    step('管理员重试，等待旧接入端离线、旧应用自行退出及新版恢复原身份')
    const previous = losses()
    const valid = await accept()
    valid.end(bytes)
    await waitFor(() => losses() > previous)
    await waitFor(() => desktop.exitCode !== null || desktop.signalCode !== null)
    assert.equal(desktop.exitCode, 0)
    await online(next)
    const after = await onceOnly(dir, env, { action: 'status' })
    assert(after.busy && !before.busy)
    assert.deepEqual(after.config, before.config)
    step('重启后工作台通过新加密连接检查更新')
    await check.click()
    await panel.getByText('当前已是最新版本', { exact: true }).waitFor()
    await screenshot('installed')
    console.log(`远程更新 ${current} → ${next} 通过：旧进程正常退出，原绑定和授权不变，服务端、工作台和已安装程序版本一致`)
  } finally {
    // 整次重启均在本测试的独立进程组内，新版已不是 Node 的直接子进程。
    if (desktop?.pid) {
      try { process.kill(-desktop.pid, 'SIGTERM') } catch (err) { if (err.code !== 'ESRCH') throw err }
    }
    site.closeAllConnections()
    site.close()
    if (desktop?.pid) await hostState(false, host)
  }
}
