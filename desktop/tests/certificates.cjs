// 只供临时回环服务使用。将 ca.pem 传给测试子进程，不修改系统信任设置。
const { execFileSync } = require('node:child_process')
const { readFileSync, writeFileSync } = require('node:fs')
const { join } = require('node:path')

module.exports = function certificates(dir) {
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
subjectAltName=DNS:vibe.test,IP:127.0.0.1
`)
  const req = ['req', '-new', '-newkey', 'rsa:2048', '-nodes', '-config', 'test.cnf']
  run(...req, '-x509', '-days', '1', '-extensions', 'ca', '-subj', '/CN=Vibe Test CA',
    '-keyout', 'ca.key', '-out', 'ca.pem')
  run(...req, '-subj', '/CN=vibe.test', '-keyout', 'server.key', '-out', 'server.csr')
  run('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-set_serial', '2',
    '-days', '1', '-extfile', 'test.cnf', '-extensions', 'server', '-out', 'server.pem')
  return { key: readFileSync(join(dir, 'server.key')), cert: readFileSync(join(dir, 'server.pem')) }
}
