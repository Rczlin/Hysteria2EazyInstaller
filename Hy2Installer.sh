#!/usr/bin/env bash
#
# Hysteria 2 一键安装 / 管理 / 排查脚本（Debian 11/12/13 amd64）
# https://github.com/Rczlin/Hysteria2EazyInstaller
#

export LANG=C.UTF-8


HY_DIR="${HY_DIR:-/etc/hysteria}"
HY_CONF="$HY_DIR/config.yaml"
HY_ENV="$HY_DIR/hy2.env"
HY_BIN="${HY_BIN:-/usr/local/bin/hysteria}"
HY_SERVICE="hysteria-server"
HY_UNIT="/etc/systemd/system/${HY_SERVICE}.service"
HY_USER="hysteria"
HY_HOME="/var/lib/hysteria"
HY_SYSCTL="/etc/sysctl.d/99-hysteria.conf"
HY2_CMD="/usr/bin/hy2"
CERT_PATH="$HY_DIR/cert.crt"
KEY_PATH="$HY_DIR/private.key"

PANEL_DIR=/etc/hy2-panel
PANEL_DATA=/var/lib/hy2-panel
PANEL_BIN=/usr/local/bin/hy2-panel
PANEL_UNIT=/etc/systemd/system/hy2-panel.service
HELPER_UNIT=/etc/systemd/system/hy2-helper.service
PANEL_RELEASE=https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/refs/heads/dist
PANEL_HOOK=/etc/letsencrypt/renewal-hooks/deploy/hy2-panel
AUTH_UNIT=/etc/systemd/system/hy2-auth.service
AUTH_SOCKET=/etc/systemd/system/hy2-auth.socket
AUTH_DROPIN="$HY_UNIT.d/50-hy2-auth.conf"

MIN_HOP_INTERVAL=5
UDP_BUF_SIZE=16777216
REQUIRED_PKGS=(curl ca-certificates openssl qrencode nftables iproute2 util-linux)

RED="\033[31m"
GREEN="\033[32m"
YELLOW="\033[33m"
PLAIN="\033[0m"

red(){    echo -e "\033[31m\033[01m$1\033[0m"; }
green(){  echo -e "\033[32m\033[01m$1\033[0m"; }
yellow(){ echo -e "\033[33m\033[01m$1\033[0m"; }

# 运行时变量（由 load_state / 交互输入填充）
port=""
firstport=""
endport=""
hop_interval=""
auth_pwd=""
auth_managed=no
hy_domain=""
insecure=1
masq_type="string"
proxysite=""
limit_bandwidth="no"
bandwidth_value=""
ufw_rule=""
ip=""

client_yaml_output=""
client_json_output=""
client_url_output=""
client_official_url_output=""
clash_line_output=""
qr_text_output=""
pin_sha256=""

# ============================================================================
# 基础检查
# ============================================================================

check_root(){
    if [[ $EUID -ne 0 ]]; then red "注意: 请在 root 用户下运行脚本"; exit 1; fi
}

check_os(){
    if [[ ! -r /etc/os-release ]]; then
        red "无法识别系统（缺少 /etc/os-release）"
        exit 1
    fi
    # shellcheck source=/dev/null
    . /etc/os-release
    if [[ ${ID:-} != debian || ! ${VERSION_ID:-} =~ ^(11|12|13)(\.[0-9]+)?$ ]] || ! hy_arch >/dev/null; then
        red "当前为 ${PRETTY_NAME:-未知} $(uname -m)，仅支持 Debian 11/12/13 amd64"
        exit 1
    fi
    if ! command -v systemctl >/dev/null 2>&1; then
        red "未检测到 systemd，本脚本需要 systemd 管理服务"
        exit 1
    fi
}

ensure_packages(){
    local missing=() p
    for p in "${REQUIRED_PKGS[@]}"; do
        if ! dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q "install ok installed"; then
            missing+=("$p")
        fi
    done
    (( ${#missing[@]} == 0 )) && return 0

    yellow "正在安装依赖：${missing[*]}"
    export DEBIAN_FRONTEND=noninteractive
    if ! apt-get update -qq; then
        red "apt-get update 失败，请检查软件源和网络"
        return 1
    fi
    if ! apt-get install -y -qq --no-install-recommends "${missing[@]}"; then
        red "依赖安装失败：${missing[*]}"
        return 1
    fi
}

# ============================================================================
# 工具函数
# ============================================================================

urlencode(){
    local string="$1" encoded="" pos c o
    for (( pos=0 ; pos<${#string} ; pos++ )); do
        c=${string:$pos:1}
        case "$c" in
            [-_.~a-zA-Z0-9] ) o="$c" ;;
            * ) printf -v o '%%%02X' "'$c" ;;
        esac
        encoded+="$o"
    done
    echo "$encoded"
}

read_input_with_default(){
    local target_var="$1" prompt="$2" default_value="$3" input_value
    IFS= read -rp "$prompt [$default_value]: " input_value || return 1
    printf -v "$target_var" '%s' "${input_value:-$default_value}"
}

confirm(){
    local answer
    read -rp "$1 [y/N]: " answer
    [[ $answer =~ ^[Yy]$ ]]
}

is_positive_integer(){ [[ $1 =~ ^[0-9]+$ ]] && (( 10#$1 > 0 )); }
is_valid_port(){ is_positive_integer "$1" && (( 10#$1 <= 65535 )); }

# 密码只允许这些字符：写入 YAML/JSON/URL/Clash 都不需要额外转义
is_valid_password(){ [[ $1 =~ ^[A-Za-z0-9._~@+=-]{8,128}$ ]]; }
is_valid_domain(){ [[ $1 =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ ]]; }
is_valid_proxysite(){ [[ $1 =~ ^[A-Za-z0-9.-]+(:[0-9]{1,5})?(/[A-Za-z0-9._~/%-]*)?$ ]]; }

random_password(){ od -An -N16 -tx1 /dev/urandom | tr -d ' \n'; }

is_range_mode(){ [[ -n $firstport && -n $endport ]]; }

port_display(){
    if is_range_mode; then echo "$firstport-$endport"; else echo "$port"; fi
}

parse_port_config(){
    local input_value="${1//[[:space:]]/}"
    if [[ $input_value =~ ^([0-9]+)[-~]([0-9]+)$ ]]; then
        local s="${BASH_REMATCH[1]}" e="${BASH_REMATCH[2]}"
        is_valid_port "$s" && is_valid_port "$e" && (( 10#$e > 10#$s )) || return 1
        firstport=$((10#$s)); endport=$((10#$e)); port="$firstport"
        return 0
    elif [[ $input_value =~ ^([0-9]+)$ ]]; then
        local p="${BASH_REMATCH[1]}"
        is_valid_port "$p" || return 1
        port=$((10#$p)); firstport=""; endport=""
        return 0
    fi
    return 1
}

# 列出占用 UDP 端口（或区间）的非 hysteria 进程
udp_port_occupants(){
    local s="$1" e="${2:-$1}"
    ss -Hulpn 2>/dev/null | awk -v s="$s" -v e="$e" '
        { n = split($4, a, ":"); p = a[n] + 0
          if (p >= s && p <= e && $0 !~ /"hysteria"/) print }'
}

valid_ip(){
    [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || [[ $1 =~ ^[0-9A-Fa-f:]+$ && $1 == *:* ]]
}

realip(){
    local u r
    ip=""
    for u in https://api.ipify.org https://ip.sb https://ifconfig.me/ip; do
        r=$(curl -fs4m6 "$u" 2>/dev/null | tr -d '[:space:]')
        valid_ip "$r" && ip="$r" && return 0
    done
    for u in https://api64.ipify.org https://ip.sb https://ifconfig.me/ip; do
        r=$(curl -fs6m6 "$u" 2>/dev/null | tr -d '[:space:]')
        valid_ip "$r" && ip="$r" && return 0
    done
    return 1
}

service_active(){ systemctl is-active --quiet "$HY_SERVICE" 2>/dev/null; }

show_recent_errors(){
    echo ""
    yellow "最近的服务日志："
    journalctl -u "$HY_SERVICE" -n "${1:-20}" --no-pager 2>/dev/null | sed 's/^/  /'
    echo ""
    yellow "可运行 ${GREEN}hy2 diag${YELLOW} 进行一键排查"
}

restart_service(){
    if systemctl restart "$HY_SERVICE" && sleep 2 && service_active; then
        green "Hysteria 2 已重启并运行中"
        return 0
    fi
    red "Hysteria 2 启动失败"
    show_recent_errors 20
    return 1
}

# ============================================================================
# 状态文件：所有配置参数存在 hy2.env，避免从 YAML 反向解析
# ============================================================================

save_state(){
    local tmp="$HY_ENV.tmp"
    mkdir -p "$HY_DIR"
    (
        umask 077
        {
            echo "# hy2 管理脚本状态文件（由脚本自动生成，请勿手动编辑）"
            printf 'port=%q\n' "$port"
            printf 'firstport=%q\n' "$firstport"
            printf 'endport=%q\n' "$endport"
            printf 'hop_interval=%q\n' "$hop_interval"
            printf 'auth_pwd=%q\n' "$auth_pwd"
            printf 'auth_managed=%q\n' "$auth_managed"
            printf 'hy_domain=%q\n' "$hy_domain"
            printf 'insecure=%q\n' "$insecure"
            printf 'masq_type=%q\n' "$masq_type"
            printf 'proxysite=%q\n' "$proxysite"
            printf 'limit_bandwidth=%q\n' "$limit_bandwidth"
            printf 'bandwidth_value=%q\n' "$bandwidth_value"
            printf 'ufw_rule=%q\n' "$ufw_rule"
        } > "$tmp"
    ) || return 1
    mv -f "$tmp" "$HY_ENV" || return 1
    chmod 600 "$HY_ENV"
}

# 兼容旧版脚本生成的配置：解析一次后写入 hy2.env
migrate_legacy_config(){
    local listen_value
    listen_value=$(grep -m1 "^listen:" "$HY_CONF" | awk '{print $2}')
    if [[ $listen_value =~ ^:?([0-9]+)[-~]([0-9]+)$ ]]; then
        firstport="${BASH_REMATCH[1]}"; endport="${BASH_REMATCH[2]}"; port="$firstport"
    else
        port="${listen_value##*:}"; firstport=""; endport=""
    fi
    auth_pwd=$(sed -n 's/^[[:space:]]*password:[[:space:]]*"\{0,1\}\([^"]*\)"\{0,1\}[[:space:]]*$/\1/p' "$HY_CONF" | head -1)
    if grep -q "type: proxy" "$HY_CONF"; then
        masq_type="proxy"
        proxysite=$(sed -n 's#^[[:space:]]*url:[[:space:]]*https://\(.*\)$#\1#p' "$HY_CONF" | head -1 | tr -d '[:space:]')
    else
        masq_type="string"; proxysite=""
    fi
    if grep -q "^bandwidth:" "$HY_CONF"; then
        limit_bandwidth="yes"
        bandwidth_value=$(sed -n '/^bandwidth:/,/^$/s/^[[:space:]]*up:[[:space:]]*\([0-9]*\).*/\1/p' "$HY_CONF" | head -1)
    else
        limit_bandwidth="no"; bandwidth_value=""
    fi
    hy_domain=$(openssl x509 -in "$CERT_PATH" -noout -subject 2>/dev/null | sed 's/.*CN *= *//;s/,.*//')
    [[ -z $hy_domain ]] && hy_domain="www.apple.com"
    hop_interval=$(grep "^# hy2_hop_interval:" "$HY_CONF" | awk '{print $3}')
    is_positive_integer "$hop_interval" || hop_interval=25
    (( hop_interval < MIN_HOP_INTERVAL )) && hop_interval=$MIN_HOP_INTERVAL
    insecure=1
    ufw_rule=""
    save_state
    yellow "已将旧版配置迁移到 $HY_ENV"
}

load_state(){
    auth_managed=no
    if [[ -f $HY_ENV ]]; then
        # shellcheck source=/dev/null
        . "$HY_ENV" || return 1
        return 0
    fi
    if [[ -f $HY_CONF ]]; then
        [[ ! -e $PANEL_DIR/auth.enabled && ! -e $PANEL_DIR/auth.secret ]] || return 1
        migrate_legacy_config
        return $?
    fi
    return 1
}

require_installed(){
    if ! load_state; then
        red "未找到节点配置，请登录 Web 面板完成安装。运行 hy2 panel info 查看访问地址。"
        return 1
    fi
}

fix_permissions(){
    local grp="root"
    id "$HY_USER" &>/dev/null && grp="$HY_USER"
    chown root:"$grp" "$HY_DIR"
    chmod 750 "$HY_DIR"
    [[ -f $HY_CONF ]]   && chown root:"$grp" "$HY_CONF"  && chmod 640 "$HY_CONF"
    [[ -f $KEY_PATH ]]  && chown root:"$grp" "$KEY_PATH" && chmod 640 "$KEY_PATH"
    [[ -f $CERT_PATH ]] && chown root:root "$CERT_PATH"  && chmod 644 "$CERT_PATH"
    [[ -f $HY_ENV ]]    && chown root:root "$HY_ENV"     && chmod 600 "$HY_ENV"
}

# ============================================================================
# 交互输入
# ============================================================================

inst_cert_input(){
    local default_domain="${hy_domain:-www.apple.com}"
    while true; do
        read_input_with_default hy_domain "请输入自签证书/SNI 域名，回车使用默认值" "$default_domain"
        is_valid_domain "$hy_domain" && break
        yellow "域名格式无效，请重新输入"
    done
    insecure=1
}

cert_pin(){
    local fingerprint
    fingerprint=$(openssl x509 -in "${1:-$CERT_PATH}" -noout -fingerprint -sha256 2>/dev/null) || return 1
    fingerprint=${fingerprint#*=}
    fingerprint=${fingerprint//:/}
    [[ $fingerprint =~ ^[a-fA-F0-9]{64}$ ]] || return 1
    printf '%s\n' "${fingerprint,,}"
}

gen_cert(){
    local tmp
    mkdir -p "$HY_DIR" || return 1
    tmp=$(mktemp -d "$HY_DIR/.cert.XXXXXX") || return 1
    if ! openssl req -new -x509 -nodes -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
        -days 36500 -keyout "$tmp/key" -out "$tmp/cert" -subj "/CN=$hy_domain" \
        -addext "subjectAltName=DNS:$hy_domain" 2>/dev/null || ! cert_pin "$tmp/cert" >/dev/null ||
        ! mv -f "$tmp/key" "$KEY_PATH" || ! mv -f "$tmp/cert" "$CERT_PATH"; then
        rm -rf "$tmp"
        red "自签证书生成失败"
        return 1
    fi
    rmdir "$tmp"
    green "已生成自签证书（CN=$hy_domain）"
}

inst_port_config(){
    local default_port_config port_input occupants default_hop
    if is_range_mode; then
        default_port_config="$firstport-$endport"
    elif [[ -n $port ]]; then
        default_port_config="$port"
    else
        default_port_config="30000-40000"
    fi

    while true; do
        read_input_with_default port_input "请输入端口配置，支持 30000-40000、30000~40000 或单端口 443，回车使用默认值" "$default_port_config"
        if ! parse_port_config "$port_input"; then
            yellow "端口格式无效，请重新输入"
            continue
        fi
        if is_range_mode; then
            occupants=$(udp_port_occupants "$firstport" "$endport")
        else
            occupants=$(udp_port_occupants "$port")
        fi
        if [[ -n $occupants ]]; then
            yellow "以下 UDP 端口已被其他程序占用："
            printf '  %s\n' "${occupants//$'\n'/$'\n  '}"
            continue
        fi
        break
    done

    if is_range_mode; then
        default_hop="${hop_interval:-25}"
        while true; do
            read_input_with_default hop_interval "请输入端口跳跃间隔秒数（最小 ${MIN_HOP_INTERVAL}），回车使用默认值" "$default_hop"
            is_positive_integer "$hop_interval" && (( 10#$hop_interval >= MIN_HOP_INTERVAL )) && break
            yellow "跳跃间隔必须是 ≥ ${MIN_HOP_INTERVAL} 的整数"
        done
        hop_interval=$((10#$hop_interval))
        yellow "已启用 Hysteria 2 原生端口跳跃：$firstport - $endport（跳跃间隔 ${hop_interval}s）"
    else
        hop_interval="${hop_interval:-25}"
        yellow "已使用单端口模式：$port"
    fi
}

inst_pwd(){
    local default_pwd input
    default_pwd=$(random_password) && is_valid_password "$default_pwd" || return 1
    while true; do
        read -rp "设置 Hysteria 2 密码（8-128 位，可用字母数字和 ._~@+=-），回车随机生成: " input
        if [[ -z $input ]]; then
            auth_pwd="$default_pwd"; break
        fi
        is_valid_password "$input" && auth_pwd="$input" && break
        yellow "密码不符合要求，请重新输入"
    done
    yellow "已设置 Hysteria 2 密码：$auth_pwd"
}

inst_site(){
    local input_site
    while true; do
        read -rp "请输入反代伪装站点（如 www.bing.com，回车使用默认 403 页面）: " input_site
        input_site="${input_site#http://}"
        input_site="${input_site#https://}"
        input_site="${input_site%/}"
        if [[ -z $input_site ]]; then
            masq_type="string"; proxysite=""
            green "已启用默认伪装：Nginx 403 页面"
            return
        fi
        if is_valid_proxysite "$input_site"; then
            masq_type="proxy"; proxysite="$input_site"
            green "已启用反代伪装：https://$proxysite"
            return
        fi
        yellow "站点格式无效，请重新输入"
    done
}

# ============================================================================
# 配置生成
# ============================================================================

# 仅管理文件开头的完整统计块；卸载时保留其余字节（包括末尾换行）。
stats_block(){
    local secret
    secret=$(<"$PANEL_DIR/stats.secret") || return 1
    [[ $secret =~ ^[a-zA-Z0-9]{32,128}$ ]] || return 1
    printf '%s\n' '# hy2-panel begin' 'trafficStats:' '  listen: 127.0.0.1:19999' "  secret: \"$secret\"" '# hy2-panel end'
}

stats_config(){
    case "$1" in
        add)
            if grep -Eiq "^[[:space:]]*([\"']?trafficStats[\"']?[[:space:]]*:|---|# hy2-panel begin)" "$HY_CONF"; then
                red "已有 trafficStats 或非标准配置，拒绝覆盖" >&2
                return 1
            fi
            stats_block && cat "$HY_CONF" ;;
        remove)
            local block
            block=$(stats_block) || return 1
            if [[ $(head -n 5 "$HY_CONF") != "$block" ]]; then
                red "统计配置已被修改，拒绝自动删除" >&2
                return 1
            fi
            tail -n +6 "$HY_CONF" ;;
    esac
}

auth_block(){
    local secret
    if [[ $auth_managed == yes ]]; then
        secret=$(<"$PANEL_DIR/auth.secret") || return 1
        [[ $secret =~ ^[a-f0-9]{64}$ && -z $auth_pwd ]] || return 1
        printf '%s\n' 'auth:' '  type: http' '  http:' "    url: \"http://127.0.0.1:19998/auth/$secret\""
    else
        [[ -n $auth_pwd ]] || return 1
        printf '%s\n' 'auth:' '  type: password' "  password: \"$auth_pwd\""
    fi
}

render_config(){
    local listen_value
    if is_range_mode; then listen_value=":${firstport}-${endport}"; else listen_value=":$port"; fi

    {
        if [[ -f $PANEL_DIR/stats.secret || -f $PANEL_DIR/panel.env ]]; then
            stats_block || return 1
        fi
        cat << EOF || return 1
# 由 hy2 管理脚本生成，参数保存在 $HY_ENV
listen: $listen_value

tls:
  cert: $CERT_PATH
  key: $KEY_PATH

quic:
  initStreamReceiveWindow: 16777216
  maxStreamReceiveWindow: 16777216
  initConnReceiveWindow: 33554432
  maxConnReceiveWindow: 33554432

EOF
        auth_block || return 1
        echo
        if [[ $limit_bandwidth == "yes" ]]; then
            cat << EOF || return 1
bandwidth:
  up: ${bandwidth_value} mbps
  down: ${bandwidth_value} mbps

EOF
        fi
        echo "masquerade:"
        if [[ $masq_type == "proxy" ]]; then
            cat << EOF || return 1
  type: proxy
  proxy:
    url: https://$proxysite
    rewriteHost: true
EOF
        else
            cat << 'EOF' || return 1
  type: string
  string:
    content: |
      <!doctype html>
      <html lang="en">
      <head>
        <meta charset="utf-8" />
        <meta name="viewport" content="width=device-width,initial-scale=1" />
        <title>403 Forbidden</title>
        <style>
          body{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:radial-gradient(circle at 20% 20%,#1e293b 0,#0b1220 45%,#060b16 100%);font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif;color:#e5e7eb}
          .card{width:min(92vw,760px);background:rgba(15,23,42,.88);border:1px solid rgba(148,163,184,.25);border-radius:18px;padding:34px 30px;box-shadow:0 18px 50px rgba(2,6,23,.55)}
          h1{margin:0 0 14px;font-size:40px;letter-spacing:.02em}
          p{margin:0 0 10px;line-height:1.75;color:#cbd5e1}
          .tag{display:inline-block;margin-top:6px;padding:7px 12px;border-radius:999px;border:1px solid rgba(148,163,184,.35);background:#0a1222;color:#93c5fd;font:600 12px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
          hr{margin:24px 0;border:0;border-top:1px solid rgba(148,163,184,.22)}
          .foot{color:#94a3b8;font-size:14px}
        </style>
      </head>
      <body>
        <main class="card">
          <h1>403 Forbidden</h1>
          <p>Access to this private service is denied.</p>
          <p>Please contact the system administrator if you believe this is unexpected.</p>
          <span class="tag">Request-ID: 403-NGX-PRIVATE</span>
          <hr />
          <div class="foot">nginx/1.25.5 (private gateway)</div>
        </main>
      </body>
      </html>
    headers:
      Content-Type: text/html; charset=utf-8
      Server: nginx
    statusCode: 403
EOF
        fi
    }
}

generate_config(){
    local tmp="$HY_CONF.tmp"
    if [[ $auth_managed != yes && -e $PANEL_DIR/auth.enabled && ${leaving_auth:-no} != yes ]]; then
        red '设备密码已由面板管理，拒绝覆盖认证配置' >&2
        return 1
    fi
    mkdir -p "$HY_DIR" || return 1
    (umask 077; render_config > "$tmp") || return 1
    mv -f "$tmp" "$HY_CONF" || return 1
    save_state || return 1
    fix_permissions
}

panel_device_password(){
    local password
    password=$(runuser -u hy2-panel -- "$PANEL_BIN" "$1") || return 1
    is_valid_password "$password" || return 1
    printf '%s' "$password"
}

generate_client_config(){
    local auth_pwd="$auth_pwd"
    local server_port_string last_ip insecure_bool transport_yaml="" transport_json="" encoded_pwd encoded_sni
    client_yaml_output="" client_json_output="" client_url_output="" client_official_url_output="" clash_line_output="" qr_text_output=""
    if [[ $auth_managed == yes && -z $auth_pwd ]]; then
        auth_pwd=$(panel_device_password export-default) || { red '默认密码不可用，请在面板选择启用的设备分享' >&2; return 1; }
    fi
    pin_sha256=$(cert_pin) || { red "无法读取证书 SHA256，已停止生成节点" >&2; return 1; }
    if ! realip; then
        yellow "获取公网 IP 失败，分享链接中使用 YOUR_SERVER_IP 占位"
        ip="YOUR_SERVER_IP"
    fi
    server_port_string=$(port_display)
    if [[ $ip == *:* ]]; then last_ip="[$ip]"; else last_ip="$ip"; fi
    if [[ $insecure == 1 ]]; then insecure_bool="true"; else insecure_bool="false"; fi

    if is_range_mode; then
        transport_yaml=$'\n\ntransport:\n  udp:\n    hopInterval: '"${hop_interval}s"
        transport_json=$',\n  "transport": {\n    "udp": {\n      "hopInterval": "'"${hop_interval}s"$'"\n    }\n  }'
    fi

    client_yaml_output="server: \"$last_ip:$server_port_string\"

auth: \"$auth_pwd\"

tls:
  sni: \"$hy_domain\"
  insecure: $insecure_bool
  pinSHA256: \"$pin_sha256\"

quic:
  initStreamReceiveWindow: 16777216
  maxStreamReceiveWindow: 16777216
  initConnReceiveWindow: 33554432
  maxConnReceiveWindow: 33554432

fastOpen: true

socks5:
  listen: 127.0.0.1:5678${transport_yaml}"

    client_json_output="{
  \"server\": \"$last_ip:$server_port_string\",
  \"auth\": \"$auth_pwd\",
  \"tls\": {
    \"sni\": \"$hy_domain\",
    \"insecure\": $insecure_bool,
    \"pinSHA256\": \"$pin_sha256\"
  },
  \"quic\": {
    \"initStreamReceiveWindow\": 16777216,
    \"maxStreamReceiveWindow\": 16777216,
    \"initConnReceiveWindow\": 33554432,
    \"maxConnReceiveWindow\": 33554432
  },
  \"socks5\": {
    \"listen\": \"127.0.0.1:5678\"
  }${transport_json}
}"

    encoded_pwd=$(urlencode "$auth_pwd")
    encoded_sni=$(urlencode "$hy_domain")
    # 兼容链接使用纯数字端口 + mport，避免部分客户端把端口范围当作非法 URI 端口；
    # 官方链接保留 Hysteria 2 原生多端口地址格式。
    local query="insecure=$insecure&sni=$encoded_sni&pinSHA256=$pin_sha256" mport="" clash_ports=""
    if is_range_mode; then
        mport="mport=$server_port_string&"
        clash_ports=" ports: \"$server_port_string\", hop-interval: $hop_interval,"
    fi
    client_url_output="hy2://${encoded_pwd}@${last_ip}:${port}/?${mport}${query}#Hysteria2"
    client_official_url_output="hysteria2://${encoded_pwd}@${last_ip}:${server_port_string}/?${query}#Hysteria2"
    clash_line_output="- {name: \"Hysteria2\", type: hysteria2, server: \"$ip\", port: $port,$clash_ports password: \"$auth_pwd\", sni: \"$hy_domain\", skip-cert-verify: $insecure_bool, fingerprint: \"$pin_sha256\", udp: true}"
    if command -v qrencode >/dev/null 2>&1; then
        qr_text_output=$(printf '%s' "$client_url_output" | qrencode -t ANSIUTF8) || qr_text_output=""
    fi
}

print_client_config(){
    yellow "证书 pinSHA256：$pin_sha256（导入后请确认客户端支持并保留此指纹）"
    yellow "Hysteria 2 客户端 YAML 配置如下"
    red "$client_yaml_output"
    yellow "Hysteria 2 客户端 JSON 配置如下"
    red "$client_json_output"
    yellow "Hysteria 2 兼容节点分享链接（推荐导入 NekoBox 等客户端）如下"
    red "$client_url_output"
    if [[ $client_official_url_output != "$client_url_output" ]]; then
        yellow "Hysteria 2 官方原生链接如下"
        red "$client_official_url_output"
    fi
    yellow "Clash Verge YAML 单行节点（粘贴到 proxies: 下）如下"
    red "$clash_line_output"
    if [[ -n $qr_text_output ]]; then
        yellow "NekoBox 扫码二维码（终端预览）如下"
        echo "$qr_text_output"
    fi
}

# ============================================================================
# 系统集成：二进制、服务、sysctl、ufw、hy2 命令
# ============================================================================

get_hysteria_latest_version(){
    local v
    # 先走 releases/latest 的 302 跳转，不受 GitHub API 限流影响
    v=$(curl -fsSLI -o /dev/null -w '%{url_effective}' -m 15 "https://github.com/apernet/hysteria/releases/latest" 2>/dev/null \
        | sed -n 's#.*/tag/app/\(v[^/?]*\)$#\1#p')
    if [[ -z $v ]]; then
        v=$(curl -fsSL -m 15 "https://api.github.com/repos/apernet/hysteria/releases/latest" 2>/dev/null \
            | grep -m1 '"tag_name"' | sed -E 's/.*"app\/([^"]+)".*/\1/')
    fi
    echo "$v"
}

hy_arch(){
    [[ $(uname -m) =~ ^(x86_64|amd64)$ && $(dpkg --print-architecture) == amd64 ]] || return 1
    echo amd64
}

verify_sha256(){
    local expected actual
    expected=$(awk -v f="$3" 'NF==2 {n=split($2,a,"/"); if (a[n]==f) print $1}' <<< "$2") || return 1
    [[ $expected =~ ^[a-fA-F0-9]{64}$ ]] || return 1
    actual=$(sha256sum "$1") || return 1
    [[ ${actual%% *} == "${expected,,}" ]]
}

download_release(){
    local dest=$1 base=$2 asset=$3 manifest=$4 hashes
    if ! hashes=$(curl --proto '=https' -fsSL -m 30 "$base/$manifest") ||
       ! curl --proto '=https' -fsSL -m 300 -o "$dest" "$base/$asset" ||
       ! verify_sha256 "$dest" "$hashes" "$asset"; then
        red "下载或 SHA256 校验失败，未安装 $asset"
        return 1
    fi
    chmod 755 "$dest"
}

install_hysteria_binary(){
    local arch version base tmp_bin
    if ! arch=$(hy_arch); then
        red "不支持的 CPU 架构：$(uname -m)"
        return 1
    fi
    version=$(get_hysteria_latest_version)
    if [[ ! $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        red "获取 Hysteria 最新版本失败，请检查服务器到 GitHub 的网络"
        return 1
    fi

    base="https://github.com/apernet/hysteria/releases/download/app/${version}"
    tmp_bin=$(mktemp "$HY_BIN.XXXXXX") || return 1
    yellow "正在下载 Hysteria 2 ${version}（linux-${arch}）"
    if ! download_release "$tmp_bin" "$base" "hysteria-linux-${arch}" hashes.txt ||
       ! "$tmp_bin" version >/dev/null 2>&1 || ! mv -f "$tmp_bin" "$HY_BIN"; then
        rm -f "$tmp_bin"
        red "无法安装 Hysteria 2 二进制"
        return 1
    fi
    green "已安装 Hysteria 2 ${version}"
}

update_core(){
    local dir active=0
    [[ -x $HY_BIN && -f $HY_CONF ]] || { red "请先安装 Hysteria 2"; return 1; }
    service_active && active=1
    dir=$(mktemp -d "$HY_BIN.XXXXXX") || return 1
    if ! ln "$HY_BIN" "$dir/previous" || ! install_hysteria_binary; then
        rm -rf "$dir"
        return 1
    fi
    if (( active )) && ! restart_service; then
        red "新内核启动失败，正在回滚"
        mv -f "$dir/previous" "$HY_BIN" && restart_service
        rmdir "$dir"
        return 1
    fi
    rm -rf "$dir"
}

install_hysteria_service(){
    # CAP_NET_ADMIN：内置端口跳跃需要写 nftables/iptables 规则
    # CAP_NET_RAW：iptables 回退路径需要
    cat > "$HY_UNIT" << EOF || return 1
[Unit]
Description=Hysteria 2 Server Service
Documentation=https://v2.hysteria.network/
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=$HY_HOME
User=$HY_USER
Group=$HY_USER
Environment=HYSTERIA_LOG_LEVEL=info
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_BIND_SERVICE CAP_NET_RAW
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE CAP_NET_RAW
NoNewPrivileges=true
ExecStart=$HY_BIN server -c $HY_CONF
Restart=on-failure
RestartSec=5s
LimitNOFILE=1048576

[Install]
WantedBy=multi-user.target
EOF
    chmod 644 "$HY_UNIT" && systemctl daemon-reload
}

apply_sysctl(){
    cat > "$HY_SYSCTL" << EOF
# Hysteria 2 / QUIC UDP 缓冲区（由 hy2 管理脚本写入）
net.core.rmem_max = $UDP_BUF_SIZE
net.core.wmem_max = $UDP_BUF_SIZE
EOF
    if sysctl -q -p "$HY_SYSCTL" >/dev/null 2>&1; then
        green "已调优 UDP 缓冲区（rmem/wmem_max = 16MB）"
    else
        yellow "UDP 缓冲区调优未生效（容器类 VPS 常见，不影响使用）"
    fi
}

ufw_active(){ command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q "^Status: active"; }

ufw_remove_rule(){
    if [[ -n $ufw_rule ]] && command -v ufw >/dev/null 2>&1; then
        ufw delete allow "$ufw_rule" >/dev/null 2>&1
    fi
    ufw_rule=""
}

ufw_apply_rule(){
    ufw_remove_rule
    ufw_active || return 0
    if is_range_mode; then ufw_rule="${firstport}:${endport}/udp"; else ufw_rule="${port}/udp"; fi
    if ufw allow "$ufw_rule" >/dev/null 2>&1; then
        green "已在 ufw 放行 $ufw_rule"
    else
        yellow "ufw 放行 $ufw_rule 失败，请手动检查"
        ufw_rule=""
    fi
}

install_hy2_command(){
    local src="" tmp
    if [[ -n ${BASH_SOURCE[0]:-} && -f ${BASH_SOURCE[0]} && -s ${BASH_SOURCE[0]} ]]; then
        src="${BASH_SOURCE[0]}"
    fi
    [[ $src == /dev/fd/* || $src == /proc/*/fd/* ]] && src=""
    tmp=$(mktemp "$HY2_CMD.XXXXXX") || return 1
    if [[ -n $src ]]; then
        cat "$src" > "$tmp" || { rm -f "$tmp"; return 1; }
    else
        if ! download_release "$tmp" "$PANEL_RELEASE" Hy2Installer.sh Hy2Installer.sh.sha256; then
            rm -f "$tmp"
            return 1
        fi
    fi
    if ! bash -n "$tmp" || ! chown root:root "$tmp" || ! chmod 755 "$tmp" || ! mv -fT "$tmp" "$HY2_CMD"; then
        rm -f "$tmp"
        return 1
    fi
}

# ============================================================================
# 可选个人面板：Web 进程不拥有节点配置或管理脚本的写权限。
# ============================================================================

change_stats(){
    local dir active=0
    [[ -f $HY_CONF && ! -L $HY_CONF ]] || { red "拒绝替换非普通配置文件"; return 1; }
    service_active && active=1
    dir=$(mktemp -d "$HY_DIR/.stats.XXXXXX") || return 1
    if ! ln "$HY_CONF" "$dir/previous" || ! cp -p "$HY_CONF" "$dir/config" ||
       ! stats_config "$1" > "$dir/config" || ! chmod o-rwx "$dir/config" || ! mv -f "$dir/config" "$HY_CONF"; then
        rm -rf "$dir"
        return 1
    fi
    if (( active )) && ! restart_service; then
        red "统计设置未生效，正在恢复原配置"
        mv -f "$dir/previous" "$HY_CONF" && restart_service
        rmdir "$dir"
        return 1
    fi
    rm -rf "$dir"
}

panel_installed(){
    [[ -f $PANEL_DIR/panel.env && -x $PANEL_BIN ]] || { red "请先运行 hy2 panel install"; return 1; }
}

cluster_identity(){ [[ -e $PANEL_DATA/cluster/identity.json || -L $PANEL_DATA/cluster/identity.json ]]; }
cluster_pending(){ [[ -e $PANEL_DATA/cluster/pending.json || -L $PANEL_DATA/cluster/pending.json ]]; }
cluster_enabled(){ cluster_identity || cluster_pending; }

cluster_recovery_notice(){
    red '加入结果尚未确认，已保留本机密钥。请运行 hy2 cluster recover；仅在确认控制端没有登记本机后，才可运行 hy2 cluster leave。'
}

# A proxied voter depends on the panel listener even while another voter leads.
cluster_guard_origin(){
    local origin
    if cluster_pending; then cluster_recovery_notice; return 1; fi
    cluster_identity || return 0
    if ! origin=$(HY2_CLUSTER_DIR="$PANEL_DATA/cluster" runuser -u hy2-panel -- "$PANEL_BIN" cluster origin); then
        red '无法读取集群入口，请检查集群身份和面板版本。'; return 1
    fi
    # A fresh join may still need to authorize its existing Tunnel for Web.
    if [[ -z ${HY2_TUNNEL_HOST:-} && -n ${1:-} && $origin == "https://${1:-}" ]]; then return 0; fi
    if [[ -n $origin ]]; then
        red "本机候选入口 $origin 依赖当前监听和域名。请先在控制端移除本机并执行 hy2 cluster leave，再更改设置。"
        return 1
    fi
}

cluster_access_permissions(){
    local file="$PANEL_DIR/cluster-access.json"
    [[ -e $file || -L $file ]] || return 0
    if [[ ! -f $file || -L $file || $(stat -c %h -- "$file") != 1 ]] ||
       ! chown root:hy2-panel "$file" || ! chmod 640 "$file"; then
        red "请检查 $file，应为 root:hy2-panel 所有、权限 640 的普通文件。"; return 1
    fi
}

require_standalone(){
    if cluster_identity; then
        red '本机仍在集群中，请先在控制端移除成员，再在本机运行 hy2 cluster leave。'
        return 1
    elif cluster_pending; then
        cluster_recovery_notice
        return 1
    fi
}

panel_info() (
    local HY2_LISTEN HY2_TLS HY2_HOST HY2_TUNNEL_HOST='' HY2_IP_HOSTS=0 HY2_PROTOCOL=auto port_number pin scheme=http
    panel_installed || exit 1
    # shellcheck source=/dev/null
    . "$PANEL_DIR/panel.env" || exit 1
    port_number=${HY2_LISTEN##*:}
    if [[ $HY2_TLS == 1 ]]; then scheme=https; fi
    if cluster_enabled; then
        yellow '集群模式：以下为本机 Web 设置，仅本机成为控制端且有多数票时可访问。查看角色：hy2 cluster status'
    fi
    echo "面板监听：$HY2_LISTEN (TCP)    协议：${scheme^^}（设置：$HY2_PROTOCOL）"
    green "面板：$scheme://$HY2_HOST:$port_number/"
    if [[ $HY2_IP_HOSTS == 1 ]]; then
        echo "监听全部 IPv4 网卡，可使用服务器实际可达的 IPv4 地址访问。"
    fi
    if [[ $HY2_TLS == 1 ]]; then
        pin=$(cert_pin "$PANEL_DIR/panel.crt") || { red "无法读取面板证书"; exit 1; }
        yellow "面板证书 SHA256：$pin（自签证书请先核对指纹，再登录）"
    fi
    if [[ $HY2_LISTEN != 127.0.0.1:* ]]; then
        if [[ $HY2_TLS == 0 ]]; then panel_warn_http; fi
        echo "请检查防火墙及安全组 TCP $port_number，建议仅放行自己的 IP。"
    else
        echo "在电脑运行：ssh -N -L $port_number:127.0.0.1:$port_number 用户名@服务器地址"
        if [[ -n $HY2_TUNNEL_HOST ]]; then
            green "Cloudflare Tunnel：https://$HY2_TUNNEL_HOST/"
            echo "cloudflared 回源 $scheme://127.0.0.1:$port_number，保留原始 Host、CF-Connecting-IP 和 X-Forwarded-Proto。"
            if [[ $HY2_TLS == 1 ]]; then echo '请为 cloudflared 配置回源证书信任和匹配的证书名称。'; fi
            echo '取消域名授权：hy2 panel tunnel off'
        fi
    fi
    echo "调整面板监听：hy2 panel listen    重置面板密码：hy2 panel reset"
)

panel_ipv4(){
    local octet='(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5])'
    [[ $1 =~ ^$octet(\.$octet){3}$ ]]
}

panel_warn_http(){
    yellow '非本机 HTTP 会明文传输管理密码和会话，请仅在受信任的网络中使用。'
}

panel_choose_listener(){
    local current=${HY2_LISTEN:-127.0.0.1:8443}
    read_input_with_default p '监听端口（TCP）' "${current##*:}" || return 1
    if [[ ! $p =~ ^[1-9][0-9]{3,4}$ ]] || (( p < 1024 || p > 65535 || p == 19998 || p == 19999 )); then
        red '端口范围为 1024–65535，19998 和 19999 已保留'; return 1
    fi
    read_input_with_default listen '监听范围（1 仅本机 / 2 所有网卡 / 指定本机 IPv4）' "${current%:*}" || return 1
    case $listen in
        1) listen=127.0.0.1 ;;
        2) listen=0.0.0.0 ;;
    esac
    panel_ipv4 "$listen" || { red '请填 1、2 或本机网卡的 IPv4 地址'; return 1; }
    read_input_with_default protocol '面板协议（1 自动 / 2 HTTP / 3 HTTPS）' "${HY2_PROTOCOL:-auto}" || return 1
    case ${protocol,,} in
        1|auto) protocol=auto ;;
        2|http) protocol=http ;;
        3|https) protocol=https ;;
        *) red '请填 1、2、3 或 auto、http、https'; return 1 ;;
    esac
    if [[ $listen != 127.0.0.1 ]]; then
        if [[ $protocol == http ]]; then panel_warn_http; fi
        yellow "请在防火墙和安全组中将 TCP $p 限制为仅允许可信来源访问。"
    fi
}

# Prefer a previous address on a port-only edit. Discover a useful address
# for a wildcard socket, with no dependency on the external lookup succeeding.
panel_address(){
    local addr
    if [[ $listen != 0.0.0.0 ]]; then echo "$listen"; return; fi
    if [[ ${HY2_LISTEN:-} == 0.0.0.0:* ]] && panel_ipv4 "${HY2_HOST:-}" && [[ $HY2_HOST != 0.0.0.0 ]]; then
        echo "$HY2_HOST"; return
    fi
    addr=$(curl -q -4fsS --max-time 4 https://api.ipify.org 2>/dev/null) || addr=''
    if ! panel_ipv4 "$addr" || [[ $addr == 0.0.0.0 ]]; then
        addr=$(ip -o -4 addr show scope global | awk 'NR==1 {split($4,a,"/");print a[1]}')
    fi
    if panel_ipv4 "$addr" && [[ $addr != 0.0.0.0 ]]; then echo "$addr"; else echo 127.0.0.1; fi
}

panel_check_listener_port(){
    local sockets pid='' line voter_port
    if cluster_identity; then
        if ! voter_port=$(HY2_CLUSTER_DIR="$PANEL_DATA/cluster" runuser -u hy2-panel -- "$PANEL_BIN" cluster port) ||
           [[ ! $voter_port =~ ^(0|[1-9][0-9]{0,4})$ ]] || (( voter_port > 65535 )); then
            red '无法读取本机集群端口，请检查集群身份和面板版本。'; return 1
        fi
        if [[ $p == "$voter_port" ]]; then red "TCP 端口 $p 已用于集群通信，请选择其他面板端口。"; return 1; fi
    elif cluster_pending; then
        cluster_recovery_notice
        return 1
    fi
    if [[ $listen != 0.0.0.0 && $listen != 127.0.0.1 ]] &&
       ! ip -o -4 addr show | awk -v ip="$listen" 'split($4,a,"/") && a[1]==ip {ok=1} END {exit !ok}'; then
        red '请输入已配置在本机网卡上的 IPv4 地址'; return 1
    fi
    sockets=$(ss -Hltpn "sport = :$p") || return 1
    [[ -n $sockets ]] || return 0
    if [[ -f $PANEL_DIR/panel.env ]]; then pid=$(systemctl show -p MainPID --value hy2-panel) || return 1; fi
    while IFS= read -r line; do
        if [[ ! $pid =~ ^[1-9][0-9]*$ || $line != *"pid=$pid,"* ]] ||
           { cluster_enabled && [[ $p != "${HY2_LISTEN##*:}" ]]; }; then
            red "面板 TCP 端口 $p 已被占用"; return 1
        fi
    done <<< "$sockets"
}

panel_renewal_hook(){
    cat <<'HOOK'
#!/bin/sh
set -eu
case "$RENEWED_LINEAGE" in /etc/letsencrypt/live/hy2-panel*) ;; *) exit 0 ;; esac
grep -Fxq "HY2_ACME_NAME=${RENEWED_LINEAGE##*/}" /etc/hy2-panel/panel.env || exit 0
exec 9>/run/hy2-config.lock
flock -w 30 9 || exit 1
cd /etc/hy2-panel
grep -Fxq "HY2_ACME_NAME=${RENEWED_LINEAGE##*/}" panel.env || exit 0
install -m 640 -g hy2-panel "$RENEWED_LINEAGE/fullchain.pem" panel.crt.new
install -m 640 -g hy2-panel "$RENEWED_LINEAGE/privkey.pem" panel.key.new
mv -f panel.crt.new panel.crt
mv -f panel.key.new panel.key
systemctl try-restart hy2-panel.service
HOOK
}

# Retire only certificates associated with a recognized panel deploy hook.
panel_acme_name() (
    local HY2_ACME_NAME='' legacy=f30d60a58b55e703fcc01b3acdfcc5b40f104015547b1a7c30c28b8d7753ccf2
    [[ -e $PANEL_HOOK || -L $PANEL_HOOK ]] || exit 0
    [[ -f $PANEL_HOOK && ! -L $PANEL_HOOK && -f $PANEL_DIR/panel.env ]] || exit 1
    # shellcheck source=/dev/null
    . "$PANEL_DIR/panel.env" || exit 1
    [[ ( $HY2_TLS == 1 || ${HY2_PROTOCOL:-} == http ) && ! $HY2_HOST =~ ^[0-9.]+$ ]] || exit 1
    if [[ $(sha256sum "$PANEL_HOOK") == "$legacy  $PANEL_HOOK" ]]; then
        echo hy2-panel
    elif [[ $HY2_ACME_NAME =~ ^hy2-panel(-[a-f0-9]{12})?$ ]] && cmp -s "$PANEL_HOOK" <(panel_renewal_hook); then
        echo "$HY2_ACME_NAME"
    else exit 1; fi
)

panel_drop_acme(){
    [[ -n $1 ]] || return 0
    certbot delete -n --cert-name "$1" || yellow "请检查 Certbot 的 $1 证书"
}

panel_cleanup_listener(){
    local name
    name=$(panel_acme_name) || { yellow "保留无法识别的续期脚本 $PANEL_HOOK，请手动核对"; return 0; }
    [[ -z $name ]] || { rm -f -- "$PANEL_HOOK" && panel_drop_acme "$name"; }
}

# A listener change never issues or revokes a domain certificate. Keep the
# existing domain and renewal hook even if the bind address becomes local.
panel_prepare_listener() (
    local tmp path running=no edited=no changed=no pid host tls=1
    local files=("$PANEL_DIR/panel.env" "$PANEL_DIR/panel.crt" "$PANEL_DIR/panel.key")
    umask 077
    for path in "${files[@]}"; do
        [[ ! -L $path && ( ! -e $path || -f $path ) ]] || exit 1
    done
    if [[ -f $PANEL_DIR/panel.env ]]; then
        edited=yes
        if systemctl is-active --quiet hy2-panel; then running=yes; fi
    fi
    tmp=$(mktemp -d "$PANEL_DIR/.listener.XXXXXX") || exit 1
    # shellcheck disable=SC2329
    restore_listener(){
        trap - EXIT INT TERM
        if [[ $changed == yes ]]; then
            for path in "${files[@]}"; do
                if [[ -e $tmp/old/${path##*/} ]]; then
                    cp -p -- "$tmp/old/${path##*/}" "$path" || { red "恢复失败，原文件在 $tmp/old"; exit 1; }
                else rm -f -- "$path" || exit 1; fi
            done
            if [[ $running == yes ]]; then
                systemctl restart hy2-panel || red '原配置已恢复，面板启动失败，请检查 journalctl -u hy2-panel'
            fi
            red '未能应用监听设置，已恢复原配置'
        fi
        rm -rf -- "$tmp"
        exit 1
    }
    trap restore_listener EXIT
    trap 'exit 1' INT TERM
    mkdir "$tmp/old" || exit 1
    for path in "${files[@]}"; do
        [[ ! -e $path ]] || cp -p -- "$path" "$tmp/old/" || exit 1
    done
    if [[ $edited == yes ]]; then
        # Keep ACME metadata and any unrelated environment settings.
        sed -E '/^HY2_(LISTEN|PROTOCOL|TLS|HOST|IP_HOSTS|TUNNEL_HOST)=/d' \
            "$PANEL_DIR/panel.env" > "$tmp/panel.env" || exit 1
    fi
    if [[ $protocol == http ]]; then tls=0; fi
    if [[ $edited == yes && -n ${HY2_HOST:-} ]] && ! panel_ipv4 "$HY2_HOST"; then
        # Legacy domains default to HTTPS even when only listening locally.
        host=$HY2_HOST
        if [[ $tls == 1 && ( ! -s $PANEL_DIR/panel.crt || ! -s $PANEL_DIR/panel.key ) ]]; then
            red '原面板域名证书或密钥缺失'; exit 1
        fi
    else
        host=$(panel_address) || exit 1
        if [[ $protocol == auto && $listen == 127.0.0.1 ]]; then tls=0; fi
        if [[ $tls == 1 ]] && { [[ ! -s $PANEL_DIR/panel.key || ! -s $PANEL_DIR/panel.crt ]] ||
            ! openssl verify -trusted "$PANEL_DIR/panel.crt" -verify_ip "$host" "$PANEL_DIR/panel.crt" >/dev/null 2>&1 ||
            ! cmp -s <(openssl x509 -in "$PANEL_DIR/panel.crt" -pubkey -noout) <(openssl pkey -in "$PANEL_DIR/panel.key" -passin pass: -pubout); }; then
            PANEL_DIR="$tmp" panel_self_signed "$host" || { red '面板自签证书生成失败'; exit 1; }
        fi
        if [[ $listen == 0.0.0.0 ]]; then echo 'HY2_IP_HOSTS=1' >> "$tmp/panel.env" || exit 1; fi
    fi
    printf 'HY2_LISTEN=%s:%s\nHY2_TLS=%s\nHY2_HOST=%s\nHY2_PROTOCOL=%s\n' \
        "$listen" "$p" "$tls" "$host" "$protocol" >> "$tmp/panel.env" || exit 1
    if [[ $listen == 127.0.0.1 && -n ${HY2_TUNNEL_HOST:-} ]]; then
        printf 'HY2_TUNNEL_HOST=%s\n' "$HY2_TUNNEL_HOST" >> "$tmp/panel.env" || exit 1
    fi
    chown root:hy2-panel "$tmp"/panel.* && chmod 640 "$tmp"/panel.* || exit 1
    changed=yes
    mv -f -- "$tmp"/panel.* "$PANEL_DIR/" || exit 1
    if [[ $running == yes ]]; then
        systemctl restart hy2-panel && sleep 2 && systemctl is-active --quiet hy2-panel || exit 1
        # Only proxy voters always bind the panel socket; others need quorum first.
        if ! cluster_enabled; then
            pid=$(systemctl show -p MainPID --value hy2-panel) || exit 1
            [[ $pid =~ ^[1-9][0-9]*$ && $(ss -Hltpn "sport = :$p") == *"pid=$pid,"* ]] || exit 1
        fi
    elif [[ $edited == yes ]]; then yellow '面板原先已停止，本次只保存设置。'; fi
    trap - EXIT INT TERM
    rm -rf -- "$tmp"
)

panel_listen() (
    local HY2_LISTEN HY2_HOST HY2_TUNNEL_HOST='' HY2_PROTOCOL=auto p listen protocol
    panel_installed || exit 1
    if systemctl is-active --quiet hy2-panel-upgrade; then red '面板正在更新，请稍后再试'; exit 1; fi
    # shellcheck source=/dev/null
    . "$PANEL_DIR/panel.env" || exit 1
    echo "当前监听 $HY2_LISTEN"
    panel_choose_listener && panel_check_listener_port || exit 1
    if [[ $listen:$p == "$HY2_LISTEN" && $protocol == "$HY2_PROTOCOL" ]]; then green '监听设置未变化'; exit 0; fi
    cluster_guard_origin || exit 1
    echo "新监听 $listen:$p，协议 $protocol。运行中的 Web 面板将重启，需要重新登录。"
    if [[ -n $HY2_TUNNEL_HOST && $listen != 127.0.0.1 ]]; then
        yellow '切换到非本机监听将取消 Cloudflare Tunnel 域名授权。'
    fi
    panel_prepare_listener && panel_info
)

panel_domain(){
    local LC_ALL=C label='[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?'
    [[ ${#1} -le 253 && $1 =~ ^$label(\.$label)+$ && ${1##*.} =~ [a-zA-Z] ]]
}

panel_tunnel() (
    local LC_ALL=C HY2_LISTEN HY2_HOST HY2_TUNNEL_HOST='' HY2_PROTOCOL=auto p listen=127.0.0.1 domain
    [[ $# == 1 ]] || { red '用法：hy2 panel tunnel <完整域名|off>'; exit 1; }
    domain=${1,,}
    if [[ $domain == off ]]; then domain=''
    elif ! panel_domain "$domain"; then
        red '请填写完整域名，例如 panel.example.com，勿带协议、端口或路径。'; exit 1
    fi
    panel_installed || exit 1
    if systemctl is-active --quiet hy2-panel-upgrade; then red '面板正在更新，请稍后再试'; exit 1; fi
    # shellcheck source=/dev/null
    . "$PANEL_DIR/panel.env" || exit 1
    if [[ $HY2_LISTEN != 127.0.0.1:* ]]; then
        red 'Cloudflare Tunnel 仅支持监听 127.0.0.1 的面板。'; exit 1
    fi
    if [[ $domain != "$HY2_TUNNEL_HOST" ]]; then
        cluster_guard_origin "$domain" || exit 1
        p=${HY2_LISTEN##*:}
        HY2_TUNNEL_HOST=$domain
        protocol=$HY2_PROTOCOL panel_prepare_listener || exit 1
        green '域名设置已保存。'
    fi
    panel_info
)

panel_password(){
    local password repeat generated=0
    password=''
    if [[ ${1:-} != generate ]]; then
        IFS= read -rs -p '设置面板独立密码（12–128 字节，回车随机生成）: ' password || return 1
        echo
    fi
    if [[ -z $password ]]; then
        password=$(openssl rand -hex 16) || return 1
        generated=1
    else
        IFS= read -rs -p '请再次输入面板密码: ' repeat || return 1
        echo
        [[ $password == "$repeat" ]] || { red "两次密码不一致"; return 1; }
    fi
    printf '%s\n' "$password" | runuser -u hy2-panel -- "$PANEL_BIN" password || return 1
    if [[ ${1:-} == generate ]]; then initial_password=$password
    elif (( generated )); then yellow "面板密码（仅显示一次）：$password"; fi
}

panel_self_signed(){
    local octet='(0|[1-9][0-9]{0,2})'
    [[ $1 =~ ^$octet(\.$octet){3}$ ]] || return 1
    openssl req -new -x509 -nodes -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
        -days 365 -subj "/CN=$1" -addext "subjectAltName=IP:$1" \
        -keyout "$PANEL_DIR/panel.key" -out "$PANEL_DIR/panel.crt" 2>/dev/null &&
        openssl x509 -in "$PANEL_DIR/panel.crt" -checkip "$1" -noout >/dev/null
}

# 面板认证使用独立的 socket 单元。面板重启时 systemd 继续持有监听端口。
panel_auth_check(){
    systemctl is-active --quiet hy2-auth.socket && runuser -u hy2-panel -- "$PANEL_BIN" check-auth
}

panel_auth_install(){
    umask 077
    openssl rand -hex 32 > "$PANEL_DIR/auth.secret" && openssl rand 32 > "$PANEL_DIR/devices.key" || return 1
    chown root:hy2-panel "$PANEL_DIR/auth.secret" "$PANEL_DIR/devices.key" &&
        chmod 640 "$PANEL_DIR/auth.secret" "$PANEL_DIR/devices.key" || return 1
    printf '%s\n' "$auth_pwd" | runuser -u hy2-panel -- "$PANEL_BIN" init-devices || return 1
    cat > "$AUTH_SOCKET" <<'EOF' || return 1
[Unit]
Description=Hysteria 2 local authentication socket

[Socket]
ListenStream=127.0.0.1:19998
Accept=no

[Install]
WantedBy=sockets.target
EOF
    cat > "$AUTH_UNIT" <<EOF || return 1
[Unit]
Description=Hysteria 2 credential verification
Requires=hy2-auth.socket
After=hy2-auth.socket

[Service]
User=hy2-panel
Group=hy2-panel
ExecStart=$PANEL_BIN authenticate
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
PrivateDevices=true
ProtectHome=true
ProtectSystem=strict
RestrictAddressFamilies=AF_INET AF_UNIX
Restart=on-failure
RestartSec=2
EOF
    [[ -d $(dirname "$AUTH_DROPIN") ]] || install -d -m 755 "$(dirname "$AUTH_DROPIN")" || return 1
    cat > "$AUTH_DROPIN" <<'EOF' || return 1
[Unit]
Requires=hy2-auth.socket
After=hy2-auth.socket
EOF
    chmod 644 "$AUTH_UNIT" "$AUTH_SOCKET" "$AUTH_DROPIN" && systemctl daemon-reload &&
        systemctl enable --now hy2-auth.socket && panel_auth_check
}

panel_auth_cleanup(){
    # Remove Requires before stopping the socket so systemd leaves HY2 running.
    rm -f -- "$AUTH_DROPIN" && systemctl daemon-reload || return 1
    systemctl disable --now hy2-auth.socket >/dev/null 2>&1
    systemctl stop hy2-auth.service >/dev/null 2>&1
    rm -f -- "$AUTH_UNIT" "$AUTH_SOCKET" "$PANEL_DIR/auth.secret" "$PANEL_DIR/devices.key" \
        "$PANEL_DIR/auth.enabled" "$PANEL_DATA/devices.bin" && systemctl daemon-reload
}

panel_auth_paths_free(){
    local path
    for path in "$AUTH_UNIT" "$AUTH_SOCKET" "$AUTH_DROPIN" /{run,lib,usr/lib,usr/local/lib}/systemd/system/hy2-auth.{service,socket} "$PANEL_DIR/auth.secret" \
        "$PANEL_DIR/devices.key" "$PANEL_DIR/auth.enabled" "$PANEL_DATA/devices.bin"; do
        if [[ -e $path || -L $path ]]; then red "已有认证文件 $path，未覆盖" >&2; return 1; fi
    done
    return 0
}

panel_auth_switch() (
    local target=$1 previous was_active=no path leaving_auth=no attempted=no
    panel_installed && require_installed || exit 1
    [[ -f $HY_CONF && ! -L $HY_CONF && -f $HY_ENV && ! -L $HY_ENV ]] || exit 1
    if ! cmp -s "$HY_CONF" <(render_config); then
        red '当前节点配置与脚本不一致，未替换认证设置' >&2
        exit 18
    fi
    if [[ $target == yes ]]; then
        [[ $auth_managed == no ]] && is_valid_password "$auth_pwd" || exit 1
        panel_auth_paths_free || exit 1
    else
        [[ $auth_managed == yes ]] || exit 1
        leaving_auth=yes
    fi
    service_active && was_active=yes
    previous=$(mktemp -d "$HY_DIR/.auth.XXXXXX") || exit 1
    cp -p "$HY_CONF" "$HY_ENV" "$previous/" || { rm -rf -- "$previous"; exit 1; }
    rollback_auth(){
        trap - EXIT INT TERM
        mv -f "$previous/config.yaml" "$HY_CONF" && mv -f "$previous/hy2.env" "$HY_ENV" || exit 14
        if [[ $target == yes ]]; then panel_auth_cleanup || exit 14; fi
        if [[ $attempted == yes ]]; then restart_service || exit 14; fi
        rmdir "$previous"
        exit 21
    }
    trap rollback_auth EXIT
    trap 'exit 1' INT TERM
    if [[ $target == yes ]]; then
        panel_auth_install || exit 1
        auth_pwd=''
    else
        # Never resurrect an old password that may have been revoked.
        auth_pwd=$(openssl rand -hex 16) || exit 1
    fi
    auth_managed=$target
    generate_config || exit 1
    if [[ $was_active == yes ]]; then attempted=yes; restart_service || exit 1; fi
    if [[ $target == yes ]]; then touch "$PANEL_DIR/auth.enabled" || exit 1; fi
    trap - EXIT INT TERM
    rm -rf -- "$previous"
    if [[ $target == no ]]; then
        panel_auth_cleanup || exit 1
        green '已切回新随机密码。运行 hy2 show 获取新配置。'
    fi
)

panel_auth_enable(){ panel_auth_switch yes; }
panel_auth_standalone(){ require_standalone && panel_auth_switch no; }

panel_units(){
    cat > "$HELPER_UNIT" <<EOF || return 1
[Unit]
Description=HY2 privileged helper

[Service]
User=root
Group=hy2-panel
RuntimeDirectory=hy2-helper
RuntimeDirectoryMode=0750
UMask=0077
ExecStart=$PANEL_BIN helper
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
    cat > "$PANEL_UNIT" <<EOF || return 1
[Unit]
Description=HY2 personal panel
After=network.target hy2-helper.service
Wants=hy2-helper.service

[Service]
User=hy2-panel
Group=hy2-panel
EnvironmentFile=$PANEL_DIR/panel.env
WorkingDirectory=$PANEL_DATA
ExecStart=$PANEL_BIN serve
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
PrivateDevices=true
ProtectHome=true
ProtectSystem=strict
ReadWritePaths=$PANEL_DATA
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
    chmod 644 "$HELPER_UNIT" "$PANEL_UNIT" && systemctl daemon-reload
}

cluster_capable(){
    runuser -u hy2-panel -- "$1" installer | grep -Fx 'cluster_guard_origin(){' >/dev/null
}

panel_owns_command() (
    set -o pipefail
    [[ -f $HY2_CMD && ! -L $HY2_CMD ]] && runuser -u hy2-panel -- "$1" installer | cmp -s - "$HY2_CMD"
)

cluster_check_command(){
    if [[ $# == 1 ]]; then
        # A newer command may already be installed alongside the previous panel.
        panel_owns_command "$1" && return 0
    elif [[ -f $HY2_CMD && ! -L $HY2_CMD ]] && grep -Fxq 'cluster_guard_origin(){' "$HY2_CMD"; then
        return 0
    fi
    red "现有 $HY2_CMD 与面板版本不匹配，已保留原文件。请先备份并移走该文件，再用新版 Hy2Installer.sh 重试。"
    return 1
}

cluster_prepare_command(){
    if [[ -e $HY2_CMD || -L $HY2_CMD ]]; then cluster_check_command; else install_panel_command; fi
}

panel_stage(){
    local asset=hy2-panel-linux-amd64 version
    if [[ -n ${HY2_PANEL_BIN:-} ]]; then
        yellow "使用本地受信任面板文件：$HY2_PANEL_BIN"
        install -m 755 -- "$HY2_PANEL_BIN" "$2" || return 1
    else
        download_release "$2" "$PANEL_RELEASE" "$asset" "$asset.sha256" || return 1
    fi
    version=$(runuser -u hy2-panel -- "$2" version) || return 1
    if [[ -n ${3:-} && $version != "$3" ]]; then
        red '发布版本已变化，请重新检查更新。'; return 27
    fi
    # The previous UI cannot install a node on a panel-only machine.
    if ! runuser -u hy2-panel -- "$2" installer | grep -Fx 'install_node() (' >/dev/null; then
        red '此面板版本不支持网页安装，请等待 GitHub 完成发布再试。'; return 1
    fi
    if { [[ $1 == cluster ]] || cluster_enabled; } && ! cluster_capable "$2"; then
        red '此面板版本不支持集群，请等待 GitHub 完成发布再试。'; return 1
    fi
    echo "$version"
    # Do not replace a live auth provider with an older, password-only panel.
    if [[ -e $PANEL_DIR/auth.enabled ]]; then
        runuser -u hy2-panel -- "$2" check-auth || return 1
    fi
}

panel_healthy(){
    local unit pid units=(hy2-helper)
    if [[ ${1:-} != cluster ]]; then units+=(hy2-panel); fi
    for unit in "${units[@]}"; do
        pid=$(systemctl show -p MainPID --value "$unit") || return 1
        [[ /proc/$pid/exe -ef $PANEL_BIN ]] || return 1
    done
    [[ -S /run/hy2-helper/control ]] || return 1
    if [[ -e $PANEL_DIR/auth.enabled ]]; then panel_auth_check || return 1; fi
}

# 单独的临时 systemd 服务检查重启结果，避免更新 helper 时中断回滚操作。
panel_activate(){
    local previous="$1.old" units=(hy2-helper) sync_cli=no mode=${2:-update}
    # Enrollment already holds the lock. Keep Web stopped until identity.json exists.
    if [[ $mode != cluster ]]; then
        sleep 2
        exec 9>/run/hy2-config.lock || return 1
        flock -w 15 9 || { rm -f -- "$1"; return 1; }
        units+=(hy2-panel)
    fi
    if panel_owns_command "$PANEL_BIN" || [[ $mode == cluster && ! -e $HY2_CMD && ! -L $HY2_CMD ]]; then
        sync_cli=yes
    elif [[ $mode == cluster ]]; then
        cluster_check_command "$1" || return 1
    fi
    if [[ $mode == cluster ]]; then systemctl stop hy2-panel || return 1; fi
    if [[ -e $PANEL_DIR/auth.enabled ]]; then units+=(hy2-auth.service); fi
    if ! ln "$PANEL_BIN" "$previous" || ! mv -f "$1" "$PANEL_BIN"; then
        rm -f "$1" "$previous"
        return 1
    fi
    if systemctl --no-block restart "${units[@]}" && sleep 3 && panel_healthy "$mode" &&
       { [[ $sync_cli == no ]] || install_panel_command; }; then
        rm -f "$previous"
        return 0
    fi
    red "面板重启失败，正在回滚"
    mv -f "$previous" "$PANEL_BIN" && systemctl --no-block restart "${units[@]}"
    return 1
}

install_panel_command() (
    local tmp
    tmp=$(mktemp "$HY2_CMD.XXXXXX") || exit 1
    trap 'rm -f -- "$tmp"' EXIT
    "$PANEL_BIN" installer > "$tmp" && grep -Fx 'install_node() (' "$tmp" >/dev/null &&
        bash -n "$tmp" && chown root:root "$tmp" && chmod 755 "$tmp" && mv -fT -- "$tmp" "$HY2_CMD"
)

panel_update(){
    local tmp expected=${1:-} published rc
    panel_installed || return 1
    if systemctl is-active --quiet hy2-panel-upgrade; then red '面板正在更新，请稍后再试'; return 15; fi
    if [[ -z ${HY2_PANEL_BIN:-} ]]; then
        published=$(curl -q --proto '=https' -fsS -m 15 --max-filesize 128 -H 'Cache-Control: no-cache' "$PANEL_RELEASE/SOURCE_COMMIT") || return 16
        [[ $published =~ ^[0-9a-f]{40}$ ]] || return 16
        if [[ -n $expected && ${published:0:12} != "$expected" ]]; then return 27; fi
        expected=${published:0:12}
        if [[ $expected == "$(runuser -u hy2-panel -- "$PANEL_BIN" version)" ]]; then
            green "已是 GitHub 最新发布版 $expected"; return 0
        fi
    fi
    tmp=$(mktemp "$PANEL_BIN.XXXXXX") || return 1
    panel_stage update "$tmp" "$expected" || {
        rc=$?; rm -f -- "$tmp"; [[ $rc == 27 ]] && return 27; return 16
    }
    if ! systemd-run --quiet --collect --unit=hy2-panel-upgrade \
        /bin/bash -c 'source /usr/bin/hy2 && panel_activate "$1"' hy2 "$tmp"; then
        rm -f "$tmp"
        return 28
    fi
    green "面板已校验，正在后台重启。稍后请重新登录；结果见 journalctl -u hy2-panel-upgrade"
}

panel_cleanup(){
    if [[ -e $PANEL_UNIT || -e $HELPER_UNIT ]]; then
        systemctl disable --now hy2-panel hy2-helper >/dev/null 2>&1
        rm -f "$PANEL_UNIT" "$HELPER_UNIT"
        systemctl daemon-reload
    fi
    panel_cleanup_listener

    rm -f "$PANEL_BIN"
    rm -rf "$PANEL_DATA" "$PANEL_DIR"
    userdel hy2-panel
}

cleanup_install(){
    local saved=$1 was_running=$2
    trap '' INT TERM
    # The controller may have committed a new voter already. Never discard its keys.
    if cluster_enabled; then
        [[ -z $saved ]] || rm -rf -- "$saved"
        if cluster_identity; then
            red '已保存集群身份，请检查 hy2 panel log 并用 hy2 panel enable 和 hy2 panel start 恢复服务。'
        else cluster_recovery_notice; fi
        return 1
    fi
    if [[ -n $saved && -f $saved/config && ! $saved/config -ef $HY_CONF ]]; then
        mv -f "$saved/config" "$HY_CONF" || { red '恢复配置失败，请检查节点后再卸载面板'; return 1; }
        if (( was_running )); then restart_service; fi
    fi
    [[ -z $saved ]] || rm -rf -- "$saved"
    panel_cleanup
}

panel_enable_install(){
    if ! systemctl enable --now hy2-helper hy2-panel || ! sleep 2 || ! panel_healthy; then
        red "面板启动失败，请查看 journalctl -u hy2-panel -u hy2-helper"; return 1
    fi
}

panel_install() (
    local p listen protocol HY2_LISTEN='' HY2_TUNNEL_HOST='' HY2_PROTOCOL=auto path original='' running=0 existing=no initial_password='' mode=install
    for path in "$PANEL_BIN" "$PANEL_UNIT" "$HELPER_UNIT" "$PANEL_DATA" "$PANEL_DIR" "$PANEL_HOOK"; do
        if [[ -e $path || -L $path ]]; then
            red "已存在 $path，拒绝覆盖。若已安装请用 hy2 panel info 或 hy2 panel update"
            exit 1
        fi
    done
    if id hy2-panel &>/dev/null || getent group hy2-panel >/dev/null; then
        red "已有同名用户或组 hy2-panel，拒绝复用"; exit 1
    fi
    if [[ -x $HY_BIN && -f $HY_CONF ]]; then
        require_installed && cert_pin >/dev/null && [[ $auth_managed == no ]] || {
            red "请检查已有节点的参数、认证方式和证书"; exit 1;
        }
        existing=yes
    fi
    if [[ ${1:-} == join ]]; then
        mode=cluster
        p=8443; listen=127.0.0.1; protocol=auto
    else
        panel_choose_listener || exit 1
    fi
    ensure_packages || exit 1
    if [[ $mode == cluster && $# == 2 ]]; then
        # Outbound-only agents reserve a local Web address for a future leave.
        p=$(ss -Hltn | awk '
            { sub(/^.*:/, "", $4); used[$4]=1 }
            END {
                for (p=8443; p<=65535; p++)
                    if (p!=19998 && p!=19999 && !(p in used)) { print p; exit }
                exit 1
            }') || { red '找不到可用的本机面板端口'; exit 1; }
    fi
    panel_check_listener_port || exit 1
    if [[ -n $(ss -Hltn 'sport = :19999') ]]; then red '统计端口 19999 已被占用'; exit 1; fi

    if [[ $mode == install ]]; then install_hy2_command || exit 1; fi
    useradd -r -U -M -d "$PANEL_DATA" -s /usr/sbin/nologin hy2-panel || exit 1
    trap 'cleanup_install "$original" "$running"' EXIT
    trap 'exit 130' INT TERM
    umask 077
    install -d -m 750 -o root -g hy2-panel "$PANEL_DIR" || exit 1
    install -d -m 700 -o hy2-panel -g hy2-panel "$PANEL_DATA" || exit 1
    panel_stage "$mode" "$PANEL_BIN" || exit 1
    if [[ $mode == cluster ]]; then cluster_prepare_command || exit 1; fi
    panel_password generate || exit 1
    panel_prepare_listener || exit 1

    openssl rand -hex 32 > "$PANEL_DIR/stats.secret" || exit 1
    if [[ $existing == no ]]; then touch "$PANEL_DIR/node.pending" || exit 1; fi
    chown root:hy2-panel "$PANEL_DIR"/* && chmod 640 "$PANEL_DIR"/* || exit 1
    panel_units || exit 1
    if [[ $mode == install ]]; then panel_enable_install || exit 1; fi
    if [[ $existing == yes ]]; then
        original=$(mktemp -d "$HY_DIR/.install.XXXXXX") || exit 1
        ln "$HY_CONF" "$original/config" || exit 1
        service_active && running=1
        change_stats add || exit 1
    fi
    if [[ $mode == cluster ]]; then
        cluster_apply "$@" && panel_enable_install || exit 1
    fi
    trap - EXIT INT TERM
    [[ -z $original ]] || rm -rf -- "$original"
    panel_info
    yellow "面板密码（仅显示一次）：$initial_password"
    if [[ $mode == cluster ]]; then
        green '已加入集群，请在控制端管理本机节点。本机面板密码可用 hy2 panel reset 重置。'
    elif [[ $existing == no ]]; then green '面板已就绪。请登录网页完成节点安装。'; fi
)

panel_remove(){
    require_standalone && panel_installed || return 1
    if systemctl is-active --quiet hy2-panel-upgrade; then red "面板正在更新，请稍后再试"; return 1; fi
    if [[ -e $PANEL_DIR/auth.enabled || -e $PANEL_DIR/auth.secret ]] || grep -qs '^auth_managed=yes$' "$HY_ENV"; then
        panel_auth_standalone || { red '未能恢复独立节点认证，已中止卸载，请检查认证文件和节点配置'; return 1; }
    fi
    if [[ -f $HY_CONF ]] && grep -Eiq '^(# hy2-panel begin|[[:space:]]*trafficStats[[:space:]]*:)' "$HY_CONF"; then
        change_stats remove || return 1
    fi
    systemctl stop hy2-panel hy2-helper || return 1
    panel_cleanup || return 1
    green "面板及面板数据已卸载"
}

panel_running(){
    systemctl is-active --quiet hy2-panel && systemctl is-active --quiet hy2-helper
}

panel_service(){
    local action=$1 label
    panel_installed || return 1
    if systemctl is-active --quiet hy2-panel-upgrade; then red '面板正在更新，请稍后再试'; return 1; fi
    # The auth socket and HY2 node outlive the web dashboard. Never include
    # either of them in a panel-only service transaction.
    case $action in
        stop)
            systemctl stop hy2-panel hy2-helper || return 1
            green '面板已停止，节点与认证服务不受影响。'; return 0 ;;
        enable|disable)
            systemctl "$action" hy2-helper hy2-panel || return 1
            if [[ $action == enable ]]; then green '已开启面板开机自启'; else green '已关闭面板开机自启'; fi
            return 0 ;;
        start) label=启动 ;;
        restart|reset) label=重启 ;;
        *) return 1 ;;
    esac
    if [[ $action != reset ]] || systemctl is-active --quiet hy2-panel; then
        cluster_access_permissions || return 1
    fi
    if [[ $action == reset ]]; then
        panel_password || return 1
        if ! systemctl is-active --quiet hy2-panel; then green '面板密码已重置'; return 0; fi
        action=restart
    fi
    if systemctl "$action" hy2-helper hy2-panel && sleep 2 && panel_running && [[ -S /run/hy2-helper/control ]]; then
        green "面板已$label，请使用面板密码登录。"
        panel_info
    else
        red "面板${label}失败，请运行 hy2 panel log 查看日志。"; return 1
    fi
}

panel_command(){
    local action=${1:-}
    case "$action" in
        '') menu ;;
        install) with_config_lock panel_install ;;
        info) panel_info ;;
        start|stop|restart|reset|enable|disable) with_config_lock panel_service "$action" ;;
        status) panel_installed && systemctl status hy2-panel hy2-helper --no-pager ;;
        log|logs) panel_installed && journalctl -u hy2-panel -u hy2-helper -n 80 --no-pager ;;
        update) with_config_lock panel_update ;;
        listen) with_config_lock panel_listen ;;
        tunnel) with_config_lock panel_tunnel "${@:2}" ;;
        standalone)
            require_standalone || return 1
            confirm '切回独立随机密码，删除所有面板设备密码并重启运行中的节点？客户端需重新导入。' || return 0
            with_config_lock panel_auth_standalone ;;
        remove)
            require_standalone || return 1
            if [[ -e $PANEL_DIR/auth.enabled ]]; then yellow '卸载会清除设备密码，改用新随机节点密码。客户端需重新导入。'; fi
            confirm '卸载面板并清除面板密码、证书和流量历史？节点配置将保留。' || return 0
            with_config_lock panel_remove ;;
        *) usage; return 1 ;;
    esac
}

cluster_usage(){
    cat <<'EOF'
用法：hy2 cluster <命令>
  init <名称> <地址>              在已安装面板的本机创建集群
  invite                         在控制端生成一次性邀请码，请保密
  join <名称> [地址]              从标准输入读取邀请码，缺少面板时自动安装
  recover                        加入结果不明时，用保留的密钥确认成员身份并启动服务
  status                         查看控制端和节点状态
  edit <ID> <名称> [分组]         修改节点名称和分组
  auto on|off                    开关自动选举
  transfer <ID>                  移交控制端，使用目标机面板密码重新登录
  promote                        在本机发起选举（仍需多数票）
  remove <ID>                    从集群移除成员，不删除其本机数据
  leave                          清除本机集群身份，恢复独立面板
join 不填地址时仅主动连接。候选地址支持：
  https://域名[:端口]  每台使用独立入口，默认 443。现有 Tunnel 或反代须将
                       /cluster/v1 的 WebSocket 转发到本机面板（新装为 http://127.0.0.1:8443）。
  IP:端口 / [IPv6]:端口  其他候选机可直连的本机地址（建议内网 9443，勿与 Web 共用）。
  auto                 优先使用已配置的 Tunnel 域名，未配置时选直连；探测失败不会改用直连。
使用 Cloudflare Access 时请先安装面板，将本机凭据保存在 /etc/hy2-panel/cluster-access.json（root:hy2-panel，640）。
仅两台候选机时，缺少任一台都无法取得多数票。
只有获得多数票的控制端提供 Web；各机的密码、监听配置和 HY2 数据独立保留。
EOF
}

# The offline probe must use the service's actual listener, not the caller's
# environment. Read only installer-generated fields; pass the ticket on stdin.
cluster_apply() (
    local key value HY2_LISTEN='' HY2_TLS='' HY2_HOST='' HY2_TUNNEL_HOST='' HY2_IP_HOSTS=0 HY2_PROTOCOL=auto
    while IFS='=' read -r key value || [[ -n $key ]]; do
        case $key in
            HY2_LISTEN|HY2_TLS|HY2_HOST|HY2_TUNNEL_HOST|HY2_IP_HOSTS|HY2_PROTOCOL) printf -v "$key" '%s' "$value" ;;
        esac
    done < "$PANEL_DIR/panel.env" || exit 1
    if [[ $1 != leave && ( -z $HY2_LISTEN || ! $HY2_TLS =~ ^[01]$ ) ]]; then
        red '请检查 panel.env 中的监听和协议设置。'; exit 1
    fi
    runuser -u hy2-panel -- env -i PATH=/usr/bin:/bin USER=hy2-panel HY2_CLUSTER_DIR="$PANEL_DATA/cluster" \
        HY2_LISTEN="$HY2_LISTEN" HY2_TLS="$HY2_TLS" HY2_HOST="$HY2_HOST" HY2_TUNNEL_HOST="$HY2_TUNNEL_HOST" \
        HY2_IP_HOSTS="$HY2_IP_HOSTS" HY2_PROTOCOL="$HY2_PROTOCOL" \
        "$PANEL_BIN" cluster "$@" <<< "${cluster_ticket:-}" || exit 1
    if [[ $1 == leave ]]; then ! cluster_enabled; else cluster_identity; fi
)

cluster_ip(){
    local host=$1 part='[0-9a-fA-F]{1,4}' left right groups
    if panel_ipv4 "$host"; then
        [[ $host != 0.0.0.0 && $host != 255.255.255.255 && ! $host =~ ^(22[4-9]|23[0-9])\. ]]
        return
    fi
    [[ $host == \[*:*\] ]] || return 1
    host=${host:1:-1}
    if [[ $host == *.* ]]; then
        panel_ipv4 "${host##*:}" || return 1
        host=${host%:*}:0:0
    fi
    [[ $host =~ ^($part:){7}$part$ ]] && return 0
    left=${host%%::*}; right=${host#*::}
    [[ $host == *::* && $host != :: && $left =~ ^($part(:$part)*)?$ && $right =~ ^($part(:$part)*)?$ ]] || return 1
    IFS=: read -ra groups <<< "${left:+$left:}$right"
    (( ${#groups[@]} < 8 ))
}

cluster_endpoint() (
    local listener=127.0.0.1:8443 number=${1##*:}
    if [[ $1 == auto ]]; then exit 0; fi
    if [[ $1 == https://* ]]; then
        if [[ $1 =~ ^https://([^:]+)(:([1-9][0-9]{0,4}))?$ ]]; then
            number=${BASH_REMATCH[3]:-443}
            if panel_domain "${BASH_REMATCH[1]}" && (( number <= 65535 )); then exit 0; fi
        fi
        red '请使用 https://完整域名[:端口]，勿带凭据、路径、查询或片段。'; exit 1
    fi
    if [[ -f $PANEL_DIR/panel.env ]]; then
        listener=$(sed -n 's/^HY2_LISTEN=//p' "$PANEL_DIR/panel.env") || exit 1
    fi
    if [[ $1 != *:* || ! $number =~ ^[1-9][0-9]{0,4}$ || $number == "${listener##*:}" ||
          $number == 19998 || $number == 19999 ]] || (( number > 65535 )) || ! cluster_ip "${1%:*}"; then
        red '请指定 https://域名[:端口]、auto 或 IP:端口（直连避开本机 Web 端口、19998 和 19999）。'; exit 1
    fi
)

cluster_change() (
    local stage='' running=no
    if systemctl is-active --quiet hy2-panel-upgrade; then red '面板正在更新，请稍后再试'; exit 1; fi
    if [[ $1 == leave ]]; then
        cluster_enabled || { red '本机尚未加入集群。'; exit 1; }
    elif [[ $1 == recover ]]; then
        cluster_pending || { red '本机没有待确认的加入请求。'; exit 1; }
    else
        require_standalone || exit 1
        if [[ $# == 3 ]]; then cluster_endpoint "$3" || exit 1; fi
        if [[ $1 == join && ! -f $PANEL_DIR/panel.env ]]; then panel_install "$@"; exit $?; fi
    fi
    panel_installed || exit 1
    if [[ $1 != leave ]]; then cluster_access_permissions || exit 1; fi
    if ! cluster_capable "$PANEL_BIN"; then
        stage=$(mktemp "$PANEL_BIN.XXXXXX") || exit 1
        trap 'rm -f -- "$stage"' EXIT
        panel_stage cluster "$stage" || exit 1
    else
        cluster_prepare_command || exit 1
    fi
    if systemctl is-active --quiet hy2-panel; then running=yes; fi
    # shellcheck disable=SC2329
    restore_panel(){
        trap - EXIT INT TERM
        [[ -z $stage ]] || rm -f -- "$stage"
        if cluster_pending && ! cluster_identity; then cluster_recovery_notice
        elif [[ $running == yes ]] && ! systemctl is-active --quiet hy2-panel; then
            systemctl start hy2-helper hy2-panel || red '恢复面板失败，请检查 hy2 panel log'
        fi
        exit 1
    }
    trap restore_panel EXIT
    trap 'exit 1' INT TERM
    if [[ -n $stage ]]; then panel_activate "$stage" cluster || exit 1
    else systemctl stop hy2-panel || exit 1; fi
    cluster_apply "$@" || exit 1
    trap - EXIT INT TERM
    if [[ $1 == recover ]]; then
        panel_enable_install || exit 1
    elif ! systemctl start hy2-helper hy2-panel || ! sleep 2 || ! panel_healthy; then
        red '集群设置已保存，但服务启动失败，请检查 hy2 panel log。'; exit 1
    fi
    if [[ $1 == leave ]]; then green '已退出集群，恢复本机独立面板。'
    else green '已保存集群身份，运行 hy2 cluster status 查看状态。'; fi
)

cluster_command() (
    local cluster_ticket=''
    export HY2_CLUSTER_DIR="$PANEL_DATA/cluster"
    case ${1:-} in
        ''|help|-h|--help) cluster_usage ;;
        init|join|recover|leave)
            case "$1:$#" in
                init:3|recover:1) ;;
                leave:1)
                    cluster_enabled || { red '本机尚未加入集群。'; exit 1; }
                    if cluster_identity; then
                        yellow '请先移交控制权并在控制端移除本机成员，以免失去多数票。本操作仅清除本机集群身份。'
                    else
                        yellow '仅在确认控制端没有登记本机后继续。删除待确认的密钥可能导致集群永久失去多数票；如不确定，请运行 hy2 cluster recover。'
                    fi
                    confirm '按原监听设置重新开放本机独立面板？节点、设备密码和流量历史将保留。' || exit 0 ;;
                join:2|join:3)
                    set +x
                    export -n cluster_ticket
                    IFS= read -rs -p '请输入一次性邀请码：' cluster_ticket || [[ -n $cluster_ticket ]] || exit 1
                    if [[ -t 0 ]]; then echo; fi
                    [[ -n $cluster_ticket ]] || exit 1
                    exec </dev/null ;;
                *) cluster_usage; exit 1 ;;
            esac
            with_config_lock cluster_change "$@" ;;
        status|invite|transfer|promote|auto|remove|edit)
            panel_installed || exit 1
            if [[ $1 == remove && $# == 2 && -t 0 ]]; then confirm '确认从集群移除此成员？请先检查剩余候选机能否取得多数票。' || exit 0; fi
            runuser -u hy2-panel -- "$PANEL_BIN" cluster "$@" ;;
        *) cluster_usage; exit 1 ;;
    esac
)

with_config_lock() (
    exec 9>/run/hy2-config.lock || exit 1
    flock -n 9 || { red "正在修改节点配置，请稍后重试"; exit 1; }
    "$@"
)

# The helper holds the configuration lock. Never convert a partial installation
# into a new one or take ownership of another service's files or account.
node_paths_free(){
    local path
    for path in "$HY_BIN" "$HY_DIR" "$HY_HOME" "$HY_UNIT" "$HY_UNIT.d" \
        /{run,lib,usr/lib,usr/local/lib}/systemd/system/hysteria-server.service; do
        [[ ! -e $path && ! -L $path ]] || return 1
    done
    panel_auth_paths_free || return 1
    if id "$HY_USER" &>/dev/null || getent group "$HY_USER" >/dev/null || service_active; then return 1; fi
    return 0
}

# Read only the seven fields serialized by the Rust helper. No command, URL,
# file name or user name is supplied by the browser.
install_node() (
    local ports rate renew occupied staging made_user=no made_home=no made_config=no
    local made_binary=no made_unit=no made_auth=no enabled=no rule_added=no
    umask 077
    panel_installed && [[ -f $PANEL_DIR/stats.secret ]] || exit 10
    node_paths_free || exit 24
    if systemctl is-active --quiet hy2-panel-upgrade; then exit 15; fi
    IFS= read -r ports && IFS= read -r hop_interval && IFS= read -r hy_domain &&
        IFS= read -r proxysite && IFS= read -r rate && IFS= read -r auth_pwd && IFS= read -r renew || exit 25
    parse_port_config "$ports" && is_valid_domain "$hy_domain" &&
        [[ $renew == false && $hop_interval =~ ^[1-9][0-9]{0,9}$ && $rate =~ ^[0-9]{1,10}$ ]] &&
        (( hop_interval >= MIN_HOP_INTERVAL )) || exit 25
    if [[ -n $proxysite ]]; then is_valid_proxysite "$proxysite" || exit 25; masq_type=proxy; fi
    if [[ $rate != 0 ]]; then limit_bandwidth=yes; bandwidth_value=$rate; fi
    if [[ -z $auth_pwd ]]; then auth_pwd=$(openssl rand -hex 16) || exit 25; fi
    is_valid_password "$auth_pwd" || exit 25
    check_node_ports(){
        occupied=$(ss -Hltn 'sport = :19998 or sport = :19999') && [[ -z $occupied ]] || return 26
        occupied=$(udp_port_occupants "$port" "${endport:-$port}") && [[ -z $occupied ]] || return 12
    }
    check_node_ports || exit $?
    staging=$(mktemp -d "$HY_BIN.install.XXXXXX") || exit 25
    cleanup_node_install(){
        local rc=$? failed=no
        trap - EXIT INT TERM
        if [[ $enabled == yes ]]; then
            systemctl disable --now "$HY_SERVICE" >/dev/null 2>&1 || failed=yes
        fi
        if [[ $rule_added == yes ]]; then ufw_remove_rule || failed=yes; fi
        if [[ $made_auth == yes ]]; then
            panel_auth_cleanup || failed=yes
            rmdir "$HY_UNIT.d" 2>/dev/null || :
        fi
        if [[ $made_unit == yes ]]; then
            rm -f -- "$HY_UNIT" && systemctl daemon-reload || failed=yes
        fi
        if [[ $made_config == yes ]]; then
            rm -f -- "$HY_CONF" "$HY_ENV" "$HY_CONF.tmp" "$HY_ENV.tmp" "$CERT_PATH" "$KEY_PATH" || failed=yes
            rmdir "$HY_DIR" || failed=yes
        fi
        if [[ $made_home == yes ]]; then rmdir "$HY_HOME" || failed=yes; fi
        if [[ $made_user == yes ]]; then userdel "$HY_USER" || failed=yes; fi
        if [[ $made_binary == yes ]]; then rm -f -- "$HY_BIN" || failed=yes; fi
        rm -rf -- "$staging"
        [[ $failed == no ]] || exit 14
        exit "$rc"
    }
    trap cleanup_node_install EXIT
    trap 'exit 25' INT TERM
    HY_BIN="$staging/core" install_hysteria_binary || exit 16
    node_paths_free || exit 24
    check_node_ports || exit $?
    ln "$staging/core" "$HY_BIN" || exit 25
    made_binary=yes
    useradd -r -U -M -d "$HY_HOME" -s /usr/sbin/nologin "$HY_USER" || exit 25
    made_user=yes
    mkdir "$HY_HOME" || exit 25
    made_home=yes
    chown root:"$HY_USER" "$HY_HOME" && chmod 750 "$HY_HOME" || exit 25
    mkdir "$HY_DIR" || exit 25
    made_config=yes
    gen_cert || exit 25
    made_unit=yes
    install_hysteria_service || exit 25
    made_auth=yes
    panel_auth_install || exit 26
    auth_managed=yes
    auth_pwd=''
    if ufw_active; then
        local rule="$port/udp" result
        if is_range_mode; then rule="$firstport:$endport/udp"; fi
        result=$(LC_ALL=C ufw allow "$rule") || exit 25
        if [[ $result != *'Skipping adding existing rule'* ]]; then ufw_rule=$rule; rule_added=yes; fi
    fi
    generate_config && cert_pin >/dev/null || exit 25
    enabled=yes
    systemctl enable "$HY_SERVICE" && restart_service && panel_auth_check || exit 25
    touch "$PANEL_DIR/auth.enabled" && rm -f -- "$PANEL_DIR/node.pending" || exit 25
    trap - EXIT INT TERM
    rm -rf -- "$staging"
    # Buffer tuning is optional. Keep an administrator's existing sysctl file.
    if [[ ! -e $HY_SYSCTL && ! -L $HY_SYSCTL ]]; then apply_sysctl || :; fi
    exit 0
)

unsthysteria(){
    require_standalone || return 1
    confirm "确定彻底卸载 Hysteria 2 及面板（删除配置、证书、历史、服务和用户）？" || { yellow "已取消"; return 0; }
    if [[ -f $PANEL_DIR/panel.env ]]; then panel_remove || return 1; fi
    load_state >/dev/null 2>&1
    systemctl stop "$HY_SERVICE" >/dev/null 2>&1
    systemctl disable "$HY_SERVICE" >/dev/null 2>&1
    ufw_remove_rule
    rm -f "$HY_UNIT" /etc/systemd/system/hysteria-server@.service \
          /lib/systemd/system/hysteria-server.service /lib/systemd/system/hysteria-server@.service
    systemctl daemon-reload
    rmdir "$HY_UNIT.d" 2>/dev/null || :
    rm -rf -- "$HY_BIN" "$HY_DIR"
    if [[ -f $HY_SYSCTL && ! -L $HY_SYSCTL ]] &&
        cmp -s "$HY_SYSCTL" <(printf 'net.core.rmem_max = %s\nnet.core.wmem_max = %s\n' "$UDP_BUF_SIZE" "$UDP_BUF_SIZE"); then
        rm -f -- "$HY_SYSCTL"
    fi
    if id "$HY_USER" &>/dev/null; then
        userdel -r "$HY_USER" >/dev/null 2>&1 || userdel "$HY_USER" >/dev/null 2>&1
    fi
    rm -rf "$HY_HOME"
    rm -f "$HY2_CMD"
    green "Hysteria 2 已彻底卸载完成"
}

# ============================================================================
# 服务控制与配置修改
# ============================================================================

registerhy2(){
    if install_hy2_command; then green "hy2 命令已注册到 $HY2_CMD"; else red "hy2 命令注册失败"; return 1; fi
}

unregisterhy2(){
    if [[ -f $PANEL_DIR/panel.env ]]; then red "面板需要 hy2 命令，请先卸载面板"; return 1; fi
    if [[ -f $HY2_CMD ]]; then rm -f "$HY2_CMD"; green "hy2 命令已卸载"; else yellow "hy2 命令不存在，无需卸载"; fi
}

apply_and_restart(){
    generate_config && restart_service
}

changebandwidth(){
    require_installed || return 1
    echo ""
    green "请选择带宽限速："
    echo -e " ${GREEN}1.${PLAIN} 100 Mbps"
    echo -e " ${GREEN}2.${PLAIN} 自定义数值"
    echo -e " ${GREEN}3.${PLAIN} 不限制"
    echo ""
    read -rp "请输入选项 [1-3]: " bwChange
    case $bwChange in
        1 ) limit_bandwidth="yes"; bandwidth_value=100 ;;
        2 )
            local custBw
            while true; do
                read -rp "请输入限速数值（单位 Mbps，例如 50）: " custBw
                is_positive_integer "$custBw" && break
                yellow "请输入正整数"
            done
            limit_bandwidth="yes"; bandwidth_value=$((10#$custBw)) ;;
        3 ) limit_bandwidth="no"; bandwidth_value="" ;;
        * ) return 1 ;;
    esac
    apply_and_restart && green "带宽限速已更新：${bandwidth_value:-不限制}${bandwidth_value:+ Mbps}"
}

changeport(){
    require_installed || return 1
    inst_port_config
    ufw_apply_rule
    apply_and_restart || return 1
    green "端口配置已更新"
    showconf
}

changepasswd(){
    require_installed || return 1
    if [[ $auth_managed == yes ]]; then red '请在 Web 面板的「设备密码」中更换密码'; return 1; fi
    inst_pwd || return 1
    apply_and_restart || return 1
    showconf
}

change_cert(){
    require_installed || return 1
    confirm "重新签发将更换 pinSHA256，所有客户端均需重新导入，是否继续？" || return 0
    inst_cert_input
    gen_cert || return 1
    apply_and_restart || return 1
    showconf
}

changeproxysite(){
    require_installed || return 1
    inst_site
    apply_and_restart && green "伪装形式已更新"
}

changeconf(){
    green "Hysteria 2 配置变更选择如下:"
    echo -e " ${GREEN}1.${PLAIN} 修改端口"
    echo -e " ${GREEN}2.${PLAIN} 修改密码"
    echo -e " ${GREEN}3.${PLAIN} 修改证书 SNI 域名"
    echo -e " ${GREEN}4.${PLAIN} 修改伪装形式"
    echo -e " ${GREEN}5.${PLAIN} 修改带宽限速"
    echo ""
    read -rp " 请选择操作 [1-5]：" confAnswer
    case $confAnswer in
        1 ) changeport ;;
        2 ) changepasswd ;;
        3 ) change_cert ;;
        4 ) changeproxysite ;;
        5 ) changebandwidth ;;
        * ) return 1 ;;
    esac
}

showconf(){
    require_installed || return 1
    generate_client_config || return 1
    print_client_config
}

# ============================================================================
# 故障排查
# ============================================================================

DIAG_OK=0
DIAG_WARN=0
DIAG_FAIL=0
DIAG_HINTS=()

d_title(){ echo ""; echo -e "${YELLOW}━━ $1 ━━${PLAIN}"; }
d_ok(){   echo -e "  ${GREEN}[ OK ]${PLAIN} $1"; DIAG_OK=$((DIAG_OK + 1)); }
d_warn(){ echo -e "  ${YELLOW}[WARN]${PLAIN} $1"; DIAG_WARN=$((DIAG_WARN + 1)); [[ -n ${2:-} ]] && DIAG_HINTS+=("$2"); }
d_fail(){ echo -e "  ${RED}[FAIL]${PLAIN} $1"; DIAG_FAIL=$((DIAG_FAIL + 1)); [[ -n ${2:-} ]] && DIAG_HINTS+=("$2"); }
d_info(){ echo -e "  ${PLAIN}[INFO]${PLAIN} $1"; }

# 用本机 hysteria 客户端连自己，验证 鉴权 / TLS / 出站 整条链路
diag_selftest(){
    local tmpdir sport code cpid pin
    local auth_pwd="$auth_pwd"
    if [[ $auth_managed == yes ]]; then
        if ! panel_auth_check; then d_fail '本机认证服务不可用' '检查 hy2-auth.socket 和 hy2-auth.service'; return 1; fi
        auth_pwd=$(panel_device_password export-test) || { d_warn '没有可用的设备密码，跳过自连测试' '请在面板启用至少一个设备密码'; return; }
    fi
    if ! pin=$(cert_pin); then
        d_fail "无法读取证书 SHA256，拒绝无指纹自连" "检查证书 $CERT_PATH"
        return 1
    fi
    d_info "pinSHA256：$pin"
    if [[ ! -x $HY_BIN ]] || ! service_active; then
        d_warn "服务未运行，跳过本机自连测试"
        return
    fi
    if ! ss -Hulpn "sport = :$port" 2>/dev/null | grep -q '"hysteria"'; then
        d_fail "本机自连失败：UDP $port 上没有 hysteria 在监听" "服务没在配置的端口上运行，查看下方日志"
        return
    fi
    tmpdir=$(mktemp -d) || return 1
    chmod 700 "$tmpdir"
    sport=$(( (RANDOM % 10000) + 40000 ))
    cat > "$tmpdir/client.yaml" << EOF
server: 127.0.0.1:$port
auth: "$auth_pwd"
tls:
  sni: "$hy_domain"
  insecure: true
  pinSHA256: "$pin"
socks5:
  listen: 127.0.0.1:$sport
EOF
    "$HY_BIN" client -c "$tmpdir/client.yaml" >"$tmpdir/client.log" 2>&1 &
    cpid=$!
    sleep 3
    code=$(curl -s -o /dev/null -w '%{http_code}' -m 10 --socks5-hostname "127.0.0.1:$sport" \
        https://www.gstatic.com/generate_204 2>/dev/null)
    kill "$cpid" >/dev/null 2>&1
    wait "$cpid" 2>/dev/null

    if [[ $code == "204" ]]; then
        d_ok "本机自连测试通过（鉴权、TLS、服务器出站均正常）"
        DIAG_SELFTEST_OK=1
    else
        if grep -qiE 'pinSHA256|fingerprint|certificate hash' "$tmpdir/client.log"; then
            d_fail "本机自连失败：证书指纹不匹配" "检查服务加载的证书，重启服务后重新获取分享链接"
        elif grep -qi "auth" "$tmpdir/client.log"; then
            d_fail "本机自连失败：鉴权错误" "检查面板的设备密码和认证服务，独立模式可用 hy2 → 16 → 2 更换密码"
        elif grep -qiE "connect|timeout|refused" "$tmpdir/client.log"; then
            d_fail "本机自连失败：无法连接 127.0.0.1:$port" "服务没有在 UDP $port 上正常监听，查看下方日志"
        else
            d_fail "本机自连失败（HTTP 状态 ${code:-无}）" "服务器自身可能无法访问外网，检查 VPS 出站网络 / DNS"
        fi
        grep -iE "error|fatal|fail" "$tmpdir/client.log" | tail -3 | redact_diagnostics | sed 's/^/         /'
    fi
    rm -rf "$tmpdir"
}

diagnose(){
    local v active enabled nrestarts listen_line occupants rules nft_ruleset logs pub4 pub6 ntp rmem code virt
    DIAG_OK=0; DIAG_WARN=0; DIAG_FAIL=0; DIAG_HINTS=(); DIAG_SELFTEST_OK=0

    echo -e "${GREEN}Hysteria 2 一键排查${PLAIN}   $(date '+%F %T %Z')"

    # ---- 系统 ----
    d_title "系统环境"
    # shellcheck source=/dev/null
    [[ -r /etc/os-release ]] && . /etc/os-release
    if [[ ${ID:-} == "debian" ]]; then d_ok "系统：${PRETTY_NAME:-Debian}"; else d_fail "系统：${PRETTY_NAME:-未知}（仅支持 Debian）"; fi
    d_info "内核 $(uname -r)，架构 $(uname -m)"
    virt=$(systemd-detect-virt 2>/dev/null || echo none)
    if [[ $virt == "openvz" || $virt == "lxc" || $virt == "lxc-libvirt" ]]; then
        d_warn "虚拟化类型：$virt（容器环境，nftables/sysctl 可能受限）" "容器 VPS 可能无法使用内置端口跳跃，若跳跃不工作请改为单端口"
    else
        d_info "虚拟化类型：$virt"
    fi

    # ---- 安装状态 ----
    d_title "安装状态"
    if [[ -x $HY_BIN ]]; then
        v=$("$HY_BIN" version 2>/dev/null | awk '/^Version:/{print $2}')
        d_ok "Hysteria 二进制：$HY_BIN ${v:-（版本未知）}"
    else
        d_fail "未找到 Hysteria 二进制 $HY_BIN" "请登录面板查看节点安装状态"
    fi
    if [[ -f $HY_CONF ]]; then d_ok "配置文件：$HY_CONF"; else d_fail "未找到配置文件 $HY_CONF" "请登录面板查看安装状态或恢复备份"; fi
    if [[ -f $HY_UNIT ]]; then d_ok "systemd 服务文件存在"; else d_fail "未找到服务文件 $HY_UNIT" "请检查节点安装状态"; fi
    if [[ -x $HY2_CMD ]]; then d_ok "hy2 管理命令已注册"; else d_warn "hy2 管理命令未注册" "运行脚本菜单 6 注册 hy2 命令"; fi

    if ! load_state >/dev/null 2>&1; then
        d_fail "无法读取配置参数，后续检查跳过"
        diag_summary
        return
    fi
    d_info "端口 $(port_display)$(is_range_mode && echo "（端口跳跃，间隔 ${hop_interval}s）")，SNI $hy_domain"
    if [[ $auth_managed == yes ]]; then d_info '认证方式：面板设备密码'; else d_info '认证方式：独立密码'; fi

    # ---- 服务 ----
    d_title "服务状态"
    active=$(systemctl is-active "$HY_SERVICE" 2>/dev/null)
    enabled=$(systemctl is-enabled "$HY_SERVICE" 2>/dev/null)
    nrestarts=$(systemctl show -p NRestarts --value "$HY_SERVICE" 2>/dev/null)
    if [[ $active == "active" ]]; then
        d_ok "服务运行中（启动于 $(systemctl show -p ActiveEnterTimestamp --value "$HY_SERVICE" 2>/dev/null)）"
    else
        d_fail "服务未运行（状态：${active:-unknown}）" "查看下方日志里的报错，修复后执行 hy2 → 15 重启"
    fi
    if [[ $enabled == "enabled" ]]; then d_ok "已设置开机自启"; else d_warn "未设置开机自启（$enabled）" "执行 systemctl enable $HY_SERVICE"; fi
    if [[ -n $nrestarts && $nrestarts =~ ^[0-9]+$ ]] && (( nrestarts > 0 )); then
        d_warn "服务已自动重启 $nrestarts 次，可能在反复崩溃" "查看下方日志找崩溃原因"
    fi

    # ---- 配置与证书 ----
    d_title "配置与证书"
    if [[ -f $CERT_PATH && -f $KEY_PATH ]]; then
        if openssl x509 -in "$CERT_PATH" -noout -checkend 86400 >/dev/null 2>&1; then
            d_ok "证书有效，到期 $(openssl x509 -in "$CERT_PATH" -noout -enddate 2>/dev/null | cut -d= -f2)"
        else
            d_fail "证书已过期或无法解析" "用 hy2 → 16 → 3 重新生成证书"
        fi
        if [[ $(openssl x509 -in "$CERT_PATH" -noout -pubkey 2>/dev/null | sha256sum) == "$(openssl pkey -in "$KEY_PATH" -pubout 2>/dev/null | sha256sum)" ]]; then
            d_ok "证书与私钥匹配"
        else
            d_fail "证书与私钥不匹配" "用 hy2 → 16 → 3 重新生成证书"
        fi
    else
        d_fail "证书或私钥文件缺失" "用 hy2 → 16 → 3 重新生成证书"
    fi
    if id "$HY_USER" &>/dev/null; then
        if runuser -u "$HY_USER" -- test -r "$HY_CONF" && runuser -u "$HY_USER" -- test -r "$KEY_PATH"; then
            d_ok "服务用户 $HY_USER 可读取配置和私钥"
        else
            d_fail "服务用户 $HY_USER 无法读取配置或私钥（权限问题）" "运行任意一项『修改配置』会自动修复权限，或重新安装"
        fi
    else
        d_fail "服务用户 $HY_USER 不存在" "请检查节点安装状态"
    fi
    if [[ -f $HY_CONF ]] && (( $(stat -c '%a' "$HY_CONF") % 10 != 0 )); then
        d_warn "配置文件对所有用户可读（含明文密码）" "执行 chmod 640 $HY_CONF"
    fi
    if is_range_mode && (( hop_interval < MIN_HOP_INTERVAL )); then
        d_fail "跳跃间隔 ${hop_interval}s 小于官方下限 ${MIN_HOP_INTERVAL}s" "用 hy2 → 16 → 1 重新设置端口和跳跃间隔"
    fi

    # ---- 端口监听 ----
    d_title "端口监听"
    listen_line=$(ss -Hulpn "sport = :$port" 2>/dev/null)
    if grep -q '"hysteria"' <<< "$listen_line"; then
        d_ok "hysteria 正在监听 UDP $port"
    elif [[ -n $listen_line ]]; then
        d_fail "UDP $port 被其他程序占用：$(awk '{print $NF}' <<< "$listen_line" | head -1)" "停掉占用程序，或用 hy2 → 16 → 1 换端口"
    else
        d_fail "UDP $port 没有程序在监听" "服务没起来或启动失败，查看下方日志"
    fi
    if is_range_mode; then
        occupants=$(udp_port_occupants "$((firstport + 1))" "$endport")
        [[ -n $occupants ]] && d_warn "跳跃区间内有其他程序监听：$(awk '{print $4}' <<< "$occupants" | tr '\n' ' ')" "这些端口上的流量会被跳跃规则劫持，建议换一个区间"
    fi

    # ---- 端口跳跃 ----
    if is_range_mode; then
        d_title "端口跳跃规则"
        nft_ruleset=$(nft list ruleset 2>/dev/null)
        rules=$(grep -E "dport[^0-9]*${firstport}-${endport}|redirect to :${port}\b" <<< "$nft_ruleset")
        if [[ -z $rules ]]; then
            rules=$(iptables-save -t nat 2>/dev/null | grep -E -- "--dport ${firstport}:${endport}")
        fi
        if [[ -n $rules ]]; then
            d_ok "已找到 ${firstport}-${endport} → ${port} 的转发规则"
        elif service_active; then
            d_fail "服务在运行，但没有找到端口跳跃转发规则" "hysteria 未能写入 nftables 规则：确认已安装 nftables（apt install nftables），容器 VPS 可能不支持，必要时改为单端口"
        else
            d_warn "未找到端口跳跃规则（服务未运行，规则只在服务运行时存在）"
        fi
        command -v nft >/dev/null 2>&1 || d_fail "未安装 nft 命令" "执行 apt install -y nftables 后重启服务"
    fi

    # ---- 防火墙 ----
    d_title "防火墙"
    if ufw_active; then
        local ufw_need
        if is_range_mode; then ufw_need="${firstport}:${endport}/udp"; else ufw_need="${port}/udp"; fi
        if ufw status 2>/dev/null | grep -q "^${ufw_need}"; then
            d_ok "ufw 已放行 $ufw_need"
        else
            d_fail "ufw 已启用但没有放行 $ufw_need" "执行 ufw allow $ufw_need"
        fi
    else
        d_info "ufw 未启用"
    fi
    if nft list ruleset 2>/dev/null | grep -qE "hook input.*policy drop"; then
        d_warn "nftables 存在默认 DROP 的 input 链" "确认 nftables 规则放行了 UDP $(port_display)"
    fi
    if iptables -S INPUT 2>/dev/null | grep -q "^-P INPUT DROP"; then
        d_warn "iptables INPUT 默认策略为 DROP" "确认 iptables 放行了 UDP $(port_display)"
    fi
    d_info "云服务器（阿里云/腾讯云/AWS/GCP/Oracle 等）还需在控制台安全组放行 UDP $(port_display)，脚本无法检测"

    # ---- 网络 ----
    d_title "网络"
    pub4=$(curl -fs4m6 https://api.ipify.org 2>/dev/null)
    pub6=$(curl -fs6m6 https://api64.ipify.org 2>/dev/null)
    if valid_ip "$pub4" || valid_ip "$pub6"; then
        d_ok "公网 IP：${pub4:-无 IPv4} / ${pub6:-无 IPv6}"
    else
        d_fail "无法获取公网 IP，服务器出站网络可能有问题" "检查 VPS 网络、DNS（/etc/resolv.conf）"
    fi
    if getent hosts github.com >/dev/null 2>&1; then d_ok "DNS 解析正常"; else d_fail "DNS 解析失败（github.com）" "检查 /etc/resolv.conf"; fi
    ntp=$(timedatectl show -p NTPSynchronized --value 2>/dev/null)
    if [[ $ntp == "yes" ]]; then
        d_ok "系统时间已同步"
    else
        d_warn "系统时间未确认同步（当前 $(date '+%F %T')）" "时间偏差过大会导致 TLS 握手失败，可执行 apt install -y systemd-timesyncd"
    fi
    rmem=$(sysctl -n net.core.rmem_max 2>/dev/null)
    if [[ $rmem =~ ^[0-9]+$ ]] && (( rmem >= UDP_BUF_SIZE )); then
        d_ok "UDP 接收缓冲区 rmem_max = $rmem"
    else
        d_warn "UDP 接收缓冲区偏小（rmem_max = ${rmem:-未知}），可能影响速度" "重新安装会写入 $HY_SYSCTL，或手动 sysctl -w net.core.rmem_max=$UDP_BUF_SIZE"
    fi
    if [[ $masq_type == "proxy" ]]; then
        code=$(curl -s -o /dev/null -w '%{http_code}' -m 8 "https://$proxysite" 2>/dev/null)
        if [[ $code =~ ^[23] ]]; then
            d_ok "伪装站点 https://$proxysite 可访问（HTTP $code）"
        else
            d_warn "伪装站点 https://$proxysite 访问异常（HTTP ${code:-超时}）" "换一个可访问的伪装站点：hy2 → 16 → 4"
        fi
    fi

    # ---- 自连测试 ----
    d_title "本机自连测试"
    diag_selftest

    # ---- 日志 ----
    d_title "服务日志（最近 200 行中的 ERROR/FATAL）"
    logs=$(journalctl -u "$HY_SERVICE" -n 200 --no-pager -o cat 2>/dev/null)
    local errs
    errs=$(grep -E "[[:space:]](ERROR|FATAL)[[:space:]]|panic:" <<< "$logs" | tail -8)
    if [[ -z $errs ]]; then
        d_ok "最近日志无报错"
    else
        printf '    %s\n' "${errs//$'\n'/$'\n    '}"
        grep -qi "address already in use" <<< "$errs" && d_fail "日志：端口已被占用" "停掉占用 UDP $port 的程序，或换端口"
        grep -qiE "permission denied|operation not permitted" <<< "$errs" && d_fail "日志：权限不足" "检查证书/配置权限，容器 VPS 可能不允许写防火墙规则"
        grep -qiE "no such file|failed to load" <<< "$errs" && d_fail "日志：文件缺失或加载失败" "证书或配置文件路径有误，重新生成证书或重装"
        grep -qiE "nft|iptables" <<< "$errs" && d_fail "日志：端口跳跃防火墙规则设置失败" "确认已安装 nftables，容器 VPS 请改用单端口"
        grep -qiE "yaml|unmarshal|invalid config" <<< "$errs" && d_fail "日志：配置文件格式错误" "用任意『修改配置』项重写配置，或重装"
    fi

    diag_summary
}

diag_summary(){
    d_title "结论"
    echo -e "  ${GREEN}通过 $DIAG_OK${PLAIN}   ${YELLOW}警告 $DIAG_WARN${PLAIN}   ${RED}失败 $DIAG_FAIL${PLAIN}"
    if (( DIAG_FAIL == 0 && DIAG_SELFTEST_OK == 1 )); then
        echo ""
        green "  服务端工作正常。客户端仍连不上时，问题通常在服务器之外："
        echo "    1. 云服务器安全组 / 面板防火墙没有放行 UDP $(port_display)"
        echo "    2. 本地网络或运营商限制 UDP / QoS（可试试端口跳跃、换端口或开启限速）"
        echo "    3. 客户端配置与服务端不一致（hy2 → 17 重新导入链接）"
    fi
    if (( ${#DIAG_HINTS[@]} > 0 )); then
        echo ""
        yellow "  建议处理："
        printf '%s\n' "${DIAG_HINTS[@]}" | awk '!seen[$0]++ { print "    - " $0 }'
    fi
}

redact_diagnostics(){
    local line stats='' callback=''
    [[ -r $PANEL_DIR/auth.secret ]] && callback=$(<"$PANEL_DIR/auth.secret")
    [[ -r $PANEL_DIR/stats.secret ]] && stats=$(<"$PANEL_DIR/stats.secret")
    while IFS= read -r line || [[ -n $line ]]; do
        [[ -n $auth_pwd ]] && line=${line//"$auth_pwd"/******}
        [[ -n $stats ]] && line=${line//"$stats"/******}
        [[ -n $callback ]] && line=${line//"$callback"/******}
        printf '%s\n' "$line"
    done | sed -E 's@(/auth/)[[:xdigit:]]{64}@\1******@g'
}

diag_with_report() (
    local report tmp
    umask 077
    report="/root/hy2-diag-$(date +%Y%m%d-%H%M%S).txt"
    tmp=$(mktemp) || return 1
    trap 'rm -f -- "$tmp"' EXIT
    load_state >/dev/null 2>&1
    diagnose 2>&1 | redact_diagnostics | tee "$tmp"
    {
        sed -e 's/\x1b\[[0-9;]*m//g' "$tmp"
        echo ""
        echo "===== journalctl -u $HY_SERVICE -n 80 ====="
        journalctl -u "$HY_SERVICE" -n 80 --no-pager 2>/dev/null | redact_diagnostics
    } > "$report" || return 1
    chmod 600 "$report"
    echo ""
    green "排查报告已保存：$report（分享前请检查 IP 和域名等隐私信息）"
)

diagmenu(){
    green "故障排查："
    echo -e " ${GREEN}1.${PLAIN} 一键排查（同时生成报告）"
    echo -e " ${GREEN}2.${PLAIN} 查看最近 100 行日志"
    echo -e " ${GREEN}3.${PLAIN} 实时跟踪日志（Ctrl+C 退出）"
    echo ""
    read -rp " 请选择操作 [1-3]：" diagAnswer
    case $diagAnswer in
        1 ) diag_with_report ;;
        2 ) journalctl -u "$HY_SERVICE" -n 100 --no-pager ;;
        3 ) journalctl -u "$HY_SERVICE" -f ;;
        * ) return 1 ;;
    esac
}

# ============================================================================
# 菜单与入口
# ============================================================================

menu(){
    local choice panel=no node=no boot=enable panel_state=未安装 node_state=未安装 autostart='' HY2_LISTEN=''
    if [[ -x $PANEL_BIN && -f $PANEL_DIR/panel.env ]]; then
        panel=yes
        # shellcheck source=/dev/null
        . "$PANEL_DIR/panel.env" || return 1
        if panel_running; then panel_state=运行中
        elif systemctl is-active --quiet hy2-panel || systemctl is-active --quiet hy2-helper; then panel_state=部分运行
        elif systemctl is-failed --quiet hy2-panel || systemctl is-failed --quiet hy2-helper; then panel_state=启动失败
        else panel_state=已停止; fi
        if systemctl is-enabled --quiet hy2-panel && systemctl is-enabled --quiet hy2-helper; then
            boot=disable; autostart='开机自启已开启'
        else autostart='开机自启已关闭'; fi
    elif [[ -e $PANEL_DIR || -e $PANEL_BIN || -e $PANEL_UNIT || -e $HELPER_UNIT ]]; then
        panel_state=安装不完整
    fi
    if [[ -x $HY_BIN && -f $HY_CONF ]]; then
        node=yes
        if service_active; then node_state=运行中
        elif systemctl is-failed --quiet "$HY_SERVICE"; then node_state=启动失败
        else node_state=已停止; fi
    elif [[ -e $HY_BIN || -e $HY_CONF || -e $HY_UNIT ]]; then node_state=安装不完整; fi

    echo
    green '  Hysteria 2  ·  服务管理'
    echo '  ────────────────────────────────────────────────'
    echo "  Web 面板    $panel_state${HY2_LISTEN:+    $HY2_LISTEN}${autostart:+    $autostart}"
    echo "  HY2 节点    $node_state"
    if cluster_enabled; then echo '  集群模式    仅控制端提供 Web，查看状态：hy2 cluster status'; fi
    echo '  ────────────────────────────────────────────────'
    if [[ $panel == yes ]]; then
        echo '  Web 面板'
        echo '    1. 查看访问地址      2. 启动面板'
        echo '    3. 停止面板          4. 重启面板'
        echo '    5. 查看面板日志      6. 重新注册 hy2 命令'
        echo '    7. 重置面板密码      8. 更新面板'
        echo '    9. 卸载面板         10. 查看服务状态'
        if [[ $boot == enable ]]; then
            echo '   11. 修改监听设置     12. 开启面板开机自启'
        else
            echo '   11. 修改监听设置     12. 关闭面板开机自启'
        fi
    else
        echo '    1. 安装 Web 面板'
    fi
    if [[ $node == yes ]]; then
        echo
        echo '  HY2 节点'
        echo '   13. 启动节点         14. 停止节点'
        echo '   15. 重启节点         16. 修改节点配置'
        echo '   17. 查看分享链接     18. 诊断和日志'
        echo '   19. 更新节点内核     20. 卸载节点及面板'
    else
        echo '  节点安装在 Web 面板中完成。'
    fi
    if [[ $panel == no && ( $node == yes || -f $HY2_CMD ) ]]; then
        echo
        echo '    6. 重新注册 hy2 命令'
        if [[ -f $HY2_CMD ]]; then echo '   21. 卸载 hy2 命令'; fi
    fi
    echo '   22. 集群管理帮助（hy2 cluster help）'
    echo '    0. 退出'
    echo
    while IFS= read -rp '请选择操作：' choice; do
        case $choice in
            0) return 0 ;;
            1) if [[ $panel == yes ]]; then panel_info; else panel_command install; fi; return $? ;;
            6) if [[ $panel == yes || $node == yes || -f $HY2_CMD ]]; then with_config_lock registerhy2; return $?; fi ;;
            21) if [[ $panel == no && -f $HY2_CMD ]]; then with_config_lock unregisterhy2; return $?; fi ;;
            22) cluster_usage; return $? ;;
        esac
        if [[ $panel == yes ]]; then
            case $choice in
                2) panel_command start; return $? ;;
                3) panel_command stop; return $? ;;
                4) panel_command restart; return $? ;;
                5) panel_command log; return $? ;;
                7) panel_command reset; return $? ;;
                8) panel_command update; return $? ;;
                9) panel_command remove; return $? ;;
                10) panel_command status; return $? ;;
                11) panel_command listen; return $? ;;
                12) panel_command "$boot"; return $? ;;
            esac
        fi
        if [[ $node == yes ]]; then
            case $choice in
                13) with_config_lock systemctl start "$HY_SERVICE"; return $? ;;
                14) with_config_lock systemctl stop "$HY_SERVICE"; return $? ;;
                15) with_config_lock restart_service; return $? ;;
                16) with_config_lock changeconf; return $? ;;
                17) with_config_lock showconf; return $? ;;
                18) diagmenu; return $? ;;
                19) with_config_lock update_core; return $? ;;
                20) with_config_lock unsthysteria; return $? ;;
            esac
        fi
        yellow '请输入菜单中列出的编号，输入 0 退出。'
    done
    return 0
}

usage(){
    cat << EOF
用法：hy2 [命令]
  (无参数)   打开管理菜单
  diag       一键排查并生成报告
  log        实时跟踪服务日志
  status     查看服务状态
  restart    重启服务
  show       显示客户端配置 / 分享链接
  update     更新 Hysteria 2 内核，保留配置与证书
  panel      打开统一服务菜单
  panel start | stop | restart | status | log     管理 Web 面板服务
  panel enable | disable                          设置面板开机自启
  panel install | info | reset | update | standalone | remove
  panel listen    设置面板监听端口、范围和 HTTP/HTTPS 协议
  panel tunnel <完整域名|off>    设置或取消本机面板的 Cloudflare Tunnel 域名
  cluster init <名称> <地址> | join <名称> [地址] | recover | status | leave
  地址：https://域名[:端口]、IP:端口 或 auto（优先已配置的 Tunnel）
  cluster help   查看集群管理、邀请、移交和选举命令
EOF
}

main(){
    check_root
    check_os
    case "${1:-}" in
        "" )        menu ;;
        diag )      diag_with_report ;;
        log|logs )  journalctl -u "$HY_SERVICE" -f ;;
        status )    systemctl status "$HY_SERVICE" --no-pager ;;
        restart )   with_config_lock restart_service ;;
        show )      with_config_lock showconf ;;
        update )    with_config_lock update_core ;;
        panel )     panel_command "${@:2}" ;;
        cluster )   cluster_command "${@:2}" ;;
        -h|--help|help ) usage ;;
        * )         usage; exit 1 ;;
    esac
}

if [[ -z ${BASH_SOURCE[0]:-} || ${BASH_SOURCE[0]} == "$0" ]]; then
    main "$@"
fi
