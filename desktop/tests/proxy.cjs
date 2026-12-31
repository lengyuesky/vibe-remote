// cargo build --locked -p vibe-client && node --test desktop/tests/proxy.cjs
// 可用 VIBE_CLIENT_BIN 指定接入端，VIBE_DESKTOP_APP 额外验证打包后的窗口。
// 需要 openssl，测试证书只传给临时子进程。
const assert = require('node:assert/strict')
const { test } = require('node:test')
const { once } = require('node:events')
const { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { join, resolve } = require('node:path')
const { createHash, randomBytes } = require('node:crypto')
const { createServer: httpServer } = require('node:http')
const { createServer: httpsServer } = require('node:https')
const { connect } = require('node:net')
const { execFileSync, spawn } = require('node:child_process')

const local = '127.0.0.1'
const origin = 'https://vibe.test:9443'
const binary = resolve(process.env.VIBE_CLIENT_BIN || join(__dirname, '../../target/debug',
  process.platform === 'win32' ? 'vibe-client.exe' : 'vibe-client'))

function certificates(dir) {
  const run = (...args) => execFileSync('openssl', args, { cwd: dir, stdio: 'ignore', timeout: 15000 })
  writeFileSync(join(dir, 'test.cnf'), `[req]
distinguished_name=dn
[dn]
[ca]
basicConstraints=critical,CA:TRUE
keyUsage=critical,keyCertSign
[server]
basicConstraints=critical,CA:FALSE
extendedKeyUsage=serverAuth
subjectAltName=DNS:vibe.test
`)
  const req = ['req', '-new', '-newkey', 'rsa:2048', '-nodes', '-config', 'test.cnf']
  run(...req, '-x509', '-days', '1', '-extensions', 'ca', '-subj', '/CN=Vibe Test CA',
    '-keyout', 'ca.key', '-out', 'ca.pem')
  run(...req, '-subj', '/CN=vibe.test', '-keyout', 'server.key', '-out', 'server.csr')
  run('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-set_serial', '2',
    '-days', '1', '-extfile', 'test.cnf', '-extensions', 'server', '-out', 'server.pem')
  return { key: readFileSync(join(dir, 'server.key')), cert: readFileSync(join(dir, 'server.pem')) }
}

async function expectPhase(client, phase) {
  const signal = AbortSignal.timeout(10000)
  while (client.state.phase !== phase) {
    assert(!client.state.error, '接入端意外返回错误')
    await once(client, 'change', { signal })
  }
}

test('桌面端配对、WebSocket 和已有绑定均走同一 HTTPS 代理，且仍校验证书', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'vibe-proxy-'))
  const owner = { browser: 'test', key: 'test-key', signer: 'test-signer', signature: '', expires: 0 }
  const verify = createHash('sha256').update(owner.key + '.' + owner.signer).digest('hex')
    .slice(0, 16).toUpperCase().match(/.{4}/g).join('-')
  const token = randomBytes(32).toString('hex')
  const sockets = new Set()
  let tunnels = 0, enrollments = 0, upgrades = 0
  let client, site, proxy, active, trusted = false
  t.after(async () => {
    await client?.stop()
    proxy?.close()
    site?.close()
    for (const socket of sockets) socket.destroy()
    rmSync(dir, { recursive: true, force: true, maxRetries: 5 })
  })

  site = httpsServer(certificates(dir), (req, res) => {
    assert.equal(req.method, 'POST')
    assert.equal(req.url, '/api/enroll')
    enrollments++
    req.resume()
    res.writeHead(200, { 'Content-Type': 'application/json' })
    res.end(JSON.stringify({ id: 'test-host', token, owner }))
  })
  site.on('upgrade', (req, socket) => {
    const url = new URL(req.url, origin)
    assert.equal(url.pathname, '/ws')
    assert(req.headers.authorization === 'Bearer ' + token)
    active = socket
    socket.on('error', () => socket.destroy())
    upgrades++
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] +
      '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64')
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n' +
      'Sec-WebSocket-Accept: ' + accept + '\r\n\r\n')
    const frame = Buffer.from(JSON.stringify({ type: 'welcome', peer: 'test', protocol: Number(url.searchParams.get('max')) }))
    socket.write(Buffer.concat([Buffer.of(0x81, frame.length), frame]))
  })
  await once(site.listen(0, local), 'listening')

  proxy = httpServer()
  proxy.on('connect', (req, socket, head) => {
    assert.equal(req.url, 'vibe.test:9443')
    assert(!req.headers.authorization)
    tunnels++
    // 代理仅向本次测试的回环端口转发，不解析外部域名。
    const upstream = connect(site.address().port, local, () => {
      socket.write('HTTP/1.1 200 Connection Established\r\n\r\n')
      upstream.write(head)
      socket.pipe(upstream).pipe(socket)
    })
    for (const sock of [socket, upstream]) {
      sockets.add(sock)
      sock.on('error', () => sock.destroy())
      sock.on('close', () => sockets.delete(sock))
    }
  })
  await once(proxy.listen(0, local), 'listening')

  t.mock.method(require('node:child_process'), 'spawn', (file, args, options) => {
    const env = { HOME: dir, USERPROFILE: dir, VIBE_DATA_DIR: join(dir, 'client'), PATH: options.env.PATH }
    if (process.env.SystemRoot) env.SystemRoot = process.env.SystemRoot
    if (trusted) env.SSL_CERT_FILE = join(dir, 'ca.pem')
    return spawn(file, args, { ...options, cwd: dir, env })
  })
  const { Client } = require('../client.cjs')
  client = new Client(binary, async url => {
    assert.equal(new URL(url).origin, origin)
    return 'PROXY ' + local + ':' + proxy.address().port
  })
  const pair = { action: 'connect', url: origin, code: 'ABC12-DEF34', verify, name: 'test', roots: [dir], shell: false }
  await client.request(pair)
  await expectPhase(client, 'unpaired')
  assert.equal(tunnels, 1)
  assert.match(client.state.error, /代理|证书/)
  assert.equal(enrollments, 0)
  assert(!existsSync(join(dir, 'client/client.json')))

  trusted = true
  await client.request(pair)
  await expectPhase(client, 'online')
  assert.equal(tunnels, 3)
  assert.equal(upgrades, 1)
  active.destroy()
  await expectPhase(client, 'retrying')
  await expectPhase(client, 'online')
  assert.equal(tunnels, 4)
  assert.equal(upgrades, 2)
  await client.stop()

  trusted = false
  await client.request({ action: 'run' })
  await expectPhase(client, 'retrying')
  assert.equal(tunnels, 5)
  assert.equal(upgrades, 2)
  await client.stop()

  trusted = true
  await client.request({ action: 'run' })
  await expectPhase(client, 'online')
  assert.equal(tunnels, 6)
  assert.equal(enrollments, 1)
  assert.equal(upgrades, 3)
  assert(!JSON.stringify(client.state).includes(token))
  assert(!JSON.stringify(client.state).includes(pair.code))
  await client.stop()

  if (process.env.VIBE_DESKTOP_APP) {
    // 使用全新目录和 Electron 自身的代理选择，验证真实的主进程和内置接入端。
    t.mock.restoreAll()
    const { _electron } = require('playwright-core')
    const app = await _electron.launch({
      executablePath: process.env.VIBE_DESKTOP_APP,
      args: ['--user-data-dir=' + join(dir, 'profile'), '--disable-background-networking'],
      cwd: dir,
      env: {
        HOME: dir, USERPROFILE: dir, VIBE_DATA_DIR: join(dir, 'gui'), PATH: process.env.PATH,
        SSL_CERT_FILE: join(dir, 'ca.pem'), ...(process.env.SystemRoot && { SystemRoot: process.env.SystemRoot }),
        ...(process.env.DISPLAY && { DISPLAY: process.env.DISPLAY }),
        ...(process.env.XAUTHORITY && { XAUTHORITY: process.env.XAUTHORITY }),
      }
    })
    try {
      const page = await app.firstWindow()
      page.setDefaultTimeout(10000)
      const ui = name => page.getByTestId(name)
      const phase = name => page.locator('[data-phase="' + name + '"]').waitFor()
      await phase('unpaired')
      await app.evaluate(async ({ dialog, session }, { dir, port }) => {
        dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [dir] })
        await session.defaultSession.setProxy({ mode: 'fixed_servers', proxyRules: '127.0.0.1:' + port })
      }, { dir, port: proxy.address().port })
      await ui('pair-command').fill(`vibe-client connect ${origin} --code ${pair.code} --verify ${verify}`)
      await ui('add-root').click()
      await ui('pair-submit').click()
      await phase('online')
      await ui('stop').click()
      await phase('idle')
      await ui('start').click()
      await phase('online')
      assert.equal(tunnels, 9)
      assert.equal(enrollments, 2)
      assert.equal(upgrades, 5)
    } finally {
      await app.close()
    }
  }
})
