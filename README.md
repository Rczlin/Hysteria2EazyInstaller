# Hysteria 2 个人管理面板与安装脚本

仅支持 **Debian 11 / 12 / 13 amd64**，需要 root 和 systemd。先启动中文 Web 面板，登录后在网页里安装并管理 Hysteria 2 节点。`hy2` 命令保留了面板监听设置、密码重置和节点维护功能。面板为单个 Rust 程序，内嵌 React 前端，服务器无需安装 Node.js、Rust 或数据库服务。

安装完成后可以直接扫码，或复制分享链接、YAML / JSON 客户端配置和 Clash 单行节点。

推荐使用 [NekoBox](https://github.com/MatsuriDayo/NekoBoxForAndroid/releases)（手机一般选 `arm64-v8a` 版本）。

## 一键安装

以 root 在 Debian amd64 服务器上运行以下命令。

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/main/Hy2Installer.sh)
```

1. **安装面板**。在服务管理菜单选 `1`，依次选择监听端口、范围和协议。三次回车会使用默认值 `127.0.0.1:8443` 和自动协议（本机 HTTP）。安装成功后会输出访问地址和随机生成的面板密码，**密码仅显示一次**，请及时保存。选 `0` 退出菜单不会安装任何服务。
2. **在网页安装节点**。按终端提示打开面板并登录，填写节点 UDP 端口（默认 `443`）。节点密码留空会自动生成，可在高级设置中调整 SNI、伪装站点和限速。点击 **安装并启动**，面板会下载并校验官方内核，签发节点证书、配置本机认证和开机启动。刷新页面可以继续查看状态。
3. **连接节点**。在云服务商安全组放行所选 UDP 端口或端口范围。安装完成后将链接或二维码导入客户端，确认连接成功后进入概览。默认仅有一条由 Rust 面板管理的节点密码，可以一直共用。

**已有本脚本安装的节点**，在菜单选 `1` 加装面板，保留原节点配置、密码和证书。启用流量统计时，运行中的节点会短暂重启。若发现节点文件不全、残留服务或同名账户，面板会暂停安装，避免覆盖已有数据。

**已有旧版面板**，在旧版的 **面板管理 → 版本与更新** 中点击 **检查更新**，发现新版本后点击 **更新面板**；也可以运行 `hy2 panel update`。升级会同步可识别的未修改旧版管理脚本，自定义脚本需自行核对改动。

### 监听端口、范围和协议

执行 **`hy2 panel listen`** 或在统一菜单选 `11` 可修改监听设置。TCP 端口范围为 1024–65535，保留 19998 和 19999。下表以默认的自动协议为例。

| 监听范围 | 如何连接 |
| --- | --- |
| `1` 或 `127.0.0.1`（默认） | 仅本机。在自己的电脑执行 `ssh -N -L 8443:127.0.0.1:8443 root@服务器地址`，保持连接，浏览器打开 `http://127.0.0.1:8443`。端口以安装输出为准。 |
| `2` 或 `0.0.0.0` | 监听所有 IPv4 网卡。新面板自动使用 HTTPS，通过服务器可达的 IPv4 和所选端口访问。脚本会尝试查询公网 IPv4，探测失败时会显示本机地址。 |
| 本机网卡的 IPv4 地址 | 仅绑定该地址。例如填写 `10.0.0.2` 后，可在对应网络打开 `https://10.0.0.2:8443/`。 |

第三项支持 `1` 自动、`2` HTTP、`3` HTTPS，也可以输入 `auto`、`http`、`https`。自动模式下，仅本机用 HTTP，其他地址用 HTTPS，已有域名证书的旧配置继续使用 HTTPS。所有监听范围都可手动指定协议，回车保留当前选项，选完直接保存。**非本机 HTTP 会明文传输密码、会话和节点分享信息，公网直连请使用 HTTPS。**

使用自签 HTTPS 时，请先在 SSH 终端运行 `hy2 panel info`，核对浏览器中的证书 SHA-256 指纹，再输入面板密码。只向可信来源放行面板 TCP 端口。旧版已配置的域名证书和续期设置会保留，仍使用原域名访问。

修改监听设置后，正在运行的面板会重启，已停止的面板保持停止。若重启失败会尝试恢复旧配置。停止或重启面板不会停止节点和独立的认证服务。面板停止期间暂停流量采样，启动后继续采样。

面板使用独立管理密码。会话有效期 8 小时，修改管理密码或重启面板会注销现有会话。节点二维码、导出配置和分享链接均含节点密码，请勿公开。认证服务 `127.0.0.1:19998` 和统计服务 `127.0.0.1:19999` 只供本机使用，请勿向公网转发或开放。

面板展示客户端视角的上传、下载和在线连接数，流量按 UTC 日期累计。统计从启用采样开始，与云厂商计费流量可能有差异。

### 通过 Cloudflare Tunnel 登录

如果在本机能登录，通过 Tunnel 却一直提示密码错误，旧版可能在验证密码前就拒绝了外部域名或 HTTPS 来源。先在服务器上运行 `hy2 panel update`，等待后台更新结束。使用本机 HTTP 回源时，按以下步骤配置。

1. 运行 `hy2 panel info` 查看当前地址。需要调整时用 `hy2 panel listen`，选择端口、仅本机和自动协议。
2. 在服务器运行 `hy2 panel tunnel panel.example.com`，把示例替换成 Tunnel 对外使用的完整域名，不带协议、端口和路径。这条命令仅设置面板认可的域名，运行中的面板会重启。它不会创建 Tunnel 或修改 Cloudflare 账户。
3. 同机 cloudflared 的服务地址填 `http://127.0.0.1:8443`（端口按实际替换），将 **HTTP Host Header** 留空，让原始域名、`X-Forwarded-Proto: https` 和 `CF-Connecting-IP` 到达面板。若手动选择 HTTPS 回源，请同步修改服务地址，并让 cloudflared 信任面板证书且校验证书名称。
4. 浏览器打开 `https://panel.example.com/`，使用原管理密码。建议为此域名启用 Cloudflare Access 和强制 HTTPS。无需向公网开放面板 TCP 端口。

仅当面板监听 `127.0.0.1`，且来自本机的请求匹配指定域名和 HTTPS 转发信息时，面板才按 Cloudflare 提供的客户端 IP 限流和记录审计。请确保同机进程可信。仅修改本机端口或协议会保留域名，切换到非本机监听会自动清除。运行 `hy2 panel tunnel off` 可单独取消授权。

### 查看管理面板登录审计

打开 **面板 → 登录审计**，可按 IP、时间和结果筛选。尚未安装节点时也可以从安装页点「登录审计」进入。「登录概览」显示最近一次成功登录和近 24 小时的统计，时间以浏览器所在时区显示。发现陌生的成功登录时，请先限制面板访问范围，再修改面板密码使所有会话失效，并检查节点配置和设备密码。

- 从升级后开始记录管理员登录的成功、密码错误、限流及服务异常。访问登录页、域名或来源校验不通过、退出和改密均不计入。HY2 节点的连接另见 **来源** 页面。
- 记录时间、来源 IP、浏览器和系统类别、HTTP / HTTPS、结果及次数。SSH 转发可能显示本机地址。浏览器和系统信息由客户端提供，仅供参考。审计不保存密码、Cookie、令牌或原始请求头。
- 最长保留 30 天，成功最多 1,000 条，其他结果合计最多 2,000 条。同一 IP、浏览器、系统和协议在同一分钟内的限流请求合并，显示最近时间和次数。限流记录约每秒批量写入，突然停机可能丢失尚未写入的记录。存储异常或队列已满时，面板会提示记录可能不完整。
- 仅已登录的管理员可以从网页读取审计。记录保存在本机 `/var/lib/hy2-panel/login-audit.db`，正常更新或重启保留，卸载面板时清除。拥有服务器文件权限的人可以改动这份记录。

### 用 Rust 面板管理节点密码

**新装节点已启用面板认证**，使用同一条链接时无需添加设备。已有节点沿用原认证方式。若要分别管理手机和电脑，可按以下顺序操作。

1. 打开 **设备** 页面。若仍使用独立密码，点击 **启用面板认证**。运行中的 HY2 会短暂重启一次，已停止的节点保持停止。原节点密码会迁移为「默认密码」，原链接仍能连接。
2. 点 **添加设备**，给手机、电脑等分别命名。面板为每项生成一个随机密码，最多 64 项，含默认密码。点 **分享**，将各自的链接、二维码或配置导入对应客户端。
3. 在 **来源** 核对设备名和出口 IP，在 **设备** 查看在线连接、累计下载和上传。确认各台设备都已使用独立链接后，**停用默认密码**，让原共享链接失效。
4. 遇到异常用量时，停用或更换对应密码即可阻止用旧密码新建连接，平时无需重启节点。面板会尝试断开检测到的在线连接，HY2 仍可能保留部分已有连接。要立即断开全部连接，请先停用泄露的密码，再执行 `hy2 restart`，这会让其他客户端也短暂断线。

HY2 使用[官方 HTTP 认证接口](https://v2.hysteria.network/zh/docs/advanced/Full-Server-Config/)向本机 Rust 服务校验密码。认证由 `hy2-auth.socket` 和 `hy2-auth.service` 单独提供，重启 Web 服务不影响认证。认证服务不可用时，新连接会被拒绝。排查时可运行 `hy2 diag` 或 `systemctl status hy2-auth.socket hy2-auth.service`。

启用后，当前的 `config.yaml` 和 `hy2.env` 不再保存客户端密码。为支持再次导出，面板加密保存设备密码，密钥单独存放。请妥善保管服务器权限、配置中的认证地址和面板登录密码。切回独立认证可执行 `hy2 panel standalone`。**切回或卸载已接管认证的面板会删除所有设备密码，生成新的随机节点密码**，之后请用 `hy2 show` 重新导入。

**备份与恢复**　面板的本机节点备份包含配置、证书和私钥。新备份会替换旧备份。独立模式备份包含当时的节点密码，迁移前的旧备份也可能保留原密码。面板认证模式下，节点备份不包含设备密码库和解密密钥，恢复配置会保留当前设备密码及停用状态。面板拒绝恢复认证模式不同的备份。迁移服务器时请另行安全备份设备密码库及其配套密钥。

### 排查节点流量被盗用

登录面板后打开 **来源**，或点概览中「在线连接」旁的来源提示。面板从服务器现有的 systemd 日志中提取 HY2 认证成功的连接，按来源 IP 汇总。点「记录」查看每次连接的时间和来源端口。首次使用时，核对自己的网络出口后再点「标为常用」。常用标记保存在服务器的 `/var/lib/hy2-panel/known-sources.json`，最多 256 个，只影响面板提示，不改变节点访问权限。

- 可选近 1 小时、24 小时或 7 天，最多读取最近 2,000 条匹配日志。打开概览或来源页时每分钟刷新一次，记录按浏览器所在时区显示。日志轮转、日志级别高于 info 或连接建立于所选时段前，都可能让记录不完整。
- 「待核对」表示曾成功连接且没有常用标记的 IP。切换 Wi-Fi、移动网络、动态地址和共享出口都会影响判断。同一设备重连会产生多条记录。本机回环连接单独列出，可能来自 `hy2 diag` 自检。
- 启用面板认证后，可以按 IP 或设备名搜索。**设备名表示这次连接使用了哪个密码**。多人共用一个链接时，流量合并统计，无法通过 IP 确认具体使用者，也无法按 IP 拆分用量。分设备用量从支持该功能的面板开始采样时累计。
- 仍使用独立共享密码时，如确认泄露，请在 **配置** 页面更换 **节点密码**，保存并重启，再给自己的设备重新导入。修改面板管理密码不会让旧节点链接失效。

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
| `hy2` 或 `hy2 panel` | 打开与在线安装脚本相同的服务菜单，分别查看面板与节点状态 |
| `hy2 diag` | 一键排查，并生成打码后的报告 `/root/hy2-diag-*.txt` |
| `hy2 log` | 实时跟踪节点日志 |
| `hy2 status` | 查看节点状态 |
| `hy2 restart` | 重启节点 |
| `hy2 show` | 显示客户端配置、分享链接和二维码。面板认证时使用默认密码，默认密码停用后请到面板选择其他设备分享 |
| `hy2 update` | 更新 HY2 核心 |
| `hy2 panel install` | 安装 Web 面板，可在没有节点的服务器上运行 |
| `hy2 panel info` | 查看面板地址与证书信息 |
| `hy2 panel listen` | 设置监听端口、范围和 HTTP / HTTPS 协议 |
| `hy2 panel tunnel panel.example.com` / `hy2 panel tunnel off` | 设置或取消本机面板信任的 Cloudflare Tunnel 域名 |
| `hy2 panel start` / `stop` / `restart` | 启动、停止或重启面板和管理助手，保留开机自启设置 |
| `hy2 panel enable` / `disable` | 开启或关闭面板开机自启，当前运行状态保持不变 |
| `hy2 panel status` / `log` | 查看面板服务状态或最近 80 条日志 |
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
- `/var/lib/hy2-panel/` 管理密码哈希、登录审计库 `login-audit.db`、流量数据库、常用来源和加密设备密码库 `devices.bin`

## 从本地安装包更新面板

将可信的[安装包](https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/refs/heads/dist/hy2-debian-amd64.tar.gz)及[校验文件](https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/refs/heads/dist/hy2-debian-amd64.tar.gz.sha256)放入空目录。以 root 进入该目录，校验通过后再解压。包内含面板和配套脚本，安装系统依赖和节点内核仍需联网。

```bash
sha256sum -c hy2-debian-amd64.tar.gz.sha256 && tar -xzf hy2-debian-amd64.tar.gz
```

- 已装面板时执行 `bash ./install.sh panel update`，等待后台重启后重新登录。可通过 `journalctl -u hy2-panel-upgrade -n 30 --no-pager` 查看升级结果。
- 尚未安装面板时执行 `bash ./install.sh` 选 `1`，或执行 `bash ./install.sh panel install` 直接设置监听端口、范围和协议。
- 若提示更新 `hy2` 命令，请先保存自己的脚本改动，再从解压目录运行 `bash ./install.sh`，选 `6` 注册配套版本。手动修改过的节点 YAML 不会被自动覆盖。

## 在面板里检查和安装更新

打开 **面板 → 版本与更新 → 检查更新**。尚未安装节点时，展开安装页底部的 **面板版本与更新** 也有同一入口（不含内核更新）。面板按需从本仓库的 `dist/SOURCE_COMMIT` 读取最新发布版，并查询 `main` 的最新提交。主分支若有尚未发布的改动，会另行提示。主分支查询受限时仍可查看已发布版本。

有新版本时点击 **更新面板** 并确认。服务器会重新核对发布版本、SHA-256 和下载程序的版本号。如果发布版在检查后发生变化，请重新检查再安装。更新完成后网页会重新连接，登录时会核对实际运行版本。启动检查失败会尝试回滚，可在服务器上用 `journalctl -u hy2-panel-upgrade -n 30 --no-pager` 查看结果。更新面板不会重装节点，更新 Hysteria 2 内核有单独的按钮。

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
