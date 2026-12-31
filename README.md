# Hysteria 2 个人管理面板与安装脚本

仅支持 **Debian 11 / 12 / 13 amd64**，需要 root 和 systemd。可单独使用 `hy2` 命令，也可加装中文 Web 面板。面板为单个 Rust 原生程序，内嵌 React 前端，服务器无需安装 Node.js、Rust 或数据库服务。

结束后输出分享链接、二维码、YAML/JSON 客户端配置和 Clash 单行节点，可以扫码，也可以复制链接从剪贴板导入。

推荐使用 [NekoBox](https://github.com/MatsuriDayo/NekoBoxForAndroid/releases)（手机一般选 `arm64-v8a` 版本）。

## 一键安装

以 root 在 Debian amd64 上运行，打开安装菜单：

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/main/Hy2Installer.sh)
```

- **首次安装**：选择 `1. 安装 Hysteria 2`，完成后按提示选择是否安装 Web 面板。
- **已有本脚本安装的节点**：选择 `9. 个人 Web 面板` → `1. 安装面板`。原配置和节点证书会保留，启用流量统计时 HY2 会短暂重启。

选择安装面板后，脚本会自动下载并校验面板程序。仅有 IPv4 或 IPv6 出口时，可给 `curl` 添加 `-4` 或 `-6`。

### 面板访问

| 模式 | 访问方式 |
| --- | --- |
| SSH 隧道（默认） | 在自己的电脑执行 `ssh -N -L 8443:127.0.0.1:8443 root@服务器地址`，浏览器打开 `http://127.0.0.1:8443`。端口以安装输出为准。 |
| IP 自签 HTTPS | 仅向可信来源放行面板 TCP 端口。在 SSH 终端通过 `hy2 panel info` 获取面板证书 SHA-256，和浏览器中该证书的指纹逐字核对后再输入密码。 |
| 域名 HTTPS | 先将域名解析到服务器，放行面板 TCP 端口；Certbot 独立验证和续期需公网能访问 TCP 80，且该端口未被其他程序占用。 |

面板使用独立管理密码。会话有效期 8 小时，修改密码或重启面板会注销现有会话。节点二维码、导出配置和分享链接均含节点密码，请勿公开。不要将本机统计端口 `19999` 暴露到公网。

面板展示客户端视角的上传、下载和在线设备连接数，流量按 UTC 日期累计，统计从启用采样开始，不等同于云厂商计费流量。修改配置前可创建一份本机备份，包含节点配置、凭据、证书和私钥。新备份替换旧备份，恢复会覆盖当前节点设置。

### 自签节点证书与 pinSHA256

节点证书和面板 HTTPS 证书是两张不同的证书。HY2 客户端的 `tls.pinSHA256`、分享 URI 的 `pinSHA256` 均为**节点叶证书 DER 的 SHA-256**。可在服务器核对：

```sh
openssl x509 -in /etc/hysteria/cert.crt -noout -fingerprint -sha256
```

忽略冒号和大小写即可比较。自签节点使用 `insecure: true` 跳过公共 CA 验证，同时由支持固定指纹的客户端校验证书。第三方客户端可能忽略导入字段，务必核对；不支持时请使用[官方客户端配置](https://v2.hysteria.network/zh/docs/advanced/Full-Client-Config/)。旧节点请重新导入带指纹的配置。重新签发或恢复不同证书后，原指纹不再匹配，需要重新导入。

## 管理命令
安装完成后可直接使用 `hy2`：

| 命令 | 作用 |
| --- | --- |
| `hy2` | 打开管理菜单 |
| `hy2 diag` | 一键排查，并生成打码后的报告 `/root/hy2-diag-*.txt` |
| `hy2 log` | 实时跟踪服务日志 |
| `hy2 status` | 查看服务状态 |
| `hy2 restart` | 重启服务 |
| `hy2 show` | 显示客户端配置 / 分享链接 / 二维码 |
| `hy2 update` | 更新 HY2 核心 |
| `hy2 panel install` | 加装 Web 面板 |
| `hy2 panel info` | 查看面板地址与证书信息 |
| `hy2 panel reset` | 重置管理密码 |
| `hy2 panel update` | 更新面板 |
| `hy2 panel remove` | 单独卸载面板 |

## 连不上怎么办
先运行 `hy2 diag`。它会检查：服务状态与崩溃重启、证书有效期与私钥匹配、文件权限、UDP 端口监听与占用、端口跳跃转发规则、ufw/nftables/iptables、公网 IP、DNS、时间同步、UDP 缓冲区、伪装站可达性、服务日志里的 ERROR/FATAL，最后用本机 hysteria 客户端**自连一次**验证鉴权、TLS 和服务器出站。

如果自连测试通过但手机仍连不上，问题基本在服务器之外：云厂商安全组没放行 UDP 端口，或本地网络限制 UDP。

## 文件位置
- `/etc/hysteria/config.yaml` 服务端配置（640，root:hysteria）
- `/etc/hysteria/hy2.env` 脚本保存的参数（600）
- `/etc/sysctl.d/99-hysteria.conf` UDP 缓冲区调优
- `/etc/hy2-panel/` 面板监听设置、统计密钥与 HTTPS 证书
- `/var/lib/hy2-panel/` 管理密码哈希和流量数据库

## GitHub Actions 自动构建

每次推送 `main` 或在 [Actions](https://github.com/Rczlin/Hysteria2EazyInstaller/actions/workflows/panel.yml) 对 `main` 选择 **Run workflow**，测试通过后自动更新 `dist` 分支的下载文件。它只保留最新快照，请勿在上面开发。PR 只测试和生成构建产物。构建失败不会替换现有下载。

面板显示源码提交号的前 12 位，可与 [SOURCE_COMMIT](https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/refs/heads/dist/SOURCE_COMMIT) 对照。在面板中选择更新或执行 `hy2 panel update` 即可安装最新构建。自动发布不会主动重启你的服务器或替换正在运行的面板。

## 从源码构建

在 Linux amd64 构建机上安装 Node.js 24、Rust stable（rustup）、`build-essential` 和 `musl-tools`。从仓库根目录执行：

```sh
npm ci --prefix web
npm run build --prefix web
rustup target add x86_64-unknown-linux-musl
cargo test --release --locked --manifest-path panel/Cargo.toml --target x86_64-unknown-linux-musl
cargo build --locked --manifest-path panel/Cargo.toml --release --target x86_64-unknown-linux-musl
bash scripts/package.sh
```

构建产物和 SHA-256 校验文件位于 `release/` 目录。
