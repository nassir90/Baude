// For notifications only: a phone's browser shows them through one of these, never from the page itself. Nothing is kept or fetched here.
addEventListener('install', () => skipWaiting())
addEventListener('activate', e => e.waitUntil(clients.claim()))
addEventListener('notificationclick', e => {
  e.notification.close()
  e.waitUntil((async () => {
    const page = (await clients.matchAll({ type: 'window', includeUncontrolled: true }))[0]
    if (!page) return clients.openWindow('./')
    page.postMessage({ opened: e.notification.data ?? {} })
    await page.focus()
  })())
})
