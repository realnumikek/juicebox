<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { settings } from '../lib/settings.svelte'
  import { presets, voice } from '../lib/voice.svelte'
  import Icon from './Icon.svelte'

  const label = $derived(
    { idle: '', joining: 'Joining…', connected: 'In call', reconnecting: 'Reconnecting…' }[voice.status],
  )
  let choosing = $state<HTMLElement>()

  function share() {
    choosing?.hidePopover()
    void voice.startShare()
  }
</script>

<section aria-label="Call">
  <div class="where">
    <strong>{chat.channels[voice.channel]?.name}</strong>
    <span class="hint" title="Round trip to the server">
      {label}{voice.status === 'connected' && voice.ping !== null ? `, ${voice.ping} ms` : ''}
    </span>
  </div>
  {#if settings.pushToTalk && voice.hasMicrophone && !voice.muted && !voice.deafened}
    <p class="hint">Hold {settings.pushToTalk.label} to talk</p>
  {/if}
  <div class="buttons">
    <button class={{ off: voice.muted || voice.deafened || !voice.hasMicrophone }} title="{voice.muted ? 'Unmute' : 'Mute'} (Ctrl+Shift+M)" aria-label="Mute" aria-pressed={voice.muted} onclick={() => voice.toggleMute()}>
      <Icon name={voice.muted || voice.deafened || !voice.hasMicrophone ? 'mic-off' : 'mic'} />
    </button>
    <button class={{ off: voice.deafened }} title="{voice.deafened ? 'Undeafen' : 'Deafen'} (Ctrl+Shift+D)" aria-label="Deafen" aria-pressed={voice.deafened} onclick={() => voice.toggleDeafen()}>
      <Icon name={voice.deafened ? 'headphones-off' : 'headphones'} />
    </button>
    {#if voice.sharing}
      <button class="live" title="Stop sharing" aria-label="Stop sharing" onclick={() => voice.stopShare()}><Icon name="screen" /></button>
    {:else}
      <button class="share" title="Share your screen" aria-label="Share your screen" popovertarget="share-menu" disabled={voice.status !== 'connected'}>
        <Icon name="screen" />
      </button>
    {/if}
    <button class="leave" title="Leave call" aria-label="Leave call" onclick={() => voice.leave()}><Icon name="hangup" /></button>
  </div>
</section>

<div id="share-menu" class="menu" popover="auto" bind:this={choosing}>
  <fieldset>
    <legend class="visually-hidden">Quality</legend>
    {#each Object.entries(presets) as [key, preset]}
      <label>
        <input type="radio" name="preset" value={key} bind:group={settings.sharePreset} />
        <span><b>{preset.label}</b><br /><small class="hint">{preset.hint}</small></span>
      </label>
    {/each}
  </fieldset>
  <label><input type="checkbox" bind:checked={settings.shareAudio} /><span>Include sound</span></label>
  <button class="button primary" onclick={share}>Choose what to share</button>
</div>

<style>
  section {
    display: grid;
    gap: 10px;
    margin: 0 8px 8px;
    padding: 12px;
    border-radius: var(--corner);
    border: 1px solid var(--edge);
    background: var(--bg);
  }
  .where {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0 10px;
  }
  .where span {
    font-variant-numeric: tabular-nums;
  }
  .buttons {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
  }
  .buttons button {
    display: grid;
    place-items: center;
    height: 36px;
    border-radius: var(--corner);
    background: var(--hover);
  }
  .buttons button:hover:not(:disabled) {
    background: var(--raised);
    color: var(--juice-ink);
  }
  .buttons button:disabled {
    opacity: 0.4;
  }
  .buttons .off {
    color: var(--danger);
  }
  .buttons .live {
    background: var(--juice);
    color: var(--on-juice);
  }
  .buttons .live:hover {
    background: var(--juice-over);
    color: var(--on-juice);
  }
  .buttons .leave {
    color: var(--danger);
  }
  .share {
    anchor-name: --share;
  }
  .menu {
    position-anchor: --share;
    bottom: anchor(top);
    left: anchor(left);
    margin-bottom: 10px;
    width: 300px;
    padding: 14px;
  }
  .menu:popover-open {
    display: grid;
    gap: 14px;
  }
  .menu button.button {
    justify-content: center;
    padding: 0 14px;
  }
  .menu button.primary:hover {
    background: var(--juice-over);
  }
  fieldset {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  label {
    display: flex;
    align-items: baseline;
    gap: 9px;
    line-height: 1.3;
  }
</style>
