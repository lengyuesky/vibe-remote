const prefix = 'vibe-shell-'
const shell = prefix + (new URL(self.location.href).searchParams.get('build') || 'local')
self.addEventListener('install', event => {
  event.waitUntil((async () => {
    const cache = await caches.open(shell)
    // A tab may load the WASM and JS entry before its service worker takes control.
    const files = await (await fetch('/api/assets')).json()
    await cache.addAll(['/', '/manifest.webmanifest', '/icon-192.png', '/icon-512.png', ...files])
    await self.skipWaiting()
  })())
})
self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    // Keep the prior bundle for tabs which may still lazy-load its editor or terminal.
    const older = (await caches.keys()).filter(name => name.startsWith(prefix) && name !== shell)
    await Promise.all(older.slice(0, -1).map(name => caches.delete(name)))
    await self.clients.claim()
  })())
})
self.addEventListener('fetch', event => {
  const { request } = event
  const url = new URL(request.url)
  if (request.method !== 'GET' || url.origin !== self.location.origin || url.pathname.startsWith('/api/')) return
  if (url.pathname !== '/' && !url.pathname.startsWith('/assets/') && !['/manifest.webmanifest', '/icon-192.png', '/icon-512.png'].includes(url.pathname)) return
  event.respondWith((async () => {
    const cache = await caches.open(shell)
    if (url.pathname.startsWith('/assets/')) {
      const saved = await caches.match(request)
      if (saved) return saved
    }
    try {
      const response = await fetch(request)
      if (response.ok && url.pathname !== '/') await cache.put(request, response.clone()).catch(() => {})
      return response
    } catch {
      return (await cache.match(request)) || Response.error()
    }
  })())
})
self.addEventListener('push', event => {
  event.waitUntil((async () => {
    const saved = await caches.match('/notification-silent', { cacheName: 'vibe-notifications' }).catch(() => null)
    await self.registration.showNotification('Vibe Remote', {
      body: '有新动态，点开查看', icon: '/icon-192.png', tag: 'vibe-activity', renotify: true,
      silent: (await saved?.text()) === '1',
    })
  })())
})
self.addEventListener('notificationclick', event => {
  event.notification.close()
  event.waitUntil((async () => {
    const tabs = await self.clients.matchAll({ type: 'window' })
    if (tabs.length) {
      tabs[0].postMessage({ type: 'notifications' })
      return tabs[0].focus()
    }
    return self.clients.openWindow('/#inbox')
  })())
})
