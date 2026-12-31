#!/usr/bin/env bash
# Exercises the installer transition without systemd, network or root access.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
HY_DIR="$work/node"
# shellcheck source=Hy2Installer.sh
source ./Hy2Installer.sh
PANEL_DIR="$work/panel"
PANEL_DATA="$work/data"
PANEL_BIN="$work/hy2-panel"
AUTH_SOCKET="$work/hy2-auth.socket"
AUTH_UNIT="$work/hy2-auth.service"
AUTH_DROPIN="$work/50-hy2-auth.conf"
mkdir "$HY_DIR" "$PANEL_DIR" "$PANEL_DATA"
printf '#!/bin/sh\nexit 1\n' > "$PANEL_BIN"
chmod 700 "$PANEL_BIN"
printf 'HY2_LISTEN=127.0.0.1:8443\n' > "$PANEL_DIR/panel.env"
openssl rand -hex 32 > "$PANEL_DIR/stats.secret"

fail(){ printf 'FAIL: %s\n' "$*" >&2; exit 1; }
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') return 1 ;;
        'stop hy2-panel hy2-helper') : ;;
        *) fail 'unexpected systemd call' ;;
    esac
}
runuser(){ fail 'unexpected account change'; }
curl(){ fail 'unexpected network request'; }
fix_permissions(){ :; }
realip(){ ip=192.0.2.1; }
fixture_active=yes
service_active(){ [[ $fixture_active == yes ]]; }
restart_service(){
    echo restart >> "$work/restarts"
    if [[ -e $work/fail-next ]]; then
        rm "$work/fail-next"
        return 1
    fi
}
panel_auth_install(){
    [[ $auth_pwd == "$original_pwd" ]] || fail 'legacy password missing at import'
    openssl rand -hex 32 > "$PANEL_DIR/auth.secret"
    openssl rand 32 > "$PANEL_DIR/devices.key"
    printf 'fixture\n' > "$PANEL_DATA/devices.bin"
}
panel_auth_cleanup(){
    rm -f "$PANEL_DIR/auth.secret" "$PANEL_DIR/devices.key" \
        "$PANEL_DATA/devices.bin" "$PANEL_DIR/auth.enabled"
}

original_pwd='@Old.Node+123='
auth_pwd=$original_pwd
hy_domain=example.org
hop_interval=15
parse_port_config 30000-31000
gen_cert
generate_config
# The old state file predates the managed authentication flag.
sed -i '/^auth_managed=/d' "$HY_ENV"
cp "$HY_ENV" "$work/old.env"
cp "$HY_CONF" "$work/old.yaml"

check_managed(){
    auth_managed=no
    auth_pwd='stale'
    load_state
    [[ $auth_managed == yes && -z $auth_pwd ]] || fail 'managed state was not saved'
    [[ -f $PANEL_DIR/auth.enabled && -s $PANEL_DATA/devices.bin ]] || fail 'missing managed credentials'
    if grep -Fq "$original_pwd" "$HY_CONF" "$HY_ENV"; then fail 'old password in server files'; fi
    python3 - "$HY_CONF" "$work/old.yaml" "$PANEL_DIR/auth.secret" <<'PY'
import sys, yaml
from pathlib import Path
from urllib.parse import urlsplit
current, old, secret = (Path(path).read_text() for path in sys.argv[1:])
config = yaml.safe_load(current)
original = yaml.safe_load(old)
auth = config['auth']
assert auth['type'] == 'http' and 'password' not in auth
endpoint = urlsplit(auth['http']['url'])
assert endpoint.scheme == 'http' and endpoint.netloc == '127.0.0.1:19998'
assert endpoint.path == '/auth/' + secret.strip()
for name in ['listen', 'tls', 'trafficStats', 'masquerade', 'quic']:
    assert config[name] == original[name], name
PY
}

check_standalone(){
    auth_managed=yes
    auth_pwd=''
    load_state
    [[ $auth_managed != yes && $auth_pwd != "$original_pwd" ]] || fail 'restored a revoked password'
    is_valid_password "$auth_pwd" || fail 'invalid standalone password'
    grep -Fqx "  password: \"$auth_pwd\"" "$HY_CONF" || fail 'standalone password and state differ'
    if grep -Fq 'type: http' "$HY_CONF"; then fail 'standalone node still requires the panel'; fi
    [[ ! -e $PANEL_DIR/auth.enabled && ! -e $PANEL_DATA/devices.bin ]] || fail 'device credentials retained'
}

printf '# local customization\n' >> "$HY_CONF"
cp "$HY_CONF" "$work/custom.yaml"
if panel_auth_enable >/dev/null 2>&1; then fail 'replaced custom YAML'; else [[ $? == 18 ]]; fi
cmp "$work/custom.yaml" "$HY_CONF"
cmp "$work/old.env" "$HY_ENV"
[[ ! -e $work/restarts && ! -e $PANEL_DATA/devices.bin ]] || fail 'custom node was changed'
cp "$work/old.yaml" "$HY_CONF"

# Do not replace an existing credential store, even with standalone YAML.
printf 'preexisting' > "$PANEL_DATA/devices.bin"
if panel_auth_enable >/dev/null 2>&1; then fail 'overwrote a credential store'; fi
[[ $(<"$PANEL_DATA/devices.bin") == preexisting ]] || fail 'lost a credential store'
rm "$PANEL_DATA/devices.bin"

# Setup failures happen before a running node has been touched.
(
    panel_auth_install(){ touch "$PANEL_DIR/auth.secret"; return 1; }
    if panel_auth_enable >/dev/null 2>&1; then fail 'ignored setup failure'; else [[ $? == 21 ]]; fi
    [[ ! -e $work/restarts && ! -e $PANEL_DIR/auth.secret ]] || fail 'failed setup disturbed the node'
    cmp "$work/old.yaml" "$HY_CONF"
    cmp "$work/old.env" "$HY_ENV"
)

touch "$work/fail-next"
if panel_auth_enable >/dev/null 2>&1; then fail 'ignored failed restart'; else [[ $? == 21 ]]; fi
cmp "$work/old.yaml" "$HY_CONF"
cmp "$work/old.env" "$HY_ENV"
[[ -s $work/restarts && ! -e $PANEL_DIR/auth.enabled && ! -e $PANEL_DATA/devices.bin ]] || fail 'migration rollback failed'
rm "$work/restarts"

panel_auth_enable >/dev/null
check_managed
[[ -s $work/restarts ]] || fail 'active node was not restarted'
(
    # A missing state file must not allow a pre-migration backup to restore
    # a revoked shared password. Exercise the real bridge with local paths.
    cp -a "$HY_DIR" "$work/restore-node"
    HY_DIR="$work/restore-node"
    HY_CONF="$HY_DIR/config.yaml"
    HY_ENV="$HY_DIR/hy2.env"
    mkdir "$HY_DIR/.panel-backup"
    cp "$work/old.env" "$HY_DIR/.panel-backup/hy2.env"
    cp "$work/old.yaml" "$HY_DIR/.panel-backup/config.yaml"
    cp "$CERT_PATH" "$KEY_PATH" "$HY_DIR/.panel-backup/"
    rm "$HY_ENV"
    sed -e 's|^source /usr/bin/hy2 .*|:|' -e 's|/run/hy2-config.lock|"$work/test.lock"|' panel/src/control.sh > "$work/bridge.sh"
    if (source "$work/bridge.sh" restore); then fail 'restored a legacy backup after losing state'; else [[ $? == 23 ]]; fi
    cmp "$HY_CONF" "$work/node/config.yaml"
    [[ ! -e $HY_ENV ]] || fail 'unexpected state change'
)
(
    auth_pwd=$original_pwd
    stats=$(<"$PANEL_DIR/stats.secret")
    callback=$(<"$PANEL_DIR/auth.secret")
    old_callback=$(openssl rand -hex 32)
    report=$(redact_diagnostics <<< "$auth_pwd $stats $callback /auth/$old_callback")
    [[ $report == '****** ****** ****** /auth/******' ]] || fail 'diagnostic leaked a secret'
)
(
    HY2_PANEL_BIN=$PANEL_BIN
    runuser(){ if [[ $5 == installer ]]; then echo 'install_node() ('; else [[ $5 == version ]]; fi; }
    if panel_stage update "$work/staged" >/dev/null; then fail 'accepted an upgrade without check-auth'; fi
    runuser(){ if [[ $5 == installer ]]; then echo 'install_node() ('; else [[ $5 == version || $5 == check-auth ]]; fi; }
    panel_stage update "$work/staged" >/dev/null
    cmp "$PANEL_BIN" "$work/staged"
)
(
    panel_device_password(){ [[ $1 == export-default ]] && printf '%s' "$original_pwd"; }
    generate_client_config >/dev/null
    [[ $client_yaml_output == *"$original_pwd"* && -n $client_url_output ]] || fail 'default share missing'
    panel_device_password(){ return 1; }
    if generate_client_config >/dev/null 2>&1; then fail 'reused disabled default password'; fi
    [[ -z $client_yaml_output$client_json_output$client_url_output$client_official_url_output$clash_line_output$qr_text_output ]] || fail 'stale share'
)
changebandwidth <<< 1 >/dev/null
grep -Fqx '  up: 100 mbps' "$HY_CONF" || fail 'CLI change not applied'
check_managed
cp "$HY_CONF" "$work/managed.yaml"
cp "$HY_ENV" "$work/managed.env"
(
    # A stale caller must never switch auth back to a local password.
    auth_managed=no
    auth_pwd=$original_pwd
    if generate_config >/dev/null 2>&1; then fail 'overrode managed authentication'; fi
)
inst_pwd(){ fail 'CLI should defer to panel credentials'; }
if changepasswd >/dev/null; then fail 'CLI replaced managed password'; fi
cmp "$work/managed.yaml" "$HY_CONF"
cmp "$work/managed.env" "$HY_ENV"

mv "$PANEL_DIR/auth.secret" "$work/saved-secret"
if generate_config >/dev/null 2>&1; then fail 'missing secret allowed config replacement'; fi
cmp "$work/managed.yaml" "$HY_CONF"
mv "$work/saved-secret" "$PANEL_DIR/auth.secret"
touch "$work/fail-next"
if panel_auth_standalone >/dev/null 2>&1; then fail 'ignored failed fallback restart'; else [[ $? == 21 ]]; fi
cmp "$work/managed.yaml" "$HY_CONF"
cmp "$work/managed.env" "$HY_ENV"
check_managed
panel_auth_standalone >/dev/null
check_standalone

cp "$work/old.env" "$HY_ENV"
cp "$work/old.yaml" "$HY_CONF"
rm "$work/restarts"
fixture_active=no
panel_auth_enable >/dev/null
check_managed
# Even if the marker was lost, uninstall must not strand an HTTP-auth node.
rm "$PANEL_DIR/auth.enabled"
change_stats(){
    [[ $1 == remove ]] || fail 'unexpected statistics change'
    check_standalone
    stats_config remove > "$work/without-stats"
    mv "$work/without-stats" "$HY_CONF"
}
panel_cleanup(){ touch "$work/removed"; }
mv "$PANEL_DIR/auth.secret" "$work/saved-secret"
if panel_remove >/dev/null 2>&1; then fail 'removed panel before standalone recovery'; fi
[[ ! -e $work/removed && -s $PANEL_DATA/devices.bin ]] || fail 'lost credentials during failed recovery'
mv "$work/saved-secret" "$PANEL_DIR/auth.secret"
panel_remove >/dev/null
check_standalone
[[ -f $work/removed ]] || fail 'panel cleanup was skipped'
if grep -q '^trafficStats:' "$HY_CONF"; then fail 'stats not removed'; fi
[[ ! -e $work/restarts ]] || fail 'started a stopped node'
echo 'Managed authentication transitions passed'
