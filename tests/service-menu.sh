#!/usr/bin/env bash
# Exercise the real dispatch table and mock only host system operations.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# shellcheck source=Hy2Installer.sh
source ./Hy2Installer.sh
PANEL_BIN="$work/panel"
PANEL_DIR="$work/config"
PANEL_UNIT="$work/web.service"
HELPER_UNIT="$work/helper.service"
HY_BIN="$work/core"
HY_DIR="$work/node"
HY_UNIT="$work/node.service"
HY_CONF="$work/node.yaml"
HY2_CMD="$work/hy2"
fail(){ echo "FAIL: $*" >&2; exit 1; }
check_root(){ :; }
check_os(){ :; }
with_config_lock(){ "$@"; }
panel_install(){ echo install >> "$work/ops"; }
panel_listen(){ echo listen >> "$work/ops"; }
journalctl(){ echo "$*" >> "$work/ops"; }
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') [[ -e $work/upgrade ]] ;;
        'is-active --quiet hy2-panel'|'is-active --quiet hy2-helper') [[ ! -e $work/stopped ]] ;;
        'is-failed --quiet hy2-panel'|'is-failed --quiet hy2-helper') return 1 ;;
        'is-enabled --quiet hy2-panel'|'is-enabled --quiet hy2-helper') [[ ! -e $work/disabled ]] ;;
        'is-active --quiet hysteria-server') return 0 ;;
        'stop hy2-panel hy2-helper') touch "$work/stopped"; echo stop >> "$work/ops" ;;
        'enable hy2-helper hy2-panel') rm -f "$work/disabled"; echo enable >> "$work/ops" ;;
        'disable hy2-helper hy2-panel') touch "$work/disabled"; echo disable >> "$work/ops" ;;
        'status hy2-panel hy2-helper --no-pager') echo status >> "$work/ops" ;;
        *) fail "unexpected systemctl $*" ;;
    esac
}
new=$(main <<< 0)
[[ $new == *'安装 Web 面板'* && $new == *'节点安装在 Web 面板中完成'* ]] || fail 'no installation entry'
[[ $new != *'面板访问方式'* && $new != *'停止面板'* && $new != *'卸载节点'* ]] || fail 'irrelevant startup prompts'
main <<< $'9\n3\n0' >/dev/null
[[ ! -e $work/ops ]] || fail 'startup changed services'
main <<< 1 >/dev/null
[[ $(<"$work/ops") == install ]] || fail 'wrong install action'
mkdir "$PANEL_DIR"
printf 'HY2_LISTEN=127.0.0.1:8443\nHY2_HOST=127.0.0.1\nHY2_TLS=0\n' > "$PANEL_DIR/panel.env"
cp /bin/true "$PANEL_BIN"
ready=$(main <<< 0)
[[ $ready == "$(main panel <<< 0)" && $ready == *'127.0.0.1:8443'* && $ready != *'停止节点'* ]] || fail 'menu mismatch'
cp /bin/true "$HY_BIN"
touch "$HY_CONF"
main <<< 11 >/dev/null
main <<< 5 >/dev/null
main <<< 10 >/dev/null
main <<< 12 >/dev/null
main <<< 12 >/dev/null
touch "$work/upgrade"
if main panel stop >/dev/null; then fail 'stopped during upgrade'; fi
rm "$work/upgrade"
main <<< 3 >/dev/null
stopped=$(main <<< 0)
[[ $stopped == *'Web 面板    已停止'* && $stopped == *'HY2 节点    运行中'* ]] || fail 'wrong status'
[[ $(<"$work/ops") == $'install\nlisten\n-u hy2-panel -u hy2-helper -n 80 --no-pager\nstatus\ndisable\nenable\nstop' ]] || fail 'incorrect service targets'
echo 'Unified service menu passed'
