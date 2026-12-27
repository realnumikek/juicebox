<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import type { User } from '../lib/types'
  import { voice } from '../lib/voice.svelte'
  import Avatar from './Avatar.svelte'
  import Icon from './Icon.svelte'
  import Person from './Person.svelte'

  let { oninvite }: { oninvite: () => void } = $props()

  const seats = $derived.by(() => {
    const seats: (User | null)[] = Array(10).fill(null)
    for (const user of chat.members) seats[user.seat] = user
    return seats
  })
  const status = { online: 'online', idle: 'away', dnd: "doesn't want to be disturbed", offline: 'offline' }
  let open = $state<{ user: User; anchor: HTMLElement } | null>(null)

  function describe(user: User): string {
    const call = chat.voice.find((m) => m.user === user.id)
    const where = call ? `, in ${chat.channels[call.channel]?.name}` : ''
    return `${user.name}, ${status[user.status]}${where}${call?.streaming ? ', sharing their screen' : ''}`
  }
</script>

<!-- Ten seats are all there will ever be, so everyone is always in view. -->
<ul aria-label="Members">
  {#each seats as user, seat}
    <li>
      {#if user}
        {const call = $derived(chat.voice.find((m) => m.user === user.id))}
        <button
          class="seat {user.status}"
          title={describe(user)}
          aria-label={describe(user)}
          onclick={(e) => (open = { user, anchor: e.currentTarget })}
        >
          <Avatar {user} size={38} speaking={!!voice.speaking[user.id]} />
          {#if call}
            <span class={['badge', { live: call.streaming }]}>
              <Icon name={call.streaming ? 'screen' : call.deafened ? 'headphones-off' : call.muted ? 'mic-off' : 'voice'} size={12} />
            </span>
          {:else if user.status === 'dnd'}
            <span class="badge dash"></span>
          {/if}
        </button>
      {:else if chat.isAdmin}
        <button class="empty" title="Invite someone to this seat" aria-label="Invite someone to seat {seat + 1}" onclick={oninvite}>
          <Icon name="plus" size={16} />
        </button>
      {:else}
        <span class="empty" title="Free seat"></span>
      {/if}
    </li>
  {/each}
</ul>

{#if open}
  <Person user={chat.users[open.user.id] ?? open.user} anchor={open.anchor} onclose={() => (open = null)} />
{/if}

<style>
  ul {
    display: flex;
    gap: 10px;
    margin: 0;
    padding: 0 0 0 18px;
    list-style: none;
  }
  .seat,
  .empty {
    position: relative;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 50%;
  }
  .offline {
    filter: grayscale(0.85);
    opacity: 0.4;
  }
  .idle {
    opacity: 0.62;
  }
  .seat:hover {
    filter: none;
    opacity: 1;
  }
  .empty {
    color: transparent;
  }
  /* A free seat is a dot that is off: smaller, like the dim ones in the logo. */
  .empty::before {
    content: '';
    position: absolute;
    inset: 9px;
    border-radius: 50%;
    background: var(--raised);
    transition: inset 120ms;
  }
  .empty > :global(svg) {
    position: relative;
  }
  button.empty:hover,
  button.empty:focus-visible {
    color: var(--juice-ink);
  }
  button.empty:hover::before,
  button.empty:focus-visible::before {
    inset: 0;
  }
  .badge {
    position: absolute;
    right: -6px;
    bottom: -5px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: 2px solid var(--panel);
    border-radius: 50%;
    background: var(--text);
    color: var(--bg);
  }
  .badge.live {
    background: var(--juice);
    color: var(--on-juice);
  }
  .badge.dash {
    right: -4px;
    bottom: -3px;
    width: 16px;
    height: 16px;
    background: linear-gradient(var(--panel) 0 0) center / 7px 2px no-repeat var(--danger);
  }
  @media (max-width: 860px) {
    ul {
      gap: 4px;
      padding-left: 0;
    }
  }
</style>
