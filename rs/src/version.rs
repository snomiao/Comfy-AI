//! `--version`, as yargs 18's `.version()` works it out inside dist/cli.js.
//!
//! yargs is bundled into dist/cli.js, so the version it prints is not the
//! package's own: it takes the path of dist/cli.js (bun gives the program its
//! real path, links resolved), cuts it at the last `node_modules` in it (a
//! substring, not a whole name), or takes the working directory where there
//! is none (a checkout), steps up once if that has an extension, and from
//! there looks upwards for the first directory with an entry named
//! `package.json` (escalade). The `version` of that file is printed if it is
//! truthy, `unknown` otherwise, and also when anything on the way fails. So
//! `bun i -g` prints `unknown` (bun's global package.json has no version),
//! and so does npm, unless a directory above its prefix has a package.json.
//!
//! Handed back: a version that is not a string (console.log formats it, in
//! colour on a terminal), a package.json that is not UTF-8, and a path whose
//! shape this does not take apart as node's path module does.

use std::fs;
use std::path::{Path, PathBuf};

use crate::js_fallback::{self, HandBack};
use crate::json::{self, Value};

const UNKNOWN: &str = "unknown";

/// What `comfy-ai --version` prints, without the line end.
pub fn text() -> Result<String, HandBack> {
    let entry = entry_path()?;
    let main = match entry.rfind("node_modules") {
        Some(i) => entry[..i].to_string(),
        None => String::new(),
    };
    // `mainFilename || process.cwd()`
    let mut start = if main.is_empty() { cwd()? } else { main };
    if !Paths::NATIVE.extname(&start)?.is_empty() {
        start = Paths::NATIVE.dirname(&start)?;
    }
    find_up(&start)
}

/// The directory yargs's y18n reads translations from:
/// `path.resolve(<dist/cli.js>, "../../../locales")`.
pub fn locales_dir() -> Result<PathBuf, HandBack> {
    let entry = entry_path()?;
    let p = Paths::NATIVE;
    let dir = p.dirname(&p.dirname(&p.dirname(&entry)?)?)?;
    Ok(Path::new(&dir).join("locales"))
}

/// The real path of the dist/cli.js that a hand-back would run.
fn entry_path() -> Result<String, HandBack> {
    let root = js_fallback::package_root().ok_or(HandBack)?;
    let real = fs::canonicalize(root.join("dist").join("cli.js")).map_err(|_| HandBack)?;
    let text = real.into_os_string().into_string().map_err(|_| HandBack)?;
    native_spelling(text)
}

/// A path as node spells it: on Windows without the `\\?\` that
/// canonicalize puts in front of a drive letter (any other form goes back).
fn native_spelling(text: String) -> Result<String, HandBack> {
    if cfg!(windows) {
        let rest = text.strip_prefix(r"\\?\").unwrap_or(&text);
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return Ok(rest.to_string());
        }
        return Err(HandBack);
    }
    if text.starts_with('/') {
        Ok(text)
    } else {
        Err(HandBack)
    }
}

fn cwd() -> Result<String, HandBack> {
    let dir = std::env::current_dir().map_err(|_| HandBack)?;
    native_spelling(dir.into_os_string().into_string().map_err(|_| HandBack)?)
}

/// escalade's sync walk from `start`, then the version in what it found.
fn find_up(start: &str) -> Result<String, HandBack> {
    let p = Paths::NATIVE;
    let mut dir = p.normalize(start)?;
    match fs::metadata(&dir) {
        Err(_) => return Ok(UNKNOWN.into()),
        Ok(meta) if !meta.is_dir() => dir = p.dirname(&dir)?,
        Ok(_) => {}
    }
    loop {
        // readdirSync: a directory that cannot be listed ends the walk, and
        // yargs takes the error for "no package.json".
        let Ok(entries) = fs::read_dir(&dir) else { return Ok(UNKNOWN.into()) };
        let mut found = false;
        for entry in entries {
            let entry = entry.map_err(|_| HandBack)?;
            if entry.file_name() == "package.json" {
                found = true;
                break;
            }
        }
        if found {
            return version_in(&Path::new(&dir).join("package.json"));
        }
        let parent = p.dirname(&dir)?;
        if parent == dir {
            return Ok(UNKNOWN.into());
        }
        dir = parent;
    }
}

/// `JSON.parse(readFileSync(file, "utf8")).version || "unknown"`, any error
/// being "unknown".
fn version_in(file: &Path) -> Result<String, HandBack> {
    let Ok(bytes) = fs::read(file) else { return Ok(UNKNOWN.into()) };
    // readFileSync would read other bytes as U+FFFD.
    let text = String::from_utf8(bytes).map_err(|_| HandBack)?;
    // JSON.parse takes no byte order mark; neither does json::parse.
    let Some(package) = json::parse(&text) else { return Ok(UNKNOWN.into()) };
    match package.get("version") {
        None => Ok(UNKNOWN.into()),
        Some(Value::Str(s)) if s.lone.is_none() => Ok(if s.text.is_empty() { UNKNOWN.into() } else { s.text.clone() }),
        Some(v) if !v.truthy() => Ok(UNKNOWN.into()),
        Some(_) => Err(HandBack),
    }
}

/// node's `path` functions, for the absolute paths this module meets: posix,
/// or win32 for a path that starts with a drive letter. Other shapes go
/// back.
#[derive(Clone, Copy)]
pub struct Paths {
    windows: bool,
}

impl Paths {
    pub const NATIVE: Paths = Paths { windows: cfg!(windows) };

    fn sep(self, b: u8) -> bool {
        b == b'/' || (self.windows && b == b'\\')
    }

    /// Where the path proper begins: after `/`, or after `X:\`.
    fn root_len(self, path: &str) -> Result<usize, HandBack> {
        let b = path.as_bytes();
        if self.windows {
            if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && self.sep(b[2]) {
                return Ok(3);
            }
        } else if b.first() == Some(&b'/') {
            return Ok(1);
        }
        Err(HandBack)
    }

    /// `path.extname`, as node writes it for both systems.
    pub fn extname(self, path: &str) -> Result<String, HandBack> {
        let start = self.root_len(path)?.min(if self.windows { 2 } else { 0 });
        let b = path.as_bytes();
        let (mut start_dot, mut start_part, mut end) = (None::<usize>, start, None::<usize>);
        let mut matched_slash = true;
        // 0: no dot after the last part began; 1: a dot then another dot or
        // the start; -1: a dot then another character.
        let mut pre_dot_state = 0i8;
        let mut i = b.len();
        while i > start {
            i -= 1;
            let c = b[i];
            if self.sep(c) {
                if !matched_slash {
                    start_part = i + 1;
                    break;
                }
                continue;
            }
            if end.is_none() {
                matched_slash = false;
                end = Some(i + 1);
            }
            if c == b'.' {
                if start_dot.is_none() {
                    start_dot = Some(i);
                } else if pre_dot_state != 1 {
                    pre_dot_state = 1;
                }
            } else if start_dot.is_some() {
                pre_dot_state = -1;
            }
        }
        let (Some(dot), Some(end)) = (start_dot, end) else { return Ok(String::new()) };
        if pre_dot_state == 0 || (pre_dot_state == 1 && dot == end - 1 && dot == start_part + 1) {
            return Ok(String::new());
        }
        Ok(path[dot..end].to_string())
    }

    /// `path.dirname`, for an absolute path.
    pub fn dirname(self, path: &str) -> Result<String, HandBack> {
        let root = self.root_len(path)?;
        let b = path.as_bytes();
        let mut end = None;
        let mut matched_slash = true;
        let mut i = b.len();
        while i > root {
            i -= 1;
            if self.sep(b[i]) {
                if !matched_slash {
                    end = Some(i);
                    break;
                }
            } else {
                matched_slash = false;
            }
        }
        Ok(match end {
            None => path[..root].to_string(),
            // node keeps a run of separators before the last part as it is
            // (`/a//b` gives `/a/`); such a path is not taken here.
            Some(end) if self.sep(b[end - 1]) && end - 1 >= root => return Err(HandBack),
            Some(end) => path[..end].to_string(),
        })
    }

    /// `path.resolve` of an absolute path: `.` and empty parts dropped, `..`
    /// taken back, no separator at the end but the root's; separators as
    /// the system writes them.
    pub fn normalize(self, path: &str) -> Result<String, HandBack> {
        let root = self.root_len(path)?;
        let mut parts: Vec<&str> = Vec::new();
        for part in path[root..].split(|c: char| c == '/' || (self.windows && c == '\\')) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => parts.push(part),
            }
        }
        let (head, sep) = if self.windows { (format!("{}\\", &path[..2]), "\\") } else { ("/".to_string(), "/") };
        Ok(format!("{head}{}", parts.join(sep)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSIX: Paths = Paths { windows: false };
    const WIN: Paths = Paths { windows: true };

    /// What node 20's path.posix and path.win32 answer for each.
    #[test]
    fn node_paths() {
        for (path, ext) in [("/a/b.c/", ".c"), ("/a/b/", ""), ("/a/.bashrc", ""), ("/a/b.", "."), ("/a/..", ""), ("/a/b.c.d", ".d"), ("/", ""), ("/a/my_", ""), ("/a/..b", ".b"), ("/a/.b.c//", ".c")] {
            assert_eq!(POSIX.extname(path).unwrap(), ext, "{path}");
        }
        for (path, dir) in [("/a/b/", "/a"), ("/a/b", "/a"), ("/a", "/"), ("/", "/"), ("/a/b.c/", "/a")] {
            assert_eq!(POSIX.dirname(path).unwrap(), dir, "{path}");
        }
        assert_eq!(POSIX.normalize("/a/b/").unwrap(), "/a/b");
        assert_eq!(POSIX.normalize("/").unwrap(), "/");
        assert_eq!(POSIX.normalize("/a/./b/../c").unwrap(), "/a/c");
        for (path, ext) in [("C:\\a\\b.c\\", ".c"), ("C:\\a\\b\\", ""), ("C:\\", ""), ("C:\\x.y", ".y")] {
            assert_eq!(WIN.extname(path).unwrap(), ext, "{path}");
        }
        for (path, dir) in [("C:\\a\\b\\", "C:\\a"), ("C:\\a", "C:\\"), ("C:\\", "C:\\"), ("C:\\a\\b", "C:\\a")] {
            assert_eq!(WIN.dirname(path).unwrap(), dir, "{path}");
        }
        assert_eq!(WIN.normalize("C:\\a\\b\\").unwrap(), "C:\\a\\b");
        assert_eq!(WIN.normalize("C:/a/b").unwrap(), "C:\\a\\b");
        assert!(POSIX.dirname("relative/x").is_err());
        assert!(WIN.dirname("\\\\server\\share\\x").is_err());
    }
}
