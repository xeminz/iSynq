//! Link detection and validation (docs/sicherheit-mvp.md section 6).
//!
//! OWNER: files agent. Public API fixed by docs/spezifikation.md.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

/// Longest accepted link (chars of the trimmed input).
const MAX_LINK_CHARS: usize = 2048;

/// If the whole (trimmed) text is exactly one http/https URL with a non-empty host and
/// at most 2048 chars, returns it. Everything else (other schemes, text around the URL,
/// several URLs, whitespace inside) returns None.
pub fn as_single_link(text: &str) -> Option<Url> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_LINK_CHARS {
        return None;
    }
    // Whitespace inside means text around the URL or several URLs; control chars
    // would be silently stripped by the parser.
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    // Require the explicit "http://" / "https://" form (no "http:example.com").
    let lower_prefix: String = trimmed
        .chars()
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    if !(lower_prefix.starts_with("http://") || lower_prefix.starts_with("https://")) {
        return None;
    }
    let url = Url::parse(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    match url.host_str() {
        Some(h) if !h.is_empty() => Some(url),
        _ => None,
    }
}

/// True if the URL points to this machine or loopback (localhost, 127.0.0.0/8, [::1],
/// 0.0.0.0, or one of `own_ips`). Such links are never opened automatically.
pub fn is_local_target(url: &Url, own_ips: &[std::net::IpAddr]) -> bool {
    match url.host() {
        // No host: be conservative, never auto-open.
        None => true,
        Some(Host::Domain(d)) => is_local_name(d),
        Some(Host::Ipv4(ip)) => is_local_v4(ip, own_ips),
        Some(Host::Ipv6(ip)) => is_local_v6(ip, own_ips),
    }
}

fn is_local_name(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() || d == "localhost" || d.ends_with(".localhost") {
        return true;
    }
    // The laptop's own name ("MEIN-PC", "mein-pc.local").
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        let name = name.to_ascii_lowercase();
        if !name.is_empty() && (d == name || d == format!("{name}.local")) {
            return true;
        }
    }
    false
}

fn is_local_v4(ip: Ipv4Addr, own_ips: &[IpAddr]) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || own_ips.iter().any(|own| match own {
            IpAddr::V4(o) => *o == ip,
            IpAddr::V6(o) => o.to_ipv4_mapped() == Some(ip),
        })
}

fn is_local_v6(ip: Ipv6Addr, own_ips: &[IpAddr]) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_local_v4(v4, own_ips);
    }
    ip.is_loopback() || ip.is_unspecified() || own_ips.contains(&IpAddr::V6(ip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_and_https() {
        for ok in [
            "https://example.com",
            "http://example.com/a?b=c#d",
            "HTTPS://Example.COM/Pfad",
            "  https://example.com/x  \n",
            "https://www.youtube.com/watch?v=abc&t=10s",
            "https://user@example.com/",
            "http://192.168.1.10:8080/",
            "https://bücher.de/",
        ] {
            let url = as_single_link(ok).unwrap_or_else(|| panic!("{ok:?} sollte gehen"));
            assert!(matches!(url.scheme(), "http" | "https"));
        }
        assert_eq!(
            as_single_link(" https://example.com/x ").unwrap().as_str(),
            "https://example.com/x"
        );
        assert_eq!(
            as_single_link("https://bücher.de/").unwrap().host_str(),
            Some("xn--bcher-kva.de")
        );
    }

    #[test]
    fn rejects_other_schemes() {
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "file://server/share/x.exe",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox",
            "ms-settings:display",
            "ms-msdt:/id PCWDiagnostic",
            "ms-officecmd:{}",
            "search-ms:query=x&crumb=location:\\\\evil\\share",
            "shell:startup",
            "mailto:a@b.de",
            "tel:+491234",
            "ftp://example.com/",
            "ws://example.com/",
            "http:example.com",
            "https:/example.com",
            "//example.com",
            "example.com",
            "http://",
            "https://",
        ] {
            assert!(
                as_single_link(bad).is_none(),
                "{bad:?} sollte abgelehnt werden"
            );
        }
    }

    #[test]
    fn rejects_text_around_or_several_urls() {
        for bad in [
            "schau mal https://example.com",
            "https://example.com bitte lesen",
            "https://a.com https://b.com",
            "https://a.com\nhttps://b.com",
            "https://a.com\thttps://b.com",
            "https://exa mple.com",
            "https://example.com/\u{0000}",
            "https://example.com/\u{00A0}x",
            "",
            "   ",
        ] {
            assert!(
                as_single_link(bad).is_none(),
                "{bad:?} sollte abgelehnt werden"
            );
        }
    }

    #[test]
    fn length_limit() {
        let base = "https://example.com/";
        let at_limit = format!("{base}{}", "a".repeat(MAX_LINK_CHARS - base.len()));
        assert_eq!(at_limit.chars().count(), MAX_LINK_CHARS);
        assert!(as_single_link(&at_limit).is_some());
        let too_long = format!("{at_limit}a");
        assert!(as_single_link(&too_long).is_none());
        assert!(as_single_link(&format!("{base}{}", "b".repeat(5000))).is_none());
    }

    fn local(u: &str, own: &[IpAddr]) -> bool {
        is_local_target(&Url::parse(u).unwrap(), own)
    }

    #[test]
    fn detects_local_targets() {
        let none: &[IpAddr] = &[];
        for u in [
            "http://localhost/",
            "http://LOCALHOST:8080/admin",
            "http://localhost./",
            "http://app.localhost/",
            "http://127.0.0.1/",
            "http://127.1.2.3:3000/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://0.0.0.0:47474/",
            "http://[::1]/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            assert!(local(u, none), "{u} sollte lokal sein");
        }

        let own = [
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
            IpAddr::V6("fe80::1".parse().unwrap()),
        ];
        assert!(local("http://192.168.1.20:8080/", &own));
        assert!(local("http://[::ffff:192.168.1.20]/", &own));
        assert!(local("http://[fe80::1]/", &own));
        assert!(!local("http://192.168.1.21/", &own));
        assert!(!local("https://example.com/", &own));
        assert!(!local("https://localhost.example.com/", &own));
        assert!(!local("http://10.0.0.1/", &own));
    }

    #[test]
    fn own_computer_name_is_local() {
        if let Ok(name) = std::env::var("COMPUTERNAME")
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            assert!(local(&format!("http://{name}/"), &[]));
            assert!(local(
                &format!("http://{}.local/", name.to_lowercase()),
                &[]
            ));
        }
    }
}
