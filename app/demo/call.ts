// Pretend calls: the buttons work and people seem to talk, but there is no microphone or connection.

import { chat } from '../src/lib/chat.svelte'
import { play } from '../src/lib/sounds'
import { voice } from '../src/lib/voice.svelte'
import { screen } from './pictures'
import { LOUNGE, ME, server } from './server'

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms))

/** `quiet` keeps the picture still, for scenes that should always look the same. */
export function fakeCalls(quiet = false) {
  const device = (kind: MediaDeviceKind, label: string) => ({ kind, label, deviceId: label, groupId: '', toJSON() {} })
  Object.assign(navigator.mediaDevices, {
    enumerateDevices: async () => [
      device('audioinput', 'Headset Microphone (HyperX Cloud II)'), device('audioinput', 'Webcam Microphone (C920)'),
      device('audiooutput', 'Headphones (HyperX Cloud II)'), device('audiooutput', 'Speakers (Realtek Audio)'),
    ],
    getUserMedia: async () => new MediaStream(),
  })
  // The real module would try to join for real whenever the connection comes back.
  chat.onVoice = () => {}

  Object.assign(voice, {
    async join(channel: number) {
      if (voice.channel === channel) return
      Object.assign(voice, { channel, status: 'joining', ping: null })
      await sleep(350)
      Object.assign(voice, { status: 'connected', ping: 18, hasMicrophone: true })
      server.setVoice(ME, { channel })
      play('join')
    },
    leave() {
      Object.assign(voice, { channel: 0, status: 'idle', sharing: false, ownScreen: null, watching: {}, speaking: {} })
      server.setVoice(ME, null)
      play('leave')
    },
    toggleMute() {
      if (voice.deafened) return voice.toggleDeafen()
      voice.muted = !voice.muted
      server.setVoice(ME, { muted: voice.muted })
      play(voice.muted ? 'mute' : 'unmute')
    },
    toggleDeafen() {
      voice.deafened = !voice.deafened
      server.setVoice(ME, { muted: voice.muted || voice.deafened, deafened: voice.deafened })
      play(voice.deafened ? 'mute' : 'unmute')
    },
    async startShare() {
      Object.assign(voice, { sharing: true, ownScreen: screen('code') })
      server.setVoice(ME, { streaming: true })
      play('stream')
    },
    stopShare() {
      Object.assign(voice, { sharing: false, ownScreen: null })
      server.setVoice(ME, { streaming: false })
    },
    watch(user: number) {
      voice.watching = { ...voice.watching, [user]: null }
      setTimeout(() => {
        if (user in voice.watching) voice.watching = { ...voice.watching, [user]: screen(user % 2 ? 'game' : 'code') }
      }, 400)
    },
    unwatch(user: number) {
      const { [user]: _, ...rest } = voice.watching
      voice.watching = rest
      delete voice.paused[user]
    },
    reopenMicrophone: async () => {},
    applySpeaker() {},
    applyVolumes() {},
    applyInputMode() {},
  })

  if (quiet) return
  setInterval(() => {
    if (voice.status !== 'connected') return
    const others = chat.voice.filter((m) => m.channel === voice.channel && !m.muted && m.user !== ME)
    const talker = others[Math.floor(Math.random() * others.length)]?.user
    voice.speaking = talker && Math.random() > 0.25 ? { [talker]: true } : {}
  }, 1100)
}

/** Puts you in the lounge with these people, without the delay of joining. */
export function inCall(...others: number[]) {
  for (const user of others) server.setVoice(user, { channel: LOUNGE })
  server.setVoice(ME, { channel: LOUNGE })
  Object.assign(voice, { channel: LOUNGE, status: 'connected', ping: 18, hasMicrophone: true })
}
