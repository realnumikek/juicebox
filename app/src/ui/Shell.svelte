<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import * as ipc from '../lib/ipc'
  import { voice } from '../lib/voice.svelte'
  import CallPanel from './CallPanel.svelte'
  import Icon from './Icon.svelte'
  import Invites from './Invites.svelte'
  import Logo from './Logo.svelte'
  import Room from './Room.svelte'
  import Search from './Search.svelte'
  import Seats from './Seats.svelte'
  import Settings from './Settings.svelte'
  import Sidebar from './Sidebar.svelte'
  import Slice from './Slice.svelte'
  import Stage from './Stage.svelte'

  let dialog = $state<'settings' | 'invites' | 'search' | null>(null)
  let now = $state(Date.now())

  $effect(() => {
    if (chat.online) return
    now = Date.now()
    const timer = setInterval(() => (now = Date.now()), 500)
    return () => clearInterval(timer)
  })
  const wait = $derived(Math.max(0, Math.ceil(((chat.problem?.retryAt ?? 0) - now) / 1000)))

  $effect(() => {
    const listening = ipc.onOpenChannel((channel) => chat.open(channel))
    return () => void listening.then((stop) => stop())
  })

  function onkeydown(event: KeyboardEvent) {
    const key = event.key.toLowerCase()
    if ((event.ctrlKey && key === 'f') || (event.ctrlKey && key === 'k')) {
      event.preventDefault()
      if (chat.loaded) dialog = 'search'
    } else if (event.ctrlKey && event.shiftKey && key === 'm') {
      event.preventDefault()
      voice.toggleMute()
    } else if (event.ctrlKey && event.shiftKey && key === 'd') {
      event.preventDefault()
      voice.toggleDeafen()
    } else if (event.altKey && (key === 'arrowup' || key === 'arrowdown')) {
      event.preventDefault()
      const list = [...chat.textChannels, ...chat.dms]
      const at = list.findIndex((c) => c.id === chat.current)
      const next = list[(at + (key === 'arrowup' ? -1 : 1) + list.length) % list.length]
      if (next) chat.open(next.id)
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="shell">
  <header>
    <h1 title={chat.serverName}><Logo /><span>{chat.serverName || 'Juicebox'}</span></h1>
    {#if chat.loaded}<Seats oninvite={() => (dialog = 'invites')} />{/if}
    <div class="actions">
      <button class="icon-button" title="Search (Ctrl+F)" aria-label="Search" disabled={!chat.loaded} onclick={() => (dialog = 'search')}>
        <Icon name="search" />
      </button>
      <button class="icon-button" title="Settings" aria-label="Settings" onclick={() => (dialog = 'settings')}>
        <Icon name="gear" />
      </button>
    </div>
  </header>

  {#if chat.loaded}
    <aside>
      <Sidebar />
      {#if voice.channel}<CallPanel />{/if}
    </aside>
    <main>
      {#if !chat.online}
        <div class="offline" role="status">
          <span>
            {chat.problem?.reason ?? 'Reconnecting…'}
            {wait > 0 ? `Trying again in ${wait} s.` : 'Trying again…'}
          </span>
          <button onclick={() => ipc.retryNow()}>Try now</button>
        </div>
      {/if}
      <Stage />
      {#key chat.current}
        {#if chat.channel}<Room channel={chat.channel} />{/if}
      {/key}
    </main>
  {:else}
    <div class="connecting" role="status">
      <Slice mode={chat.problem ? 'dim' : 'busy'} pitch={4} />
      {#if chat.problem}
        <p>{chat.problem.reason}</p>
        <p class="hint">{wait > 0 ? `Trying again in ${wait} s` : 'Trying again…'}</p>
        <div>
          <button class="button" onclick={() => ipc.retryNow()}>Try now</button>
          <button class="button" onclick={() => chat.signOut()}>Sign out</button>
        </div>
      {:else}
        <p class="hint">Connecting to {chat.account?.host}…</p>
      {/if}
    </div>
  {/if}
</div>

{#if dialog === 'settings'}<Settings onclose={() => (dialog = null)} />{/if}
{#if dialog === 'invites'}<Invites onclose={() => (dialog = null)} />{/if}
{#if dialog === 'search'}<Search onclose={() => (dialog = null)} />{/if}

<style>
  .shell {
    display: grid;
    grid-template: 'top top' 64px 'side main' minmax(0, 1fr) / 236px minmax(0, 1fr);
    height: 100%;
    background: var(--panel);
  }
  header {
    grid-area: top;
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr) auto;
    align-items: center;
    padding: 0 12px 0 16px;
  }
  h1 {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
    padding-right: 12px;
    font-size: var(--large);
  }
  h1 span {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .actions {
    grid-column: 3;
    display: flex;
    gap: 4px;
  }
  aside {
    grid-area: side;
    display: grid;
    grid-template-rows: minmax(0, 1fr) auto;
  }
  main {
    grid-area: main;
    display: flex;
    flex-direction: column;
    min-width: 0;
    background: var(--bg);
    border: solid var(--line);
    border-width: 1px 0 0 1px;
    overflow: hidden;
  }
  .offline {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    padding: 8px 18px;
    background: var(--juice);
    color: var(--on-juice);
  }
  .offline button {
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .connecting {
    grid-area: side / side / main / main;
    display: grid;
    align-content: center;
    justify-items: center;
    gap: 10px;
    background: var(--bg);
    text-align: center;
  }
  .connecting div {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
</style>
