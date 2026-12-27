<script lang="ts">
  import Logo from '../src/ui/Logo.svelte'
  import large from '../src-tauri/icons/juicebox.svg'
  import icon from '../src-tauri/icons/icon.ico'
  import { groups, scenes } from './scenes'

  const sizes = [
    { id: 'normal', label: 'Normal window', width: 1120, height: 720 },
    { id: 'small', label: 'Smallest window', width: 640, height: 460 },
    { id: 'large', label: 'Large window', width: 1600, height: 950 },
  ]

  // Kept in the address, so that reloading after a change comes back to the same place.
  const saved = new URLSearchParams(location.hash.slice(1))
  let id = $state(saved.get('id') ?? 'chat')
  let theme = $state(saved.get('theme') ?? 'dark')
  let size = $state(saved.get('size') ?? 'normal')
  let filter = $state('')
  let round = $state(0)
  let area = $state({ width: 0, height: 0 })

  /** The pictures inside the icon file, which are what Windows shows at each size. */
  async function insideIcon() {
    const file = await (await fetch(icon)).arrayBuffer()
    const view = new DataView(file)
    return Array.from({ length: view.getUint16(4, true) }, (_, i) => {
      const entry = 6 + 16 * i
      const start = view.getUint32(entry + 12, true)
      const picture = new Blob([file.slice(start, start + view.getUint32(entry + 8, true))], { type: 'image/png' })
      return { size: view.getUint8(entry) || 256, url: URL.createObjectURL(picture) }
    })
  }

  const scene = $derived(scenes.find((s) => s.id === id))
  const frame = $derived(sizes.find((s) => s.id === size)!)
  const scale = $derived(Math.min(1, (area.width - 48) / frame.width, (area.height - 48) / frame.height))
  const shown = $derived(
    groups
      .map((group) => ({
        ...group,
        scenes: group.scenes.filter((s) => `${group.title} ${s.title} ${s.about}`.toLowerCase().includes(filter.toLowerCase())),
      }))
      .filter((group) => group.scenes.length),
  )

  $effect(() => {
    history.replaceState(null, '', `#${new URLSearchParams({ id, theme, size })}`)
  })

  function step(by: number) {
    const at = scenes.findIndex((s) => s.id === id)
    id = scenes[(at + by + scenes.length) % scenes.length]!.id
    document.querySelector(`[data-scene="${id}"]`)?.scrollIntoView({ block: 'nearest' })
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      step(event.key === 'ArrowDown' ? 1 : -1)
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="gallery">
  <nav aria-label="Screens">
    <header><Logo /><h1>juicebox demo</h1></header>
    <input class="input" placeholder="Find a screen" aria-label="Find a screen" bind:value={filter} />
    <div class="list">
      {#each shown as group (group.title)}
        <h2>{group.title}</h2>
        {#each group.scenes as s (s.id)}
          <button data-scene={s.id} class={{ current: s.id === id }} aria-current={s.id === id} onclick={() => ((id = s.id), round++)}>{s.title}</button>
        {/each}
      {:else}
        <p class="hint">No screen has that in its name.</p>
      {/each}
      {#if !filter}
        <h2>App icon</h2>
        <button data-scene="icon" class={{ current: id === 'icon' }} onclick={() => (id = 'icon')}>Sizes</button>
      {/if}
    </div>
  </nav>

  <section>
    <div class="bar">
      <div class="about">
        <h3>{scene?.title ?? 'App icon'}</h3>
        <p class="hint">{scene?.about ?? 'From the smallest size in a title bar to the largest in the installer.'}</p>
      </div>
      {#if scene}
        <select class="input" bind:value={theme} aria-label="Theme">
          <option value="dark">Dark</option>
          <option value="light">Light</option>
        </select>
        <select class="input" bind:value={size} aria-label="Window size">
          {#each sizes as s (s.id)}<option value={s.id}>{s.label}</option>{/each}
        </select>
        <button class="button" title="Start this screen again" onclick={() => round++}>Restart</button>
      {/if}
    </div>

    <div class="stage" bind:clientWidth={area.width} bind:clientHeight={area.height}>
      {#if scene}
        <div class="window" style:width="{frame.width * scale}px" style:height="{frame.height * scale}px">
          {#key `${id} ${theme} ${round}`}
            <iframe
              title={scene.title}
              src="scene.html?id={id}&theme={theme}"
              style:width="{frame.width}px"
              style:height="{frame.height}px"
              style:scale
            ></iframe>
          {/key}
        </div>
      {:else}
        <div class="icons">
          <img src={large} alt="" width="360" height="360" />
          {#await insideIcon() then pictures}
            {#each ['#f5f5f7', '#1c1c1e'] as back (back)}
              <div class="dock" style:background={back}>
                {#each pictures.filter((p) => p.size <= 128) as { size, url } (size)}
                  <img src={url} alt="{size} pixels" title="{size} pixels" width={size} height={size} />
                {/each}
              </div>
            {/each}
          {/await}
        </div>
      {/if}
    </div>
  </section>
</div>

<style>
  .gallery {
    display: grid;
    grid-template-columns: 264px minmax(0, 1fr);
    height: 100%;
  }
  nav {
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr);
    gap: 14px;
    min-height: 0;
    padding: 16px 0 0 16px;
    background: var(--panel);
    border-right: 1px solid var(--line);
  }
  header {
    display: flex;
    align-items: center;
    gap: 11px;
  }
  h1 {
    font-size: var(--large);
  }
  nav .input {
    width: calc(100% - 16px);
  }
  .list {
    display: flex;
    flex-direction: column;
    padding: 0 12px 20px 0;
    overflow-y: auto;
  }
  h2 {
    margin: 14px 0 4px 10px;
    color: var(--soft);
    font-size: var(--small);
    font-weight: 550;
  }
  h2:first-child {
    margin-top: 0;
  }
  .list button {
    flex: none;
    padding: 5px 10px;
    border-radius: var(--corner);
  }
  .list button:hover {
    background: var(--hover);
  }
  .list .current {
    background: var(--raised);
    color: var(--juice-ink);
  }
  section {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    min-width: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 24px;
    border-bottom: 1px solid var(--line);
  }
  .bar .input {
    width: auto;
  }
  .about {
    flex: 1;
    min-width: 0;
  }
  .stage {
    display: grid;
    place-items: center;
    min-height: 0;
    overflow: hidden;
    /* The logo's unlit dots, so that the edge of a black window stays visible. */
    background: radial-gradient(circle, var(--raised) 1.2px, transparent 1.6px) 0 0 / 14px 14px;
  }
  .window {
    border: 1px solid var(--edge);
    box-sizing: content-box;
    background: #000;
    overflow: hidden;
  }
  iframe {
    display: block;
    border: 0;
    transform-origin: 0 0;
  }
  .icons {
    display: grid;
    justify-items: center;
    gap: 22px;
  }
  .dock {
    display: flex;
    align-items: flex-end;
    gap: 24px;
    padding: 20px 28px;
    border-radius: 22px;
  }
</style>
