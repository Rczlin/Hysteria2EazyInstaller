#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
sha256sum --check --strict Hy2Installer.sh.sha256 hy2-panel-linux-amd64.sha256
export HY2_PANEL_BIN="$PWD/hy2-panel-linux-amd64"
exec bash ./Hy2Installer.sh "$@"
