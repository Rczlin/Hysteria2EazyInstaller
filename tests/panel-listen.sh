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
certbot(){
    case $1 in
        certonly)
            local lineage="$work/acme/live/$4"
            mkdir "$lineage" || return 1
            openssl req -new -x509 -nodes -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
                -days 5 -subj "/CN=$6" -addext "subjectAltName=DNS:$6" \
                -keyout "$lineage/privkey.pem" -out "$lineage/fullchain.pem" 2>/dev/null ;;
        delete)
            [[ $4 =~ ^hy2-panel(-[0-9a-f]{12})?$ ]] || fail 'deleted unrelated certificate'
            rm "$work/acme/live/$4/privkey.pem" "$work/acme/live/$4/fullchain.pem"
            rmdir "$work/acme/live/$4" ;;
        *) fail 'unexpected certbot action' ;;
    esac
}
verify_env(){
    [[ $(stat -c %a "$PANEL_DIR/panel.env") == 640 ]] || fail 'unsafe permissions'
    grep -Fxq "HY2_LISTEN=$1" "$PANEL_DIR/panel.env" && grep -Fxq "HY2_HOST=$2" "$PANEL_DIR/panel.env" &&
        grep -Fxq "HY2_TLS=$3" "$PANEL_DIR/panel.env" || fail "incorrect configuration for $1"
    if [[ $3 == 0 ]]; then
        [[ ! -e $PANEL_DIR/panel.crt && ! -e $PANEL_DIR/panel.key && ! -e $PANEL_HOOK ]] || fail 'stale HTTPS files'
    else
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
change $'1\n7443\ny'
[[ ! -e $work/port ]] || fail 'started a stopped panel'
verify_env 127.0.0.1:7443 127.0.0.1 0
[[ $(panel_info) == *'ssh -N -L 7443:127.0.0.1:7443'* ]] || fail 'stale SSH instructions'
printf '7443' > "$work/port"
for value in 1023 65536 19998 19999 9999 01234 9xx9; do reject $'1\n'"$value"$'\ny'; done
reject $'2\n9443\n999.10.2.1\n\ny'
reject $'2\n9443\n192.0.2.10\n10.0.0.88\ny'
reject $'3\n9443\nlocalhost\n\ny'
reject $'3\n9443\nexample..org\n\ny'
change $'1\n9443\nn'
verify_env 127.0.0.1:7443 127.0.0.1 0
change $'2\n\n192.0.2.10\n10.0.0.2\ny'
verify_env 10.0.0.2:7443 192.0.2.10 1
pin=$(cert_pin "$PANEL_DIR/panel.crt")
[[ $(panel_info) == *'https://192.0.2.10:7443/'*"$pin"* ]] || fail 'stale TLS instructions'
change $'\n9443\n\n\ny'
verify_env 10.0.0.2:9443 192.0.2.10 1
[[ $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'reissued self-signed certificate for port change'
touch "$work/fail"
reject $'3\n8443\nexample.org\n0.0.0.0\ny'
verify_env 10.0.0.2:9443 192.0.2.10 1
[[ $(<"$work/port") == 9443 && ! -e $PANEL_HOOK && $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'incomplete rollback'
[[ -z $(ls -A "$work/acme/live") ]] || fail 'orphaned certificate'
change $'3\n8443\nexample.org\n0.0.0.0\ny'
verify_env 0.0.0.0:8443 example.org 1
old_name=$(panel_acme_name)
[[ -x $PANEL_HOOK && -s $work/acme/live/$old_name/fullchain.pem ]] || fail 'missing ACME hook or certificate'
sh -n "$PANEL_HOOK"
change $'\n8444\n\n\ny'
[[ $(panel_acme_name) == "$old_name" ]] || fail 'reissued ACME certificate for port change'
touch "$work/fail"
reject $'1\n7443\ny'
verify_env 0.0.0.0:8444 example.org 1
[[ $(panel_acme_name) == "$old_name" ]] || fail 'did not restore hook'
change $'3\n\nnew.example.org\n\ny'
new_name=$(panel_acme_name)
[[ -n $new_name && $new_name != "$old_name" && ! -d $work/acme/live/$old_name ]] || fail 'domain change leaked old certificate'
# The previous version registered a fixed Certbot name and deploy hook.
mv "$work/acme/live/$new_name" "$work/acme/live/hy2-panel"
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
change $'3\n7443\n\n\ny'
[[ $(panel_acme_name) == hy2-panel ]] || fail 'legacy hook migration failed'
change $'1\n8443\ny'
verify_env 127.0.0.1:8443 127.0.0.1 0
[[ ! -d $work/acme/live/hy2-panel ]] || fail 'orphaned certificate after selecting SSH'
printf 'custom' > "$PANEL_HOOK"
reject $'1\n9443\ny'
panel_cleanup_listener >/dev/null
[[ $(<"$PANEL_HOOK") == custom && $(<"$PANEL_DIR/stats.secret") == untouched ]] || fail 'changed unrelated files'
echo 'Panel listener tests passed'
