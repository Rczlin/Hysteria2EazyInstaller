#!/usr/bin/env bash
# Isolated listener tests. No privileges, external requests or live unit changes.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
HY_DIR="$work/node"
# shellcheck source=Hy2Installer.sh
source ./Hy2Installer.sh
PANEL_BIN=/bin/true
PANEL_DIR="$work/panel"
PANEL_HOOK="$work/acme/renewal-hooks/deploy/hy2-panel"
mkdir -p "$PANEL_DIR" "$(dirname "$PANEL_HOOK")" "$work/acme/live"
fail(){ echo "FAIL: $1" >&2; exit 1; }
ensure_packages(){ :; }
chown(){ :; }
sleep(){ :; }
with_config_lock(){ [[ $1 == panel_listen ]] || fail 'unexpected lock target'; "$@"; }
ip(){ echo '2: eth0 inet 10.0.0.2/24 scope global eth0'; }
ss(){
    if [[ $2 == 'sport = :9999' ]]; then echo 'users:(("other",pid=555,fd=3))'
    elif [[ -f $work/port && $2 == "sport = :$(<"$work/port")" ]]; then echo 'users:(("hy2-panel",pid=111,fd=4))'; fi
}
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') return 1 ;;
        'is-active --quiet hy2-panel') [[ -e $work/port ]] ;;
        'show -p MainPID --value hy2-panel') echo 111 ;;
        'restart hy2-panel')
            if [[ -e $work/fail ]]; then rm "$work/fail"; return 1; fi
            sed -n 's/^HY2_LISTEN=.*://p' "$PANEL_DIR/panel.env" > "$work/port" ;;
        'enable --now certbot.timer') : ;;
        *) fail "unexpected service action $*" ;;
    esac
}
certbot(){ fail 'changing bind address must not issue or delete certificates'; }
curl(){ [[ ${!#} == https://api.ipify.org ]] || fail 'unexpected external lookup'; echo 192.0.2.10; }
verify_env(){
    [[ $(stat -c %a "$PANEL_DIR/panel.env") == 640 ]] || fail 'unsafe permissions'
    grep -Fxq "HY2_LISTEN=$1" "$PANEL_DIR/panel.env" && grep -Fxq "HY2_HOST=$2" "$PANEL_DIR/panel.env" &&
        grep -Fxq "HY2_TLS=$3" "$PANEL_DIR/panel.env" || fail "incorrect configuration for $1"
    if [[ $3 == 1 ]]; then
        [[ -s $PANEL_DIR/panel.crt && -s $PANEL_DIR/panel.key ]] || fail 'missing HTTPS files'
    fi
}
reject(){ if panel_listen <<< "$1" >/dev/null; then fail 'unexpected listener success'; fi; }
change(){ panel_command listen <<< "$1" >/dev/null; }

printf 'untouched' > "$PANEL_DIR/stats.secret"
panel_choose_listener <<< $'\n' >/dev/null
panel_check_listener_port
panel_prepare_listener
verify_env 127.0.0.1:8443 127.0.0.1 0
change $'7443\n1\ny'
[[ ! -e $work/port ]] || fail 'started a stopped panel'
verify_env 127.0.0.1:7443 127.0.0.1 0
[[ $(panel_info) == *'ssh -N -L 7443:127.0.0.1:7443'* ]] || fail 'stale SSH instructions'
printf '7443' > "$work/port"
for value in 1023 65536 19998 19999 9999 01234 9xx9; do reject "$value"$'\n1\ny'; done
for value in 3 999.10.2.1 10.0.0.88 localhost example.org; do reject $'9443\n'"$value"$'\ny'; done
change $'9443\n127.0.0.1\nn'
verify_env 127.0.0.1:7443 127.0.0.1 0
change $'\n10.0.0.2\ny'
verify_env 10.0.0.2:7443 10.0.0.2 1
pin=$(cert_pin "$PANEL_DIR/panel.crt")
[[ $(panel_info) == *'https://10.0.0.2:7443/'*"$pin"* ]] || fail 'stale TLS instructions'
change $'9443\n\ny'
verify_env 10.0.0.2:9443 10.0.0.2 1
[[ $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'reissued self-signed certificate for port change'
touch "$work/fail"
reject $'8443\n0.0.0.0\ny'
verify_env 10.0.0.2:9443 10.0.0.2 1
[[ $(<"$work/port") == 9443 && ! -e $PANEL_HOOK && $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'incomplete rollback'
change $'8443\n2\ny'
verify_env 0.0.0.0:8443 192.0.2.10 1
grep -Fxq 'HY2_IP_HOSTS=1' "$PANEL_DIR/panel.env"
change $'8443\n1\ny'
verify_env 127.0.0.1:8443 127.0.0.1 0
(
    curl(){ return 1; }
    change $'8443\n0.0.0.0\ny'
    verify_env 0.0.0.0:8443 10.0.0.2 1
)
# The previous release used managed Certbot lineages. Listener edits must
# preserve existing credentials, renewal scripts and non-listener fields.
printf '%s\n' 'HY2_LISTEN=0.0.0.0:8443' 'HY2_TLS=1' 'HY2_HOST=example.org' 'HY2_ACME_NAME=hy2-panel-123456abcdef' > "$PANEL_DIR/panel.env"
panel_renewal_hook > "$PANEL_HOOK"
cp "$PANEL_HOOK" "$work/hook"
pin=$(cert_pin "$PANEL_DIR/panel.crt")
change $'8444\n\ny'
verify_env 0.0.0.0:8444 example.org 1
[[ $(panel_acme_name) == hy2-panel-123456abcdef ]] || fail 'lost ACME name'
change $'8444\n127.0.0.1\ny'
verify_env 127.0.0.1:8444 example.org 1
cmp "$PANEL_HOOK" "$work/hook"
[[ $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'replaced existing domain certificate'
sed -i '/^HY2_ACME_NAME=/d' "$PANEL_DIR/panel.env"
cat > "$PANEL_HOOK" <<'LEGACY'
#!/bin/sh
set -eu
[ "$RENEWED_LINEAGE" = /etc/letsencrypt/live/hy2-panel ] || exit 0
cd /etc/hy2-panel
install -m 640 -g hy2-panel "$RENEWED_LINEAGE/fullchain.pem" panel.crt.new
install -m 640 -g hy2-panel "$RENEWED_LINEAGE/privkey.pem" panel.key.new
mv -f panel.crt.new panel.crt
mv -f panel.key.new panel.key
systemctl try-restart hy2-panel.service
LEGACY

change $'7443\n0.0.0.0\ny'
verify_env 0.0.0.0:7443 example.org 1
[[ $(panel_acme_name) == hy2-panel ]] || fail 'legacy hook was not preserved'
printf 'custom' > "$PANEL_HOOK"
panel_cleanup_listener >/dev/null
[[ $(<"$PANEL_HOOK") == custom && $(<"$work/port") == 7443 && $(<"$PANEL_DIR/stats.secret") == untouched ]] || fail 'changed unrelated files'
echo 'Panel listener tests passed'
