<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import * as ipc from '../lib/ipc'
  import { errorText } from '../lib/types'

  let link = $state('')
  let server = $state<ipc.LinkInfo | null>(null)
  let mode = $state<'join' | 'sign-in'>('join')
  let name = $state('')
  let username = $state('')
  let usernameTouched = $state(false)
  let password = $state('')
  let busy = $state(false)
  let error = $state('')

  // Most people want the same thing twice, so derive the username until they type their own.
  $effect(() => {
    if (mode !== 'join' || usernameTouched) return
    username = name.normalize('NFD').toLowerCase().replace(/\s+/g, '_').replace(/[^a-z0-9_.-]/g, '').slice(0, 20)
  })

  const initial = $derived([...name.trim()][0]?.toUpperCase() ?? '')

  async function run(work: () => Promise<void>) {
    busy = true
    error = ''
    try {
      await work()
    } catch (e) {
      error = errorText(e)
    } finally {
      busy = false
    }
  }

  const check = () =>
    run(async () => {
      server = await ipc.checkLink(link)
      mode = server.has_invite ? 'join' : 'sign-in'
    })

  const enter = () =>
    run(async () => {
      if (mode === 'join') await ipc.register(link, username, password, name)
      else await ipc.login(link, username, password)
      await chat.start()
    })
</script>

<main>
  <div class="form">
    {#if !server}
      <form onsubmit={(e) => (e.preventDefault(), check())}>
        <h1>Paste your link to join</h1>
        <p class="hint">Whoever runs the server can send you one. It works for one person.</p>
        <label class="field">
          <span>Link</span>
          <!-- svelte-ignore a11y_autofocus -->
          <input class="input" bind:value={link} placeholder="hearth://…" autofocus spellcheck="false" />
        </label>
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <button class="button primary" disabled={busy || !link.trim()}>{busy ? 'Connecting…' : 'Continue'}</button>
      </form>
    {:else}
      <form onsubmit={(e) => (e.preventDefault(), enter())}>
        <h1>{mode === 'join' ? `Take a seat at ${server.name}` : `Sign in to ${server.name}`}</h1>
        {#if mode === 'join'}
          <label class="field">
            <span>Your name</span>
            <!-- svelte-ignore a11y_autofocus -->
            <input class="input" bind:value={name} maxlength="32" autofocus required />
          </label>
        {/if}
        <label class="field">
          <span>Username</span>
          <input
            class="input"
            bind:value={username}
            oninput={() => (usernameTouched = true)}
            maxlength="20"
            autocomplete="username"
            spellcheck="false"
            required
          />
          {#if mode === 'join'}<small>For signing in, and for mentioning you as @{username || 'username'}.</small>{/if}
        </label>
        <label class="field">
          <span>Password</span>
          <input
            class="input"
            type="password"
            bind:value={password}
            minlength={mode === 'join' ? 8 : undefined}
            autocomplete={mode === 'join' ? 'new-password' : 'current-password'}
            required
          />
          {#if mode === 'join'}<small>At least 8 characters.</small>{/if}
        </label>
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <button class="button primary" disabled={busy}>
          {#if mode === 'join'}{busy ? 'Joining…' : 'Join'}{:else}{busy ? 'Signing in…' : 'Sign in'}{/if}
        </button>
        <div class="switch">
          {#if server.has_invite}
            <button type="button" onclick={() => ((mode = mode === 'join' ? 'sign-in' : 'join'), (error = ''))}>
              {mode === 'join' ? 'I already have an account' : "I'm new here"}
            </button>
          {/if}
          <button type="button" onclick={() => ((server = null), (error = ''))}>Use a different link</button>
        </div>
      </form>
    {/if}
  </div>

  <!-- The ten seats. Yours fills in as you type your name. -->
  <div class="table" aria-hidden="true">
    {#each { length: 10 } as _, seat}
      <span class={['seat', { taken: seat === 0 && initial }]} data-seat={seat} style:--at="{seat * 36}deg">
        {seat === 0 ? initial : ''}
      </span>
    {/each}
    <span class={['fire', { lit: !!server }]}></span>
  </div>
</main>

<style>
  main {
    display: grid;
    grid-template-columns: minmax(340px, 1fr) minmax(0, 1.1fr);
    height: 100%;
  }
  .form {
    display: grid;
    align-content: center;
    padding: 32px clamp(28px, 7vw, 96px);
  }
  form {
    display: grid;
    gap: 16px;
    max-width: 380px;
  }
  form .button {
    justify-self: start;
    min-width: 120px;
    margin-top: 4px;
  }
  .switch {
    display: flex;
    gap: 20px;
  }
  .switch button {
    color: var(--soft);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .switch button:hover {
    color: var(--text);
  }
  .table {
    --radius: min(30vh, 17vw);
    position: relative;
    display: grid;
    place-items: center;
    background: var(--panel);
  }
  .table > * {
    grid-area: 1 / 1;
  }
  .seat {
    display: grid;
    place-items: center;
    width: calc(var(--radius) * 0.36);
    aspect-ratio: 1;
    border-radius: 32%;
    box-shadow: inset 0 0 0 2px var(--line);
    transform: rotate(var(--at)) translateY(calc(var(--radius) * -1)) rotate(calc(var(--at) * -1));
    font-size: calc(var(--radius) * 0.18);
    font-weight: 700;
    transition:
      background 200ms,
      box-shadow 200ms;
  }
  .seat.taken {
    background: var(--seat);
    color: var(--bg);
    box-shadow: none;
  }
  .fire {
    width: calc(var(--radius) * 0.62);
    aspect-ratio: 1;
    border-radius: 50%;
    background: var(--line);
    transition:
      background 500ms,
      box-shadow 500ms;
  }
  .fire.lit {
    background: var(--live);
    box-shadow: 0 0 calc(var(--radius) * 0.7) color-mix(in oklab, var(--live) 35%, transparent);
  }
  @media (max-width: 720px) {
    main {
      grid-template-columns: 1fr;
    }
    .table {
      display: none;
    }
  }
</style>
