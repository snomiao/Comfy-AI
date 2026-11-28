//! What bun does around dist/cli.js before and while it runs, as far as this
//! port imitates it. Where an invocation would see more of bun than that, it
//! is handed back, before anything is printed or changed.

use std::fs;
use std::io::{ErrorKind, IsTerminal};
use std::path::{Path, PathBuf};

use crate::js_fallback::HandBack;

/// Hands back what bun would answer differently from a plain run of the
/// program: variables meant for bun itself, `.env` files it would load,
/// bunfig.toml, and a package.json, tsconfig.json or jsconfig.json in the
/// current directory or above it that bun would complain about.
pub fn startup() -> Result<(), HandBack> {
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
            if exists(&file)? && !quiet_for_bun(&file, name == "package.json") {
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

/// A file bun reads without a word: strict JSON (bun takes more, but says
/// nothing about what JSON.parse takes too), and for a package.json no field
/// that bun checks and warns about ("type" other than "module" or "commonjs",
/// "exports" and "imports" of any shape).
fn quiet_for_bun(file: &Path, package: bool) -> bool {
    let Ok(bytes) = fs::read(file) else { return false };
    let Ok(text) = String::from_utf8(bytes) else { return false };
    let Some(value) = crate::json::parse(&text) else { return false };
    if package {
        if let Some(kind) = value.get("type") {
            if !matches!(kind.as_str(), Some("module" | "commonjs")) {
                return false;
            }
        }
        if value.has("exports") || value.has("imports") {
            return false;
        }
    }
    true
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
}
