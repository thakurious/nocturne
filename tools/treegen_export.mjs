#!/usr/bin/env node
// Drive TreeGen Studio (ProcThreeTree) headlessly and offline to export one plant.
//
//   node tools/treegen_export.mjs --plant "English Oak" --out <dir> [--seed N] [--variant dead]
//   node tools/treegen_export.mjs --list
//
// The page is opened from the local clone via file://; every request that is not
// file:, data: or blob: is aborted and reported. Downloads are captured by
// intercepting URL.createObjectURL and HTMLAnchorElement.click so exact bytes are saved.

import { createRequire } from 'node:module'
import { mkdirSync, writeFileSync, readFileSync, existsSync, statSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
const SCRATCH = '/data/kestrel-scratch/w4-W7'
const DRIVER_DIR = join(SCRATCH, 'driver')
const REPO = process.env.TREEGEN_REPO || join(SCRATCH, 'ProcThreeTree')
const require = createRequire(join(DRIVER_DIR, 'package.json'))
const puppeteer = require('puppeteer-core')

const DEFAULT_ACTIONS = [
  'glb',
  'gltf',
  'bundle',
  'maps',
  'atlas',
  'engine',
  'nanite',
  'shaderWind',
  'ptt',
  'leafTransforms',
  'obj',
  'objFile',
  'fbx',
  'ply',
  'stl',
  'usdz',
]

function parseArgs(argv) {
  const args = { list: false, actions: DEFAULT_ACTIONS }
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (a === '--list') args.list = true
    else if (a === '--help' || a === '-h') args.help = true
    else if (a === '--plant') args.plant = argv[++i]
    else if (a === '--out') args.out = argv[++i]
    else if (a === '--seed') args.seed = Number(argv[++i])
    else if (a === '--variant') args.variant = argv[++i]
    else if (a === '--actions') args.actions = argv[++i].split(',').filter(Boolean)
    else if (a === '--page') args.page = argv[++i]
    else if (a === '--profile') args.profile = argv[++i]
    else throw Error('Unknown argument ' + a)
  }
  return args
}

function findPage(args) {
  const candidates = [
    args.page,
    process.env.TREEGEN_PAGE,
    join(REPO, 'index.html'),
    join(REPO, 'dist', 'TreeGen.html'),
    join(REPO, 'TreeGen.html'),
  ].filter(Boolean)
  for (const c of candidates) if (existsSync(c)) return c
  throw Error('No offline page found; looked at ' + candidates.join(', '))
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms))
}

const args = parseArgs(process.argv.slice(2))
if (args.help || (!args.list && (!args.plant || !args.out))) {
  console.error('Usage: node tools/treegen_export.mjs --plant <name> --out <dir> [--seed N] [--variant v]')
  console.error('       node tools/treegen_export.mjs --list')
  process.exit(args.help ? 0 : 2)
}
if (!args.list && args.seed !== undefined && !Number.isInteger(args.seed)) {
  console.error('--seed must be an integer')
  process.exit(2)
}

const pagePath = findPage(args)
const profileRoot = args.profile || join(SCRATCH, 'profile')
mkdirSync(profileRoot, { recursive: true })
const profile = join(profileRoot, 'run-' + process.pid + '-' + Date.now())
mkdirSync(profile, { recursive: true })

const blocked = []
const consoleErrors = []
const t0 = Date.now()
let browser
try {
  browser = await puppeteer.launch({
    executablePath: '/usr/bin/chromium',
    headless: true,
    userDataDir: profile,
    args: [
      '--headless=new',
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
      '--disable-dev-shm-usage',
      '--no-first-run',
      '--no-sandbox',
      '--disable-background-networking',
      '--disable-component-update',
      '--disable-sync',
      '--no-default-browser-check',
      '--disable-features=Translate,MediaRouter,OptimizationHints',
    ],
  })
  const page = await browser.newPage()
  await page.setViewport({ width: 1440, height: 900 })
  await page.setRequestInterception(true)
  page.on('request', (req) => {
    const url = req.url()
    if (url.startsWith('file:') || url.startsWith('data:') || url.startsWith('blob:')) req.continue()
    else {
      if (!blocked.includes(url)) blocked.push(url)
      req.abort()
    }
  })
  page.on('console', (msg) => {
    if (msg.type() === 'error') consoleErrors.push(msg.text())
  })
  page.on('pageerror', (err) => consoleErrors.push('pageerror: ' + err.message))

  const query = args.list
    ? ''
    : '?species=' + encodeURIComponent(args.plant) +
      (args.seed !== undefined ? '&seed=' + args.seed : '')
  await page.goto(pathToFileURL(pagePath).href + query, { waitUntil: 'load', timeout: 180000 })
  await page.waitForFunction(
    () =>
      !!window.treeGenStudio &&
      !!document.getElementById('busy') &&
      document.getElementById('busy').hidden &&
      window.treeGenStudio.list().length > 0,
    { timeout: 240000, polling: 100 },
  )

  if (args.list) {
    const all = []
    let offset = 0
    let total = Infinity
    while (offset < total) {
      const res = await page.evaluate(
        (o) => window.treeGenStudio.call('treegen_search', { limit: 30, offset: o }),
        offset,
      )
      total = res.total
      all.push(...res.assets)
      if (!res.assets.length) break
      offset += res.assets.length
    }
    for (const a of all) {
      console.log(JSON.stringify({ id: a.id, name: a.name, kind: a.kind, botanicalName: a.botanicalName }))
    }
    await browser.close()
    browser = null
    process.exit(0)
  }

  if (args.variant) {
    await page.evaluate(async (variant) => {
      await window.treeGenStudio.call('treegen_edit', { variant })
    }, args.variant)
  }
  const state = await page.evaluate(() => window.treeGenStudio.call('treegen_state'))
  const actualSpecies = state.model.species
  const actualSeed = state.model.seed
  if (actualSpecies !== args.plant) {
    throw Error('Page selected ' + JSON.stringify(actualSpecies) + ' instead of ' + JSON.stringify(args.plant))
  }

  mkdirSync(args.out, { recursive: true })

  // Capture downloads by intercepting the Blob URL and anchor click used by editor/export.js.
  await page.evaluate(() => {
    if (window.__tgCapture) return
    const cap = (window.__tgCapture = { items: [], pending: new Map() })
    const origCreate = URL.createObjectURL.bind(URL)
    URL.createObjectURL = (obj) => {
      const url = origCreate(obj)
      if (obj instanceof Blob) cap.pending.set(url, obj)
      return url
    }
    const origClick = HTMLAnchorElement.prototype.click
    HTMLAnchorElement.prototype.click = function () {
      if (this.download && cap.pending.has(this.href)) {
        cap.items.push({ name: this.download, blob: cap.pending.get(this.href) })
        cap.pending.delete(this.href)
        return
      }
      return origClick.call(this)
    }
  })

  async function readBlobToFile(index, dest) {
    const meta = await page.evaluate((i) => {
      const it = window.__tgCapture.items[i]
      return { name: it.name, size: it.blob.size }
    }, index)
    const hash = createHash('sha256')
    const fd = []
    const chunk = 4 * 1024 * 1024
    let written = 0
    const out = []
    for (let start = 0; start < meta.size; start += chunk) {
      const end = Math.min(meta.size, start + chunk)
      const b64 = await page.evaluate(
        async (i, s, e) => {
          const buf = new Uint8Array(await window.__tgCapture.items[i].blob.slice(s, e).arrayBuffer())
          let str = ''
          const step = 0x8000
          for (let k = 0; k < buf.length; k += step)
            str += String.fromCharCode.apply(null, buf.subarray(k, k + step))
          return btoa(str)
        },
        index,
        start,
        end,
      )
      const bytes = Buffer.from(b64, 'base64')
      hash.update(bytes)
      out.push(bytes)
      written += bytes.length
    }
    if (written !== meta.size) throw Error('Blob transfer size mismatch for ' + meta.name)
    writeFileSync(dest, Buffer.concat(out))
    await page.evaluate((i) => {
      window.__tgCapture.items[i].blob = null
      window.__tgCapture.items.splice(i, 1)
    }, index)
    return { name: meta.name, bytes: meta.size, sha256: hash.digest('hex') }
  }

  const files = []
  const skipped = []
  const failed = []

  async function runExport(action) {
    const beforeItems = await page.evaluate(() => window.__tgCapture.items.length)
    const startedAt = Date.now()
    const info = await page.evaluate((id) => {
      const b = document.getElementById(id)
      if (!b) return { ok: false, reason: 'missing button #' + id }
      if (b.disabled) return { ok: false, disabled: true, reason: 'button #' + id + ' is disabled' }
      const toast = document.getElementById('toast')
      if (toast) {
        toast.hidden = true
        toast.textContent = ''
      }
      b.click()
      return { ok: true }
    }, action)
    if (!info.ok) {
      if (info.disabled) skipped.push({ action, reason: info.reason })
      else failed.push({ action, error: info.reason })
      return
    }
    let capturedAt = null
    let errorText = null
    let sawInert = false
    const deadline = Date.now() + 420000
    while (Date.now() < deadline) {
      const st = await page.evaluate(() => {
        const toast = document.getElementById('toast')
        return {
          items: window.__tgCapture.items.length,
          inert: document.body.inert,
          toast: toast ? toast.textContent : '',
          toastHidden: toast ? toast.hidden : true,
          busy: !document.getElementById('busy')?.hidden,
        }
      })
      if (st.inert) sawInert = true
      if (st.items > beforeItems) {
        if (!st.inert && !st.busy) {
          capturedAt = { items: st.items }
          break
        }
      }
      if (!st.toastHidden && st.toast.startsWith('Export failed')) {
        errorText = st.toast
        if (!st.inert) break
      }
      if (sawInert && !st.inert && !st.busy && st.items <= beforeItems && !errorText) {
        // Give the download call a moment if it runs after the finally block.
        await sleep(300)
        const again = await page.evaluate(() => window.__tgCapture.items.length)
        if (again > beforeItems) {
          capturedAt = { items: again }
        } else {
          errorText = 'export finished without a download'
        }
        break
      }
      await sleep(100)
    }
    if (!capturedAt) {
      failed.push({
        action,
        error: errorText || 'timed out after ' + Math.round((Date.now() - startedAt) / 1000) + ' s',
      })
      return
    }
    const index = beforeItems
    const meta = await page.evaluate((i) => ({
      name: window.__tgCapture.items[i].name,
      size: window.__tgCapture.items[i].blob.size,
    }), index)
    const dest = join(args.out, meta.name)
    const written = await readBlobToFile(index, dest)
    written.action = action
    written.seconds = (Date.now() - startedAt) / 1000
    files.push(written)
  }

  for (const action of args.actions) await runExport(action)

  const result = {
    plant: actualSpecies,
    seed: actualSeed,
    variant: args.variant || null,
    page: pagePath,
    seconds: Number(((Date.now() - t0) / 1000).toFixed(2)),
    files,
    skipped,
    failed,
    consoleErrors,
    blockedRequests: blocked,
  }
  console.log(JSON.stringify(result))
  await browser.close()
  browser = null
  process.exit(failed.length ? 1 : 0)
} catch (err) {
  if (browser) {
    try {
      await browser.close()
    } catch {}
  }
  console.error(JSON.stringify({ error: String(err && err.stack ? err.stack : err), blockedRequests: blocked, consoleErrors }))
  process.exit(1)
}
