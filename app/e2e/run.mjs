// End-to-end test: a real server and two copies of the real app, driven like a person would.
//
//   npm run e2e            (after `npx tauri build --debug --no-bundle` and `cargo build`)
//
// Uses a fake microphone and stays silent. The windows it opens close by themselves. Pictures of
// each step land in the folder given by E2E_OUT, or a temporary one.

import { execFileSync, spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { createSocket } from 'node:dgram'
import { createHash } from 'node:crypto'
import { createServer as createWebServer } from 'node:http'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { crc32, deflateSync } from 'node:zlib'

const target = process.env.CARGO_TARGET_DIR ?? join(process.env.USERPROFILE, '.juicebox-build', 'target')
const build = process.env.E2E_BUILD ?? 'debug'
const work = mkdtempSync(join(tmpdir(), 'juicebox-e2e-'))
const out = process.env.E2E_OUT ?? join(work, 'shots')
mkdirSync(out, { recursive: true })

const started = performance.now()
const log = (text) => console.log(`${((performance.now() - started) / 1000).toFixed(1).padStart(6)}s  ${text}`)

function check(condition, text) {
  if (!condition) throw new Error(`FAILED: ${text}`)
  log(`ok  ${text}`)
}

async function until(what, probe, timeout = 12_000) {
  const end = performance.now() + timeout
  let last
  while (performance.now() < end) {
    try {
      last = await probe()
      if (last) return last
    } catch (error) {
      last = error
    }
    await sleep(100)
  }
  throw new Error(`Timed out waiting for ${what} (last: ${last?.message ?? JSON.stringify(last)})`)
}

/** A port that is free for TCP and UDP on all addresses. Windows keeps some ranges for itself. */
async function freePort() {
  for (;;) {
    const tcp = createServer()
    const udp = createSocket({ type: 'udp6' })
    try {
      const port = await new Promise((resolve, reject) => tcp.once('error', reject).listen(0, '::', () => resolve(tcp.address().port)))
      await new Promise((resolve, reject) => udp.once('error', reject).bind(port, '::', resolve))
      return port
    } catch {
      // Try another one.
    } finally {
      await Promise.all([tcp, udp].map((s) => new Promise((done) => { try { s.close(done) } catch { done() } })))
    }
  }
}

// ---- a stand-in for Discord ----------------------------------------------------------------

// With E2E_DISCORD=1 the app already knows its server, and people sign in with Discord. Alice runs the
// server, and Bob gets in because he is on her Discord server. Without it, they paste links and choose
// passwords.
const discord = process.env.E2E_DISCORD && {
  /** What the next person does on Discord's page: approve, decline, or leave it open. */
  answer: 'approve',
  codes: new Map(),
  people: {
    alice: { id: '200000000000000001', username: 'alice_agren', global_name: 'Alice Ågren', avatar: null },
    bob: { id: '200000000000000002', username: 'bob', global_name: 'Bob', avatar: 'abc123' },
  },
}

function png(size, [r, g, b]) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data])
    const frame = Buffer.alloc(body.length + 8)
    frame.writeUInt32BE(data.length)
    body.copy(frame, 4)
    frame.writeUInt32BE(crc32(body), body.length + 4)
    return frame
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(size)
  header.writeUInt32BE(size, 4)
  header.set([8, 2], 8)
  const row = Buffer.from([0, ...Array(size).fill([r, g, b]).flat()])
  const pixels = deflateSync(Buffer.concat(Array(size).fill(row)))
  return Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', header), chunk('IDAT', pixels), chunk('IEND', Buffer.alloc(0))])
}

if (discord) {
  const web = createWebServer(async (request, response) => {
    const url = new URL(request.url, 'http://discord')
    const json = (status, body) => response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body))
    const [, person] = /^\/(\w+)\/oauth2\/authorize$/.exec(url.pathname) ?? []
    if (person) {
      discord.asked = Object.fromEntries(url.searchParams)
      if (discord.answer === 'leave') return response.end('Do you want to allow this?')
      const back = new URL(discord.asked.redirect_uri)
      back.searchParams.set('state', discord.asked.state)
      if (discord.answer === 'decline') back.searchParams.set('error', 'access_denied')
      else {
        const code = `code${discord.codes.size}`
        discord.codes.set(code, { person, challenge: discord.asked.code_challenge })
        back.searchParams.set('code', code)
      }
      return response.writeHead(302, { location: back.href }).end()
    }
    if (url.pathname === '/api/oauth2/token') {
      let text = ''
      for await (const part of request) text += part
      const form = new URLSearchParams(text)
      const grant = discord.codes.get(form.get('code'))
      discord.codes.set(form.get('code'), null)
      const proof = createHash('sha256').update(form.get('code_verifier') ?? '').digest('base64url')
      return grant?.challenge === proof ? json(200, { access_token: grant.person }) : json(400, { error: 'invalid_grant' })
    }
    if (url.pathname === '/api/users/@me') return json(200, discord.people[request.headers.authorization.slice(7)])
    if (url.pathname === '/api/users/@me/guilds/300000000000000001/member') {
      return request.headers.authorization === 'Bearer bob' ? json(200, { nick: null, roles: [] }) : json(404, { code: 10004 })
    }
    if (url.pathname.startsWith('/cdn/')) return response.end(png(64, [255, 165, 0]))
    response.writeHead(404).end()
  })
  await new Promise((ready) => web.listen(0, '127.0.0.1', ready))
  discord.base = `http://127.0.0.1:${web.address().port}`
}

// ---- the server ----------------------------------------------------------------------------

// With E2E_WSL=Ubuntu-24.04 the Linux build from scripts/release.ps1 runs inside that WSL distribution,
// which makes it a different machine as far as the network is concerned.
const wsl = process.env.E2E_WSL
const inLinux = (path) => `/mnt/${path[0].toLowerCase()}${path.slice(2).replaceAll('\\', '/')}`
const linux = (...args) => execFileSync('wsl.exe', ['-d', wsl, '-e', ...args], { encoding: 'utf8' }).trim()
const linuxData = `/tmp/juicebox-e2e-${process.pid}`

const port = await freePort()
const config = join(work, 'juicebox.toml')
const host = wsl ? linux('hostname', '-I').split(' ')[0] : '127.0.0.1'
const data = wsl ? linuxData : join(work, 'data')
writeFileSync(config, `port = ${port}\ndata_dir = '${data}'\npublic_host = "${host}"\n${
  discord ? `discord_client_id = "139444103933014847"\ndiscord_server_id = "300000000000000001"\ndiscord_owner_id = "${discord.people.alice.id}"\ndiscord_api = "${discord.base}/api"\ndiscord_cdn = "${discord.base}/cdn"\n` : ''
}`)

function stopServer() {
  if (wsl) linux('sh', '-c', `pkill -f '[j]uicebox-server --config ${inLinux(config)}' || true`)
  server.kill()
}

function startServer() {
  const linuxServer = join(process.env.USERPROFILE, '.juicebox-build', 'target-linux', 'x86_64-unknown-linux-musl', 'release', 'juicebox-server')
  const [program, args] = wsl
    ? ['wsl.exe', ['-d', wsl, '-e', inLinux(linuxServer), '--config', inLinux(config)]]
    : [join(target, build, 'juicebox-server.exe'), ['--config', config]]
  const child = spawn(program, args, { env: { RUST_LOG: 'info,juicebox_server=debug,str0m=error,is=error', ...process.env, NO_COLOR: '1' } })
  child.output = ''
  child.stdout.on('data', (data) => (child.output += data))
  child.stderr.on('data', (data) => (child.output += data))
  return child
}

// ---- the app, over the DevTools protocol ---------------------------------------------------

/** Runs before the app's own code: exposes connections for inspection, and keeps the test away
 *  from the real clipboard. */
const HOOKS = `
  window.__pcs = []
  window.__toasts = []
  new MutationObserver((changes) => {
    for (const { addedNodes } of changes) for (const node of addedNodes) {
      if (node.classList?.contains('toast')) window.__toasts.push(node.innerText)
    }
  }).observe(document, { childList: true, subtree: true })
  window.RTCPeerConnection = class extends RTCPeerConnection {
    constructor(...args) { super(...args); window.__pcs.push(this) }
    setLocalDescription(d) { window.__offer = d.sdp; return super.setLocalDescription(d) }
    setRemoteDescription(d) {
      window.__answer = d.sdp
      // Pretends that a firewall swallows everything sent to the server's UDP port.
      if (window.__blocked) d = { ...d, sdp: d.sdp.replace(/(a=candidate:.* udp \\d+ \\S+) \\d+ /g, '$1 9 ') }
      return super.setRemoteDescription(d)
    }
  }
  window.__capture = []
  const capture = navigator.mediaDevices.getDisplayMedia.bind(navigator.mediaDevices)
  navigator.mediaDevices.getDisplayMedia = async (options) => {
    const note = (text) => window.__capture.push(Math.round(performance.now()) + ' ' + text)
    note('asked, focused: ' + document.hasFocus() + ', active: ' + navigator.userActivation.isActive)
    try {
      const stream = await capture(options)
      for (const track of stream.getTracks()) {
        note('got ' + track.kind + ' ' + JSON.stringify(track.getSettings()))
        track.addEventListener('ended', () => note(track.kind + ' ended by the system'))
        const stop = track.stop.bind(track)
        track.stop = () => { note(track.kind + ' stopped by the app ' + new Error().stack.split('\\n').slice(2, 5).join(' < ')); stop() }
      }
      return stream
    } catch (error) { note(error.name + ': ' + error.message); throw error }
  }
  window.__copied = ''
  navigator.clipboard.writeText = async (text) => { window.__copied = text }
  window.__inbound = async (kind) => {
    const pc = window.__pcs.findLast((pc) => pc.connectionState === 'connected')
    if (!pc) return []
    const stats = [...(await pc.getStats()).values()]
    return stats.filter((s) => s.type === 'inbound-rtp' && s.kind === kind && s.packetsReceived > 0)
      .map((s) => ({ ...s, codec: stats.find((c) => c.id === s.codecId)?.mimeType }))
      // Unused video lines carry bandwidth probes, so the one with pictures goes first.
      .sort((a, b) => (b.framesDecoded ?? 0) - (a.framesDecoded ?? 0))
  }
`

const CALL_REPORT = `Promise.all(window.__pcs.map(async (pc) => {
  const stats = [...(await pc.getStats()).values()]
  return {
    connection: pc.connectionState, ice: pc.iceConnectionState, signaling: pc.signalingState,
    dtls: stats.find((s) => s.type === 'transport')?.dtlsState,
    video: stats.filter((s) => /bound-rtp$/.test(s.type) && s.kind === 'video' && (s.packetsSent || s.packetsReceived || s.active))
      .map(({ type, packetsSent, packetsReceived, framesEncoded, keyFramesEncoded, framesDecoded, framesDropped, pliCount, nackCount,
        encoderImplementation, qualityLimitationReason, targetBitrate, frameWidth, frameHeight, framesPerSecond, active }) =>
        ({ type, packetsSent, packetsReceived, framesEncoded, keyFramesEncoded, framesDecoded, framesDropped, pliCount, nackCount,
          encoderImplementation, qualityLimitationReason, targetBitrate, frameWidth, frameHeight, framesPerSecond, active })),
    source: stats.filter((s) => s.type === 'media-source' && s.kind === 'video').map(({ frames, framesPerSecond }) => ({ frames, framesPerSecond })),
    candidates: stats.filter((s) => /-candidate$/.test(s.type)).map((s) => s.type + ' ' + s.protocol + ' ' + s.address + ':' + s.port),
    pairs: stats.filter((s) => s.type === 'candidate-pair').map((s) => [s.state, s.requestsSent, s.responsesReceived].join('/')),
    answer: pc.remoteDescription?.sdp.split('\\r\\n').filter((l) => /ice-|candidate|setup|group/.test(l)).slice(0, 8),
  }
}))`

class App {
  constructor(name) {
    this.name = name
    this.next = 1
    this.waiting = new Map()
    this.problems = []
  }

  async launch() {
    const debugPort = await freePort()
    this.child = spawn(join(target, build, 'juicebox.exe'), ['--profile', `e2e${this.name}`], {
      env: {
        ...process.env,
        // Never the real server that this copy may have been built for.
        JUICEBOX_SERVER: discord ? link : '',
        ...(discord && { JUICEBOX_DISCORD: `${discord.base}/${this.name}` }),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: [
          `--remote-debugging-port=${debugPort}`, '--use-fake-device-for-media-stream', '--mute-audio',
          // The two windows cover each other, and Windows would freeze the one below.
          '--disable-backgrounding-occluded-windows',
          // Alice shares Bob's window. An app that captures itself tends to freeze.
          `--auto-select-window-capture-source-by-title="juicebox (e2e${this.name === 'alice' ? 'bob' : 'alice'})"`,
          '--autoplay-policy=no-user-gesture-required',
        ].join(' '),
      },
      stdio: 'inherit',
    })
    const page = await until(`${this.name}'s window`, async () => {
      const pages = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json()
      return pages.find((p) => p.type === 'page' && p.url.includes('tauri.localhost'))
    })
    this.socket = new WebSocket(page.webSocketDebuggerUrl)
    await new Promise((resolve, reject) => ((this.socket.onopen = resolve), (this.socket.onerror = reject)))
    this.socket.onmessage = ({ data }) => {
      const message = JSON.parse(data)
      this.waiting.get(message.id)?.(message)
      this.waiting.delete(message.id)
      if (message.method === 'Runtime.exceptionThrown') {
        const { exception, text } = message.params.exceptionDetails
        this.problems.push(exception?.description ?? text)
      }
      if (message.method === 'Log.entryAdded' && message.params.entry.level === 'error') {
        this.problems.push(`${message.params.entry.text} ${message.params.entry.url ?? ''}`)
      }
    }
    for (const domain of ['Page', 'Runtime', 'Log']) await this.call(`${domain}.enable`)
    // Reloading before the first load is done would leave the page blank.
    await this.see('main, .shell')
    await this.call('Page.addScriptToEvaluateOnNewDocument', { source: HOOKS })
    await this.call('Page.reload')
    await until('the hooks', () => this.eval('!!window.__pcs'))
    await this.see('main, .shell')
  }

  call(method, params = {}) {
    const id = this.next++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${this.name}'s page didn't answer ${method}`)), 10_000)
      this.waiting.set(id, ({ result, error }) => {
        clearTimeout(timer)
        if (error) reject(new Error(error.message))
        else resolve(result)
      })
      this.socket.send(JSON.stringify({ id, method, params }))
    })
  }

  async eval(expression) {
    const options = { awaitPromise: true, returnByValue: true, userGesture: true }
    const { result, exceptionDetails } = await this.call('Runtime.evaluate', { expression, ...options })
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text)
    return result.value
  }

  see(selector, timeout) {
    return until(`${selector} (${this.name})`, () => this.eval(`!!document.querySelector(${JSON.stringify(selector)})`), timeout)
  }

  /** Waits until the page shows this text somewhere. */
  read(text, timeout) {
    return until(`"${text}" (${this.name})`, () => this.eval(`document.body.innerText.includes(${JSON.stringify(text)})`), timeout)
  }

  /** Clicks the last visible button or link with this label or text. */
  async click(label) {
    for (let attempt = 1; ; attempt++) {
      const point = await until(`button "${label}" (${this.name})`, () =>
        this.eval(`(() => {
          const wanted = ${JSON.stringify(label)}
          const all = [...document.querySelectorAll('button, a, summary')]
          const found = all.filter((e) => e.checkVisibility() && !e.disabled &&
            (e.getAttribute('aria-label') === wanted || e.innerText.trim() === wanted || e.title === wanted)).at(-1)
          if (!found) return null
          found.scrollIntoView({ block: 'nearest' })
          window.__clicked = false
          addEventListener('pointerdown', () => (window.__clicked = true), { capture: true, once: true })
          const { x, y, width, height } = found.getBoundingClientRect()
          return { x: x + width / 2, y: y + height / 2 }
        })()`),
      )
      const mouse = { ...point, button: 'left', clickCount: 1 }
      await this.call('Input.dispatchMouseEvent', { type: 'mouseMoved', ...point })
      await this.call('Input.dispatchMouseEvent', { type: 'mousePressed', ...mouse })
      await this.call('Input.dispatchMouseEvent', { type: 'mouseReleased', ...mouse })
      // Chromium drops input while a page hasn't painted yet. That says nothing about the app.
      if (await this.eval('window.__clicked')) return
      if (attempt === 5) throw new Error(`Clicks on "${label}" never reached ${this.name}'s page`)
      log(`note: a click on "${label}" got lost, trying again`)
      await sleep(300)
    }
  }

  async fill(label, text) {
    await until(`field "${label}" (${this.name})`, () =>
      this.eval(`(() => {
        const field = [...document.querySelectorAll('.field')].find((f) => f.innerText.startsWith(${JSON.stringify(label)}))
        const input = field?.querySelector('input') ?? document.querySelector('[aria-label=${JSON.stringify(label)}]')
        input?.focus(); input?.select?.()
        return !!input && document.activeElement === input
      })()`),
    )
    await this.call('Input.insertText', { text })
  }

  async key(key, code = key, windowsVirtualKeyCode = 0) {
    const event = { key, code, windowsVirtualKeyCode, text: key === 'Enter' ? '\r' : undefined }
    await this.call('Input.dispatchKeyEvent', { type: 'keyDown', ...event })
    await this.call('Input.dispatchKeyEvent', { type: 'keyUp', ...event })
  }

  async say(channel, text) {
    await this.fill(`Message ${channel}`, text)
    await this.key('Enter', 'Enter', 13)
  }

  async shot(name) {
    const { data } = await this.call('Page.captureScreenshot', { format: 'png' })
    writeFileSync(join(out, `${name}.png`), Buffer.from(data, 'base64'))
  }

  async close() {
    // Signing out also removes this profile's entry from the Windows Credential Manager.
    try {
      await this.click('Settings')
      await this.click('Sign out')
      await this.read(discord ? 'nothing else. It can' : 'Paste your invite link', 8000)
    } catch (error) {
      log(`note: ${this.name} couldn't sign out (${error.message})`)
    }
    this.kill()
  }

  kill() {
    this.child?.kill()
  }
}

/** Presses a key for the whole system, like a hand on the keyboard. */
function holdKey(code, ms) {
  const script = `
    $keys = Add-Type -Name Keys -PassThru -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, IntPtr extra);'
    $keys::keybd_event(${code}, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds ${ms}
    $keys::keybd_event(${code}, 0, 2, [IntPtr]::Zero)`
  return new Promise((done) => spawn('powershell.exe', ['-NoProfile', '-Command', script]).on('exit', done))
}

// ---- the story -----------------------------------------------------------------------------

let server = startServer()
process.on('exit', () => [alice.child, bob.child, server].forEach((child) => child?.kill()))
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => process.exit(1))
const alice = new App('alice')
const bob = new App('bob')
let failure, link

try {
  link = await until('the owner link', () => /juicebox:\/\/\S+/.exec(server.output)?.[0])
  await Promise.all([alice.launch(), bob.launch()])

  // Joining
  await alice.shot('0-start')
  if (discord) {
    // Nothing to paste: the button is there as soon as the server answers
    await alice.read('nothing else. It can')
    await sleep(1200)
    await alice.shot('1-join')
    // Changing your mind in the app, and then on Discord
    discord.answer = 'leave'
    await alice.click('Continue with Discord')
    await alice.read('Continue in your browser')
    await alice.shot('1b-waiting')
    await alice.click('Cancel')
    await alice.read('Continue with Discord')
    check(!(await alice.eval(`!!document.querySelector('.error')`)), 'cancelling goes back without a fuss')
    discord.answer = 'decline'
    await alice.click('Continue with Discord')
    await alice.read('You cancelled signing in on Discord')
    check(discord.asked.scope === 'identify guilds.members.read' && discord.asked.code_challenge_method === 'S256', 'Discord is asked for name, picture and membership only')
    // Someone else's website trying to slip in an answer of its own
    discord.answer = 'leave'
    await alice.click('Continue with Discord')
    await alice.read('Continue in your browser')
    const forged = await until('the waiting app', () => fetch('http://127.0.0.1:47613/callback?code=evil&state=guess'))
    // Read to the end: the page has to arrive complete, and Node trips over replies left half read.
    const page = await forged.text()
    check(forged.status === 404 && page.trimEnd().endsWith('</html>'), 'answers that nobody asked for are ignored')
    await alice.click('Cancel')
    discord.answer = 'approve'
    await alice.click('Continue with Discord')
  } else {
    await alice.fill('Link', 'https://example.com')
    await alice.click('Continue')
    await alice.read("That isn't a juicebox link")
    await alice.fill('Link', link)
    await alice.click('Continue')
    await alice.fill('Your name', 'Alice Ågren')
    await sleep(1200) // for the logo to light up
    await alice.shot('1-join')
    await alice.fill('Password', 'password123')
    await alice.click('Join')
  }
  await alice.read('Write the first message', 20_000)
  check(true, discord ? 'the owner gets in without any link' : 'the owner can join with the first link')

  if (discord) await bob.click('Continue with Discord')
  else {
    await alice.click('Invite someone to seat 2')
    await alice.click('Copy a new link')
    const invite = await until('the invite', () => alice.eval('window.__copied'))
    await alice.key('Escape', 'Escape', 27)
    await bob.fill('Link', invite)
    await bob.click('Continue')
    await bob.fill('Your name', 'Bob')
    await bob.fill('Password', 'password123')
    await bob.click('Join')
  }
  await bob.see('.composer')
  await alice.see('[aria-label^="Bob, online"]')
  check(true, discord ? 'a friend from the Discord server gets in the same way' : 'a friend can join with an invite and shows up at once')

  if (discord) {
    await until("Bob's Discord picture", () => alice.eval(`document.querySelector('[aria-label^="Bob"] img')?.naturalWidth > 0`))
    await alice.click('Settings')
    await alice.read('Change picture')
    check(!(await alice.eval(`document.body.innerText.includes('password')`)), 'name and picture come from Discord, and passwords are gone')
    await alice.shot('1c-profile')
    await alice.key('Escape', 'Escape', 27)
  }

  // Chatting
  await alice.say('general', 'Hello **Bob**, look: https://example.com/a_(b).')
  await bob.read('Hello Bob, look')
  await bob.say('general', '@alice_agren hi! `code` and ||secret||')
  await alice.see('article.pinged')
  check((await alice.eval(`document.querySelector('article.pinged .body').innerText`)).includes('@Alice Ågren'), 'mentions show the name')
  await bob.say('general', '```rust\nfn main() {\n    println!("hello");\n}\n```')
  await bob.say('general', '🎉🎉')
  await alice.see('.jumbo')
  await alice.eval(`document.querySelector('article [aria-label="Reply"]').click()`)
  await alice.say('general', 'a reply')
  await bob.see('.reply b')
  await bob.eval(`[...document.querySelectorAll('article')].at(-1).querySelector('[aria-label="React"]').click()`)
  await bob.click('thumbs up yes like')
  await alice.see('.reactions button')
  check(true, 'formatting, replies and reactions arrive')

  const html = '<img src=x onerror="window.__hacked=1"><script>window.__hacked=1</script>'
  await bob.say('general', html)
  await alice.read(html)
  check(!(await alice.eval('window.__hacked')), 'HTML in messages stays text')

  // Files
  await bob.eval(`(async () => {
    const canvas = new OffscreenCanvas(900, 500)
    const c = canvas.getContext('2d')
    const g = c.createLinearGradient(0, 0, 900, 500)
    g.addColorStop(0, '#2b6777'); g.addColorStop(1, '#c8553d')
    c.fillStyle = g; c.fillRect(0, 0, 900, 500)
    const data = new DataTransfer()
    data.items.add(new File([await canvas.convertToBlob()], 'image.png', { type: 'image/png' }))
    document.querySelector('.composer textarea').dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  })()`)
  await bob.see('.send.ready')
  await bob.say('general', 'A pasted picture')
  await until('the picture', () => alice.eval(`document.querySelector('.picture img')?.naturalWidth === 900`))
  check(true, 'a pasted picture is uploaded and shown to the other person')
  await alice.shot('2-chat')

  // Calling, first through a firewall that blocks it
  await bob.eval('window.__blocked = true')
  await bob.click('Lounge')
  await bob.read('has to allow UDP on port', 16_000)
  await until('Bob to be out of the call', () => alice.eval(`!document.querySelector('.people li')`))
  await bob.eval('window.__blocked = false')
  check(true, 'blocked calls are explained instead of hanging')
  await alice.click('Lounge')
  await alice.read('In call')
  await bob.click('Lounge')
  await bob.read('In call')
  const heard = async (app) => (await app.eval(`__inbound('audio')`)).reduce((n, s) => n + s.packetsReceived, 0)
  await until('audio both ways', async () => (await heard(alice)) > 50 && (await heard(bob)) > 50)
  await until('the speaking ring', () => alice.eval(`!!document.querySelector('[aria-label^="Bob"] .speaking')`))
  check(true, 'both hear each other, and the speaking ring lights up')

  // Push to talk, with a real key press: the app has to notice it even without having the focus.
  await alice.click('Settings')
  await alice.click('Voice and sound')
  await alice.click('Choose a key')
  await alice.key('F24', 'F24', 0x87)
  await alice.read('in programs running as administrator')
  await alice.key('Escape', 'Escape', 27)
  const talking = () => bob.eval(`!!document.querySelector('[aria-label^="Alice"] .speaking')`)
  await until('silence without the key', async () => !(await talking()))
  await sleep(700)
  check(!(await talking()), 'with push to talk on, nothing is sent until the key is held')
  const held = holdKey(0x87, 2500)
  await until('the voice while the key is held', talking, 6000)
  await held
  await until('silence after letting go', async () => !(await talking()))
  check(true, 'holding the key talks, letting go stops')
  await alice.click('Settings')
  await alice.click('Voice and sound')
  await alice.click('Turn off')
  await alice.key('Escape', 'Escape', 27)
  await until('an open microphone again', talking)

  // Sharing
  await alice.click('Share your screen')
  await sleep(200)
  await alice.shot('3-share-menu')
  await alice.click('Choose what to share')
  await alice.see('figure video')
  const animate = `(() => {
    const box = document.body.appendChild(document.createElement('div'))
    box.style = 'position:fixed;left:0;bottom:0;width:60px;height:60px;z-index:99;pointer-events:none'
    const step = (t) => { box.style.background = 'hsl(' + t / 4 % 360 + ' 80% 50%)'; requestAnimationFrame(step) }
    requestAnimationFrame(step)
  })()`
  // Nothing moves on the shared window at first. It has to show up anyway.
  await sleep(1500)
  const asked = performance.now()
  await bob.click('Watch')
  await until('the first picture', async () => (await bob.eval(`__inbound('video')`))[0]?.framesDecoded > 0)
  const delay = Math.round(performance.now() - asked)
  check(delay < 3000, `a still screen appears ${delay} ms after pressing Watch`)
  await bob.eval(animate)
  const video = await until('video frames', async () => {
    const [stream] = await bob.eval(`__inbound('video')`)
    return stream?.framesDecoded > 90 && stream
  })
  await sleep(1500)
  const fps = (await bob.eval(`__inbound('video')`))[0].framesPerSecond
  check(fps > 20, `a moving screen arrives at ${Math.round(fps)} fps`)
  check(true, `the shared screen arrives: ${video.codec}, ${video.frameWidth}x${video.frameHeight}, decoded by ${video.decoderImplementation}`)
  await until('a visible picture', () => bob.eval(`document.querySelector('figure video').videoWidth > 100`))
  await bob.shot('4-watching')

  // A server restart in the middle of it all
  const before = await heard(bob)
  const calls = async () => Math.min(await alice.eval('__pcs.length'), (await bob.eval('__pcs.length')) - 1) // Bob's first one was blocked
  const callsBefore = await calls()
  if (wsl) log(`note: server memory during the call: ${linux('sh', '-c', `grep VmRSS /proc/$(pgrep -f '[j]uicebox-server --config' | head -1)/status`).replace(/\s+/g, ' ')}`)
  stopServer()
  await alice.read('Trying')
  await alice.say('general', 'written while offline')
  await alice.read("Sends when you're back online")
  await alice.shot('5-offline')
  await sleep(1500)
  server = startServer()
  await bob.read('written while offline', 30_000)
  check(before > 0, 'a message written while offline is delivered after a server restart')
  await until('the call to come back', async () => {
    const [stream] = await bob.eval(`__inbound('video')`)
    // The old connection still counts as connected for a while, and must not pass for the new one.
    return (await calls()) > callsBefore && stream?.framesDecoded > 10 && (await heard(alice)) > 50 && (await heard(bob)) > 50
  }, 15_000)
  check(true, 'the call and the shared screen come back by themselves')
  const copies = await alice.eval(`[...document.querySelectorAll('.body')].filter((b) => b.innerText === 'written while offline').length`)
  check(copies === 1, 'nothing was sent twice')

  // Leaving
  await alice.click('Stop sharing')
  await until('the stage to close', () => bob.eval(`!document.querySelector('.stage')`))
  await alice.click('Leave call')
  await until('Alice to be gone', () => bob.eval(`document.querySelectorAll('.people li').length === 1`))
  await bob.click('Leave call')
  check(true, 'stopping and leaving are visible to the other person')
  await alice.click('Lounge')
  await alice.read('In call')
  await alice.click('Mute')
  await bob.click('Lounge')
  await bob.read('In call')
  await until('Alice to show as muted', () => bob.eval(`document.querySelectorAll('.people li')[0].querySelectorAll('svg').length === 1`))
  await until('Bob to be heard', () => alice.eval(`!!document.querySelector('[aria-label^="Bob"] .speaking')`))
  await alice.click('Leave call')
  await bob.click('Leave call')
  check(true, 'leaving and joining again works')

  // Private messages
  await bob.click('Alice Ågren, online')
  await bob.click('Message Alice Ågren')
  await bob.say('Alice Ågren', 'just between us')
  await alice.see('.pings')
  await alice.eval(`document.querySelector('.pings').closest('button').click()`)
  await alice.read('just between us')
  check(true, 'private messages arrive and are counted')

  // The remaining screens, for looking at
  await alice.click('Settings')
  await alice.shot('6-settings')
  await alice.click('Voice and sound')
  await sleep(600)
  await alice.shot('7-settings-sound')
  await alice.key('Escape', 'Escape', 27)
  await alice.click('Search')
  await alice.fill('Search for', 'pict')
  await alice.read('Show in channel')
  await alice.shot('8-search')
  await alice.key('Escape', 'Escape', 27)
  await alice.click('general')
  await alice.eval(`document.documentElement.dataset.theme = 'light'`)
  await sleep(300)
  await alice.shot('9-light')

  // Starting up without a server
  stopServer()
  await alice.read('Trying')
  await alice.call('Page.reload')
  await alice.read("Can't reach the server", 20_000)
  await alice.shot('10-unreachable')
  await alice.see('.connecting canvas')
  check(true, 'starting without a server says so and keeps trying')
  server = startServer()
  await alice.see('.composer', 25_000)
  check(true, 'and gets in as soon as the server is back')

  if (discord) {
    // Like on a new PC
    await bob.click('Settings')
    await bob.click('Sign out')
    await bob.click('Continue with Discord')
    await bob.see('.composer')
    await bob.read('general')
    check(true, 'signing in again takes one click')
  }

  const problems = [...alice.problems, ...bob.problems]
  check(!problems.length, `no errors in the console${problems.length ? `:\n${[...new Set(problems)].join('\n')}` : ''}`)
} catch (error) {
  failure = error
  console.error(`\n${error.message}\n`)
  await Promise.allSettled([alice.shot('failure-alice'), bob.shot('failure-bob')])
  for (const app of [alice, bob]) {
    const calls = await app.eval(CALL_REPORT).catch((error) => error.message)
    console.error(`${app.name} was told:`, await app.eval('window.__toasts').catch(() => '?'))
    console.error(`${app.name}'s screen capture:`, await app.eval('window.__capture').catch(() => '?'))
    if (process.env.E2E_SDP) for (const name of ['offer', 'answer']) {
      writeFileSync(join(out, `${app.name}-${name}.sdp`), (await app.eval(`window.__${name} ?? ''`)) ?? '')
    }
    if (calls?.length) console.error(`${app.name}'s calls:`, JSON.stringify(calls, null, 1))
  }
  for (const app of [alice, bob]) if (app.problems.length) console.error(`${app.name}:`, [...new Set(app.problems)])
  console.error('Server log:\n' + server.output.split('\n').slice(-30).join('\n'))
} finally {
  await Promise.allSettled([alice.close(), bob.close()])
  stopServer()
  if (wsl) linux('rm', '-rf', linuxData)
  await sleep(500)
  for (const app of [alice, bob]) {
    for (const base of [process.env.APPDATA, process.env.LOCALAPPDATA]) {
      rmSync(join(base, 'chat.juicebox.desktop', 'profiles', `e2e${app.name}`), { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    }
  }
  rmSync(join(work, 'data'), { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
}

log(failure ? 'FAILED' : 'all passed')
console.log(`Pictures: ${out}`)
process.exit(failure ? 1 : 0)
