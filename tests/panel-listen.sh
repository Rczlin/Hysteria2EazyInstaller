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
check_root(){ :; }
check_os(){ :; }
with_config_lock(){ [[ $1 == panel_listen || $1 == panel_tunnel ]] || fail 'unexpected lock target'; "$@"; }
ip(){ echo '2: eth0 inet 10.0.0.2/24 scope global eth0'; }
ss(){
    if [[ $2 == 'sport = :9999' ]]; then echo 'users:(("other",pid=555,fd=3))'
    elif [[ -f $work/port && $2 == "sport = :$(<"$work/port")" ]]; then echo 'users:(("hy2-panel",pid=111,fd=4))'; fi
}
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') [[ -e $work/upgrade ]] ;;
        'is-active --quiet hy2-panel') [[ -e $work/port ]] ;;
        'show -p MainPID --value hy2-panel') echo 111 ;;
        'restart hy2-panel')
            echo restart >> "$work/actions"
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
    [[ $(grep '^HY2_PROTOCOL=' "$PANEL_DIR/panel.env") == "HY2_PROTOCOL=${4:-auto}" ]] || fail 'invalid protocol preference'
    if [[ $3 == 1 ]]; then
        [[ -s $PANEL_DIR/panel.crt && -s $PANEL_DIR/panel.key ]] || fail 'missing HTTPS files'
    fi
}
reject(){ if panel_listen <<< "$1" >/dev/null; then fail 'unexpected listener success'; fi; }
change(){ panel_command listen <<< "$1" >/dev/null; }
reject_tunnel(){
    cp "$PANEL_DIR/panel.env" "$work/prior"
    if main panel tunnel "$@" >/dev/null; then fail 'unexpected tunnel success'; fi
    cmp "$work/prior" "$PANEL_DIR/panel.env" || fail 'modified tunnel settings after failure'
}

printf 'untouched' > "$PANEL_DIR/stats.secret"
panel_choose_listener <<< $'\n\n' >/dev/null
panel_check_listener_port
panel_prepare_listener
verify_env 127.0.0.1:8443 127.0.0.1 0
change $'7443\n1\n'
[[ ! -e $work/port ]] || fail 'started a stopped panel'
verify_env 127.0.0.1:7443 127.0.0.1 0
[[ $(panel_info) == *'ssh -N -L 7443:127.0.0.1:7443'* ]] || fail 'stale SSH instructions'
reject_tunnel
reject_tunnel panel.example.com extra
label=$(printf '%063d' 0)
for name in '' localhost 127.0.0.1 a.123 123.456 a.1-2 'a b.com' example.org. .example.org sub..org \
            'https://panel.example.org' 'example.org:443' 'example.org/path' '*.example.org' 'a_b.example.org' \
            'user@example.com' '-test.org' 'test-.org' '例子.测试' $'example.org\nHY2_TLS=1' \
            "$label"x.org "$label.$label.$label.${label:0:61}a"; do
    reject_tunnel "$name"
done
main panel tunnel "$label.$label.$label.${label:0:60}a" >/dev/null
main panel tunnel off >/dev/null
touch "$work/upgrade"
reject_tunnel panel.example.org
rm "$work/upgrade"
[[ ! -e $work/actions ]] || fail 'restarted on invalid tunnel request'
printf 'EXTRA=preserve\n' >> "$PANEL_DIR/panel.env"
main panel tunnel Dash-1.Example.COM >/dev/null
[[ ! -e $work/actions ]] || fail 'tunnel started a stopped panel'
verify_env 127.0.0.1:7443 127.0.0.1 0
grep -Fxq 'HY2_TUNNEL_HOST=dash-1.example.com' "$PANEL_DIR/panel.env"
grep -Fxq 'EXTRA=preserve' "$PANEL_DIR/panel.env"
[[ $(panel_info) == *'https://dash-1.example.com/'*'CF-Connecting-IP'*'X-Forwarded-Proto'* ]] || fail 'missing tunnel instructions'
printf '7443' > "$work/port"
main panel tunnel dash-1.example.com >/dev/null
[[ ! -e $work/actions ]] || fail 'restarted for unchanged tunnel'
touch "$work/fail"
reject_tunnel other.example.com
[[ $(<"$work/actions") == $'restart\nrestart' ]] || fail 'did not restart with old config'
main panel tunnel other.example.com >/dev/null
[[ $(grep '^HY2_TUNNEL_HOST=' "$PANEL_DIR/panel.env") == HY2_TUNNEL_HOST=other.example.com ]] || fail 'duplicate tunnel entries'
main panel tunnel off >/dev/null
if grep -q '^HY2_TUNNEL_HOST=' "$PANEL_DIR/panel.env"; then fail 'tunnel not disabled'; fi
grep -Fxq 'EXTRA=preserve' "$PANEL_DIR/panel.env"
main panel tunnel panel.example.org >/dev/null
change $'9443\n1\n3'
verify_env 127.0.0.1:9443 127.0.0.1 1 https
[[ $(panel_info) == *'cloudflared 回源 https://127.0.0.1:9443'* ]] || fail 'stale tunnel protocol'
grep -Fxq 'HY2_TUNNEL_HOST=panel.example.org' "$PANEL_DIR/panel.env"
main panel tunnel dash.example.org >/dev/null
verify_env 127.0.0.1:9443 127.0.0.1 1 https
change $'7443\n1\n'
verify_env 127.0.0.1:7443 127.0.0.1 1 https
change $'\n\nHTTP'
verify_env 127.0.0.1:7443 127.0.0.1 0 http
grep -Fxq 'HY2_TUNNEL_HOST=dash.example.org' "$PANEL_DIR/panel.env"
change $'\n\n1'
for value in 1023 65536 19998 19999 9999 01234 9xx9; do reject "$value"$'\n1\n'; done
for value in 3 999.10.2.1 10.0.0.88 localhost example.org; do reject $'9443\n'"$value"$'\n'; done
for value in 0 4 n y https: http://; do reject $'9443\n127.0.0.1\n'"$value"; done
verify_env 127.0.0.1:7443 127.0.0.1 0
change $'\n10.0.0.2\n'
verify_env 10.0.0.2:7443 10.0.0.2 1
if grep -q '^HY2_TUNNEL_HOST=' "$PANEL_DIR/panel.env"; then fail 'tunnel setting on a public socket'; fi
reject_tunnel panel.example.org
pin=$(cert_pin "$PANEL_DIR/panel.crt")
[[ $(panel_info) == *'https://10.0.0.2:7443/'*"$pin"* ]] || fail 'stale TLS instructions'
change $'9443\n\n'
verify_env 10.0.0.2:9443 10.0.0.2 1
[[ $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'reissued self-signed certificate for port change'
change $'\n\n2'
verify_env 10.0.0.2:9443 10.0.0.2 0 http
[[ $(panel_info) == *'http://10.0.0.2:9443/'*'明文'* && $(panel_info) != *'ssh -N'* ]] || fail 'unsafe HTTP instructions'
change $'\n\nauto'
touch "$work/fail"
reject $'8443\n0.0.0.0\n'
verify_env 10.0.0.2:9443 10.0.0.2 1
[[ $(<"$work/port") == 9443 && ! -e $PANEL_HOOK && $(cert_pin "$PANEL_DIR/panel.crt") == "$pin" ]] || fail 'incomplete rollback'
change $'8443\n2\n'
verify_env 0.0.0.0:8443 192.0.2.10 1
grep -Fxq 'HY2_IP_HOSTS=1' "$PANEL_DIR/panel.env"
change $'\n\nhttp'
verify_env 0.0.0.0:8443 192.0.2.10 0 http
grep -Fxq 'HY2_IP_HOSTS=1' "$PANEL_DIR/panel.env"
reject_tunnel panel.example.org
change $'\n\nHTTPS'
verify_env 0.0.0.0:8443 192.0.2.10 1 https
change $'8443\n1\n1'
verify_env 127.0.0.1:8443 127.0.0.1 0
(
    curl(){ return 1; }
    change $'8443\n0.0.0.0\n'
    verify_env 0.0.0.0:8443 10.0.0.2 1
)
# The previous release used managed Certbot lineages. Listener edits must
# preserve existing credentials, renewal scripts and non-listener fields.
printf '%s\n' 'HY2_LISTEN=0.0.0.0:8443' 'HY2_TLS=1' 'HY2_HOST=example.org' 'HY2_ACME_NAME=hy2-panel-123456abcdef' > "$PANEL_DIR/panel.env"
panel_renewal_hook > "$PANEL_HOOK"
cp "$PANEL_HOOK" "$work/hook"
pin=$(cert_pin "$PANEL_DIR/panel.crt")
change $'8444\n\n'
verify_env 0.0.0.0:8444 example.org 1
[[ $(panel_acme_name) == hy2-panel-123456abcdef ]] || fail 'lost ACME name'
change $'\n\nhttp'
verify_env 0.0.0.0:8444 example.org 0 http
[[ $(panel_acme_name) == hy2-panel-123456abcdef ]] || fail 'lost ACME name on HTTP'
change $'8444\n127.0.0.1\nauto'
verify_env 127.0.0.1:8444 example.org 1
main panel tunnel panel.example.org >/dev/null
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

change $'7443\n0.0.0.0\n'
verify_env 0.0.0.0:7443 example.org 1
[[ $(panel_acme_name) == hy2-panel ]] || fail 'legacy hook was not preserved'
printf 'custom' > "$PANEL_HOOK"
panel_cleanup_listener >/dev/null
[[ $(<"$PANEL_HOOK") == custom && $(<"$work/port") == 7443 && $(<"$PANEL_DIR/stats.secret") == untouched ]] || fail 'changed unrelated files'
echo 'Panel listener tests passed'
