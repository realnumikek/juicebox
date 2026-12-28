<img src="app/src-tauri/icons/juicebox.svg" width="96" alt="">

# juicebox

A private place for up to ten friends: text channels, direct messages, files, voice calls and screen
sharing. You run the server, so nobody else has your conversations.

- **Server:** one Rust program for a small Linux VPS. No database to set up, no domain, no certificates.
- **App:** a Windows desktop app (Tauri: Rust with a small web interface).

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

You can skip this. People then choose a username and password instead.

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

The installer prints your join link. **Whoever uses that first link becomes the owner**, so use it yourself.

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

## Make an app that knows your server

Then your friends only press **Continue with Discord**. The server writes its own link to the log when it
starts (`members sign in with juicebox://…`). Put that link into a file called `juicebox.link` next to
`Cargo.toml`, and build the installer. Git ignores the file, so your address stays private.

## Invite people

Give everyone the installer, `juicebox_…_x64-setup.exe`.

Someone who isn't on your Discord server needs an invite: click an empty seat at the top of the window and copy
a link. Each link works for one person and lasts seven days.

Whoever you remove stays out until you invite them again, even if they are on the Discord server. The other way
round, leaving the Discord server doesn't remove anyone who is already in.

Windows shows a "Windows protected your PC" warning for the installer, because it isn't signed with a paid
certificate. People can continue with *More info*, then *Run anyway*.

## Look after the server

| To | Run on the VPS |
| --- | --- |
| Update | Unpack the new archive and run `sudo sh juicebox-server/install.sh` again |
| See what it is doing | `journalctl -u juicebox -f` |
| Change settings | Edit `/etc/juicebox/juicebox.toml`, then `systemctl restart juicebox` |
| Let someone in who lost their Discord account | `sudo -u juicebox juicebox-server -c /etc/juicebox/juicebox.toml link-discord NAME NEW_DISCORD_ID` |
| Reset a password, if you don't use Discord | `sudo -u juicebox juicebox-server -c /etc/juicebox/juicebox.toml reset-password NAME` |

Restarting takes about a second. Apps reconnect on their own, calls included, and messages written in the
meantime are sent afterwards.

**Backups.** Everything is in `/var/lib/juicebox`. The server saves a copy of the database to `backups/`
every day and keeps seven. Those copies are on the same disk, so also copy the folder somewhere else now
and then. The most important files are `cert.pem` and `key.pem`: without them, every app has to join again
with a new link.

## How private is it?

- All traffic is encrypted: TLS 1.3 for chat and files, DTLS-SRTP for calls.
- A join link contains the fingerprint of your server's certificate. The app talks to that exact server and
  refuses any other.
- With Discord sign-in, the server learns each person's Discord name, ID and picture, and whether they are on
  your Discord server. It can't read their Discord messages or list their other servers, and Discord never sees anything said here. Each sign-in is tied to
  your server's certificate, so another server can't reuse it to get into yours.
- Without Discord, passwords are stored as Argon2id hashes.
- Direct messages are hidden from everyone else, admins included.
- It is **not end-to-end encrypted**. Whoever controls the VPS could read messages and listen to calls.
- Friends see each other's names, but never each other's IP addresses. All traffic goes through the server.

## Limits

- Ten members. Calls rely on this: every connection is set up for nine other people from the start.
- Calls need UDP. On networks that block it, such as some offices and schools, chat works but calls don't.
- A shared screen adapts to its slowest viewer, down to 1 Mbit/s. Viewers below that keep the sound but get no
  picture until their connection improves.
- Push to talk doesn't work while a program running as administrator is in front.
- The app doesn't update itself. Send people the new installer; it installs over the old version.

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
| `app/src-tauri/icons` | The logo, drawn by `node scripts/draw-icon.mjs`. Then run `node scripts/icons.mjs` |

### Tests

```powershell
cargo test
```

Runs in a few seconds. `tests/calls.rs` simulates whole calls over bad networks, `tests/server.rs` runs real
clients against a real server.

```powershell
cd app; npm test; npx tauri build --debug --no-bundle; cargo build -p juicebox-server; npm run e2e
```

Opens two copies of the app and has them chat, call and share a screen, including a server restart in the
middle. With `E2E_DISCORD=1` the app knows its server and they sign in with a stand-in for Discord. Set `E2E_WSL` to the name of a WSL
distribution to run the Linux server in it instead.

```powershell
cd app; npm run demo:build-web; npm run demo:check
```

Opens every screen of the demo in both themes and makes sure that it shows what it should, without errors. Set
`DEMO_OUT` to a folder to get a picture of each.
