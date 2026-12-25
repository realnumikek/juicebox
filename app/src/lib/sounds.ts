// Short synthesized cues, so there are no audio files to ship.

import { settings } from './settings.svelte'

let context: AudioContext | undefined

type Cue = 'join' | 'leave' | 'message' | 'mute' | 'unmute' | 'stream'

// Frequency in Hz and start time in seconds for each note.
const cues: Record<Cue, [number, number][]> = {
  join: [[392, 0], [587, 0.09]],
  leave: [[587, 0], [392, 0.09]],
  message: [[740, 0]],
  mute: [[330, 0]],
  unmute: [[494, 0]],
  stream: [[494, 0], [587, 0.08], [740, 0.16]],
}

export function play(cue: Cue) {
  if (!settings.sounds) return
  context ??= new AudioContext()
  // Browsers suspend idle contexts to save power.
  void context.resume()
  for (const [frequency, offset] of cues[cue]) {
    const start = context.currentTime + offset
    const oscillator = context.createOscillator()
    const gain = context.createGain()
    oscillator.type = 'triangle'
    oscillator.frequency.value = frequency
    gain.gain.setValueAtTime(0, start)
    gain.gain.linearRampToValueAtTime(0.09, start + 0.012)
    gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.22)
    oscillator.connect(gain).connect(context.destination)
    oscillator.start(start)
    oscillator.stop(start + 0.24)
  }
}
