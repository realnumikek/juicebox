<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { dayName } from '../lib/format'
  import type { Message } from '../lib/types'
  import Dialog from './Dialog.svelte'
  import MessageRow from './MessageRow.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let query = $state('')
  let here = $state(false)
  let results = $state<Message[] | null>(null)
  let more = $state(false)
  let latest = 0

  async function run(append = false) {
    const mine = ++latest
    if (!query.trim()) return void (results = null)
    const before = append ? results?.at(-1)?.id : undefined
    const found = await chat.attempt<Message[]>('search', { query, channel: here ? chat.current : null, before })
    // A newer search has started in the meantime.
    if (mine !== latest || !found) return
    results = append ? [...(results ?? []), ...found] : found
    more = found.length === 25
  }

  $effect(() => {
    void [query, here]
    const timer = setTimeout(run, 200)
    return () => clearTimeout(timer)
  })

  function open(message: Message) {
    onclose()
    void chat.jumpTo(message.channel, message.id)
  }
</script>

<Dialog title="Search messages" width={640} {onclose}>
  <div class="query">
    <!-- svelte-ignore a11y_autofocus -->
    <input class="input" bind:value={query} autofocus aria-label="Search for" placeholder="Words in the message" />
    <label><input type="checkbox" bind:checked={here} />Only in {chat.channel ? chat.titleOf(chat.channel) : 'this channel'}</label>
  </div>
  {#if results}
    <div class="results">
      {#each results as message (message.id)}
        {const channel = $derived(chat.channels[message.channel])}
        {#if channel}
          <div class="result">
            <button class="hint" onclick={() => open(message)}>
              {chat.titleOf(channel)}, {dayName(message.created_at)}. <u>Show in channel</u>
            </button>
            <MessageRow {message} {channel} compact />
          </div>
        {/if}
      {:else}
        <p class="hint">No messages contain all of these words.</p>
      {/each}
      {#if more}<button class="button" onclick={() => run(true)}>Show older results</button>{/if}
    </div>
  {/if}
</Dialog>

<style>
  .query {
    display: grid;
    gap: 10px;
  }
  label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .results {
    display: grid;
    gap: 8px;
    justify-items: stretch;
    max-height: 56vh;
    margin: 0 -10px;
    overflow-y: auto;
  }
  .results > p,
  .results > .button {
    margin: 0 10px;
    justify-self: start;
  }
  .result {
    padding: 8px 0;
    border-radius: var(--corner);
    background: var(--bg);
  }
  .result > button {
    padding: 0 20px 2px;
  }
</style>
