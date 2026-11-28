//! What bun does around dist/cli.js before and while it runs, as far as this
//! port imitates it. Where an invocation would see more of bun than that, it
//! is handed back, before anything is printed or changed.

use std::fs;
use std::io::{ErrorKind, IsTerminal};
use std::path::{Path, PathBuf};

use crate::js_fallback::HandBack;
use crate::json::{self, Value};

/// Hands back what bun would answer differently from a plain run of the
/// program: variables meant for bun itself, NO_COLOR and FORCE_COLOR
/// together, `.env` files it would load, bunfig.toml, and a package.json,
/// tsconfig.json or jsconfig.json in the current directory or above it that
/// bun would complain about.
pub fn startup() -> Result<(), HandBack> {
    // The bundle imports node's assert, whose colour check makes bun print
    // `(node:<pid>) Warning: The 'NO_COLOR' env is ignored due to the
    // 'FORCE_COLOR' env being set.` (bun 1.4.0: NO_COLOR not empty and
    // FORCE_COLOR "", 1, 2, 3 or true). Both set, whatever their values,
    // go back.
    if std::env::var_os("NO_COLOR").is_some() && std::env::var_os("FORCE_COLOR").is_some() {
        return Err(HandBack);
    }
    for (name, _) in std::env::vars_os() {
        let Some(name) = name.to_str() else { return Err(HandBack) };
        let upper = name.to_ascii_uppercase();
        let name = if cfg!(windows) { upper.as_str() } else { name };
        // BUN_INSTALL (and BUN_INSTALL_*) only say where bun and its
        // packages live; every bun user's profile sets the first.
        if (name.starts_with("BUN_") && !name.starts_with("BUN_INSTALL")) || ["NODE_", "MIMALLOC_", "ICU_"].iter().any(|p| name.starts_with(p)) {
            return Err(HandBack);
        }
    }
    let cwd = std::env::current_dir().map_err(|_| HandBack)?;
    // With NODE_ENV unset (any NODE_ variable went back above), these four.
    for name in [".env", ".env.local", ".env.development", ".env.development.local", "bunfig.toml"] {
        if exists(&cwd.join(name))? {
            return Err(HandBack);
        }
    }
    let mut bunfigs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        bunfigs.push(Path::new(&home).join(".bunfig.toml"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        bunfigs.push(Path::new(&xdg).join(".bunfig.toml"));
    }
    for file in bunfigs {
        if exists(&file)? {
            return Err(HandBack);
        }
    }
    for dir in cwd.ancestors() {
        for name in ["package.json", "tsconfig.json", "jsconfig.json"] {
            let file = dir.join(name);
            if exists(&file)? && !quiet_for_bun(&file, name) {
                return Err(HandBack);
            }
        }
    }
    Ok(())
}

/// Whether anything is at `path` (a dangling link counts).
fn exists(path: &Path) -> Result<bool, HandBack> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(false),
        Err(_) => Err(HandBack),
    }
}

/// A file bun reads without a word, by what bun 1.4.0 was seen to warn
/// about, and narrower where that was not tried: strict JSON (bun reads
/// comments and trailing commas too, but says nothing about what JSON.parse
/// takes) with no key twice in any object (bun warns about that), and
/// - in a package.json: no "type" other than "module" or "commonjs", no
///   "exports" or "imports" of any shape, and a "browser" object only of
///   strings and booleans;
/// - in a tsconfig.json or jsconfig.json: no "extends" (bun reads that file
///   too), and in compilerOptions a jsxFactory and jsxFragmentFactory that
///   are dotted names, an importsNotUsedAsValues of remove, preserve or
///   error, and paths an object of arrays of strings with at most one `*`
///   in each pattern and substitution, every substitution relative (./ or
///   ../) unless baseUrl is a string.
fn quiet_for_bun(file: &Path, name: &str) -> bool {
    let Ok(bytes) = fs::read(file) else { return false };
    let Ok(text) = String::from_utf8(bytes) else { return false };
    let Some((value, twice)) = json::parse_noting_duplicates(&text) else { return false };
    if twice {
        return false;
    }
    if name == "package.json" {
        if let Some(kind) = value.get("type") {
            if !matches!(kind.as_str(), Some("module" | "commonjs")) {
                return false;
            }
        }
        if value.has("exports") || value.has("imports") {
            return false;
        }
        if let Some(Value::Obj(mappings)) = value.get("browser") {
            if !mappings.iter().all(|(_, v)| matches!(v, Value::Str(_) | Value::Bool(_))) {
                return false;
            }
        }
        return true;
    }
    if value.has("extends") {
        return false;
    }
    let Some(options @ Value::Obj(_)) = value.get("compilerOptions") else { return true };
    for key in ["jsxFactory", "jsxFragmentFactory"] {
        if let Some(v) = options.get(key) {
            if !v.as_str().is_some_and(dotted_name) {
                return false;
            }
        }
    }
    if let Some(v) = options.get("importsNotUsedAsValues") {
        if !matches!(v.as_str(), Some("remove" | "preserve" | "error")) {
            return false;
        }
    }
    if let Some(paths) = options.get("paths") {
        let Value::Obj(patterns) = paths else { return false };
        let base_url = matches!(options.get("baseUrl"), Some(Value::Str(_)));
        for (pattern, substitutions) in patterns {
            let Value::Arr(substitutions) = substitutions else { return false };
            if pattern.lone.is_some() || pattern.text.matches('*').count() > 1 {
                return false;
            }
            for substitution in substitutions {
                let Some(text) = substitution.as_str() else { return false };
                if text.matches('*').count() > 1 || !(base_url || text.starts_with("./") || text.starts_with("../")) {
                    return false;
                }
            }
        }
    }
    true
}

/// `a`, `React.createElement`: names of ASCII letters, digits, `_` and `$`,
/// not starting with a digit, joined by dots.
fn dotted_name(text: &str) -> bool {
    text.split('.').all(|part| {
        let mut chars = part.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    })
}

/// Variables bun's fetch and WebSocket may route a connection through.
pub fn proxied() -> bool {
    std::env::vars_os().any(|(name, _)| {
        let name = name.to_string_lossy().to_ascii_uppercase();
        matches!(name.as_str(), "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY" | "WS_PROXY" | "WSS_PROXY")
    })
}

/// Does bun colour `console.error`? Read off bun 1.4.0 for each combination
/// (dotenvdotenc's port worked this out, under TERM unset, empty, dumb, xterm
/// and xterm-256color, and with COLORTERM, CI, TMUX, TERM_PROGRAM and
/// NODE_DISABLE_COLORS set and unset). `None` where the answer depends on
/// more: a value of NO_COLOR or FORCE_COLOR that was not tried, and standard
/// output a terminal with standard error not one, unless NO_COLOR or
/// FORCE_COLOR decides.
pub fn error_colour(no_color: Option<&str>, force_color: Option<&str>, stdout_is_terminal: bool, stderr_is_terminal: bool) -> Option<bool> {
    let disabled = match no_color {
        None | Some("" | "0" | "false" | "no") => false,
        Some("1" | "true" | "2" | "00" | " ") => true,
        Some(_) => return None,
    };
    let forced = match force_color {
        None => None,
        Some("" | "1" | "true" | "2" | " ") => Some(true),
        Some("0" | "false" | "no" | "00") => Some(false),
        Some(_) => return None,
    };
    match forced {
        Some(true) => Some(true),
        _ if disabled => Some(false),
        Some(false) => Some(stderr_is_terminal),
        None if stderr_is_terminal => Some(true),
        None if stdout_is_terminal => None,
        None => Some(false),
    }
}

/// Whether `console.error` is red in this process, or `HandBack` where that
/// is not known.
pub fn red_errors() -> Result<bool, HandBack> {
    let variable = |name: &str| match std::env::var_os(name) {
        None => Ok(None),
        Some(value) => value.into_string().map(Some).map_err(|_| HandBack),
    };
    let (no_color, force_color) = (variable("NO_COLOR")?, variable("FORCE_COLOR")?);
    let (out, err) = (std::io::stdout().is_terminal(), std::io::stderr().is_terminal());
    // A terminal on Windows is not proven (the parity runner has none there).
    if cfg!(windows) && (out || err) {
        return Err(HandBack);
    }
    error_colour(no_color.as_deref(), force_color.as_deref(), out, err).ok_or(HandBack)
}

/// One `console.error` line as bun writes it.
pub fn error_line(red: bool, text: &str) -> String {
    if red {
        format!("\x1b[0m\x1b[31m{text}\x1b[0m\n")
    } else {
        format!("{text}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_rules() {
        assert_eq!(error_colour(None, None, false, false), Some(false));
        assert_eq!(error_colour(None, None, true, true), Some(true));
        assert_eq!(error_colour(None, None, false, true), Some(true));
        assert_eq!(error_colour(None, None, true, false), None);
        assert_eq!(error_colour(Some("1"), None, true, true), Some(false));
        assert_eq!(error_colour(None, Some("1"), false, false), Some(true));
        assert_eq!(error_colour(Some("maybe"), None, false, false), None);
        assert_eq!(error_line(true, "x"), "\x1b[0m\x1b[31mx\x1b[0m\n");
    }

    /// What bun 1.4.0 says nothing about, and what it warns about.
    #[test]
    fn files_bun_reads_quietly() {
        let dir = std::env::temp_dir().join(format!("comfy-ai-quiet-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let quiet = |name: &str, text: &str| {
            let file = dir.join(name);
            fs::write(&file, text).unwrap();
            quiet_for_bun(&file, name)
        };
        for (name, text) in [
            ("package.json", r#"{"name":"x","type":"module","browser":{"./a.js":"./b.js","fs":false}}"#),
            ("package.json", r#"{"browser":5,"main":5,"sideEffects":"x","workspaces":5}"#),
            ("package.json", "[]"),
            ("tsconfig.json", r#"{"compilerOptions":{"strict":true,"paths":{"@/*":["./src/*"]},"jsxFactory":"React.createElement","importsNotUsedAsValues":"remove"}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"baseUrl":"","paths":{"@/*":["src/*"]}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":5}"#),
            ("jsconfig.json", "null"),
        ] {
            assert!(quiet(name, text), "{name} {text}");
        }
        for (name, text) in [
            ("package.json", r#"{"type":"Module"}"#),
            ("package.json", r#"{"type":null}"#),
            ("package.json", r#"{"exports":{}}"#),
            ("package.json", r#"{"browser":{"a":5}}"#),
            ("package.json", r#"{"browser":{"a":null}}"#),
            ("package.json", r#"{"type":"module","type":"module"}"#),
            ("package.json", r#"{"a":{"b":1,"b":1}}"#),
            ("package.json", "{bad"),
            ("tsconfig.json", r#"{"compilerOptions":{"paths":{"a":5}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"baseUrl":5,"paths":{"@/*":["src/*"]}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"paths":{"a*b*":["./x"]}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"paths":{"a":["./x/*/*"]}}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"jsxFactory":"a b"}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"jsxFragmentFactory":"a..b"}}"#),
            ("tsconfig.json", r#"{"compilerOptions":{"importsNotUsedAsValues":"Remove"}}"#),
            ("tsconfig.json", r#"{"extends":"./base.json"}"#),
            ("tsconfig.json", r#"{"compilerOptions":{},"compilerOptions":{}}"#),
            ("jsconfig.json", "// c
{}"),
        ] {
            assert!(!quiet(name, text), "{name} {text}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
