use super::{
    INVALID_TICKET, PENDING, Ticket, check_endpoint, decode_ticket, endpoint, enroll, recover,
    regular_file,
};
use crate::{ApiError, cluster, invalid};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    time::Duration,
};
use tokio::{
    net::{TcpSocket, lookup_host},
    time::timeout,
};

fn panel_listen() -> Option<SocketAddr> {
    env::var("HY2_LISTEN").ok().and_then(|s| s.parse().ok())
}

pub(super) fn reserved(port: u16, panel: u16) -> bool {
    matches!(port, 19998 | 19999) || port == panel
}

fn pending() -> bool {
    regular_file(&cluster::dir().join(PENDING)).unwrap_or(false)
}

fn outbound_ip() -> Option<IpAddr> {
    // UDP connect selects the outbound interface without sending a datagram.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9443)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

fn usable(ip: IpAddr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_broadcast(),
        IpAddr::V6(v6) => !v6.is_unicast_link_local() && v6.to_ipv4_mapped().is_none(),
    }
}

fn can_bind(addr: SocketAddr) -> bool {
    // Check the local interface and port without accepting connections.
    let socket = if addr.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    };
    socket.and_then(|s| s.bind(addr)).is_ok()
}

fn available(ip: IpAddr, panel: u16, bind: impl Fn(SocketAddr) -> bool) -> Option<SocketAddr> {
    if !usable(ip) {
        return None;
    }
    [9443, 9444]
        .into_iter()
        .filter(|&port| !reserved(port, panel))
        .map(|port| SocketAddr::new(ip, port))
        .find(|addr| bind(*addr))
}

async fn suggested_addr(
    host: Option<&str>,
    listen: SocketAddr,
    bind: impl Fn(SocketAddr) -> bool,
) -> Option<SocketAddr> {
    let check = |ip| available(ip, listen.port(), &bind);
    // Only resolve the configured, validated direct host. Tunnel addresses
    // terminate at a proxy and are not candidate cluster interfaces.
    if let Some(host) = host {
        let literal = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        if let Ok(ip) = literal.parse() {
            if let Some(addr) = check(ip) {
                return Some(addr);
            }
        } else if crate::access::domain(host)
            && let Ok(Ok(mut addresses)) =
                timeout(Duration::from_secs(1), lookup_host((host, 0))).await
            && let Some(addr) = addresses.find_map(|addr| check(addr.ip()))
        {
            return Some(addr);
        }
    }
    check(listen.ip()).or_else(|| outbound_ip().and_then(check))
}

pub(crate) async fn setup_info(host: Option<&str>) -> Value {
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let name = hostname.trim();
    let addr = match panel_listen() {
        Some(listen) => suggested_addr(host, listen, can_bind).await,
        None => None,
    }
    .map(|a| a.to_string())
    .unwrap_or_default();
    json!({
        "name": if cluster::valid_labels(name, "") { name } else { "" },
        "addr": addr,
        "pending": pending(),
    })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Create {
        name: String,
        addr: String,
    },
    Join {
        name: String,
        // Missing must not silently downgrade a candidate to an agent.
        #[serde(deserialize_with = "Option::deserialize")]
        addr: Option<String>,
        ticket: String,
    },
    Recover {},
}

struct Enrollment {
    name: String,
    addr: Option<SocketAddr>,
    ticket: Option<Ticket>,
}

fn prepare(data: Value, panel: u16) -> Result<Option<Enrollment>, ApiError> {
    let action: Action = serde_json::from_value(data).map_err(|_| invalid("集群设置参数无效"))?;
    let (name, addr, ticket) = match action {
        Action::Create { name, addr } => (name, Some(addr), None),
        Action::Join { name, addr, ticket } => {
            let ticket = decode_ticket(&ticket).map_err(|_| invalid(INVALID_TICKET))?;
            (name, addr, Some(ticket))
        }
        Action::Recover {} => return Ok(None),
    };
    if !cluster::valid_labels(&name, "") {
        return Err(invalid("名称不能为空，最多 64 字节且不能包含控制字符"));
    }
    let addr = addr
        .as_deref()
        .map(endpoint)
        .transpose()
        .map_err(|_| invalid("请填写本机具体 IP:端口 或 [IPv6]:端口"))?;
    if let Some(addr) = addr {
        if reserved(addr.port(), panel) {
            return Err(invalid("集群端口不能使用面板端口、19998 或 19999"));
        }
        if let Some(inviter) = ticket.as_ref().and_then(|(_, voter, _)| voter.addr) {
            if addr == inviter {
                return Err(invalid("候选节点不能与控制节点使用同一地址"));
            }
            if addr.ip().is_loopback() && !inviter.ip().is_loopback() {
                return Err(invalid("请使用控制节点可访问的本机 IP，不能使用回环地址"));
            }
        }
    }
    Ok(Some(Enrollment { name, addr, ticket }))
}

pub(crate) async fn web_setup(data: Value) -> Result<Value, ApiError> {
    let port = panel_listen().map_or(0, |addr| addr.port());
    let Some(request) = prepare(data, port)? else {
        return recover(Some(port))
            .await
            .map_err(|_| invalid("恢复失败，请检查本机端口、邀请节点连通性及成员列表后重试恢复"));
    };
    if let Some(addr) = request.addr {
        check_endpoint(addr)
            .await
            .map_err(|_| invalid("无法监听候选节点地址，请检查本机 IP、端口占用和权限"))?;
    }
    let join = request.ticket.is_some();
    enroll(request.name, request.addr, request.ticket, true)
        .await
        .map_err(|_| {
            if pending() {
                ApiError(
                    StatusCode::CONFLICT,
                    "加入结果待确认，请刷新页面后在集群设置中恢复加入",
                )
            } else if join {
                invalid("加入失败，请检查控制节点连通性、版本、邀请有效期及成员列表后重试")
            } else {
                invalid("创建失败，请检查本机集群目录、权限及已有状态")
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::{cli::invitation, token, wire};

    #[tokio::test]
    async fn prefer_direct_panel_host_and_fall_back_to_listener() {
        let listen: SocketAddr = "10.0.0.9:8443".parse().unwrap();
        for host in ["10.42.0.7", "[fd00::7]"] {
            let primary = format!("{host}:9443").parse().unwrap();
            let alternate = format!("{host}:9444").parse().unwrap();
            assert_eq!(
                suggested_addr(Some(host), listen, |_| true).await,
                Some(primary)
            );
            assert_eq!(
                suggested_addr(Some(host), listen, |a| a != primary).await,
                Some(alternate)
            );
            assert_eq!(suggested_addr(Some(host), listen, |_| false).await, None);
        }
        let fallback = Some("10.0.0.9:9443".parse().unwrap());
        assert_eq!(suggested_addr(None, listen, |_| true).await, fallback);
        assert_eq!(
            suggested_addr(Some("203.0.113.9"), listen, |a| a.ip() == listen.ip()).await,
            fallback
        );
        for host in ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[fe80::1]"] {
            assert_eq!(suggested_addr(Some(host), listen, |_| true).await, fallback);
        }
    }

    #[test]
    fn suggestions_keep_the_panel_ip_but_use_a_free_cluster_port() {
        for host in ["10.42.0.7", "fd00::7"] {
            let ip = host.parse().unwrap();
            assert_eq!(
                available(ip, 8443, |_| true),
                Some(SocketAddr::new(ip, 9443))
            );
            assert_eq!(
                available(ip, 9443, |_| true),
                Some(SocketAddr::new(ip, 9444))
            );
            assert_eq!(
                available(ip, 8443, |a| a.port() != 9443),
                Some(SocketAddr::new(ip, 9444))
            );
            assert_eq!(available(ip, 9444, |_| false), None);
        }
        for ip in [
            "127.0.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fe80::1",
            "169.254.1.1",
            "::ffff:127.0.0.1",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            assert_eq!(available(ip.parse().unwrap(), 8443, |_| true), None);
        }
    }

    #[test]
    fn rejects_unusable_names_addresses_and_conflicting_ports() {
        for name in ["   ", "a\nb", &"名".repeat(22)] {
            let data = json!({"action":"create","name":name,"addr":"127.0.0.1:9443"});
            assert!(prepare(data, 8443).is_err());
        }
        for addr in [
            "localhost:9443",
            "0.0.0.0:9443",
            "127.0.0.1:0",
            "[::ffff:127.0.0.1]:9443",
            "127.0.0.1:19998",
            "[::1]:19999",
            "192.0.2.1:8443",
        ] {
            let data = json!({"action":"create","name":"host","addr":addr});
            assert!(prepare(data, 8443).is_err(), "{addr}");
        }
        let local = json!({"action":"create","name":"host","addr":"127.0.0.1:9443"});
        assert!(prepare(local, 8443).unwrap().is_some());
    }

    #[test]
    fn rejects_malformed_or_unpinned_invitations_without_echoing_them() {
        let mut inviter =
            wire::identity("host".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let secret = token();
        inviter.me.addr = Some("192.0.2.1:9443".parse().unwrap());
        let unpinned = invitation(&inviter.cluster, &inviter.me, &secret).unwrap();
        for ticket in [secret.clone(), unpinned] {
            let data = json!({"action":"join","name":"agent","addr":null,"ticket":ticket});
            let error = prepare(data, 8443).err().unwrap();
            assert!(!error.1.contains(&secret));
            assert!(!error.1.contains(&ticket));
        }
    }

    #[test]
    fn loopback_candidates_require_a_loopback_inviter() {
        for (host, local) in [
            ("192.0.2.1:9443", false),
            ("[2001:db8::1]:9443", false),
            ("127.0.0.1:9443", true),
            ("[::1]:9443", true),
        ] {
            let inviter = wire::identity("host".into(), Some(host.parse().unwrap())).unwrap();
            let ticket = invitation(&inviter.cluster, &inviter.me, &token()).unwrap();
            for addr in ["127.0.0.2:9444", "[::1]:9444"] {
                let data = json!({"action":"join","name":"node","ticket":ticket,"addr":addr});
                assert_eq!(prepare(data, 8443).is_ok(), local, "{host} -> {addr}");
            }
            let data =
                json!({"action":"join","name":"node","ticket":ticket,"addr":"192.0.2.2:9444"});
            assert!(prepare(data, 8443).unwrap().unwrap().addr.is_some());
        }
    }

    #[test]
    fn requires_an_explicit_role_and_distinct_candidate_address() {
        let inviter =
            wire::identity("host".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let ticket = invitation(&inviter.cluster, &inviter.me, &token()).unwrap();
        for data in [
            json!({"action":"join","name":"node","ticket":ticket}),
            json!({"action":"join","name":"node","ticket":ticket,"addr":"127.0.0.1:9443"}),
            json!({"action":"join","name":"node","ticket":ticket,"addr":"127.0.0.1:8443"}),
            json!({"action":"recover","ticket":ticket}),
            json!({"action":"create","name":"node","addr":"127.0.0.1:9443","ticket":ticket}),
        ] {
            assert!(prepare(data, 8443).is_err());
        }
        let agent = json!({"action":"join","name":"node","ticket":ticket,"addr":null});
        let agent = prepare(agent, 8443).unwrap().unwrap();
        assert!(agent.addr.is_none());
        assert_eq!(agent.ticket.unwrap().1, inviter.me);
    }
}
