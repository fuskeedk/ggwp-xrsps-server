#!/usr/bin/env bash
# Build OpusMail release binaries and the Windows NSIS installer.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

mkdir -p dist packaging/windows

echo "==> Linux release"
cargo build --release -p opusmail-app
cp -f target/release/opusmail dist/opusmail-linux-x86_64

echo "==> Windows release (x86_64-pc-windows-gnu)"
rustup target add x86_64-pc-windows-gnu >/dev/null
cargo build --release -p opusmail-app --target x86_64-pc-windows-gnu
cp -f target/x86_64-pc-windows-gnu/release/opusmail.exe dist/opusmail.exe
cp -f dist/opusmail.exe packaging/windows/opusmail.exe

if command -v makensis >/dev/null 2>&1; then
  echo "==> NSIS installer"
  (
    cd packaging/windows
    makensis opusmail.nsi
  )
  cp -f packaging/windows/OpusMail-Setup-0.1.0.exe dist/
  echo "Created dist/OpusMail-Setup-0.1.0.exe"
else
  echo "makensis not found — skipped Windows installer (install nsis to enable)" >&2
fi

echo "==> Done"
ls -lh dist/
