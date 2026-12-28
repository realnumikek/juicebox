<p align="center">
  <img src="docs/banner.svg" width="100%" alt="juicebox">
</p>

<h3 align="center">A private place for up to ten friends</h3>

<p align="center">
  Text channels, direct messages, files, voice calls and screen sharing.<br>
  You run the server, so nobody else has your conversations.
</p>

<p align="center">
  <img alt="server: Rust" src="https://img.shields.io/badge/server-Rust-ffa500?style=flat-square&labelColor=2b1c06&logo=rust&logoColor=ffa500">
  <img alt="app: Tauri 2" src="https://img.shields.io/badge/app-Tauri%202-ffa500?style=flat-square&labelColor=2b1c06&logo=tauri&logoColor=ffa500">
  <img alt="interface: Svelte 5" src="https://img.shields.io/badge/interface-Svelte%205-ffa500?style=flat-square&labelColor=2b1c06&logo=svelte&logoColor=ffa500">
  <img alt="runs on: Windows" src="https://img.shields.io/badge/runs%20on-Windows-ffa500?style=flat-square&labelColor=2b1c06">
  <img alt="seats: 10" src="https://img.shields.io/badge/seats-10-ffa500?style=flat-square&labelColor=2b1c06">
</p>

<p align="center">
  <a href="#set-up-the-server">Set up</a> |
  <a href="#invite-people">Invite people</a> |
  <a href="#look-after-the-server">Look after it</a> |
  <a href="#how-private-is-it">Privacy</a> |
  <a href="#building">Building</a>
</p>

<p align="center">
  <img src="docs/watching.webp" width="100%" alt="Three people in a call. One of them shares a game, which fills the upper half of the window, above the chat.">
</p>

<p align="center"><img src="docs/seats-1.svg" alt=""></p>

## What's inside

| <img src="docs/chat.webp" alt="A text channel with replies, reactions, a hidden spoiler and a file"> | <img src="docs/emoji.webp" alt="The emoji picker, open above a message"> |
| :---: | :---: |
| **Chat** with replies, reactions, code, spoilers and files | **React** with any emoji, and search through everything said |
| <img src="docs/share.webp" alt="The menu for sharing a screen: smooth, sharp or light, with or without sound"> | <img src="docs/light.webp" alt="The app in its light theme, during a call"> |
| **Share a screen** in up to 1080p at 60 fps, with its sound | **Dark or light**, whichever you prefer |

- **One click to get in.** Friends from your Discord server sign in with Discord, and bring their name and picture.
- **Made for games.** The graphics card encodes shared screens, and push to talk works while a game is in front.
- **Heals itself.** After a dropped connection, the chat and the call come back on their own. Messages written in
  the meantime are sent afterwards.
- **Small.** The server is one file and needs around 10 MB of memory. The installer is under 4 MB.

<p align="center"><img src="docs/seats-2.svg" alt=""></p>

## How it fits together

<p align="center">
  <img src="docs/diagram.svg" width="100%" alt="Your app and your friends' apps talk to your server. The server keeps the messages and files, and asks Discord who somebody is.">
</p>

- **Server:** one Rust program for a small Linux VPS. No database to set up, no domain, no certificates.
- **App:** a Windows desktop app (Tauri: Rust with a small web interface).

<p align="center"><img src="docs/seats-3.svg" alt=""></p>

## Set up the server

### 1. Let people sign in with Discord

Discord only tells the server who someone is. You decide who gets in: everyone on your Discord server, or
only people with an invite.

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and pick an application,
   or create one. Its name and picture are what people see when they approve.
2. Under **OAuth2**, add this redirect exactly as it is, and save:

   ```text
   http://127.0.0.1:47613/callback
   ```

3. On the same page, turn on **Public Client**. The app can't keep a secret, so it proves itself in another
   way (PKCE), which Discord only accepts with this switch on.
4. Copy the **Application ID** from **General Information**. It isn't secret, and there is no client secret to
   look after.
5. To let in everyone from your Discord server, you also need its ID and the ID of your own account. In
   Discord, turn on **Settings, Advanced, Developer Mode**, then right-click the server and your name.

> [!TIP]
> You can skip this. People then choose a username and password instead.

### 2. Install it on a VPS

You need a Linux VPS with a public IP address and systemd (Debian, Ubuntu, Fedora and most others). The
smallest one any provider sells is enough, since the server itself uses around 10 MB of memory. Bandwidth
matters more: every shared screen is sent to each viewer, at up to 10 Mbit/s per viewer.

1. Copy `juicebox-server-linux-x86_64.tar.gz` to the VPS (for an ARM server, use the `aarch64` file):

   ```powershell
   scp release\juicebox-server-linux-x86_64.tar.gz root@YOUR-SERVER-IP:
   ```

2. Sign in to the VPS and install it:

   ```sh
   tar xzf juicebox-server-linux-x86_64.tar.gz
   sudo sh juicebox-server/install.sh --discord APPLICATION_ID
   ```

3. If your provider has its own firewall (Hetzner, AWS, Oracle and others), open port **7700 for both TCP
   and UDP** there. If only TCP is open, chat works but calls don't.

> [!IMPORTANT]
> The installer prints your join link. **Whoever uses that first link becomes the owner**, so use it yourself.

If the link shows a private address such as `10.0.0.4`, replace that part with the VPS's public IP.

To let in everyone from your Discord server, fill in `discord_server_id` and `discord_owner_id` in
`/etc/juicebox/juicebox.toml` and run `systemctl restart juicebox`.

### Or on a shared host without root, such as Ultra.cc

This keeps everything in `~/juicebox` and runs it as your own systemd service. Pick a port that belongs to you
(on Ultra.cc, `app-ports free` lists them).

```sh
tar xzf juicebox-server-linux-x86_64.tar.gz
sh juicebox-server/install-user.sh --port PORT --host YOUR-HOST \
    --discord APPLICATION_ID --members DISCORD_SERVER_ID --owner YOUR_DISCORD_ID
```

To update, unpack a newer archive and run `sh juicebox-server/install-user.sh` without options. The settings are
in `~/juicebox/juicebox.toml`, and `journalctl --user -u juicebox` shows what the server is doing.

<p align="center"><img src="docs/seats-4.svg" alt=""></p>

## Make an app that knows your server

Then your friends only press **Continue with Discord**. The server writes its own link to the log when it
starts (`members sign in with juicebox://…`). Put that link into a file called `juicebox.link` next to
`Cargo.toml`, and build the installer. Git ignores the file, so your address stays private.

<p align="center"><img src="docs/seats-5.svg" alt=""></p>

## Invite people

Give everyone the installer, `juicebox_…_x64-setup.exe`.

Someone who isn't on your Discord server needs an invite: click an empty seat at the top of the window and copy
a link. Each link works for one person and lasts seven days.

Whoever you remove stays out until you invite them again, even if they are on the Discord server. The other way
round, leaving the Discord server doesn't remove anyone who is already in.

> [!NOTE]
> Windows shows a "Windows protected your PC" warning for the installer, because it isn't signed with a paid
> certificate. People can continue with *More info*, then *Run anyway*.

<p align="center"><img src="docs/seats-6.svg" alt=""></p>

## Look after the server

| To | Run on the VPS |
| --- | --- |
| Update | Unpack the new archive and run `sudo sh juicebox-server/install.sh` again |
| See what it is doing | `journalctl -u juicebox -f` |
| Change settings | Edit `/etc/juicebox/juicebox.toml`, then `systemctl restart juicebox` |
| Let someone in who lost their Discord account | `sudo -u juicebox juicebox-server -c /etc/juicebox/juicebox.toml link-discord NAME NEW_DISCORD_ID` |
| Reset a password, if you don't use Discord | `sudo -u juicebox juicebox-server -c /etc/juicebox/juicebox.toml reset-password NAME` |

### Send out a new version of the app

Everyone's app updates itself. It looks for a new version when it starts and every three hours, downloads it in
the background, and installs it the next time it is opened. If the window stays closed and nothing is going on,
it also installs it in the tray. Calls, drafts and unsent messages are never interrupted.

Once, make a key to sign updates with. Keep a copy of it somewhere safe: without it, apps that are already out
there accept no more updates.

```powershell
cd app; npx tauri signer generate --ci -w $env:USERPROFILE\.juicebox-keys\update.key
```

Put the public half (`update.key.pub`) into `app/src-tauri/update.pub`. Then, for every new version, raise `version`
in `Cargo.toml`, build it, and hand it to your server:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1
```

```powershell
powershell -ExecutionPolicy Bypass -File scripts\publish-update.ps1 -Server USER@YOUR-HOST
```

The server passes updates on to signed-in members only. It can't make any itself, because the key never leaves
your PC.

### Restarts and backups

Restarting takes about a second. Apps reconnect on their own, calls included, and messages written in the
meantime are sent afterwards.

> [!WARNING]
> **Backups.** Everything is in `/var/lib/juicebox`. The server saves a copy of the database to `backups/`
> every day and keeps seven. Those copies are on the same disk, so also copy the folder somewhere else now
> and then. The most important files are `cert.pem` and `key.pem`: without them, every app has to join again
> with a new link.

<p align="center"><img src="docs/seats-7.svg" alt=""></p>

## How private is it?

- All traffic is encrypted: TLS 1.3 for chat and files, DTLS-SRTP for calls.
- A join link contains the fingerprint of your server's certificate. The app talks to that exact server and
  refuses any other.
- With Discord sign-in, the server learns each person's Discord name, ID and picture, and whether they are on
  your Discord server. It can't read their Discord messages or list their other servers, and Discord never sees
  anything said here. Each sign-in is tied to your server's certificate, so another server can't reuse it to get
  into yours.
- Without Discord, passwords are stored as Argon2id hashes.
- Direct messages are hidden from everyone else, admins included.
- It is **not end-to-end encrypted**. Whoever controls the VPS could read messages and listen to calls.
- Friends see each other's names, but never each other's IP addresses. All traffic goes through the server.

<p align="center"><img src="docs/seats-8.svg" alt=""></p>

## Limits

- Ten members. Calls rely on this: every connection is set up for nine other people from the start.
- Calls need UDP. On networks that block it, such as some offices and schools, chat works but calls don't.
- A shared screen adapts to its slowest viewer, down to 1 Mbit/s. Viewers below that keep the sound but get no
  picture until their connection improves.
- Push to talk doesn't work while a program running as administrator is in front.
- The app updates itself, but only from 0.2.0 on. Anyone with an older version needs one more installer by hand.

<p align="center"><img src="docs/seats-9.svg" alt=""></p>

## Building

You need Rust, Node.js and the Visual Studio Build Tools (C++).

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1
```

This puts the installer and the server archive into `release\`. The first run downloads the Linux compiler
(zig) into `%USERPROFILE%\.juicebox-build`, and a full build takes several minutes. Add `-Arm` for ARM servers.

If this folder is synced by OneDrive or similar, keep build output out of it. Create `.cargo\config.toml`:

```toml
[build]
target-dir = "C:/Users/YOU/.juicebox-build/target"
```

### Working on it

```powershell
cargo run -p juicebox-server
```

```powershell
cd app; npx tauri dev
```

To talk to yourself, start a second copy of the app with `juicebox.exe --profile two`. Each profile has its
own account.

### See every screen

```powershell
cd app; npm run demo
```

Opens a window with a list of every screen and menu of the app, filled with made-up people and messages. It
runs the real interface, so changes in `app/src` show up at once. No server is needed. To get a single
`juicebox-demo.exe` in `release\` instead, run `powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -DemoOnly`.

New screens go into `app/demo/scenes.ts`.

| Folder | What's inside |
| --- | --- |
| `crates/proto` | Messages between app and server, and join links |
| `crates/server` | The server. `sfu.rs` is the voice and video relay |
| `crates/net` | The app's networking: certificate pinning, reconnecting, file transfer |
| `app/src-tauri` | The desktop app's Rust side |
| `app/src` | The interface (Svelte) |
| `app/demo` | The demo: a pretend server, and the list of screens |
| `docs` | The pictures in this file. `node scripts/readme-art.mjs` draws the banner, the dividers and the diagram |
| `app/src-tauri/icons` | The logo, drawn by `node scripts/draw-icon.mjs`. Then run `node scripts/icons.mjs` |

<p align="center"><img src="docs/seats-10.svg" alt=""></p>

## Tests

```powershell
cargo test
```

Runs in a few seconds. `tests/calls.rs` simulates whole calls over bad networks, `tests/server.rs` runs real
clients against a real server.

```powershell
cd app; npm test; npx tauri build --debug --no-bundle; cargo build -p juicebox-server; npm run e2e
```

Opens two copies of the app and has them chat, call and share a screen, including a server restart in the
middle. With `E2E_DISCORD=1` the app knows its server and they sign in with a stand-in for Discord. Set
`E2E_WSL` to the name of a WSL distribution to run the Linux server in it instead.

```powershell
cd app; npm run demo:build-web; npm run demo:check
```

Opens every screen of the demo in both themes and makes sure that it shows what it should, without errors. Set
`DEMO_OUT` to a folder to get a picture of each.

<p align="center"><sub>All ten seats taken. Real Juicers Only.</sub></p>
