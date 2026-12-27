<script lang="ts">
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'

  let {
    title,
    width = 440,
    onclose,
    children,
  }: { title: string; width?: number; onclose: () => void; children: Snippet } = $props()

  function show(dialog: HTMLDialogElement) {
    dialog.showModal()
  }
</script>

<!-- A native dialog brings focus handling and Escape with it. -->
<dialog
  {@attach show}
  style:width="{width}px"
  aria-label={title}
  {onclose}
  onpointerdown={(e) => e.target === e.currentTarget && e.currentTarget.close()}
>
  <div class="content">
    <header>
      <h2>{title}</h2>
      <form method="dialog"><button class="icon-button" aria-label="Close"><Icon name="close" /></button></form>
    </header>
    {@render children()}
  </div>
</dialog>

<style>
  dialog {
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - 32px);
    padding: 0;
    border: 1px solid var(--edge);
    border-radius: var(--corner);
    background: var(--panel);
    color: var(--text);
  }
  dialog::backdrop {
    background: #000000bf;
  }
  .content {
    display: grid;
    gap: 18px;
    padding: 20px 22px 22px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-right: -8px;
  }
</style>
