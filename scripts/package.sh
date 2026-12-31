#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

binary=hy2-panel-linux-amd64
archive=hy2-debian-amd64.tar.gz
mkdir -p release
install -m 755 panel/target/x86_64-unknown-linux-musl/release/hy2-panel "release/$binary"
install -m 755 Hy2Installer.sh scripts/install.sh release/
cd release
"./$binary" version
sha256sum "$binary" > "$binary.sha256"
sha256sum Hy2Installer.sh > Hy2Installer.sh.sha256
tar -czf "$archive" install.sh Hy2Installer.sh Hy2Installer.sh.sha256 "$binary" "$binary.sha256"
sha256sum "$archive" > "$archive.sha256"

extracted=$(mktemp -d)
trap 'rm -rf -- "$extracted"' EXIT
tar -xzf "$archive" -C "$extracted"
cd "$extracted"
sha256sum --check --strict Hy2Installer.sh.sha256 "$binary.sha256"
"./$binary" version
