//! LAN addresses, address selection, Host/Origin allow-list, source-IP filter
//! and Windows network profile detection.

use std::net::{IpAddr, Ipv4Addr};

use serde::Serialize;

use crate::server::PORT;

/// Adapter names containing one of these are never offered as LAN address.
const EXCLUDED_ADAPTERS: &[&str] = &[
    "vethernet",
    "wsl",
    "hyper-v",
    "virtualbox",
    "vmware",
    "tailscale",
    "zerotier",
    "wireguard",
    "vpn",
    "loopback",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    pub ip: String,
    pub adapter: String,
}

/// Computer name (`COMPUTERNAME`), used as pcName and in the Host allow-list.
pub fn pc_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "PC".to_string())
}

pub fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

fn is_excluded_adapter(name: &str) -> bool {
    let lower = name.to_lowercase();
    EXCLUDED_ADAPTERS.iter().any(|x| lower.contains(x))
}

fn is_wlan_adapter(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["wlan", "wi-fi", "wifi", "wireless", "drahtlos"]
        .iter()
        .any(|x| lower.contains(x))
}

/// Filters and orders raw (adapter, ip) pairs: private IPv4 only, no virtual/VPN
/// adapters, WLAN first.
pub fn filter_addresses(raw: Vec<(String, IpAddr)>) -> Vec<Address> {
    let mut out: Vec<Address> = raw
        .into_iter()
        .filter_map(|(name, ip)| match ip {
            IpAddr::V4(v4) if is_private_v4(v4) && !is_excluded_adapter(&name) => Some(Address {
                ip: v4.to_string(),
                adapter: name,
            }),
            _ => None,
        })
        .collect();
    out.sort_by_key(|a| !is_wlan_adapter(&a.adapter));
    out.dedup_by(|a, b| a.ip == b.ip);
    out
}

/// Offered LAN addresses (see [`filter_addresses`]).
pub fn list_addresses() -> Vec<Address> {
    filter_addresses(local_ip_address::list_afinet_netifas().unwrap_or_default())
}

/// Every IPv4 address of this machine (for the Host allow-list and local-link checks).
pub fn all_local_ipv4() -> Vec<Ipv4Addr> {
    local_ip_address::list_afinet_netifas()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, ip)| match ip {
            IpAddr::V4(v4) => Some(v4),
            _ => None,
        })
        .collect()
}

/// The stored choice if it is still available, else the first (WLAN-preferred) address.
pub fn choose_ip(addresses: &[Address], selected: Option<&str>) -> Option<String> {
    if let Some(sel) = selected
        && addresses.iter().any(|a| a.ip == sel)
    {
        return Some(sel.to_string());
    }
    addresses.first().map(|a| a.ip.clone())
}

/// Source-IP filter: loopback, RFC 1918 and link-local only.
pub fn is_allowed_source(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || is_private_v4(v4) || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_allowed_source(IpAddr::V4(v4));
            }
            v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Hosts that may appear in `Host` (with or without `:47474`) and in `Origin`
/// (`http://<host>:47474`). All entries are lower-case.
#[derive(Debug, Clone)]
pub struct HostAllowList {
    hosts: Vec<String>,
}

impl HostAllowList {
    pub fn new(local_ips: &[Ipv4Addr], pc_name: &str) -> Self {
        let mut hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
        for ip in local_ips {
            hosts.push(ip.to_string());
        }
        let name = pc_name.trim().to_lowercase();
        if !name.is_empty() {
            hosts.push(format!("{name}.local"));
            hosts.push(name);
        }
        hosts.sort();
        hosts.dedup();
        Self { hosts }
    }

    /// Current machine state.
    pub fn current() -> Self {
        Self::new(&all_local_ipv4(), &pc_name())
    }

    fn allows_name(&self, host: &str) -> bool {
        let lower = host.to_ascii_lowercase();
        self.hosts.contains(&lower)
    }

    /// `Host` header check: `<allowed>` or `<allowed>:47474`.
    pub fn allows_host_header(&self, host: &str) -> bool {
        let (name, port) = match host.rsplit_once(':') {
            Some((n, p)) => (n, Some(p)),
            None => (host, None),
        };
        if let Some(p) = port
            && p != PORT.to_string()
        {
            return false;
        }
        !name.is_empty() && self.allows_name(name)
    }

    /// `Origin` header check: exactly `http://<allowed>:47474`.
    pub fn allows_origin(&self, origin: &str) -> bool {
        let Some(rest) = origin.strip_prefix("http://") else {
            return false;
        };
        let Some(name) = rest.strip_suffix(&format!(":{PORT}")) else {
            return false;
        };
        !name.is_empty() && !name.contains(['/', ':', '@']) && self.allows_name(name)
    }
}

/// Runs `Get-NetConnectionProfile` (hidden window) and decides whether the network of
/// `adapter` (or, if unknown, any non-virtual connected network) is classified "Public".
/// `None` = could not tell.
pub fn detect_network_public(adapter: Option<&str>) -> Option<bool> {
    let output = run_powershell(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
         Get-NetConnectionProfile | ForEach-Object { $_.InterfaceAlias + '|' + $_.NetworkCategory }",
    )?;
    parse_profiles(&output, adapter)
}

fn parse_profiles(output: &str, adapter: Option<&str>) -> Option<bool> {
    let rows: Vec<(String, String)> = output
        .lines()
        .filter_map(|l| {
            let (alias, cat) = l.trim().rsplit_once('|')?;
            Some((alias.trim().to_string(), cat.trim().to_string()))
        })
        .collect();
    if let Some(a) = adapter
        && let Some((_, cat)) = rows.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(a))
    {
        return category_is_public(cat);
    }
    let relevant: Vec<&(String, String)> = rows
        .iter()
        .filter(|(alias, _)| !is_excluded_adapter(alias))
        .collect();
    if relevant.iter().any(|(_, c)| category_is_public(c) == Some(true)) {
        Some(true)
    } else if relevant.iter().any(|(_, c)| category_is_public(c) == Some(false)) {
        Some(false)
    } else {
        None
    }
}

fn category_is_public(cat: &str) -> Option<bool> {
    match cat.to_ascii_lowercase().as_str() {
        "public" => Some(true),
        "private" | "domainauthenticated" => Some(false),
        _ => None,
    }
}

#[cfg(windows)]
fn run_powershell(script: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(not(windows))]
fn run_powershell(_script: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    fn list() -> HostAllowList {
        HostAllowList::new(&[Ipv4Addr::new(192, 168, 178, 20)], "LAPTOP-EMIN")
    }

    #[test]
    fn host_allow_list() {
        let l = list();
        for ok in [
            "192.168.178.20",
            "192.168.178.20:47474",
            "localhost",
            "LOCALHOST:47474",
            "127.0.0.1:47474",
            "laptop-emin",
            "LAPTOP-EMIN:47474",
            "laptop-emin.local:47474",
        ] {
            assert!(l.allows_host_header(ok), "{ok} should be allowed");
        }
        for bad in [
            "",
            ":47474",
            "evil.example",
            "evil.example:47474",
            "192.168.178.21:47474",
            "192.168.178.20:80",
            "192.168.178.20:",
            "localhost.:47474",
            "127.0.0.1.nip.io",
            "[::1]:47474",
        ] {
            assert!(!l.allows_host_header(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn origin_check() {
        let l = list();
        assert!(l.allows_origin("http://192.168.178.20:47474"));
        assert!(l.allows_origin("http://localhost:47474"));
        assert!(l.allows_origin("http://laptop-emin.local:47474"));
        for bad in [
            "null",
            "",
            "https://192.168.178.20:47474",
            "http://192.168.178.20",
            "http://192.168.178.20:47475",
            "http://evil.example:47474",
            "http://192.168.178.20:47474/",
            "http://user@192.168.178.20:47474",
            "http://evil.example/http://localhost:47474",
        ] {
            assert!(!l.allows_origin(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn source_ip_filter() {
        for ok in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.1", "192.168.0.5", "169.254.1.1", "::1", "fe80::1", "::ffff:192.168.1.2"] {
            let ip: IpAddr = ok.parse().expect("ip");
            assert!(is_allowed_source(ip), "{ok}");
        }
        for bad in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            let ip: IpAddr = bad.parse().expect("ip");
            assert!(!is_allowed_source(ip), "{bad}");
        }
        assert!(!is_allowed_source(IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1))));
    }

    #[test]
    fn address_filter_prefers_wlan_and_drops_virtual() {
        let raw = vec![
            ("Ethernet".to_string(), "192.168.1.10".parse().expect("ip")),
            ("vEthernet (WSL)".to_string(), "172.20.0.1".parse().expect("ip")),
            ("WLAN".to_string(), "192.168.178.20".parse().expect("ip")),
            ("Tailscale".to_string(), "100.100.1.1".parse().expect("ip")),
            ("Loopback Pseudo-Interface 1".to_string(), "127.0.0.1".parse().expect("ip")),
            ("WLAN".to_string(), "fe80::1".parse().expect("ip")),
            ("Public".to_string(), "8.8.4.4".parse().expect("ip")),
        ];
        let a = filter_addresses(raw);
        let ips: Vec<&str> = a.iter().map(|x| x.ip.as_str()).collect();
        assert_eq!(ips, vec!["192.168.178.20", "192.168.1.10"]);
        assert_eq!(choose_ip(&a, Some("192.168.1.10")).as_deref(), Some("192.168.1.10"));
        assert_eq!(choose_ip(&a, Some("10.9.9.9")).as_deref(), Some("192.168.178.20"));
        assert_eq!(choose_ip(&[], None), None);
    }

    #[test]
    fn profile_parsing() {
        let out = "WLAN|Public\nvEthernet (WSL)|Public\nEthernet|Private\n";
        assert_eq!(parse_profiles(out, Some("WLAN")), Some(true));
        assert_eq!(parse_profiles(out, Some("Ethernet")), Some(false));
        assert_eq!(parse_profiles("vEthernet (WSL)|Public\nWLAN|Private", None), Some(false));
        assert_eq!(parse_profiles("", None), None);
    }
}
