#!/usr/bin/env bash
# Run the panel bootstrap and the seven-line WebUI install operation without
# systemd, user accounts, network access, firewall or changes to host paths.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
# Isolate even the vendor-unit probes and the configuration lock.
sed -e 's|/{run,lib,usr/lib,usr/local/lib}/systemd/system/|"$work/vendor/"|g' \
    -e 's|/run/hy2-config.lock|"$work/lock"|g' Hy2Installer.sh > "$root/installer"
# shellcheck source=Hy2Installer.sh
source "$root/installer"
fixture(){
    work="$root/$1"
    mkdir "$work"
    HY_DIR="$work/node"
    HY_CONF="$HY_DIR/config.yaml"
    HY_ENV="$HY_DIR/hy2.env"
    CERT_PATH="$HY_DIR/cert.crt"
    KEY_PATH="$HY_DIR/private.key"
    HY_BIN="$work/hysteria"
    HY_HOME="$work/home"
    HY_UNIT="$work/hysteria-server.service"
    HY_SYSCTL="$work/hysteria.conf"
    HY2_CMD="$work/hy2"
    PANEL_BIN="$work/hy2-panel"
    PANEL_UNIT="$work/hy2-panel.service"
    HELPER_UNIT="$work/hy2-helper.service"
    PANEL_DIR="$work/panel"
    PANEL_DATA="$work/data"
    PANEL_HOOK="$work/hook"
    AUTH_UNIT="$work/hy2-auth.service"
    AUTH_SOCKET="$work/hy2-auth.socket"
    AUTH_DROPIN="$HY_UNIT.d/50-hy2-auth.conf"
    echo 'existing tuning' > "$HY_SYSCTL"
    main <<< $'1\n\n\n' > "$work/welcome"
    cp "$PANEL_DIR/stats.secret" "$work/stats"
}
fail(){ echo "FAIL: $*" >&2; exit 1; }
check_root(){ :; }
check_os(){ :; }
ensure_packages(){ :; }
chown(){ :; }
sleep(){ :; }
journalctl(){ :; }
panel_healthy(){ [[ -e $work/panel-running ]]; }
panel_stage(){ cp /bin/true "$2"; }
panel_password(){ [[ $1 == generate ]] || fail 'unexpected password prompt'; initial_password='fixture'; printf 'unchanged' > "$PANEL_DATA/password"; }
install(){
    [[ ${!#} == "$work/"* ]] || fail 'unsafe install path'
    mkdir -p "${!#}"
}
id(){ [[ -e $work/account-$1 ]]; }
getent(){ return 1; }
useradd(){ touch "$work/account-${!#}"; }
userdel(){ rm "$work/account-$1"; }
runuser(){
    [[ $1 == -u && $2 == hy2-panel && $3 == -- && $4 == "$PANEL_BIN" && $# == 5 ]] || fail 'unexpected account change'
    case $5 in
        init-devices) cat > "$work/credential"; echo fixture > "$PANEL_DATA/devices.bin" ;;
        check-auth) [[ -s $PANEL_DATA/devices.bin && $fault != auth ]] ;;
        *) fail "unexpected panel command $5" ;;
    esac
}
systemctl(){
    case "$*" in
        'enable --now hy2-helper hy2-panel') touch "$work/panel-running" ;;
        'is-active --quiet hy2-helper'|'is-active --quiet hy2-panel'|'is-enabled --quiet hy2-helper'|'is-enabled --quiet hy2-panel') [[ -e $work/panel-running ]] ;;
        'is-active --quiet hy2-panel-upgrade') return 1 ;;
        'daemon-reload'|'stop hy2-auth.service') : ;;
        'enable --now hy2-auth.socket') touch "$work/socket" ;;
        'disable --now hy2-auth.socket') rm -f "$work/socket" ;;
        'is-active --quiet hy2-auth.socket') [[ -f $work/socket ]] ;;
        "enable $HY_SERVICE") touch "$work/enabled" ;;
        "restart $HY_SERVICE") [[ $fault != start ]] && touch "$work/active" ;;
        "is-active --quiet $HY_SERVICE") [[ -f $work/active ]] ;;
        "disable --now $HY_SERVICE") rm -f "$work/enabled" "$work/active" ;;
        *) fail "unexpected systemctl $*" ;;
    esac
}
ss(){
    if [[ $fault == tcp && $* == *19998* ]]; then echo busy; fi
    if [[ $fault == udp && $1 == -Hulpn ]]; then echo 'UNCONN 0 0 0.0.0.0:443 0.0.0.0:*'; fi
}
sysctl(){ fail 'must preserve existing sysctl'; }
ufw(){
    case $1 in
        status) echo 'Status: active' ;;
        allow) if [[ -e $work/rule ]]; then echo 'Skipping adding existing rule'; else echo "$2" > "$work/rule"; fi ;;
        delete) [[ $3 == "$(<"$work/rule")" ]] && rm "$work/rule" ;;
        *) fail "unexpected ufw $*" ;;
    esac
}
hy_arch(){ echo amd64; }
get_hysteria_latest_version(){ echo v2.14.1; }
# Real verification and staging use a local benign executable as the download.
curl(){
    touch "$work/download"
    case ${!#} in
        */hashes.txt)
            [[ $fault != download ]] || return 1
            printf '%s  hysteria-linux-amd64\n' "$checksum" ;;
        */hysteria-linux-amd64)
            while [[ $1 != -o ]]; do shift; done
            [[ $2 == "$work/"* ]] || fail 'unsafe download path'
            cp /bin/true "$2"
            if [[ $fault == checksum ]]; then echo corrupt >> "$2"; fi ;;
        *) fail 'unrecognized download' ;;
    esac
}
checksum=$(sha256sum /bin/true | cut -d' ' -f1)
fault=none
fixture generated
[[ -e $work/panel-running && -f $PANEL_DIR/node.pending && -x $HY2_CMD ]] || fail 'did not install panel first'
[[ ! -e $HY_BIN && ! -e $HY_DIR && ! -e $work/download ]] || fail 'installed a node before login'
[[ $(main <<< 0) == *'重启面板'* ]] || fail 'lost panel management menu'
grep -q '127.0.0.1:8443' "$work/welcome" || fail 'missing login address'
request(){ printf '%s\n' "${1:-443}" 25 www.bing.com '' 0 "${2:-}" false; }
reject(){
    local rc=0
    fault=$1
    install_node < <(request 443 "${3:-}") > "$work/result" 2>&1 || rc=$?
    [[ $rc == "$2" ]] || fail "$fault returned $rc, expected $2"
    fault=none
}
clean(){
    local path
    for path in "$HY_BIN" "$HY_DIR" "$HY_HOME" "$HY_UNIT" "$HY_UNIT.d" "$AUTH_SOCKET" "$AUTH_UNIT" \
        "$PANEL_DIR"/{devices.key,auth.secret,auth.enabled} "$PANEL_DATA/devices.bin" \
        "$work"/{enabled,active,socket,account-hysteria}; do
        [[ ! -e $path && ! -L $path ]] || fail "incomplete rollback: $path"
    done
    if compgen -G "$HY_BIN.install.*" >/dev/null; then fail 'staging left behind'; fi
    [[ -e $PANEL_DIR/node.pending && -e $work/panel-running && $(<"$PANEL_DATA/password") == unchanged ]] || fail 'panel changed'
    cmp "$PANEL_DIR/stats.secret" "$work/stats"
}
clean
mkdir "$HY_DIR"
echo old > "$HY_CONF"
reject existing 24
[[ $(<"$HY_CONF") == old ]] || fail 'replaced existing config'
rm "$HY_CONF"
reject partial 24
rmdir "$HY_DIR"
ln -s "$work/missing" "$HY_BIN"
reject symlink 24
[[ -L $HY_BIN ]] || fail 'removed preexisting symlink'
rm "$HY_BIN"
reject tcp 26
reject udp 12
reject invalid 25 'short'
[[ ! -e $work/download ]] || fail 'downloaded before preflight'
for fault_case in download checksum auth start; do
    case $fault_case in auth) code=26 ;; start) code=25 ;; *) code=16 ;; esac
    reject "$fault_case" "$code"
    clean
    [[ ! -e $work/rule ]] || fail 'firewall rule left behind'
done
echo '443/udp' > "$work/rule"
reject start 25
clean
[[ -s $work/rule ]] || fail 'deleted existing firewall rule'
rm "$work/rule"

for password in '' 'Custom+Node.123'; do
    if [[ -n $password ]]; then fixture custom; clean; fi
    install_node < <(request '30000-31000' "$password") > "$work/result"
    [[ -e $work/active && -e $work/enabled && -e $PANEL_DIR/auth.enabled && ! -e $PANEL_DIR/node.pending ]] || fail 'node not activated'
    actual=$(<"$work/credential")
    if [[ -z $password ]]; then [[ $actual =~ ^[0-9a-f]{32}$ ]]; else [[ $actual == "$password" ]]; fi
    if grep -Fq "$actual" "$HY_CONF" "$HY_ENV" "$work/result"; then fail 'leaked node password'; fi
    grep -Fxq 'auth_managed=yes' "$HY_ENV"
    grep -Fxq 'listen: :30000-31000' "$HY_CONF"
    grep -Fq '127.0.0.1:19998/auth/' "$HY_CONF"
    grep -Fq '127.0.0.1:19999' "$HY_CONF"
    [[ $(<"$HY_SYSCTL") == 'existing tuning' && $(<"$work/rule") == '30000:31000/udp' ]] || fail 'host setup mismatch'
    cp "$HY_CONF" "$work/original"
    reject duplicate 24
    cmp "$HY_CONF" "$work/original"
done
echo 'Panel-first node installation tests passed'
