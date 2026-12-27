<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import type { Channel } from '../lib/types'
  import { voice } from '../lib/voice.svelte'
  import Avatar from './Avatar.svelte'
  import ChannelDialog from './ChannelDialog.svelte'
  import Icon from './Icon.svelte'

  /** The channel being edited, or the kind of a new one. */
  let editing = $state<Channel | 'text' | 'voice' | null>(null)
</script>

{#snippet edit(channel: Channel)}
  {#if chat.isAdmin}
    <button class="icon-button edit" title="Edit channel" aria-label="Edit {channel.name}" onclick={() => (editing = channel)}>
      <Icon name="gear" size={15} />
    </button>
  {/if}
{/snippet}

{#snippet heading(title: string, kind: 'text' | 'voice' | null)}
  <div class="heading">
    <h2>{title}</h2>
    {#if kind && chat.isAdmin}
      <button class="icon-button" title="New {kind} channel" aria-label="New {kind} channel" onclick={() => (editing = kind)}>
        <Icon name="plus" size={16} />
      </button>
    {/if}
  </div>
{/snippet}

{#snippet pings(channel: number)}
  {#if chat.pings[channel]}<span class="pings" aria-label="{chat.pings[channel]} new">{chat.pings[channel]}</span>{/if}
{/snippet}

<nav aria-label="Channels">
  {@render heading('Channels', 'text')}
  <ul>
    {#each chat.textChannels as channel (channel.id)}
      <li class={['row', { current: chat.current === channel.id, unread: chat.isUnread(channel.id) }]}>
        <button class="open" aria-current={chat.current === channel.id ? 'page' : undefined} onclick={() => chat.open(channel.id)}>
          <Icon name="hash" />
          <span class="name">{channel.name}</span>
          {@render pings(channel.id)}
        </button>
        {@render edit(channel)}
      </li>
    {/each}
  </ul>

  {@render heading('Voice', 'voice')}
  <ul>
    {#each chat.voiceChannels as channel (channel.id)}
      {const people = $derived(chat.voice.filter((m) => m.channel === channel.id))}
      <li class={['row', { joined: voice.channel === channel.id }]}>
        <button class="open" title={voice.channel === channel.id ? 'You are in this call' : 'Join call'} onclick={() => voice.join(channel.id)}>
          <Icon name="voice" />
          <span class="name">{channel.name}</span>
        </button>
        {@render edit(channel)}
      </li>
      {#if people.length}
        <ul class="people">
          {#each people as member (member.user)}
            {const user = $derived(chat.users[member.user])}
            <li data-seat={user?.seat}>
              <Avatar {user} size={24} speaking={!!voice.speaking[member.user]} />
              <span class="name">{user?.name}</span>
              {#if member.deafened}<Icon name="headphones-off" size={15} />
              {:else if member.muted}<Icon name="mic-off" size={15} />{/if}
              {#if member.streaming && member.user !== chat.me}
                {const watching = $derived(member.user in voice.watching)}
                <button
                  class="live"
                  disabled={voice.channel !== channel.id}
                  title={voice.channel === channel.id ? '' : 'Join the call to watch'}
                  onclick={() => (watching ? voice.unwatch(member.user) : voice.watch(member.user))}
                >
                  {watching ? 'Close' : 'Watch'}
                </button>
              {:else if member.streaming}
                <span class="live">Sharing</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    {/each}
  </ul>

  {#if chat.dms.length || chat.channel?.kind === 'dm'}
    {@render heading('Direct messages', null)}
    <ul>
      {#each chat.sorted.filter((c) => c.kind === 'dm' && (c.last_message || c.id === chat.current)) as channel (channel.id)}
        {const user = $derived(chat.users[channel.members.find((m) => m !== chat.me) ?? 0])}
        <li class={['row', { current: chat.current === channel.id, unread: chat.isUnread(channel.id) }]}>
          <button class="open" onclick={() => chat.open(channel.id)}>
            <Avatar {user} size={24} />
            <span class="name">{user?.name}</span>
            {@render pings(channel.id)}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</nav>

{#if editing}<ChannelDialog target={editing} onclose={() => (editing = null)} />{/if}

<style>
  nav {
    overflow-y: auto;
    padding: 4px 8px 16px;
  }
  .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 32px;
    margin-top: 10px;
    padding-left: 8px;
  }
  .heading:first-child {
    margin-top: 0;
  }
  h2 {
    color: var(--soft);
    font-size: var(--small);
    font-weight: 550;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .row {
    display: flex;
    align-items: center;
    border-radius: var(--corner);
    color: var(--soft);
  }
  .row:hover {
    background: var(--hover);
  }
  .row.current {
    background: var(--raised);
    color: var(--juice-ink);
  }
  .row.unread,
  .row.joined {
    color: var(--text);
    font-weight: 600;
  }
  .open {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 8px;
    min-width: 0;
    min-height: 34px;
    padding: 0 8px;
    border-radius: inherit;
  }
  .name {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .edit {
    width: 28px;
    height: 28px;
    margin-right: 3px;
    opacity: 0;
  }
  .row:hover .edit,
  .edit:focus-visible {
    opacity: 1;
  }
  .pings {
    min-width: 20px;
    padding: 0 6px;
    border-radius: 10px;
    background: var(--juice);
    color: var(--on-juice);
    font-size: var(--small);
    line-height: 20px;
    font-weight: 700;
    text-align: center;
  }
  .people {
    padding: 2px 4px 6px 32px;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: 9px;
    min-height: 31px;
    color: var(--soft);
  }
  .people .name {
    color: var(--seat);
  }
  .live {
    padding: 1px 9px;
    border-radius: var(--corner);
    background: var(--juice);
    color: var(--on-juice);
    font-size: var(--small);
    font-weight: 600;
  }
  .live:disabled {
    opacity: 0.6;
  }
</style>
