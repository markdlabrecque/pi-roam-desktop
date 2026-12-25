#!/bin/sh
# Builds the Pi Roam desktop app and installs it for this user. No root.
#   desktop/install.sh              build and install
#   desktop/install.sh --uninstall  remove what it installed
set -eu

here=$(cd "$(dirname "$0")" && pwd)
bin="$HOME/.local/bin/pi-roam-desktop"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
icon="$data/icons/hicolor/128x128/apps/pi-roam-desktop.png"
entry="$data/applications/pi-roam-desktop.desktop"
app="$HOME/Applications/Pi Roam.app"

die() { echo "$1" >&2; exit 1; }
[ "$(id -u)" != 0 ] || die "Run this as yourself, not as root."
os=$(uname -s)
case "$os" in Linux|Darwin) ;; *) die "Pi Roam's desktop app is built for Linux and macOS." ;; esac

case "${1:-}" in
  --uninstall)
    if [ "$os" = Darwin ]; then rm -rf "$app"; else rm -f "$bin" "$icon" "$entry"; fi
    echo "Pi Roam is uninstalled."
    exit 0 ;;
  "") ;;
  *) die "Usage: desktop/install.sh [--uninstall]" ;;
esac

cargo tauri --version >/dev/null 2>&1 || die "This needs the Tauri CLI: cargo install tauri-cli --version '^2' --locked"
cd "$here/src-tauri"
target="${CARGO_TARGET_DIR:-$here/src-tauri/target}"

if [ "$os" = Darwin ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  cargo tauri build --target universal-apple-darwin --bundles app
  mkdir -p "$HOME/Applications"
  rm -rf "$app"
  cp -R "$target/universal-apple-darwin/release/bundle/macos/Pi Roam.app" "$app"
  echo "Installed $app"
else
  cargo tauri build --no-bundle
  install -Dm755 "$target/release/pi-roam-desktop" "$bin"
  install -Dm644 icons/128x128.png "$icon"
  mkdir -p "$(dirname "$entry")"
  cat >"$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Pi Roam
Comment=Pi Roam on another computer, in its own window
Exec="$bin"
Icon=$icon
Terminal=false
Categories=Development;
StartupWMClass=pi-roam-desktop
EOF
  echo "Installed $bin and $entry"
fi
