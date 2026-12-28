<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { intro } from '../lib/intro'
  import * as ipc from '../lib/ipc'
  import { WORDMARK } from '../lib/slice'
  import { errorText, type ApiError } from '../lib/types'
  import Slice from './Slice.svelte'

  /** The server this app was made for. With one, nobody has to paste anything. */
  let home = $state<string | null>()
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

  async function run(work: () => Promise<void>) {
    busy = true
    error = ''
    try {
      await work()
    } catch (e) {
      // Pressing "Cancel" isn't a problem worth mentioning.
      if ((e as ApiError).code !== 'conflict' || !server?.discord) error = errorText(e)
    } finally {
      busy = false
    }
  }

  const check = () =>
    run(async () => {
      // A wrong link is reported at once. Only an answer waits for the logo.
      const shown = new Promise((done) => setTimeout(done, intro.ms))
      ;[server] = await Promise.all([ipc.checkLink(link), shown])
      mode = server.has_invite ? 'join' : 'sign-in'
    })

  void ipc.homeServer().then(goHome)

  function goHome(found: string | null) {
    home = found
    server = null
    error = ''
    if (!found) return
    link = found
    void check()
  }

  /** For someone with an invite, or for another server. */
  function pasteLink() {
    home = null
    server = null
    link = error = ''
  }

  const enter = () =>
    run(async () => {
      if (mode === 'join') await ipc.register(link, username, password, name)
      else await ipc.login(link, username, password)
      await chat.start()
    })

  const enterWithDiscord = () =>
    run(async () => {
      await ipc.discordSignIn(link)
      await chat.start()
    })

  function cancel() {
    void ipc.cancelDiscord()
  }
</script>

<main>
  <!-- Dark until the server answers. -->
  <div class="art" aria-hidden="true">
    <Slice mode={server ? 'lit' : busy ? 'busy' : 'dim'} />
    <pre>{WORDMARK}</pre>
  </div>

  <div class="form">
    {#if !server}
      {#if home}
        <form onsubmit={(e) => (e.preventDefault(), check())}>
          <h1>real juice shit, global</h1>
          {#if busy}
            <p class="hint">Connecting…</p>
          {:else}
            <p class="error" role="alert">{error}</p>
            <button class="button primary">Try again</button>
            <div class="switch"><button type="button" onclick={pasteLink}>Use an invite link</button></div>
          {/if}
        </form>
      {:else if home === null}
        <form onsubmit={(e) => (e.preventDefault(), check())}>
          <h1>Paste your invite link to join</h1>
          <p class="hint">Real Juicers Only.</p>
          <label class="field">
            <span>Link</span>
            <!-- svelte-ignore a11y_autofocus -->
            <input class="input" bind:value={link} placeholder="juicebox://…" autofocus spellcheck="false" />
          </label>
          {#if error}<p class="error" role="alert">{error}</p>{/if}
          <button class="button primary" disabled={busy || !link.trim()}>{busy ? 'Connecting…' : 'Continue'}</button>
        </form>
      {/if}
    {:else if server.discord}
      <form onsubmit={(e) => (e.preventDefault(), enterWithDiscord())}>
        <h1>{server.has_invite || home ? `real juice shit, global   ` : `Sign in to juicebox`}</h1>
        {#if busy}
          <p>Continue in your browser. </p>
          <button type="button" class="button" onclick={cancel}>Cancel</button>
        {:else}
          <p class="hint">
            juicebox sees your Discord name, ID{server.discord_members ? `, picture and whether you're on our server` : ` and picture`}, nothing else. It can't login to your account (message for Donovan and Levi).
          </p>
          {#if error}<p class="error" role="alert">{error}</p>{/if}
          <!-- svelte-ignore a11y_autofocus -->
          <button class="button primary" autofocus>Continue with Discord</button>
          <div class="switch">
            <button type="button" onclick={pasteLink}>{home ? 'Use an invite link' : 'Use a different link'}</button>
          </div>
        {/if} 
      </form>
    {:else}
      <form onsubmit={(e) => (e.preventDefault(), enter())}>
        <h1>{mode === 'join' ? `real juice shit, global` : `Sign in to juicebox`}</h1>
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
          <button type="button" onclick={pasteLink}>Use a different link</button>
        </div>
      </form>
    {/if}
  </div>
</main>

<style>
  main {
    display: grid;
    grid-template-columns: auto minmax(280px, 380px);
    gap: clamp(40px, 7vw, 110px);
    align-items: center;
    justify-content: center;
    height: 100%;
    padding: 32px;
    overflow-y: auto;
  }
  .art {
    display: grid;
    justify-items: center;
    gap: 26px;
  }
  pre {
    margin: 0;
    color: var(--juice);
    font: 9.5px/1.26 var(--mono);
  }
  form {
    display: grid;
    gap: 16px;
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
  @media (max-width: 860px) {
    main {
      grid-template-columns: minmax(280px, 380px);
    }
    .art {
      display: none;
    }
  }
</style>
