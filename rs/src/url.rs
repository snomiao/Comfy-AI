//! The URLs the client commands take, as far as this port reads them: a
//! daemon on this machine, spelled the way `comfy-ai pair` writes it. Every
//! other spelling goes back: WHATWG URL parsing (`new URL`) has rules for
//! case, numbers in hosts, dot segments and percent-encoding that are not
//! imitated here, and https needs TLS.

use crate::js_fallback::HandBack;

#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    /// `localhost` or a loopback IPv4 address, as written.
    pub host: String,
    /// The port as written, if one was.
    pub port: Option<u16>,
    /// What follows the host and port: empty or starting with `/`.
    pub path: String,
}

impl Address {
    pub fn port_or_default(&self) -> u16 {
        self.port.unwrap_or(80)
    }

    /// `http://host[:port]`, the port left out where it is the default one,
    /// as URL.toString() writes it.
    pub fn origin(&self) -> String {
        match self.port {
            Some(port) if port != 80 => format!("http://{}:{port}", self.host),
            _ => format!("http://{}", self.host),
        }
    }

    /// deriveWsUrl(): ws://host[:port]/ctl, with `token` in the query.
    pub fn ctl(&self, token: Option<&str>) -> String {
        let origin = self.origin().replacen("http://", "ws://", 1);
        match token {
            Some(token) => format!("{origin}/ctl?token={}", form_encode(token)),
            None => format!("{origin}/ctl"),
        }
    }
}

/// `http://<host>[:<port>][/<path>]`, with no query, fragment or user, in
/// printable ASCII; the host `localhost` or 127.x.y.z in plain decimal.
pub fn parse(url: &str) -> Result<Address, HandBack> {
    let rest = url.strip_prefix("http://").ok_or(HandBack)?;
    if !url.bytes().all(|b| b.is_ascii_graphic()) || url.contains(['?', '#', '\\', '@', '"', '<', '>', '`', '{', '}', '^', '|']) {
        return Err(HandBack);
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            let valid = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit()) && !port.starts_with('0');
            let port: u32 = if valid { port.parse().map_err(|_| HandBack)? } else { return Err(HandBack) };
            if port == 0 || port > 65535 {
                return Err(HandBack);
            }
            (host, Some(port as u16))
        }
        None => (authority, None),
    };
    if host != "localhost" && !loopback_ipv4(host) {
        return Err(HandBack);
    }
    Ok(Address { host: host.to_string(), port, path: path.to_string() })
}

fn loopback_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts[0] == "127"
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) && (p.len() == 1 || !p.starts_with('0')) && p.parse::<u16>().is_ok_and(|n| n <= 255))
}

/// A path that fetch sends as it is written: no dot segment (also not
/// percent-encoded), nothing it would encode, and not two slashes at its
/// start (bun's fetch sends `//pair/x` and `///pair/x` as `/pair/x`).
pub fn plain_path(path: &str) -> bool {
    !path.starts_with("//")
        && path.split('/').all(|segment| {
            let lower = segment.to_ascii_lowercase();
            segment != "." && segment != ".." && !lower.contains("%2e")
        })
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~%!$&'()*+,;=:".contains(&b))
        && percent_escapes_whole(path)
}

fn percent_escapes_whole(path: &str) -> bool {
    let b = path.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if !(b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)) {
                return false;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    true
}

/// URLSearchParams' serializer (application/x-www-form-urlencoded).
pub fn form_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_pair_writes() {
        let a = parse("http://127.0.0.1:7437").unwrap();
        assert_eq!(a, Address { host: "127.0.0.1".into(), port: Some(7437), path: String::new() });
        assert_eq!(a.ctl(Some("a b/é")), "ws://127.0.0.1:7437/ctl?token=a+b%2F%C3%A9");
        assert_eq!(a.ctl(None), "ws://127.0.0.1:7437/ctl");
        assert_eq!(parse("http://localhost:80/pair/x").unwrap().origin(), "http://localhost");
        assert_eq!(parse("http://localhost/x").unwrap().port_or_default(), 80);
        for bad in ["https://127.0.0.1", "http://127.0.0.1:", "http://127.0.0.1:07437", "http://127.0.0.1:0", "http://127.0.0.1:70000", "http://LOCALHOST", "http://127.1", "http://127.0.0.01", "http://10.0.0.1", "http://a@127.0.0.1", "http://127.0.0.1/?x", "http://127.0.0.1/#x", "http://127.0.0.1/ x", "HTTP://127.0.0.1", "http://[::1]:7437", "http://example.com"] {
            assert_eq!(parse(bad), Err(HandBack), "{bad}");
        }
    }

    #[test]
    fn paths() {
        assert!(plain_path("/pair/abc-DEF_1"));
        assert!(plain_path(""));
        assert!(plain_path("/pair/a%20b"));
        assert!(plain_path("/pair//x/"));
        for bad in ["/pair/../x", "/pair/./x", "/pair/%2e%2E", "/pair/%zz", "/pair/%2", "/pair/a b", "/pair/é", "//pair/x", "///pair/x", "//"] {
            assert!(!plain_path(bad), "{bad}");
        }
    }
}
