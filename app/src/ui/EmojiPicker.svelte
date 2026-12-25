<script lang="ts">
  import { searchEmoji } from '../lib/emoji'

  let { anchor, onpick, onclose }: { anchor: HTMLElement; onpick: (emoji: string) => void; onclose: () => void } = $props()

  let query = $state('')
  const found = $derived(searchEmoji(query, 400))

  function place(panel: HTMLElement) {
    const at = anchor.getBoundingClientRect()
    panel.showPopover()
    const { width, height } = panel.getBoundingClientRect()
    panel.style.left = `${Math.max(8, Math.min(at.right - width, innerWidth - width - 8))}px`
    panel.style.top = `${at.top - height - 8 > 8 ? at.top - height - 8 : Math.min(at.bottom + 8, innerHeight - height - 8)}px`
    panel.querySelector('input')?.focus()
  }

  function pick(emoji: string) {
    onpick(emoji)
    onclose()
  }
</script>

<div class="menu picker" popover="auto" {@attach place} ontoggle={(e) => e.newState === 'closed' && onclose()}>
  <input
    class="input"
    placeholder="Search emoji"
    aria-label="Search emoji"
    bind:value={query}
    onkeydown={(e) => e.key === 'Enter' && found[0] && pick(found[0].char)}
  />
  <div class="grid">
    {#each found as emoji (emoji.char)}
      <button title={emoji.name} aria-label={emoji.name} onclick={() => pick(emoji.char)}>{emoji.char}</button>
    {:else}
      <p class="hint">No emoji matches. Press Win + . for the full Windows set.</p>
    {/each}
  </div>
</div>

<style>
  .picker {
    width: 332px;
    padding: 10px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    align-content: start;
    height: 232px;
    margin-top: 8px;
    overflow-y: auto;
  }
  .grid button {
    justify-content: center;
    height: 37px;
    padding: 0;
    font-size: 1.375rem;
  }
  .grid p {
    grid-column: 1 / -1;
    padding: 8px 4px;
  }
</style>
