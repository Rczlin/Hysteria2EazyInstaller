use anyhow::{Context, Result, ensure};
use rustls::pki_types::{DnsName, ServerName};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    str::FromStr,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Address {
    Direct(SocketAddr),
    Proxy(String),
}

const INVALID: &str = "候选节点地址必须是 IP:端口 或 https://完整域名[:端口]";

fn check_direct(addr: SocketAddr) -> Result<()> {
    let ip = addr.ip();
    ensure!(
        addr.port() != 0
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && ip != IpAddr::V4(Ipv4Addr::BROADCAST)
            && !matches!(addr, SocketAddr::V6(a) if a.scope_id() != 0 || a.ip().to_ipv4_mapped().is_some()),
        INVALID
    );
    Ok(())
}

// Validate the raw authority before any URL parser can discard credentials,
// normalize paths or reinterpret a backslash as a separator.
fn proxy_parts(input: &str) -> Result<(&str, u16)> {
    let (scheme, rest) = input.split_once("://").context(INVALID)?;
    ensure!(scheme.eq_ignore_ascii_case("https"), INVALID);
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    let (host, port) = match authority.split_once(':') {
        Some((host, digits)) => {
            ensure!(
                digits.len() <= 5 && digits.bytes().all(|b| b.is_ascii_digit()),
                INVALID
            );
            let port = digits.parse::<u16>().context(INVALID)?;
            ensure!(port != 0, INVALID);
            (host, port)
        }
        None => (authority, 443),
    };
    ensure!(crate::access::domain(host), INVALID);
    // URL clients can also interpret a hexadecimal final label as IPv4.
    let (_, tld) = host.rsplit_once('.').context(INVALID)?;
    if let Some(hex) = tld.strip_prefix("0x").or_else(|| tld.strip_prefix("0X")) {
        ensure!(!hex.bytes().all(|b| b.is_ascii_hexdigit()), INVALID);
    }
    Ok((host, port))
}

impl FromStr for Address {
    type Err = anyhow::Error;

    fn from_str(input: &str) -> Result<Self> {
        if let Ok(addr) = input.parse::<SocketAddr>() {
            check_direct(addr)?;
            return Ok(Self::Direct(addr));
        }
        let (host, port) = proxy_parts(input)?;
        let mut origin = if port == 443 {
            format!("https://{host}")
        } else {
            format!("https://{host}:{port}")
        };
        origin.make_ascii_lowercase();
        Ok(Self::Proxy(origin))
    }
}

impl Address {
    pub(crate) fn direct(&self) -> Option<SocketAddr> {
        match self {
            Self::Direct(addr) => Some(*addr),
            Self::Proxy(_) => None,
        }
    }

    pub(crate) fn server_name(&self) -> Result<ServerName<'static>> {
        match self {
            Self::Direct(addr) => {
                check_direct(*addr)?;
                Ok(addr.ip().into())
            }
            Self::Proxy(origin) => {
                let (host, _) = proxy_parts(origin)?;
                Ok(ServerName::DnsName(DnsName::try_from(host)?.to_owned()))
            }
        }
    }
}

impl From<SocketAddr> for Address {
    fn from(addr: SocketAddr) -> Self {
        Self::Direct(addr)
    }
}

impl From<([u8; 4], u16)> for Address {
    fn from(addr: ([u8; 4], u16)) -> Self {
        Self::Direct(addr.into())
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Direct(addr) => addr.fmt(f),
            Self::Proxy(origin) => f.write_str(origin),
        }
    }
}

impl Serialize for Address {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Address {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AddressVisitor;

        impl de::Visitor<'_> for AddressVisitor {
            type Value = Address;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(INVALID)
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Address, E> {
                value.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_str(AddressVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn existing_direct_addresses_keep_their_wire_format_and_ip_identity() {
        for text in ["192.0.2.1:9443", "[2001:db8::1]:9443"] {
            let addr: Address = from_value(json!(text)).unwrap();
            let socket: SocketAddr = text.parse().unwrap();
            assert_eq!(addr.direct(), Some(socket));
            assert_eq!(addr.server_name().unwrap(), ServerName::from(socket.ip()));
            assert_eq!(json!(addr), json!(text));
        }
    }

    #[test]
    fn equivalent_origins_share_one_address_and_dns_identity() {
        for (input, canonical) in [
            ("HTTPS://HK.Example.com:0443/", "https://hk.example.com"),
            ("https://hk.example.com/", "https://hk.example.com"),
            (
                "https://HK.example.com:8443/",
                "https://hk.example.com:8443",
            ),
        ] {
            let addr: Address = input.parse().unwrap();
            assert_eq!(addr.direct(), None);
            assert_eq!(addr.to_string(), canonical);
            assert_eq!(json!(addr), json!(canonical));
            assert_eq!(from_value::<Address>(json!(canonical)).unwrap(), addr);
            assert_eq!(
                addr.server_name().unwrap(),
                ServerName::try_from("hk.example.com").unwrap()
            );
        }
    }

    #[test]
    fn registration_and_deserialization_reject_ambiguous_addresses() {
        for input in [
            "example.com:443",
            "127.0.0.1:0",
            "0.0.0.0:9443",
            "[::]:9443",
            "[fe80::1%3]:9443",
            "[::ffff:192.0.2.1]:9443",
            "255.255.255.255:9443",
            "224.0.0.1:9443",
            "[ff02::1]:9443",
            "http://example.com",
            "https://127.0.0.1",
            "https://[::1]",
            "https://127.0x1",
            "https://localhost",
            "https://a..com",
            "https://-a.com",
            "https://a.com.",
            "https://é.com",
            "https://a%2ecom",
            "https://user:pass@example.com",
            "https://@example.com",
            "https://example.com\\@other.com",
            "https://example.com//",
            "https://example.com/foo/..",
            "https://example.com?",
            "https://example.com/#frag",
            "https://example.com\n",
            "https://example.com:",
            "https://example.com:+443",
            "https://example.com:0",
            "https://example.com:65536",
        ] {
            assert!(input.parse::<Address>().is_err(), "{input:?}");
            assert!(from_value::<Address>(json!(input)).is_err(), "{input:?}");
        }
    }
}
