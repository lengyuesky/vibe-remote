// 原生桌面版已内嵌界面和接入端，打包及验证不依赖 npm 包。
import { execFileSync as run } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync,
} from 'node:fs'
import { join, resolve } from 'node:path'
import manifest from './package.json' with { type: 'json' }

const { productName: name, version } = manifest
const dir = import.meta.dirname
const out = resolve(process.env.VIBE_DESKTOP_OUT || join(dir, '../release'))
const { platform, arch } = process
const os = { darwin: 'macos', win32: 'windows', linux: 'linux' }[platform]
if (!os || !['arm64', 'x64'].includes(arch)) throw new Error('不支持当前平台或架构')
const mac = platform === 'darwin'
const windows = platform === 'win32'
const target = resolve(dir, '..', process.env.CARGO_TARGET_DIR || 'target', 'desktop')
const source = resolve(dir, process.argv[2] ?? target, windows ? 'vibe-client.exe' : 'vibe-client')
const app = mac ? name + '.app' : windows ? name + '.exe' : name
const binary = mac ? join(app, 'Contents/MacOS', name) : app
const identifier = 'io.github.lengyuesky.vibe-remote'
const archive = `vibe-desktop-v${version}-${os}-${arch}.${os === 'linux' ? 'tar.gz' : 'zip'}`
const tar = windows ? join(process.env.SystemRoot, 'System32', 'tar.exe') : '/usr/bin/tar'

if (run(source, ['--version'], { encoding: 'utf8' }).trim() !== 'vibe-desktop ' + version) {
  throw new Error('请先使用 --profile desktop --features gui 构建同版本桌面版')
}
// 避免误发上一次构建的界面。RustEmbed 按原始字节嵌入资源。
const dist = join(dir, 'dist')
const bytes = readFileSync(source)
if (!readFileSync(join(dist, 'index.html')).length) throw new Error('桌面界面入口为空')
for (const asset of readdirSync(dist, { recursive: true, withFileTypes: true })) {
  if (asset.isFile() && !bytes.includes(readFileSync(join(asset.parentPath, asset.name)))) {
    throw new Error('桌面版缺少当前界面资源 ' + asset.name + '，请重新构建')
  }
}

function macBundle(tmp) {
  const contents = join(tmp, app, 'Contents')
  const set = join(tmp, 'vibe.iconset')
  mkdirSync(join(contents, 'MacOS'), { recursive: true })
  mkdirSync(join(contents, 'Resources'))
  mkdirSync(set)
  for (const size of [16, 32, 128, 256, 512]) {
    for (const scale of [1, 2]) {
      const output = join(set, `icon_${size}x${size}${scale === 2 ? '@2x' : ''}.png`)
      run('sips', ['-Z', String(size * scale), resolve(dir, '../web/public/icon-512.png'), '--out', output])
    }
  }
  run('iconutil', ['-c', 'icns', '-o', join(contents, 'Resources/vibe.icns'), set])
  run('plutil', ['-convert', 'xml1', '-o', join(contents, 'Info.plist'), '-'], {
    input: JSON.stringify({
      CFBundleIdentifier: identifier, CFBundleName: name, CFBundleExecutable: name,
      CFBundleIconFile: 'vibe.icns', CFBundlePackageType: 'APPL', CFBundleInfoDictionaryVersion: '6.0',
      CFBundleShortVersionString: version, CFBundleVersion: version, NSHighResolutionCapable: true,
      LSApplicationCategoryType: 'public.app-category.developer-tools',
    }),
  })
}

mkdirSync(out, { recursive: true })
const tmp = mkdtempSync(join(out, '.desktop-'))
try {
  const packed = join(tmp, archive)
  if (mac) macBundle(tmp)
  copyFileSync(source, join(tmp, binary))
  if (mac) {
    run('codesign', ['--force', '--sign', '-', join(tmp, app)])
    run('ditto', ['-c', '-k', '--norsrc', '--keepParent', join(tmp, app), packed])
  } else {
    run(tar, [windows ? '-acf' : '-czf', packed, app], { cwd: tmp })
  }

  // 用与自动更新相同的路径解压、自检，并在临时目录验证接入端，不读取用户配对。
  const check = join(tmp, 'check')
  mkdirSync(check)
  run(tar, [os === 'linux' ? '-xzf' : '-xf', packed, app], { cwd: check })
  if (mac) run('codesign', ['--verify', '--deep', '--strict', `-R=identifier "${identifier}"`, join(check, app)])
  const status = JSON.parse(run(join(check, binary), ['--data-dir', join(tmp, 'data'), 'desktop'], {
    input: '{"action":"status"}\n', timeout: 10000, encoding: 'utf8',
  }))
  if (status.event !== 'status' || status.config !== null || status.version !== version || status.busy !== false) {
    throw new Error('内置接入端状态检查失败')
  }
  const hash = createHash('sha256').update(readFileSync(packed)).digest('hex')
  writeFileSync(packed + '.sha256', hash + '  ' + archive + '\n')
  renameSync(packed, join(out, archive))
  renameSync(packed + '.sha256', join(out, archive + '.sha256'))
  console.log('桌面端已生成', join(out, archive))
} finally {
  rmSync(tmp, { recursive: true, force: true })
}
