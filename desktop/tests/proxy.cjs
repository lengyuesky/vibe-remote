// cargo build --locked -p vibe-client && node --test desktop/tests/proxy.cjs
// 可用 VIBE_CLIENT_BIN 指定接入端，也可用 VIBE_DESKTOP_APP 测试打包后的内置接入端。
// 需要 openssl，测试证书只传给临时子进程。
const assert = require('node:assert/strict')
const { test } = require('node:test')
const { once } = require('node:events')
const { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { join } = require('node:path')
const { createHash, generateKeyPairSync, randomBytes, sign } = require('node:crypto')
const { createServer: httpServer } = require('node:http')
const { createServer: httpsServer } = require('node:https')
const { connect } = require('node:net')
const { execFileSync } = require('node:child_process')

const local = '127.0.0.1'
const origin = 'https://vibe.test:9443'
const { start, onceOnly } = require('./pipe.cjs')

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

test('桌面端配对、WebSocket 和已有绑定均走同一 HTTPS 代理，且仍校验证书', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'vibe-proxy-'))
  const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' })
  const { x, y } = publicKey.export({ format: 'jwk' })
  const authority = Buffer.concat([Buffer.of(4), Buffer.from(x, 'base64url'), Buffer.from(y, 'base64url')]).toString('base64url')
  const verify = createHash('sha256').update(authority).digest('hex')
    .slice(0, 16).toUpperCase().match(/.{4}/g).join('-')
  const token = randomBytes(32).toString('hex')
  const sockets = new Set()
  let tunnels = 0, enrollments = 0, upgrades = 0
  let client, site, proxy, active, hostKey
  t.after(async () => {
    await client?.stop().catch(() => {})
    proxy?.close()
    site?.close()
    for (const socket of sockets) socket.destroy()
    rmSync(dir, { recursive: true, force: true, maxRetries: 5 })
  })

  site = httpsServer(certificates(dir), (req, res) => {
    assert.equal(req.method, 'POST')
    assert.equal(req.url, '/api/enroll')
    enrollments++
    let body = ''
    req.on('data', chunk => { body += chunk })
    req.on('end', () => {
      const enrollment = JSON.parse(body)
      assert.equal(enrollment.protocol, 2)
      hostKey = enrollment.key
      res.writeHead(200, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify({ id: 'test-host', token, authority }))
    })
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
    function send(packet) {
      const frame = Buffer.from(JSON.stringify(packet))
      const size = frame.length
      const header = size < 126 ? Buffer.of(0x81, size) : Buffer.of(0x81, 126, size >> 8, size & 255)
      socket.write(Buffer.concat([header, frame]))
    }
    send({ type: 'welcome', peer: 'test', protocol: Number(url.searchParams.get('max')) })
    const challenge = req.headers['x-vibe-challenge']
    assert.match(challenge, /^[a-f0-9]{32}$/)
    const payload = JSON.stringify(['vibe-access-v1', 'test-host', hostKey, challenge + ':1', []])
    const signature = sign('sha256', Buffer.from(payload), { key: privateKey, dsaEncoding: 'ieee-p1363' }).toString('base64url')
    send({ type: 'sync', grants: [], authority, signature })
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

  const env = { HOME: dir, USERPROFILE: dir, PATH: process.env.PATH }
  if (process.env.SystemRoot) env.SystemRoot = process.env.SystemRoot
  const trusted = { ...env, SSL_CERT_FILE: join(dir, 'ca.pem') }
  const route = local + ':' + proxy.address().port
  const pair = { action: 'connect', url: origin, code: 'ABC12-DEF34', verify,
    name: 'test', roots: [dir], shell: false, proxy: route }
  const run = { action: 'run', proxy: route }
  const error = await onceOnly(dir, env, pair, 'error')
  assert.equal(tunnels, 1)
  assert.match(error.message, /代理|证书/)
  assert.equal(enrollments, 0)
  assert(!existsSync(join(dir, 'client/client.json')))

  client = start(dir, trusted, pair)
  const status = await client.next(['status'])
  assert(!JSON.stringify(status).includes(token))
  assert(!JSON.stringify(status).includes(pair.code))
  await client.next(['online'])
  assert.equal(tunnels, 3)
  assert.equal(upgrades, 1)
  active.destroy()
  await client.next(['retry'])
  await client.next(['online'])
  assert.equal(tunnels, 4)
  assert.equal(upgrades, 2)
  await client.stop()

  client = start(dir, env, run)
  await client.next(['status'])
  await client.next(['retry'])
  assert.equal(tunnels, 5)
  assert.equal(upgrades, 2)
  await client.stop()

  client = start(dir, trusted, run)
  await client.next(['status'])
  await client.next(['online'])
  assert.equal(tunnels, 6)
  assert.equal(enrollments, 1)
  assert.equal(upgrades, 3)
  await client.stop()
  client = null
})
