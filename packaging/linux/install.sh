#!/usr/bin/env bash
# Install OpusMail for the current Linux user.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_SRC="${OPUSMAIL_BIN:-$ROOT/target/release/opusmail}"
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor/scalable/apps"

if [[ ! -x "$BIN_SRC" ]]; then
  echo "Binary not found: $BIN_SRC" >&2
  echo "Build first: cargo build --release -p opusmail-app" >&2
  exit 1
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m 755 "$BIN_SRC" "$BIN_DIR/opusmail"

cat > "$APP_DIR/opusmail.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=OpusMail
Comment=Fast local-first desktop mail client
Exec=$BIN_DIR/opusmail
Terminal=false
Categories=Network;Email;
EOF

echo "Installed OpusMail to $BIN_DIR/opusmail"
echo "Desktop entry: $APP_DIR/opusmail.desktop"
echo "Run: opusmail"
