#!/usr/bin/env node
import { createHash, createPrivateKey, generateKeyPairSync, sign } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, resolve } from 'node:path'

const [action, keyFile, binary, version, download] = process.argv.slice(2)
const usage = 'node scripts/sign-release.mjs key 发布私钥.pem\n' +
  'node scripts/sign-release.mjs sign 发布私钥.pem release/目标/程序 版本 下载地址'

if (action === 'key' && keyFile && !binary) {
  const pair = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  writeFileSync(keyFile, pair.privateKey.export({ type: 'pkcs8', format: 'pem' }), { flag: 'wx', mode: 0o600 })
  const { x, y } = pair.publicKey.export({ format: 'jwk' })
  const publicKey = Buffer.concat([Buffer.from([4]), Buffer.from(x, 'base64url'), Buffer.from(y, 'base64url')])
  console.log(publicKey.toString('base64url'))
} else if (action === 'sign' && download && process.argv.length === 7) {
  const [arch, , system] = basename(dirname(resolve(binary))).split('-')
  const os = system === 'darwin' ? 'macos' : system
  const program = basename(binary, '.exe')
  if (!['vibe-server', 'vibe-client'].includes(program) || !['macos', 'windows', 'linux'].includes(os) ||
    !['aarch64', 'x86_64'].includes(arch)) throw new Error(usage)
  const url = new URL(download)
  const loopback = url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)
  if ((!loopback && url.protocol !== 'https:') || url.username || url.password || url.hash || url.search) {
    throw new Error('请指定无认证信息、查询参数和片段的 HTTPS 文件地址')
  }
  if (!/^\d+\.\d+\.\d+([-+][0-9A-Za-z.+-]+)?$/.test(version)) throw new Error('请指定语义化版本')
  const key = createPrivateKey(readFileSync(keyFile))
  if (key.asymmetricKeyDetails?.namedCurve !== 'prime256v1') throw new Error('需要 P-256 发布私钥')
  const sha256 = createHash('sha256').update(readFileSync(binary)).digest('base64url')
  const data = ['vibe-release-v1', program, os, arch, version, url.href, sha256].join('|')
  const signature = sign('sha256', Buffer.from(data), { key, dsaEncoding: 'ieee-p1363' }).toString('base64url')
  console.log(JSON.stringify({ program, os, arch, version, url: url.href, sha256, signature }, null, 2))
} else {
  console.error(usage)
  process.exitCode = action === '--help' ? 0 : 1
}
