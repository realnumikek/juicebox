// Opens every screen of the demo in both themes and makes sure that it shows what it should.
//
//   npm run demo:check            (after `npm run demo:build-web`)
//
// Needs Microsoft Edge, which every Windows PC has. Pictures land in the folder given by DEMO_OUT, and
// DEMO_SIZE=640x460 checks the smallest window instead of a normal one.

import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { preview } from 'vite'

const out = process.env.DEMO_OUT
if (out) mkdirSync(out, { recursive: true })
const [width, height] = (process.env.DEMO_SIZE ?? '1120x720').split('x').map(Number)
const only = process.argv.slice(2)

const site = await preview({ configFile: join(import.meta.dirname, 'vite.config.ts') })
const base = site.resolvedUrls.local[0].replace(/\/$/, '')
const profile = mkdtempSync(join(tmpdir(), 'juicebox-demo-'))
const edge = spawn(
  join(process.env['ProgramFiles(x86)'], 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
  ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--mute-audio', '--no-first-run', 'about:blank'],
  { stdio: 'ignore' },
)

async function devtools(path, method = 'GET') {
  for (let i = 0; ; i++) {
    try {
      // Edge picks a free port and writes it down, so that two checks can run at the same time.
      const port = readFileSync(join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]
      return await (await fetch(`http://127.0.0.1:${port}/json/${path}`, { method })).json()
    } catch (error) {
      if (i === 60) throw error
      await sleep(150)
    }
  }
}

class Tab {
  async open() {
    this.target = await devtools('new?about:blank', 'PUT')
    this.socket = new WebSocket(this.target.webSocketDebuggerUrl)
    await new Promise((ready) => (this.socket.onopen = ready))
    this.next = 1
    this.waiting = new Map()
    this.problems = []
    this.socket.onmessage = ({ data }) => {
      const message = JSON.parse(data)
      if (message.id) return this.waiting.get(message.id)?.(message)
      if (message.method === 'Runtime.exceptionThrown') this.problems.push(message.params.exceptionDetails.exception?.description ?? 'exception')
      if (message.method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(message.params.type)) {
        this.problems.push(message.params.args.map((a) => a.value ?? a.description).join(' '))
      }
      if (message.method === 'Log.entryAdded' && message.params.entry.level === 'error') this.problems.push(`${message.params.entry.text} ${message.params.entry.url ?? ''}`)
    }
    for (const domain of ['Page', 'Runtime', 'Log']) await this.call(`${domain}.enable`)
    // Several tabs at once: without this, all but one count as hidden and never get scroll events.
    await this.call('Emulation.setFocusEmulationEnabled', { enabled: true })
    await this.call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false })
    return this
  }

  call(method, params = {}) {
    const id = this.next++
    return new Promise((resolve, reject) => {
      this.waiting.set(id, ({ result, error }) => (error ? reject(new Error(error.message)) : resolve(result)))
      this.socket.send(JSON.stringify({ id, method, params }))
    })
  }

  async value(expression) {
    return (await this.call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })).result.value
  }

  async show(id, theme) {
    this.problems = []
    await this.call('Page.navigate', { url: `${base}/scene.html?quiet&id=${id}&theme=${theme}` })
    let state
    for (let i = 0; i < 120 && !state; i++) {
      await sleep(80)
      state = await this.value(`location.search.includes('id=${id}&theme=${theme}') ? window.__scene : ''`).catch(() => '')
    }
    // Popovers and videos need a moment to settle before the picture.
    await sleep(450)
    if (out) {
      const { data } = await this.call('Page.captureScreenshot', { format: 'jpeg', quality: 80 })
      writeFileSync(join(out, `${theme}-${id}.jpg`), Buffer.from(data, 'base64'))
    }
    const problems = [...new Set(this.problems)]
    if (state !== 'ok') problems.unshift(state || 'never got ready')
    return problems
  }
}

let failed = 0
try {
  const list = await new Tab().open()
  await list.call('Page.navigate', { url: `${base}/index.html` })
  let ids = []
  for (let i = 0; i < 60 && ids.length < 2; i++) {
    await sleep(100)
    ids = (await list.value(`[...document.querySelectorAll('[data-scene]')].map((b) => b.dataset.scene)`)) ?? []
  }
  const jobs = ids.filter((id) => id !== 'icon' && (!only.length || only.includes(id))).flatMap((id) => [[id, 'dark'], [id, 'light']])
  const total = jobs.length
  await Promise.all(
    Array.from({ length: 5 }, async () => {
      const tab = await new Tab().open()
      for (let job; (job = jobs.shift()); ) {
        const problems = await tab.show(...job)
        if (!problems.length) continue
        failed++
        console.log(`FAILED ${job.join(', ')}\n  ${problems.join('\n  ')}`)
      }
    }),
  )
  console.log(failed ? `${failed} of ${total} screens have a problem` : `all ${total} screens show up without errors`)
  if (!total) failed = 1
} finally {
  edge.kill()
  await site.close()
  await sleep(600)
  rmSync(profile, { recursive: true, force: true, maxRetries: 8, retryDelay: 250 })
}
process.exit(failed ? 1 : 0)
