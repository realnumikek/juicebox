<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { clock, fullDate, nameList } from '../lib/format'
  import { isJumbo, mentions, parse, plainText } from '../lib/markdown'
  import type { Channel, Message } from '../lib/types'
  import Attachments from './Attachments.svelte'
  import Avatar from './Avatar.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import Icon from './Icon.svelte'
  import Rich from './Rich.svelte'

  let {
    message,
    channel,
    grouped = false,
    editing = false,
    onedit,
    compact = false,
  }: {
    message: Message
    channel: Channel
    /** Follows another message by the same person, so name and picture are left out. */
    grouped?: boolean
    editing?: boolean
    onedit?: (on: boolean) => void
    /** Shown in search results, without actions. */
    compact?: boolean
  } = $props()

  const author = $derived(chat.users[message.author])
  const mine = $derived(message.author === chat.me)
  const nodes = $derived(parse(message.body))
  const pinged = $derived(!mine && channel.kind !== 'dm' && mentions(message.body, chat.self?.username ?? ''))
  let picking = $state<HTMLElement | null>(null)
  let confirming = $state(false)
  let draft = $state('')

  $effect(() => {
    if (editing) draft = message.body
  })

  function react(emoji: string) {
    const on = !message.reactions.find((r) => r.emoji === emoji)?.users.includes(chat.me)
    void chat.attempt('react', { message: message.id, emoji, on })
  }

  async function save() {
    if (!draft.trim() && !message.attachments.length) return
    if (draft === message.body || (await chat.attempt('edit', { message: message.id, body: draft })) !== undefined) {
      onedit?.(false)
    }
  }

  function onEditKey(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.stopPropagation()
      onedit?.(false)
    } else if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
      event.preventDefault()
      void save()
    }
  }

  function remove() {
    if (!confirming) {
      confirming = true
      setTimeout(() => (confirming = false), 3000)
    } else void chat.attempt('delete', { message: message.id })
  }

  function focusEnd(area: HTMLTextAreaElement) {
    area.focus()
    area.setSelectionRange(area.value.length, area.value.length)
  }
</script>

<article class={{ grouped, pinged, compact, open: !!picking }} data-id={message.id} data-seat={author?.seat}>
  {#if message.reply_to}
    <button class="reply" disabled={!message.reply} onclick={() => message.reply && chat.jumpTo(message.channel, message.reply.id)}>
      <Icon name="reply" size={15} />
      {#if message.reply}
        <b data-seat={chat.users[message.reply.author]?.seat}>{chat.nameOf(message.reply.author)}</b>
        <span>{plainText(message.reply.body) || 'Attachment'}</span>
      {:else}
        <span>The original message was deleted</span>
      {/if}
    </button>
  {/if}

  <div class="gutter">
    {#if grouped}
      <time title={fullDate(message.created_at)}>{clock(message.created_at)}</time>
    {:else}
      <Avatar user={author} size={38} />
    {/if}
  </div>

  <div class="content">
    {#if !grouped}
      <header>
        <strong>{author?.name ?? 'Someone'}</strong>
        <time title={fullDate(message.created_at)}>{clock(message.created_at)}</time>
      </header>
    {/if}
    {#if editing}
      <textarea class="input" bind:value={draft} maxlength="4000" aria-label="Edit message" onkeydown={onEditKey} {@attach focusEnd}></textarea>
      <p class="hint">Enter to save, Escape to cancel</p>
    {:else if message.body}
      <div class={['body selectable', { jumbo: isJumbo(message.body) }]}>
        <Rich {nodes} />{#if message.edited_at}<small class="hint" title={fullDate(message.edited_at)}> (edited)</small>{/if}
      </div>
    {/if}
    {#if message.attachments.length}<Attachments files={message.attachments} />{/if}
    {#if message.reactions.length}
      <div class="reactions">
        {#each message.reactions as { emoji, users } (emoji)}
          <button class={{ mine: users.includes(chat.me) }} title={nameList(users.map((u) => chat.nameOf(u)))} onclick={() => react(emoji)} disabled={compact}>
            {emoji} <span>{users.length}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>

  {#if !compact && !editing}
    <div class="actions">
      <button class="icon-button" title="React" aria-label="React" onclick={(e) => (picking = e.currentTarget)}><Icon name="smile" /></button>
      <button class="icon-button" title="Reply" aria-label="Reply" onclick={() => (chat.room(message.channel).replyTo = message)}><Icon name="reply" /></button>
      {#if mine}
        <button class="icon-button" title="Edit" aria-label="Edit" onclick={() => onedit?.(true)}><Icon name="edit" /></button>
      {/if}
      {#if mine || (chat.isAdmin && channel.kind !== 'dm')}
        <button class={['icon-button', { confirming }]} title={confirming ? 'Click again to delete' : 'Delete'} aria-label={confirming ? 'Click again to delete' : 'Delete'} onclick={remove}>
          <Icon name="trash" />
        </button>
      {/if}
    </div>
  {/if}
</article>

{#if picking}<EmojiPicker anchor={picking} onpick={react} onclose={() => (picking = null)} />{/if}

<style>
  article {
    position: relative;
    display: grid;
    grid-template-columns: 38px minmax(0, 1fr);
    column-gap: 13px;
    margin-top: 11px;
    padding: 4px 20px;
  }
  article.grouped {
    margin-top: 0;
    padding-block: 1px;
  }
  article:hover,
  article.open {
    background: var(--hover);
  }
  article.pinged {
    background: color-mix(in oklab, var(--juice) 9%, transparent);
    box-shadow: inset 3px 0 var(--juice);
  }
  article.compact {
    margin: 0;
    background: none;
    box-shadow: none;
  }
  :global(article.flash) {
    animation: flash 1.6s ease-out;
  }
  @keyframes flash {
    0%,
    40% {
      background: color-mix(in oklab, var(--juice) 26%, transparent);
    }
  }
  .reply {
    grid-column: 2;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    margin-bottom: 1px;
    color: var(--soft);
    font-size: var(--small);
  }
  .reply b {
    flex: none;
    color: var(--seat);
  }
  .reply span {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .reply:hover:not(:disabled) span {
    color: var(--text);
  }
  .gutter {
    grid-column: 1;
    padding-top: 2px;
  }
  .gutter time {
    visibility: hidden;
    display: block;
    margin: 1px -8px 0 -12px;
    font-size: 0.6875rem;
    text-align: center;
    white-space: nowrap;
  }
  article:hover .gutter time {
    visibility: visible;
  }
  time {
    color: var(--soft);
    font-size: var(--small);
    font-variant-numeric: tabular-nums;
  }
  header {
    display: flex;
    align-items: baseline;
    gap: 9px;
    line-height: 1.3;
  }
  header strong {
    color: var(--seat);
    font-weight: 600;
  }
  .body {
    max-width: 78ch;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    cursor: text;
  }
  .jumbo {
    font-size: 2.25rem;
    line-height: 1.3;
  }
  textarea {
    display: block;
    max-height: 50vh;
    margin: 4px 0;
    resize: none;
    field-sizing: content;
  }
  .reactions {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin: 4px 0 3px;
  }
  .reactions button {
    padding: 2px 9px;
    border-radius: var(--corner);
    background: var(--panel);
    font-variant-numeric: tabular-nums;
  }
  .reactions span {
    color: var(--soft);
    font-size: var(--small);
  }
  .reactions button:hover:not(:disabled) {
    background: var(--raised);
  }
  .reactions .mine {
    box-shadow: inset 0 0 0 1px var(--juice);
  }
  .actions {
    position: absolute;
    top: -15px;
    right: 18px;
    display: flex;
    padding: 2px;
    border: 1px solid var(--edge);
    border-radius: var(--corner);
    background: var(--panel);
    opacity: 0;
    pointer-events: none;
  }
  article:hover .actions,
  article.open .actions,
  .actions:focus-within {
    opacity: 1;
    pointer-events: auto;
  }
  .confirming {
    background: var(--danger);
    color: var(--bg);
  }
</style>
