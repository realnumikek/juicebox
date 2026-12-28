<script lang="ts">
  import { chat } from './lib/chat.svelte'
  import * as ipc from './lib/ipc'
  import { watchSettings } from './lib/settings.svelte'
  import { dismiss, toasts, toastError } from './lib/toasts.svelte'
  import { voice } from './lib/voice.svelte'
  import Join from './ui/Join.svelte'
  import Shell from './ui/Shell.svelte'

  watchSettings()
  chat.start().catch(toastError)

  $effect(() => void ipc.setBusy(!!voice.channel || chat.unsent))

  let opening = $state(true)
  $effect(() => {
    if (chat.phase === 'signed-out') opening = false
  })
</script>

<!-- The browser's own menu only makes sense where there is text to copy or edit. -->
<svelte:document
  oncontextmenu={(e) => {
    const target = e.target as HTMLElement
    if (!target.closest('input, textarea, .selectable')) e.preventDefault()
  }}
/>

{#if chat.phase === 'signed-out'}
  <Join />
{:else if chat.phase === 'signed-in'}
  <Shell {opening} />
{/if}

<div class="toasts" role="status">
  {#each toasts as toast (toast.id)}
    <button class={['toast', { bad: toast.tone === 'error' }]} onclick={() => dismiss(toast.id)}>{toast.text}</button>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    /* Below the seats. Further down they would cover the message box. */
    top: 74px;
    right: 18px;
    z-index: 50;
    display: grid;
    gap: 8px;
    justify-items: end;
    pointer-events: none;
  }
  .toast {
    max-width: 380px;
    padding: 11px 15px;
    border-radius: var(--corner);
    background: var(--text);
    color: var(--bg);
    box-shadow: 0 8px 24px #0005;
    pointer-events: auto;
    animation: arrive 160ms ease-out;
  }
  .toast.bad {
    background: var(--danger);
  }
  @keyframes arrive {
    from {
      opacity: 0;
      translate: 0 -8px;
    }
  }
</style>
