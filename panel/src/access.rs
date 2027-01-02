use anyhow::{Result, ensure};
use axum::http::{HeaderMap, uri::Authority};
use std::{
    env,
    net::{IpAddr, Ipv4Addr},
};

pub struct Access {
    pub tls: bool,
    host: Option<String>, // None permits only local addresses for SSH forwarding.
    tunnel: Option<String>,
}

pub struct Request {
    pub ip: IpAddr,
    pub authority: Authority,
    pub secure: bool,
    pub tunneled: bool,
}

pub(crate) fn domain(name: &str) -> bool {
    name.len() <= 253
        && name
            .rsplit_once('.')
            .is_some_and(|(_, tld)| tld.bytes().any(|c| c.is_ascii_alphabetic()))
        && name.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn single<'a>(h: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = h.get_all(key).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

impl Access {
    pub fn from_env(address: IpAddr) -> Result<Self> {
        let tls = match env::var("HY2_TLS")?.as_str() {
            "1" => true,
            "0" if address.is_loopback() || env::var("HY2_PROTOCOL").as_deref() == Ok("http") => {
                false
            }
            _ => anyhow::bail!("非本机访问必须启用 HTTPS 或显式选择 HTTP"),
        };
        let configured = env::var("HY2_HOST").unwrap_or_default();
        let host = if env::var("HY2_IP_HOSTS").as_deref() == Ok("1") {
            ensure!(
                address == Ipv4Addr::UNSPECIFIED && configured.parse::<Ipv4Addr>().is_ok(),
                "无效的 IPv4 监听配置"
            );
            Some("0.0.0.0".to_owned())
        } else if !tls
            && address.is_loopback()
            && (configured.is_empty()
                || configured
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback()))
        {
            None
        } else {
            ensure!(
                !configured.is_empty() && configured != "0.0.0.0",
                "缺少面板地址"
            );
            Some(configured)
        };
        let tunnel = env::var("HY2_TUNNEL_HOST").ok().filter(|h| !h.is_empty());
        if let Some(name) = &tunnel {
            ensure!(
                address == Ipv4Addr::LOCALHOST && domain(name),
                "Cloudflare Tunnel 需要本机监听和完整域名"
            );
        }
        Ok(Self { host, tls, tunnel })
    }

    // Only the configured loopback tunnel may supply the visitor IP and scheme.
    // Direct requests never use X-Forwarded-For or other proxy headers.
    pub fn request(&self, h: &HeaderMap, peer: IpAddr) -> Option<Request> {
        if single(h, "x-hy2")? != "1" {
            return None;
        }
        let host = single(h, "host")?;
        let addr = host.parse::<Authority>().ok()?;
        let name = addr.host();
        let port = host.strip_prefix(name)?;
        if !port.is_empty() && port.strip_prefix(':')?.parse::<u16>().is_err() {
            return None;
        }
        let tunneled = self
            .tunnel
            .as_deref()
            .is_some_and(|expected| name.eq_ignore_ascii_case(expected));
        let ip = if tunneled {
            if !peer.is_loopback()
                || !matches!(port, "" | ":443")
                || single(h, "x-forwarded-proto")? != "https"
            {
                return None;
            }
            single(h, "cf-connecting-ip")?.parse::<IpAddr>().ok()?
        } else {
            let valid = match self.host.as_deref() {
                None => matches!(name, "127.0.0.1" | "localhost" | "[::1]"),
                Some("0.0.0.0") => name.parse::<Ipv4Addr>().is_ok_and(|ip| {
                    !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast()
                }),
                Some(expected) => name.eq_ignore_ascii_case(expected),
            };
            if !valid {
                return None;
            }
            peer
        };
        let secure = self.tls || tunneled;
        if h.contains_key("origin") {
            let scheme = if secure { "https" } else { "http" };
            let authority = if port == (if secure { ":443" } else { ":80" }) {
                name
            } else {
                host
            };
            if !single(h, "origin")?.eq_ignore_ascii_case(&format!("{scheme}://{authority}")) {
                return None;
            }
        }
        Some(Request {
            ip: ip.to_canonical(),
            authority: addr,
            secure,
            tunneled,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn trusted(headers: &HeaderMap, host: Option<&str>) -> bool {
        Access {
            tls: host.is_some(),
            host: host.map(str::to_owned),
            tunnel: None,
        }
        .request(headers, Ipv4Addr::LOCALHOST.into())
        .is_some()
    }

    #[test]
    fn reject_cross_origin_and_rebound_hosts() {
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("127.0.0.1:9443"));
        assert!(!trusted(&headers, None));
        headers.insert("x-hy2", HeaderValue::from_static("1"));
        assert!(trusted(&headers, None));
        headers.insert("origin", HeaderValue::from_static("http://example.org"));
        assert!(!trusted(&headers, None));
        headers.insert("host", HeaderValue::from_static("example.org"));
        assert!(!trusted(&headers, None));
        assert!(!trusted(&headers, Some("example.org")));
        headers.insert("origin", HeaderValue::from_static("https://example.org"));
        assert!(trusted(&headers, Some("example.org")));
    }

    #[test]
    fn wildcard_tls_accepts_ipv4_only_and_still_requires_matching_origin() {
        let mut headers = HeaderMap::new();
        headers.insert("x-hy2", HeaderValue::from_static("1"));
        for host in [
            "0.0.0.0",
            "example.com",
            "127.0.0.1@10.0.0.1",
            "239.0.0.1",
            "[::1]",
        ] {
            headers.insert("host", HeaderValue::from_static(host));
            assert!(!trusted(&headers, Some("0.0.0.0")));
        }
        headers.insert("host", HeaderValue::from_static("192.0.2.3:8443"));
        headers.insert("origin", HeaderValue::from_static("https://192.0.2.3:8443"));
        assert!(trusted(&headers, Some("0.0.0.0")));
        assert!(!trusted(&headers, Some("192.0.2.2")));
        assert!(!trusted(&headers, None));
        for origin in [
            "https://example.com",
            "http://192.0.2.3:8443",
            "https://192.0.2.3:9443",
        ] {
            headers.insert("origin", HeaderValue::from_static(origin));
            assert!(!trusted(&headers, Some("0.0.0.0")));
        }
    }

    #[test]
    fn only_configured_local_tunnel_trusts_cloudflare() {
        let local = Ipv4Addr::LOCALHOST.into();
        let client = "2001:db8::123".parse::<IpAddr>().unwrap();
        let mut h = HeaderMap::new();
        for (k, v) in [
            ("x-hy2", "1"),
            ("host", "admin.example.org"),
            ("origin", "https://admin.example.org"),
            ("cf-connecting-ip", "2001:db8::123"),
            ("x-forwarded-for", "192.0.2.45"),
            ("x-forwarded-proto", "https"),
        ] {
            h.insert(k, HeaderValue::from_static(v));
        }
        assert!(!trusted(&h, None));
        let access = Access {
            tls: false,
            host: None,
            tunnel: Some("admin.example.org".into()),
        };
        let request = access.request(&h, local).unwrap();
        assert!(request.secure && request.tunneled);
        assert_eq!(request.ip, client);
        assert!(access.request(&h, client).is_none());
        for (key, value) in [
            ("host", "other.example.org"),
            ("host", "admin.example.org:1234"),
            ("origin", "http://admin.example.org"),
            ("origin", "https://unrelated.example.org"),
            ("cf-connecting-ip", "unknown"),
            ("x-forwarded-proto", "http"),
        ] {
            let mut invalid = h.clone();
            invalid.insert(key, HeaderValue::from_static(value));
            assert!(access.request(&invalid, local).is_none());
            invalid.append(key, h[key].clone());
            assert!(access.request(&invalid, local).is_none());
        }
        h.remove("origin");
        assert!(access.request(&h, local).unwrap().secure);
        for key in ["cf-connecting-ip", "x-forwarded-proto"] {
            let mut invalid = h.clone();
            invalid.remove(key);
            assert!(access.request(&invalid, local).is_none());
        }
        h.insert("host", HeaderValue::from_static("127.0.0.1:8443"));
        let direct = access.request(&h, local).unwrap();
        assert!(!direct.secure && !direct.tunneled);
        assert_eq!(direct.ip, local);
        assert!(domain("admin.example.org"));
        for invalid in [
            "*",
            "user@host.org",
            "a..b",
            "x.y-",
            "localhost",
            "127.0.0.1",
            "admin.example.org:443",
        ] {
            assert!(!domain(invalid));
        }
    }

    #[test]
    fn public_http_still_requires_matching_host_and_scheme() {
        let ip = "198.51.100.5".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-hy2", HeaderValue::from_static("1"));
        h.insert("host", HeaderValue::from_static("192.0.2.3:8443"));
        h.insert("origin", HeaderValue::from_static("http://192.0.2.3:8443"));
        h.insert("cf-connecting-ip", HeaderValue::from_static("198.51.100.3"));
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        for host in ["0.0.0.0", "192.0.2.3"] {
            let access = Access {
                tls: false,
                host: Some(host.into()),
                tunnel: None,
            };
            let req = access.request(&h, ip).unwrap();
            assert!(!req.secure && !req.tunneled);
            assert_eq!(req.ip, ip);
            let mut invalid = h.clone();
            invalid.insert("origin", HeaderValue::from_static("https://192.0.2.3:8443"));
            assert!(access.request(&invalid, ip).is_none());
        }
    }
}
