#!/bin/bash
# Phase 1, as root in the new distro: packages, the user, wsl.conf, and the Windows bridges in /usr/local/bin.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/config.env"

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y --no-install-recommends \
  python3 python3-gi python3-gi-cairo \
  gir1.2-gtk-4.0 gir1.2-adw-1 gir1.2-webkit-6.0 gir1.2-vte-3.91 gir1.2-soup-3.0 \
  librsvg2-common adwaita-icon-theme fonts-noto-core fonts-noto-color-emoji \
  libenchant-2-2 hunspell-en-us \
  dbus-user-session shared-mime-info desktop-file-utils xdg-utils \
  git openssh-client ca-certificates curl
apt-get clean

if ! id "$LINUX_USER" >/dev/null 2>&1; then
  existing=$(getent passwd 1000 | cut -d: -f1 || true)
  if [ -n "$existing" ]; then
    usermod -l "$LINUX_USER" -d "/home/$LINUX_USER" -m "$existing"
    groupmod -n "$LINUX_USER" "$existing" 2>/dev/null || true
  else
    useradd -m -s /bin/bash -u 1000 "$LINUX_USER"
  fi
fi

# systemd: a session bus and /run/user/<uid>, which GTK and Baude's host process expect.
# appendWindowsPath=false: Linux tools only on PATH, so a Windows claude.exe or git.exe is never picked up by mistake.
cat > /etc/wsl.conf <<EOF
[boot]
systemd=true

[user]
default=$LINUX_USER

[interop]
enabled=true
appendWindowsPath=false
EOF

for f in baude-launch baude-winopen baude-notifyd; do
  sed 's/\r$//' "$HERE/files/$f" > "/usr/local/bin/$f"
  chmod 755 "/usr/local/bin/$f"
done

echo "root phase done"
