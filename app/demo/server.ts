// A pretend server. It lives inside the page and knows seven made-up friends, but answers in exactly
// the format of the real one.

import type { ConnectionEvent, LinkInfo } from '../src/lib/ipc'
import type { ApiError, Attachment, Channel, Invite, Message, ServerEvent, User, VoiceMember } from '../src/lib/types'

export const ME = 1
export const [MIA, JONAS, PRIYA, LEO, SOFIA, KENJI] = [2, 3, 4, 5, 6, 7] as const
export const [GENERAL, GAMING, MOVIES, PLANS, LOUNGE, LATE, DM_MIA, DM_JONAS] = [1, 2, 3, 4, 5, 6, 7, 8] as const

const MINUTE = 60_000
const now = Date.now()
/** Yesterday evening, whatever the time is now. */
const yesterday = new Date(now - 86_400_000).setHours(20, 14, 0, 0)

const person = (id: number, username: string, name: string, extra: Partial<User> = {}): User => ({
  id, username, name, role: 'member', avatar: null, status: 'online', seat: id - 1, removed: false, ...extra,
})

const channel = (id: number, kind: Channel['kind'], name: string, extra: Partial<Channel> = {}): Channel => ({
  id, kind, name, topic: '', position: id, members: [], last_message: 0, ...extra,
})

const picture = (id: string, name: string): Attachment => ({
  id, name, mime: 'image/svg+xml', size: 482_133, width: 1200, height: 750,
})

export class DemoServer {
  discord = true
  /** `silent` never answers, `down` refuses, `up` works. */
  state: 'up' | 'down' | 'silent' = 'up'
  signedIn = true
  link: LinkInfo = { name: 'juicebox', host: '203.0.113.5', has_invite: true, discord: '139444103933014847', discord_members: true }
  /** Requests that fail, by name. */
  failing: Record<string, ApiError> = {}

  users: User[] = [
    person(ME, 'alex', 'Alex', { role: 'owner' }),
    person(MIA, 'mia', 'Mia', { role: 'admin', avatar: 'faceMia' }),
    person(JONAS, 'jonas', 'Jonas'),
    person(PRIYA, 'priya', 'Priya', { status: 'dnd' }),
    person(LEO, 'leo', 'Leo', { status: 'idle' }),
    person(SOFIA, 'sofia', 'Sofia', { status: 'offline' }),
    person(KENJI, 'kenji', 'Kenji', { avatar: 'faceKenji' }),
  ]
  channels: Channel[] = [
    channel(GENERAL, 'text', 'general', { topic: 'Everything and nothing' }),
    channel(GAMING, 'text', 'gaming'),
    channel(MOVIES, 'text', 'movie night', { topic: 'Fridays at 8. Whoever picked last buys the snacks.' }),
    channel(PLANS, 'text', 'plans'),
    channel(LOUNGE, 'voice', 'Lounge'),
    channel(LATE, 'voice', 'Late night'),
    channel(DM_MIA, 'dm', '', { members: [ME, MIA] }),
    channel(DM_JONAS, 'dm', '', { members: [ME, JONAS] }),
  ]
  messages: Message[] = []
  reads: Record<number, number> = {}
  voice: VoiceMember[] = []
  invites: Invite[] = [{ code: 'k7qf9xwm2abc', created_by: ME, expires_at: now + 5 * 86_400_000 }]

  #handler: (event: ConnectionEvent) => void = () => {}
  #nextMessage = 1

  constructor() {
    this.#history()
    for (const { id, kind } of this.channels) if (kind !== 'voice') this.reads[id] = this.#last(id)
  }

  #history() {
    const say = (at: number, channel: number, author: number, body: string, extra: Partial<Message> = {}) =>
      this.add(channel, author, body, { created_at: at, ...extra })

    for (let i = 0; i < 70; i++) {
      const lines = ['anyone up for a round later?', 'sure, give me ten minutes', 'same as last week?', 'that was close', 'brb, food', 'back']
      say(yesterday - (80 - i) * 9 * MINUTE, GENERAL, [ME, MIA, JONAS, KENJI][(i * 7) % 4]!, lines[i % lines.length]!)
    }
    say(yesterday, GENERAL, MIA, 'look at this sky, taken five minutes ago', { attachments: [picture('sunset', 'balcony.jpg')] })
    say(yesterday + MINUTE, GENERAL, JONAS, 'wow', { reactions: [{ emoji: '🧡', users: [ME, KENJI] }] })
    say(yesterday + 2 * MINUTE, GENERAL, JONAS, "that's going straight to my wallpaper")

    const t = now - 34 * MINUTE
    say(t, GENERAL, KENJI, 'Finally got the relay running at home. The whole fix was **one line**:')
    say(t + 20_000, GENERAL, KENJI, '```rust\nif watch.paused {\n    continue;\n}\n```')
    const fix = say(t + 3 * MINUTE, GENERAL, PRIYA, 'classic. how long did it take to find it?')
    say(t + 4 * MINUTE, GENERAL, KENJI, 'four hours 🙃', {
      reply_to: fix.id, reply: { id: fix.id, author: PRIYA, body: fix.body },
      reactions: [{ emoji: '😂', users: [ME, MIA, PRIYA] }, { emoji: '💀', users: [JONAS] }],
    })
    say(t + 12 * MINUTE, GENERAL, ME, 'The plan for Saturday is here: https://example.com/saturday')
    say(t + 13 * MINUTE, GENERAL, ME, 'Ending of the film: ||they were on the boat the whole time||')
    say(t + 19 * MINUTE, GENERAL, MIA, '@alex can you bring the *big* cooler? mine is broken')
    say(t + 20 * MINUTE, GENERAL, MIA, '', {
      attachments: [
        { id: 'zip', name: 'saturday-playlist.zip', mime: 'application/zip', size: 48_700_000, width: null, height: null },
      ],
    })
    say(t + 26 * MINUTE, GENERAL, LEO, '🎉🎉🎉')

    for (let i = 0; i < 6; i++) say(t - (40 - i) * MINUTE, GAMING, i % 2 ? JONAS : KENJI, ['new season is out', 'already level 12', 'of course you are', 'join us tonight?', 'only if Priya heals', '**@everyone** 9 pm, no excuses'][i]!)
    say(t - 200 * MINUTE, MOVIES, LEO, 'My pick for Friday', { attachments: [picture('morning', 'still-1.jpg'), picture('desk', 'still-2.jpg')] })
    say(t - 90 * MINUTE, DM_MIA, MIA, 'psst, are we still doing the surprise for Leo?')
    say(t - 88 * MINUTE, DM_MIA, ME, "yes! cake is ordered, don't tell him")
    say(t - 87 * MINUTE, DM_MIA, MIA, '🤐')
    say(t - 300 * MINUTE, DM_JONAS, JONAS, 'thanks for the help yesterday')
  }

  #last(channel: number): number {
    return this.messages.findLast((m) => m.channel === channel)?.id ?? 0
  }

  add(channel: number, author: number, body: string, extra: Partial<Message> = {}): Message {
    const message: Message = {
      id: this.#nextMessage++, channel, author, body, created_at: Date.now(), edited_at: null, reply_to: null, reply: null,
      attachments: [], reactions: [], nonce: null, ...extra,
    }
    this.messages.push(message)
    return message
  }

  // ---- the connection ----------------------------------------------------------------------

  connect(handler: (event: ConnectionEvent) => void) {
    this.#handler = handler
    this.retry()
  }

  retry() {
    if (this.state === 'silent') return
    if (this.state === 'down') {
      const reason = "Can't reach the server. Check your internet connection, or ask if it's running."
      return this.#handler({ type: 'lost', reason, retry_ms: 12_000 })
    }
    this.#handler({ type: 'open', host: this.link.host })
    this.emit({
      ev: 'ready', server_name: this.link.name, server_version: 'demo', me: ME, users: this.users,
      channels: this.channels.map((c) => ({ ...c, last_message: this.#last(c.id) })),
      reads: Object.entries(this.reads).map(([channel, message]) => ({ channel: Number(channel), message })),
      voice: this.voice, max_upload: 100 << 20, discord: this.discord,
    })
  }

  goDown() {
    this.state = 'down'
    this.retry()
  }

  emit(event: ServerEvent) {
    // A copy, because the real server's events never share objects with anything either.
    this.#handler({ type: 'event', data: structuredClone(event) })
  }

  setVoice(user: number, change: Partial<VoiceMember> | null) {
    const before = this.voice.find((m) => m.user === user)
    this.voice = this.voice.filter((m) => m.user !== user)
    if (change) {
      this.voice.push({ user, channel: LOUNGE, muted: false, deafened: false, streaming: false, ...before, ...change })
      this.voice.sort((a, b) => a.user - b.user)
    }
    this.emit({ ev: 'voice', members: this.voice })
  }

  receive(text: string) {
    const { id, op, ...args } = JSON.parse(text)
    const error = this.failing[op]
    setTimeout(() => {
      if (error) return this.#handler({ type: 'event', data: { re: id, err: error } })
      this.#handler({ type: 'event', data: { re: id, ok: structuredClone(this.#answer(op, args) ?? null) } })
    }, 40)
  }

  #answer(op: string, a: any): unknown {
    const message = this.messages.find((m) => m.id === a.message)
    const user = this.users.find((u) => u.id === a.user)
    switch (op) {
      case 'history': {
        const all = this.messages.filter((m) => m.channel === a.channel)
        if (a.around) return all.filter((m) => Math.abs(m.id - a.around) <= a.limit / 2)
        if (a.after) return all.filter((m) => m.id > a.after).slice(0, a.limit)
        return all.filter((m) => m.id < (a.before ?? Infinity)).slice(-a.limit)
      }
      case 'send': {
        const to = this.messages.find((m) => m.id === a.reply_to)
        const files = a.attachments.map((id: string) => this.uploads[id]).filter(Boolean)
        const sent = this.add(a.channel, ME, a.body, {
          nonce: a.nonce, attachments: files, reply_to: a.reply_to, reply: to ? { id: to.id, author: to.author, body: to.body } : null,
        })
        this.emit({ ev: 'message', message: sent })
        return sent
      }
      case 'edit':
        if (!message) return
        Object.assign(message, { body: a.body, edited_at: Date.now() })
        return this.emit({ ev: 'message_updated', message })
      case 'delete':
        this.messages = this.messages.filter((m) => m !== message)
        return message && this.emit({ ev: 'message_deleted', channel: message.channel, message: message.id })
      case 'react': {
        if (!message) return
        const users = new Set(message.reactions.find((r) => r.emoji === a.emoji)?.users)
        if (a.on) users.add(ME)
        else users.delete(ME)
        const others = message.reactions.filter((r) => r.emoji !== a.emoji)
        message.reactions = users.size ? [...others, { emoji: a.emoji, users: [...users] }] : others
        return this.emit({ ev: 'message_updated', message })
      }
      case 'search': {
        const words = a.query.toLowerCase().split(/\s+/).filter(Boolean)
        return this.messages
          .filter((m) => (!a.channel || m.channel === a.channel) && words.every((w: string) => m.body.toLowerCase().includes(w)))
          .toReversed().slice(0, 25)
      }
      case 'open_dm': {
        const found = this.channels.find((c) => c.kind === 'dm' && c.members.includes(a.user))
        if (found) return found
        const made = channel(this.channels.length + 1, 'dm', '', { members: [ME, a.user] })
        this.channels.push(made)
        return made
      }
      case 'create_channel': {
        const made = channel(this.channels.length + 1, a.kind, a.name)
        this.channels.push(made)
        this.emit({ ev: 'channel', channel: made })
        return made
      }
      case 'update_channel': {
        const target = this.channels.find((c) => c.id === a.channel)
        if (!target) return
        Object.assign(target, { name: a.name, topic: a.topic })
        return this.emit({ ev: 'channel', channel: { ...target, last_message: this.#last(target.id) } })
      }
      case 'reorder_channels':
        a.order.forEach((id: number, position: number) => {
          const target = this.channels.find((c) => c.id === id)
          if (target) this.emit({ ev: 'channel', channel: Object.assign(target, { position, last_message: this.#last(id) }) })
        })
        return
      case 'delete_channel':
        this.channels = this.channels.filter((c) => c.id !== a.channel)
        return this.emit({ ev: 'channel_deleted', channel: a.channel })
      case 'list_invites':
        return this.invites
      case 'create_invite': {
        const made = { code: Math.random().toString(36).slice(2, 14), created_by: ME, expires_at: Date.now() + 7 * 86_400_000 }
        this.invites.unshift(made)
        return made
      }
      case 'revoke_invite':
        this.invites = this.invites.filter((i) => i.code !== a.code)
        return
      case 'set_role':
      case 'remove_member':
        if (!user) return
        Object.assign(user, op === 'set_role' ? { role: a.role } : { removed: true })
        return this.emit({ ev: 'user', user })
      case 'reset_password':
        return { password: 'f7km2xqd9rtw' }
      case 'update_profile': {
        const me = this.users.find((u) => u.id === ME)!
        Object.assign(me, { name: a.name, avatar: a.avatar ?? null })
        return this.emit({ ev: 'user', user: me })
      }
      case 'set_status': {
        const me = this.users.find((u) => u.id === ME)!
        me.status = a.status
        return this.emit({ ev: 'user', user: me })
      }
    }
  }

  /** Files that finished uploading, by id. */
  uploads: Record<string, Attachment> = {}
}

export const server = new DemoServer()
