// Calls and screen sharing.
//
// There is one WebRTC connection, to the server. It is set up once with a line for every possible
// other participant, and the server says who is on which line. People joining, leaving and sharing
// therefore never cause a renegotiation, which is where WebRTC apps usually get stuck.

import { chat } from './chat.svelte'
import * as ipc from './ipc'
import { settings, type SharePreset } from './settings.svelte'
import { withStereo } from './sdp'
import { play } from './sounds'
import { toast, toastError } from './toasts.svelte'
import type { ApiError, ServerEvent, Slot } from './types'

const OTHERS = 9
export const MAX_WATCHED = 4
const VOICE_BPS = 64_000
const SHARE_AUDIO_BPS = 160_000
/** How long a first connection may take. It normally needs well under a second. */
const CONNECT_MS = 12_000
/** How long to keep a place for a shared screen whose owner lost their connection. */
const COMEBACK_MS = 30_000

interface Preset {
  label: string
  hint: string
  height: number
  fps: number
  bps: number
  /** What to give up first when the connection or the PC can't keep up. */
  keep: 'framerate' | 'resolution'
}

export const presets: Record<SharePreset, Preset> = {
  smooth: { label: 'Smooth', hint: '1080p at 60 fps, for games and video', height: 1080, fps: 60, bps: 10_000_000, keep: 'framerate' },
  sharp: { label: 'Sharp', hint: 'Full resolution at 15 fps, for text and code', height: 2160, fps: 15, bps: 6_000_000, keep: 'resolution' },
  light: { label: 'Light', hint: '720p at 30 fps, for slow connections', height: 720, fps: 30, bps: 2_500_000, keep: 'framerate' },
}

type Tweak = (parameters: RTCRtpSendParameters, encoding: RTCRtpEncodingParameters) => void

/** Plays one incoming audio line. */
class Speaker {
  #element = new Audio()
  #boost: { source: MediaStreamAudioSourceNode; gain: GainNode } | undefined
  #stream: MediaStream

  constructor(track: MediaStreamTrack) {
    this.#stream = new MediaStream([track])
    this.#element.srcObject = this.#stream
    this.#element.play().catch(() => {})
  }

  /** The plain element is the lowest-latency path but tops out at 100%. Only louder than that is
   *  routed through Web Audio. */
  setVolume(volume: number) {
    this.#element.volume = Math.min(volume, 1)
    this.#element.muted = volume > 1
    if (volume > 1) {
      const context = boostContext()
      if (!this.#boost) {
        const source = context.createMediaStreamSource(this.#stream)
        const gain = context.createGain()
        source.connect(gain).connect(context.destination)
        this.#boost = { source, gain }
      }
      this.#boost.gain.gain.value = volume
    } else this.#unboost()
  }

  setDevice(id: string) {
    // Falls back to the default device by itself if this one is gone.
    this.#element.setSinkId(id).catch(() => {})
  }

  #unboost() {
    this.#boost?.source.disconnect()
    this.#boost?.gain.disconnect()
    this.#boost = undefined
  }

  close() {
    this.#unboost()
    this.#element.srcObject = null
  }
}

let shared: AudioContext | undefined

function boostContext(): AudioContext {
  shared ??= new AudioContext({ latencyHint: 'interactive' })
  void shared.resume()
  const context = shared as AudioContext & { setSinkId?: (id: string) => Promise<void> }
  context.setSinkId?.(settings.speaker).catch(() => {})
  return shared
}

interface Lines {
  mic: RTCRtpTransceiver
  screen: RTCRtpTransceiver
  screenAudio: RTCRtpTransceiver
  mics: RTCRtpTransceiver[]
  screens: RTCRtpTransceiver[]
  screenAudios: RTCRtpTransceiver[]
}

class Voice {
  /** The channel we are in or trying to get into, or 0. */
  channel = $state(0)
  status = $state<'idle' | 'joining' | 'connected' | 'reconnecting'>('idle')
  muted = $state(false)
  deafened = $state(false)
  /** False if there is no usable microphone and we are only listening. */
  hasMicrophone = $state(true)
  talking = $state(false)
  speaking = $state<Record<number, boolean>>({})
  sharing = $state(false)
  /** Our own shared picture, for the preview. */
  ownScreen = $state.raw<MediaStream | null>(null)
  /** Streams we asked to see, by user id. Null until the first frame can arrive. */
  watching = $state.raw<Record<number, MediaStream | null>>({})
  paused = $state<Record<number, boolean>>({})
  /** Round trip to the server in milliseconds. */
  ping = $state<number | null>(null)

  #session = 0
  #pc: RTCPeerConnection | undefined
  #lines: Lines | undefined
  #mic: MediaStream | undefined
  #share: MediaStream | undefined
  #shareLimit = Infinity
  #slots: Slot[] = []
  /** Slots can overtake the answer to our join request, so keep the latest until it arrives. */
  #early: { session: number; slots: Slot[] } | undefined
  #speakers = new Map<string, Speaker>()
  /** Goes up whenever the current attempt becomes irrelevant, so stale async work can tell. */
  #generation = 0
  #retries = 0
  #retryTimer = 0
  /** Whether this call has worked at any point. If not, trying again won't help. */
  #worked = false
  #timers: number[] = []
  #analyser: { context: AudioContext; node: AnalyserNode; data: Float32Array<ArrayBuffer> } | undefined
  #keyDown = false
  #releaseTimer = 0

  constructor() {
    chat.onVoice = (event) => this.#onEvent(event)
    void ipc.onPushToTalk((down) => {
      clearTimeout(this.#releaseTimer)
      // Hold on briefly after release so the last syllable isn't cut off.
      if (down) this.#setKey(true)
      else this.#releaseTimer = window.setTimeout(() => this.#setKey(false), 180)
    })
    navigator.mediaDevices.addEventListener('devicechange', () => this.#onDeviceChange())
    window.addEventListener('beforeunload', () => {
      if (this.#session) void ipc.send(JSON.stringify({ id: 0, op: 'voice_leave' }))
    })
  }

  // ---- joining and leaving ---------------------------------------------------------------

  async join(channel: number) {
    if (this.channel === channel && this.status !== 'idle') return
    if (this.channel) this.#teardown(true)
    this.channel = channel
    this.status = 'joining'
    this.#retries = 0
    this.#worked = false
    await this.#connect()
  }

  leave() {
    if (!this.channel) return
    if (this.#session) chat.request('voice_leave').catch(() => {})
    this.#teardown(false)
    play('leave')
  }

  /** Closes everything. With `keepIntent` the microphone and shared screen survive for a rejoin. */
  #teardown(keepIntent: boolean) {
    this.#generation++
    clearTimeout(this.#retryTimer)
    this.#timers.forEach(clearInterval)
    this.#timers = []
    this.#speakers.forEach((speaker) => speaker.close())
    this.#speakers.clear()
    this.#pc?.close()
    this.#pc = undefined
    this.#lines = undefined
    this.#session = 0
    this.#slots = []
    this.speaking = {}
    this.ping = null
    if (keepIntent) return
    this.#stopTracks(this.#mic)
    this.#mic = undefined
    void this.#analyser?.context.close()
    this.#analyser = undefined
    this.#endShare()
    this.watching = {}
    this.paused = {}
    this.#missing.clear()
    this.channel = 0
    this.status = 'idle'
    void ipc.setPushToTalk(0)
  }

  #stopTracks(stream: MediaStream | undefined) {
    stream?.getTracks().forEach((track) => {
      track.onended = null
      track.stop()
    })
  }

  async #connect() {
    const generation = ++this.#generation
    const stale = () => generation !== this.#generation
    try {
      if (!this.#mic) await this.#openMicrophone()
      if (stale()) return
      const pc = new RTCPeerConnection({ bundlePolicy: 'max-bundle', rtcpMuxPolicy: 'require' })
      this.#pc = pc
      const lines = this.#createLines(pc)
      this.#lines = lines
      pc.onconnectionstatechange = () => {
        if (!stale()) this.#onConnectionState(pc.connectionState)
      }

      const offer = await pc.createOffer()
      // Line ids are only assigned with the local description, but are predictable: 0, 1, 2, ...
      const order = pc.getTransceivers()
      const midOf = (line: RTCRtpTransceiver) => String(order.indexOf(line))
      const stereo = [lines.screenAudio, ...lines.screenAudios].map(midOf)
      await pc.setLocalDescription({ type: 'offer', sdp: withStereo(offer.sdp!, stereo) })
      if (stale()) return
      const mids = (list: RTCRtpTransceiver[]) => list.map((line) => line.mid!)
      const answer = await chat.request<{ session: number; sdp: string }>('voice_join', {
        channel: this.channel,
        // Leave out our own addresses. The server doesn't need them, it answers where we call from.
        sdp: pc.localDescription!.sdp.replace(/^a=candidate:.*\r\n/gm, ''),
        host: chat.mediaHost,
        layout: {
          mic: lines.mic.mid, screen: lines.screen.mid, screen_audio: lines.screenAudio.mid,
          mics: mids(lines.mics), screens: mids(lines.screens), screen_audios: mids(lines.screenAudios),
        },
        ...this.#flags(),
        streaming: this.sharing,
      })
      if (stale()) return
      this.#session = answer.session
      await pc.setRemoteDescription({ type: 'answer', sdp: withStereo(answer.sdp, stereo) })
      if (stale()) return
      await this.#limit(lines.mic.sender, VOICE_BPS, 'high')
      await this.#limit(lines.screenAudio.sender, SHARE_AUDIO_BPS, 'medium')
      if (this.#early?.session === this.#session) this.#applySlots(this.#early.slots)
      this.#early = undefined
      this.#startTimers()
      this.#timers.push(window.setTimeout(() => !this.#worked && this.#giveUp(), CONNECT_MS))
      await this.#restoreStreams()
    } catch (error) {
      if (stale()) return
      const { code } = error as ApiError
      // A lost connection is retried after the next `ready`. A refusal is final.
      if (code === 'offline') return this.#retryLater()
      // The server may already count us in, even though our side of the setup failed.
      if (this.#session) chat.request('voice_leave').catch(() => {})
      this.#teardown(false)
      toastError(error)
    }
  }

  #createLines(pc: RTCPeerConnection): Lines {
    const receive = (kind: 'audio' | 'video', count: number) =>
      Array.from({ length: count }, () => pc.addTransceiver(kind, { direction: 'recvonly' }))
    const lines: Lines = {
      mic: pc.addTransceiver(this.#mic?.getAudioTracks()[0] ?? 'audio', { direction: 'sendonly' }),
      screen: pc.addTransceiver('video', { direction: 'sendonly' }),
      screenAudio: pc.addTransceiver('audio', { direction: 'sendonly' }),
      mics: receive('audio', OTHERS),
      screens: receive('video', MAX_WATCHED),
      screenAudios: receive('audio', MAX_WATCHED),
    }
    // H.264 first: nearly every graphics card encodes it in hardware, which is what keeps games
    // smooth while sharing. VP8 is the fallback everyone can decode.
    const codecs = RTCRtpReceiver.getCapabilities('video')?.codecs ?? []
    const helpers = codecs.filter((c) => /\/(rtx|red|ulpfec)$/i.test(c.mimeType))
    const pick = (type: string) => codecs.filter((c) => c.mimeType.toLowerCase() === type)
    const preferred = [...pick('video/h264'), ...pick('video/vp8'), ...helpers]
    if (preferred.length > helpers.length) {
      for (const line of [lines.screen, ...lines.screens]) line.setCodecPreferences(preferred)
    }
    return lines
  }

  async #limit(sender: RTCRtpSender, maxBitrate: number, priority: RTCPriorityType, apply?: Tweak) {
    const parameters = sender.getParameters()
    const encoding = parameters.encodings?.[0]
    if (!encoding) return
    Object.assign(encoding, { maxBitrate: Math.round(maxBitrate), networkPriority: priority, priority })
    apply?.(parameters, encoding)
    await sender.setParameters(parameters).catch(() => {})
  }

  #onConnectionState(state: RTCPeerConnectionState) {
    if (state === 'connected') {
      if (this.status === 'joining') play('join')
      this.status = 'connected'
      this.#worked = true
      this.#retries = 0
    } else if (state === 'disconnected') {
      // Often heals by itself within a few seconds.
      this.status = 'reconnecting'
    } else if (state === 'failed') this.#rejoin()
  }

  #rejoin() {
    if (!this.#worked) return this.#giveUp()
    this.#teardown(true)
    this.#retryLater()
  }

  /** Chat gets through but calls don't. That is almost always a firewall. */
  #giveUp() {
    if (this.#session) chat.request('voice_leave').catch(() => {})
    this.#teardown(false)
    const port = /:(\d+)\/#/.exec(chat.account?.link ?? '')?.[1] ?? '7700'
    toast(
      `Calls can't get through to the server. Its firewall has to allow UDP on port ${port}, not just TCP. If calls work for others, your network is blocking them.`,
      'error',
    )
  }

  #retryLater() {
    if (!this.channel) return
    this.#generation++
    this.status = 'reconnecting'
    clearTimeout(this.#retryTimer)
    const delay = Math.min(1000 * 2 ** this.#retries++, 10_000)
    // While offline there is nothing to retry. `ready` starts the next attempt.
    this.#retryTimer = window.setTimeout(() => chat.online && this.#restart(), delay)
  }

  #restart() {
    clearTimeout(this.#retryTimer)
    this.#teardown(true)
    void this.#connect()
  }

  // ---- server events ---------------------------------------------------------------------

  #onEvent(event: ServerEvent) {
    switch (event.ev) {
      case 'ready':
        this.#onMembers()
        void this.#onReady()
        break
      case 'voice':
        this.#onMembers()
        break
      case 'voice_slots':
        // An early one is outdated as soon as a regular one arrives.
        this.#early = event.session === this.#session ? undefined : event
        if (!this.#early) this.#applySlots(event.slots)
        break
      case 'stream_bitrate':
        if (event.session !== this.#session) break
        this.#shareLimit = event.max_bps
        void this.#applyShareLimit()
        break
      case 'stream_paused':
        if (event.session === this.#session) this.paused[event.user] = event.paused
        break
      case 'voice_ended':
        if (event.session !== this.#session) break
        if (event.reason === 'connection_lost') return this.#rejoin()
        this.#teardown(false)
        play('leave')
        toast(event.reason === 'closed' ? 'The call was ended.' : 'You joined a call on another device.')
    }
  }

  async #onReady() {
    if (!this.channel) return
    if (!chat.channels[this.channel]) return this.#teardown(false)
    if (!this.#session || this.#pc?.connectionState !== 'connected') return this.#restart()
    try {
      // The audio never stopped. Just let the server know that this connection belongs to it.
      await chat.request('voice_resume', { session: this.#session })
      await chat.request('voice_flags', this.#flags())
      await chat.request('set_streaming', { on: this.sharing })
    } catch (error) {
      if ((error as ApiError).code !== 'offline') this.#restart()
    }
  }

  #known = new Set<number>()

  #onMembers() {
    if (!this.channel) return this.#known.clear()
    const here = new Set(chat.voice.filter((m) => m.channel === this.channel && m.user !== chat.me).map((m) => m.user))
    if (this.status === 'connected') {
      if ([...here].some((user) => !this.#known.has(user))) play('join')
      else if ([...this.#known].some((user) => !here.has(user))) play('leave')
    }
    this.#known = here
    for (const user of Object.keys(this.watching).map(Number)) this.#followStream(user)
  }

  /** Watched people who dropped out of the call, and until when we wait for them to return. */
  #missing = new Map<number, number>()

  /** Someone who presses "stop sharing" is still in the call, so their picture closes at once. But
   *  if they vanish altogether, or the server restarts, it is usually the network, and the picture
   *  should come back together with them. */
  #followStream(user: number) {
    const member = chat.voice.find((m) => m.user === user && m.channel === this.channel)
    if (member?.streaming) {
      // The server remembers what we asked for, so there is nothing else to do.
      this.#missing.delete(user)
      return
    }
    if (!member && !this.#missing.has(user)) {
      this.#missing.set(user, Date.now() + COMEBACK_MS)
      this.watching = { ...this.watching, [user]: null }
      setTimeout(() => this.#onMembers(), COMEBACK_MS + 100)
    }
    if ((this.#missing.get(user) ?? 0) <= Date.now()) this.#forget(user)
  }

  /** Connects each line to whoever the server put on it. */
  #applySlots(slots: Slot[]) {
    this.#slots = slots
    const lines = this.#lines
    if (!lines) return
    const byMid = (mid: string) =>
      [...lines.mics, ...lines.screens, ...lines.screenAudios].find((line) => line.mid === mid)?.receiver.track

    const audible = new Set(slots.filter((s) => s.kind !== 'screen').map((s) => s.mid))
    for (const [mid, speaker] of this.#speakers) {
      if (audible.has(mid)) continue
      speaker.close()
      this.#speakers.delete(mid)
    }
    for (const mid of audible) {
      const track = byMid(mid)
      if (!track || this.#speakers.has(mid)) continue
      const speaker = new Speaker(track)
      speaker.setDevice(settings.speaker)
      this.#speakers.set(mid, speaker)
    }
    this.applyVolumes()

    const watching = { ...this.watching }
    for (const user of Object.keys(watching).map(Number)) {
      const slot = slots.find((s) => s.kind === 'screen' && s.user === user)
      const track = slot && byMid(slot.mid)
      if (!track) watching[user] = null
      else if (watching[user]?.getVideoTracks()[0] !== track) watching[user] = new MediaStream([track])
    }
    this.watching = watching
  }

  // ---- microphone and speakers -----------------------------------------------------------

  async #openMicrophone() {
    const { microphone, echoCancellation, noiseSuppression, autoGain } = settings
    const audio = {
      deviceId: microphone ? { ideal: microphone } : undefined,
      channelCount: 1, echoCancellation, noiseSuppression, autoGainControl: autoGain,
    }
    try {
      this.#mic = await navigator.mediaDevices.getUserMedia({ audio })
      this.hasMicrophone = true
    } catch (error) {
      this.#mic = undefined
      this.hasMicrophone = false
      const blocked = error instanceof DOMException && error.name === 'NotAllowedError'
      toast(
        blocked
          ? 'Windows is blocking the microphone. Allow desktop apps under Settings, Privacy & security, Microphone.'
          : 'No microphone found. You can listen, but not talk.',
        'error',
      )
      return
    }
    const track = this.#mic.getAudioTracks()[0]!
    // Fires when the device is unplugged. The next best one takes over.
    track.onended = () => void this.reopenMicrophone()
    if (this.#analyser) void this.#analyser.context.close()
    const context = new AudioContext()
    const node = context.createAnalyser()
    node.fftSize = 512
    context.createMediaStreamSource(this.#mic).connect(node)
    this.#analyser = { context, node, data: new Float32Array(node.fftSize) }
    this.applyInputMode()
  }

  /** Applies changed microphone settings to a running call. */
  async reopenMicrophone() {
    if (!this.channel) return
    const old = this.#mic
    await this.#openMicrophone()
    this.#stopTracks(old)
    await this.#lines?.mic.sender.replaceTrack(this.#mic?.getAudioTracks()[0] ?? null).catch(() => {})
  }

  #onDeviceChange() {
    if (!this.channel) return
    if (!this.#mic) void this.reopenMicrophone()
    this.applySpeaker()
  }

  applySpeaker() {
    for (const speaker of this.#speakers.values()) speaker.setDevice(settings.speaker)
    if (shared) boostContext()
  }

  applyVolumes() {
    for (const slot of this.#slots) {
      if (slot.kind === 'screen') continue
      const volumes = slot.kind === 'mic' ? settings.volumes : settings.streamVolumes
      this.#speakers.get(slot.mid)?.setVolume(this.deafened ? 0 : (volumes[slot.user] ?? 1))
    }
  }

  applyInputMode() {
    void ipc.setPushToTalk(this.channel ? (settings.pushToTalk?.key ?? 0) : 0)
    this.#applyMute()
  }

  #setKey(down: boolean) {
    this.#keyDown = down
    this.#applyMute()
  }

  #applyMute() {
    const track = this.#mic?.getAudioTracks()[0]
    if (track) track.enabled = !this.muted && !this.deafened && (!settings.pushToTalk || this.#keyDown)
  }

  toggleMute() {
    // Unmuting while deafened means wanting back into the conversation.
    if (this.deafened) return this.toggleDeafen()
    this.muted = !this.muted
    this.#flagsChanged(this.muted)
  }

  toggleDeafen() {
    this.deafened = !this.deafened
    this.#flagsChanged(this.deafened)
  }

  #flagsChanged(quiet: boolean) {
    play(quiet ? 'mute' : 'unmute')
    this.#applyMute()
    this.applyVolumes()
    if (this.#session) chat.request('voice_flags', this.#flags()).catch(() => {})
  }

  /** What others should know. Nobody hears you while you are deafened. */
  #flags() {
    return { muted: this.muted || this.deafened, deafened: this.deafened }
  }

  // ---- indicators ------------------------------------------------------------------------

  #startTimers() {
    const last: Record<number, number> = {}
    const levels = () => {
      const now = performance.now()
      if (this.#analyser && this.#mic?.getAudioTracks()[0]?.enabled) {
        const { node, data } = this.#analyser
        node.getFloatTimeDomainData(data)
        if (Math.sqrt(data.reduce((sum, x) => sum + x * x, 0) / data.length) > 0.008) last[chat.me] = now
      }
      for (const slot of this.#slots) {
        if (slot.kind !== 'mic') continue
        const line = this.#lines?.mics.find((l) => l.mid === slot.mid)
        const source = line?.receiver.getSynchronizationSources()[0]
        if ((source?.audioLevel ?? 0) > 0.008 && now - source!.timestamp < 400) last[slot.user] = now
      }
      for (const user of [chat.me, ...this.#slots.filter((s) => s.kind === 'mic').map((s) => s.user)]) {
        const active = now - (last[user] ?? -1e9) < 350
        if (!!this.speaking[user] !== active) this.speaking[user] = active
      }
      this.talking = !!this.speaking[chat.me]
    }
    const quality = async () => {
      const stats = await this.#pc?.getStats()
      stats?.forEach((report) => {
        if (report.type === 'candidate-pair' && report.nominated && report.currentRoundTripTime !== undefined)
          this.ping = Math.round(report.currentRoundTripTime * 1000)
      })
    }
    this.#timers.push(window.setInterval(levels, 100), window.setInterval(() => void quality(), 3000))
  }

  // ---- sharing and watching --------------------------------------------------------------

  async startShare() {
    if (!this.#session || this.sharing) return
    const preset = presets[settings.sharePreset]
    const options = {
      video: { frameRate: { ideal: preset.fps, max: preset.fps }, height: { max: preset.height } },
      // Without `restrictOwnAudio` everyone would hear their own voice come back out of the call.
      audio: settings.shareAudio && {
        restrictOwnAudio: true, echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 2,
      },
      systemAudio: 'include', windowAudio: 'window', surfaceSwitching: 'include', selfBrowserSurface: 'exclude',
      monitorTypeSurfaces: 'include',
    }
    let stream: MediaStream
    try {
      stream = await navigator.mediaDevices.getDisplayMedia(options as DisplayMediaStreamOptions)
    } catch (error) {
      // Closing the picker isn't a problem worth mentioning.
      if (!(error instanceof DOMException && error.name === 'NotAllowedError')) toastError(error)
      return
    }
    if (!this.#session) return this.#stopTracks(stream)
    const video = stream.getVideoTracks()[0]!
    // The shared window was closed, or "Stop sharing" was pressed in the system's own bar.
    video.onended = () => this.stopShare()
    this.#share = stream
    this.ownScreen = new MediaStream([video])
    this.sharing = true
    this.#shareLimit = Infinity
    await this.#publishShare()
    play('stream')
  }

  async #publishShare() {
    const lines = this.#lines
    if (!lines || !this.#share) return
    await lines.screen.sender.replaceTrack(this.#share.getVideoTracks()[0] ?? null)
    await lines.screenAudio.sender.replaceTrack(this.#share.getAudioTracks()[0] ?? null)
    await this.#applyShareLimit()
    await chat.request('set_streaming', { on: true }).catch(() => {})
  }

  async #applyShareLimit() {
    if (!this.#lines || !this.sharing) return
    const preset = presets[settings.sharePreset]
    // Deliberately not done with `contentHint = 'motion'`. That makes the browser treat the screen like
    // a camera and send nothing at all while the picture stands still, so anyone who starts watching
    // a still screen would wait for something to move.
    await this.#limit(this.#lines.screen.sender, Math.min(preset.bps, this.#shareLimit), 'low', (parameters, encoding) => {
      encoding.maxFramerate = preset.fps
      Object.assign(parameters, { degradationPreference: `maintain-${preset.keep}` })
    })
  }

  stopShare() {
    if (!this.sharing) return
    this.#endShare()
    void this.#lines?.screen.sender.replaceTrack(null)
    void this.#lines?.screenAudio.sender.replaceTrack(null)
    if (this.#session) chat.request('set_streaming', { on: false }).catch(() => {})
  }

  #endShare() {
    this.#stopTracks(this.#share)
    this.#share = undefined
    this.ownScreen = null
    this.sharing = false
  }

  watch(user: number) {
    if (user in this.watching) return
    if (Object.keys(this.watching).length >= MAX_WATCHED) {
      return toast(`You can watch ${MAX_WATCHED} screens at once. Close one first.`)
    }
    this.watching = { ...this.watching, [user]: null }
    chat.request('watch', { user, on: true }).catch(toastError)
  }

  unwatch(user: number) {
    if (user in this.watching) this.#forget(user)
  }

  #forget(user: number) {
    this.#missing.delete(user)
    const { [user]: _, ...rest } = this.watching
    this.watching = rest
    delete this.paused[user]
    if (this.#session) chat.request('watch', { user, on: false }).catch(() => {})
  }

  /** After a rejoin: carry on sharing and watching as before. */
  async #restoreStreams() {
    if (this.sharing) await this.#publishShare()
    for (const user of Object.keys(this.watching)) {
      await chat.request('watch', { user: Number(user), on: true }).catch(() => {})
    }
  }
}

export const voice = new Voice()
