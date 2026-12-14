#!/usr/bin/env bash
# HomeNet Watch by DDID: set up a Raspberry Pi (64-bit Raspberry Pi OS) to watch your
# home network around the clock. Run it again any time to update or repair.
#
#   curl -fsSL https://github.com/__REPO__/releases/latest/download/homenet-watch-pi-setup.sh | sudo bash
#
# What it does:
#   1. downloads the newest HomeNet Watch for this Pi and checks its fingerprint (SHA-256)
#   2. makes a "homenet" system user to run it (not root)
#   3. asks for a password for the web page
#   4. starts it now and every time the Pi starts, and restarts it if it ever stops
# To remove:  sudo bash homenet-watch-pi-setup.sh --remove
set -euo pipefail

REPO="${HNW_REPO:-__REPO__}"
DIR=/opt/homenet-watch
HOME_DIR=/var/lib/homenet-watch
SERVICE=/etc/systemd/system/homenet-watch.service
PORT="${HNW_PORT:-8080}"

say() { printf '\n\033[1;33m%s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31m%s\033[0m\n' "$*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || die "Please run with sudo:  curl -fsSL .../homenet-watch-pi-setup.sh | sudo bash"
command -v systemctl >/dev/null || die "This needs a system with systemd (Raspberry Pi OS has it)."

if [ "${1:-}" = "--remove" ]; then
  say "Removing HomeNet Watch (your data in $HOME_DIR is kept; delete it yourself if you want)."
  systemctl disable --now homenet-watch 2>/dev/null || true
  rm -f "$SERVICE"; systemctl daemon-reload
  rm -rf "$DIR"
  say "Removed."
  exit 0
fi

case "$(uname -m)" in
  aarch64|arm64) ASSET=homenet-watch-linux-aarch64 ;;
  x86_64)        ASSET=homenet-watch-linux-x86_64 ;;
  *) die "HomeNet Watch needs 64-bit Raspberry Pi OS (this system is $(uname -m)). Install the 64-bit version with Raspberry Pi Imager." ;;
esac
case "$REPO" in *__REPO__*|"") die "Set HNW_REPO to the GitHub repository, for example: sudo HNW_REPO=owner/repo bash setup.sh" ;; esac

BASE="https://github.com/$REPO/releases/latest/download"
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT

say "Downloading HomeNet Watch for this Pi..."
curl -fsSL "$BASE/$ASSET" -o "$TMP/$ASSET" || die "Couldn't download $BASE/$ASSET"
curl -fsSL "$BASE/SHA256SUMS.txt" -o "$TMP/SHA256SUMS.txt" || die "Couldn't download the fingerprints (SHA256SUMS.txt)"
( cd "$TMP" && grep " $ASSET\$" SHA256SUMS.txt | sha256sum -c --status - ) || die "The download's fingerprint doesn't match the published one, so it wasn't installed."
echo "Fingerprint checked."

if ! id homenet >/dev/null 2>&1; then
  useradd --system --home-dir "$HOME_DIR" --create-home --shell /usr/sbin/nologin homenet
fi
install -d -o homenet -g homenet "$HOME_DIR" "$DIR"

systemctl stop homenet-watch 2>/dev/null || true
install -o homenet -g homenet -m 755 "$TMP/$ASSET" "$DIR/homenet-watch"

run_as() { sudo -u homenet HOME="$HOME_DIR" "$@"; }

if [ -n "${HNW_PASSWORD:-}" ] || ! run_as test -s "$HOME_DIR/.config/HomeNetWatch/homenet-watch.json" || ! grep -q '"web_pass_hash":"[0-9a-f]' "$HOME_DIR/.config/HomeNetWatch/homenet-watch.json" 2>/dev/null; then
  PW="${HNW_PASSWORD:-}"
  while [ -z "$PW" ]; do
    read -r -s -p "Choose a password for the HomeNet Watch web page (at least 8 characters): " PW </dev/tty; echo
    read -r -s -p "Type it again: " PW2 </dev/tty; echo
    if [ "$PW" != "$PW2" ]; then echo "They didn't match. Try again."; PW=""; elif [ ${#PW} -lt 8 ]; then echo "Too short."; PW=""; fi
  done
  printf '%s\n' "$PW" | run_as "$DIR/homenet-watch" --set-web-password
  unset PW PW2
fi

cat > "$SERVICE" <<EOF
[Unit]
Description=HomeNet Watch (home network monitor by DDID)
After=network-online.target
Wants=network-online.target

[Service]
User=homenet
Environment=HOME=$HOME_DIR
WorkingDirectory=$HOME_DIR
ExecStart=$DIR/homenet-watch --headless --web-port $PORT
Restart=always
RestartSec=5
# ping and presence checks need raw network access; nothing else is granted
AmbientCapabilities=CAP_NET_RAW
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
EOF
systemctl daemon-reload
systemctl enable --now homenet-watch >/dev/null

IP=$(hostname -I 2>/dev/null | awk '{print $1}')
say "HomeNet Watch is running and starts by itself whenever the Pi starts."
echo "Open it from any phone or computer at home:"
[ -n "$IP" ] && echo "    http://$IP:$PORT"
echo "    http://$(hostname).local:$PORT"
echo
echo "See what it's doing:   journalctl -u homenet-watch -f"
echo "Update later:          run this setup again"
