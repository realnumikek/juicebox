// Mirrors crates/proto. Keep the two in step.

export type Role = 'member' | 'admin' | 'owner'
export type Status = 'online' | 'idle' | 'dnd' | 'offline'

export interface User {
  id: number
  username: string
  name: string
  role: Role
  avatar: string | null
  status: Status
  /** 0 to 9: their place in the strip, and their colour. */
  seat: number
  removed: boolean
}

export interface Channel {
  id: number
  kind: 'text' | 'voice' | 'dm'
  name: string
  topic: string
  position: number
  members: number[]
  last_message: number
}

export interface Attachment {
  id: string
  name: string
  mime: string
  size: number
  width: number | null
  height: number | null
}

export interface Message {
  id: number
  channel: number
  author: number
  body: string
  created_at: number
  edited_at: number | null
  reply_to: number | null
  reply: { id: number; author: number; body: string } | null
  attachments: Attachment[]
  reactions: { emoji: string; users: number[] }[]
  nonce: string | null
}

export interface VoiceMember {
  user: number
  channel: number
  muted: boolean
  deafened: boolean
  streaming: boolean
}

export interface Slot {
  mid: string
  user: number
  kind: 'mic' | 'screen' | 'screen_audio'
}

export interface Invite {
  code: string
  created_by: number | null
  expires_at: number
}

export type ServerEvent =
  | {
      ev: 'ready'
      server_name: string
      server_version: string
      me: number
      users: User[]
      channels: Channel[]
      reads: { channel: number; message: number }[]
      voice: VoiceMember[]
      max_upload: number
      discord: boolean
    }
  | { ev: 'server_renamed'; name: string }
  | { ev: 'message' | 'message_updated'; message: Message }
  | { ev: 'message_deleted'; channel: number; message: number }
  | { ev: 'typing'; channel: number; user: number }
  | { ev: 'read'; channel: number; message: number }
  | { ev: 'user'; user: User }
  | { ev: 'channel'; channel: Channel }
  | { ev: 'channel_deleted'; channel: number }
  | { ev: 'voice'; members: VoiceMember[] }
  | { ev: 'voice_slots'; session: number; slots: Slot[] }
  | { ev: 'stream_bitrate'; session: number; max_bps: number }
  | { ev: 'stream_paused'; session: number; user: number; paused: boolean }
  | { ev: 'voice_ended'; session: number; reason: 'connection_lost' | 'joined_elsewhere' | 'closed' }

/** `code` is one of the server's error codes, or `offline` when no answer can arrive. */
export interface ApiError {
  code: string
  msg: string
}

export function errorText(error: unknown): string {
  if (error && typeof error === 'object' && 'msg' in error) return String(error.msg)
  return error instanceof Error ? error.message : String(error)
}
