<script lang="ts">
  import { chat } from '../lib/chat.svelte'
  import * as ipc from '../lib/ipc'
  import type { Node } from '../lib/markdown'
  import { toast, toastError } from '../lib/toasts.svelte'
  import Icon from './Icon.svelte'
  import Self from './Rich.svelte'

  let { nodes }: { nodes: Node[] } = $props()

  let revealed = $state<Record<number, boolean>>({})

  async function copy(text: string) {
    await navigator.clipboard.writeText(text)
    toast('Copied.')
  }
</script>

<!-- Everything is rendered as text nodes and elements. No HTML from a message is ever interpreted.
     The odd formatting keeps stray whitespace out of messages, where it would be visible. -->
{#each nodes as node, i}{#if node.t === 'text'}{node.text}{:else if node.t === 'bold'}<strong><Self nodes={node.children} /></strong
    >{:else if node.t === 'italic'}<em><Self nodes={node.children} /></em>{:else if node.t === 'strike'}<s
      ><Self nodes={node.children} /></s
    >{:else if node.t === 'code'}<code>{node.text}</code>{:else if node.t === 'block'}<span class="block"
      ><code>{node.text}</code><button class="icon-button" title="Copy" aria-label="Copy code" onclick={() => copy(node.text)}
        ><Icon name="copy" size={16} /></button
      ></span
    >{:else if node.t === 'quote'}<span class="quote"><Self nodes={node.children} /></span>{:else if node.t === 'spoiler'}{#if revealed[i]}<span
        class="revealed"><Self nodes={node.children} /></span
      >{:else}<button class="spoiler" title="Show spoiler" aria-label="Show spoiler" onclick={() => (revealed[i] = true)}
        ><span inert><Self nodes={node.children} /></span></button
      >{/if}{:else if node.t === 'link'}<a
      href={node.url}
      title={node.url}
      onclick={(e) => (e.preventDefault(), ipc.openLink(node.url).catch(toastError))}>{node.url}</a
    >{:else if node.t === 'mention'}{const user = $derived(chat.members.find((u) => u.username === node.name))}{#if user || node.name === 'everyone'}<span
        class={['mention', { me: !user || user.id === chat.me }]}
       
        data-seat={user?.seat}>@{user?.name ?? 'everyone'}</span
      >{:else}@{node.name}{/if}{/if}{/each}

<style>
  code {
    padding: 1px 5px;
    border-radius: var(--corner);
    background: var(--panel);
    font-family: var(--mono);
    font-size: 0.92em;
  }
  .block {
    position: relative;
    display: block;
    margin: 5px 0;
  }
  .block code {
    display: block;
    max-height: 420px;
    padding: 11px 14px;
    border-radius: var(--corner);
    overflow: auto;
    white-space: pre;
  }
  .block button {
    position: absolute;
    top: 5px;
    right: 5px;
    opacity: 0;
  }
  .block:hover button,
  .block button:focus-visible {
    opacity: 1;
  }
  .quote {
    display: block;
    margin: 3px 0;
    padding-left: 12px;
    border-left: 3px solid var(--line);
    color: var(--soft);
  }
  a {
    color: inherit;
    text-decoration-color: var(--soft);
    text-underline-offset: 3px;
  }
  a:hover {
    text-decoration-color: currentColor;
  }
  .mention {
    color: var(--seat, var(--juice-ink));
    font-weight: 600;
  }
  .mention.me {
    padding: 0 4px;
    border-radius: var(--corner);
    background: color-mix(in oklab, var(--juice) 24%, transparent);
    color: var(--juice-ink);
  }
  .spoiler {
    border-radius: var(--corner);
    background: var(--soft);
  }
  .spoiler span {
    visibility: hidden;
  }
  .revealed {
    border-radius: var(--corner);
    background: var(--raised);
  }
</style>
