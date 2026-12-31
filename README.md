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

面板使用独立管理密码。会话有效期 8 小时，修改管理密码或重启面板会注销现有会话。节点二维码、导出配置和分享链接均含节点密码，请勿公开。认证服务 `127.0.0.1:19998` 和统计服务 `127.0.0.1:19999` 只供本机使用，请勿向公网转发或开放。

面板展示客户端视角的上传、下载和在线连接数，流量按 UTC 日期累计。统计从启用采样开始，与云厂商计费流量可能有差异。

### 用 Rust 面板管理节点密码

安装或更新面板后，节点沿用原来的认证方式。若要分别管理手机和电脑，可按以下顺序操作。

1. 打开 **概览 → 设备密码 → 启用面板认证**。运行中的 HY2 会短暂重启一次，已停止的节点保持停止。原节点密码会迁移为「默认密码」，原链接仍能连接。
2. 点 **添加设备**，给手机、电脑等分别命名。面板为每项生成一个随机密码，最多 64 项，含默认密码。点 **分享**，将各自的链接、二维码或配置导入对应客户端。
3. 在 **连接来源** 核对设备名和出口 IP，在 **设备密码** 查看在线连接、累计下载和上传。确认各台设备都已使用独立链接后，**停用默认密码**，让原共享链接失效。
4. 遇到异常用量时，停用或更换对应密码即可阻止用旧密码新建连接，平时无需重启节点。面板会尝试断开检测到的在线连接，HY2 仍可能保留部分已有连接。要立即断开全部连接，请先停用泄露的密码，再执行 `hy2 restart`，这会让其他客户端也短暂断线。

HY2 使用[官方 HTTP 认证接口](https://v2.hysteria.network/zh/docs/advanced/Full-Server-Config/)向本机 Rust 服务校验密码。认证由 `hy2-auth.socket` 和 `hy2-auth.service` 单独提供，重启 Web 服务不影响认证。认证服务不可用时，新连接会被拒绝。排查时可运行 `hy2 diag` 或 `systemctl status hy2-auth.socket hy2-auth.service`。

启用后，当前的 `config.yaml` 和 `hy2.env` 不再保存客户端密码。为支持再次导出，面板加密保存设备密码，密钥单独存放。请妥善保管服务器权限、配置中的认证地址和面板登录密码。切回独立认证可执行 `hy2 panel standalone`。**切回或卸载已接管认证的面板会删除所有设备密码，生成新的随机节点密码**，之后请用 `hy2 show` 重新导入。

**备份与恢复**　面板的本机节点备份包含配置、证书和私钥。新备份会替换旧备份。独立模式备份包含当时的节点密码，迁移前的旧备份也可能保留原密码。面板认证模式下，节点备份不包含设备密码库和解密密钥，恢复配置会保留当前设备密码及停用状态。面板拒绝恢复认证模式不同的备份。迁移服务器时请另行安全备份设备密码库及其配套密钥。

### 排查节点流量被盗用

登录面板后打开 **连接来源**，或点概览中「在线连接」旁的来源提示。面板从服务器现有的 systemd 日志中提取 HY2 认证成功的连接，按来源 IP 汇总。点「记录」查看每次连接的时间和来源端口。首次使用时，核对自己的网络出口后再点「标为常用」。常用标记保存在服务器的 `/var/lib/hy2-panel/known-sources.json`，最多 256 个，只影响面板提示，不改变节点访问权限。

- 可选近 1 小时、24 小时或 7 天，最多读取最近 2,000 条匹配日志。打开概览或来源页时每分钟刷新一次，记录按浏览器所在时区显示。日志轮转、日志级别高于 info 或连接建立于所选时段前，都可能让记录不完整。
- 「待核对」表示曾成功连接且没有常用标记的 IP。切换 Wi-Fi、移动网络、动态地址和共享出口都会影响判断。同一设备重连会产生多条记录。本机回环连接单独列出，可能来自 `hy2 diag` 自检。
- 启用面板认证后，可以按 IP 或设备名搜索。**设备名表示这次连接使用了哪个密码**。多人共用一个链接时，流量合并统计，无法通过 IP 确认具体使用者，也无法按 IP 拆分用量。分设备用量从支持该功能的面板开始采样时累计。
- 仍使用独立共享密码时，如确认泄露，请在 **节点配置** 更换 **节点密码**，保存并重启，再给自己的设备重新导入。修改面板管理密码不会让旧节点链接失效。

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
| `hy2 show` | 显示客户端配置、分享链接和二维码。面板认证时使用默认密码，默认密码停用后请到面板选择其他设备分享 |
| `hy2 update` | 更新 HY2 核心 |
| `hy2 panel install` | 加装 Web 面板 |
| `hy2 panel info` | 查看面板地址与证书信息 |
| `hy2 panel reset` | 重置管理密码 |
| `hy2 panel update` | 更新面板 |
| `hy2 panel standalone` | 保留面板，移除设备密码并切回独立随机密码 |
| `hy2 panel remove` | 卸载面板。若已启用面板认证，会先切回独立随机密码 |

## 连不上怎么办
先运行 `hy2 diag`。它会检查：服务状态与崩溃重启、证书有效期与私钥匹配、文件权限、UDP 端口监听与占用、端口跳跃转发规则、ufw/nftables/iptables、公网 IP、DNS、时间同步、UDP 缓冲区、伪装站可达性、服务日志里的 ERROR/FATAL，最后用本机 hysteria 客户端**自连一次**验证鉴权、TLS 和服务器出站。

如果自连测试通过但手机仍连不上，问题基本在服务器之外：云厂商安全组没放行 UDP 端口，或本地网络限制 UDP。

## 文件位置
- `/etc/hysteria/config.yaml` 服务端配置（640，root:hysteria）
- `/etc/hysteria/hy2.env` 脚本保存的参数（600）
- `/etc/sysctl.d/99-hysteria.conf` UDP 缓冲区调优
- `/etc/hy2-panel/` 面板监听设置、统计密钥和 HTTPS 证书。启用面板认证后还包含认证标记 `auth.enabled`、认证路径密钥 `auth.secret` 和设备密码库密钥 `devices.key`
- `/var/lib/hy2-panel/` 管理密码哈希、流量数据库、常用来源和加密设备密码库 `devices.bin`

## 从本地安装包更新面板

在已有 HY2 节点的 Debian amd64 服务器上，将可信的安装包及配套校验文件放入空目录。以 root 进入该目录，校验通过后再解压。

```bash
sha256sum -c hy2-debian-amd64.tar.gz.sha256 && tar -xzf hy2-debian-amd64.tar.gz
```

- 已装面板时执行 `bash ./install.sh panel update`，等待后台重启后重新登录。可通过 `journalctl -u hy2-panel-upgrade -n 30 --no-pager` 查看升级结果。
- 尚未安装面板时执行 `bash ./install.sh panel install`，根据提示设置访问方式和面板密码。
- 首次启用面板认证会自动升级可识别的未修改旧版管理脚本。若提示更新 `hy2` 命令，请先保存自己的脚本改动，再从解压目录运行 `bash ./install.sh`，选 `6` 注册配套版本。手动修改过的节点 YAML 不会被自动覆盖。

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
