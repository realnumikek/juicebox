<script lang="ts">
  import { fileUrl } from '../lib/ipc'
  import type { User } from '../lib/types'

  let { user, size = 36, speaking = false }: { user: User | undefined; size?: number; speaking?: boolean } = $props()

  const initial = $derived([...(user?.name ?? '?')][0]?.toUpperCase())
</script>

<span class={['avatar', { speaking }]} data-seat={user?.seat ?? 0} style:--size="{size}px" aria-hidden="true">
  {#if user?.avatar}
    <img src={fileUrl(user.avatar)} alt="" draggable="false" />
  {:else}
    {initial}
  {/if}
</span>

<style>
  .avatar {
    display: grid;
    place-items: center;
    flex: none;
    width: var(--size);
    height: var(--size);
    border-radius: 50%;
    background: var(--seat);
    color: var(--bg);
    font-size: calc(var(--size) * 0.48);
    line-height: 1;
    font-weight: 600;
  }
  /* No transition: it changes with every word, and fading it cost more than the rest of a call. */
  .speaking {
    box-shadow:
      0 0 0 2px var(--surface, var(--panel)),
      0 0 0 4px var(--juice);
  }
  img {
    width: 100%;
    height: 100%;
    border-radius: inherit;
    object-fit: cover;
  }
</style>
