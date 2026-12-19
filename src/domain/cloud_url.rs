use std::fmt;
use std::io;
use std::net::{IpAddr, ToSocketAddrs};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("cloud url must start with http:// or https://")]
    Scheme,
    #[error("cloud url has no host")]
    NoHost,
    #[error("cloud url must not contain credentials, a query, a fragment or a path")]
    Extras,
    #[error("cloud url has an invalid host or port")]
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error(
        "refusing plain http to {0}: not a private or loopback address; use the cloud's LAN IP"
    )]
    Public(String),
    #[error("cannot resolve {0}")]
    Unresolved(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudUrl {
    https: bool,
    host: String,
    port: u16,
}

impl CloudUrl {
    pub fn parse(raw: &str) -> Result<Self, UrlError> {
        let (https, rest) = if let Some(r) = raw.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = raw.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(UrlError::Scheme);
        };
        let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
        if authority.contains('@') || raw.contains(['?', '#']) || !(path.is_empty() || path == "/")
        {
            return Err(UrlError::Extras);
        }
        let (host, port) = split_host_port(authority)?;
        if host.is_empty() {
            return Err(UrlError::NoHost);
        }
        let host = host.to_ascii_lowercase();
        let valid = host.parse::<IpAddr>().is_ok()
            || host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
        let port = match port {
            Some(p) => p.parse::<u16>().map_err(|_| UrlError::Invalid)?,
            None if https => 443,
            None => 80,
        };
        if !valid || port == 0 {
            return Err(UrlError::Invalid);
        }
        Ok(Self { https, host, port })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn is_https(&self) -> bool {
        self.https
    }

    pub fn check_transport<R>(&self, resolve: R) -> Result<(), TransportError>
    where
        R: Fn(&str, u16) -> io::Result<Vec<IpAddr>>,
    {
        if self.https {
            return Ok(());
        }
        let addrs = match self.host.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => resolve(&self.host, self.port)
                .map_err(|_| TransportError::Unresolved(self.host.clone()))?,
        };
        if addrs.is_empty() {
            return Err(TransportError::Unresolved(self.host.clone()));
        }
        if addrs.into_iter().all(is_private) {
            Ok(())
        } else {
            Err(TransportError::Public(self.host.clone()))
        }
    }
}

impl fmt::Display for CloudUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.https { "https" } else { "http" };
        if self.host.contains(':') {
            write!(f, "{scheme}://[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{scheme}://{}:{}", self.host, self.port)
        }
    }
}

fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), UrlError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or(UrlError::Invalid)?;
        return match tail {
            "" => Ok((host, None)),
            t => t
                .strip_prefix(':')
                .map(|p| (host, Some(p)))
                .ok_or(UrlError::Invalid),
        };
    }
    Ok(match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    })
}

pub fn std_resolve(host: &str, port: u16) -> io::Result<Vec<IpAddr>> {
    Ok((host, port).to_socket_addrs()?.map(|a| a.ip()).collect())
}

pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            v.is_loopback()
                || a == 10
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => is_private(IpAddr::V4(v4)),
            None => v.is_loopback(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(ips: &'static [&str]) -> impl Fn(&str, u16) -> io::Result<Vec<IpAddr>> {
        move |_, _| Ok(ips.iter().map(|s| s.parse().unwrap()).collect())
    }

    #[test]
    fn parse_normalizes() {
        let u = CloudUrl::parse("http://Cloud.Lan/").unwrap();
        assert_eq!(u.to_string(), "http://cloud.lan:80");
        assert_eq!(
            CloudUrl::parse("https://10.0.0.5").unwrap().to_string(),
            "https://10.0.0.5:443"
        );
        assert_eq!(
            CloudUrl::parse("http://[::1]:7474").unwrap().to_string(),
            "http://[::1]:7474"
        );
    }

    #[test]
    fn parse_rejects() {
        for bad in [
            "http://user:pw@10.0.0.1",
            "http://10.0.0.1?x=1",
            "http://10.0.0.1/#f",
            "http://10.0.0.1/path",
            "ftp://10.0.0.1",
            "10.0.0.1",
            "http://",
            "http://:80",
            "http://10.0.0.1:0",
            "http://10.0.0.1:99999",
            "http://bad host",
        ] {
            assert!(CloudUrl::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn private_ranges() {
        let cases = [
            ("10.1.2.3", true),
            ("172.15.0.1", false),
            ("172.16.0.1", true),
            ("172.31.255.255", true),
            ("172.32.0.1", false),
            ("192.168.1.1", true),
            ("100.63.0.1", false),
            ("100.64.0.1", true),
            ("100.127.255.255", true),
            ("100.128.0.1", false),
            ("127.0.0.2", true),
            ("8.8.8.8", false),
            ("::1", true),
            ("::ffff:192.168.1.5", true),
            ("::ffff:8.8.8.8", false),
            ("fd00::1", false),
            ("fe80::1", false),
            ("2001:db8::1", false),
            ("0.0.0.0", false),
            ("169.254.1.1", false),
        ];
        for (ip, want) in cases {
            assert_eq!(is_private(ip.parse().unwrap()), want, "{ip}");
        }
    }

    #[test]
    fn http_hostname_all_must_be_private() {
        let u = CloudUrl::parse("http://cloud.lan").unwrap();
        assert!(u.check_transport(fixed(&["10.0.0.2"])).is_ok());
        assert!(u.check_transport(fixed(&["10.0.0.2", "8.8.8.8"])).is_err());
        assert!(u.check_transport(fixed(&[])).is_err());
        let failing = |_: &str, _: u16| Err(io::Error::other("nxdomain"));
        assert!(u.check_transport(failing).is_err());
    }

    #[test]
    fn https_public_allowed() {
        let u = CloudUrl::parse("https://example.com").unwrap();
        assert!(u.check_transport(fixed(&["8.8.8.8"])).is_ok());
    }

    #[test]
    fn http_public_ip_refused() {
        let u = CloudUrl::parse("http://8.8.8.8:7474").unwrap();
        assert_eq!(
            u.check_transport(fixed(&[])),
            Err(TransportError::Public("8.8.8.8".into()))
        );
        let lan = CloudUrl::parse("http://192.168.1.20:7474").unwrap();
        assert!(lan.check_transport(fixed(&[])).is_ok());
    }
}
