<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { chat } from '../lib/chat.svelte'
  import { clock, dayName, nameList, sameDay } from '../lib/format'
  import type { Channel, Message } from '../lib/types'
  import Composer from './Composer.svelte'
  import Icon from './Icon.svelte'
  import MessageRow from './MessageRow.svelte'

  let { channel }: { channel: Channel } = $props()

  const room = untrack(() => chat.room(channel.id))
  const waiting = $derived(chat.outgoing.filter((o) => o.channel === channel.id))
  const typing = $derived(Object.keys(chat.typing[channel.id] ?? {}).map((id) => chat.nameOf(Number(id))))
  let list = $state<HTMLElement>()
  let content = $state<HTMLElement>()
  /** Whether the newest message is in view and new ones should scroll in. */
  let pinned = $state(true)
  let editing = $state<number | null>(null)
  let placed = false

  const GROUP_MS = 7 * 60_000

  function groups(message: Message, previous: Message | undefined): boolean {
    return (
      !!previous &&
      previous.author === message.author &&
      !message.reply_to &&
      message.created_at - previous.created_at < GROUP_MS &&
      sameDay(message.created_at, previous.created_at) &&
      previous.id !== room.unreadFrom
    )
  }

  // ---- scrolling ---------------------------------------------------------------------------
  // Before every change, remember which message is at the top of the view and where. Afterwards put
  // it back exactly there. That covers older messages arriving above as well as trimming.

  let anchor: { id: string; top: number } | null = null

  $effect.pre(() => {
    void room.messages
    void room.messages.length
    untrack(() => {
      if (!list || pinned) return void (anchor = null)
      const edge = list.getBoundingClientRect().top
      const rows = list.querySelectorAll<HTMLElement>('article[data-id]')
      const first = [...rows].find((row) => row.getBoundingClientRect().bottom > edge)
      anchor = first ? { id: first.dataset.id!, top: first.getBoundingClientRect().top } : null
    })
  })

  $effect(() => {
    const count = room.messages.length + waiting.length
    untrack(() => {
      if (!list || !count) return
      if (!placed) {
        placed = true
        const divider = list.querySelector('.unread')
        if (divider) divider.scrollIntoView({ block: 'center' })
        else list.scrollTop = list.scrollHeight
        size = measure(list)
        onscroll()
      } else if (pinned) list.scrollTop = list.scrollHeight
      else if (anchor) {
        const row = list.querySelector(`article[data-id="${anchor.id}"]`)
        if (row) list.scrollTop += row.getBoundingClientRect().top - anchor.top
      }
    })
  })

  function toEnd(target: HTMLElement) {
    target.scrollTop = target.scrollHeight
    // A message being edited is more important than the newest one.
    target.querySelector('textarea')?.scrollIntoView({ block: 'nearest' })
  }

  // Pictures loading, the window resizing and the composer growing must not push the end out of view.
  $effect(() => {
    if (!list || !content) return
    const target = list
    const observer = new ResizeObserver(() => {
      if (pinned) toEnd(target)
    })
    observer.observe(content)
    observer.observe(target)
    return () => observer.disconnect()
  })

  const measure = (element: HTMLElement) => `${element.clientHeight}/${element.scrollHeight}`
  let size = ''

  function onscroll() {
    if (!list) return
    // A shared screen opening or a picture loading also moves the end out of view. That is not
    // somebody scrolling up, so stay with the newest message.
    const resized = size !== measure(list)
    size = measure(list)
    if (pinned && resized) toEnd(list)
    const below = list.scrollHeight - list.scrollTop - list.clientHeight
    pinned = room.atEnd && below < 48
    if (list.scrollTop < 700) void chat.loadOlder(channel.id)
    if (below < 700) void chat.loadNewer(channel.id)
  }

  $effect(() => {
    if (pinned && chat.focused && room.atEnd && channel.last_message) chat.markRead(channel.id)
  })

  $effect(() => {
    const target = room.jumpTo
    if (!target || !room.messages.some((m) => m.id === target)) return
    void tick().then(() => {
      const row = list?.querySelector<HTMLElement>(`article[data-id="${target}"]`)
      if (!row) return
      pinned = false
      row.scrollIntoView({ block: 'center' })
      row.classList.add('flash')
      setTimeout(() => row.classList.remove('flash'), 1600)
      room.jumpTo = null
    })
  })

  async function toPresent() {
    if (!room.atEnd) await chat.jumpToPresent(channel.id)
    pinned = true
    await tick()
    if (list) list.scrollTop = list.scrollHeight
  }

  function editLast() {
    editing = room.messages.findLast((m) => m.author === chat.me)?.id ?? null
  }
</script>

<header>
  {#if channel.kind === 'text'}<Icon name="hash" />{/if}
  <h2>{chat.titleOf(channel)}</h2>
  {#if channel.topic}<p class="hint selectable" title={channel.topic}>{channel.topic}</p>{/if}
</header>

<div class="list" bind:this={list} {onscroll}>
  <div class="content" bind:this={content}>
    {#if room.atStart}
      <p class="start hint">
        {#if channel.kind === 'dm'}Only you and {chat.titleOf(channel)} can see this conversation.
        {:else if room.messages.length}This is where {channel.name} begins.
        {:else}Nothing here yet. Write the first message.{/if}
      </p>
    {:else if room.failed}
      <p class="start hint">
        Couldn't load messages. <button class="button" onclick={() => chat.retryLoad(channel.id)}>Try again</button>
      </p>
    {/if}

    {#each room.messages as message, i (message.id)}
      {const previous = $derived(room.messages[i - 1])}
      {#if !previous ? room.atStart : !sameDay(previous.created_at, message.created_at)}
        <div class="divider">{dayName(message.created_at)}</div>
      {/if}
      {#if previous && previous.id === room.unreadFrom && message.author !== chat.me}
        <div class="divider unread">New</div>
      {/if}
      <MessageRow
        {message}
        {channel}
        grouped={groups(message, previous)}
        editing={editing === message.id}
        onedit={(on) => (editing = on ? message.id : null)}
      />
    {/each}

    {#each waiting as outgoing (outgoing.nonce)}
      <div class={['waiting', { failed: outgoing.error }]}>
        <span class="text">{outgoing.body || outgoing.attachments.map((a) => a.name).join(', ')}</span>
        {#if outgoing.error}
          <span class="error">{outgoing.error}</span>
          <button class="button" onclick={() => chat.retry(outgoing.nonce)}>Send again</button>
          <button class="button" onclick={() => chat.discard(outgoing.nonce)}>Discard</button>
        {:else if !chat.online}
          <span class="hint">Sends when you're back online</span>
        {:else}
          <time class="hint">{clock(outgoing.created_at)}</time>
        {/if}
      </div>
    {/each}
  </div>
</div>

<div class="foot">
  {#if !pinned && room.messages.length}
    <button class="button present" onclick={toPresent}>
      <Icon name="down" size={16} />{chat.isUnread(channel.id) ? 'New messages' : 'Latest messages'}
    </button>
  {/if}
  <Composer {channel} {room} oneditlast={editLast} onsent={toPresent} />
  <p class="typing hint" aria-live="polite">
    {#if typing.length > 3}Several people are typing…
    {:else if typing.length}{nameList(typing)} {typing.length === 1 ? 'is' : 'are'} typing…{/if}
  </p>
</div>

<style>
  header {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    min-height: 48px;
    padding: 0 20px;
    border-bottom: 1px solid var(--line);
  }
  header h2,
  header p {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  header h2 {
    flex: none;
    max-width: 70%;
  }
  header p {
    margin-left: 6px;
  }
  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* Positions are restored by hand above. */
    overflow-anchor: none;
  }
  .content {
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    min-height: 100%;
    padding: 16px 0 10px;
  }
  .start {
    padding: 12px 20px;
  }
  .divider {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 18px 20px 6px;
    color: var(--soft);
    font-size: var(--small);
  }
  .divider::after {
    content: '';
    flex: 1;
    height: 6px;
    background: var(--raised);
    mask: radial-gradient(circle closest-side, #000 72%, transparent 76%) 0 0 / 8px 6px;
  }
  .divider.unread {
    margin-block: 10px 4px;
    color: var(--juice-ink);
    font-weight: 600;
  }
  .divider.unread::after {
    background: var(--juice);
  }
  .waiting {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    padding: 2px 20px 2px 71px;
  }
  .waiting .text {
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    opacity: 0.55;
  }
  .foot {
    position: relative;
    flex: none;
    padding: 0 16px;
  }
  .present {
    position: absolute;
    top: -46px;
    right: 24px;
    background: var(--panel);
  }
  .typing {
    height: 24px;
    padding: 2px 6px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
</style>
