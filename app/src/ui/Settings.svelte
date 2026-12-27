<script lang="ts">
  import { untrack } from 'svelte'
  import { chat } from '../lib/chat.svelte'
  import * as ipc from '../lib/ipc'
  import { settings } from '../lib/settings.svelte'
  import { toast, toastError } from '../lib/toasts.svelte'
  import { voice } from '../lib/voice.svelte'
  import Avatar from './Avatar.svelte'
  import Dialog from './Dialog.svelte'

  let { onclose }: { onclose: () => void } = $props()

  const pages = $derived([
    { id: 'profile', label: 'Profile' },
    { id: 'sound', label: 'Voice and sound' },
    { id: 'app', label: 'App' },
    ...(chat.isAdmin ? [{ id: 'server', label: 'Server' }] : []),
  ])
  let page = $state('profile')

  // ---- profile -----------------------------------------------------------------------------

  let name = $state(untrack(() => chat.self?.name ?? ''))
  let oldPassword = $state('')
  let newPassword = $state('')
  let busy = $state(false)

  const saveProfile = async (avatar: string | null | undefined) => {
    const answer = await chat.attempt('update_profile', { name, avatar })
    if (answer !== undefined) toast('Profile saved.')
  }

  async function changeAvatar() {
    const [file] = await ipc.pickFiles(true)
    if (!file) return
    busy = true
    try {
      const picture = new Image()
      picture.crossOrigin = 'anonymous'
      picture.src = ipc.localUrl(file.token)
      await picture.decode()
      // Cropped to a square and shrunk here, so everyone else downloads only a few kilobytes.
      const side = Math.min(picture.naturalWidth, picture.naturalHeight)
      const canvas = new OffscreenCanvas(256, 256)
      const context = canvas.getContext('2d')!
      context.imageSmoothingQuality = 'high'
      const x = (picture.naturalWidth - side) / 2
      const y = (picture.naturalHeight - side) / 2
      context.drawImage(picture, x, y, side, side, 0, 0, 256, 256)
      const uploaded = await ipc.uploadBytes(await canvas.convertToBlob({ type: 'image/webp', quality: 0.9 }), 'avatar.webp')
      await saveProfile(uploaded.id)
    } catch (error) {
      toastError(error instanceof DOMException ? { msg: "That picture can't be read. Try a PNG or JPEG." } : error)
    } finally {
      busy = false
      void ipc.forgetFiles([file.token])
    }
  }

  async function changePassword(event: SubmitEvent) {
    event.preventDefault()
    if ((await chat.attempt('change_password', { old: oldPassword, new: newPassword })) === undefined) return
    oldPassword = newPassword = ''
    toast('Password changed. Your other devices were signed out.')
  }

  // ---- sound -------------------------------------------------------------------------------

  let devices = $state<MediaDeviceInfo[]>([])
  let recording = $state(false)

  async function listDevices() {
    let found = await navigator.mediaDevices.enumerateDevices()
    // Names stay hidden until the microphone was used once.
    if (page === 'sound' && found.some((d) => d.kind === 'audioinput' && !d.label)) {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true }).catch(() => null)
      found = await navigator.mediaDevices.enumerateDevices()
      stream?.getTracks().forEach((track) => track.stop())
    }
    devices = found.filter((d) => d.deviceId && d.deviceId !== 'default' && d.deviceId !== 'communications')
  }

  $effect(() => {
    if (page !== 'sound') return
    void listDevices()
    navigator.mediaDevices.addEventListener('devicechange', listDevices)
    return () => navigator.mediaDevices.removeEventListener('devicechange', listDevices)
  })

  function record(event: KeyboardEvent | MouseEvent) {
    if (!recording) return
    event.preventDefault()
    event.stopPropagation()
    if (event instanceof KeyboardEvent) {
      if (event.key === 'Escape') return void (recording = false)
      // `keyCode` is outdated on the web, but on Windows it is exactly the system's key code.
      const label = event.key === ' ' ? 'Space' : event.key.length === 1 ? event.key.toUpperCase() : event.key
      settings.pushToTalk = { key: event.keyCode, label }
    } else {
      const button = ({ 1: [4, 'Middle mouse button'], 3: [5, 'Mouse button 4'], 4: [6, 'Mouse button 5'] } as const)[event.button]
      if (!button) return
      settings.pushToTalk = { key: button[0], label: button[1] }
    }
    recording = false
    voice.applyInputMode()
  }

  // ---- server ------------------------------------------------------------------------------

  let serverName = $state(untrack(() => chat.serverName))
</script>

<svelte:window onkeydowncapture={record} onmousedowncapture={record} />

<Dialog title="Settings" width={680} {onclose}>
  <div class="layout">
    <nav aria-label="Settings pages">
      {#each pages as item (item.id)}
        <button class={{ current: page === item.id }} aria-current={page === item.id} onclick={() => (page = item.id)}>{item.label}</button>
      {/each}
      <button class="out" onclick={() => (voice.leave(), chat.signOut())}>Sign out</button>
    </nav>

    <div class="page">
      {#if page === 'profile'}
        <div class="picture">
          <Avatar user={chat.self} size={72} />
          <button class="button" onclick={changeAvatar} disabled={busy}>{busy ? 'Uploading…' : 'Change picture'}</button>
          {#if chat.self?.avatar}<button class="button" onclick={() => saveProfile(null)}>Remove</button>{/if}
        </div>
        <form onsubmit={(e) => (e.preventDefault(), saveProfile(chat.self?.avatar))}>
          <label class="field"><span>Name</span><input class="input" bind:value={name} maxlength="32" required /></label>
          <button class="button primary">Save</button>
        </form>
        {#if !chat.discord}
        <form onsubmit={changePassword}>
          <h3>Change password</h3>
          <label class="field"><span>Current password</span><input class="input" type="password" bind:value={oldPassword} autocomplete="current-password" required /></label>
          <label class="field"><span>New password</span><input class="input" type="password" bind:value={newPassword} minlength="8" autocomplete="new-password" required /></label>
          <button class="button">Change password</button>
        </form>
        {/if}
      {:else if page === 'sound'}
        <label class="field">
          <span>Microphone</span>
          <select class="input" bind:value={settings.microphone} onchange={() => voice.reopenMicrophone()}>
            <option value="">Windows default</option>
            {#each devices.filter((d) => d.kind === 'audioinput') as device (device.deviceId)}<option value={device.deviceId}>{device.label}</option>{/each}
          </select>
        </label>
        <label class="field">
          <span>Speakers</span>
          <select class="input" bind:value={settings.speaker} onchange={() => voice.applySpeaker()}>
            <option value="">Windows default</option>
            {#each devices.filter((d) => d.kind === 'audiooutput') as device (device.deviceId)}<option value={device.deviceId}>{device.label}</option>{/each}
          </select>
        </label>
        <div class="field">
          <span>Push to talk</span>
          <div class="row">
            <button class="button" onclick={() => (recording = !recording)}>
              {recording ? 'Press a key or mouse button…' : (settings.pushToTalk?.label ?? 'Choose a key')}
            </button>
            {#if settings.pushToTalk && !recording}
              <button class="button" onclick={() => ((settings.pushToTalk = null), voice.applyInputMode())}>Turn off</button>
            {/if}
          </div>
          <small>
            {settings.pushToTalk
              ? "Works while you're in a game, except in programs running as administrator."
              : 'Off. Your microphone is open whenever you are not muted.'}
          </small>
        </div>
        <fieldset onchange={() => voice.reopenMicrophone()}>
          <legend>Microphone clean-up</legend>
          <label><input type="checkbox" bind:checked={settings.noiseSuppression} />Remove background noise</label>
          <label><input type="checkbox" bind:checked={settings.echoCancellation} />Remove echo from speakers</label>
          <label><input type="checkbox" bind:checked={settings.autoGain} />Even out loud and quiet speech</label>
        </fieldset>
      {:else if page === 'app'}
        <label class="field">
          <span>Theme</span>
          <select class="input" bind:value={settings.theme}>
            <option value="dark">Dark</option>
            <option value="light">Light</option>
            <option value="system">Same as Windows</option>
          </select>
        </label>
        <label class="field">
          <span>Notify me about</span>
          <select class="input" bind:value={settings.notifications}>
            <option value="all">Every message</option>
            <option value="mentions">Mentions and direct messages</option>
            <option value="none">Nothing</option>
          </select>
        </label>
        <fieldset>
          <legend class="visually-hidden">Behaviour</legend>
          <label><input type="checkbox" bind:checked={settings.sounds} />Play sounds</label>
          <label><input type="checkbox" bind:checked={settings.closeToTray} />Keep running in the tray when I close the window</label>
        </fieldset>
      {:else}
        <form onsubmit={async (e) => (e.preventDefault(), (await chat.attempt('rename_server', { name: serverName })) !== undefined && toast('Server renamed.'))}>
          <label class="field"><span>Server name</span><input class="input" bind:value={serverName} maxlength="40" required /></label>
          <button class="button primary">Save</button>
        </form>
        <p class="hint">
          To make someone an admin{chat.discord ? '' : ', reset their password'} or remove them, click their seat at the top of the window. To
          add people, click an empty seat.
        </p>
      {/if}
    </div>
  </div>
</Dialog>

<style>
  .layout {
    display: grid;
    grid-template-columns: 160px minmax(0, 1fr);
    gap: 28px;
    min-height: 400px;
  }
  nav {
    display: grid;
    align-content: start;
    gap: 2px;
    margin-left: -10px;
  }
  nav button {
    padding: 7px 10px;
    border-radius: var(--corner);
    color: var(--soft);
  }
  nav button:hover {
    background: var(--hover);
  }
  nav .current {
    background: var(--raised);
    color: var(--juice-ink);
  }
  nav .out {
    margin-top: 14px;
    color: var(--danger);
  }
  .page {
    display: grid;
    align-content: start;
    gap: 22px;
  }
  form {
    display: grid;
    justify-items: start;
    gap: 12px;
  }
  .field {
    width: 100%;
  }
  .picture,
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .picture {
    gap: 14px;
  }
  fieldset {
    display: grid;
    gap: 9px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  legend {
    margin-bottom: 7px;
    font-weight: 550;
  }
  fieldset label {
    display: flex;
    align-items: center;
    gap: 9px;
  }
</style>
