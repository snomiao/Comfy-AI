//! The pairing state file (ts/config.ts): `<COMFY_AI_CONFIG_DIR>/state.json`,
//! or `~/.config/comfy-ai/state.json`.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use crate::js_fallback::HandBack;
use crate::json::Value;

/// `statePath()`: `join(dir, 'state.json')` with node's lexical rules.
pub fn path() -> Result<PathBuf, HandBack> {
    let dir = match std::env::var_os("COMFY_AI_CONFIG_DIR") {
        Some(dir) => dir.into_string().map_err(|_| HandBack)?,
        None => {
            // os.homedir(): HOME (USERPROFILE on Windows), where it is set
            // and not empty.
            let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map_err(|_| HandBack)?;
            if home.is_empty() {
                return Err(HandBack);
            }
            format!("{home}/.config/comfy-ai")
        }
    };
    // path.join leaves out an empty part: COMFY_AI_CONFIG_DIR= is the
    // current directory.
    let joined = if dir.is_empty() { "state.json".to_string() } else { format!("{dir}/state.json") };
    if cfg!(windows) {
        return normalize_win32(&joined).map(PathBuf::from).ok_or(HandBack);
    }
    Ok(PathBuf::from(normalize_posix(&joined)))
}

/// node's `path.win32.normalize`, for a path on a drive (`C:\…`) or one
/// relative to the current directory; `None` for the other kinds.
pub fn normalize_win32(path: &str) -> Option<String> {
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\');
    let rest = if drive {
        &path[3..]
    } else if path.starts_with(['/', '\\']) || path.contains(':') {
        return None;
    } else {
        path
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !drive {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("\\");
    Some(match (drive, joined.is_empty()) {
        (true, _) => format!("{}\\{joined}", &path[..2]),
        (false, true) => ".".into(),
        (false, false) => joined,
    })
}

/// node's `path.posix.normalize`, for a path that does not end in a slash.
pub fn normalize_posix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

/// `readState()`: what `Bun.file(path).json()` gives, `{}` for a file that
/// is missing or not JSON. Bun's reader takes exactly what JSON.parse takes,
/// after a byte order mark, at any depth.
pub fn read() -> Result<Value, HandBack> {
    let path = path()?;
    let bytes = match fs::metadata(&path) {
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(Value::Obj(Vec::new())),
        Err(_) => return Err(HandBack),
        Ok(meta) if meta.is_dir() => return Ok(Value::Obj(Vec::new())),
        Ok(meta) if !meta.is_file() => return Err(HandBack),
        Ok(_) => fs::read(&path).map_err(|_| HandBack)?,
    };
    let text = String::from_utf8(bytes).map_err(|_| HandBack)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match crate::json::parse(text) {
        None => Ok(Value::Obj(Vec::new())),
        // `state.daemonUrl` of null throws, in bun's words.
        Some(Value::Null) => Err(HandBack),
        Some(value) => Ok(value),
    }
}

/// A field of the state as the TypeScript uses it: absent (undefined or
/// null, which `??` and a truthiness check treat alike here), or a string.
/// Anything else goes back.
pub fn text_field(state: &Value, key: &str) -> Result<Option<String>, HandBack> {
    match state.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(s)) if s.lone.is_none() => Ok(Some(s.text.clone())),
        Some(_) => Err(HandBack),
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_posix;

    #[test]
    fn normalizes_as_node_on_windows() {
        use super::normalize_win32;
        assert_eq!(normalize_win32("C:/Users/a/home/.config/comfy-ai/state.json").as_deref(), Some("C:\\Users\\a\\home\\.config\\comfy-ai\\state.json"));
        assert_eq!(normalize_win32("c:\\x\\..\\..\\state.json").as_deref(), Some("c:\\state.json"));
        assert_eq!(normalize_win32("state.json").as_deref(), Some("state.json"));
        assert_eq!(normalize_win32("a/./b//../state.json").as_deref(), Some("a\\state.json"));
        assert_eq!(normalize_win32("\\\\server\\share\\state.json"), None);
        assert_eq!(normalize_win32("/x/state.json"), None);
        assert_eq!(normalize_win32("C:x/state.json"), None);
    }

    #[test]
    fn normalizes_as_node() {
        for (input, out) in [("/a//b/./c/../state.json", "/a/b/state.json"), ("/state.json", "/state.json"), ("state.json", "state.json"), ("/state.json", "/state.json"), ("a/../../state.json", "../state.json"), ("/../state.json", "/state.json"), ("./x/state.json", "x/state.json"), ("../../a/state.json", "../../a/state.json")] {
            assert_eq!(normalize_posix(input), out, "{input}");
        }
    }
}
