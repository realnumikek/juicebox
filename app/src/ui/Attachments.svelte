<script lang="ts">
  import { fileSize } from '../lib/format'
  import * as ipc from '../lib/ipc'
  import { toast, toastError } from '../lib/toasts.svelte'
  import type { Attachment } from '../lib/types'
  import Icon from './Icon.svelte'

  let { files }: { files: Attachment[] } = $props()

  let progress = $state<Record<string, number>>({})
  let enlarged = $state<Attachment | null>(null)

  const isImage = (file: Attachment) => /^image\/(png|jpe?g|gif|webp|avif|bmp|svg\+xml)$/.test(file.mime)
  const isVideo = (file: Attachment) => /^video\/(mp4|webm|quicktime)$/.test(file.mime)
  const isAudio = (file: Attachment) => /^audio\//.test(file.mime)

  /** Size on screen, known before the picture loads so that nothing jumps. */
  function fit(file: Attachment, single: boolean) {
    const [maxW, maxH] = single ? [460, 340] : [220, 180]
    const { width: w, height: h } = file
    if (!w || !h) return { width: maxW, height: maxH }
    const scale = Math.min(1, maxW / w, maxH / h)
    return { width: Math.max(48, Math.round(w * scale)), height: Math.max(32, Math.round(h * scale)) }
  }

  async function save(file: Attachment) {
    try {
      const saved = await ipc.saveFile(file.id, file.name, (written) => (progress[file.id] = written))
      if (saved) toast(`Saved ${file.name}.`)
    } catch (error) {
      toastError(error)
    } finally {
      delete progress[file.id]
    }
  }
</script>

<div class="files">
  {#each files as file (file.id)}
    {#if isImage(file)}
      {const size = $derived(fit(file, files.length === 1))}
      <button class="picture" title={file.name} aria-label="Enlarge {file.name}" onclick={() => (enlarged = file)}>
        <img src={ipc.fileUrl(file.id)} alt={file.name} width={size.width} height={size.height} draggable="false" decoding="async" />
      </button>
    {:else if isVideo(file)}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video src={ipc.fileUrl(file.id)} controls preload="metadata"></video>
    {:else}
      <div class="file">
        <Icon name="file" size={24} />
        <span class="about">
          <span class="name">{file.name}</span>
          <small class="hint">
            {file.id in progress ? `${Math.round((progress[file.id]! / file.size) * 100)}% of ` : ''}{fileSize(file.size)}
          </small>
        </span>
        <button class="icon-button" title="Save" aria-label="Save {file.name}" disabled={file.id in progress} onclick={() => save(file)}>
          <Icon name="download" />
        </button>
        {#if isAudio(file)}<audio src={ipc.fileUrl(file.id)} controls preload="none"></audio>{/if}
      </div>
    {/if}
  {/each}
</div>

{#if enlarged}
  {const file = $derived(enlarged)}
  <dialog
    {@attach (dialog) => dialog.showModal()}
    aria-label={file.name}
    onclose={() => (enlarged = null)}
    onclick={(e) => !(e.target as HTMLElement).closest('footer') && e.currentTarget.close()}
  >
    <img src={ipc.fileUrl(file.id)} alt={file.name} />
    <footer>
      <span>{file.name}, {fileSize(file.size)}</span>
      <button class="button" onclick={() => save(file)}>Save</button>
    </footer>
  </dialog>
{/if}

<style>
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
    margin: 5px 0 3px;
  }
  .picture {
    border-radius: var(--corner);
    overflow: hidden;
    background: var(--panel);
    cursor: zoom-in;
  }
  .picture img {
    display: block;
    object-fit: cover;
  }
  video {
    max-width: 460px;
    max-height: 340px;
    border-radius: var(--corner);
    background: #000;
  }
  .file {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 11px;
    width: 340px;
    padding: 10px 10px 10px 14px;
    border-radius: var(--corner);
    background: var(--panel);
    color: var(--soft);
  }
  .about {
    display: grid;
    flex: 1;
    min-width: 0;
    line-height: 1.3;
  }
  .name {
    overflow: hidden;
    color: var(--text);
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  audio {
    width: 100%;
    height: 36px;
  }
  dialog {
    max-width: 100vw;
    max-height: 100vh;
    width: 100vw;
    height: 100vh;
    padding: 24px 24px 12px;
    border: 0;
    background: none;
    color: #fff;
    cursor: zoom-out;
  }
  dialog[open] {
    display: grid;
    grid-template-rows: minmax(0, 1fr) auto;
    justify-items: center;
    gap: 12px;
  }
  dialog::backdrop {
    background: #000d;
  }
  dialog img {
    align-self: center;
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }
  footer {
    display: flex;
    align-items: center;
    gap: 16px;
    cursor: default;
  }
  /* The backdrop is dark in both themes. */
  footer .button {
    color: #fff;
  }
  footer .button:hover {
    color: var(--juice);
  }
</style>
