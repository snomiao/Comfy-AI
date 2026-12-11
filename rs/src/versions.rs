//! Which comfy-ai each side runs, as ts/versions.ts works it out: the
//! version a peer names (`plain`), their order (`compare`), and this
//! comfy-ai's own (`own`).

use std::cmp::Ordering;

use crate::js_fallback;
use crate::json::{self, Value};

/// plainVersion(): a string of at most 64 characters that is `1.2.3`,
/// `1.2.3-beta.4` or `1.2.3+build` (`^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?
/// (?:\+[0-9A-Za-z.-]+)?$`); `None` for any other value.
pub fn plain(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    let identifier = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let (main, build) = match text.split_once('+') {
        Some((main, build)) => (main, Some(build)),
        None => (text, None),
    };
    let (core, pre) = match main.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (main, None),
    };
    let numbers: Vec<&str> = core.split('.').collect();
    let plain = text.len() <= 64
        && numbers.len() == 3
        && numbers.iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && pre.is_none_or(identifier)
        && build.is_none_or(identifier);
    plain.then_some(text)
}

/// compareDigits(): leading zeros aside, the longer is larger, else the
/// text decides.
fn compare_digits(a: &str, b: &str) -> Ordering {
    let strip = |s: &'_ str| -> String {
        let t = s.trim_start_matches('0');
        if t.is_empty() && !s.is_empty() {
            "0".into()
        } else {
            t.into()
        }
    };
    let (x, y) = (strip(a), strip(b));
    x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
}

/// The three numbers and the pre-release identifiers of a plain version.
fn parts(v: &str) -> (Vec<&str>, Vec<&str>) {
    let bare = v.split('+').next().unwrap_or("");
    match bare.find('-') {
        Some(dash) => (bare[..dash].split('.').collect(), bare[dash + 1..].split('.').collect()),
        None => (bare.split('.').collect(), Vec::new()),
    }
}

/// compareVersions(): two plain versions in semver's order.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (x_core, x_pre) = parts(a);
    let (y_core, y_pre) = parts(b);
    for i in 0..3 {
        let c = compare_digits(x_core.get(i).copied().unwrap_or("0"), y_core.get(i).copied().unwrap_or("0"));
        if c != Ordering::Equal {
            return c;
        }
    }
    match (x_pre.is_empty(), y_pre.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    for i in 0..x_pre.len().max(y_pre.len()) {
        let (Some(p), Some(q)) = (x_pre.get(i), y_pre.get(i)) else {
            return if x_pre.get(i).is_none() { Ordering::Less } else { Ordering::Greater };
        };
        match (numeric(p), numeric(q)) {
            (true, true) => {
                let c = compare_digits(p, q);
                if c != Ordering::Equal {
                    return c;
                }
            }
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) if p != q => return p.cmp(q),
            (false, false) => {}
        }
    }
    Ordering::Equal
}

/// This comfy-ai's version, where dist/cli.js has its own from: the
/// package.json of the package. The binary's CARGO_PKG_VERSION is 0.0.0
/// outside a release, and in a release's parity run it is already the version
/// being released while dist/cli.js still names the one before.
pub fn own() -> Option<String> {
    let root = js_fallback::package_root()?;
    let text = std::fs::read_to_string(root.join("package.json")).ok()?;
    let package = json::parse(&text)?;
    plain(package.get("version")?).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::JsStr;

    fn text(s: &str) -> Value {
        Value::Str(JsStr::plain(s))
    }

    #[test]
    fn plain_versions() {
        for v in ["1.2.3", "0.0.0", "10.20.30", "1.2.3-beta.4", "1.2.3-0.a-b.--", "1.2.3+build.5", "1.2.3-rc.1+b-1", "001.2.3", "0.0.0-rehearsal.17"] {
            assert_eq!(plain(&text(v)), Some(v), "{v}");
        }
        let long = format!("1.2.3-{}", "a".repeat(58));
        assert_eq!(plain(&text(&long)), Some(long.as_str()));
        let too_long = format!("1.2.3-{}", "a".repeat(59));
        for v in ["", "1", "1.2", "1.2.3.4", "v1.2.3", " 1.2.3", "1.2.3 ", "1.2.3\n", "1.2.3-", "1.2.3+", "1.2.3-+b", "1.2.3+b+c", "1.2.3-a_b", "1..3", "1.2.x", "１.2.3", "1.2.3-é", too_long.as_str()] {
            assert_eq!(plain(&text(v)), None, "{v:?}");
        }
        assert_eq!(plain(&Value::Num(1.0)), None);
        assert_eq!(plain(&Value::Null), None);
        assert_eq!(plain(&json::parse(r#""1.2.3\ud800""#).unwrap()), None);
    }

    #[test]
    fn semver_order() {
        use Ordering::*;
        for (a, b, order) in [
            ("1.2.3", "1.2.3", Equal),
            ("1.2.3", "1.2.4", Less),
            ("1.10.0", "1.9.9", Greater),
            ("2.0.0", "10.0.0", Less),
            ("01.2.3", "1.2.3", Equal),
            ("1.2.3+a", "1.2.3+b", Equal),
            ("1.2.3-alpha", "1.2.3", Less),
            ("1.2.3", "1.2.3-alpha", Greater),
            ("1.0.0-alpha", "1.0.0-alpha.1", Less),
            ("1.0.0-alpha.1", "1.0.0-alpha.beta", Less),
            ("1.0.0-alpha.beta", "1.0.0-beta", Less),
            ("1.0.0-beta", "1.0.0-beta.2", Less),
            ("1.0.0-beta.2", "1.0.0-beta.11", Less),
            ("1.0.0-beta.11", "1.0.0-rc.1", Less),
            ("1.0.0-rc.1", "1.0.0", Less),
            ("1.0.0-0.3", "1.0.0-0.03", Equal),
            ("1.0.0-a..b", "1.0.0-a.0.b", Greater),
            ("1.0.0-B", "1.0.0-a", Less),
            ("99999999999999999999.0.0", "99999999999999999998.0.0", Greater),
        ] {
            assert_eq!(compare(a, b), order, "{a} {b}");
            assert_eq!(compare(b, a), order.reverse(), "{b} {a}");
        }
    }
}
