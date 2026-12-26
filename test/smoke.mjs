// Whether the web app still starts: signs in, opens a chat, and the page has nothing to complain of. node test/smoke.mjs URL NAME PASSWORD CHAT
import { browser, sleep } from './browser.mjs'
const [url, name, password, chat] = process.argv.slice(2)
const t = await browser({ width: 1100, height: 760, scale: 1 })
const shown = () => t.js(`globalThis.bloodText?.() ?? ''`)
// (what a page says of itself that isn't a fault)
const fine = /WebGPU/
let failed
try {
  await t.go(url)
  await t.until(`document.getElementById('sign-in')?.hidden === false`, 'the sign-in form', 40000)
  await t.js(`(() => { const f = document.getElementById('sign-in'); f.elements.name.value = ${JSON.stringify(name)}; f.elements.password.value = ${JSON.stringify(password)}; f.requestSubmit() })()`)
  await t.see(chat, 40000)
  await t.press(chat)
  await t.until(`document.getElementById('error').hidden && (globalThis.bloodText?.() ?? '').length > 600`, `"${chat}" to open`, 40000)
  await sleep(200)
  const wrong = await t.js(`document.getElementById('error').textContent`)
  if (wrong) throw Error(`the page says: ${wrong}`)
  const bad = t.said.filter(s => !fine.test(s))
  if (bad.some(s => s.startsWith('EXCEPTION'))) throw Error(bad.join('\n'))
  for (const s of new Set(bad)) console.log('  the page says:', s)
} catch (e) { failed = e; await t.shot(new URL('../.tmp/shots/smoke.png', import.meta.url).pathname).catch(() => {}) }
await t.done()
if (failed) { console.log(`the web app doesn't start: ${failed.message}\n  (its picture: .tmp/shots/smoke.png)`); process.exit(1) }
console.log('the web app starts, signs in and opens a chat')
