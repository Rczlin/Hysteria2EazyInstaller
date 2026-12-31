#!/usr/bin/env bash
# Embedded by the Rust helper. The only argument is an allowlisted operation.
umask 077
# shellcheck source=Hy2Installer.sh
source /usr/bin/hy2 || exit 10
operation=$1
backup="$HY_DIR/.panel-backup"
files=(config.yaml hy2.env cert.crt private.key)

# Polling must never observe a half-written config or block the install itself.
# A separate advisory lock is released automatically on process termination.
node_status(){
    local phase=$1 has_backup=no
    [[ -f $backup/hy2.env ]] && has_backup=yes
    if [[ $phase == installed ]]; then
        printf '%s\0' "$(systemctl is-active "$HY_SERVICE")" "$(systemctl is-enabled "$HY_SERVICE")" \
            "$(systemctl show -p ActiveEnterTimestamp --value "$HY_SERVICE")" \
            "$("$HY_BIN" version | awk '/^Version:/{print $2;exit}')" "$(port_display)" "$hy_domain" "$(cert_pin)" "$has_backup" "$phase"
    else
        printf '%s\0' inactive disabled '' '' '' '' '' "$has_backup" "$phase"
    fi
}
if [[ $operation == install || $operation == status ]]; then
    exec 8>/run/hy2-node-install.lock || exit 1
    if [[ $operation == install ]]; then flock -n 8 || exit 15
    elif ! flock -sn 8; then node_status installing; exit 0; fi
fi
exec 9>/run/hy2-config.lock || exit 1
case $operation in
    logs|diagnose|share|device-share|status|config) flock -s -w 3 9 || exit 15 ;;
    *) flock -n 9 || exit 15 ;;
esac

# Older releases updated only the binary. Replace only a recognized upstream
# CLI when the requested operation needs a versioned installer function.
if { [[ $operation == enable-auth ]] && ! declare -F panel_auth_enable >/dev/null; } ||
   { [[ $operation == sync-cli || $operation == install || $operation == update-panel ]] && ! declare -F install_node >/dev/null; }; then
    [[ -f $HY2_CMD && ! -L $HY2_CMD ]] || exit 20
    case $(sha256sum "$HY2_CMD") in
        "83208bc72697be4a69cc6e94d29c8c086b805d453a6e5289328c465c9c3ba874  $HY2_CMD"|\
        "cbc665c23690bd7175f5c95e1ff87baeabe6750a1bf777a014b1ed50fdd40541  $HY2_CMD") ;;
        *) exit 20 ;;
    esac
    replacement=$(mktemp "$HY2_CMD.XXXXXX") || exit 20
    if ! "$PANEL_BIN" installer > "$replacement" || ! bash -n "$replacement" ||
       ! chown root:root "$replacement" || ! chmod 755 "$replacement" || ! mv -fT "$replacement" "$HY2_CMD"; then
        rm -f -- "$replacement"
        exit 20
    fi
    # shellcheck source=Hy2Installer.sh
    source /usr/bin/hy2 || exit 20
fi
case $operation in
    sync-cli) exit 0 ;;
    install) install_node >/dev/null || exit $?; exit 0 ;;
    status)
        if [[ -x $HY_BIN && -s $HY_CONF && -s $HY_ENV && -s $CERT_PATH && -s $KEY_PATH ]] && load_state >/dev/null; then
            node_status installed
        elif declare -F node_paths_free >/dev/null && node_paths_free; then
            node_status ready
        else
            node_status blocked
        fi
        exit 0 ;;
    logs|update-panel|restore) ;;
    *) require_installed >/dev/null || exit 10 ;;
esac
if [[ $operation == restore || $operation == logs ]]; then load_state >/dev/null || :; fi

snapshot() {
    local file
    for file in "${files[@]}"; do
        if [[ -f $HY_DIR/$file ]]; then
            cp -a -- "$HY_DIR/$file" "$1/" || return 1
        elif [[ $operation != restore ]]; then
            return 1
        fi
    done
}

restore_files() {
    local file
    for file in "${files[@]}"; do
        if [[ -f $1/$file ]]; then
            cp -a -- "$1/$file" "$HY_DIR/" || return 1
        else
            rm -f -- "$HY_DIR/$file" || return 1
        fi
    done
}

rollback() {
    trap - EXIT
    ufw_remove_rule >/dev/null 2>&1
    restore_files "$previous" || exit 14
    if [[ -f $HY_ENV ]]; then load_state && ufw_apply_rule >/dev/null 2>&1 || exit 14; fi
    if [[ $was_active == yes ]]; then
        restart_service >/dev/null || exit 14
    else
        systemctl stop "$HY_SERVICE" || exit 14
    fi
    rm -rf -- "$previous"
    exit 13
}

apply() {
    if [[ $operation == restore ]]; then
        local file
        for file in "${files[@]}"; do [[ -s $backup/$file ]] || exit 17; done
        # Never bring a retired plaintext credential back through an old backup.
        (
            original=${auth_managed:-no}
            # The live state file may be precisely what needs restoring.
            if [[ -e $PANEL_DIR/auth.enabled || -e $PANEL_DIR/auth.secret ]]; then original=yes; fi
            auth_managed=no
            source "$backup/hy2.env" && [[ $auth_managed == "$original" ]]
        ) || exit 23
        ( source "$backup/hy2.env" && [[ -z $(udp_port_occupants "$port" "${endport:-$port}") ]] ) || exit 12
    else
        cmp -s "$HY_CONF" <(render_config) || exit 18
        local ports interval domain site rate password renew
        read -r ports && read -r interval && read -r domain && read -r site &&
            read -r rate && read -r password && read -r renew || exit 1
        if [[ ${auth_managed:-no} == yes && -n $password ]]; then exit 22; fi
        parse_port_config "$ports" || exit 1
        [[ -z $(udp_port_occupants "$port" "${endport:-$port}") ]] || exit 12
    fi
    was_active=no
    service_active && was_active=yes
    previous=$(mktemp -d "$HY_DIR/.previous.XXXXXX") || exit 1
    snapshot "$previous" || { rm -rf -- "$previous"; exit 1; }
    trap rollback EXIT
    trap 'exit 1' TERM INT
    if [[ $operation == restore ]]; then
        ufw_remove_rule
        restore_files "$backup" && load_state || exit 1
        # Keep custom YAML and rotate the managed stats secret if the panel was reinstalled.
        if [[ ${auth_managed:-no} == yes ]]; then
            # Use current secrets and the live device store, even after a reinstall.
            [[ -e $PANEL_DIR/auth.enabled ]] && panel_auth_check && render_config > "$HY_CONF.tmp" && mv -f "$HY_CONF.tmp" "$HY_CONF" || exit 1
        elif [[ $(head -n 1 "$HY_CONF") == '# hy2-panel begin' && $(sed -n '5p' "$HY_CONF") == '# hy2-panel end' ]]; then
            { stats_block && tail -n +6 "$HY_CONF"; } > "$HY_CONF.tmp" && mv -f "$HY_CONF.tmp" "$HY_CONF" || exit 1
        else
            exit 1
        fi
        ufw_rule=''
    else
        hop_interval=$interval
        proxysite=$site
        masq_type=string
        [[ -n $site ]] && masq_type=proxy
        limit_bandwidth=no
        bandwidth_value=''
        if [[ $rate != 0 ]]; then limit_bandwidth=yes; bandwidth_value=$rate; fi
        [[ -n $password ]] && auth_pwd=$password
        if [[ $domain != "$hy_domain" || $renew == true ]]; then
            hy_domain=$domain
            gen_cert || exit 1
        fi
    fi
    ufw_apply_rule || exit 1
    if ufw_active && [[ -z $ufw_rule ]]; then exit 1; fi
    if [[ $operation == restore ]]; then
        save_state && fix_permissions || exit 1
    else
        generate_config || exit 1
    fi
    cert_pin >/dev/null && restart_service || exit 1
    if [[ $was_active == no ]]; then systemctl stop "$HY_SERVICE" || exit 1; fi
    if [[ $operation == restore ]]; then rm -f -- "$PANEL_DIR/node.pending" || exit 1; fi
    trap - EXIT TERM INT
    rm -rf -- "$previous"
}

redact() {
    local line secret='' callback=''
    [[ -r $PANEL_DIR/auth.secret ]] && callback=$(<"$PANEL_DIR/auth.secret")
    [[ -r /etc/hy2-panel/stats.secret ]] && secret=$(< /etc/hy2-panel/stats.secret)
    while IFS= read -r line || [[ -n $line ]]; do
        [[ -n $auth_pwd ]] && line=${line//"$auth_pwd"/******}
        [[ -n $secret ]] && line=${line//"$secret"/******}
        [[ -n $callback ]] && line=${line//"$callback"/******}
        printf '%s\n' "$line"
    done | sed -E 's/\x1B\[[0-9;]*m//g;s@(/auth/)[[:xdigit:]]{64}@\1******@g'
}

case $operation in
    enable-auth)
        declare -F panel_auth_enable >/dev/null || exit 20
        panel_auth_enable >/dev/null || exit $?
        ;;
    config) printf '%s\0' "$(port_display)" "${hop_interval:-25}" "$hy_domain" "$proxysite" "${bandwidth_value:-0}" ;;
    share|device-share)
        if [[ $operation == device-share ]]; then
            [[ ${auth_managed:-no} == yes ]] && IFS= read -r auth_pwd && is_valid_password "$auth_pwd" || exit 22
        elif [[ ${auth_managed:-no} == yes ]]; then
            exit 22
        fi
        generate_client_config >/dev/null && [[ $ip != YOUR_SERVER_IP && -n $pin_sha256 ]] || exit 11
        printf '%s\0' "$client_url_output" "$client_official_url_output" "$client_yaml_output" "$client_json_output" "$clash_line_output" "$pin_sha256"
        ;;
    logs) journalctl -u "$HY_SERVICE" --no-pager -n 200 -o short-iso | tail -c 120000 | redact ;;
    diagnose) diagnose 2>&1 | redact ;;
    start|stop|restart) systemctl "$operation" "$HY_SERVICE" || exit 1
        if [[ $operation != stop ]]; then sleep 2; service_active || exit 1; fi ;;
    backup)
        tmp=$(mktemp -d "$HY_DIR/.backup.XXXXXX") || exit 1
        snapshot "$tmp" || { rm -rf -- "$tmp"; exit 1; }
        if [[ -d $backup ]]; then mv "$backup" "$tmp.old" || exit 1; fi
        mv "$tmp" "$backup" || { mv "$tmp.old" "$backup"; exit 1; }
        rm -rf -- "$tmp.old"
        ;;
    apply|restore) apply >/dev/null ;;
    update-core) update_core >/dev/null || exit 16 ;;
    update-panel)
        IFS= read -r expected && [[ $expected =~ ^[0-9a-f]{12}$ ]] || exit 27
        panel_update "$expected" >/dev/null || exit $? ;;
    *) exit 1 ;;
esac
