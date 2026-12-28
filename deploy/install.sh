#!/bin/sh
# Installs or updates the Juicebox server on a Linux machine with systemd.
#
#   sudo sh install.sh --discord APPLICATION_ID
#
# With --discord, people sign in with Discord. Without it, they choose a username and password.
#
# Running it again with a newer juicebox-server next to it updates the server. Your settings
# (/etc/juicebox/juicebox.toml) and data (/var/lib/juicebox) are never touched.
set -eu

fail() { echo "Error: $*" >&2; exit 1; }

discord=
while [ $# -gt 0 ]; do
    case $1 in
        --discord)
            discord=${2:-}
            case $discord in
                *[!0-9]* | "") fail "--discord needs the Application ID from Discord's Developer Portal, a long number" ;;
            esac
            shift 2
            ;;
        *) fail "unknown option: $1" ;;
    esac
done

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
[ "$(id -u)" = 0 ] || fail "run this as root: sudo sh install.sh"
command -v systemctl >/dev/null || fail "this machine doesn't use systemd"
[ -f "$here/juicebox-server" ] || fail "juicebox-server is missing. Keep it next to install.sh"

# Try the new program before replacing anything, in case it is for another kind of processor.
chmod 755 "$here/juicebox-server"
version=$("$here/juicebox-server" --version) || fail "juicebox-server doesn't run here. Is it the right build for this processor ($(uname -m))?"

update=no
[ -e /var/lib/juicebox/juicebox.db ] && update=yes

if ! id juicebox >/dev/null 2>&1; then
    useradd --system --home-dir /var/lib/juicebox --shell /usr/sbin/nologin juicebox
fi

install -m 755 "$here/juicebox-server" /usr/local/bin/juicebox-server.new
mv -f /usr/local/bin/juicebox-server.new /usr/local/bin/juicebox-server
install -m 644 "$here/juicebox.service" /etc/systemd/system/juicebox.service

mkdir -p /etc/juicebox
if [ ! -f /etc/juicebox/juicebox.toml ]; then
    cat > /etc/juicebox/juicebox.toml <<'TOML'
# juicebox server settings. Restart after changing them: systemctl restart juicebox

# TCP for chat and files, UDP for voice and screen sharing. Both use this number.
port = 7700

# Where messages, files and backups are kept.
data_dir = "/var/lib/juicebox"

# The address used in the very first join link. Leave empty to detect it.
public_host = ""

# Largest single file, and the most space all files together may use.
max_upload_mb = 100
max_storage_gb = 10

# Daily database backups to keep in data_dir/backups.
backups = 7

# The Application ID from Discord's Developer Portal. It isn't secret. With it, people sign in with
# Discord. Leave it empty to use usernames and passwords instead.
discord_client_id = ""

# To let everyone from a Discord server in without an invite: the ID of that server, and the ID of
# your own Discord account, which makes you the owner. In Discord, turn on Settings, Advanced,
# Developer Mode, then right-click the server or your name and copy the ID.
discord_server_id = ""
discord_owner_id = ""
TOML
fi
if [ -n "$discord" ]; then
    if grep -q '^discord_client_id *=' /etc/juicebox/juicebox.toml; then
        sed -i "s/^discord_client_id *=.*/discord_client_id = \"$discord\"/" /etc/juicebox/juicebox.toml
    else
        printf '\ndiscord_client_id = "%s"\n' "$discord" >> /etc/juicebox/juicebox.toml
    fi
fi
chmod 644 /etc/juicebox/juicebox.toml
port=$(sed -n 's/^port *= *\([0-9]*\).*/\1/p' /etc/juicebox/juicebox.toml)
port=${port:-7700}

# Bigger network buffers, so that bursts of video aren't dropped.
cat > /etc/sysctl.d/90-juicebox.conf <<'SYSCTL'
net.core.rmem_max = 4194304
net.core.wmem_max = 4194304
SYSCTL
sysctl -q -p /etc/sysctl.d/90-juicebox.conf || echo "Note: couldn't raise the network buffer size. Everything still works."

if command -v ufw >/dev/null && ufw status | grep -q "Status: active"; then
    ufw allow "$port" >/dev/null && echo "Opened port $port in ufw."
elif command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
    firewall-cmd -q --permanent --add-port="$port/tcp" --add-port="$port/udp"
    firewall-cmd -q --reload && echo "Opened port $port in firewalld."
fi

systemctl daemon-reload
systemctl enable -q juicebox
systemctl restart juicebox
sleep 2
systemctl is-active -q juicebox || { journalctl -u juicebox -n 20 --no-pager; fail "the server didn't start. See the messages above"; }

echo
echo "$version is running."
if [ $update = yes ]; then
    echo "Updated. Everyone reconnects by themselves, and all data and settings are unchanged."
    exit 0
fi
echo "If your hosting provider has its own firewall, open port $port there too, for both TCP and UDP."
echo
echo "Your join link:"
runuser -u juicebox -- /usr/local/bin/juicebox-server --config /etc/juicebox/juicebox.toml link
