use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(a, b, c, d))
}

pub const PRIVATE_NETS: [(IpAddr, u8); 6] = [
    (v4(10, 0, 0, 0), 8),
    (v4(172, 16, 0, 0), 12),
    (v4(192, 168, 0, 0), 16),
    (v4(100, 64, 0, 0), 10),
    (v4(127, 0, 0, 0), 8),
    (IpAddr::V6(Ipv6Addr::LOCALHOST), 128),
];

pub const PRIVATE_SUFFIXES: [&str; 4] = ["home.arpa", "lan", "local", "internal"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum TlsHost {
    Ip(IpAddr),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TlsHostError {
    #[error("a TLS host is empty")]
    Empty,
    #[error(
        "TLS host {0:?} is not an IP address or a host name (no scheme, port, brackets or wildcard)"
    )]
    Malformed(String),
    #[error(
        "TLS host {0} is not a private address or a .home.arpa, .lan, .local or .internal name; use the own-certificate mode for it"
    )]
    Outside(String),
}

impl TlsHost {
    pub fn parse(raw: &str) -> Result<Self, TlsHostError> {
        if raw.is_empty() {
            return Err(TlsHostError::Empty);
        }
        if let Ok(ip) = raw.parse::<IpAddr>() {
            return if PRIVATE_NETS.iter().any(|net| contains(*net, ip)) {
                Ok(Self::Ip(ip))
            } else {
                Err(TlsHostError::Outside(raw.to_string()))
            };
        }
        let name = raw.to_ascii_lowercase();
        if name.len() > 253 || !name.split('.').all(is_label) {
            return Err(TlsHostError::Malformed(raw.to_string()));
        }
        let under_suffix = PRIVATE_SUFFIXES.iter().any(|suffix| {
            name.strip_suffix(suffix)
                .is_some_and(|rest| rest.ends_with('.'))
        });
        if under_suffix {
            Ok(Self::Name(name))
        } else {
            Err(TlsHostError::Outside(raw.to_string()))
        }
    }
}

fn is_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn contains((net, prefix): (IpAddr, u8), ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(net), IpAddr::V4(ip)) => {
            let shift = 32 - u32::from(prefix);
            net.to_bits() >> shift == ip.to_bits() >> shift
        }
        (IpAddr::V6(net), IpAddr::V6(ip)) => {
            let shift = 128 - u32::from(prefix);
            net.to_bits() >> shift == ip.to_bits() >> shift
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::is_private;
    use std::collections::BTreeSet;

    #[test]
    fn accepts_private_addresses_and_names() {
        for raw in [
            "10.0.0.0",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.2",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "::1",
        ] {
            assert_eq!(TlsHost::parse(raw), Ok(TlsHost::Ip(raw.parse().unwrap())));
        }
        for raw in ["cloud.lan", "a.home.arpa", "NAS.Local", "x-1.y.internal"] {
            assert_eq!(
                TlsHost::parse(raw),
                Ok(TlsHost::Name(raw.to_ascii_lowercase()))
            );
        }
    }

    #[test]
    fn rejects_public_and_malformed_hosts() {
        for raw in [
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "0.0.0.0",
            "169.254.1.1",
            "fd00::1",
            "fe80::1",
            "2001:4860:4860::8888",
            "::ffff:192.168.1.2",
            "::ffff:10.0.0.1",
            "evillan",
            "evil-lan",
            "cloud.lan.example.com",
            "x.lan.example.com",
            "lan",
            "home.arpa",
            "localhost",
        ] {
            assert_eq!(
                TlsHost::parse(raw),
                Err(TlsHostError::Outside(raw.to_string())),
                "{raw}"
            );
        }
        for raw in [
            "*.lan",
            "cloud.lan.",
            ".lan",
            "a..lan",
            "cloud.lan:8080",
            "192.168.1.2:80",
            "https://cloud.lan",
            "cloud.lan/",
            "[::1]",
            "my_nas.lan",
            "-a.lan",
            "a-.lan",
            " cloud.lan",
        ] {
            assert_eq!(
                TlsHost::parse(raw),
                Err(TlsHostError::Malformed(raw.to_string())),
                "{raw}"
            );
        }
        assert_eq!(TlsHost::parse(""), Err(TlsHostError::Empty));
    }

    #[test]
    fn ranges_agree_with_is_private_at_every_edge() {
        for (net, prefix) in PRIVATE_NETS {
            let (first, last) = match net {
                IpAddr::V4(v) => {
                    let first = v.to_bits();
                    (u128::from(first), u128::from(first | (u32::MAX >> prefix)))
                }
                IpAddr::V6(v) => (v.to_bits(), v.to_bits()),
            };
            for edge in [first - 1, first, last, last + 1] {
                let ip = match net {
                    IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::from(edge as u32)),
                    IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::from(edge)),
                };
                let listed = TlsHost::parse(&ip.to_string()).is_ok();
                assert_eq!(listed, is_private(ip), "{ip}");
            }
        }
    }

    #[test]
    fn order_repeats_and_case_give_the_same_set() {
        let set = |raw: &[&str]| -> BTreeSet<TlsHost> {
            raw.iter().map(|r| TlsHost::parse(r).unwrap()).collect()
        };
        assert_eq!(
            set(&["cloud.lan", "10.0.0.1"]),
            set(&["10.0.0.1", "CLOUD.LAN", "cloud.lan"])
        );
    }
}
