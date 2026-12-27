<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import { settings } from '../lib/settings.svelte'
  import { voice } from '../lib/voice.svelte'
  import Icon from './Icon.svelte'

  const streams = $derived(Object.entries(voice.watching).map(([user, stream]) => ({ user: Number(user), stream })))
  const count = $derived(streams.length + (voice.ownScreen ? 1 : 0))
  let height = $state(56)

  const play = (stream: MediaStream | null) => (video: HTMLVideoElement) => {
    if (video.srcObject !== stream) video.srcObject = stream
  }

  function resize(event: PointerEvent) {
    const bar = event.currentTarget as HTMLElement
    const area = bar.parentElement!.parentElement!.getBoundingClientRect()
    bar.setPointerCapture(event.pointerId)
    bar.onpointermove = (e) => (height = Math.min(88, Math.max(20, ((e.clientY - area.top) / area.height) * 100)))
    bar.onpointerup = () => (bar.onpointermove = null)
  }

  function fullscreen(event: Event) {
    const tile = (event.currentTarget as HTMLElement).closest('figure')!
    if (document.fullscreenElement) void document.exitFullscreen()
    else void tile.requestFullscreen()
  }
</script>

{#if count}
  <section class="stage" style:height="{height}%" aria-label="Shared screens">
    <div class="tiles" style:--columns={count > 1 ? 2 : 1}>
      {#each streams as { user, stream } (user)}
        <figure ondblclick={fullscreen}>
          <!-- svelte-ignore a11y_media_has_caption -->
          <video {@attach play(stream)} autoplay playsinline muted></video>
          {#if voice.paused[user]}
            <p class="notice">Your connection can't keep up, so the picture is on hold. You can still hear everyone.</p>
          {:else if !stream}
            <p class="notice">Loading {chat.nameOf(user)}'s screen…</p>
          {/if}
          <figcaption>
            <span>{chat.nameOf(user)}</span>
            <label title="Stream volume">
              <Icon name="voice" size={16} />
              <span class="visually-hidden">Stream volume</span>
              <input
                type="range"
                min="0"
                max="1.5"
                step="0.05"
                value={settings.streamVolumes[user] ?? 1}
                oninput={(e) => {
                  settings.streamVolumes[user] = e.currentTarget.valueAsNumber
                  voice.applyVolumes()
                }}
              />
            </label>
            <button class="icon-button" title="Full screen" aria-label="Full screen" onclick={fullscreen}><Icon name="expand" /></button>
            <button class="icon-button" title="Stop watching" aria-label="Stop watching" onclick={() => voice.unwatch(user)}><Icon name="close" /></button>
          </figcaption>
        </figure>
      {/each}
      {#if voice.ownScreen}
        <figure>
          <video {@attach play(voice.ownScreen)} autoplay playsinline muted></video>
          <figcaption>
            <span>What you're sharing</span>
            <button class="button" onclick={() => voice.stopShare()}>Stop sharing</button>
          </figcaption>
        </figure>
      {/if}
    </div>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="grip" onpointerdown={resize}></div>
  </section>
{/if}

<style>
  .stage {
    position: relative;
    flex: none;
    background: #000;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(var(--columns), minmax(0, 1fr));
    grid-auto-rows: minmax(0, 1fr);
    gap: 6px;
    height: 100%;
    padding: 6px;
  }
  figure {
    position: relative;
    display: grid;
    min-height: 0;
    margin: 0;
    border-radius: var(--corner);
    overflow: hidden;
    background: #000;
    color: #f6ecdc;
  }
  video {
    width: 100%;
    height: 100%;
    min-height: 0;
    object-fit: contain;
  }
  figcaption {
    position: absolute;
    inset: auto 0 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 24px 10px 8px 14px;
    background: linear-gradient(transparent, #000c);
    font-weight: 550;
    opacity: 0;
    transition: opacity 120ms;
  }
  figure:hover figcaption,
  figure:focus-within figcaption {
    opacity: 1;
  }
  figcaption > span {
    flex: 1;
  }
  figcaption label {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  figcaption input {
    width: 90px;
    accent-color: #f6ecdc;
  }
  figcaption .icon-button {
    color: inherit;
  }
  figcaption .icon-button:hover {
    background: #fff3;
    color: inherit;
  }
  figcaption .button {
    background: #f6ecdc;
    color: #000;
  }
  .notice {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    padding: 24px;
    background: #000a;
    text-align: center;
  }
  .grip {
    position: absolute;
    inset: auto 0 -4px;
    z-index: 1;
    height: 9px;
    cursor: ns-resize;
  }
</style>
