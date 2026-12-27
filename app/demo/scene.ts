// Runs inside the frame: starts the real app in the state a scene describes.

import { mount } from 'svelte'
import logo from '../src-tauri/icons/juicebox-small.svg?raw'
import page from '../src-tauri/src/signed-in.html?raw'
import { scenes } from './scenes'

const wanted = new URLSearchParams(location.search)
const scene = scenes.find((s) => s.id === wanted.get('id')) ?? scenes[0]!
const quiet = wanted.has('quiet')

declare global {
  interface Window {
    /** `ok` once the scene is showing, or what went wrong. Read by the check. */
    __scene?: string
  }
}

async function start() {
  if (scene.page) {
    const { title, text } = scene.page
    document.documentElement.innerHTML = page.replace('{logo}', logo).replaceAll('{title}', title).replace('{text}', text)
    return
  }
  localStorage.removeItem('settings')
  scene.before?.()

  const { settings } = await import('../src/lib/settings.svelte')
  const theme = wanted.get('theme') === 'light' ? 'light' : 'dark'
  Object.assign(settings, { theme, sounds: !quiet, pushToTalk: null, lastChannel: 0, status: 'online', ...scene.settings })
  // Nobody wants to wait for the logo on every screen they look at.
  const { intro } = await import('../src/lib/intro')
  if (!scene.intro) intro.ms = 0

  const { fakeCalls } = await import('./call')
  const { default: App } = await import('../src/App.svelte')
  const { chat } = await import('../src/lib/chat.svelte')
  const { voice } = await import('../src/lib/voice.svelte')
  const { toast } = await import('../src/lib/toasts.svelte')
  await import('../src/app.css')
  fakeCalls(quiet)
  // The frame rarely has the focus, but the app should behave as if somebody were using it.
  chat.focused = true
  mount(App, { target: document.getElementById('app')! })
  await scene.steps?.({ chat, voice, toast })
}

start()
  .then(async () => {
    const isShown = (selector: string) =>
      [...document.querySelectorAll(selector)].some((e) => {
        const { top, bottom } = e.getBoundingClientRect()
        const view = (e.closest('dialog, .list') ?? document.documentElement).getBoundingClientRect()
        const middle = (top + bottom) / 2
        return e.checkVisibility() && middle > view.top && middle < view.bottom
      })
    for (let i = 0; i < 100; i++) {
      if (isShown(scene.shows)) {
        // It also has to stay there once everything has settled.
        await new Promise((done) => setTimeout(done, 300))
        if (!isShown(scene.shows)) continue
        if (scene.hides && isShown(scene.hides)) throw new Error(`"${scene.hides}" should not be there`)
        return (window.__scene = 'ok')
      }
      await new Promise((done) => setTimeout(done, 40))
    }
    throw new Error(`"${scene.shows}" never appeared`)
  })
  .catch((error) => {
    window.__scene = String(error?.message ?? error)
    console.error(error)
  })
