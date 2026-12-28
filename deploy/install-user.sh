#!/bin/sh
# Installs or updates the server on a machine where you aren't the administrator, such as a shared host
# like Ultra.cc. Everything stays in ~/juicebox, and systemd keeps it running for your user.
#
#   sh install-user.sh --port 12345 --host example.usbx.me \
#       --discord APPLICATION_ID --members DISCORD_SERVER_ID --owner YOUR_DISCORD_ID
#
# The options are only needed the first time. Running it again with a newer juicebox-server next to it
# updates the server, and never touches your settings (~/juicebox/juicebox.toml) or data (~/juicebox/data).
set -eu

fail() { echo "Error: $*" >&2; exit 1; }
number() { case $2 in *[!0-9]* | "") fail "$1 needs a number" ;; esac; }

port= host= discord= members= owner=
while [ $# -gt 0 ]; do
    value=${2:-}
    case $1 in
        --port) number "$1" "$value"; port=$value ;;
        --host) host=$value ;;
        --discord) number "$1" "$value"; discord=$value ;;
        --members) number "$1" "$value"; members=$value ;;
        --owner) number "$1" "$value"; owner=$value ;;
        *) fail "unknown option: $1" ;;
    esac
    shift 2 || fail "$1 needs a value"
done
case $host in *[!A-Za-z0-9.:-]*) fail "that host name isn't valid" ;; esac

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
home=$HOME/juicebox
[ "$(id -u)" != 0 ] || fail "as root, use install.sh instead"
[ -f "$here/juicebox-server" ] || fail "juicebox-server is missing. Keep it next to install-user.sh"
XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
export XDG_RUNTIME_DIR
systemctl --user show-environment >/dev/null 2>&1 || fail "systemd doesn't manage services for your user here"

# Try the new program before replacing anything.
chmod 755 "$here/juicebox-server"
version=$("$here/juicebox-server" --version) || fail "juicebox-server doesn't run here. Is it the right build for this processor ($(uname -m))?"

umask 077
mkdir -p "$home" "$HOME/.config/systemd/user"
if [ ! -f "$home/juicebox.toml" ]; then
    [ -n "$port" ] && [ -n "$host" ] || fail "the first time, --port and --host are needed"
    [ -z "$members" ] || [ -n "$owner" ] || fail "--members also needs --owner"
    cat > "$home/juicebox.toml" <<TOML
# juicebox server settings. Restart after changing them: systemctl --user restart juicebox

# TCP for chat and files, UDP for voice and screen sharing. Both use this number.
port = $port

# The address that people connect to.
public_host = "$host"

# Where messages, files and backups are kept.
data_dir = "$home/data"

# Largest single file, and the most space all files together may use.
max_upload_mb = 100
max_storage_gb = 10

# Daily database backups to keep in data/backups.
backups = 7

# The Application ID from Discord's Developer Portal. It isn't secret.
discord_client_id = "$discord"

# Everyone on this Discord server gets in without an invite, while seats are free.
discord_server_id = "$members"

# The Discord account of the owner.
discord_owner_id = "$owner"
TOML
fi

update=no
[ ! -e "$home/data/juicebox.db" ] || update=yes
# Kept until the new one has proven itself.
[ ! -f "$home/juicebox-server" ] || cp -p "$home/juicebox-server" "$home/juicebox-server.old"
cp "$here/juicebox-server" "$home/juicebox-server.new"
chmod 700 "$home/juicebox-server.new"
mv -f "$home/juicebox-server.new" "$home/juicebox-server"

cat > "$HOME/.config/systemd/user/juicebox.service" <<UNIT
[Unit]
Description=juicebox chat server
After=network.target

[Service]
ExecStart=$home/juicebox-server --config $home/juicebox.toml
WorkingDirectory=$home
# One thread per processor would be far too many on a big shared machine.
Environment=TOKIO_WORKER_THREADS=4
UMask=0077
Restart=always
RestartSec=2
TimeoutStopSec=10
NoNewPrivileges=yes

[Install]
WantedBy=default.target
UNIT

systemctl --user daemon-reload
systemctl --user enable -q juicebox
systemctl --user restart juicebox
sleep 3
if ! systemctl --user is-active -q juicebox; then
    journalctl --user -u juicebox -n 20 --no-pager 2>/dev/null || true
    if [ -f "$home/juicebox-server.old" ]; then
        mv -f "$home/juicebox-server.old" "$home/juicebox-server"
        systemctl --user restart juicebox
        fail "the new version didn't start, so the previous one is running again. See the messages above"
    fi
    fail "the server didn't start. See the messages above"
fi

[ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null)" != no ] ||
    loginctl enable-linger 2>/dev/null ||
    echo "Note: this host stops your programs when you log out. Ask its support to enable lingering."

echo "$version is running, and starts by itself after a reboot."
[ $update = no ] || echo "Updated. Everyone reconnects by themselves, and all data and settings are unchanged."
