// Drives headless Chrome over its DevTools protocol, with a profile of its own that is removed after.
import { spawn } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync, mkdirSync, readFileSync, readdirSync, existsSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { join, dirname } from 'node:path'

// (on a Mac never the person's own Chrome: each start of that wakes Google's updater, which is theirs, and ending the browser would end it too)
const TRIED = join(homedir(), 'Library/Caches/ms-playwright')
const FOR_TESTS = process.platform !== 'darwin' || !existsSync(TRIED) ? [] : readdirSync(TRIED).filter(d => /^chromium-\d+$/.test(d)).sort().map(d => join(TRIED, d, 'chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing')).filter(existsSync)
const CHROME = process.env.CHROME ?? (process.platform === 'darwin' ? FOR_TESTS.at(-1) ?? (() => { throw Error(`no Chrome for Testing in ${TRIED}: give one as CHROME`) })() : ['/usr/bin/chromium', '/usr/bin/google-chrome-stable'].find(existsSync) ?? join(homedir(), '.cache/ms-playwright/chromium-1243/chrome-linux64/chrome'))
// (on Linux, counted with the builds in one group that has a limit)
const OWN = `/run/user/${process.getuid?.()}`
const CAP = process.platform === 'linux' && existsSync(OWN + '/systemd/private') ? ['/usr/bin/env', 'XDG_RUNTIME_DIR=' + OWN, '/usr/bin/systemd-run', '--user', '--scope', '--quiet', '--collect', '--slice=baudeblood.slice'] : []
// (and cut off from the desktop's own services: Chrome asks its keyring and portal over D-Bus, and when those don't answer no page ever loads)
const ALONE = process.platform === 'linux' ? ['/usr/bin/env', 'DBUS_SESSION_BUS_ADDRESS=disabled:'] : []
const APART = process.platform === 'linux' ? ['--password-store=basic', '--no-proxy-server', '--disable-features=GlobalShortcutsPortal'] : ['--use-mock-keychain']
const RUN = [...CAP, ...ALONE, CHROME]
export const sleep = ms => new Promise(r => setTimeout(r, ms))

export async function browser({ width = 1200, height = 800, touch = false, dark = true, scale = 2 } = {}) {
  // (in its rig's folder: Chrome wipes its own environment, so its profile is what says whose it is. rig.py's `marked`)
  const profile = mkdtempSync(process.env.BAUDE_RIG_APP ? join(process.env.BAUDE_RIG_APP, 'chrome-') : join(tmpdir(), 'bb-chrome-'))
  const chrome = spawn(RUN[0], [...RUN.slice(1), '--headless=new', ...APART, '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--enable-automation', '--no-first-run', '--no-default-browser-check',
    '--disable-background-networking', '--disable-sync', '--disable-component-update', `--window-size=1300,1000`, 'about:blank'], { stdio: 'ignore', detached: true })
  // (all it started, however this ends: its own processes outlive a Chrome that crashed)
  const end = () => { try { process.kill(-chrome.pid, 'SIGKILL') } catch {} }
  process.on('exit', () => { end(); rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 }) })
  for (const s of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.once(s, () => process.exit(1))
  const portFile = join(profile, 'DevToolsActivePort')
  // (as much longer as day.py gives everything on a machine that's busy)
  for (const end = Date.now() + 15000 * (+process.env.BAUDE_LONGER || 1); !existsSync(portFile);) {
    if (chrome.exitCode !== null) throw Error(`Chrome ended as it began: ${chrome.exitCode}`)
    if (Date.now() > end) throw Error("Chrome didn't begin in time")
    await sleep(50)
  }
  await sleep(100)
  const port = readFileSync(portFile, 'utf8').split('\n')[0]
  const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(t => t.type === 'page')
  const ws = new WebSocket(page.webSocketDebuggerUrl)
  await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no })
  let id = 0
  const waiting = new Map(), said = [], heard = new Map()
  ws.onmessage = e => {
    const m = JSON.parse(e.data)
    if (m.id) { const w = waiting.get(m.id); waiting.delete(m.id); m.error ? w[1](Error(m.error.message)) : w[0](m.result); return }
    heard.get(m.method)?.(m.params)
    if (m.method === 'Runtime.consoleAPICalled') said.push((m.params.type === 'error' ? 'ERROR ' : '') + m.params.args.map(a => a.value ?? a.description).join(' '))
    if (m.method === 'Runtime.exceptionThrown') said.push('EXCEPTION ' + (m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text))
  }
  const call = (method, params = {}) => new Promise((ok, no) => { waiting.set(++id, [ok, no]); ws.send(JSON.stringify({ id, method, params })) })
  await call('Runtime.enable')
  await call('Page.enable')
  // (a page the person's at: without it nothing in it has the keys)
  await call('Emulation.setFocusEmulationEnabled', { enabled: true })
  await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: touch })
  // (without it the page is told of a mouse, `pointer: fine`, whatever it's sent)
  if (touch) await call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 })
  await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] })
  const js = async code => {
    const r = await call('Runtime.evaluate', { expression: code, awaitPromise: true, returnByValue: true })
    if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }
  const mouse = (type, x, y, more = {}) => call('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1, ...more })
  const t = {
    call, js, said,
    on: (method, f) => heard.set(method, f),
    go: url => call('Page.navigate', { url }),
    click: async (x, y) => { await mouse('mouseMoved', x, y, { button: 'none' }); await mouse('mousePressed', x, y); await mouse('mouseReleased', x, y); await sleep(150) },
    wheel: (x, y, dy) => call('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY: dy }),
    type: text => call('Input.insertText', { text }),
    key: async (key, code = key, n = 0) => {
      const k = { key, code, windowsVirtualKeyCode: n }
      await call('Input.dispatchKeyEvent', { type: 'keyDown', ...k, ...(key === 'Enter' ? { text: '\r' } : {}) }); await call('Input.dispatchKeyEvent', { type: 'keyUp', ...k })
    },
    until: async (code, what, ms = 8000) => {
      ms *= Number(process.env.BAUDE_LONGER ?? 1)     // (a busy machine: rig.py's `longer`)
      for (const end = Date.now() + ms; Date.now() < end; await sleep(60)) if (await js(code)) return
      throw Error(`waited ${ms} ms for ${what}. Said: ${said.slice(-5).join(' | ')}`)
    },
    shot: async path => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, Buffer.from((await call('Page.captureScreenshot', { format: 'png' })).data, 'base64')) },
    // The controls the app names for screen readers, with where each is.
    named: () => js(`[...document.querySelectorAll('#access button, #access input, #access-overlay button')].filter(b => !b.dataset.offscreen).map(b => { const r = b.getBoundingClientRect(); return { name: b.getAttribute('aria-label') || b.placeholder || b.textContent, tag: b.tagName, x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2), w: Math.round(r.width), h: Math.round(r.height) } })`),
    see: async (name, ms = 8000) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(60)) if ((await t.named()).some(c => c.name?.includes(name))) return; throw Error(`waited for ${name}: ${(await t.named()).map(c => c.name).join(' | ').slice(0, 600)}. Said: ${said.slice(-4).join(' | ')}`) },
    press: async name => {
      const at = (await t.named()).find(c => c.name === name) ?? (await t.named()).find(c => c.name?.includes(name))
      if (!at) throw Error(`nothing named ${name}: ${(await t.named()).map(c => c.name).join(' | ').slice(0, 900)}`)
      await t.click(at.x, at.y)
    },
    // A chat's row, scrolled to in the list as it takes: the list only holds what's in sight.
    row: async name => {
      const side = async () => (await t.named()).find(c => c.name === name && c.x < 340 && c.y > 60 && c.y < height - 70)
      for (const end = Date.now() + 8000; Date.now() < end && !(await t.named()).some(c => c.name === 'Juniper' || c.name === name); await sleep(60));
      await t.wheel(120, height / 2, -20000); await sleep(150)
      for (let i = 0; i < 40; i++) { const c = await side(); if (c) return t.click(c.x, c.y); await t.wheel(120, height / 2, 250); await sleep(120) }
      throw Error(`no row "${name}" in the list: ${(await t.named()).map(c => c.name).join(' | ').slice(0, 600)}`)
    },
    done: async () => { ws.close(); end(); if (chrome.exitCode === null && chrome.signalCode === null) await new Promise(r => chrome.on('exit', r)); rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }) },
  }
  return t
}
