#!/usr/bin/env bash
# Verify matching GitHub metadata, download and activation without touching a host service.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
sed 's|/run/hy2-config.lock|"$work/lock"|g' Hy2Installer.sh > "$work/installer"
# shellcheck source=Hy2Installer.sh
source "$work/installer"
unset HY2_PANEL_BIN
PANEL_DIR=$work/config
PANEL_BIN=$work/panel
HY2_CMD=$work/hy2
mkdir "$PANEL_DIR"
touch "$PANEL_DIR/panel.env"
fail(){ echo "FAIL: $*" >&2; exit 1; }
sleep(){ :; }
chown(){ :; }
runuser(){ [[ $1 == -u && $2 == hy2-panel && $3 == -- ]] || fail 'unexpected account'; shift 3; "$@"; }
# Test binaries export a matching embedded installer and a readable version.
program(){
    cat > "$1" <<'BIN'
#!/usr/bin/env bash
case $1 in
    installer) printf 'install_node() (\n    :\n)\n# revision REVISION\n' ;;
    version) echo REVISION ;;
    *) exit 1 ;;
esac
BIN
    sed -i "s/REVISION/$2/g" "$1"
    chmod 755 "$1"
}
old=aaaaaaaaaaaa
next=bbbbbbbbbbbb
program "$PANEL_BIN" "$old"
program "$work/next" "$next"
"$PANEL_BIN" installer > "$HY2_CMD"
cp "$HY2_CMD" "$work/original"
sha=$(sha256sum "$work/next" | cut -d' ' -f1)
curl(){
    case ${!#} in
        "$PANEL_RELEASE/SOURCE_COMMIT") printf '%s%028d\n' "$fixture_revision" 0 ;;
        "$PANEL_RELEASE/hy2-panel-linux-amd64.sha256") printf '%s  hy2-panel-linux-amd64\n' "$sha" ;;
        "$PANEL_RELEASE/hy2-panel-linux-amd64")
            while [[ $1 != -o ]]; do shift; done
            [[ $2 == "$work/"* ]] || fail 'wrong destination'
            cp "$work/next" "$2" ;;
        *) fail 'unexpected download' ;;
    esac
}
systemctl(){
    case "$*" in
        'is-active --quiet hy2-panel-upgrade') return 1 ;;
        '--no-block restart hy2-helper hy2-panel') : ;;
        *) fail "unexpected service operation $*" ;;
    esac
}
systemd-run(){ echo "${!#}" > "$work/staged"; }
panel_healthy(){ [[ $healthy == yes ]]; }
fixture_revision=$old
panel_update >/dev/null
[[ ! -e $work/staged ]] || fail 'reinstalled current release'
if panel_update "$next" >/dev/null; then fail 'accepted stale release'; else [[ $? == 27 ]]; fi
fixture_revision=$next
if (sha=invalid; panel_update "$next") >/dev/null; then fail 'accepted a bad hash'; fi
fixture_revision=cccccccccccc
if panel_update "$fixture_revision" >/dev/null; then fail 'ignored binary version mismatch'; else [[ $? == 27 ]]; fi
[[ ! -e $work/staged ]] || fail 'scheduled unverified update'
fixture_revision=$next
for healthy in no yes; do
    panel_update "$next" >/dev/null
    file=$(<"$work/staged")
    [[ $file == "$PANEL_BIN."* ]] || fail 'wrong staged binary'
    if (panel_activate "$file") >/dev/null; then
        [[ $healthy == yes && $("$PANEL_BIN" version) == "$next" ]] || fail 'unexpected activation'
        "$PANEL_BIN" installer | cmp - "$HY2_CMD"
    else
        [[ $healthy == no && $("$PANEL_BIN" version) == "$old" ]] || fail 'incomplete rollback'
        cmp "$work/original" "$HY2_CMD"
    fi
    [[ ! -e $file && ! -e $file.old ]] || fail 'left staged files'
done
echo 'Panel upgrade checks and rollback passed'
