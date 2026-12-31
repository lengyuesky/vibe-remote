import { rpc } from '../bridge'

const CHUNK = 384 * 1024

interface FileResult { path: string; version: string }
interface Part extends FileResult { size: number; data: string }

export function join(dir: string, child: string) {
  const separator = dir.includes('\\') && !dir.startsWith('/') ? '\\' : '/'
  return dir.replace(/[\\/]+$/, '') + separator + child.replaceAll('/', separator)
}

export function childPath(folder: string, name: string) {
  const part = name.trim()
  if (!part || ['.', '..'].includes(part) || /[\\/:]/.test(part)) throw new Error('请输入不含目录分隔符的名称')
  return join(folder, part)
}

function encode(bytes: Uint8Array) {
  let data = ''
  for (let pos = 0; pos < bytes.length; pos += 16384) {
    data += String.fromCharCode(...bytes.subarray(pos, pos + 16384))
  }
  return btoa(data)
}

export async function receive(host: string, path: string, options: {
  max?: number
  onProgress?: (done: number, total: number) => void
  signal?: AbortSignal
} = {}) {
  let version: string | undefined
  const blocks: Uint8Array<ArrayBuffer>[] = []
  let size: number
  let offset = 0
  do {
    options.signal?.throwIfAborted()
    const result: Part = await rpc(host, 'fs.read', { path, version, offset })
    size = result.size
    if (options.max && size > options.max) throw new Error('文件过大，下载后可在本机打开')
    version = result.version
    const decoded = atob(result.data)
    const bytes = new Uint8Array(decoded.length)
    for (let i = 0; i < decoded.length; i++) bytes[i] = decoded.charCodeAt(i)
    blocks.push(bytes)
    if (!bytes.length && offset < size) throw new Error('未收到完整文件')
    offset += bytes.length
    options.onProgress?.(offset, size)
  } while (offset < size)
  return { version, blob: new Blob(blocks) }
}

export async function upload(hostId: string, path: string, source: Blob, options: {
  version?: string
  attachmentName?: string
  onProgress?: (done: number) => void
} = {}): Promise<FileResult> {
  let id: string | undefined
  try {
    for (let offset = 0; ; offset += CHUNK) {
      const bytes = new Uint8Array(await source.slice(offset, offset + CHUNK).arrayBuffer())
      const done = offset + bytes.length >= source.size
      const response: FileResult & { id?: string } = await rpc(hostId, 'fs.upload', {
        ...(!id ? { path, version: options.version, attachment: !!options.attachmentName, name: options.attachmentName } : { id }),
        offset, data: encode(bytes), done,
      })
      options.onProgress?.(offset + bytes.length)
      if (done) return response
      id = response.id
      if (!id) throw new Error('接入端未确认上传')
    }
  } catch (error) {
    if (id) rpc(hostId, 'fs.cancel', { id }).catch(() => {})
    throw error
  }
}

export async function uploadAttachment(hostId: string, project: string, file: File): Promise<string> {
  const result = await upload(hostId, project, file, { attachmentName: file.name })
  return result.path
}

export function download(file: Blob, name: string) {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(file)
  link.download = name
  link.click()
  window.setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
}
