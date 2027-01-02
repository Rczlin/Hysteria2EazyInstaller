mod web;

pub(crate) use web::{setup_info, web_setup};

use super::{Cluster, Identity, Member, Registry, wire};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, ErrorKind, IsTerminal, Read},
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
    time::timeout,
};

const SOCKET: &str = "admin.sock";
const PENDING: &str = "pending.json";
const MAX_TICKET: usize = 16384;
const USAGE: &str = "用法: hy2 cluster init <名称> <IP:端口> | join <名称> [IP:端口]（从标准输入读取邀请）| recover | leave | port | status | invite | transfer <ID> | promote | auto on|off | remove <ID> | edit <ID> <名称> [分组]";
const ACTIVE: &str = "集群正在运行或变更中，请先停止 hy2-panel 服务";
const INVALID_TICKET: &str = "邀请无效，请从当前控制节点获取完整的新邀请";

type Ticket = (String, Member, String);

pub fn invitation(cluster: &str, voter: &Member, secret: &str) -> Result<String> {
    ensure!(voter.addr.is_some(), "仅候选节点可以签发邀请");
    // Encode only public routing information and the one-use credential.
    Ok(hex::encode(serde_json::to_vec(&(cluster, voter, secret))?))
}

fn decode_ticket(text: &str) -> Result<Ticket> {
    ensure!(text.len() <= MAX_TICKET, INVALID_TICKET);
    // Neither a hex nor a serde error may echo any part of the invitation.
    let (cluster, voter, secret): (String, Member, String) = hex::decode(text)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .context(INVALID_TICKET)?;
    let token = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    ensure!(
        token(&cluster) && token(&secret) && voter.addr.is_some() && super::valid_member(&voter),
        INVALID_TICKET
    );
    Ok((cluster, voter, secret))
}

fn read_ticket() -> Result<Ticket> {
    let stdin = io::stdin();
    ensure!(
        !stdin.is_terminal(),
        "请通过标准输入管道传入邀请，不要将邀请作为命令参数"
    );
    let mut line = String::new();
    stdin
        .lock()
        .take((MAX_TICKET + 2) as u64)
        .read_line(&mut line)?;
    decode_ticket(line.trim_end_matches(['\r', '\n']))
}

fn valid_seed(seed: &Registry, me: &Member, voter: &Member) -> bool {
    me.id != voter.id
        && seed.members.get(&me.id) == Some(me)
        && seed
            .members
            .get(&voter.id)
            .is_some_and(|m| m.addr == voter.addr && m.key == voter.key && m.cert == voter.cert)
        && seed
            .members
            .iter()
            .all(|(&id, m)| id == m.id && super::valid_member(m))
}

fn registered_seed(response: Value, me: &Member, voter: &Member) -> Result<Registry> {
    let seed: Registry = serde_json::from_value(response)
        .ok()
        .context("控制节点返回的成员列表无效")?;
    ensure!(
        valid_seed(&seed, me, voter),
        "控制节点返回的身份或角色不匹配"
    );
    Ok(seed)
}

fn endpoint(text: &str) -> Result<SocketAddr> {
    let addr: SocketAddr = text
        .parse()
        .context("候选节点地址应为 IP:端口 或 [IPv6]:端口")?;
    ensure!(
        addr.port() != 0
            && !addr.ip().is_unspecified()
            && !addr.ip().is_multicast()
            && !matches!(addr, SocketAddr::V6(a) if a.scope_id() != 0 || a.ip().to_ipv4_mapped().is_some())
            && !matches!(addr.ip(), std::net::IpAddr::V4(ip) if ip.is_broadcast()),
        "请使用其他候选节点可访问的具体 IP 和非零端口"
    );
    Ok(addr)
}

// Adding an unusable second voter would immediately cost the cluster quorum.
async fn check_endpoint(addr: SocketAddr) -> Result<()> {
    tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("无法监听候选节点地址 {addr}，请检查本机 IP、端口占用和权限"))?;
    Ok(())
}

fn labels(name: &str, group: &str) -> Result<()> {
    ensure!(
        super::valid_labels(name, group),
        "名称不能为空，名称和分组各限 64 字节且不能包含控制字符"
    );
    Ok(())
}

fn check_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        path.is_absolute()
            && path.parent().is_some()
            && fs::canonicalize(path)? == path
            && meta.is_dir()
            && meta.permissions().mode() & 0o022 == 0,
        "集群目录必须是安全的绝对路径，不能使用符号链接或允许其他用户写入"
    );
    Ok(())
}

// Hold the directory lock across enrollment, offline cleanup or the entire
// lifetime of the listener. A leftover socket is not proof of a live service.
async fn exclusive(path: &Path) -> Result<fs::File> {
    check_dir(path)?;
    let lock = fs::File::open(path)?;
    lock.try_lock().context(ACTIVE)?;
    let socket = path.join(SOCKET);
    match socket.symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.file_type().is_socket(), "集群控制路径不是 Unix 套接字");
            match timeout(Duration::from_secs(2), UnixStream::connect(&socket)).await {
                Ok(Err(e)) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(socket)?,
                Ok(Err(e)) => return Err(e.into()),
                _ => bail!(ACTIVE),
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(lock)
}

fn regular_file(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) => {
            ensure!(
                meta.is_file(),
                "集群状态路径不是普通文件: {}",
                path.display()
            );
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn pending_voter(identity: &Identity) -> Result<&Member> {
    let seed = &identity.seed;
    let voter = seed.members.get(&seed.preferred).context("缺少邀请节点")?;
    ensure!(
        seed.members.len() == 2
            && identity.me.addr.is_some()
            && voter.addr.is_some()
            && identity.me.addr != voter.addr
            && valid_seed(seed, &identity.me, voter),
        "待恢复的候选节点身份无效"
    );
    Ok(voter)
}

// This roster pins the inviter for recovery. It is never a Raft bootstrap seed.
fn save_pending(
    path: &Path,
    lock: &fs::File,
    identity: &mut Identity,
    voter: &Member,
) -> Result<()> {
    identity.seed.preferred = voter.id;
    identity.seed.members.insert(voter.id, voter.clone());
    super::validate_identity(identity)?;
    pending_voter(identity)?;
    let mut temp = tempfile::NamedTempFile::new_in(path)?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    serde_json::to_writer(&mut temp, identity)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path.join(PENDING))?;
    lock.sync_all()?;
    Ok(())
}

fn read_pending(path: &Path) -> Result<Identity> {
    let file = path.join(PENDING);
    ensure!(regular_file(&file)?, "本机没有待恢复的候选节点身份");
    let identity = serde_json::from_slice(&fs::read(file)?)
        .ok()
        .context("无法读取待恢复的候选节点身份")?;
    super::validate_identity(&identity)?;
    pending_voter(&identity)?;
    Ok(identity)
}

fn committed(path: &Path) -> Result<Option<Identity>> {
    if !regular_file(&path.join("identity.json"))? {
        return Ok(None);
    }
    super::read_identity(path).map_err(|_| anyhow::anyhow!("无法读取集群身份"))
}

fn local_port(path: &Path) -> Result<u16> {
    if !path.try_exists()? {
        return Ok(0);
    }
    check_dir(path)?;
    let identity = match committed(path)? {
        Some(identity) => identity,
        None if regular_file(&path.join(PENDING))? => read_pending(path)?,
        None => return Ok(0),
    };
    Ok(identity.me.addr.map_or(0, |addr| addr.port()))
}

fn remove_pending(path: &Path, lock: &fs::File) -> Result<()> {
    fs::remove_file(path.join(PENDING))?;
    lock.sync_all()?;
    Ok(())
}

async fn recover(panel_port: Option<u16>) -> Result<Value> {
    let path = super::dir();
    let lock = exclusive(&path).await?;
    let mut identity = read_pending(&path)?;
    if let Some(port) = panel_port {
        let addr = identity.me.addr.context("待恢复的候选节点地址无效")?;
        ensure!(!web::reserved(addr.port(), port), "候选节点端口冲突");
        check_endpoint(addr).await?;
    }
    // A signed recovery request does not exercise the voter's TLS listener.
    axum_server::tls_rustls::RustlsConfig::from_der(
        vec![hex::decode(&identity.me.cert)?],
        hex::decode(&identity.tls_key).context("待恢复的 TLS 私钥无效")?,
    )
    .await
    .context("待恢复的 TLS 私钥无效或与证书不匹配")?;
    if let Some(saved) = committed(&path)? {
        // A crash after persisting the receipt may have left both files.
        ensure!(
            saved.cluster == identity.cluster
                && saved.me == identity.me
                && saved.signing_key == identity.signing_key
                && saved.tls_key == identity.tls_key,
            "本机已有其他集群身份，未清理待恢复的身份"
        );
        lock.sync_all()?;
    } else {
        let voter = pending_voter(&identity)?;
        let mut view = wire::call(&identity, voter, "view", json!({}))
            .await
            .map_err(|_| anyhow::anyhow!("无法确认本机已登记，请检查邀请节点连通性和成员列表"))?;
        let registry = view.get_mut("registry").context("邀请节点未返回成员列表")?;
        identity.seed = registered_seed(registry.take(), &identity.me, voter)?;
        super::save(&identity).context("保存集群身份失败，请重试 hy2 cluster recover")?;
    }
    remove_pending(&path, &lock)?;
    Ok(json!({"id":identity.me.id.to_string()}))
}

async fn cli_enroll(name: &str, addr: Option<SocketAddr>, join: bool) -> Result<Value> {
    labels(name, "")?;
    if let Some(addr) = addr {
        check_endpoint(addr).await?;
    }
    let ticket = join.then(read_ticket).transpose()?;
    enroll(name.to_owned(), addr, ticket, false).await
}

fn join_result(
    response: Result<Value>,
    me: &Member,
    voter: &Member,
    confirmation: Option<(&Path, &fs::File)>,
) -> Result<Registry> {
    let response = response.map_err(|_| {
        if me.addr.is_some() {
            return anyhow::anyhow!(
                "无法确认加入结果，请运行 hy2 cluster recover；仅在确认未登记后运行 hy2 cluster leave"
            );
        }
        anyhow::anyhow!(
            "加入失败，请检查控制节点连通性、集群多数派和邀请有效期；重试前请检查成员列表"
        )
    })?;
    // Only the pinned inviter's pre-proposal rejection rules out registration.
    if let Some((path, lock)) = confirmation
        && let Some(reply) = response.as_object()
        && let Some(rejected) = reply.get("rejected")
    {
        ensure!(
            reply.len() == 1 && rejected.as_bool() == Some(true),
            "控制节点返回的加入结果无效"
        );
        remove_pending(path, lock)?;
        bail!("控制节点拒绝加入，请检查邀请及成员列表");
    }
    registered_seed(response, me, voter)
}

async fn enroll(
    name: String,
    addr: Option<SocketAddr>,
    ticket: Option<Ticket>,
    web: bool,
) -> Result<Value> {
    let candidate = ticket.is_some() && addr.is_some();
    let path = super::dir();
    if !path.try_exists()? {
        let parent = path.parent().context("集群目录路径无效")?;
        ensure!(
            path.is_absolute() && fs::canonicalize(parent)? == parent,
            "集群目录路径无效"
        );
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        if candidate {
            fs::File::open(parent)?.sync_all()?;
        }
    }
    let lock = exclusive(&path).await?;
    ensure!(
        fs::read_dir(&path)?.next().is_none(),
        "集群目录已有数据，请检查集群状态后再操作"
    );
    let mut identity = wire::identity(name, addr)?;
    if let Some((cluster, voter, secret)) = ticket {
        ensure!(addr != voter.addr, "候选节点不能与控制节点使用同一地址");
        identity.cluster = cluster;
        if addr.is_some() {
            if web {
                let reply = wire::call(
                    &identity,
                    &voter,
                    "join",
                    json!({"token":secret,"member":identity.me,"check":true}),
                )
                .await?;
                ensure!(
                    reply == json!({"checked":true}),
                    "控制节点未确认候选节点邀请"
                );
            }
            save_pending(&path, &lock, &mut identity, &voter)?;
        }
        let confirmation = (web && candidate).then_some((path.as_path(), &lock));
        let mut request = json!({"member":identity.me,"token":secret});
        if confirmation.is_some() {
            request["confirm"] = Value::Bool(true);
        }
        let response = wire::call(&identity, &voter, "join", request).await;
        identity.seed = join_result(response, &identity.me, &voter, confirmation)?;
    }
    super::save(&identity).context("保存集群身份失败，请在控制节点检查成员列表")?;
    if candidate {
        remove_pending(&path, &lock)?;
    }
    Ok(json!({"id":identity.me.id.to_string()}))
}

fn clear_state(path: &Path) -> Result<()> {
    // Never recursively delete the directory selected by HY2_CLUSTER_DIR.
    if committed(path)?.is_none() {
        read_pending(path)?;
        fs::remove_file(path.join(PENDING))?;
        return Ok(());
    }
    let files = [
        PENDING,
        "identity.json",
        "raft.bin",
        "raft.started",
        "peers.json",
    ];
    for file in files {
        regular_file(&path.join(file))?;
    }
    // Disable cluster startup before discarding the persisted Raft log.
    for file in files {
        if let Err(e) = fs::remove_file(path.join(file))
            && e.kind() != ErrorKind::NotFound
        {
            return Err(e.into());
        }
    }
    Ok(())
}

fn control(args: &[String]) -> Result<Value> {
    let id = |s: &str| -> Result<()> {
        ensure!(
            !s.starts_with('0')
                && s.bytes().all(|b| b.is_ascii_digit())
                && matches!(s.parse::<u64>(), Ok(1..=9_007_199_254_740_991)),
            "请使用 cluster status 中显示的节点 ID"
        );
        Ok(())
    };
    Ok(match args {
        [op] if matches!(op.as_str(), "status" | "invite" | "promote") => json!({"action":op}),
        [op, value] if op == "auto" && matches!(value.as_str(), "on" | "off") => {
            json!({"action":op,"enabled":value == "on"})
        }
        [op, node] if matches!(op.as_str(), "transfer" | "remove") => {
            id(node)?;
            json!({"action":op,"id":node})
        }
        [op, node, name, rest @ ..] if op == "edit" && rest.len() <= 1 => {
            id(node)?;
            let group = rest.first().map_or("", String::as_str);
            labels(name, group)?;
            json!({"action":op,"id":node,"name":name,"group":group})
        }
        _ => bail!(USAGE),
    })
}

async fn receive(stream: &mut UnixStream, limit: u64) -> Result<Value> {
    let mut buf = Vec::new();
    stream.take(limit + 1).read_to_end(&mut buf).await?;
    ensure!(buf.len() <= limit as usize, "集群控制消息过大");
    serde_json::from_slice(&buf)
        .ok()
        .context("集群控制消息无效")
}

async fn request(data: Value) -> Result<Value> {
    let path = super::dir();
    check_dir(&path).context("找不到安全的集群目录，请先初始化或加入集群")?;
    let mut stream = UnixStream::connect(path.join(SOCKET))
        .await
        .context("无法连接本机集群控制接口，请检查 hy2-panel 服务是否运行")?;
    stream.write_all(&serde_json::to_vec(&data)?).await?;
    stream.shutdown().await?;
    let reply = receive(&mut stream, 4 * 1024 * 1024).await?;
    if let Some(error) = reply["error"].as_str() {
        bail!("{error}");
    }
    Ok(reply)
}

pub async fn run(args: Vec<String>) -> Result<()> {
    let result = match args.as_slice() {
        [op, name, addr] if op == "init" => cli_enroll(name, Some(endpoint(addr)?), false).await?,
        [op, name, rest @ ..] if op == "join" && rest.len() <= 1 => {
            cli_enroll(name, rest.first().map(|s| endpoint(s)).transpose()?, true).await?
        }
        [op] if op == "port" => {
            println!("{}", local_port(&super::dir())?);
            return Ok(());
        }
        [op] if op == "recover" => recover(None).await?,
        [op] if op == "leave" => {
            let path = super::dir();
            let lock = exclusive(&path).await?;
            clear_state(&path)?;
            lock.sync_all()?;
            json!({})
        }
        _ => {
            let data = control(&args)?;
            let response = timeout(Duration::from_secs(405), request(data))
                .await
                .context("集群请求超时，请检查状态后再操作")??;
            if args[0] == "invite" {
                let ticket = response["ticket"].as_str().context("控制节点未返回邀请")?;
                println!("{ticket}");
                return Ok(());
            }
            response
        }
    };
    println!("{result}");
    Ok(())
}

async fn handle(cluster: Cluster, mut stream: UnixStream) -> Result<()> {
    let data = timeout(Duration::from_secs(3), receive(&mut stream, 8192)).await??;
    let reply =
        if !cluster.leader() && !matches!(data["action"].as_str(), Some("status" | "promote")) {
            json!({"error":"请在具有多数派的当前控制节点上操作"})
        } else {
            cluster
                .manage(data)
                .await
                .unwrap_or_else(|e| json!({"error":e.1}))
        };
    timeout(
        Duration::from_secs(5),
        stream.write_all(&serde_json::to_vec(&reply)?),
    )
    .await??;
    Ok(())
}

pub async fn serve(cluster: Cluster) -> Result<()> {
    let dir = super::dir();
    let lock = exclusive(&dir).await?;
    ensure!(
        lock.metadata()?.permissions().mode() & 0o077 == 0,
        "集群目录权限应为 0700"
    );
    let path = dir.join(SOCKET);
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    tokio::spawn(async move {
        let _lock = lock;
        let slots = Arc::new(Semaphore::new(16));
        loop {
            let permit = slots.clone().acquire_owned().await.unwrap();
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            };
            let cluster = cluster.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = handle(cluster, stream).await;
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener as LocalListener};

    #[test]
    fn tickets_never_carry_private_keys_or_accept_nonvoters() {
        let me = wire::identity("主节点".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let secret = super::super::token();
        let encoded = invitation(&me.cluster, &me.me, &secret).unwrap();
        let bytes = hex::decode(&encoded).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains(&me.signing_key));
        assert!(!text.contains(&me.tls_key));
        let (cluster, mut voter, token) = decode_ticket(&encoded).unwrap();
        assert_eq!(cluster, me.cluster);
        assert_eq!(voter, me.me);
        assert_eq!(token, secret);
        voter.addr = None;
        assert!(invitation(&cluster, &voter, &secret).is_err());
        let bad = hex::encode(serde_json::to_vec(&(cluster, voter, &secret)).unwrap());
        assert!(decode_ticket(&bad).is_err());
    }

    #[test]
    fn malformed_tickets_do_not_leak_input_in_errors() {
        let secret = super::super::token();
        let malformed = hex::encode(format!(r#"["{secret}","{secret}","{secret}"]"#));
        for text in [
            String::new(),
            "not-hex".into(),
            malformed,
            "a".repeat(65536),
        ] {
            let error = decode_ticket(&text).unwrap_err();
            assert!(!format!("{error:#}").contains(&secret));
        }
    }

    #[test]
    fn enrollment_requires_exact_local_role_and_trusted_voter() {
        let voter = wire::identity("v".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let agent = wire::identity("a".into(), None).unwrap();
        let mut registry = voter.seed;
        registry.members.insert(agent.me.id, agent.me.clone());
        assert!(valid_seed(&registry, &agent.me, &voter.me));
        registry.members.get_mut(&agent.me.id).unwrap().addr = voter.me.addr;
        assert!(!valid_seed(&registry, &agent.me, &voter.me));
        registry.members.insert(agent.me.id, agent.me.clone());
        registry.members.remove(&voter.me.id);
        assert!(!valid_seed(&registry, &agent.me, &voter.me));
    }

    #[test]
    fn rejects_ambiguous_ids_unusable_endpoints_and_bad_labels() {
        for id in ["0", "+1", "01", "9007199254740992", "1\n"] {
            assert!(control(&["transfer".into(), id.into()]).is_err());
        }
        for addr in ["0.0.0.0:9443", "[::]:9443", "192.0.2.1:0", "224.0.0.1:123"] {
            assert!(endpoint(addr).is_err());
        }
        assert_eq!(endpoint("[::1]:9443").unwrap().port(), 9443);
        for name in ["   ", "a\nb", &"名".repeat(22)] {
            assert!(control(&["edit".into(), "1".into(), name.into()]).is_err());
        }
    }

    #[tokio::test]
    async fn occupied_voter_endpoint_fails_before_enrollment() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(check_endpoint(addr).await.is_err());
        drop(listener);
        check_endpoint(addr).await.unwrap();
    }

    #[tokio::test]
    async fn active_or_redirected_socket_cannot_be_displaced() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        let socket = path.join(SOCKET);
        let listener = LocalListener::bind(&socket).unwrap();
        assert!(exclusive(path).await.is_err());
        assert!(socket.exists());
        drop(listener);
        let lock = exclusive(path).await.unwrap();
        assert!(!socket.exists());
        assert!(exclusive(path).await.is_err());
        drop(lock);
        symlink("identity.json", &socket).unwrap();
        assert!(exclusive(path).await.is_err());
        assert!(socket.is_symlink());
    }

    #[tokio::test]
    async fn redirected_cluster_directory_cannot_displace_a_stale_socket() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("real");
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let alias = temp.path().join("alias");
        symlink(&path, &alias).unwrap();
        let socket = path.join(SOCKET);
        drop(LocalListener::bind(&socket).unwrap());
        assert!(exclusive(&alias).await.is_err());
        assert!(socket.exists());
    }

    #[test]
    fn pending_voter_keeps_keys_and_inviter_until_registration_is_confirmed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        let lock = fs::File::open(path).unwrap();
        let voter = wire::identity("v".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let mut me = wire::identity("c".into(), Some("127.0.0.1:9444".parse().unwrap())).unwrap();
        me.cluster = voter.cluster.clone();
        save_pending(path, &lock, &mut me, &voter.me).unwrap();
        let file = path.join("pending.json");
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let pending = read_pending(path).unwrap();
        assert_eq!(pending.signing_key, me.signing_key);
        assert_eq!(pending.tls_key, me.tls_key);
        assert_eq!(pending.cluster, voter.cluster);
        assert_eq!(pending_voter(&pending).unwrap(), &voter.me);
        assert_eq!(local_port(path).unwrap(), 9444);
        let mut registry = voter.seed;
        assert!(registered_seed(json!(registry), &pending.me, &voter.me).is_err());
        let mut other = pending.me.clone();
        other.addr = Some("127.0.0.1:9445".parse().unwrap());
        registry.members.insert(other.id, other);
        assert!(registered_seed(json!(registry), &pending.me, &voter.me).is_err());
        assert!(!path.join("identity.json").exists());
        assert!(file.exists());
        registry.members.insert(pending.me.id, pending.me.clone());
        registry.auto = true;
        let seed = registered_seed(json!(registry), &pending.me, &voter.me).unwrap();
        assert!(seed.auto);
        clear_state(path).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn only_an_explicit_confirmation_rejection_discards_pending_keys() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let lock = fs::File::open(path).unwrap();
        let voter = wire::identity("v".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let mut me = wire::identity("c".into(), Some("127.0.0.1:9444".parse().unwrap())).unwrap();
        me.cluster = voter.cluster.clone();
        save_pending(path, &lock, &mut me, &voter.me).unwrap();
        let confirmation = Some((path, &lock));
        let rejection = json!({"rejected":true});
        assert!(join_result(Ok(rejection.clone()), &me.me, &voter.me, None).is_err());
        let mut contradictory = json!(me.seed);
        contradictory["rejected"] = Value::Bool(true);
        for reply in [
            Err(anyhow::anyhow!("timeout")),
            Ok(json!({"checked":true})),
            Ok(json!({"rejected":false})),
            Ok(json!({"rejected":true,"unknown":true})),
            Ok(contradictory),
        ] {
            assert!(join_result(reply, &me.me, &voter.me, confirmation).is_err());
            assert_eq!(read_pending(path).unwrap().signing_key, me.signing_key);
        }
        assert!(join_result(Ok(rejection), &me.me, &voter.me, confirmation).is_err());
        assert!(!path.join(PENDING).exists());
    }

    #[test]
    fn local_port_uses_committed_role_even_with_pending_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let mut agent = wire::identity("a".into(), None).unwrap();
        let voter = wire::identity("v".into(), Some("[::1]:9443".parse().unwrap())).unwrap();
        agent.seed.members.insert(voter.me.id, voter.me.clone());
        super::super::persist(path, &agent).unwrap();
        assert_eq!(local_port(path).unwrap(), 0);
        clear_state(path).unwrap();
        super::super::persist(path, &voter).unwrap();
        fs::write(path.join("pending.json"), "stale").unwrap();
        assert_eq!(local_port(path).unwrap(), 9443);
        clear_state(path).unwrap();
        assert!(!path.join("pending.json").exists());
        assert!(!path.join("identity.json").exists());
    }

    #[test]
    fn leave_preserves_unrelated_data_and_rejects_redirected_state() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let voter = wire::identity("v".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        super::super::persist(path, &voter).unwrap();
        for file in ["raft.bin", "raft.started", "password"] {
            fs::write(path.join(file), "keep").unwrap();
        }
        symlink("password", path.join("peers.json")).unwrap();
        assert!(clear_state(path).is_err());
        assert!(path.join("identity.json").exists());
        assert!(path.join("raft.bin").exists());
        assert!(path.join("raft.started").exists());
        fs::remove_file(path.join("peers.json")).unwrap();
        symlink("password", path.join("pending.json")).unwrap();
        assert!(clear_state(path).is_err());
        assert!(path.join("identity.json").exists());
        fs::remove_file(path.join("pending.json")).unwrap();
        clear_state(path).unwrap();
        assert!(!path.join("identity.json").exists());
        assert!(!path.join("raft.bin").exists());
        assert!(!path.join("raft.started").exists());
        assert_eq!(fs::read_to_string(path.join("password")).unwrap(), "keep");
    }
}
