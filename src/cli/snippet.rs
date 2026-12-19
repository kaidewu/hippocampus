use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const NAME: &str = "hippocampus";

pub(crate) fn endpoint(addr: SocketAddr) -> String {
    let host = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.to_string(),
        IpAddr::V6(ip) if ip.is_unspecified() => format!("[{}]", Ipv6Addr::LOCALHOST),
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    format!("http://{host}:{}/mcp", addr.port())
}

pub fn mcp_snippet(addr: SocketAddr, token: Option<&str>) -> String {
    let url = endpoint(addr);
    let add = |scope: &str, header: &str| {
        format!("claude mcp add --transport http {NAME} --scope {scope} {url}{header}")
    };
    match token {
        None => {
            let json = serde_json::json!({
                "mcpServers": { NAME: { "type": "http", "url": url } }
            });
            format!(
                "Add Hippocampus to Claude Code for all your projects:\n  {}\n\
                 Or for one project only, add this to its .mcp.json:\n  {json}\n",
                add("user", "")
            )
        }
        Some(token) => {
            let header = format!(" --header \"Authorization: Bearer {token}\"");
            format!(
                "Add Hippocampus to Claude Code for all your projects:\n  {}\n\
                 Or for one project only (run inside it; the token stays out of the repository):\n  {}\n",
                add("user", &header),
                add("local", &header)
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn no_token_snapshot() {
        let out = mcp_snippet(addr("127.0.0.1:7473"), None);
        assert_eq!(
            out,
            "Add Hippocampus to Claude Code for all your projects:\n  \
             claude mcp add --transport http hippocampus --scope user http://127.0.0.1:7473/mcp\n\
             Or for one project only, add this to its .mcp.json:\n  \
             {\"mcpServers\":{\"hippocampus\":{\"type\":\"http\",\"url\":\"http://127.0.0.1:7473/mcp\"}}}\n"
        );
        let json = out.lines().last().unwrap().trim();
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(
            value["mcpServers"]["hippocampus"]["url"],
            "http://127.0.0.1:7473/mcp"
        );
    }

    #[test]
    fn token_snapshot_never_uses_mcp_json() {
        let out = mcp_snippet(addr("127.0.0.1:7473"), Some("hpl_abc"));
        assert_eq!(
            out,
            "Add Hippocampus to Claude Code for all your projects:\n  \
             claude mcp add --transport http hippocampus --scope user http://127.0.0.1:7473/mcp --header \"Authorization: Bearer hpl_abc\"\n\
             Or for one project only (run inside it; the token stays out of the repository):\n  \
             claude mcp add --transport http hippocampus --scope local http://127.0.0.1:7473/mcp --header \"Authorization: Bearer hpl_abc\"\n"
        );
        assert!(!out.contains(".mcp.json"));
    }

    #[test]
    fn unspecified_binds_map_to_loopback() {
        assert!(mcp_snippet(addr("0.0.0.0:7480"), None).contains("http://127.0.0.1:7480/mcp"));
        assert!(mcp_snippet(addr("[::]:7480"), None).contains("http://[::1]:7480/mcp"));
    }

    #[test]
    fn specific_ips_are_kept() {
        assert!(
            mcp_snippet(addr("192.0.2.10:7473"), Some("t")).contains("http://192.0.2.10:7473/mcp")
        );
        assert!(
            mcp_snippet(addr("[2001:db8::1]:7473"), None).contains("http://[2001:db8::1]:7473/mcp")
        );
    }
}
