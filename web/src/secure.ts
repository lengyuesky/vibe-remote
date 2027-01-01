import wasm, { identity, Tunnel } from './wasm/vibe_crypto'

export { Tunnel }
const text = new TextEncoder()
let db: IDBDatabase
let vault: CryptoKey
interface Keys {
  secret: string
  key: string
  signer: string
  signing: CryptoKey
  vault: CryptoKey
}
let keys: Keys

export function encode(input: ArrayBuffer) {
  return btoa(String.fromCharCode(...new Uint8Array(input))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}
export function decode(value: string) {
  return Uint8Array.from(atob(value.replace(/-/g, '+').replace(/_/g, '/')), x => x.charCodeAt(0))
}
function store(mode: IDBTransactionMode = 'readonly') {
  return db.transaction('vault', mode).objectStore('vault')
}
function read<T>(key: string): Promise<T | undefined> {
  return new Promise((resolve, reject) => {
    const request = store().get(key)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}
function committed(tx: IDBTransaction) {
  return new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve()
    tx.onabort = () => reject(tx.error)
  })
}
async function protect(key: CryptoKey, name: string, data: unknown) {
  const iv = crypto.getRandomValues(new Uint8Array(12))
  const body = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: text.encode(name) }, key, text.encode(JSON.stringify(data)))
  return { iv, body }
}
type Box = Awaited<ReturnType<typeof protect>>
async function unwrap(key: CryptoKey, name: string, box: Box) {
  const bytes = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: box.iv, additionalData: text.encode(name) }, key, box.body)
  return JSON.parse(new TextDecoder().decode(bytes))
}
const saving = new Map<string, symbol>()
export async function cache(name: string, data: unknown) {
  // An older encryption job must not replace a newer draft or undo a deletion.
  const write = Symbol()
  saving.set(name, write)
  try {
    const box = data === null ? null : await protect(vault, name, data)
    if (saving.get(name) !== write) return
    const table = store('readwrite')
    if (box) table.put(box, 'cache/' + name)
    else table.delete('cache/' + name)
    await committed(table.transaction)
  } finally {
    if (saving.get(name) === write) saving.delete(name)
  }
}
export async function cached<T = any>(name: string): Promise<T | null> {
  const box = await read<Box>('cache/' + name)
  return box ? unwrap(vault, name, box) : null
}
export function cacheKeys(prefix: string): Promise<string[]> {
  const start = 'cache/' + prefix
  return new Promise((resolve, reject) => {
    const request = store().getAllKeys(IDBKeyRange.bound(start, start + '\uffff'))
    request.onsuccess = () => resolve(request.result.map(key => String(key).slice('cache/'.length)))
    request.onerror = () => reject(request.error)
  })
}
export async function clearCache() {
  saving.clear()
  const table = store('readwrite')
  table.delete(IDBKeyRange.bound('cache/', 'cache/\uffff'))
  await committed(table.transaction)
}

// 设置页只能按这三个前缀清理缓存。草稿、操作回执、浏览器身份与主机信任不在此范围。
export const cacheCategories = {
  catalog: '项目与会话目录', trace: '会话消息与终端快照', layout: '工作台标签与布局',
}
export type CacheCategory = keyof typeof cacheCategories
function categoryRange(category: CacheCategory) {
  const prefix = 'cache/' + category + '/'
  return IDBKeyRange.bound(prefix, prefix + '\uffff')
}
export async function measureCache(category: CacheCategory) {
  let size = 0, count = 0
  const table = store()
  const cursor = table.openCursor(categoryRange(category))
  cursor.onsuccess = () => {
    const row = cursor.result
    if (!row) return
    const box: Box = row.value
    size += box.body.byteLength + box.iv.byteLength
    count++
    row.continue()
  }
  await committed(table.transaction)
  return { category, size, count }
}
export async function clearCategory(category: CacheCategory) {
  if (!Object.hasOwn(cacheCategories, category)) throw new Error('未知缓存分类')
  for (const key of saving.keys()) if (key.startsWith(category + '/')) saving.delete(key)
  const table = store('readwrite')
  table.delete(categoryRange(category))
  await committed(table.transaction)
}

interface Registration extends Omit<Keys, 'secret'> { sealed: Box }
async function registration(): Promise<Registration> {
  const existing = await read<Registration>('identity')
  if (existing) return existing
  const [secret, key] = identity().split('.')
  const vault = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt','decrypt'])
  const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign','verify'])
  const signer = encode(await crypto.subtle.exportKey('raw', pair.publicKey))
  const sealed = await protect(vault, 'identity', secret)
  const value = { key, signer, signing: pair.privateKey, vault, sealed }
  // Concurrent first tabs elect a single identity using an insert-only transaction.
  const table = store('readwrite')
  table.add(value, 'identity')
  try { await committed(table.transaction); return value }
  catch (error) {
    const winner = await read<Registration>('identity')
    if (winner) return winner
    throw error
  }
}
export async function initializeKeys() {
  if (!window.isSecureContext || !crypto.subtle) throw new Error('请使用 HTTPS 或本机回环地址访问')
  await wasm()
  db = await new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open('vibe', 1)
    req.onupgradeneeded = () => req.result.createObjectStore('vault')
    req.onerror = () => reject(req.error)
    req.onsuccess = () => resolve(req.result)
  })
  const active = await registration()
  vault = active.vault
  keys = { ...active, secret: await unwrap(vault, 'identity', active.sealed) }
  return fingerprint(keys.key + '.' + keys.signer)
}
export async function fingerprint(value: string) {
  const hash = await crypto.subtle.digest('SHA-256', text.encode(value))
  const hex = [...new Uint8Array(hash, 0, 8)].map(b => b.toString(16).padStart(2, '0')).join('')
  return hex.toUpperCase().match(/.{4}/g)!.join('-')
}
export async function sign(message: string) {
  return encode(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, keys.signing, text.encode(message)))
}
export async function credentials(nonce: string) {
  const { key, signer } = keys
  return { key, signer, nonce, proof: await sign('vibe-login-v1|' + nonce + '|' + key) }
}
export function localKey() { return keys.key }
export async function pinnedKey(id: string) { return read<string>('pin/' + id) }
// 同一站点的多个标签页可能同时首次看到这台主机，只有第一个值能写入。
export async function pinHostKey(id: string, value: string) {
  const table = store('readwrite')
  const key = 'pin/' + id
  const current = table.get(key)
  current.onsuccess = () => {
    if (current.result === undefined) table.add(value, key)
  }
  await committed(table.transaction)
  return current.result === undefined || current.result === value
}
export async function forgetHostKey(id: string) {
  const table = store('readwrite')
  table.delete('pin/' + id)
  await committed(table.transaction)
}
export function channel(peer: string, host: string, key: string) {
  return new Tunnel(keys.secret, key, 'vibe-v1|' + peer + '|' + host, true)
}
