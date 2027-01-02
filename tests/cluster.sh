#!/usr/bin/env bash
# Exercise enrollment and recovery with isolated systemd, accounts and panel RPC.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
sed 's|/run/hy2-config.lock|"$work/lock"|g' Hy2Installer.sh > "$root/installer"
# shellcheck source=Hy2Installer.sh
source "$root/installer"
export root work
fail(){ echo "FAIL: $*" >&2; exit 1; }
fixture(){
    work=$root/$1
    mkdir "$work"
    PANEL_DIR=$work/panel
    PANEL_DATA=$work/data
    PANEL_BIN=$work/hy2-panel
    PANEL_UNIT=$work/panel.service
    HELPER_UNIT=$work/helper.service
    PANEL_HOOK=$work/hook
    HY2_CMD=$work/hy2
    HY_DIR=$work/node
    HY_CONF=$HY_DIR/config.yaml
    HY_ENV=$HY_DIR/hy2.env
    HY_BIN=$work/core
    CERT_PATH=$HY_DIR/cert.crt
    KEY_PATH=$HY_DIR/private.key
    HY2_PANEL_BIN=$root/current
    identity=$PANEL_DATA/cluster/identity.json
    pending=$PANEL_DATA/cluster/pending.json
}
check_os(){ :; }
check_root(){ :; }
ensure_packages(){ :; }
chown(){ :; }
sleep(){ :; }
ss(){
    local number
    [[ -e $work/busy ]] || return 0
    for number in 8443 8444; do
        if [[ $# == 1 || $2 == "sport = :$number" ]]; then
            printf 'LISTEN 0 128 127.0.0.1:%s 0.0.0.0:*\n' "$number"
        fi
    done
}
id(){ [[ -f $work/user-$1 ]]; }
getent(){ return 1; }
useradd(){ touch "$work/user-${!#}"; }
userdel(){ rm "$work/user-$1"; }
install(){
    [[ ${!#} == "$work/"* ]] || fail 'unsafe install path'
    if [[ $1 == -d ]]; then mkdir -p "${!#}"; else command install "$@"; fi
}
runuser(){
    [[ $1 == -u && $2 == hy2-panel && $3 == -- && $* != *fixture-ticket* ]] || fail 'unsafe command or account'
    shift 3
    USER=hy2-panel "$@"
}
panel_healthy(){ [[ -e $work/helper && ! -e $work/fault && ( ${1:-} == cluster || -e $work/running ) ]]; }
systemd-run(){ touch "$work/scheduled"; }
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') [[ -f $work/upgrading ]] ;;
        'is-active --quiet hy2-panel') [[ -f $work/running ]] ;;
        'is-active --quiet hysteria-server') return 1 ;;
        'daemon-reload') : ;;
        'stop hy2-panel') rm -f "$work/running" ;;
        'stop hy2-panel hy2-helper') rm -f "$work/running" "$work/helper" ;;
        '--no-block restart hy2-helper hy2-auth.service') touch "$work/helper" ;;
        'enable --now hy2-helper hy2-panel'|'start hy2-helper hy2-panel'|'restart hy2-panel')
            if [[ $1 == enable ]]; then touch "$work/enabled"; fi
            if [[ -f $identity ]]; then echo cluster; else echo web; fi >> "$work/starts"
            touch "$work/helper" "$work/running" ;;
        'disable --now hy2-panel hy2-helper') rm -f "$work/helper" "$work/running" ;;
        *) fail "unexpected systemctl $*" ;;
    esac
}
cat > "$root/current" <<'BIN'
#!/usr/bin/env bash
set -eu
case $1 in
    installer) cat "$root/installer" ;;
    version) echo current ;;
    password) touch "$work/password-called"; cat > "$work/data/password" ;;
    check-auth) [[ -s $work/data/devices.bin ]] ;;
    cluster)
        work=${HY2_CLUSTER_DIR%/data/cluster}
        [[ $USER == hy2-panel && $HY2_CLUSTER_DIR == "$work/data/cluster" ]]
        identity=$HY2_CLUSTER_DIR/identity.json
        pending=$HY2_CLUSTER_DIR/pending.json
        if [[ -e $work/probe && ( $2 == init || $2 == join || $2 == recover ) ]]; then
            [[ -z ${HY2_UNRELATED:-} && ! -e $work/running ]]
            printf '%s\n' "$HY2_LISTEN" "$HY2_TLS" "$HY2_HOST" "${HY2_TUNNEL_HOST:-}" "$HY2_IP_HOSTS" "$HY2_PROTOCOL" | cmp - "$work/probe"
        fi
        case $2 in
            join|init)
                [[ ! -e $work/running && ! -e $identity && ! -e $pending ]]
                if [[ $2 == join ]]; then IFS= read -r ticket; [[ $ticket == fixture-ticket ]] || exit 1; fi
                if [[ ${4:-} == auto ]]; then set -- "$1" "$2" "$3" "https://${HY2_TUNNEL_HOST:?}"; fi
                if [[ ${4:-} == https://* && -e $work/unreachable ]]; then exit 1; fi
                mkdir -p "$work/data/cluster"
                if [[ $2 == join && $# == 4 && -e $work/lost ]]; then
                    printf '%s\n' "$3" "$4" > "$pending"
                    exit 1
                fi
                printf '%s\n' "$3" "${4:-agent}" > "$identity" ;;
            recover) [[ ! -e $work/running && ! -e $work/lost ]]; mv "$pending" "$identity" ;;
            leave) [[ ! -e $work/running ]]; rm -f "$identity" "$pending" ;;
            port)
                endpoint=$(tail -1 "$identity")
                if [[ $endpoint == agent || $endpoint == https://* ]]; then echo 0; else echo "${endpoint##*:}"; fi ;;
            origin)
                endpoint=$(tail -1 "$identity")
                if [[ $endpoint == https://* ]]; then echo "$endpoint"; fi ;;
            status) [[ -e $work/running ]]; cat "$identity" ;;
            edit) [[ -e $work/running && $# == 5 ]]; printf '%s\n' "$3" "$4" "$5" ;;
            *) exit 1 ;;
        esac ;;
    *) exit 1 ;;
esac
BIN
cat > "$root/old" <<'BIN'
#!/usr/bin/env bash
case $1 in
    installer) printf 'install_node() (\n    :\n)\n' ;;
    version) echo old ;;
    check-auth) exit 0 ;;
    *) exit 1 ;;
esac
BIN
chmod 755 "$root/current" "$root/old"
reject(){ if main "$@" > "$work/error" 2>&1; then fail "unexpected success: $*"; fi; }

# A failed fresh enrollment must never have served or enabled a local dashboard.
fixture fresh
reject cluster join agent <<< expired
[[ ! -e $work/starts && ! -e $PANEL_UNIT && ! -e $PANEL_DIR ]] || fail 'failed join left a dashboard'
main cluster join 'Tokyo 1' <<< fixture-ticket > "$work/output" 2>&1
[[ $(<"$work/starts") == cluster && $(main cluster status) == $'Tokyo 1\nagent' ]] || fail 'fresh agent exposed Web'
[[ -e $PANEL_DIR/node.pending && -s $PANEL_DATA/password && -x $HY2_CMD ]] || fail 'incomplete agent runtime'
grep -Fxq 'HY2_LISTEN=127.0.0.1:8443' "$PANEL_DIR/panel.env" || fail 'nonlocal default'
if grep -Fq fixture-ticket "$work/output"; then fail 'exposed enrollment credential'; fi
main panel listen <<< $'7443\n1\n' >/dev/null
grep -Fxq 'HY2_LISTEN=127.0.0.1:7443' "$PANEL_DIR/panel.env" || fail 'required an active Web listener on follower'
[[ $(main cluster edit 7 'a b' '$(exit 1)') == $'7\na b\n$(exit 1)' ]] || fail 'lost argument boundaries'
main cluster leave <<< n >/dev/null
[[ -e $identity ]] || fail 'left without confirmation'
main cluster leave <<< y >/dev/null
[[ ! -e $identity && $(tail -1 "$work/starts") == web ]] || fail 'did not resume standalone mode'
reject cluster init local 192.0.2.1:7443
reject cluster init local 192.0.2.1:19998
main cluster init local 192.0.2.1:9443 >/dev/null
[[ $(main cluster status) == $'local\n192.0.2.1:9443' ]] || fail 'incorrect bootstrap endpoint'
main panel stop >/dev/null
reject panel listen <<< $'9443\n2\n'
grep -Fxq 'HY2_LISTEN=127.0.0.1:7443' "$PANEL_DIR/panel.env" || fail 'saved a stopped voter port as Web'
main panel listen <<< $'7444\n1\n' >/dev/null
[[ ! -e $work/running ]] && grep -Fxq 'HY2_LISTEN=127.0.0.1:7444' "$PANEL_DIR/panel.env" || fail 'valid offline edit failed'

fixture busy
touch "$work/busy"
main cluster join agent <<< fixture-ticket >/dev/null
grep -Fxq 'HY2_LISTEN=127.0.0.1:8445' "$PANEL_DIR/panel.env" || fail 'did not select a free loopback listener'
[[ $(<"$work/starts") == cluster ]] || fail 'fallback listener served Web during enrollment'

# Reject malformed endpoints before installing a runtime or interrupting Web.
fixture proxy
for address in http://hk.example.org https://localhost https://192.0.2.1 https://user@hk.example.org \
               https://hk.example.org/path 'https://hk.example.org?x' https://hk.example.org#x \
               https://hk.example.org:0 https://hk.example.org:65536 https://bad..example.org \
               https://-bad.example.org hk.example.org:9443 999.0.2.1:9443 '[:::]:9443'; do
    reject cluster join bad "$address" <<< fixture-ticket
done
[[ ! -e $HY2_CMD && ! -e $work/starts ]] || fail 'invalid address caused an install'
cluster_endpoint '[2001:db8::1]:9443' || fail 'rejected direct IPv6 voter'
cluster_endpoint https://hk.example.org:8443 || fail 'blocked external port matching local listener'

touch "$work/unreachable"
reject cluster join proxy https://hk.example.org <<< fixture-ticket
[[ ! -e $PANEL_DIR && ! -e $work/starts && ! -e $PANEL_UNIT ]] || fail 'failed proxy probe left an installed panel'
rm "$work/unreachable"

# A proxy may already forward to the fresh loopback default. Ambient settings
# must never change the probe. First authorizing that same host is safe.
printf '127.0.0.1:8443\n0\n127.0.0.1\n\n0\nauto\n' > "$work/probe"
HY2_LISTEN=0.0.0.0:7000 HY2_HOST=hostile.test HY2_TLS=1 HY2_TUNNEL_HOST=hostile.test HY2_UNRELATED=private HY2_IP_HOSTS=1 \
    main cluster join proxy https://hk.example.org <<< fixture-ticket >/dev/null
[[ $(main cluster status) == $'proxy\nhttps://hk.example.org' && $(<"$work/starts") == cluster ]] || fail 'fresh proxy exposed Web or lost origin'
reject panel tunnel other.example.org
main panel tunnel hk.example.org >/dev/null
grep -Fxq 'HY2_TUNNEL_HOST=hk.example.org' "$PANEL_DIR/panel.env" || fail 'could not authorize existing proxy host'
cp "$PANEL_DIR/panel.env" "$work/original"
reject panel listen <<< $'8443\n1\n3'
reject panel listen <<< $'7443\n1\n'
cmp "$work/original" "$PANEL_DIR/panel.env"
main cluster leave <<< y >/dev/null
main panel stop >/dev/null
main panel listen <<< $'7443\n1\n3' >/dev/null
main panel tunnel hk.example.org >/dev/null
touch "$work/running" "$work/helper"
printf '127.0.0.1:7443\n1\n127.0.0.1\nhk.example.org\n0\nhttps\n' > "$work/probe"
ln -s "$PANEL_DATA/password" "$PANEL_DIR/cluster-access.json"
rm "$work/password-called"
reject panel reset <<< $'Replacement+123\nReplacement+123'
[[ ! -e $work/password-called && -e $work/running ]] || fail 'unsafe Access file allowed password reset on a running panel'
reject cluster init hk auto
[[ -e $work/running && ! -e $identity ]] || fail 'accepted a linked credential file'
rm "$PANEL_DIR/cluster-access.json"
printf '{"https://hk.example.org":{"id":"client","secret":"private-value"}}\n' > "$PANEL_DIR/cluster-access.json"
chmod 600 "$PANEL_DIR/cluster-access.json"
cp "$PANEL_DIR/cluster-access.json" "$work/credentials"
touch "$work/unreachable"
reject cluster init hk auto
[[ -e $work/running && ! -e $identity && ! -e $pending ]] || fail 'failed probe did not restore standalone Web'
if grep -Fq private-value "$work/error"; then fail 'leaked Access credentials'; fi
rm "$work/unreachable"
main cluster init hk auto >/dev/null
[[ $(main cluster status) == $'hk\nhttps://hk.example.org' ]] || fail 'auto ignored installed tunnel'
cp "$PANEL_DIR/panel.env" "$work/original"
reject panel tunnel off
reject panel tunnel other.example.org
reject panel listen <<< $'7443\n2\n'
cmp "$work/original" "$PANEL_DIR/panel.env"
main cluster leave <<< y >/dev/null
touch "$work/lost"
reject cluster join hk auto <<< fixture-ticket
[[ -s $pending && ! -e $work/running ]] || fail 'failed to preserve pending proxy voter'
reject panel tunnel off
rm "$work/lost"
HY2_TUNNEL_HOST=hostile.test HY2_UNRELATED=private main cluster recover >/dev/null
[[ $(main cluster status) == $'hk\nhttps://hk.example.org' ]] || fail 'proxy recovery failed'
cmp "$work/credentials" "$PANEL_DIR/cluster-access.json"
[[ $(stat -c %a "$PANEL_DIR/cluster-access.json") == 640 ]] || fail 'incorrect Access credentials permissions'

# A pre-provisioned file isn't an installer-owned directory to roll back.
fixture credentials
mkdir "$PANEL_DIR"
printf '{}\n' > "$PANEL_DIR/cluster-access.json"
reject cluster join agent <<< expired
[[ $(<"$PANEL_DIR/cluster-access.json") == '{}' ]] || fail 'lost pre-provisioned credentials'

# Keep the only copy of the private keys if a second voter's receipt is lost.
fixture receipt
touch "$work/lost"
reject cluster join second 192.0.2.2:9443 <<< fixture-ticket
[[ -s $pending && -s $PANEL_DATA/password && -e $PANEL_UNIT && -x $HY2_CMD ]] || fail 'discarded pending enrollment'
cp "$pending" "$work/keys"
reject panel remove <<< y
reject cluster recover
cmp "$work/keys" "$pending"
[[ ! -e $work/starts && ! -e $work/enabled ]] || fail 'started standalone while waiting for confirmation'
rm "$work/lost"
main cluster recover >/dev/null
cmp "$work/keys" "$identity"
[[ ! -e $pending && -e $work/enabled && $(<"$work/starts") == cluster ]] || fail 'did not enable recovered runtime'
[[ $(main cluster status) == $'second\n192.0.2.2:9443' ]] || fail 'recovered wrong voter'

# A pending join on a running standalone panel must suppress its rollback start.
main cluster leave <<< y >/dev/null
touch "$work/lost"
reject cluster join rejected 192.0.2.2:9443 <<< fixture-ticket
[[ -s $pending && ! -e $work/running ]] || fail 'restarted Web after an uncertain join'
main cluster leave <<< n >/dev/null
[[ -s $pending && ! -e $work/running ]] || fail 'discarded pending credentials without confirmation'
main cluster leave <<< y >/dev/null
[[ ! -e $pending && -e $work/running && $(tail -1 "$work/starts") == web ]] || fail 'could not clear rejected enrollment'

# Once a voter is committed, a failed health check must not delete its keys.
fixture recovery
touch "$work/fault"
reject cluster join voter 192.0.2.2:9443 <<< fixture-ticket
[[ -s $identity && -s $PANEL_DATA/password && -e $PANEL_UNIT ]] || fail 'lost committed voter after failed start'

# Adding a runtime to an existing, panel-free node only adds local stats.
fixture standalone
cp /bin/true "$HY_BIN"
hy_domain=example.org
auth_pwd=Original+123
parse_port_config 443
gen_cert >/dev/null
generate_config
cp -a "$HY_DIR" "$work/original"
echo 'echo customized' > "$HY2_CMD"
cp "$HY2_CMD" "$work/custom"
reject cluster join new <<< fixture-ticket
cmp "$work/custom" "$HY2_CMD"
rm "$HY2_CMD"
reject cluster join new <<< expired
diff -r "$work/original" "$HY_DIR"
main cluster join new <<< fixture-ticket >/dev/null
stats_config remove | cmp - "$work/original/config.yaml"
for file in hy2.env cert.crt private.key; do cmp "$work/original/$file" "$HY_DIR/$file"; done

# Upgrade an old managed panel in place. Never launch the new binary in
# standalone mode on the way to joining, or rewrite any local credentials.
fixture managed
mkdir "$PANEL_DIR" "$PANEL_DATA" "$HY_DIR"
cp "$root/old" "$PANEL_BIN"
"$PANEL_BIN" installer > "$HY2_CMD"
printf 'HY2_LISTEN=0.0.0.0:8443\nHY2_TLS=1\nHY2_HOST=192.0.2.7\n' > "$PANEL_DIR/panel.env"
for path in "$PANEL_DIR"/{panel.crt,panel.key,auth.enabled,auth.secret,devices.key,stats.secret} \
    "$PANEL_DATA"/{password,devices.bin,traffic.db} "$HY_CONF" "$CERT_PATH" "$KEY_PATH"; do openssl rand 32 > "$path"; done
echo auth_managed=yes > "$HY_ENV"
touch "$work/running" "$work/helper"
mkdir "$work/saved"
cp -a "$PANEL_DIR" "$PANEL_DATA" "$HY_DIR" "$work/saved/"
HY2_PANEL_BIN=$root/old reject cluster join legacy <<< fixture-ticket
[[ -e $work/running && ! -e $identity ]] || fail 'accepted incompatible release'
echo '# local changes' >> "$HY2_CMD"
cp "$HY2_CMD" "$work/custom"
reject cluster join legacy <<< fixture-ticket
cmp "$work/custom" "$HY2_CMD"
cmp "$root/old" "$PANEL_BIN"
[[ -e $work/running && ! -e $work/starts && ! -e $identity ]] || fail 'mismatched upgrade interrupted the panel'
"$PANEL_BIN" installer > "$HY2_CMD"
main cluster join 'legacy voter' 192.0.2.7:9443 <<< fixture-ticket >/dev/null
[[ $(<"$work/starts") == cluster && $(main cluster status) == $'legacy voter\n192.0.2.7:9443' ]] || fail 'upgrade started standalone'
"$PANEL_BIN" installer | cmp - "$HY2_CMD"
reject cluster join duplicate <<< fixture-ticket
reject panel remove <<< y
reject panel standalone <<< y
if (confirm(){ return 1; }; unsthysteria) >/dev/null; then fail 'full uninstall reached confirmation'; fi
HY2_PANEL_BIN=$root/old reject panel update
[[ -e $identity && -e $work/running && ! -e $work/scheduled ]] || fail 'destructive operation on member'
main cluster leave <<< y >/dev/null
cp "$work/custom" "$HY2_CMD"
reject cluster join legacy <<< fixture-ticket
cmp "$work/custom" "$HY2_CMD"
"$PANEL_BIN" installer > "$HY2_CMD"
echo '# local changes' >> "$HY2_CMD"
cp "$HY2_CMD" "$work/custom"
reject cluster join legacy <<< expired
cmp "$work/custom" "$HY2_CMD"
[[ -e $work/running && ! -e $identity ]] || fail 'failed join stranded standalone panel'
diff -r --exclude=cluster "$work/saved/data" "$PANEL_DATA"
diff -r "$work/saved/panel" "$PANEL_DIR"
diff -r "$work/saved/node" "$HY_DIR"
echo 'Cluster installer lifecycle passed'
