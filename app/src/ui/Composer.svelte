<script lang="ts">
  import { untrack } from 'svelte'
  import { chat, type PendingFile, type Room } from '../lib/chat.svelte'
  import { searchEmoji } from '../lib/emoji'
  import { fileSize } from '../lib/format'
  import * as ipc from '../lib/ipc'
  import { plainText } from '../lib/markdown'
  import { toast } from '../lib/toasts.svelte'
  import { errorText, type Attachment, type Channel } from '../lib/types'
  import EmojiPicker from './EmojiPicker.svelte'
  import Icon from './Icon.svelte'

  let {
    channel,
    room,
    oneditlast,
    onsent,
  }: { channel: Channel; room: Room; oneditlast: () => void; onsent: () => void } = $props()

  let area = $state<HTMLTextAreaElement>()
  let picking = $state<HTMLElement | null>(null)
  let dragging = $state(false)
  let lastTyping = 0
  let nextKey = Date.now()

  const uploading = $derived(room.files.some((f) => !f.done && !f.error))
  const ready = $derived((!!room.draft.trim() || room.files.some((f) => f.done)) && !uploading)

  $effect(() => {
    void room.replyTo
    area?.focus()
  })

  $effect(() => {
    const over = ipc.onDrag((value) => (dragging = value))
    const dropped = ipc.onDropped((files) => untrack(() => addPicked(files)))
    return () => {
      void over.then((stop) => stop())
      void dropped.then((stop) => stop())
    }
  })

  // ---- files -------------------------------------------------------------------------------

  function add(file: Omit<PendingFile, 'key' | 'sent' | 'done' | 'error'>, upload: (progress: (sent: number) => void) => Promise<Attachment>) {
    if (room.files.length >= 10) return toast('A message can have at most 10 files.')
    if (file.size > chat.maxUpload) return toast(`${file.name} is too big. The limit is ${fileSize(chat.maxUpload)}.`, 'error')
    const key = nextKey++
    room.files.push({ ...file, key, sent: 0, done: null, error: null })
    // Looked up each time, because the array holds reactive copies and the file may be gone by then.
    const entry = () => room.files.find((f) => f.key === key)
    upload((sent) => {
      const current = entry()
      if (current) current.sent = sent
    }).then(
      (done) => {
        const current = entry()
        if (current) current.done = done
      },
      (error) => {
        const current = entry()
        if (current) current.error = errorText(error)
      },
    )
  }

  function addPicked(files: ipc.PickedFile[]) {
    for (const { token, name, mime, size } of files) {
      const preview = mime.startsWith('image/') ? ipc.localUrl(token) : null
      add({ name, size, preview, token }, (progress) => ipc.uploadPicked(token, progress))
    }
  }

  function onpaste(event: ClipboardEvent) {
    const files = [...(event.clipboardData?.files ?? [])]
    if (!files.length) return
    event.preventDefault()
    for (const file of files) {
      const extension = /\.\w{1,8}$/.exec(file.name)?.[0] ?? ''
      const preview = file.type.startsWith('image/') ? URL.createObjectURL(file) : null
      add({ name: file.name, size: file.size, preview, token: null }, () => ipc.uploadBytes(file, `pasted${extension}`))
    }
  }

  function removeFile(file: PendingFile) {
    if (file.preview?.startsWith('blob:')) URL.revokeObjectURL(file.preview)
    room.files = room.files.filter((f) => f.key !== file.key)
  }

  // ---- suggestions for @names and :emoji: --------------------------------------------------

  let caret = $state(0)
  let chosen = $state(0)
  let dismissed = $state('')

  const partial = $derived(/(?:^|[\s(])([@:][\p{L}\p{N}_.+-]*)$/u.exec(room.draft.slice(0, caret))?.[1] ?? '')
  const suggestions = $derived.by(() => {
    const query = partial.slice(1).toLowerCase()
    if (!partial || partial === dismissed) return []
    if (partial[0] === '@') {
      const people = channel.kind === 'dm' ? [] : chat.members.filter((u) => u.id !== chat.me)
      const found = people
        .filter((u) => u.username.startsWith(query) || u.name.toLowerCase().startsWith(query))
        .map((u) => ({ insert: `@${u.username} `, label: u.name, detail: `@${u.username}` }))
      if (people.length && 'everyone'.startsWith(query)) {
        found.push({ insert: '@everyone ', label: 'everyone', detail: 'Notify all members' })
      }
      return found.slice(0, 8)
    }
    return query.length < 2 ? [] : searchEmoji(query, 8).map((e) => ({ insert: `${e.char} `, label: `${e.char} ${e.name}`, detail: '' }))
  })
  $effect(() => {
    void suggestions
    chosen = 0
  })

  function accept(insert: string) {
    const start = caret - partial.length
    room.draft = room.draft.slice(0, start) + insert + room.draft.slice(caret)
    moveCaret(start + insert.length)
  }

  function insertEmoji(emoji: string) {
    room.draft = room.draft.slice(0, caret) + emoji + room.draft.slice(caret)
    moveCaret(caret + emoji.length)
  }

  function moveCaret(to: number) {
    caret = to
    requestAnimationFrame(() => {
      area?.focus()
      area?.setSelectionRange(to, to)
    })
  }

  // ---- writing -----------------------------------------------------------------------------

  function submit() {
    if (!ready) return
    const files = room.files.filter((f) => f.done)
    chat.sendMessage(channel.id, room.draft.trimEnd(), files.map((f) => f.done!), room.replyTo)
    void ipc.forgetFiles(files.flatMap((f) => f.token ?? []))
    files.forEach(removeFile)
    room.draft = ''
    room.replyTo = null
    caret = 0
    lastTyping = 0
    onsent()
  }

  function oninput() {
    caret = area!.selectionStart
    dismissed = ''
    if (!room.draft.trim() || Date.now() - lastTyping < 4000) return
    lastTyping = Date.now()
    chat.request('typing', { channel: channel.id }).catch(() => {})
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.isComposing) return
    if (suggestions.length) {
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
      if (step) {
        event.preventDefault()
        chosen = (chosen + step + suggestions.length) % suggestions.length
        return
      }
      if (event.key === 'Enter' || event.key === 'Tab') {
        event.preventDefault()
        return accept(suggestions[chosen]!.insert)
      }
      if (event.key === 'Escape') return void (dismissed = partial)
    }
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      submit()
    } else if (event.key === 'Escape') room.replyTo = null
    else if (event.key === 'ArrowUp' && !room.draft) {
      event.preventDefault()
      oneditlast()
    }
  }

  /** Typing anywhere lands in the message box. */
  function onWindowKey(event: KeyboardEvent) {
    const elsewhere = (event.target as HTMLElement).closest?.('input, textarea, select, dialog, [popover]')
    if (elsewhere || event.ctrlKey || event.altKey || event.metaKey || event.key.length !== 1 || event.key === ' ') return
    area?.focus()
  }
</script>

<svelte:window onkeydown={onWindowKey} />

<div class="composer">
  {#if suggestions.length}
    <ul class="suggestions" role="listbox" aria-label="Suggestions">
      {#each suggestions as suggestion, i (suggestion.insert)}
        <li role="option" aria-selected={i === chosen}>
          <button tabindex="-1" onpointerenter={() => (chosen = i)} onclick={() => accept(suggestion.insert)}>
            {suggestion.label} <span class="hint">{suggestion.detail}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  {#if room.replyTo}
    <div class="replying">
      <Icon name="reply" size={15} />
      <span class="hint">
        <b data-seat={chat.users[room.replyTo.author]?.seat}>{chat.nameOf(room.replyTo.author)}</b>
        {plainText(room.replyTo.body) || 'Attachment'}
      </span>
      <button class="icon-button" title="Don't reply" aria-label="Don't reply" onclick={() => (room.replyTo = null)}><Icon name="close" size={15} /></button>
    </div>
  {/if}

  {#if room.files.length}
    <ul class="files">
      {#each room.files as file (file.key)}
        <li class={{ failed: file.error }} title={file.error ?? file.name}>
          {#if file.preview}<img src={file.preview} alt="" />{:else}<Icon name="file" size={26} />{/if}
          <span class="name">{file.name}</span>
          <small class="hint">
            {#if file.error}<span class="error">{file.error}</span>
            {:else if file.done}{fileSize(file.size)}
            {:else}{Math.round((file.sent / file.size) * 100)}% of {fileSize(file.size)}{/if}
          </small>
          {#if !file.done && !file.error}<progress class="dots" value={file.sent} max={file.size}></progress>{/if}
          <button class="icon-button" title="Remove" aria-label="Remove {file.name}" onclick={() => removeFile(file)}><Icon name="close" size={15} /></button>
        </li>
      {/each}
    </ul>
  {/if}

  <div class="line">
    <button class="icon-button" title="Attach files" aria-label="Attach files" onclick={async () => addPicked(await ipc.pickFiles(false))}><Icon name="clip" size={20} /></button>
    <textarea
      bind:this={area}
      bind:value={room.draft}
      rows="1"
      maxlength="4000"
      placeholder="Message {chat.titleOf(channel)}"
      aria-label="Message {chat.titleOf(channel)}"
      {oninput}
      {onkeydown}
      {onpaste}
      onselect={() => (caret = area!.selectionStart)}
      onclick={() => (caret = area!.selectionStart)}
      onkeyup={() => (caret = area!.selectionStart)}></textarea>
    <button class="icon-button" title="Emoji" aria-label="Emoji" onclick={(e) => (picking = e.currentTarget)}><Icon name="smile" size={20} /></button>
    <button class={['icon-button send', { ready }]} title={uploading ? 'Waiting for uploads' : 'Send'} aria-label="Send" disabled={!ready} onclick={submit}><Icon name="send" size={20} /></button>
  </div>
</div>

{#if picking}<EmojiPicker anchor={picking} onpick={insertEmoji} onclose={() => (picking = null)} />{/if}
{#if dragging}<div class="drop">Drop files to attach them to {chat.titleOf(channel)}</div>{/if}

<style>
  .composer {
    position: relative;
    border-radius: var(--corner);
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--edge);
  }
  .composer:focus-within {
    box-shadow: inset 0 0 0 1px var(--juice);
  }
  .line {
    display: flex;
    align-items: flex-end;
    gap: 2px;
    padding: 6px;
  }
  textarea {
    flex: 1;
    min-width: 0;
    max-height: 40vh;
    padding: 5px 6px;
    border: 0;
    outline: 0;
    background: none;
    resize: none;
    field-sizing: content;
    user-select: text;
    cursor: text;
  }
  textarea::placeholder {
    color: var(--soft);
  }
  .send.ready {
    background: var(--juice);
    color: var(--on-juice);
  }
  .replying {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 6px 0 14px;
    color: var(--soft);
  }
  .replying span {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .replying b {
    color: var(--seat);
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 0;
    padding: 10px 10px 2px;
    list-style: none;
  }
  .files li {
    position: relative;
    display: grid;
    justify-items: start;
    align-content: end;
    width: 128px;
    height: 124px;
    padding: 8px;
    border-radius: var(--corner);
    background: var(--raised);
  }
  .files progress {
    position: absolute;
    inset: auto 8px 4px;
    width: calc(100% - 16px);
  }
  .files li.failed {
    height: auto;
    min-height: 124px;
    box-shadow: inset 0 0 0 1px var(--danger);
  }
  .files img {
    width: 100%;
    height: 66px;
    border-radius: var(--corner);
    object-fit: cover;
  }
  .files .name {
    width: 100%;
    overflow: hidden;
    font-size: var(--small);
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .files button {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 24px;
    height: 24px;
    background: var(--panel);
  }
  .suggestions {
    position: absolute;
    bottom: calc(100% + 8px);
    left: 0;
    z-index: 5;
    min-width: 280px;
    margin: 0;
    padding: 6px;
    border: 1px solid var(--edge);
    border-radius: var(--corner);
    background: var(--panel);
    box-shadow: 0 12px 32px #0006;
    list-style: none;
  }
  .suggestions button {
    width: 100%;
    padding: 6px 10px;
    border-radius: var(--corner);
  }
  .suggestions [aria-selected='true'] button {
    background: var(--raised);
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: grid;
    place-items: center;
    background: color-mix(in oklab, var(--bg) 85%, transparent);
    font-size: var(--large);
    font-weight: 600;
  }
</style>
