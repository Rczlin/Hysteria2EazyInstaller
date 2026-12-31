#!/usr/bin/env bash
# Run with Bash, OpenSSL and python3-yaml. No network, systemd or root needed.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
HY_DIR=$(mktemp -d)
trap 'rm -rf "$HY_DIR"' EXIT
# shellcheck source=Hy2Installer.sh
source ./Hy2Installer.sh
PANEL_DIR="$HY_DIR/panel"
mkdir "$PANEL_DIR"
fail(){ printf 'FAIL: %s\n' "$*" >&2; exit 1; }

(
    uname(){ echo x86_64; }
    dpkg(){ echo amd64; }
    [[ $(hy_arch) == amd64 ]] || fail 'Debian amd64 not recognized'
    uname(){ echo aarch64; }
    if hy_arch >/dev/null; then fail 'ARM not rejected'; fi
    uname(){ echo x86_64; }
    dpkg(){ echo i386; }
    if hy_arch >/dev/null; then fail '32-bit userland not rejected'; fi
)

realip(){ ip='2001:db8::1'; }
hy_domain=example.org
auth_pwd='@Password+123='
hop_interval=15
check_share(){
    local expected
    expected=$(openssl x509 -in "$CERT_PATH" -outform DER | sha256sum | cut -d' ' -f1)
    generate_client_config
    python3 - "$expected" "$1" "$client_json_output" "$client_yaml_output" "$client_url_output" "$client_official_url_output" "$clash_line_output" <<'PY'
import json, sys, yaml
from urllib.parse import urlsplit, parse_qs, unquote
pin, ports, raw_json, raw_yaml, compat, official, clash = sys.argv[1:]
for config in [json.loads(raw_json), yaml.safe_load(raw_yaml)]:
    assert config['server'] == f'[2001:db8::1]:{ports}'
    assert config['auth'] == '@Password+123='
    assert config['tls']['pinSHA256'] == pin
    assert config['tls']['insecure'] is True
for raw, endpoint in [(compat, ports.split('-')[0]), (official, ports)]:
    uri = urlsplit(raw)
    assert uri.netloc.endswith(f'@[2001:db8::1]:{endpoint}')
    assert unquote(uri.username) == '@Password+123='
    assert parse_qs(uri.query)['pinSHA256'] == [pin]
if '-' in ports:
    assert parse_qs(urlsplit(compat).query)['mport'] == [ports]
proxy, = yaml.safe_load(clash)
assert proxy['server'] == '2001:db8::1' and proxy['fingerprint'] == pin
PY
    if command -v qrencode >/dev/null; then
        [[ $qr_text_output == "$(qrencode -t ANSIUTF8 "$client_url_output")" ]] || fail 'QR contains a different URI'
    fi
}
gen_cert
parse_port_config 443
check_share 443
old_uri=$client_url_output
gen_cert
check_share 443
[[ $old_uri != "$client_url_output" ]] || fail 'stale pin after rotation'
parse_port_config 30000-31000
check_share 30000-31000
printf 'invalid\n' > "$CERT_PATH"
if generate_client_config >/dev/null 2>&1; then fail 'malformed certificate accepted'; fi
[[ -z $client_url_output$client_json_output$client_yaml_output$client_official_url_output$clash_line_output$qr_text_output ]] || fail 'stale client output'

# Legacy config with no final newline must survive adding/removing stats byte-for-byte.
printf 'listen: :443\n# custom\nquic: {}' > "$HY_CONF"
cp "$HY_CONF" "$HY_DIR/original"
openssl rand -hex 32 > "$PANEL_DIR/stats.secret"
stats_config add > "$HY_DIR/with-stats"
mv "$HY_DIR/with-stats" "$HY_CONF"
python3 - "$HY_CONF" "$PANEL_DIR/stats.secret" <<'PY'
import sys, yaml
with open(sys.argv[1]) as source, open(sys.argv[2]) as secret:
    config = yaml.safe_load(source)
    assert config['trafficStats'] == {'listen': '127.0.0.1:19999', 'secret': secret.read().strip()}
    assert config['quic'] == {}
PY
stats_config remove > "$HY_DIR/without-stats"
cmp "$HY_DIR/original" "$HY_DIR/without-stats"
(
    service_active(){ return 0; }
    restart_service(){ return 1; }
    if change_stats remove >/dev/null; then fail 'ignored failed service restart'; fi
    stats_config remove | cmp "$HY_DIR/original" -
)
(
    service_active(){ return 1; }
    restart_service(){ fail 'started a stopped node'; }
    change_stats remove
    cmp "$HY_DIR/original" "$HY_CONF"
)
printf 'trafficStats: {listen: 127.0.0.1:1234}\n' > "$HY_CONF"
if stats_config add >/dev/null 2>&1; then fail 'overrode unmanaged trafficStats'; fi

printf 'example' > "$HY_DIR/bin"
digest=$(sha256sum "$HY_DIR/bin" | cut -d' ' -f1)
verify_sha256 "$HY_DIR/bin" "${digest}  build/hysteria-linux-amd64" hysteria-linux-amd64
for manifest in '' "$digest  other" "${digest:2}  bin" "$(printf '%064d' 0)  bin"; do
    if verify_sha256 "$HY_DIR/bin" "$manifest" bin; then fail 'missing/invalid checksum accepted'; fi
done

# Failed restarts roll back; updating a stopped node does not start it.
(
    HY_BIN="$HY_DIR/core"
    printf '#!/bin/sh\nexit 0\n' > "$HY_BIN"
    chmod +x "$HY_BIN"
    service_active(){ return 0; }
    install_hysteria_binary(){
        printf '#!/bin/sh\nexit 1\n' > "$HY_BIN.new"
        chmod +x "$HY_BIN.new" && mv "$HY_BIN.new" "$HY_BIN"
    }
    restart_service(){ "$HY_BIN"; }
    if update_core >/dev/null; then fail 'failed upgrade reported success'; fi
    "$HY_BIN" || fail 'failed upgrade lost the previous binary'
    service_active(){ return 1; }
    restart_service(){ fail 'updating started a stopped node'; }
    update_core >/dev/null
    if "$HY_BIN"; then fail 'inactive upgrade left the old binary'; fi
)

panel_self_signed 192.0.2.14
openssl verify -trusted "$PANEL_DIR/panel.crt" -verify_ip 192.0.2.14 "$PANEL_DIR/panel.crt"
if panel_self_signed 999.0.0.1 >/dev/null 2>&1; then fail 'invalid panel IP accepted'; fi
if panel_self_signed 192.0.002.14 >/dev/null 2>&1; then fail 'ambiguous IPv4 accepted'; fi
echo 'Installer edge cases passed'
