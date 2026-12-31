#!/usr/bin/env node
// Bundle the already built Vue/WASM app into the server for every requested target.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

process.chdir(fileURLToPath(new URL('..', import.meta.url)))

const platforms = new Map([
  ['aarch64-unknown-linux-gnu', 'linux/arm64'],
  ['x86_64-unknown-linux-gnu', 'linux/amd64'],
])
const targets = [
  ...platforms.keys(),
  'aarch64-apple-darwin',
  'x86_64-apple-darwin',
  'x86_64-pc-windows-gnu',
  'x86_64-pc-windows-msvc',
]
const wants = [...new Set(process.argv.slice(2))]
if (wants.includes('--help') || wants.some(t => !targets.includes(t))) {
  console.log('node scripts/package.mjs [目标 ...]\n默认构建本机。可选目标\n' + targets.join('\n'))
  process.exit(wants.includes('--help') ? 0 : 1)
}

const web = 'web/dist'
if (!existsSync(join(web, 'index.html')) || !existsSync(join(web, 'sw.js')) ||
    !existsSync(join(web, 'assets')) || !readdirSync(join(web, 'assets')).some(file => file.endsWith('.wasm'))) {
  throw new Error('请先执行 scripts/wasm.sh 和 npm --prefix web run build，构建完整网页')
}
const html = readFileSync(join(web, 'index.html'), 'utf8')
const entries = Array.from(html.matchAll(/(?:href|src)="\/(assets\/[^"?]+)"/g), match => match[1])
if (!entries.some(file => file.endsWith('.js')) || entries.some(file => !existsSync(join(web, file)))) {
  throw new Error('网页入口资源不完整，请重新构建 web/dist')
}

const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (\S+)/m)?.[1]
if (!wants.length) wants.push(host)
const output = resolve('release')
mkdirSync(output, { recursive: true })

function compile(target, stage, programs) {
  const platform = platforms.get(target)
  if (target !== host && (platform || target === 'x86_64-pc-windows-gnu')) {
    const flags = platform ? ['--target', 'binaries', '--platform', platform] : ['--target', 'windows-binaries']
    execFileSync('docker', ['buildx', 'build', ...flags, '--output', 'type=local,dest=' + stage, '.'], { stdio: 'inherit' })
    return
  }
  if (target !== host && !(host.endsWith('-apple-darwin') && target.endsWith('-apple-darwin'))) {
    throw new Error('请在对应平台的原生 Rust 工具链上构建 ' + target)
  }
  const cache = resolve(process.env.CARGO_TARGET_DIR || 'target')
  execFileSync('cargo', [
    'build', '--locked', '--release', '--target', target, '--target-dir', cache,
    '-p', 'vibe-server', '-p', 'vibe-client',
  ], { stdio: 'inherit' })
  for (const program of programs) {
    copyFileSync(join(cache, target, 'release', program), join(stage, program))
  }
}

// rust-embed stores raw files. Check the actual server, including cross builds
// that cannot run here, before replacing an existing release directory's files.
function verifyWeb(binary) {
  for (const entry of readdirSync(web, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue
    const asset = join(entry.parentPath, entry.name)
    if (!binary.includes(readFileSync(asset))) {
      throw new Error('服务端缺少当前网页资源 ' + asset + '，请重新编译')
    }
  }
}

for (const target of wants) {
  if (!targets.includes(target)) throw new Error('不支持的构建目标 ' + target)
  console.log('打包 ' + target)
  const programs = ['vibe-server', 'vibe-client'].map(p => target.includes('-windows-') ? p + '.exe' : p)
  const stage = mkdtempSync(join(output, '.vibe-'))
  try {
    compile(target, stage, programs)
    const checksums = programs.map(program => {
      const file = join(stage, program)
      if (target === host) execFileSync(file, ['--version'], { stdio: 'inherit' })
      const binary = readFileSync(file)
      if (program.startsWith('vibe-server')) verifyWeb(binary)
      const hash = createHash('sha256').update(binary).digest('hex')
      return hash + '  ' + program + '\n'
    })
    writeFileSync(join(stage, 'SHA256SUMS'), checksums.join(''))
    const directory = join(output, target)
    mkdirSync(directory, { recursive: true })
    for (const file of [...programs, 'SHA256SUMS']) renameSync(join(stage, file), join(directory, file))
    console.log('已生成 ' + directory)
  } finally {
    rmSync(stage, { recursive: true, force: true })
  }
}
