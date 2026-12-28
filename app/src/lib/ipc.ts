// Everything the page asks of the Rust side.

import { Channel, invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Attachment, ServerEvent, ApiError } from './types'

export interface Account {
  username: string
  host: string
  link: string
}

export interface LinkInfo {
  name: string
  host: string
  has_invite: boolean
  /** Set if people sign in with Discord on this server. */
  discord: string | null
  /** Whoever is on a certain Discord server gets in without an invite. */
  discord_members: boolean
}

export interface PickedFile {
  token: string
  name: string
  mime: string
  size: number
}

export type Reply = { re: number; ok?: unknown; err?: ApiError }

export type ConnectionEvent =
  | { type: 'open'; host: string }
  | { type: 'event'; data: ServerEvent | Reply }
  | { type: 'lost'; reason: string; retry_ms: number }
  | { type: 'signed_out' }

function channel<T>(handler: (value: T) => void): Channel<T> {
  const result = new Channel<T>()
  result.onmessage = handler
  return result
}

export const currentAccount = () => invoke<Account | null>('current_account')
/** The link of the server that this copy of the app was made for. */
export const homeServer = () => invoke<string | null>('home_server')
export const checkLink = (link: string) => invoke<LinkInfo>('check_link', { link })
export const register = (link: string, username: string, password: string, name: string) =>
  invoke<void>('register', { link, username, password, name })
export const login = (link: string, username: string, password: string) =>
  invoke<void>('login', { link, username, password })
/** Opens the browser and resolves once the person is signed in. */
export const discordSignIn = (link: string) => invoke<void>('discord_sign_in', { link })
export const cancelDiscord = () => invoke<void>('cancel_discord')
export const logout = () => invoke<void>('logout')

export const connect = (handler: (event: ConnectionEvent) => void) =>
  invoke<void>('connect', { onEvent: channel(handler) })
export const send = (text: string) => invoke<void>('send', { text })
export const retryNow = () => invoke<void>('retry_now')

export const pickFiles = (imagesOnly: boolean) => invoke<PickedFile[]>('pick_files', { imagesOnly })
export const forgetFiles = (tokens: string[]) => invoke<void>('forget_files', { tokens })
export const uploadPicked = (token: string, onProgress: (sent: number) => void) =>
  invoke<Attachment>('upload_picked', { token, onProgress: channel(onProgress) })
/** `name` must be plain ASCII. */
export const uploadBytes = async (blob: Blob, name: string) =>
  invoke<Attachment>('upload_bytes', new Uint8Array(await blob.arrayBuffer()), {
    headers: { 'x-name': name, 'x-mime': blob.type },
  })
export const saveFile = (id: string, name: string, onProgress: (written: number) => void) =>
  invoke<boolean>('save_file', { id, name, onProgress: channel(onProgress) })

export const openLink = (url: string) => invoke<void>('open_link', { url })
export const notify = (title: string, body: string, channel: number) =>
  invoke<void>('notify', { title, body, channel })
export const setPushToTalk = (key: number) => invoke<void>('set_push_to_talk', { key })
export const idleSeconds = () => invoke<number>('idle_seconds')
/** While busy, the app doesn't restart by itself to install an update. */
export const setBusy = (busy: boolean) => invoke<void>('set_busy', { busy })
export const appVersion = () => invoke<string>('app_version')
export const setCloseToTray = (on: boolean) => invoke<void>('set_close_to_tray', { on })

export const onDrag = (handler: (over: boolean) => void) => listen<boolean>('drag', (e) => handler(e.payload))
export const onDropped = (handler: (files: PickedFile[]) => void) =>
  listen<PickedFile[]>('dropped', (e) => handler(e.payload))
export const onPushToTalk = (handler: (down: boolean) => void) => listen<boolean>('ptt', (e) => handler(e.payload))
export const onOpenChannel = (handler: (channel: number) => void) =>
  listen<number>('open-channel', (e) => handler(e.payload))

export const fileUrl = (id: string) => `http://media.localhost/${id}`
export const localUrl = (token: string) => `http://media.localhost/local/${token}`
