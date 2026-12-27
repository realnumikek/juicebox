<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { dayName } from '../lib/format'
  import { toast } from '../lib/toasts.svelte'
  import type { Invite } from '../lib/types'
  import Dialog from './Dialog.svelte'
  import Icon from './Icon.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let invites = $state<Invite[]>([])
  const isPrivate = /^(127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|169\.254\.|localhost$)/.test(chat.account!.host)
  const free = $derived(10 - chat.members.length)

  $effect(() => void refresh())

  async function refresh() {
    invites = (await chat.attempt<Invite[]>('list_invites')) ?? []
  }

  /** The saved link has no invite in it: juicebox://host:port/#fingerprint */
  const linkFor = (invite: Invite) => chat.account!.link.replace('/#', `/${invite.code}#`)

  async function copy(invite: Invite) {
    await navigator.clipboard.writeText(linkFor(invite))
    toast('Link copied. Send it to one person.')
  }

  async function create() {
    const invite = await chat.attempt<Invite>('create_invite')
    if (!invite) return
    invites.unshift(invite)
    await copy(invite)
  }

  async function revoke(invite: Invite) {
    await chat.attempt('revoke_invite', { code: invite.code })
    await refresh()
  }
</script>

<Dialog title="Invite people" {onclose}>
  <p>
    {free === 0 ? 'All ten seats are taken.' : `${free} of 10 seats ${free === 1 ? 'is' : 'are'} free.`}
    Each link works once and lasts seven days.
  </p>
  {#if isPrivate}
    <p class="hint">
      You're connected through {chat.account!.host}, a private address, so these links only work on your own network.
      Sign in again with the server's public address to invite people elsewhere.
    </p>
  {/if}
  <button class="button primary" onclick={create} disabled={free === 0}>Copy a new link</button>
  {#if invites.length}
    <ul>
      {#each invites as invite (invite.code)}
        <li>
          <span>
            Not used yet<br />
            <small class="hint">Expires {dayName(invite.expires_at)}</small>
          </span>
          <button class="icon-button" title="Copy link" aria-label="Copy link" onclick={() => copy(invite)}><Icon name="copy" /></button>
          <button class="icon-button" title="Cancel this link" aria-label="Cancel this link" onclick={() => revoke(invite)}><Icon name="trash" /></button>
        </li>
      {/each}
    </ul>
  {/if}
</Dialog>

<style>
  .button {
    justify-self: start;
  }
  ul {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
  }
  li span {
    flex: 1;
  }
</style>
