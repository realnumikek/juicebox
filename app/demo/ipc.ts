// Takes the place of src/lib/ipc.ts in the demo. Nothing here touches files, accounts or the network.

import type { Attachment } from '../src/lib/types'
import type { Account, ConnectionEvent, LinkInfo, PickedFile } from '../src/lib/ipc'
import { pictures } from './pictures'
import { server } from './server'

export type * from '../src/lib/ipc'

/** Lets a scene decide how the next steps go. */
export const script = {
  /** Whether this copy of the app knows its server, so that nobody pastes a link. */
  home: true,
  /** What happens after pasting a link. */
  link: 'accept' as 'accept' | 'refuse' | 'wait' | 'down',
  /** What happens after pressing "Continue with Discord". */
  discord: 'accept' as 'accept' | 'refuse' | 'wait',
  /** How far uploads get, from 0 to 1. */
  upload: 1,
  files: [
    { token: 'morning', name: 'lake.jpg', mime: 'image/jpeg', size: 3_400_000 },
    { token: 'notes', name: 'shopping-list.pdf', mime: 'application/pdf', size: 182_000 },
  ] as PickedFile[],
}

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms))
const forever = () => new Promise<never>(() => {})
const never = async (_handler: unknown) => () => {}

let cancel = () => {}

export const currentAccount = async (): Promise<Account | null> =>
  server.signedIn
    ? { username: 'alex', host: server.link.host, link: `juicebox://${server.link.host}:7700/#lM5eRQkIwDFHsIUav9988cdFbkin2z4FBBUZkvD_7x0` }
    : null

export const homeServer = async () => (script.home ? `juicebox://${server.link.host}:7700/#lM5eRQkIwDFHsIUav9988cdFbkin2z4FBBUZkvD_7x0` : null)

export async function checkLink(link: string): Promise<LinkInfo> {
  if (script.link === 'wait') return forever()
  await sleep(500)
  if (script.link === 'down') throw { code: 'offline', msg: "Can't reach the server. Check your internet connection, or ask if it's running." }
  if (script.link === 'refuse' || !link.startsWith('juicebox://')) {
    throw { code: 'bad_request', msg: "That's not a fucking invite link retard. It should start with juicebox://." }
  }
  return server.link
}

async function enter() {
  await sleep(500)
  server.signedIn = true
}

export const register = enter
export const login = enter

export async function discordSignIn() {
  if (script.discord === 'wait') {
    await new Promise<void>((_, reject) => (cancel = () => reject({ code: 'conflict', msg: 'Cancelled.' })))
  }
  await sleep(700)
  if (script.discord === 'refuse') {
    throw { code: 'forbidden', msg: "You're not a valid member. Loser." }
  }
  await enter()
}

export const cancelDiscord = async () => cancel()
export const logout = async () => void (server.signedIn = false)
export const connect = async (handler: (event: ConnectionEvent) => void) => void setTimeout(() => server.connect(handler), 30)
export const send = async (text: string) => server.receive(text)
export const retryNow = async () => {
  server.state = 'up'
  server.retry()
}

export const pickFiles = async (imagesOnly: boolean) =>
  script.files.filter((f) => !imagesOnly || f.mime.startsWith('image/')).map((f) => ({ ...f }))
export const forgetFiles = async () => {}

export async function uploadPicked(token: string, onProgress: (sent: number) => void): Promise<Attachment> {
  const file = script.files.find((f) => f.token === token)!
  for (let part = 0.05; part <= 1; part += 0.05) {
    if (part > script.upload) return forever()
    onProgress(Math.round(file.size * part))
    await sleep(60)
  }
  const isPicture = file.mime.startsWith('image/')
  const done = { id: token, name: file.name, mime: file.mime, size: file.size, width: isPicture ? 1200 : null, height: isPicture ? 750 : null }
  return (server.uploads[token] = done)
}

export async function uploadBytes(blob: Blob, name: string): Promise<Attachment> {
  const id = `up${Object.keys(server.uploads).length}`
  pictures[id] = URL.createObjectURL(blob)
  return (server.uploads[id] = { id, name, mime: blob.type, size: blob.size, width: null, height: null })
}

export async function saveFile(_id: string, _name: string, onProgress: (written: number) => void) {
  for (let i = 1; i <= 10; i++) {
    onProgress(i * 4_870_000)
    await sleep(120)
  }
  return true
}

export const openLink = async (_url: string) => {}
export const notify = async (_title: string, _body: string, _channel: number) => {}
export const setPushToTalk = async (_key: number) => {}
export const idleSeconds = async () => 0
export const setBusy = async (_busy: boolean) => {}
export const appVersion = async () => '0.2.0'
export const setCloseToTray = async (_on: boolean) => {}

let drag: (over: boolean) => void = () => {}
export const dragFiles = (over: boolean) => drag(over)
export const onDrag = async (handler: (over: boolean) => void) => {
  drag = handler
  return () => {}
}
export const onDropped = never
export const onPushToTalk = never
export const onOpenChannel = never

export const fileUrl = (id: string) => pictures[id] ?? ''
export const localUrl = (token: string) => pictures[token] ?? ''
