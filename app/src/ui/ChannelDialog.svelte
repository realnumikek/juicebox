<script lang="ts">
  import { untrack } from 'svelte'
  import { chat } from '../lib/chat.svelte'
  import type { Channel } from '../lib/types'
  import Dialog from './Dialog.svelte'

  let { target, onclose }: { target: Channel | 'text' | 'voice'; onclose: () => void } = $props()

  const existing = untrack(() => (typeof target === 'string' ? null : target))
  const kind = untrack(() => (typeof target === 'string' ? target : target.kind))
  let name = $state(existing?.name ?? '')
  let topic = $state(existing?.topic ?? '')
  let confirming = $state(false)

  async function save(event: SubmitEvent) {
    event.preventDefault()
    if (existing) {
      if ((await chat.attempt('update_channel', { channel: existing.id, name, topic })) !== undefined) onclose()
      return
    }
    const created = await chat.attempt<Channel>('create_channel', { name, kind })
    if (!created) return
    chat.channels[created.id] = created
    if (kind === 'text') chat.open(created.id)
    onclose()
  }

  async function remove() {
    if (!confirming) return void (confirming = true)
    if ((await chat.attempt('delete_channel', { channel: existing!.id })) !== undefined) onclose()
  }

  /** Swaps places with the neighbour above or below. */
  function move(by: number) {
    const list = (kind === 'text' ? chat.textChannels : chat.voiceChannels).map((c) => c.id)
    const at = list.indexOf(existing!.id)
    const to = at + by
    if (to < 0 || to >= list.length) return
    ;[list[at], list[to]] = [list[to]!, list[at]!]
    const others = (kind === 'text' ? chat.voiceChannels : chat.textChannels).map((c) => c.id)
    void chat.attempt('reorder_channels', { order: kind === 'text' ? [...list, ...others] : [...others, ...list] })
  }
</script>

<Dialog title={existing ? `Edit ${existing.name}` : `New ${kind} channel`} {onclose}>
  <form onsubmit={save}>
    <label class="field">
      <span>Name</span>
      <input class="input" bind:value={name} maxlength="40" required />
    </label>
    {#if existing && kind === 'text'}
      <label class="field">
        <span>Topic</span>
        <input class="input" bind:value={topic} maxlength="200" />
      </label>
    {/if}
    <div class="buttons">
      <button class="button primary">{existing ? 'Save' : 'Create channel'}</button>
      {#if existing}
        <button type="button" class="button" onclick={() => move(-1)}>Move up</button>
        <button type="button" class="button" onclick={() => move(1)}>Move down</button>
      {/if}
    </div>
  </form>
  {#if existing}
    <div class="delete">
      <p class="hint">
        {kind === 'text' ? 'Deleting a channel also deletes all its messages and files, for everyone.' : 'Anyone in this call will be disconnected.'}
      </p>
      <button class="button danger" onclick={remove}>
        {confirming ? `Really delete ${existing.name}?` : 'Delete channel'}
      </button>
    </div>
  {/if}
</Dialog>

<style>
  form {
    display: grid;
    gap: 16px;
  }
  .buttons {
    display: flex;
    gap: 8px;
  }
  .delete {
    display: grid;
    justify-items: start;
    gap: 10px;
    padding-top: 16px;
    border-top: 1px solid var(--line);
  }
</style>
