<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { settings } from '../lib/settings.svelte'
  import { toast } from '../lib/toasts.svelte'
  import type { User } from '../lib/types'
  import { voice } from '../lib/voice.svelte'
  import Avatar from './Avatar.svelte'
  import Icon from './Icon.svelte'

  let { user, anchor, onclose }: { user: User; anchor: HTMLElement; onclose: () => void } = $props()

  const isMe = $derived(user.id === chat.me)
  const inCall = $derived(chat.voice.some((m) => m.user === user.id && m.channel === voice.channel))
  const rank = { member: 0, admin: 1, owner: 2 }
  const canManage = $derived(!isMe && !user.removed && rank[chat.self?.role ?? 'member'] > rank[user.role])
  const isOwner = $derived(chat.self?.role === 'owner')
  let confirming = $state(false)
  let password = $state('')

  function place(card: HTMLElement) {
    const at = anchor.getBoundingClientRect()
    card.showPopover()
    const { width, height } = card.getBoundingClientRect()
    card.style.left = `${Math.max(8, Math.min(at.left, innerWidth - width - 8))}px`
    card.style.top = `${at.bottom + 8 + height > innerHeight ? Math.max(8, at.top - height - 8) : at.bottom + 8}px`
  }

  async function reset() {
    const answer = await chat.attempt<{ password: string }>('reset_password', { user: user.id })
    if (answer) password = answer.password
  }

  async function remove() {
    if (!confirming) return void (confirming = true)
    onclose()
    if ((await chat.attempt('remove_member', { user: user.id })) !== undefined) toast(`${user.name} was removed.`)
  }
</script>

<div class="menu card" popover="auto" {@attach place} ontoggle={(e) => e.newState === 'closed' && onclose()}>
  <div class="who" data-seat={user.seat}>
    <Avatar {user} size={52} />
    <div>
      <h2>{user.name}</h2>
      <p class="hint selectable">
        @{user.username}{user.role === 'owner' ? ', owner' : user.role === 'admin' ? ', admin' : ''}
      </p>
    </div>
  </div>

  {#if inCall && !isMe}
    <label class="volume">
      <span>Volume <output>{Math.round((settings.volumes[user.id] ?? 1) * 100)}%</output></span>
      <input
        type="range"
        min="0"
        max="2"
        step="0.05"
        value={settings.volumes[user.id] ?? 1}
        oninput={(e) => {
          settings.volumes[user.id] = e.currentTarget.valueAsNumber
          voice.applyVolumes()
        }}
      />
    </label>
  {/if}

  {#if isMe}
    <button onclick={() => (chat.setStatus(settings.status === 'dnd' ? 'online' : 'dnd'), onclose())}>
      <Icon name={settings.status === 'dnd' ? 'smile' : 'mic-off'} />
      {settings.status === 'dnd' ? 'Turn off do not disturb' : 'Do not disturb'}
    </button>
  {:else if !user.removed}
    <button onclick={() => (chat.openDm(user.id), onclose())}><Icon name="message" />Message {user.name}</button>
  {/if}

  {#if canManage}
    <hr />
    {#if isOwner}
      <button
        onclick={() =>
          (chat.attempt('set_role', { user: user.id, role: user.role === 'admin' ? 'member' : 'admin' }), onclose())}
      >
        <Icon name="invite" />{user.role === 'admin' ? 'Remove as admin' : 'Make admin'}
      </button>
    {/if}
    {#if password}
      <p class="password">New password: <b class="selectable">{password}</b><br />Send it to {user.name}. It won't be shown again.</p>
    {:else if !chat.discord}
      <button onclick={reset}><Icon name="edit" />Reset password</button>
    {/if}
    <button class="danger" onclick={remove}>
      <Icon name="exit" />{confirming ? `Really remove ${user.name}?` : 'Remove from server'}
    </button>
  {/if}
</div>

<style>
  .card {
    width: 264px;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 8px 12px;
  }
  .who h2 {
    color: var(--seat);
    line-height: 1.2;
    overflow-wrap: anywhere;
  }
  .volume {
    display: grid;
    gap: 2px;
    padding: 4px 9px 10px;
  }
  .volume span {
    display: flex;
    justify-content: space-between;
  }
  output {
    color: var(--soft);
    font-variant-numeric: tabular-nums;
  }
  hr {
    margin: 6px 4px;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .password {
    padding: 7px 9px;
    font-size: var(--small);
  }
  .password b {
    font-family: var(--mono);
    font-size: 0.9375rem;
  }
  .danger {
    color: var(--danger);
  }
  .selectable {
    user-select: text;
    cursor: text;
  }
</style>
