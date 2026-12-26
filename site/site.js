const $ = selector => document.querySelector(selector)
const root = document.documentElement
const systemTheme = matchMedia('(prefers-color-scheme: dark)')
const theme = $('.theme')

const shots = [...document.querySelectorAll('figure a')]
const viewer = $('#viewer')
let currentShot = 0

function showShot(index) {
  currentShot = (index + shots.length) % shots.length
  const shot = shots[currentShot].querySelector('img')
  viewer.querySelector('img').src = shot.src
  viewer.querySelector('img').alt = shot.alt
  viewer.querySelector('span').textContent = shot.alt
  if (!viewer.open) viewer.showModal()
}
shots.forEach((link, index) => {
  link.onclick = event => {
    if (event.metaKey || event.ctrlKey || event.shiftKey) return
    event.preventDefault()
    showShot(index)
  }
})
const [previous, next, closeViewer] = viewer.querySelectorAll('button')
previous.onclick = () => showShot(currentShot - 1)
next.onclick = () => showShot(currentShot + 1)
closeViewer.onclick = () => viewer.close()
viewer.onclick = event => { if (event.target === viewer) viewer.close() }
viewer.onkeydown = event => {
  if (event.key === 'ArrowLeft') previous.click()
  if (event.key === 'ArrowRight') next.click()
}

function renderTheme() {
  const mode = root.dataset.theme || (systemTheme.matches ? 'dark' : 'light')
  const dark = mode === 'dark'
  root.classList.toggle('dark', dark)
  for (const link of shots) {
    const src = link.getAttribute('href').replace(/-(dark|light)\.webp$/, '-' + mode + '.webp')
    link.href = src
    link.querySelector('img').src = src
  }
  if (viewer.open) showShot(currentShot)
  theme.querySelector('use').setAttribute('href', dark ? '#sun' : '#moon')
  theme.title = 'Switch to ' + (dark ? 'light' : 'dark') + ' mode'
  theme.setAttribute('aria-label', theme.title)
}
theme.onclick = () => {
  const mode = root.dataset.theme || (systemTheme.matches ? 'dark' : 'light')
  root.dataset.theme = mode === 'dark' ? 'light' : 'dark'
  try { localStorage.setItem('baude-theme', root.dataset.theme) } catch {}
  renderTheme()
}
systemTheme.onchange = renderTheme
renderTheme()

const motion = matchMedia('(prefers-reduced-motion: reduce)')
const playback = $('.playback')
const browser = $('.browser')
const cursor = $('.cursor')
const output = [...document.querySelectorAll('[data-step]')]
const build = $('.build')
const check = $('.check')

function reply(agent, calls, text, progress) {
  agent.classList.toggle('done', progress >= 1)
  agent.querySelector('.run span').textContent = calls + ' tool calls'
  agent.querySelector('.spinner').hidden = progress > 0
  agent.querySelector('.reply').textContent = text.slice(0, Math.max(0, Math.round(text.length * progress)))
}

// One timeline for both chats, the browser pointer and the test runner.
function render(t) {
  const step = Math.floor(t)
  reply(build, 3 + Math.min(step, 5),
    'The test passed. Running the program printed “hello from hello”.', (t - 9) / 2)
  reply(check, 2 + Math.floor(Math.min(step, 10) / 2),
    'The Terminal tab shows how to install Blood, create a project and run its tests.', (t - 10) / 2)
  if (step === lastStep) return
  lastStep = step
  browser.classList.toggle('reading', step >= 2)
  browser.classList.toggle('clicked', step >= 5)
  browser.classList.toggle('idle', step >= 12)
  cursor.className.baseVal = 'cursor ' + (step < 3 ? '' : step < 7 ? 'terminal' : 'instructions')
  $('.tests-pane').classList.toggle('idle', step >= 9)
  for (const row of output) {
    row.hidden = Number(row.dataset.step) > step
    row.classList.toggle('watch', Number(row.dataset.step) === Math.min(step, 9))
  }
}

let paused = motion.matches
let tick = paused ? 260 : 0
let lastStep = -1
let timer
function updatePlayback() {
  clearInterval(timer)
  root.classList.toggle('paused', paused)
  playback.querySelector('span').textContent = paused ? 'Play' : 'Pause'
  playback.querySelector('svg').innerHTML = paused ? '<path fill="currentColor" d="M6 4v16l13-8Z"/>' : '<path d="M8 5v14M16 5v14"/>'
  if (!paused && !document.hidden) {
    timer = setInterval(() => {
      tick = (tick + 1) % 310
      render(tick / 20)
    }, 50)
  }
}
playback.onclick = () => { paused = !paused; updatePlayback() }
motion.onchange = () => {
  paused = motion.matches
  if (paused) { tick = 260; render(tick / 20) }
  updatePlayback()
}
document.addEventListener('visibilitychange', updatePlayback)
render(tick / 20)
updatePlayback()

// Generate the session tree from the same headings that anchor the page.
const drawer = matchMedia('(max-width: 1179px)')
const sidebar = $('#sidebar')
const toggle = $('#toggle')
const search = sidebar.querySelector('input')
const tree = $('#tree')
const links = new Map()
const sections = [...document.querySelectorAll('[data-bot], [data-chat]')]
for (const section of sections) {
  const link = document.createElement('a')
  link.href = '#' + section.id
  link.textContent = section.dataset.bot || section.querySelector('h3').textContent
  if (section.dataset.bot) {
    tree.append(document.createElement('div'))
    link.className = 'bot'
    link.dataset.letter = link.textContent[0]
  }
  tree.lastElementChild.append(link)
  links.set(section, link)
}

function openContents(open) {
  root.classList.toggle('contents-open', open)
  toggle.setAttribute('aria-expanded', open)
  toggle.title = open ? 'Hide contents' : 'Show contents'
  sidebar.hidden = !open
  $('main').inert = open && drawer.matches
  if (open && drawer.matches) toggle.focus({preventScroll:true})
}
toggle.onclick = () => openContents(sidebar.hidden)
drawer.onchange = () => openContents(!drawer.matches)
openContents(!drawer.matches)

function filterTree() {
  const query = search.value.trim().toLowerCase()
  for (const group of tree.children) {
    const [bot, ...chats] = group.children
    const matched = bot.textContent.toLowerCase().includes(query)
    for (const chat of chats) {
      const section = document.getElementById(chat.hash.slice(1))
      chat.hidden = !matched && !section.textContent.toLowerCase().includes(query)
    }
    group.hidden = !matched && !chats.some(chat => !chat.hidden)
  }
  $('#empty').hidden = [...tree.children].some(group => !group.hidden)
}
search.oninput = filterTree
search.onkeydown = event => {
  if (event.key === 'Enter') {
    const first = tree.querySelector('div:not([hidden])')
    if (!first) return
    const bot = first.firstElementChild
    const match = bot.textContent.toLowerCase().includes(search.value.trim().toLowerCase())
    const link = match ? bot : first.querySelector('a:not(.bot):not([hidden])')
    link.focus()
    link.click()
  }
}
tree.onclick = event => {
  if (!event.target.closest('a')) return
  search.value = ''
  filterTree()
  if (drawer.matches) openContents(false)
}
document.addEventListener('pointerdown', event => {
  if (drawer.matches && !sidebar.hidden && !sidebar.contains(event.target) && !toggle.contains(event.target)) openContents(false)
})
document.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || viewer.open || sidebar.hidden) return
  if (search.value) {
    search.value = ''
    filterTree()
  } else {
    openContents(false)
    toggle.focus()
  }
})

let active
function highlight() {
  const bottom = scrollY + innerHeight >= root.scrollHeight - 2
  // Multiple headings can share the last scroll position on a tall screen.
  const target = document.getElementById(location.hash.slice(1))
  const pinned = bottom && links.has(target) && target.getBoundingClientRect().top >= -1
  const section = pinned ? target : bottom ? sections.at(-1) :
    sections.findLast(item => item.getBoundingClientRect().top <= 56)
  const link = links.get(section)
  if (!link || link === active) return
  active?.removeAttribute('aria-current')
  active = link
  active.setAttribute('aria-current', 'location')
  if (!sidebar.hidden && !search.value) {
    const row = active.getBoundingClientRect()
    const box = tree.getBoundingClientRect()
    if (row.bottom > box.bottom) tree.scrollTop += row.bottom - box.bottom
    if (row.top < box.top) tree.scrollTop -= box.top - row.top
  }
}
addEventListener('scroll', highlight, {passive:true})
addEventListener('resize', highlight)
addEventListener('hashchange', highlight)
highlight()
