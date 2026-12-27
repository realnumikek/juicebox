import { getCurrentWindow } from '@tauri-apps/api/window'
import * as ipc from './ipc'

export type SharePreset = 'smooth' | 'sharp' | 'light'

const defaults = {
  theme: 'dark' as 'system' | 'dark' | 'light',
  /** Device ids. Empty means whatever Windows uses by default. */
  microphone: '',
  speaker: '',
  echoCancellation: true,
  noiseSuppression: true,
  autoGain: true,
  /** Windows key code and its name, or null for an open microphone. */
  pushToTalk: null as { key: number; label: string } | null,
  /** 1 is normal, up to 2. By user id. */
  volumes: {} as Record<number, number>,
  streamVolumes: {} as Record<number, number>,
  notifications: 'mentions' as 'all' | 'mentions' | 'none',
  sounds: true,
  closeToTray: true,
  sharePreset: 'smooth' as SharePreset,
  shareAudio: true,
  status: 'online' as 'online' | 'dnd',
  lastChannel: 0,
}

const KEY = 'settings'

function load(): typeof defaults {
  try {
    return { ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') }
  } catch {
    return { ...defaults }
  }
}

export const settings = $state(load())

/** Saves on every change and applies the ones that live outside the page. */
export function watchSettings() {
  $effect(() => {
    localStorage.setItem(KEY, JSON.stringify(settings))
  })
  $effect(() => {
    if (settings.theme === 'system') delete document.documentElement.dataset.theme
    else document.documentElement.dataset.theme = settings.theme
    // The title bar belongs to Windows and has to be told separately.
    void getCurrentWindow().setTheme(settings.theme === 'system' ? null : settings.theme)
  })
  $effect(() => void ipc.setCloseToTray(settings.closeToTray))
}
