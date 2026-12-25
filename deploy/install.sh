#!/bin/sh
# Installs or updates the Hearth server on a Linux machine with systemd.
#
#   sudo sh install.sh
#
# Running it again with a newer hearth-server next to it updates the server. Your settings
# (/etc/hearth/hearth.toml) and data (/var/lib/hearth) are never touched.
set -eu

fail() { echo "Error: $*" >&2; exit 1; }

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
[ "$(id -u)" = 0 ] || fail "run this as root: sudo sh install.sh"
command -v systemctl >/dev/null || fail "this machine doesn't use systemd"
[ -f "$here/hearth-server" ] || fail "hearth-server is missing. Keep it next to install.sh"

# Try the new program before replacing anything, in case it is for another kind of processor.
chmod 755 "$here/hearth-server"
version=$("$here/hearth-server" --version) || fail "hearth-server doesn't run here. Is it the right build for this processor ($(uname -m))?"

update=no
[ -e /var/lib/hearth/hearth.db ] && update=yes

if ! id hearth >/dev/null 2>&1; then
    useradd --system --home-dir /var/lib/hearth --shell /usr/sbin/nologin hearth
fi

install -m 755 "$here/hearth-server" /usr/local/bin/hearth-server.new
mv -f /usr/local/bin/hearth-server.new /usr/local/bin/hearth-server
install -m 644 "$here/hearth.service" /etc/systemd/system/hearth.service

mkdir -p /etc/hearth
if [ ! -f /etc/hearth/hearth.toml ]; then
    cat > /etc/hearth/hearth.toml <<'TOML'
# Hearth server settings. Restart after changing them: systemctl restart hearth

# TCP for chat and files, UDP for voice and screen sharing. Both use this number.
port = 7700

# Where messages, files and backups are kept.
data_dir = "/var/lib/hearth"

# The address used in the very first join link. Leave empty to detect it.
public_host = ""

# Largest single file, and the most space all files together may use.
max_upload_mb = 100
max_storage_gb = 10

# Daily database backups to keep in data_dir/backups.
backups = 7
TOML
fi
chmod 644 /etc/hearth/hearth.toml
port=$(sed -n 's/^port *= *\([0-9]*\).*/\1/p' /etc/hearth/hearth.toml)
port=${port:-7700}

# Bigger network buffers, so that bursts of video aren't dropped.
cat > /etc/sysctl.d/90-hearth.conf <<'SYSCTL'
net.core.rmem_max = 4194304
net.core.wmem_max = 4194304
SYSCTL
sysctl -q -p /etc/sysctl.d/90-hearth.conf || echo "Note: couldn't raise the network buffer size. Everything still works."

if command -v ufw >/dev/null && ufw status | grep -q "Status: active"; then
    ufw allow "$port" >/dev/null && echo "Opened port $port in ufw."
elif command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
    firewall-cmd -q --permanent --add-port="$port/tcp" --add-port="$port/udp"
    firewall-cmd -q --reload && echo "Opened port $port in firewalld."
fi

systemctl daemon-reload
systemctl enable -q hearth
systemctl restart hearth
sleep 2
systemctl is-active -q hearth || { journalctl -u hearth -n 20 --no-pager; fail "the server didn't start. See the messages above"; }

echo
echo "$version is running."
if [ $update = yes ]; then
    echo "Updated. Everyone reconnects by themselves, and all data and settings are unchanged."
    exit 0
fi
echo "If your hosting provider has its own firewall, open port $port there too, for both TCP and UDP."
echo
echo "Your join link:"
runuser -u hearth -- /usr/local/bin/hearth-server --config /etc/hearth/hearth.toml link
