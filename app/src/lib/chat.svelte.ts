// The app's state, kept in step with the server.
//
// Every connection starts with a `ready` event holding the complete current state, and everything
// after that is an update that can safely be applied twice. Reconnecting is therefore the same as
// connecting, and there is no separate "catch up" logic that could go wrong.

import * as ipc from './ipc'
import { mentions, plainText } from './markdown'
import { settings } from './settings.svelte'
import { play } from './sounds'
import { toastError } from './toasts.svelte'
import type { ApiError, Attachment, Channel, Message, ServerEvent, User, VoiceMember } from './types'

const PAGE = 50
/** Most messages kept per channel. Older ones are fetched again when scrolling back up. */
const WINDOW = 250
const REQUEST_TIMEOUT = 20_000

/** A message on its way out. It keeps its nonce across retries, so the server stores it only once. */
export interface Outgoing {
  nonce: string
  channel: number
  body: string
  attachments: Attachment[]
  reply_to: number | null
  created_at: number
  error: string | null
}

/** A file attached to a draft. It uploads right away, so sending is instant. */
export interface PendingFile {
  key: number
  name: string
  size: number
  sent: number
  preview: string | null
  /** Set for files picked from disk. */
  token: string | null
  done: Attachment | null
  error: string | null
}

export class Room {
  /** An unbroken stretch of history, oldest first. */
  messages = $state<Message[]>([])
  /** Whether `messages` reaches the first message ever, and the newest one. */
  atStart = $state(false)
  atEnd = $state(false)
  loading = $state(false)
  failed = $state(false)
  draft = $state('')
  replyTo = $state<Message | null>(null)
  files = $state<PendingFile[]>([])
  /** Message to scroll to and highlight once loaded. */
  jumpTo = $state<number | null>(null)
  /** First unread message when the channel was opened. */
  unreadFrom = $state<number | null>(null)

  upsert(message: Message) {
    const index = this.messages.findLastIndex((m) => m.id <= message.id)
    if (this.messages[index]?.id === message.id) this.messages[index] = message
    else this.messages.splice(index + 1, 0, message)
  }
}

class Chat {
  /** `loading` until we know whether there is a saved account. */
  phase = $state<'loading' | 'signed-out' | 'signed-in'>('loading')
  account = $state<ipc.Account | null>(null)
  /** True from `ready` until the connection drops. */
  online = $state(false)
  /** Set after the first `ready`. Until then there is nothing to show. */
  loaded = $state(false)
  problem = $state<{ reason: string; retryAt: number } | null>(null)

  maxUpload = $state(0)
  /** Signed in with Discord, so there is no password to manage. */
  discord = $state(false)
  me = $state(0)
  users = $state<Record<number, User>>({})
  channels = $state<Record<number, Channel>>({})
  reads = $state<Record<number, number>>({})
  /** Unseen mentions and DMs per channel, counted while the app runs. */
  pings = $state<Record<number, number>>({})
  voice = $state<VoiceMember[]>([])
  typing = $state<Record<number, Record<number, number>>>({})
  outgoing = $state<Outgoing[]>([])
  current = $state(0)
  focused = $state(document.hasFocus())

  /** Address to reach the server at for calls. */
  mediaHost = ''
  /** Lets the voice module follow along without this module depending on it. */
  onVoice: (event: ServerEvent) => void = () => {}

  #rooms = $state<Record<number, Room>>({})
  #nextId = 1
  #waiting = new Map<number, { resolve: (value: any) => void; reject: (error: ApiError) => void; timer: number }>()

  self = $derived(this.users[this.me])
  isAdmin = $derived(this.self?.role === 'admin' || this.self?.role === 'owner')
  members = $derived(Object.values(this.users).filter((u) => !u.removed))
  sorted = $derived(Object.values(this.channels).sort((a, b) => a.position - b.position || a.id - b.id))
  textChannels = $derived(this.sorted.filter((c) => c.kind === 'text'))
  voiceChannels = $derived(this.sorted.filter((c) => c.kind === 'voice'))
  dms = $derived(
    this.sorted.filter((c) => c.kind === 'dm' && c.last_message).sort((a, b) => b.last_message - a.last_message),
  )
  channel = $derived(this.channels[this.current])

  // ---- session ---------------------------------------------------------------------------

  async start() {
    this.account = await ipc.currentAccount()
    this.phase = this.account ? 'signed-in' : 'signed-out'
    if (this.account) await ipc.connect((event) => this.#onConnection(event))
  }

  async signOut() {
    this.#reset()
    await ipc.logout()
  }

  #reset() {
    this.#failRequests()
    Object.assign(this, {
      phase: 'signed-out', account: null, online: false, loaded: false, problem: null, users: {}, channels: {},
      reads: {}, pings: {}, voice: [], typing: {}, outgoing: [], current: 0,
    })
    this.#rooms = {}
  }

  #onConnection(event: ipc.ConnectionEvent) {
    switch (event.type) {
      case 'open':
        this.mediaHost = event.host
        break
      case 'event':
        if ('re' in event.data) this.#onReply(event.data)
        else this.#onEvent(event.data)
        break
      case 'lost':
        this.online = false
        this.problem = { reason: event.reason, retryAt: Date.now() + event.retry_ms }
        this.#failRequests()
        break
      case 'signed_out':
        this.#reset()
        toastError({ msg: "You've been signed out of this server." })
        break
    }
  }

  #failRequests() {
    for (const { reject, timer } of this.#waiting.values()) {
      clearTimeout(timer)
      reject({ code: 'offline', msg: 'No connection to the server.' })
    }
    this.#waiting.clear()
  }

  #onReply(reply: ipc.Reply) {
    const waiting = this.#waiting.get(reply.re)
    if (!waiting) return
    this.#waiting.delete(reply.re)
    clearTimeout(waiting.timer)
    if (reply.err) waiting.reject(reply.err)
    else waiting.resolve(reply.ok)
  }

  request<T = unknown>(op: string, args: object = {}): Promise<T> {
    return new Promise((resolve, reject) => {
      if (!this.online) return reject({ code: 'offline', msg: 'No connection to the server.' })
      const id = this.#nextId++
      const timer = window.setTimeout(() => {
        this.#waiting.delete(id)
        reject({ code: 'offline', msg: 'The server took too long to answer.' })
      }, REQUEST_TIMEOUT)
      this.#waiting.set(id, { resolve, reject, timer })
      void ipc.send(JSON.stringify({ id, op, ...args }))
    })
  }

  /** For requests where a failure only needs to be shown. */
  async attempt<T = unknown>(op: string, args: object = {}): Promise<T | undefined> {
    try {
      return await this.request<T>(op, args)
    } catch (error) {
      toastError(error)
      return undefined
    }
  }

  // ---- events ----------------------------------------------------------------------------

  #onEvent(event: ServerEvent) {
    switch (event.ev) {
      case 'ready':
        this.maxUpload = event.max_upload
        this.discord = event.discord
        this.me = event.me
        this.users = Object.fromEntries(event.users.map((u) => [u.id, u]))
        this.channels = Object.fromEntries(event.channels.map((c) => [c.id, c]))
        this.reads = Object.fromEntries(event.reads.map((r) => [r.channel, r.message]))
        this.voice = event.voice
        this.typing = {}
        this.online = true
        this.problem = null
        this.#afterReady()
        this.onVoice(event)
        break
      case 'message':
        this.#onMessage(event.message)
        break
      case 'message_updated': {
        const room = this.#rooms[event.message.channel]
        const index = room?.messages.findIndex((m) => m.id === event.message.id) ?? -1
        if (room && index >= 0) room.messages[index] = event.message
        break
      }
      case 'message_deleted': {
        const room = this.#rooms[event.channel]
        if (!room) break
        room.messages = room.messages.filter((m) => m.id !== event.message)
        for (const message of room.messages) if (message.reply?.id === event.message) message.reply = null
        if (room.replyTo?.id === event.message) room.replyTo = null
        break
      }
      case 'typing': {
        if (event.user === this.me) break
        const until = Date.now() + 6000
        ;(this.typing[event.channel] ??= {})[event.user] = until
        setTimeout(() => {
          const people = this.typing[event.channel]
          if (people && (people[event.user] ?? 0) <= Date.now()) delete people[event.user]
        }, 6100)
        break
      }
      case 'read':
        this.reads[event.channel] = Math.max(this.reads[event.channel] ?? 0, event.message)
        if (!this.isUnread(event.channel)) delete this.pings[event.channel]
        break
      case 'user':
        this.users[event.user.id] = event.user
        break
      case 'channel':
        this.channels[event.channel.id] = event.channel
        break
      case 'channel_deleted':
        delete this.channels[event.channel]
        delete this.#rooms[event.channel]
        if (this.current === event.channel) this.open(this.textChannels[0]?.id ?? 0)
        break
      case 'voice':
        this.voice = event.members
        this.onVoice(event)
        break
      default:
        this.onVoice(event)
    }
  }

  #afterReady() {
    void ipc.send(JSON.stringify({ id: 0, op: 'set_status', status: settings.status }))
    // What was loaded before may have been edited or deleted since, so load it again. Drafts stay.
    for (const [id, room] of Object.entries(this.#rooms)) {
      if (!this.channels[Number(id)]) delete this.#rooms[Number(id)]
      else if (Number(id) !== this.current) Object.assign(room, { messages: [], atStart: false, atEnd: false })
    }
    if (!this.loaded || !this.channels[this.current]) {
      const last = this.channels[settings.lastChannel]
      this.loaded = true
      this.open(last && last.kind !== 'voice' ? last.id : (this.textChannels[0]?.id ?? 0))
    } else {
      const room = this.room(this.current)
      const middle = room.atEnd ? undefined : room.messages[Math.floor(room.messages.length / 2)]?.id
      void this.#load(this.current, middle ? { around: middle, limit: 100 } : { limit: 100 }, 'replace')
    }
    for (const outgoing of this.outgoing) if (!outgoing.error) void this.#transmit(outgoing)
  }

  #onMessage(message: Message) {
    const channel = this.channels[message.channel]
    if (!channel) return
    channel.last_message = Math.max(channel.last_message, message.id)
    const room = this.#rooms[message.channel]
    // Only extend history that is complete up to now. Otherwise this would create a gap.
    if (room?.atEnd) {
      room.upsert(message)
      if (room.messages.length > WINDOW && this.current !== message.channel) {
        room.messages = room.messages.slice(-PAGE)
        room.atStart = false
      }
    }
    if (this.typing[message.channel]) delete this.typing[message.channel]![message.author]

    if (message.author === this.me) {
      this.outgoing = this.outgoing.filter((o) => o.nonce !== message.nonce)
      this.reads[message.channel] = Math.max(this.reads[message.channel] ?? 0, message.id)
      return
    }
    if (this.focused && this.current === message.channel) return
    const personal = channel.kind === 'dm' || mentions(message.body, this.self?.username ?? '')
    if (personal) this.pings[message.channel] = (this.pings[message.channel] ?? 0) + 1
    const wanted = settings.notifications === 'all' || (settings.notifications === 'mentions' && personal)
    if (!wanted || settings.status === 'dnd') return
    play('message')
    if (this.focused) return
    const author = this.nameOf(message.author)
    const body = plainText(message.body) || message.attachments.map((a) => a.name).join(', ')
    void ipc.notify(channel.kind === 'dm' ? author : `${author} in ${channel.name}`, body.slice(0, 200), channel.id)
  }

  // ---- reading ---------------------------------------------------------------------------

  room(channel: number): Room {
    return (this.#rooms[channel] ??= new Room())
  }

  /** Drafts, uploads and messages that would be lost if the app restarted now. */
  get unsent(): boolean {
    return this.outgoing.length > 0 || Object.values(this.#rooms).some((r) => !!r.draft.trim() || r.files.length > 0)
  }

  open(channel: number) {
    const target = this.channels[channel]
    if (!target || target.kind === 'voice') return
    const room = this.room(channel)
    if (this.current !== channel) {
      const read = this.reads[channel] ?? 0
      room.unreadFrom = this.isUnread(channel) ? read : null
    }
    this.current = channel
    settings.lastChannel = channel
    if (!room.messages.length) void this.#load(channel, {}, 'replace')
  }

  async #load(channel: number, page: object, mode: 'replace' | 'older' | 'newer') {
    const room = this.room(channel)
    if (room.loading) return
    room.loading = true
    room.failed = false
    const limit = (page as { limit?: number }).limit ?? PAGE
    try {
      const got = await this.request<Message[]>('history', { channel, limit, ...page })
      if (mode === 'older') {
        room.atStart = got.length < limit
        // Trimming the far end keeps scrolling through years of history cheap.
        const all = [...got, ...room.messages]
        if (all.length > WINDOW) room.atEnd = false
        room.messages = all.slice(0, WINDOW)
      } else if (mode === 'newer') {
        for (const message of got) room.upsert(message)
        room.atEnd = got.length < limit
        if (room.messages.length > WINDOW) {
          room.messages = room.messages.slice(-WINDOW)
          room.atStart = false
        }
      } else {
        // Messages can arrive while the page is under way. They are newer than all of it.
        const newest = got.at(-1)?.id ?? 0
        const live = room.atEnd ? room.messages.filter((m) => m.id > newest) : []
        const around = 'around' in page
        room.messages = [...got, ...live]
        room.atStart = !around && got.length < limit
        room.atEnd = !got.length || (room.messages.at(-1)?.id ?? 0) >= (this.channels[channel]?.last_message ?? 0)
      }
    } catch (error) {
      room.failed = true
      if ((error as ApiError).code !== 'offline') toastError(error)
    } finally {
      room.loading = false
    }
    // Something was posted while the newest page was on its way.
    if (mode === 'replace' && !('around' in page) && !room.atEnd && !room.failed) void this.loadNewer(channel)
  }

  retryLoad(channel: number) {
    void this.#load(channel, {}, 'replace')
  }

  loadOlder(channel: number) {
    const room = this.room(channel)
    const first = room.messages[0]
    return first && !room.atStart ? this.#load(channel, { before: first.id }, 'older') : undefined
  }

  loadNewer(channel: number) {
    const room = this.room(channel)
    const last = room.messages.at(-1)
    return last && !room.atEnd ? this.#load(channel, { after: last.id }, 'newer') : undefined
  }

  async jumpTo(channel: number, message: number) {
    this.open(channel)
    const room = this.room(channel)
    if (!room.messages.some((m) => m.id === message)) {
      while (room.loading) await new Promise((done) => setTimeout(done, 30))
      if (!room.messages.some((m) => m.id === message)) await this.#load(channel, { around: message }, 'replace')
    }
    room.jumpTo = message
  }

  async jumpToPresent(channel: number) {
    await this.#load(channel, {}, 'replace')
  }

  isUnread(channel: number): boolean {
    return (this.channels[channel]?.last_message ?? 0) > (this.reads[channel] ?? 0)
  }

  markRead(channel: number) {
    const last = this.channels[channel]?.last_message ?? 0
    delete this.pings[channel]
    if (!this.online || !this.isUnread(channel)) return
    this.reads[channel] = last
    // If this gets lost, the channel is simply unread again after the next reconnect.
    this.request('ack', { channel, message: last }).catch(() => {})
  }

  // ---- writing ---------------------------------------------------------------------------

  sendMessage(channel: number, body: string, attachments: Attachment[], replyTo: Message | null) {
    const outgoing: Outgoing = {
      nonce: crypto.randomUUID(), channel, body, attachments, reply_to: replyTo?.id ?? null, created_at: Date.now(),
      error: null,
    }
    this.outgoing.push(outgoing)
    if (this.online) void this.#transmit(outgoing)
  }

  retry(nonce: string) {
    const outgoing = this.outgoing.find((o) => o.nonce === nonce)
    if (!outgoing) return
    outgoing.error = null
    if (this.online) void this.#transmit(outgoing)
  }

  discard(nonce: string) {
    this.outgoing = this.outgoing.filter((o) => o.nonce !== nonce)
  }

  async #transmit({ nonce, channel, body, attachments, reply_to }: Outgoing) {
    try {
      const message = await this.request<Message>('send', {
        channel, nonce, body, reply_to, attachments: attachments.map((a) => a.id),
      })
      this.#onMessage(message)
    } catch (error) {
      const { code, msg } = error as ApiError
      // Offline: it stays queued and goes out after the next `ready`.
      if (code === 'offline') return
      if (code === 'rate_limited') return void setTimeout(() => this.retry(nonce), 1500)
      const failed = this.outgoing.find((o) => o.nonce === nonce)
      if (failed) failed.error = msg
    }
  }

  async openDm(user: number) {
    const channel = await this.attempt<Channel>('open_dm', { user })
    if (!channel) return
    this.channels[channel.id] = channel
    this.open(channel.id)
  }

  setStatus(status: 'online' | 'dnd') {
    settings.status = status
    this.request('set_status', { status }).catch(() => {})
  }

  // ---- names -----------------------------------------------------------------------------

  nameOf(user: number): string {
    return this.users[user]?.name ?? 'Someone'
  }

  titleOf(channel: Channel): string {
    if (channel.kind !== 'dm') return channel.name
    return this.nameOf(channel.members.find((m) => m !== this.me) ?? 0)
  }
}

export const chat = new Chat()

window.addEventListener('focus', () => {
  chat.focused = true
  if (!chat.online) void ipc.retryNow()
})
window.addEventListener('blur', () => (chat.focused = false))
window.addEventListener('online', () => void ipc.retryNow())

// Shows as away after ten minutes without touching the PC.
let away = false
setInterval(async () => {
  if (!chat.online || settings.status !== 'online') return void (away = false)
  const idle = (await ipc.idleSeconds()) > 600
  if (idle === away) return
  away = idle
  chat.request('set_status', { status: idle ? 'idle' : 'online' }).catch(() => (away = !idle))
}, 30_000)
