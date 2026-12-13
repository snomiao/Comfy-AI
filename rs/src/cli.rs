//! The commands of ts/cli.ts that this port answers itself, and the command
//! lines it takes for them. Everything else is handed back (`Err(HandBack)`)
//! before anything is printed, written or sent.

use std::cmp::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::bun;
use crate::js_fallback::{self, HandBack};
use crate::json::{self, JsStr, Value};
use crate::net::{self, Frame};
use crate::state;
use crate::url::{self, Address};
use crate::versions;

#[derive(Debug, Clone, PartialEq)]
pub enum Invocation {
    /// `comfy-ai` alone: demandCommand's message.
    Bare,
    /// yargs's help: the main one (`None`) or a command's.
    Help(Option<&'static str>),
    /// yargs's `--version`.
    Version,
    /// A usage error that yargs hands to the fail() handler: its message.
    Usage(String),
    Logout,
    Pair(String),
    List(Option<String>),
    Send { text: String, session: Option<String> },
    Eval { script: String, session: Option<String> },
    Kill(Option<String>),
    Tail(Option<String>),
    Attach(Option<String>),
}

/// What a command leaves behind on the screen, and its exit code.
pub struct Outcome {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: i32,
}

impl Outcome {
    fn out(text: &str) -> Outcome {
        Outcome { stdout: text.as_bytes().to_vec(), stderr: Vec::new(), code: 0 }
    }
    /// What the fail() handler prints for an error a command threw.
    fn failed(red: bool, message: &str) -> Outcome {
        Outcome { stdout: Vec::new(), stderr: bun::error_line(red, &format!("error: {message}")).into_bytes(), code: 1 }
    }
}

/// A value of an option this port takes: yargs reads a word that starts with
/// a dash as an option, takes `help` as the last word for a request for
/// help, and has rules of its own for the empty word; none of that is
/// imitated for a value.
fn plain(word: &str) -> bool {
    !word.is_empty() && !word.starts_with('-') && word != "help"
}

/// A plain `upgrade` line (`--check`, `--to <version>` or `--to=<version>`,
/// each at most once, in any order): the arguments cmdUpgrade gives
/// updates.mjs for it, `--check` first. `None` for any other line, which
/// yargs answers (help, the version, a usage error) or dist/cli.js runs.
pub fn plain_upgrade(args: &[String]) -> Option<Vec<String>> {
    let (first, rest) = args.split_first()?;
    if first != "upgrade" {
        return None;
    }
    let (mut check, mut to): (bool, Option<String>) = (false, None);
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        let value = match word.as_str() {
            "--check" if !check => {
                check = true;
                continue;
            }
            "--to" => words.next()?.as_str(),
            other => other.strip_prefix("--to=")?,
        };
        if to.is_some() || !plain(value) {
            return None;
        }
        to = Some(value.to_string());
    }
    let mut out = Vec::new();
    if check {
        out.push("--check".to_string());
    }
    if let Some(to) = to {
        out.extend(["--to".to_string(), to]);
    }
    Some(out)
}

/// The commands of ts/cli.ts, in the order yargs lists them.
pub const COMMANDS: [&str; 10] = ["serve", "pair", "list", "tail", "attach", "send", "eval", "kill", "logout", "upgrade"];

/// The positionals a command takes after its name: how many it needs, and
/// how many more it may have (`pair <url>`, `kill [session]`).
fn arity(command: &str) -> (usize, usize) {
    match command {
        "pair" | "send" | "eval" => (1, 0),
        "tail" | "attach" | "kill" => (0, 1),
        _ => (0, 0),
    }
}

/// The command lines this port takes. Words that do not start with a dash
/// are positionals, as yargs reads them (none is turned into a number: a
/// strict yargs 18 reports and passes them as typed). Of the words that do,
/// only these: `--help` and `--version` anywhere, `-s`/`--session` after
/// send and eval, `--daemon` after list, `--check` and `--to` after
/// upgrade, in the spellings below. Any other, `--` included, goes back.
///
/// What yargs then does with the line (dist/cli.js's own yargs 18, read and
/// tried): the last positional `help` is taken off and asks for help, as
/// `--help` does; help wins over `--version`, and both over every usage
/// error; the help is the command's when the first positional names one, the
/// main help otherwise. Without them, a first positional that names no
/// command makes every positional that names none an unknown argument; a
/// command checks its own count of positionals (too few: "Not enough
/// non-option arguments", too many: the extra ones are unknown arguments).
pub fn parse(args: &[String]) -> Result<Invocation, HandBack> {
    if args.is_empty() {
        return Ok(Invocation::Bare);
    }
    let (mut help, mut version) = (false, false);
    let mut words: Vec<&str> = Vec::new();
    let mut session: Option<String> = None;
    let mut daemon: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let word = args[i].as_str();
        i += 1;
        if word == "--help" {
            help = true;
            continue;
        }
        if word == "--version" {
            version = true;
            continue;
        }
        if !word.starts_with('-') {
            words.push(word);
            continue;
        }
        // An option of the command named first: its value, `--name value`
        // or `--name=value`, given once.
        let (slot, value) = match (words.first().copied(), word) {
            (Some("send" | "eval"), "-s" | "--session") | (Some("list"), "--daemon") | (Some("upgrade"), "--to") => {
                i += 1;
                (word, args.get(i - 1).map(String::as_str))
            }
            (Some("send" | "eval"), _) if word.starts_with("--session=") => ("--session", Some(&word["--session=".len()..])),
            (Some("list"), _) if word.starts_with("--daemon=") => ("--daemon", Some(&word["--daemon=".len()..])),
            (Some("upgrade"), _) if word.starts_with("--to=") => ("--to", Some(&word["--to=".len()..])),
            // A boolean: the word after it stays a positional.
            (Some("upgrade"), "--check") => continue,
            _ => return Err(HandBack),
        };
        let value = value.filter(|v| plain(v)).ok_or(HandBack)?.to_string();
        let held = if slot == "--daemon" { &mut daemon } else { &mut session };
        if held.replace(value).is_some() {
            return Err(HandBack);
        }
    }
    if help || words.last() == Some(&"help") {
        if words.last() == Some(&"help") {
            words.pop();
        }
        let topic = words.first().and_then(|word| COMMANDS.iter().find(|c| *c == word)).copied();
        return Ok(Invocation::Help(topic));
    }
    if version {
        return Ok(Invocation::Version);
    }
    let Some((&command, rest)) = words.split_first() else { return Err(HandBack) };
    if !COMMANDS.contains(&command) {
        let unknown: Vec<&str> = words.iter().copied().filter(|word| !COMMANDS.contains(word)).collect();
        return Ok(Invocation::Usage(unknown_arguments(&unknown)));
    }
    let (needed, optional) = arity(command);
    if rest.len() < needed {
        return Ok(Invocation::Usage(format!("Not enough non-option arguments: got {}, need at least {needed}", rest.len())));
    }
    if rest.len() > needed + optional {
        return Ok(Invocation::Usage(unknown_arguments(&rest[needed + optional..])));
    }
    // A line the command runs with: its own words, as the commands below
    // take them.
    let positional = rest.first().map(|word| word.to_string());
    if positional.as_deref().is_some_and(|word| !plain(word)) {
        return Err(HandBack);
    }
    match command {
        "logout" => Ok(Invocation::Logout),
        "pair" => Ok(Invocation::Pair(positional.ok_or(HandBack)?)),
        "list" => Ok(Invocation::List(daemon)),
        "send" => Ok(Invocation::Send { text: positional.ok_or(HandBack)?, session }),
        "eval" => Ok(Invocation::Eval { script: positional.ok_or(HandBack)?, session }),
        "kill" => Ok(Invocation::Kill(positional)),
        "tail" => Ok(Invocation::Tail(positional)),
        "attach" => Ok(Invocation::Attach(positional)),
        // The daemon is not ported; upgrade is main.rs's.
        _ => Err(HandBack),
    }
}

/// validation's unknownArguments: `Unknown argument: x`, or `Unknown
/// arguments: x, y`, a word that is all white space in double quotes.
fn unknown_arguments(words: &[&str]) -> String {
    let shown: Vec<String> = words.iter().map(|word| if json::js_trim(word).is_empty() { format!("\"{word}\"") } else { word.to_string() }).collect();
    let noun = if words.len() == 1 { "argument" } else { "arguments" };
    format!("Unknown {noun}: {}", shown.join(", "))
}

/// Answers one invocation, or hands it back.
pub fn run(invocation: Invocation) -> Result<Outcome, HandBack> {
    bun::startup()?;
    match invocation {
        Invocation::Bare => {
            let red = bun::red_errors()?;
            Ok(Outcome { stdout: Vec::new(), stderr: bun::error_line(red, "Specify a command").into_bytes(), code: 1 })
        }
        Invocation::Help(topic) => help(topic),
        Invocation::Version => {
            // A terminal on Windows is not proven (the parity runner has none there).
            if cfg!(windows) && (std::io::IsTerminal::is_terminal(&std::io::stdout()) || std::io::IsTerminal::is_terminal(&std::io::stderr())) {
                return Err(HandBack);
            }
            Ok(Outcome::out(&format!("{}\n", crate::version::text()?)))
        }
        Invocation::Usage(message) => {
            yargs_english()?;
            let red = bun::red_errors()?;
            Ok(Outcome { stdout: Vec::new(), stderr: bun::error_line(red, &message).into_bytes(), code: 1 })
        }
        Invocation::Logout => logout(),
        Invocation::Pair(url) => pair(&url),
        Invocation::List(daemon) => list(daemon.as_deref()),
        Invocation::Send { text, session } => send(&text, session.as_deref()),
        Invocation::Eval { script, session } => eval(&script, session.as_deref()),
        Invocation::Kill(session) => kill(session.as_deref()),
        Invocation::Tail(session) => stream(session.as_deref(), false),
        Invocation::Attach(session) => stream(session.as_deref(), true),
    }
}

// ───────────────────────────── help ─────────────────────────────

/// Whether yargs speaks English here: its y18n looks for `<locale>.json`
/// (and `<language>.json`) in `<dist/cli.js>/../../../locales`, the locale
/// being LC_ALL, LC_MESSAGES, LANG or LANGUAGE (the first one set and not
/// empty) up to a `.` or `:`, or en_US. Where that directory exists, or the
/// locale could name a file elsewhere, the help and the messages go back.
fn yargs_english() -> Result<(), HandBack> {
    let mut locale = "en_US".to_string();
    for name in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Some(value) = std::env::var_os(name) {
            let value = value.into_string().map_err(|_| HandBack)?;
            if !value.is_empty() {
                locale = value;
                break;
            }
        }
    }
    let cut = locale.split(['.', ':']).next().unwrap_or("");
    if !cut.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@')) || locale.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return Err(HandBack);
    }
    match std::fs::symlink_metadata(crate::version::locales_dir()?) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(HandBack),
    }
}

/// yargs's help, on stdout (console.log), exit 0. It is laid out for
/// `min(80, process.stdout.columns)` columns (80 where stdout is no
/// terminal); a narrower terminal, YARGS_DISABLE_WRAP and any terminal on
/// Windows go back.
fn help(topic: Option<&'static str>) -> Result<Outcome, HandBack> {
    yargs_english()?;
    if std::env::var_os("YARGS_DISABLE_WRAP").is_some() {
        return Err(HandBack);
    }
    // A terminal on Windows is not proven (the parity runner has none
    // there); elsewhere yargs lays the help out for the terminal's width, up
    // to 80 columns: a narrower one goes back.
    if cfg!(windows) && (std::io::IsTerminal::is_terminal(&std::io::stdout()) || std::io::IsTerminal::is_terminal(&std::io::stderr())) {
        return Err(HandBack);
    }
    if std::io::IsTerminal::is_terminal(&std::io::stdout()) && terminal_columns().is_none_or(|columns| columns < 80) {
        return Err(HandBack);
    }
    let name = topic.unwrap_or("");
    let text = crate::help::TEXTS.iter().find(|(n, _)| *n == name).map(|(_, text)| *text).ok_or(HandBack)?;
    let mut out = format!("{text}\n");
    if name == "list" {
        out.push_str(&daemon_option(&default_daemon_text()?).ok_or(HandBack)?);
        out.push('\n');
    }
    Ok(Outcome::out(&out))
}

/// DEFAULT_DAEMON as list's `--daemon` shows it.
fn default_daemon_text() -> Result<String, HandBack> {
    Ok(default_daemon()?.unwrap_or_else(|| BUILT_IN_DAEMON.to_string()))
}

/// The `--daemon` line of list's help, as cliui lays it out at 80 columns:
/// the type and default right-aligned on the option's line while they fit
/// there, on a line of their own while they fit that; `None` beyond, and
/// for a default that is not printable ASCII (cliui measures the width of
/// other text by rules of its own).
fn daemon_option(value: &str) -> Option<String> {
    if !value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return None;
    }
    let extra = format!("[string] [default: \"{value}\"]");
    match extra.len() {
        n if n <= 70 => Some(format!("  --daemon{}{extra}", " ".repeat(70 - n))),
        n if n <= 78 => Some(format!("  --daemon\n{}{extra}", " ".repeat(80 - n))),
        _ => None,
    }
}

/// The width of the terminal on stdout, as bun reads it for
/// process.stdout.columns; `None` where it cannot be read or is 0.
#[cfg(unix)]
fn terminal_columns() -> Option<u16> {
    #[repr(C)]
    struct Winsize {
        rows: u16,
        columns: u16,
        x: u16,
        y: u16,
    }
    extern "C" {
        fn ioctl(fd: std::os::raw::c_int, request: std::os::raw::c_ulong, ...) -> std::os::raw::c_int;
    }
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x4008_7468;
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "freebsd")))]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x5413;
    let mut size = Winsize { rows: 0, columns: 0, x: 0, y: 0 };
    // SAFETY: TIOCGWINSZ writes one struct winsize, which `size` is.
    let ok = unsafe { ioctl(1, TIOCGWINSZ, &mut size as *mut Winsize) } == 0;
    (ok && size.columns > 0).then_some(size.columns)
}

#[cfg(not(unix))]
fn terminal_columns() -> Option<u16> {
    None
}

// ───────────────────────────── shared ─────────────────────────────

/// DEFAULT_DAEMON: COMFY_AI_DAEMON with ws:/wss: made http:/https:, or the
/// built-in http://127.0.0.1:7437. `None` for the built-in one, which this
/// port does not connect to: it hands that back (so that no test of it can
/// reach a daemon someone runs on this machine), and the common setup, after
/// `comfy-ai pair`, names its daemon in the state file.
fn default_daemon() -> Result<Option<String>, HandBack> {
    match std::env::var_os("COMFY_AI_DAEMON") {
        None => Ok(None),
        Some(value) => {
            let value = value.into_string().map_err(|_| HandBack)?;
            if value.is_empty() {
                return Ok(None);
            }
            Ok(Some(if let Some(rest) = value.strip_prefix("ws:") {
                format!("http:{rest}")
            } else if let Some(rest) = value.strip_prefix("wss:") {
                format!("https:{rest}")
            } else {
                value
            }))
        }
    }
}

const BUILT_IN_DAEMON: &str = "http://127.0.0.1:7437";

struct Session {
    daemon_url: String,
    address: Address,
    id: String,
    token: Option<String>,
}

/// resolveSession(): the session named, or the paired one; the daemon and
/// token of the state file.
fn resolve_session(named: Option<&str>) -> Result<Result<Session, String>, HandBack> {
    let state = state::read()?;
    let id = match named {
        Some(id) => id.to_string(),
        None => match state.get("sessionId") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => return Ok(Err(NO_SESSION.to_string())),
            Some(Value::Str(s)) if s.text.is_empty() => return Ok(Err(NO_SESSION.to_string())),
            Some(Value::Num(n)) if *n == 0.0 || n.is_nan() => return Ok(Err(NO_SESSION.to_string())),
            Some(Value::Str(s)) if s.lone.is_none() => s.text.clone(),
            Some(_) => return Err(HandBack),
        },
    };
    // The built-in daemon goes back (see default_daemon).
    let daemon_url = match state::text_field(&state, "daemonUrl")? {
        Some(url) => url,
        None => default_daemon()?.ok_or(HandBack)?,
    };
    let token = state::text_field(&state, "token")?.filter(|t| !t.is_empty());
    let address = url::parse(&daemon_url)?;
    network()?;
    Ok(Ok(Session { daemon_url, address, id, token }))
}

const NO_SESSION: &str = "no paired session — run `comfy-ai pair <url>` first, or pass --session <id>.";

fn unreachable(daemon_url: &str) -> String {
    format!("cannot reach daemon at {daemon_url} — is `comfy-ai serve` running?")
}

/// A connection this port makes: none through a proxy.
fn network() -> Result<(), HandBack> {
    if bun::proxied() {
        return Err(HandBack);
    }
    Ok(())
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// crypto.randomUUID()
fn random_uuid() -> Result<String, HandBack> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| HandBack)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32]))
}

/// The text of a frame as `JSON.stringify` writes the object literal.
fn frame(fields: &[(&str, &str)]) -> String {
    let body: Vec<String> = fields.iter().map(|(k, v)| format!("{}:{}", json::quote(k), json::quote(v))).collect();
    format!("{{\"v\":1,{}}}", body.join(","))
}

/// parseDaemonMsg(): a JSON object with v === 1, or nothing.
fn daemon_message(text: &str) -> Option<Value> {
    let value = json::parse(text)?;
    match value.get("v") {
        Some(Value::Num(v)) if *v == 1.0 => Some(value),
        _ => None,
    }
}

fn is_type(msg: &Value, kind: &str) -> bool {
    msg.get("type").and_then(Value::as_str) == Some(kind)
}

/// The message a ported command ends with where the tab or the daemon
/// answered something this port does not reproduce, after a request that
/// cannot be taken back: Rust-only, and meant never to be seen.
fn stopped(what: &str) -> Outcome {
    Outcome { stdout: Vec::new(), stderr: format!("comfy-ai: {what}; this build does not handle that, run the command with COMFY_AI_NO_NATIVE=1 to see what the JavaScript makes of it\n").into_bytes(), code: 1 }
}

// ───────────────────────────── logout ─────────────────────────────

/// cmdLogout(): `{}` and a newline into the state file, its directory made
/// first.
fn logout() -> Result<Outcome, HandBack> {
    let path = state::path()?;
    write_state(&path, "{}\n")?;
    Ok(Outcome::out("cleared local pairing state.\n"))
}

/// writeState(): mkdirSync(dirname, { recursive: true }), then Bun.write
/// (in place, through a link, mode 0664 for a new file). Whatever would make
/// either fail goes back first, with nothing changed; should one fail all
/// the same, what this made is what the JavaScript makes before it fails the
/// same way, so it is handed back then too.
fn write_state(path: &std::path::Path, text: &str) -> Result<(), HandBack> {
    can_write(path)?;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir).map_err(|_| HandBack)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o664);
    let mut file = options.open(path).map_err(|_| HandBack)?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|_| HandBack)
}

/// Whether making the directory and writing the file can succeed, by what
/// is there now.
fn can_write(path: &std::path::Path) -> Result<(), HandBack> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    // On Windows bun's mkdirSync('.', { recursive: true }) throws EEXIST
    // (bun 1.4.2): a state file in the current directory goes back there.
    if cfg!(windows) && dir == std::path::Path::new(".") {
        return Err(HandBack);
    }
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            // There (through any link): a regular file this user may write.
            let meta = std::fs::metadata(path).map_err(|_| HandBack)?;
            if !meta.is_file() || meta.permissions().readonly() || !writable(path, false) {
                return Err(HandBack);
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            // The nearest directory that exists has to take a new entry.
            let mut existing = dir;
            loop {
                match std::fs::metadata(existing) {
                    Ok(meta) if meta.is_dir() => break,
                    Ok(_) => return Err(HandBack),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        existing = existing.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
                        if existing == std::path::Path::new(".") && std::fs::metadata(".").is_err() {
                            return Err(HandBack);
                        }
                    }
                    Err(_) => return Err(HandBack),
                }
            }
            if !writable(existing, true) {
                return Err(HandBack);
            }
            Ok(())
        }
        Err(_) => Err(HandBack),
    }
}

#[cfg(unix)]
fn writable(path: &std::path::Path, directory: bool) -> bool {
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn access(path: *const std::os::raw::c_char, mode: std::os::raw::c_int) -> std::os::raw::c_int;
    }
    const W_OK: std::os::raw::c_int = 2;
    const X_OK: std::os::raw::c_int = 1;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: a NUL-terminated path and two flags; access(2) only reads them.
    unsafe { access(c.as_ptr(), if directory { W_OK | X_OK } else { W_OK }) == 0 }
}

#[cfg(not(unix))]
fn writable(path: &std::path::Path, _directory: bool) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| !meta.permissions().readonly())
}

// ───────────────────────────── pair ─────────────────────────────

/// cmdPair(): GET the pairing URL; on success the state file is replaced by
/// what the daemon answered.
fn pair(url: &str) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    let target = json::js_trim(url);
    if !target.starts_with("http") {
        return Ok(Outcome::failed(red, &format!("expected an http(s) URL, got: {target}")));
    }
    network()?;
    let address = url::parse(target)?;
    if !url::plain_path(&address.path) {
        return Err(HandBack);
    }
    let path = state::path()?;
    // The claim cannot be taken back: whatever would keep the state from
    // being written goes back before it.
    can_write(&path)?;
    // A comfy-ai daemon gives out a token for GET /pair/<code> and answers
    // with a JSON object (Response.json, with a length), or, where its
    // handler throws after the claim (a title too deep for its
    // JSON.stringify), with bun's HTML error page and status 500. Every
    // answer that may follow a claim is answered here. What goes back after
    // the request is a whole answer that shows that no comfy-ai daemon gave
    // out a token (anything but a JSON object at a status below 500, or to
    // a path that is not a claim): the JavaScript asks again.
    let claim = address.path.starts_with("/pair/");
    let response = match net::get(&address, &address.path) {
        net::Get::Unreachable | net::Get::Unusual => return Err(HandBack),
        net::Get::Broken if claim => {
            js_fallback::commit();
            return Ok(stopped("the connection to the daemon broke before its answer to the pairing request was complete"));
        }
        net::Get::Broken => return Err(HandBack),
        net::Get::Answer(response) => response,
    };
    let status = response.status;
    // res.json() reads what JSON.parse reads (it also takes an empty body as
    // null, skips a byte order mark and reads bytes that are not UTF-8 as
    // U+FFFD, none of which a daemon sends); what it throws for the rest is
    // in words that change with bun's version ("Failed to parse JSON" in
    // 1.4.0, JavaScriptCore's "JSON Parse error: …" in 1.4.4 and 1.4.2).
    let text = String::from_utf8(response.body).ok().filter(|text| !text.is_empty() && !text.starts_with('\u{feff}'));
    let mut body = match text.as_deref().and_then(json::parse) {
        Some(body @ Value::Obj(_)) => body,
        _ if claim && status >= 500 => {
            js_fallback::commit();
            return Ok(stopped("the daemon answered the pairing request with a server error that is not a JSON object"));
        }
        _ => return Err(HandBack),
    };
    if !(200..300).contains(&status) || !body.get("ok").is_some_and(Value::truthy) {
        // No token was given out: a hand-back only asks again.
        let reason = match body.get("error") {
            Some(error) => json::js_string(error).ok_or(HandBack)?,
            None => format!("HTTP {status}"),
        };
        return Ok(Outcome::failed(red, &format!("pairing failed: {reason}")));
    }
    js_fallback::commit();
    let daemon_url = address.origin();
    let (session_id, token, title) = (body.take("sessionId"), body.take("token"), body.take("title"));
    let name = match &title {
        Some(title) if *title != Value::Null => json::js_string(title),
        _ => match &session_id {
            Some(id) => json::js_string(id),
            None => Some("undefined".to_string()),
        },
    };
    let mut fields: Vec<(JsStr, Value)> = Vec::new();
    if let Some(v) = session_id {
        fields.push((JsStr::plain("sessionId"), v));
    }
    if let Some(v) = token {
        fields.push((JsStr::plain("token"), v));
    }
    fields.push((JsStr::plain("daemonUrl"), Value::Str(JsStr::plain(daemon_url))));
    if let Some(v) = title {
        fields.push((JsStr::plain("title"), v));
    }
    fields.push((JsStr::plain("pairedAt"), Value::Num(now_ms())));
    let Some(text) = json::pretty(&Value::Obj(fields), 0) else {
        return Ok(stopped(&format!("the daemon paired this session with a value nested deeper than {} levels", json::MAX_NEST)));
    };
    if write_state(&path, &format!("{text}\n")).is_err() {
        return Ok(stopped(&format!("the session was paired, but {} could not be written", path.display())));
    }
    // The TypeScript throws here, after writeState, in its own words.
    let Some(name) = name else {
        return Ok(stopped(&format!("the session was paired and saved, but its title or id is nested deeper than {} levels, or a value JavaScript cannot turn into text", json::MAX_NEST)));
    };
    Ok(Outcome::out(&format!("Paired with session \"{name}\".\nTry: comfy-ai send \"hello\"\n")))
}

// ───────────────────────────── list ─────────────────────────────

/// cmdList(): every open session, one line each, and on stderr a line about
/// the daemon: which comfy-ai each runs, as the daemon's answer says.
fn list(flag: Option<&str>) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    let own = versions::own();
    let default = default_daemon()?;
    let state = state::read()?;
    // `--daemon` left at its default (or given as that same text) lets the
    // paired daemon win; the built-in daemon goes back (see default_daemon).
    let daemon_url = match flag {
        Some(given) if given != default.as_deref().unwrap_or(BUILT_IN_DAEMON) => given.to_string(),
        _ => match state::text_field(&state, "daemonUrl")? {
            Some(url) => url,
            None => default.ok_or(HandBack)?,
        },
    };
    let address = url::parse(&daemon_url)?;
    network()?;
    let Some(mut ws) = net::connect(&address, &address.ctl(None)) else {
        return Ok(Outcome::failed(red, &unreachable(&daemon_url)));
    };
    if !net::send_text(&mut ws, frame(&[("type", "list")])) {
        return Err(HandBack);
    }
    let forever = Instant::now() + Duration::from_secs(60 * 60 * 24 * 365);
    loop {
        match net::next(&mut ws, forever) {
            Frame::Text(text) => {
                let Some(msg) = daemon_message(&text) else { continue };
                if !is_type(&msg, "sessions") {
                    continue;
                }
                // Closed properly either way, also before a hand-back.
                let out = sessions_text(&msg, own.as_deref());
                net::close(&mut ws, Duration::from_millis(500));
                let daemon = daemon_line(msg.get("version"), own.as_deref());
                return Ok(Outcome { stdout: out?.into_bytes(), stderr: daemon.into_bytes(), code: 0 });
            }
            // bun 1.4.0's client drops the connection and the TypeScript
            // waits for ever; 1.4.4's fires `error`, and it fails with
            // `list failed`. The JavaScript asks again (read-only).
            Frame::TooBig | Frame::Timeout => return Err(HandBack),
            // Nothing in the TypeScript listens for the end: it waits for
            // ever. So does this.
            Frame::Gone => loop {
                std::thread::sleep(Duration::from_secs(3600));
            },
        }
    }
}

fn sessions_text(msg: &Value, own: Option<&str>) -> Result<String, HandBack> {
    let Some(Value::Arr(sessions)) = msg.get("sessions") else { return Err(HandBack) };
    if sessions.is_empty() {
        return Ok("(no SPA tabs connected)\n".into());
    }
    let mut out = String::new();
    for s in sessions {
        if !matches!(s, Value::Obj(_)) {
            return Err(HandBack);
        }
        let id = match s.get("id") {
            None => "undefined".to_string(),
            Some(id) => json::js_string(id).ok_or(HandBack)?,
        };
        let title = match s.get("title") {
            None | Some(Value::Null) => "(untitled)".to_string(),
            Some(title) => json::js_string(title).ok_or(HandBack)?,
        };
        let age = match s.get("openedAt") {
            None => "NaN".to_string(),
            Some(Value::Num(opened)) => to_fixed_0((now_ms() - opened) / 1000.0),
            Some(_) => return Err(HandBack),
        };
        let runs = match s.get("version").and_then(versions::plain) {
            Some(version) => format!("  comfy-ai {version}{}", than(version, own)),
            None => String::new(),
        };
        out.push_str(&format!("{id}  {title}  +{age}s{runs}\n"));
    }
    Ok(out)
}

/// than(): `, older than this comfy-ai (1.4.0)`, `, newer …`, or nothing.
fn than(version: &str, own: Option<&str>) -> String {
    match own.map(|own| (versions::compare(version, own), own)) {
        Some((Ordering::Less, own)) => format!(", older than this comfy-ai ({own})"),
        Some((Ordering::Greater, own)) => format!(", newer than this comfy-ai ({own})"),
        _ => String::new(),
    }
}

/// daemonLine(), and the line end process.stderr.write is given.
fn daemon_line(version: Option<&Value>, own: Option<&str>) -> String {
    let Some(daemon) = version.and_then(versions::plain) else {
        return match own {
            Some(own) => format!("daemon: a comfy-ai older than {own}, which does not say its version: restart `comfy-ai serve` to run {own}\n"),
            None => "daemon: a comfy-ai that does not say its version\n".into(),
        };
    };
    match own.map(|own| (versions::compare(daemon, own), own)) {
        Some((Ordering::Less, own)) => format!("daemon: comfy-ai {daemon}{}: restart `comfy-ai serve` to run {own}\n", than(daemon, Some(own))),
        Some((Ordering::Greater, own)) => format!("daemon: comfy-ai {daemon}{}: update this one with `comfy-ai upgrade`\n", than(daemon, Some(own))),
        _ => format!("daemon: comfy-ai {daemon}\n"),
    }
}

/// Number.prototype.toFixed(0).
fn to_fixed_0(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let (sign, x) = if x < 0.0 { ("-", -x) } else { ("", x) };
    if x >= 1e21 {
        return format!("{sign}{}", json::number_text(x));
    }
    let whole = x.floor();
    let n = if x - whole >= 0.5 { whole + 1.0 } else { whole };
    format!("{sign}{}", n as u128)
}

// ───────────────────────────── send, kill ─────────────────────────────

/// cmdSend(): one `send` frame, 50 ms for the daemon to pass it on, close.
fn send(text: &str, named: Option<&str>) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    let session = match resolve_session(named)? {
        Ok(session) => session,
        Err(message) => return Ok(Outcome::failed(red, &message)),
    };
    let Some(mut ws) = net::connect(&session.address, &session.address.ctl(session.token.as_deref())) else {
        return Ok(Outcome::failed(red, &unreachable(&session.daemon_url)));
    };
    js_fallback::commit();
    net::send_text(&mut ws, frame(&[("type", "send"), ("sessionId", &session.id), ("text", text)]));
    net::idle(&mut ws, 50);
    net::close(&mut ws, Duration::from_millis(500));
    Ok(Outcome::out(""))
}

/// cmdKill(): one `abort` frame, 50 ms, close, and a line on stderr.
fn kill(named: Option<&str>) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    let session = match resolve_session(named)? {
        Ok(session) => session,
        Err(message) => return Ok(Outcome::failed(red, &message)),
    };
    let Some(mut ws) = net::connect(&session.address, &session.address.ctl(session.token.as_deref())) else {
        return Ok(Outcome::failed(red, &unreachable(&session.daemon_url)));
    };
    js_fallback::commit();
    net::send_text(&mut ws, frame(&[("type", "abort"), ("sessionId", &session.id)]));
    net::idle(&mut ws, 50);
    net::close(&mut ws, Duration::from_millis(500));
    Ok(Outcome { stdout: Vec::new(), stderr: bun::error_line(red, &format!("abort sent to {}", session.id)).into_bytes(), code: 0 })
}

// ───────────────────────────── tail, attach ─────────────────────────────

/// cmdTail() and cmdAttach(): a `subscribe` frame and a line on stderr; from
/// then on every event of the session goes to stdout (formatEvent) and every
/// error the daemon sends to stderr, for as long as the process lives. The
/// TypeScript listens on after the daemon has closed the connection too: it
/// ends only when it is interrupted. attach also sends each line of stdin as
/// a `send` frame (trimmed; an empty one is not sent), and when stdin ends it
/// closes the connection and exits 0.
fn stream(named: Option<&str>, attach: bool) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    // A console on Windows is not proven (the parity runner has none there).
    if attach && cfg!(windows) && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Err(HandBack);
    }
    let session = match resolve_session(named)? {
        Ok(session) => session,
        Err(message) => return Ok(Outcome::failed(red, &message)),
    };
    let Some(mut ws) = net::connect(&session.address, &session.address.ctl(session.token.as_deref())) else {
        return Ok(Outcome::failed(red, &unreachable(&session.daemon_url)));
    };
    js_fallback::commit();
    net::send_text(&mut ws, frame(&[("type", "subscribe"), ("sessionId", &session.id)]));
    let mut screen = Screen { red, stdout_gone: false };
    screen.error_line(&if attach {
        format!("attached to {} — type to send, Ctrl+D to detach", session.id)
    } else {
        format!("tailing {} — Ctrl+C to exit", session.id)
    });
    let lines = attach.then(stdin_lines);
    let mut open = true;
    loop {
        if open {
            let wait = if lines.is_some() { Duration::from_millis(20) } else { Duration::from_secs(60 * 60 * 24 * 365) };
            match net::next(&mut ws, Instant::now() + wait) {
                Frame::Text(text) => {
                    if let Some(stop) = screen.message(&text) {
                        return Ok(stop);
                    }
                }
                Frame::Timeout => {}
                // Nothing listens for the end, nor for an `error` once the
                // connection is open (bun 1.4.0 drops a message over its
                // limit, 1.4.4 fires `error`): the command goes on.
                Frame::Gone => open = false,
                Frame::TooBig => {
                    net::drop_connection(&mut ws);
                    open = false;
                }
            }
        }
        let Some(lines) = &lines else {
            if !open {
                loop {
                    std::thread::sleep(Duration::from_secs(3600));
                }
            }
            continue;
        };
        loop {
            let input = if open {
                match lines.try_recv() {
                    Ok(input) => input,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => Input::End(Vec::new()),
                }
            } else {
                lines.recv().unwrap_or(Input::End(Vec::new()))
            };
            let (line, end) = match input {
                Input::Line(line) => (line, false),
                Input::End(rest) => (rest, true),
            };
            // bun's console iterator: a TextDecoder that writes U+FFFD for
            // bytes that are not UTF-8; then String.prototype.trim.
            let text = String::from_utf8_lossy(&line);
            let text = json::js_trim(&text);
            if !text.is_empty() && open {
                // A send on a connection that has gone is dropped, as
                // WebSocket.send drops it.
                net::send_text(&mut ws, frame(&[("type", "send"), ("sessionId", &session.id), ("text", text)]));
            }
            if end {
                // ws.close() in the same turn as the last send: what comes
                // after it is not read. The process ends with it.
                if open {
                    net::close(&mut ws, Duration::from_millis(500));
                }
                return Ok(Outcome::out(""));
            }
        }
    }
}

/// A line of stdin, or the end of it with what came after the last LF.
enum Input {
    Line(Vec<u8>),
    End(Vec<u8>),
}

/// The lines of stdin as bun's `for await (const line of console)` gives
/// them: split at each LF only (a CR stays, for trim to take), and at the
/// end whatever is left after the last LF, together with the end.
fn stdin_lines() -> std::sync::mpsc::Receiver<Input> {
    use std::io::Read;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let start = pending.len();
                    pending.extend_from_slice(&chunk[..n]);
                    let mut from = 0;
                    for i in start..pending.len() {
                        if pending[i] == b'\n' {
                            if tx.send(Input::Line(pending[from..i].to_vec())).is_err() {
                                return;
                            }
                            from = i + 1;
                        }
                    }
                    pending.drain(..from);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = tx.send(Input::End(pending));
    });
    rx
}

/// Where tail and attach write, as the TypeScript writes there.
struct Screen {
    red: bool,
    /// stdout's reader has gone: bun reports the first EPIPE (a report of
    /// its own, with a stack trace, not copied) and writes nothing more
    /// there; the command goes on.
    stdout_gone: bool,
}

impl Screen {
    /// process.stdout.write(text + '\n')
    fn line(&mut self, text: &str) {
        use std::io::Write;
        if self.stdout_gone {
            return;
        }
        let mut out = std::io::stdout().lock();
        if out.write_all(format!("{text}\n").as_bytes()).and_then(|()| out.flush()).is_err() {
            self.stdout_gone = true;
        }
    }

    /// console.error(text)
    fn error_line(&mut self, text: &str) {
        use std::io::Write;
        let _ = std::io::stderr().write_all(bun::error_line(self.red, text).as_bytes());
    }

    /// The listener of cmdTail and cmdAttach, for one frame. `Some` ends the
    /// command where the TypeScript throws (bun reports the TypeError in its
    /// own words, with a stack trace, and goes on): a Rust-only message.
    fn message(&mut self, text: &str) -> Option<Outcome> {
        let msg = daemon_message(text)?;
        if is_type(&msg, "event") {
            match format_event(msg.get("payload")) {
                Some(line) => self.line(&line),
                None => return Some(stopped("the tab sent an event that JavaScript cannot print (a payload missing or null, a value nested deeper than 1000 levels, or an object with a key `toString`)")),
            }
        }
        if is_type(&msg, "error") {
            match show(msg.get("message")) {
                Some(message) => self.error_line(&format!("error: {message}")),
                None => return Some(stopped("the daemon sent an error message that JavaScript cannot print")),
            }
        }
        None
    }
}

/// `${value}` for a value read off a JSON object: `undefined` where it is
/// missing; `None` where String() throws or recurses too deep.
fn show(value: Option<&Value>) -> Option<String> {
    match value {
        None => Some("undefined".into()),
        Some(value) => json::js_string(value),
    }
}

/// formatEvent(payload), as `formatEvent(payload) + '\n'` makes it text:
/// `undefined` for a kind it does not know; `None` where it throws.
fn format_event(payload: Option<&Value>) -> Option<String> {
    let payload = payload.filter(|p| **p != Value::Null)?;
    // A property of a value that is not an object is undefined here: no
    // primitive has these.
    let field = |key: &str| payload.get(key);
    Some(match field("kind").and_then(Value::as_str) {
        Some("message") => format!("[{}] {}", show(field("role"))?, show(field("text"))?),
        Some("delta") => show(field("text"))?,
        Some("tool") => {
            let head = format!("$ {}", show(field("script"))?);
            let mut body: Vec<String> = Vec::new();
            if let Some(stdout) = field("stdout").filter(|v| v.truthy()) {
                body.push(json::js_string(stdout)?);
            }
            if let Some(stderr) = field("stderr").filter(|v| v.truthy()) {
                body.push(format!("[stderr] {}", json::js_string(stderr)?));
            }
            let tail = format!("(exit {})", show(field("exitCode"))?);
            [head, body.join("\n"), tail].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")
        }
        Some("state") if field("isStreaming").is_some_and(Value::truthy) => "(streaming…)".into(),
        Some("state") => "(idle)".into(),
        Some("clear") => "--- session cleared ---".into(),
        _ => "undefined".into(),
    })
}

// ───────────────────────────── eval ─────────────────────────────

/// cmdEval(): an `eval` frame with a new opId, then the tab's answer to it,
/// written out as it came, and its exit code; 60 s at most.
fn eval(script: &str, named: Option<&str>) -> Result<Outcome, HandBack> {
    let red = bun::red_errors()?;
    let session = match resolve_session(named)? {
        Ok(session) => session,
        Err(message) => return Ok(Outcome::failed(red, &message)),
    };
    let op_id = random_uuid()?;
    let Some(mut ws) = net::connect(&session.address, &session.address.ctl(session.token.as_deref())) else {
        return Ok(Outcome::failed(red, &unreachable(&session.daemon_url)));
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    js_fallback::commit();
    net::send_text(&mut ws, frame(&[("type", "eval"), ("sessionId", &session.id), ("opId", &op_id), ("script", script)]));
    loop {
        let frame = net::next(&mut ws, deadline);
        match frame {
            Frame::Text(ref text) => {
                let Some(msg) = daemon_message(text) else { continue };
                let ours = msg.get("opId").and_then(Value::as_str) == Some(op_id.as_str());
                if is_type(&msg, "evalResult") && ours {
                    let outcome = eval_result(red, &msg);
                    net::close(&mut ws, Duration::from_millis(500));
                    return Ok(outcome);
                }
                if is_type(&msg, "error") && ours {
                    net::close(&mut ws, Duration::from_millis(500));
                    let message = match msg.get("message") {
                        None => Some(String::new()),
                        Some(message) => json::js_string(message),
                    };
                    return Ok(match message {
                        Some(message) => Outcome::failed(red, &message),
                        None => stopped(&format!("the daemon answered the eval with an error message nested deeper than {} levels, or one JavaScript cannot turn into text", json::MAX_NEST)),
                    });
                }
            }
            Frame::Gone | Frame::TooBig => {
                // Nothing listens for the end, nor for an `error` after the
                // connection opened (bun 1.4.4 fires one for a message over
                // its limit, 1.4.0 drops the connection): the timer still
                // runs.
                if matches!(frame, Frame::TooBig) {
                    net::drop_connection(&mut ws);
                }
                let now = Instant::now();
                if now < deadline {
                    std::thread::sleep(deadline - now);
                }
                return Ok(Outcome::failed(red, "eval timed out (60s)"));
            }
            Frame::Timeout => return Ok(Outcome::failed(red, "eval timed out (60s)")),
        }
    }
}

/// The evalResult written out, and process.exit(exitCode ?? 0).
fn eval_result(red: bool, msg: &Value) -> Outcome {
    let mut outcome = Outcome { stdout: Vec::new(), stderr: Vec::new(), code: 0 };
    for (key, stream) in [("stdout", &mut outcome.stdout), ("stderr", &mut outcome.stderr)] {
        match msg.get(key) {
            Some(value) if value.truthy() => match value {
                Value::Str(s) => stream.extend_from_slice(s.text.as_bytes()),
                _ => return stopped(&format!("the tab answered the eval with a {key} that is not text")),
            },
            _ => {}
        }
    }
    match exit_status(msg.get("exitCode")) {
        Ok(code) => outcome.code = code,
        Err(message) => {
            outcome.stderr.extend_from_slice(bun::error_line(red, &format!("error: {message}")).as_bytes());
            outcome.code = 1;
        }
    }
    outcome
}

/// What process.exit(code) does under bun with a code from JSON: the exit
/// status, or the message of the error it throws. A string that is not
/// empty is taken as Number() reads it, unless that is NaN.
fn exit_status(code: Option<&Value>) -> Result<i32, String> {
    const MAX: f64 = 9_007_199_254_740_991.0;
    match code {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Str(s)) => {
            let n = string_to_number(&s.text);
            if s.text.is_empty() || n.is_nan() {
                return Err(format!("The \"code\" argument must be of type number. Received type string ({})", inspect_string(s)));
            }
            exit_status(Some(&Value::Num(n)))
        }
        Some(Value::Num(n)) if n.is_finite() && n.fract() == 0.0 && n.abs() <= MAX => {
            let n = *n as i64;
            // The status a parent sees: the low byte on Unix; on Windows
            // the 32 bits of the code.
            Ok(if cfg!(windows) { n as i32 } else { n.rem_euclid(256) as i32 })
        }
        Some(Value::Num(n)) if n.is_finite() && n.fract() == 0.0 => {
            Err(format!("The value of \"code\" is out of range. It must be >= -9007199254740991 && <= 9007199254740991. Received {}", separated(&json::number_text(*n))))
        }
        Some(Value::Num(n)) => Err(format!("The value of \"code\" is out of range. It must be an integer. Received {}", json::number_text(*n))),
        Some(Value::Bool(b)) => Err(format!("The \"code\" argument must be of type number. Received type boolean ({b})")),
        Some(Value::Obj(_)) => Err("The \"code\" argument must be of type number. Received an instance of Object".into()),
        Some(Value::Arr(_)) => Err("The \"code\" argument must be of type number. Received an instance of Array".into()),
    }
}

/// A string as bun writes it in "Received type string (…)": as it is,
/// control characters and all, in single quotes; where it holds a single
/// quote, in double quotes with `"` written `\"`. One longer than 28 UTF-16
/// code units is cut to 25 and `...` added (half of a pair cut off is
/// written as U+FFFD, as a lone surrogate is).
fn inspect_string(s: &JsStr) -> String {
    let quote = if s.text.contains('\'') { '"' } else { '\'' };
    let units: Vec<u16> = s.text.encode_utf16().collect();
    let (shown, more) = if units.len() > 28 { (String::from_utf16_lossy(&units[..25]), "...") } else { (s.text.clone(), "") };
    let shown = if quote == '"' { shown.replace('"', "\\\"") } else { shown };
    format!("{quote}{shown}{more}{quote}")
}

/// Number(text) for a string: JavaScript's StringToNumber, as
/// JavaScriptCore computes it.
fn string_to_number(text: &str) -> f64 {
    let t = json::js_trim(text);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return radix_number(digits, radix);
        }
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(i) => (&unsigned[..i], Some(&unsigned[i + 1..])),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits_ok = (!whole.is_empty() || !fraction.is_empty()) && whole.bytes().all(|b| b.is_ascii_digit()) && fraction.bytes().all(|b| b.is_ascii_digit());
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())
    });
    if !digits_ok || !exponent_ok {
        return f64::NAN;
    }
    // Rust rounds a decimal to the nearest double, as JavaScriptCore does.
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// The digits after 0x, 0o or 0b as JavaScriptCore reads them: digit by
/// digit in doubles, and where that reaches 2^53, again from the last digit
/// on (its parseIntOverflow), which rounds as it goes.
fn radix_number(digits: &str, radix: u32) -> f64 {
    let r = f64::from(radix);
    let digit = |c: char| f64::from(c.to_digit(radix).unwrap_or(0));
    let mut number = 0.0;
    for c in digits.chars() {
        number = number * r + digit(c);
    }
    if number < 9_007_199_254_740_992.0 {
        return number;
    }
    let mut number = 0.0;
    let mut multiplier = 1.0;
    for c in digits.chars().rev() {
        if multiplier == f64::INFINITY {
            if c != '0' {
                return f64::INFINITY;
            }
        } else {
            number += digit(c) * multiplier;
        }
        multiplier *= r;
    }
    number
}

/// node's addNumericalSeparator.
fn separated(text: &str) -> String {
    let start = usize::from(text.starts_with('-'));
    let mut i = text.len();
    let mut rest = String::new();
    while i >= start + 4 {
        rest = format!("_{}{rest}", &text[i - 3..i]);
        i -= 3;
    }
    format!("{}{rest}", &text[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').filter(|w| !w.is_empty()).map(String::from).collect()
    }

    #[test]
    fn command_lines() {
        use Invocation::*;
        assert_eq!(parse(&[]), Ok(Bare));
        assert_eq!(parse(&words("logout")), Ok(Logout));
        assert_eq!(parse(&words("pair http://x")), Ok(Pair("http://x".into())));
        assert_eq!(parse(&words("list --daemon=http://y")), Ok(List(Some("http://y".into()))));
        assert_eq!(parse(&words("send hi -s a")), Ok(Send { text: "hi".into(), session: Some("a".into()) }));
        assert_eq!(parse(&words("send --session=a hi")), Ok(Send { text: "hi".into(), session: Some("a".into()) }));
        assert_eq!(parse(&words("eval ls --session b")), Ok(Eval { script: "ls".into(), session: Some("b".into()) }));
        assert_eq!(parse(&words("kill k")), Ok(Kill(Some("k".into()))));
        assert_eq!(parse(&words("tail")), Ok(Tail(None)));
        assert_eq!(parse(&words("attach s1")), Ok(Attach(Some("s1".into()))));
        let unknown = |text: &str| Ok(Usage(text.to_string()));
        let missing = Ok(Usage("Not enough non-option arguments: got 0, need at least 1".into()));
        for (line, answer) in [
            ("help", Ok(Help(None))),
            ("--help", Ok(Help(None))),
            ("help help", Ok(Help(None))),
            ("nope help", Ok(Help(None))),
            ("pair help", Ok(Help(Some("pair")))),
            ("send help", Ok(Help(Some("send")))),
            ("--help send", Ok(Help(Some("send")))),
            ("send hi -s a --help", Ok(Help(Some("send")))),
            ("send --version --help", Ok(Help(Some("send")))),
            ("upgrade --check --help", Ok(Help(Some("upgrade")))),
            ("kill a b help", Ok(Help(Some("kill")))),
            ("--version", Ok(Version)),
            ("pair a b --version", Ok(Version)),
            ("nope", unknown("Unknown argument: nope")),
            ("nope x", unknown("Unknown arguments: nope, x")),
            ("nope pair x logout", unknown("Unknown arguments: nope, x")),
            ("help nope", unknown("Unknown arguments: help, nope")),
            ("logout x", unknown("Unknown argument: x")),
            ("list x", unknown("Unknown argument: x")),
            ("list --daemon x y", unknown("Unknown argument: y")),
            ("pair a b b", unknown("Unknown arguments: b, b")),
            ("send hi pair", unknown("Unknown argument: pair")),
            ("kill a b", unknown("Unknown argument: b")),
            ("serve x", unknown("Unknown argument: x")),
            ("upgrade x", unknown("Unknown argument: x")),
            ("upgrade --check x", unknown("Unknown argument: x")),
            ("UPGRADE", unknown("Unknown argument: UPGRADE")),
            ("pair", missing.clone()),
            ("send", missing.clone()),
            ("send -s x", missing.clone()),
            ("eval --session=x", missing),
        ] {
            assert_eq!(parse(&words(line)), answer, "{line}");
        }
        assert_eq!(parse(&["nope".into(), String::new(), " ".into()]), unknown("Unknown arguments: nope, \"\", \" \""));
        for line in ["serve", "upgrade", "upgrade --check", "upgrade --to 1.2.3", "pair -x", "list --daemon", "list --daemon -x", "send a -s", "send a -s b -s c", "-s a send", "send a -sb", "send a --session", "kill --session a", "send a --x", "eval a -s help", "--nope", "nope --nope", "pair -- x", "logout --", "send hi -s --help", "list --daemon a --daemon b", "tail -s a"] {
            assert_eq!(parse(&words(line)), Err(HandBack), "{line}");
        }
        assert_eq!(parse(&["send".into(), String::new()]), Err(HandBack));
    }

    #[test]
    fn upgrade_lines() {
        let up = |line: &str| plain_upgrade(&words(line));
        let strings = |list: &[&str]| Some(list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(up("upgrade"), strings(&[]));
        assert_eq!(up("upgrade --check"), strings(&["--check"]));
        assert_eq!(up("upgrade --to 1.2.3 --check"), strings(&["--check", "--to", "1.2.3"]));
        assert_eq!(up("upgrade --to=next"), strings(&["--to", "next"]));
        for line in ["upgrade --bogus", "upgrade x", "upgrade --to", "upgrade --to -1", "upgrade --to=", "upgrade --to a --to b", "upgrade --check --check", "upgrade --help", "upgrade --version", "upgrade --to help", "UPGRADE", "-- upgrade", "upgrade --check=true", "upgrade --no-check", "upgrade -- x"] {
            assert_eq!(up(line), None, "{line}");
        }
        for line in ["upgrade", "upgrade --check", "upgrade --to 1.2.3 --check", "upgrade --to=next"] {
            assert_eq!(parse(&words(line)), Err(HandBack), "{line}");
        }
    }

    #[test]
    fn daemon_option_layout() {
        assert_eq!(daemon_option("http://127.0.0.1:7437").unwrap(), format!("  --daemon{}[string] [default: \"http://127.0.0.1:7437\"]", " ".repeat(27)));
        let fits = format!("http://{}", "a".repeat(41));
        assert_eq!(daemon_option(&fits).unwrap(), format!("  --daemon[string] [default: \"{fits}\"]"));
        let own_line = format!("http://{}", "a".repeat(42));
        assert_eq!(daemon_option(&own_line).unwrap(), format!("  --daemon\n         [string] [default: \"{own_line}\"]"));
        assert!(daemon_option(&format!("http://{}", "a".repeat(49))).is_some());
        assert!(daemon_option(&format!("http://{}", "a".repeat(50))).is_none());
        assert!(daemon_option("http://é").is_none());
        assert!(daemon_option("http://a\tb").is_none());
    }

    #[test]
    fn events_as_lines() {
        let event = |text: &str| format_event(json::parse(text).as_ref());
        assert_eq!(event(r#"{"kind":"message","role":"user","text":"hi"}"#).unwrap(), "[user] hi");
        assert_eq!(event(r#"{"kind":"message"}"#).unwrap(), "[undefined] undefined");
        assert_eq!(event(r#"{"kind":"delta","text":[1,null,[2,3]]}"#).unwrap(), "1,,2,3");
        assert_eq!(event(r#"{"kind":"delta","text":{"a":1}}"#).unwrap(), "[object Object]");
        assert_eq!(event(r#"{"kind":"tool","script":"ls","stdout":"a","stderr":"b","exitCode":0}"#).unwrap(), "$ ls\na\n[stderr] b\n(exit 0)");
        assert_eq!(event(r#"{"kind":"tool","stdout":0,"stderr":"","exitCode":null}"#).unwrap(), "$ undefined\n(exit null)");
        assert_eq!(event(r#"{"kind":"tool","stdout":[],"stderr":false}"#).unwrap(), "$ undefined\n(exit undefined)");
        assert_eq!(event(r#"{"kind":"state","isStreaming":1}"#).unwrap(), "(streaming…)");
        assert_eq!(event(r#"{"kind":"state","isStreaming":""}"#).unwrap(), "(idle)");
        assert_eq!(event(r#"{"kind":"clear","text":"x"}"#).unwrap(), "--- session cleared ---");
        for other in [r#"{"kind":"Clear"}"#, r#"{}"#, "5", r#""x""#, "[]", "true", r#"{"kind":["clear"]}"#] {
            assert_eq!(event(other).unwrap(), "undefined", "{other}");
        }
        assert_eq!(format_event(None), None);
        assert_eq!(event("null"), None);
        assert_eq!(event(r#"{"kind":"delta","text":{"toString":"x"}}"#), None);
        assert_eq!(event(r#"{"kind":"delta","text":[{"toString":1}]}"#), None);
        assert_eq!(event(r#"{"kind":"delta","text":{"valueOf":1}}"#).unwrap(), "[object Object]");
    }

    #[test]
    fn javascript_numbers() {
        assert_eq!(to_fixed_0(1.5), "2");
        assert_eq!(to_fixed_0(2.4999), "2");
        assert_eq!(to_fixed_0(-0.4), "-0");
        assert_eq!(to_fixed_0(-0.0), "0");
        assert_eq!(to_fixed_0(-1.5), "-2");
        assert_eq!(to_fixed_0(f64::NAN), "NaN");
        assert_eq!(to_fixed_0(1e21), "1e+21");
        assert_eq!(to_fixed_0(-1e300), "-1e+300");
        assert_eq!(separated("1e+300"), "1e+_300");
        assert_eq!(separated("1e+21"), "1e_+21");
        assert_eq!(separated("9007199254740992"), "9_007_199_254_740_992");
        assert_eq!(separated("1.2379400392853803e+27"), "1_.23_794_003_928_538_03e_+27");
        assert_eq!(separated("1.7976931348623157e+308"), "1._797_693_134_862_315_7e+_308");
        assert_eq!(separated("-1234"), "-1_234");
        assert_eq!(separated("123"), "123");
        if cfg!(unix) {
            assert_eq!(exit_status(Some(&Value::Num(300.0))), Ok(44));
            assert_eq!(exit_status(Some(&Value::Num(-255.0))), Ok(1));
        }
        assert_eq!(exit_status(Some(&Value::Num(1e21))), Err("The value of \"code\" is out of range. It must be >= -9007199254740991 && <= 9007199254740991. Received 1e_+21".into()));
        assert_eq!(exit_status(Some(&Value::Num(f64::INFINITY))), Err("The value of \"code\" is out of range. It must be an integer. Received Infinity".into()));
        assert_eq!(exit_status(Some(&Value::Num(0.1 + 0.2))), Err("The value of \"code\" is out of range. It must be an integer. Received 0.30000000000000004".into()));
        assert_eq!(exit_status(Some(&Value::Num("1459077941253781.25".parse().unwrap()))), Err("The value of \"code\" is out of range. It must be an integer. Received 1459077941253781.2".into()));
    }

    /// bun 1.4.0's messages for these, read off `process.exit(<string>)`.
    #[test]
    fn string_exit_codes_as_bun_takes_them() {
        let code = |text: &str| exit_status(Some(&Value::Str(JsStr::plain(text))));
        let not_a_number = |shown: &str| Err(format!("The \"code\" argument must be of type number. Received type string ({shown})"));
        let out_of_range = |shown: &str| Err(format!("The value of \"code\" is out of range. It must be >= -9007199254740991 && <= 9007199254740991. Received {shown}"));
        if cfg!(unix) {
            for (text, status) in [("3", 3), ("  ", 0), ("1e3", 232), ("0b11", 3), ("-0", 0), ("+5", 5), ("0o7", 7), (" -2 ", 254), ("1.0e0", 1), ("0x10", 16), ("1.", 1), (".5e1", 5), (" 0x10 ", 16), ("\u{a0}5", 5), ("0x1fffffffffffff", 255)] {
                assert_eq!(code(text), Ok(status), "{text:?}");
            }
        }
        let fourteen = "😀".repeat(14);
        let fifteen = "😀".repeat(15);
        let fourteen_shown = format!("'{fourteen}'");
        let fifteen_shown = format!("'{}\u{FFFD}...'", "😀".repeat(12));
        for (text, shown) in [
            ("", "''"),
            ("5px", "'5px'"),
            ("1_000", "'1_000'"),
            ("inf", "'inf'"),
            ("0x", "'0x'"),
            ("-0x5", "'-0x5'"),
            ("+0x5", "'+0x5'"),
            ("e5", "'e5'"),
            (".", "'.'"),
            ("é", "'é'"),
            ("\u{180e}5", "'\u{180e}5'"),
            ("5\u{180e}", "'5\u{180e}'"),
            ("a\tb", "'a\tb'"),
            ("new\nline", "'new\nline'"),
            ("\u{0}", "'\u{0}'"),
            ("\u{1b}[31m", "'\u{1b}[31m'"),
            ("back\\slash", "'back\\slash'"),
            ("a`b", "'a`b'"),
            ("say \"hi\"", "'say \"hi\"'"),
            ("\"\\", "'\"\\'"),
            ("it's", "\"it's\""),
            ("'", "\"'\""),
            ("\"'", "\"\\\"'\""),
            ("'\"`", "\"'\\\"`\""),
            ("\\'", "\"\\'\""),
            ("'\t\\x", "\"'\t\\x\""),
            ("abcdefghijklmnopqrstuvwxyz01", "'abcdefghijklmnopqrstuvwxyz01'"),
            ("abcdefghijklmnopqrstuvwxyz012", "'abcdefghijklmnopqrstuvwxy...'"),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaa'", "\"aaaaaaaaaaaaaaaaaaaaaaaaa...\""),
            ("aaaaaaaaaaaaaaaaaaaaaaaa\"aaaa'", "\"aaaaaaaaaaaaaaaaaaaaaaaa\\\"...\""),
            (&fourteen, &fourteen_shown),
            (&fifteen, &fifteen_shown),
        ] {
            assert_eq!(code(text), not_a_number(shown), "{text:?}");
        }
        let lone = json::parse("\"x\\udfffy\"").unwrap();
        assert_eq!(exit_status(Some(&lone)), not_a_number("'x\u{FFFD}y'"));
        let two_to_53 = format!("0b1{}", "0".repeat(53));
        for (text, shown) in [
            ("0x20000000000000", "9_007_199_254_740_992"),
            (&two_to_53, "9_007_199_254_740_992"),
            ("0x20000000000001", "9_007_199_254_740_992"),
            ("0x20000000000003", "9_007_199_254_740_996"),
            ("0xfffffffffffffffff", "295_147_905_179_352_830_000"),
            ("0o777777777777777777777777777777", "1_.23_794_003_928_538_03e_+27"),
            ("18446744073709551617", "18_446_744_073_709_552_000"),
            ("1e21", "1e_+21"),
        ] {
            assert_eq!(code(text), out_of_range(shown), "{text:?}");
        }
        let integer = |shown: &str| Err(format!("The value of \"code\" is out of range. It must be an integer. Received {shown}"));
        for (text, shown) in [("1.5", "1.5"), ("Infinity", "Infinity"), ("1e1000", "Infinity"), ("-1e1000", "-Infinity"), ("0.30000000000000004", "0.30000000000000004"), ("1.0000000000000002", "1.0000000000000002")] {
            assert_eq!(code(text), integer(shown), "{text:?}");
        }
        assert_eq!(code(&format!("0x{}", "f".repeat(300))), integer("Infinity"));
    }

    /// The words ts/cli.ts's than() and daemonLine() use.
    #[test]
    fn versions_in_list() {
        let v = |s: &str| Value::Str(JsStr::plain(s));
        assert_eq!(than("1.3.0", Some("1.4.0")), ", older than this comfy-ai (1.4.0)");
        assert_eq!(than("1.5.0-rc.1", Some("1.4.0")), ", newer than this comfy-ai (1.4.0)");
        assert_eq!(than("1.4.0+b", Some("1.4.0")), "");
        assert_eq!(than("1.4.0", None), "");
        assert_eq!(daemon_line(Some(&v("1.4.0")), Some("1.4.0")), "daemon: comfy-ai 1.4.0\n");
        assert_eq!(daemon_line(Some(&v("1.3.0")), Some("1.4.0")), "daemon: comfy-ai 1.3.0, older than this comfy-ai (1.4.0): restart `comfy-ai serve` to run 1.4.0\n");
        assert_eq!(daemon_line(Some(&v("2.0.0")), Some("1.4.0")), "daemon: comfy-ai 2.0.0, newer than this comfy-ai (1.4.0): update this one with `comfy-ai upgrade`\n");
        assert_eq!(daemon_line(Some(&v("2.0.0")), None), "daemon: comfy-ai 2.0.0\n");
        for odd in [None, Some(v("v1.4.0")), Some(Value::Num(1.0)), Some(Value::Null)] {
            assert_eq!(daemon_line(odd.as_ref(), Some("1.4.0")), "daemon: a comfy-ai older than 1.4.0, which does not say its version: restart `comfy-ai serve` to run 1.4.0\n");
        }
        assert_eq!(daemon_line(None, None), "daemon: a comfy-ai that does not say its version\n");
    }

    #[test]
    fn uuids_are_version_4() {
        let id = random_uuid().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!("89ab".contains(&id[19..20]));
    }
}
