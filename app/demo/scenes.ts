// Every screen and menu of the app, with the steps that lead there.

import type { chat as Chat } from '../src/lib/chat.svelte'
import type { settings as Settings } from '../src/lib/settings.svelte'
import type { toast as Toast } from '../src/lib/toasts.svelte'
import type { voice as Voice } from '../src/lib/voice.svelte'
import { inCall } from './call'
import { dragFiles, script } from './ipc'
import { screen } from './pictures'
import { DM_MIA, GAMING, GENERAL, JONAS, KENJI, MIA, MOVIES, PLANS, server } from './server'
import { pointAt, press, reachable, read, see, sleep, type } from './steps'

export interface World {
  chat: typeof Chat
  voice: typeof Voice
  toast: typeof Toast
}

export interface Scene {
  id: string
  title: string
  about: string
  /** Settings that differ from the defaults. */
  settings?: Partial<typeof Settings>
  /** Let the logo ripple as long as in the real app. */
  intro?: boolean
  /** Runs before the app starts. */
  before?: () => void
  /** Runs once it is on screen. */
  steps?: (world: World) => Promise<unknown>
  /** Something that proves the right thing is showing. */
  shows: string
  /** Something that must not be there. */
  hides?: string
  /** A plain web page instead of the app. */
  page?: { title: string; text: string }
}

export interface Group {
  title: string
  scenes: Scene[]
}

const signedOut = () => (server.signedIn = false)
/** For a copy of the app that wasn't made for one server. */
const withLink = () => (signedOut(), (script.home = false))
const passwords = () => {
  server.discord = false
  server.link.discord = null
  script.home = false
}
const LINK = 'juicebox://203.0.113.5:7700/k7qf9xwm2abc#lM5eRQkIwDFHsIUav9988cdFbkin2z4FBBUZkvD_7x0'
const paste = async () => {
  await type('Link', LINK)
  await press('Continue')
}
const settingsPage = async (page?: string) => {
  await press('Settings')
  if (page) await press(page)
}
/** Switches channel once there is something to switch away from. */
const visit = async (chat: World['chat'], channel: number) => {
  await see('article')
  chat.open(channel)
}
const watch = (voice: World['voice'], ...users: number[]) => {
  for (const user of users) server.setVoice(user, { streaming: true })
  voice.watching = Object.fromEntries(users.map((user) => [user, screen(user === KENJI ? 'game' : 'code')]))
}

export const groups: Group[] = [
  {
    title: 'Joining',
    scenes: [
      {
        id: 'first', title: 'First start', about: 'The dots ripple until the server answers.',
        before: () => (signedOut(), (script.link = 'wait')), shows: 'form .hint',
      },
      {
        id: 'sign-in', title: 'Continue with Discord', about: 'The only button your friends need.',
        before: signedOut, shows: '.primary:not(:disabled)',
      },
      {
        id: 'first-down', title: "Server isn't running", about: 'On the first start.',
        before: () => (signedOut(), (script.link = 'down')), shows: '.error',
      },
      {
        id: 'link', title: 'Paste a link', about: 'For someone with an invite, who is not on the Discord server.',
        before: withLink, shows: 'input[placeholder^="juicebox"]',
      },
      {
        id: 'link-wrong', title: 'Wrong link', about: 'Something else was pasted.',
        before: () => (withLink(), (script.link = 'refuse')),
        steps: async () => (await type('Link', 'https://example.com'), await press('Continue')), shows: '.error',
      },
      {
        id: 'link-wait', title: 'Checking the link', about: 'The dots ripple until the server answers.',
        before: () => (withLink(), (script.link = 'wait')), steps: paste, shows: '.primary:disabled',
      },
      {
        id: 'discord', title: 'Discord with a link', about: 'The server answered, so the slice lights up.',
        before: withLink, steps: paste, shows: '.primary:not(:disabled)',
      },
      {
        id: 'discord-wait', title: 'Waiting for Discord', about: 'While the browser is open.',
        before: () => (signedOut(), (script.discord = 'wait')),
        steps: () => press('Continue with Discord'), shows: 'form p:not(.hint)',
      },
      {
        id: 'discord-no', title: 'Not a member', about: 'Signed in with Discord, but not on your Discord server.',
        before: () => (signedOut(), (script.discord = 'refuse')),
        steps: () => press('Continue with Discord'), shows: '.error',
      },
      {
        id: 'browser', title: 'Browser: signed in', about: 'The page Discord sends people back to.',
        page: { title: "You're in", text: 'You can close this tab and go back to juicebox.' }, shows: 'h1',
      },
      {
        id: 'browser-no', title: "Browser: didn't work", about: 'The same page after a problem.',
        page: { title: "That didn't work", text: 'Go back to juicebox to see why.' }, shows: 'h1',
      },
      {
        id: 'password-join', title: 'Join with a password', about: 'Only on servers without Discord sign-in.',
        before: () => (signedOut(), passwords()),
        steps: async () => (await paste(), await type('Your name', 'Alex')), shows: 'input[type=password]',
      },
      {
        id: 'password-sign-in', title: 'Sign in with a password', about: 'A link without an invite, on a second PC.',
        before: () => (signedOut(), passwords(), (server.link.has_invite = false)), steps: paste, shows: 'input[type=password]',
      },
      {
        id: 'opening', title: 'Opening the app', about: 'The logo ripples for two seconds, then the chat appears.',
        intro: true, shows: 'article',
      },
      {
        id: 'connecting', title: 'Starting up', about: 'Signed in before, now connecting.',
        before: () => (server.state = 'silent'), shows: '.connecting canvas',
      },
      {
        id: 'unreachable', title: "Can't reach the server", about: 'It keeps trying by itself.',
        before: () => (server.state = 'down'), shows: '.connecting .button',
      },
    ],
  },
  {
    title: 'Chat',
    scenes: [
      { id: 'chat', title: 'A conversation', about: 'Text, code, replies, reactions, files and a hidden spoiler.', shows: 'article' },
      {
        id: 'pictures', title: 'Pictures', about: 'Several in one message.',
        steps: ({ chat }) => visit(chat, MOVIES), shows: '.picture + .picture img',
      },
      {
        id: 'viewer', title: 'Picture viewer', about: 'After clicking a picture.',
        steps: async ({ chat }) => {
          await visit(chat, MOVIES)
          await press('Enlarge still-1.jpg')
        },
        shows: 'dialog[open] footer',
      },
      {
        id: 'message-menu', title: 'Message buttons', about: 'Appear when the mouse is over a message.',
        steps: () => pointAt('The plan for Saturday', 'React'), shows: 'article:focus-within .actions',
      },
      {
        id: 'emoji', title: 'Emoji picker', about: 'For reactions and for the message box.',
        steps: async () => (await pointAt('The plan for Saturday', 'React')).click(), shows: '.picker',
      },
      {
        id: 'reply', title: 'Replying', about: 'The quoted message sits above the message box.',
        steps: async () => ((await pointAt('classic. how long', 'Reply')).click(), await type('Message general', 'Too long')), shows: '.replying',
      },
      {
        id: 'edit', title: 'Editing', about: 'Right where the message is.',
        steps: async () => (await pointAt('The plan for Saturday', 'Edit')).click(), shows: 'article textarea',
      },
      {
        id: 'mention', title: 'Mentioning someone', about: 'Suggestions after typing @.',
        steps: () => type('Message general', 'Movie on Friday? @'), shows: '.suggestions',
      },
      {
        id: 'emoji-typing', title: 'Emoji by name', about: 'Suggestions after a colon.',
        steps: () => type('Message general', 'nice :par'), shows: '.suggestions',
      },
      {
        id: 'attach', title: 'Attaching files', about: 'They upload while you write.',
        before: () => (script.upload = 0.6),
        steps: async () => (await press('Attach files'), await type('Message general', 'For Saturday'), await sleep(900)), shows: '.files progress',
      },
      {
        id: 'drop', title: 'Dropping files', about: 'While dragging files over the window.',
        steps: async () => (await see('.composer'), dragFiles(true)), shows: '.drop',
      },
      {
        id: 'typing', title: 'Someone is typing', about: 'Below the message box.',
        steps: async () => {
          await see('article')
          const again = () => [MIA, KENJI].forEach((user) => server.emit({ ev: 'typing', channel: GENERAL, user }))
          again()
          setInterval(again, 4000)
        },
        shows: '.typing:not(:empty)',
      },
      {
        id: 'unread', title: 'New messages', about: 'Unread channels stand out, and mentions are counted.',
        before: () => {
          const unread = server.messages.filter((m) => m.channel === GENERAL).at(-4)!
          server.reads[GENERAL] = unread.id
          server.reads[MOVIES] = 0
        },
        steps: async ({ chat }) => {
          await see('article')
          server.emit({ ev: 'message', message: server.add(GAMING, KENJI, '@alex where are you?') })
          server.emit({ ev: 'message', message: server.add(DM_MIA, MIA, 'cake is here!') })
          await sleep(100)
          chat.pings[GAMING] = 2
        },
        shows: '.divider.unread',
      },
      {
        id: 'scrolled', title: 'Reading older messages', about: 'With a way back to the newest.',
        steps: async () => {
          const list = (await see('article')).closest('.list')!
          // Pictures that are still loading can push the end back into view.
          for (let i = 0; i < 20 && !document.querySelector('.present'); i++) {
            list.scrollTop = list.scrollHeight / 2
            await sleep(100)
          }
        },
        shows: '.present',
      },
      { id: 'empty', title: 'Empty channel', about: 'Before the first message.', steps: ({ chat }) => visit(chat, PLANS), shows: '.start:only-child' },
      { id: 'private', title: 'Private messages', about: 'Only the two of you can see these.', steps: ({ chat }) => visit(chat, DM_MIA), shows: '[aria-label="Message Mia"]' },
      {
        id: 'offline', title: 'Connection lost', about: 'Messages wait until it is back.',
        steps: async ({ chat }) => {
          await see('article')
          server.goDown()
          chat.sendMessage(GENERAL, 'be right there', [], null)
        },
        shows: '.offline',
      },
      {
        id: 'failed', title: 'Message not sent', about: 'If the server refuses one.',
        before: () => (server.failing.send = { code: 'not_found', msg: 'An attached file is no longer available. Attach it again.' }),
        steps: async ({ chat }) => (await see('article'), chat.sendMessage(GENERAL, 'here are the photos', [], null)), shows: '.waiting.failed',
      },
    ],
  },
  {
    title: 'Calls',
    scenes: [
      {
        id: 'call', title: 'In a call', about: 'Whoever talks gets an orange ring.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI, JONAS), server.setVoice(JONAS, { muted: true }), (voice.speaking = { [MIA]: true })), shows: '[aria-label="Call"]',
      },
      {
        id: 'muted', title: 'Muted', about: 'Your microphone is off.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), voice.toggleMute()), shows: '[aria-label="Mute"].off',
      },
      {
        id: 'deafened', title: 'Deafened', about: 'You hear nobody, and nobody hears you.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), voice.toggleDeafen()), shows: '[aria-label="Deafen"].off',
      },
      {
        id: 'push-to-talk', title: 'Push to talk', about: 'A reminder of the key.', settings: { pushToTalk: { key: 0x56, label: 'V' } },
        steps: async () => (await see('article'), inCall(MIA)), shows: '[aria-label="Call"] p',
      },
      {
        id: 'share', title: 'Share menu', about: 'Quality and sound, before choosing a window.',
        steps: async () => (await see('article'), inCall(MIA, KENJI), await press('Share your screen')), shows: '#share-menu',
      },
      {
        id: 'watching', title: 'Watching a screen', about: 'Above the conversation. The lower edge can be dragged.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), watch(voice, KENJI), (voice.speaking = { [KENJI]: true })), shows: 'figure video', hides: '.present',
      },
      {
        id: 'watching-controls', title: 'Screen controls', about: 'What appears when the mouse is over a shared screen.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), watch(voice, KENJI), (await see('figcaption input')).focus()), shows: 'figure:focus-within figcaption',
      },
      {
        id: 'watching-two', title: 'Two screens', about: 'Up to four fit next to each other.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), watch(voice, KENJI, MIA)), shows: 'figure + figure video', hides: '.present',
      },
      {
        id: 'on-hold', title: 'Slow connection', about: 'The picture waits, the sound carries on.',
        steps: async ({ voice }) => (await see('article'), inCall(KENJI), watch(voice, KENJI), await sleep(300), (voice.paused = { [KENJI]: true })), shows: '.notice', hides: '.present',
      },
      {
        id: 'sharing', title: 'Sharing your screen', about: 'A preview of what everyone sees.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), await voice.startShare()), shows: '[aria-label="Stop sharing"]', hides: '.present',
      },
      {
        id: 'reconnecting', title: 'Call reconnecting', about: 'It rejoins by itself.',
        steps: async ({ voice }) => (await see('article'), inCall(MIA, KENJI), (voice.status = 'reconnecting')), shows: '[aria-label="Call"]',
      },
    ],
  },
  {
    title: 'People',
    scenes: [
      {
        id: 'person', title: 'Someone in your call', about: 'Click a seat. As the owner you also see the lower half.',
        steps: async () => (await see('article'), inCall(MIA, KENJI), await press('Kenji, online, in Lounge')), shows: '.card input[type=range]',
      },
      { id: 'person-remove', title: 'Removing someone', about: 'Asks once more before doing it.', steps: async () => (await press("Leo, away"), await press('Remove from server')), shows: '.card .danger' },
      {
        id: 'person-reset', title: 'New password', about: 'Only on servers without Discord sign-in.', before: passwords,
        steps: async () => (await press('Jonas, online'), await press('Reset password'), await read('New password')), shows: '.card .password',
      },
      { id: 'me', title: 'Your own seat', about: 'With do not disturb.', steps: () => press('Alex, online'), shows: '.card' },
      { id: 'invites', title: 'Inviting people', about: 'Click an empty seat.', steps: () => press('Invite someone to seat 8'), shows: 'dialog[open] li' },
      {
        id: 'full', title: 'All seats taken', about: 'Ten people is the limit.',
        before: () => ['Nora', 'Omar', 'Tess'].forEach((name, i) => server.users.push({ ...server.users[2]!, id: 20 + i, seat: 7 + i, name, username: name.toLowerCase() })),
        steps: async () => (await see('[aria-label="Tess, online"]'), await reachable('Search'), await reachable('Settings')),
        shows: '[aria-label="Tess, online"]',
      },
    ],
  },
  {
    title: 'Channels and search',
    scenes: [
      { id: 'channel-new', title: 'New channel', about: 'The + next to a heading.', steps: () => press('New text channel'), shows: 'dialog[open]' },
      { id: 'channel-edit', title: 'Edit channel', about: 'The gear on a channel.', steps: () => press('Edit movie night'), shows: 'dialog[open] .delete' },
      { id: 'channel-delete', title: 'Delete channel', about: 'Asks once more before doing it.', steps: async () => (await press('Edit movie night'), await press('Delete channel')), shows: 'dialog[open] .delete' },
      { id: 'channel-voice', title: 'Edit voice channel', about: 'Without a topic.', steps: () => press('Edit Lounge'), shows: 'dialog[open]' },
      { id: 'search', title: 'Search', about: 'Ctrl+F. Every word has to appear.', steps: async () => (await press('Search'), await type('Search for', 'saturday')), shows: '.result' },
      { id: 'search-none', title: 'Nothing found', about: 'The same search without a match.', steps: async () => (await press('Search'), await type('Search for', 'pineapple')), shows: '.results > p' },
    ],
  },
  {
    title: 'Settings and notices',
    scenes: [
      { id: 'settings', title: 'Profile', about: 'Name and picture.', steps: () => settingsPage(), shows: 'dialog[open] .picture' },
      { id: 'settings-password', title: 'Profile with password', about: 'Only on servers without Discord sign-in.', before: passwords, steps: () => settingsPage(), shows: 'dialog[open] input[type=password]' },
      { id: 'settings-sound', title: 'Voice and sound', about: 'Devices, push to talk and clean-up.', steps: () => settingsPage('Voice and sound'), shows: 'dialog[open] select' },
      { id: 'settings-key', title: 'Choosing a talk key', about: 'Waiting for a key or mouse button.', steps: async () => (await settingsPage('Voice and sound'), await press('Choose a key')), shows: 'dialog[open] .row' },
      { id: 'settings-app', title: 'App', about: 'Theme, notifications and tray.', steps: () => settingsPage('App'), shows: 'dialog[open] fieldset' },
      { id: 'settings-server', title: 'Server', about: 'Only admins see this page.', steps: () => settingsPage('Server'), shows: 'dialog[open] .page > p' },
      {
        id: 'notices', title: 'Notices', about: 'Short messages at the top right. Click one to close it.',
        steps: async ({ toast }) => {
          const show = () => {
            toast('Link copied. Send it to one person.')
            toast("Calls can't get through to the server. Its firewall has to allow UDP on port 7700, not just TCP.", 'error')
          }
          await see('article')
          show()
          setInterval(show, 2000)
        },
        shows: '.toast.bad',
      },
    ],
  },
]

export const scenes = groups.flatMap((group) => group.scenes)
