// --touch 使用独立临时站点、真实触摸事件和 Codex 协议夹具。桌面浏览器本身没有 iOS 软键盘。
const assert = require('node:assert/strict')

async function viewport(page, height, top = 0) {
  await page.evaluate(async ({ height, top }) => {
    const v = window.visualViewport
    if (height) {
      Object.defineProperty(v, 'height', { configurable: true, value: height })
      Object.defineProperty(v, 'offsetTop', { configurable: true, value: top })
    } else {
      delete v.height
      delete v.offsetTop
    }
    v.dispatchEvent(new Event('resize'))
    v.dispatchEvent(new Event('scroll'))
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  }, { height, top })
}

async function visible(node) {
  await node.waitFor()
  assert(await node.evaluate(el => {
    const { top, left, right, bottom } = el.getBoundingClientRect()
    const v = window.visualViewport
    const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2)
    return top >= v.offsetTop - 1 && bottom <= v.offsetTop + v.height + 1 &&
      left >= -1 && right <= v.width + 1 && el.contains(hit)
  }))
}

async function terminal(page, step) {
  step('宽屏触控终端不自动聚焦，可显式打开键盘并点按辅助键')
  const keys = page.locator('.terminal-keys')
  const field = page.locator('.xterm-helper-textarea')
  const keyboard = keys.getByLabel('终端键盘')
  await keyboard.waitFor()
  await page.locator('.session-panel [aria-label="重新同步"]:enabled').waitFor()
  await page.waitForFunction(() => !!document.querySelector('.xterm-rows')?.textContent.trim())
  assert(!await field.evaluate(el => el === document.activeElement))
  await page.setViewportSize({ width: 844, height: 390 })
  await keyboard.tap()
  assert(await field.evaluate(el => el === document.activeElement))
  await viewport(page, 168, 58)
  await page.locator('html[data-keyboard]').waitFor()
  await visible(keyboard)
  assert((await page.locator('.terminal-container').boundingBox()).height >= 48)
  // WebKit 吞掉 click 时焦点也会保留。用临时 Shell 读取实际字节，避免把命令回显当成结果。
  const output = text => page.waitForFunction(t => document.querySelector('.xterm-rows')?.textContent.includes(t), text)
  if (process.platform !== 'win32') {
    await field.pressSequentially(String.raw`echo key-'ready'; read -r key; [ "$key" = "$(printf '\033[D')" ] && echo key-'ok'`, { delay: 10 })
    await field.press('Enter')
    await output('key-ready')
  }
  await keys.getByText('←', { exact: true }).tap()
  assert(await field.evaluate(el => el === document.activeElement))
  if (process.platform !== 'win32') {
    await field.press('Enter')
    await output('key-ok')
  }
  await keyboard.tap()
  assert(!await field.evaluate(el => el === document.activeElement))
  await viewport(page)
  await page.setViewportSize({ width: 1024, height: 768 })
}

async function workbench(page, step) {
  const tabs = page.locator('.center > .tabs')
  const pane = page.locator('.pane.focused')
  const field = pane.getByLabel('消息', { exact: true })
  const send = pane.getByLabel('发送', { exact: true })
  step('触控标签菜单、重排、列表切换和分屏')
  await page.setViewportSize({ width: 768, height: 1024 })
  await tabs.getByLabel('标签操作 · 原会话', { exact: true }).tap()
  await page.getByRole('button', { name: '向右移' }).tap()
  assert.equal(await tabs.locator('.target').first().innerText(), '副本 · 原会话')
  await tabs.getByLabel('全部标签').tap()
  await page.getByRole('dialog').getByText('原会话', { exact: true }).tap()
  await tabs.getByLabel('标签操作 · 副本 · 原会话').tap()
  await page.getByRole('button', { name: '分屏打开' }).tap()
  await page.locator('.panels.split').waitFor()
  assert.equal(await page.locator('.pane:visible').count(), 2)
  for (const button of await page.locator('.pane:visible .send').all()) await visible(button)
  await page.getByLabel('切换左栏').tap()
  await page.locator('.left.overlay').getByTitle('原会话', { exact: true }).tap()
  await page.locator('.left.overlay').waitFor({ state: 'hidden' })
  await tabs.getByTitle('切换分屏方向').tap()
  await page.locator('.panels.split.vertical').waitFor()

  step('横屏高度不足时保留当前会话，转回竖屏后恢复上下分屏')
  await page.setViewportSize({ width: 844, height: 320 })
  await page.locator('.panels.split').waitFor({ state: 'hidden' })
  assert.equal(await page.locator('.pane:visible').count(), 1)
  assert((await pane.locator('.messages').boundingBox()).height >= 44)
  await visible(send)
  await page.setViewportSize({ width: 768, height: 1024 })
  await page.locator('.panels.split.vertical').waitFor()

  step('输入法选词、软键盘换行与恢复上下分屏')
  await field.tap()
  await viewport(page, 512, 96)
  await page.locator('html[data-keyboard]').waitFor()
  assert.equal(await page.locator('.pane:visible').count(), 1)
  assert(await field.evaluate(el => parseFloat(getComputedStyle(el).fontSize) >= 16))
  await field.fill('第一行')
  await field.dispatchEvent('keydown', { key: 'Enter', code: 'Enter', isComposing: true })
  await field.press('Enter')
  assert.equal(await field.inputValue(), '第一行\n')
  await visible(send)
  await viewport(page)
  await page.locator('.panels.split.vertical').waitFor()
  await tabs.getByTitle('结束分屏').tap()

  step('横竖屏切换保留草稿，短视口内仍可输入、发送和查看回复')
  await page.setViewportSize({ width: 390, height: 844 })
  await page.locator('.mobile-title').filter({ hasText: '原会话' }).waitFor()
  assert.equal(await field.inputValue(), '第一行\n')
  await page.setViewportSize({ width: 844, height: 390 })
  await field.tap()
  await viewport(page, 162, 54)
  await field.fill('多行草稿\n'.repeat(15))
  await visible(field)
  await visible(send)
  step('横屏软键盘弹出时点选和移除项目文件')
  await viewport(page, 138, 54)
  await field.fill('@before')
  const suggestion = pane.locator('.suggestions button').filter({ hasText: 'before.txt' })
  await visible(suggestion)
  await suggestion.tap()
  const attachment = pane.locator('.attachments .chip').filter({ hasText: 'before.txt' })
  await visible(attachment)
  await visible(field)
  await visible(send)
  await attachment.tap()
  await attachment.waitFor({ state: 'hidden' })
  assert(await field.evaluate(el => el === document.activeElement))
  await field.fill('触控续聊')
  await send.tap()
  await viewport(page)
  await pane.getByText('原文回复 触控续聊', { exact: true }).waitFor()

  step('横屏会话菜单可滚动到底，文件菜单和编辑器可点按')
  await pane.getByLabel('会话操作').tap()
  const menu = pane.locator('.more .menu')
  await menu.waitFor()
  await menu.evaluate(el => { el.scrollTop = el.scrollHeight })
  await visible(menu.locator('button').last())
  await pane.getByLabel('会话操作').tap()
  await page.getByLabel('切换右栏').tap()
  const file = page.getByLabel('before.txt 更多操作')
  await file.tap()
  await visible(page.locator('.backdrop.veil .menu'))
  await page.keyboard.press('Escape')
  await page.locator('.workspace .entry').filter({ hasText: 'before.txt' }).tap()
  const editor = pane.locator('.cm-content')
  await editor.waitFor()
  assert(await editor.evaluate(el => parseFloat(getComputedStyle(el).fontSize) >= 16))
}

module.exports = { terminal, workbench }
