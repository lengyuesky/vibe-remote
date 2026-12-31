// 在目标平台运行。可传入 Rust 已构建目录，路径相对于 desktop/。
import { packager } from '@electron/packager'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  accessSync, constants, createReadStream, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync,
} from 'node:fs'
import { basename, join, resolve } from 'node:path'
import manifest from './package.json' with { type: 'json' }
import checksums from 'electron/checksums.json' with { type: 'json' }

const dir = import.meta.dirname
const out = resolve(dir, '../release')
const { platform, arch } = process
const os = { darwin: 'macos', win32: 'windows', linux: 'linux' }[platform]
if (!os || !['arm64', 'x64'].includes(arch)) throw new Error('不支持当前平台或架构')
const mac = platform === 'darwin'
const windows = platform === 'win32'
const { productName: name, version } = manifest
const binary = windows ? 'vibe-client.exe' : 'vibe-client'
const client = resolve(dir, process.argv[2] ?? '../target/release', binary)
const archive = `vibe-desktop-v${version}-${os}-${arch}.${mac || windows ? 'zip' : 'tar.gz'}`
const files = ['main.cjs', 'preload.cjs', 'client.cjs', 'pairing.cjs']

for (const file of files) execFileSync(process.execPath, ['--check', join(dir, file)])
for (const file of ['index.html', 'icon-192.png']) accessSync(join(dir, 'dist', file))
if (execFileSync(client, ['--version'], { encoding: 'utf8' }).trim() !== 'vibe-client ' + version) {
  throw new Error('请先构建版本与桌面端一致的 vibe-client')
}
execFileSync(client, ['desktop', '--help']) // 同一版本的旧版 CLI 可能还不支持图形界面。

function icon(tmp) {
  if (mac) {
    const set = join(tmp, 'vibe.iconset')
    mkdirSync(set)
    for (const size of [16, 32, 128, 256, 512]) {
      for (const scale of [1, 2]) {
        const output = join(set, `icon_${size}x${size}${scale === 2 ? '@2x' : ''}.png`)
        execFileSync('sips', ['-Z', String(size * scale), resolve(dir, '../web/public/icon-512.png'), '--out', output])
      }
    }
    const file = join(tmp, 'vibe.icns')
    execFileSync('iconutil', ['-c', 'icns', '-o', file, set])
    return file
  }
  if (windows) {
    // ICO 目录后直接存放带透明通道的 PNG 图像。
    const png = readFileSync(join(dir, 'dist/icon-192.png'))
    const header = Buffer.alloc(22)
    header.writeUInt16LE(1, 2)
    header.writeUInt16LE(1, 4)
    header[6] = header[7] = 192
    header.writeUInt16LE(1, 10)
    header.writeUInt16LE(32, 12)
    header.writeUInt32LE(png.length, 14)
    header.writeUInt32LE(header.length, 18)
    const file = join(tmp, 'vibe.ico')
    writeFileSync(file, Buffer.concat([header, png]))
    return file
  }
}

mkdirSync(out, { recursive: true })
const tmp = mkdtempSync(join(out, '.desktop-'))
try {
  const [bundle] = await packager({
    dir, out, platform, arch, tmpdir: tmp, overwrite: true, quiet: mac,
    asar: true, prune: false, extraResource: client,
    ignore: file => file !== '' && file !== '/package.json' && !files.includes(file.slice(1)) &&
      file !== '/dist' && !file.startsWith('/dist/'),
    download: { checksums },
    icon: icon(tmp),
    appBundleId: 'io.github.lengyuesky.vibe-remote',
    appCategoryType: 'public.app-category.developer-tools',
    win32metadata: { CompanyName: name },
  })
  if (!bundle) throw new Error('未生成桌面端')
  const app = mac ? join(bundle, name + '.app') : bundle
  const resources = join(app, mac ? 'Contents/Resources' : 'resources')
  accessSync(join(resources, 'app.asar'))
  accessSync(join(app, mac ? 'Contents/MacOS' : '', windows ? name + '.exe' : name), constants.X_OK)
  if (mac) {
    // 仅做本地临时签名，不访问开发者证书或公证服务。
    execFileSync('codesign', ['--force', '--deep', '--sign', '-', app])
    execFileSync('codesign', ['--verify', '--deep', '--strict', app])
  }
  // 使用独立目录验证随包附带的程序，不查询用户已有配对。
  const status = JSON.parse(execFileSync(join(resources, binary), ['--data-dir', join(tmp, 'check'), 'desktop'], {
    input: '{"action":"status"}\n', timeout: 10000, encoding: 'utf8',
  }))
  if (status.event !== 'status' || status.config !== null || status.version !== version || status.busy !== false) {
    throw new Error('内置接入端状态检查失败')
  }
  const packed = join(tmp, archive)
  if (mac) {
    execFileSync('ditto', ['-c', '-k', '--norsrc', '--keepParent', app, packed])
  } else {
    // 指定 Windows 自带的 bsdtar，避免命中 Git Bash 的 GNU tar 而生成错误的 ZIP 格式。
    const tar = windows ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar'
    execFileSync(tar, [windows ? '-acf' : '-czf', packed, basename(app)], { cwd: out })
  }
  // 同版本重打包后也要更新本地校验文件。发布工作流另行汇总所有平台的 SHA256SUMS。
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(packed)) hash.update(chunk)
  writeFileSync(packed + '.sha256', hash.digest('hex') + '  ' + archive + '\n')
  renameSync(packed, join(out, archive))
  renameSync(packed + '.sha256', join(out, archive + '.sha256'))
  console.log('桌面端已生成', app, join(out, archive))
} finally {
  rmSync(tmp, { recursive: true, force: true })
}
