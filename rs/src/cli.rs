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

#[derive(Debug, PartialEq)]
pub enum Invocation {
    /// `comfy-ai` alone: demandCommand's message.
    Bare,
    Logout,
    Pair(String),
    List(Option<String>),
    Send { text: String, session: Option<String> },
    Eval { script: String, session: Option<String> },
    Kill(Option<String>),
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

/// yargs reads `help` anywhere as a request for help, a word that starts
/// with a dash as an option, and has rules of its own for the empty word:
/// none of that is imitated.
fn plain(word: &str) -> bool {
    !word.is_empty() && !word.starts_with('-') && word != "help"
}

/// The command lines this port takes: the commands' own words, in the
/// spellings below and no other.
pub fn parse(args: &[String]) -> Result<Invocation, HandBack> {
    let Some((command, rest)) = args.split_first() else { return Ok(Invocation::Bare) };
    if !rest.iter().all(|word| plain(word) || word.starts_with("-s") || word.starts_with("--session") || word.starts_with("--daemon")) {
        return Err(HandBack);
    }
    match (command.as_str(), rest) {
        ("logout", []) => Ok(Invocation::Logout),
        ("pair", [url]) if plain(url) => Ok(Invocation::Pair(url.clone())),
        ("list", []) => Ok(Invocation::List(None)),
        ("list", [flag, value]) if flag == "--daemon" && plain(value) => Ok(Invocation::List(Some(value.clone()))),
        ("list", [flag]) => match flag.strip_prefix("--daemon=") {
            Some(value) if plain(value) => Ok(Invocation::List(Some(value.to_string()))),
            _ => Err(HandBack),
        },
        ("send", _) => with_session(rest).map(|(text, session)| Invocation::Send { text, session }),
        ("eval", _) => with_session(rest).map(|(script, session)| Invocation::Eval { script, session }),
        ("kill", []) => Ok(Invocation::Kill(None)),
        ("kill", [session]) if plain(session) => Ok(Invocation::Kill(Some(session.clone()))),
        _ => Err(HandBack),
    }
}

/// `<positional> [-s|--session <id>]`, the option before or after.
fn with_session(rest: &[String]) -> Result<(String, Option<String>), HandBack> {
    let mut positional = None;
    let mut session = None;
    let mut i = 0;
    while i < rest.len() {
        let word = rest[i].as_str();
        let value = if word == "-s" || word == "--session" {
            i += 1;
            rest.get(i).map(String::as_str)
        } else if let Some(value) = word.strip_prefix("--session=") {
            Some(value)
        } else if plain(word) && positional.is_none() {
            positional = Some(word.to_string());
            i += 1;
            continue;
        } else {
            return Err(HandBack);
        };
        match value {
            Some(value) if plain(value) && session.is_none() => session = Some(value.to_string()),
            _ => return Err(HandBack),
        }
        i += 1;
    }
    Ok((positional.ok_or(HandBack)?, session))
}

/// Answers one invocation, or hands it back.
pub fn run(invocation: Invocation) -> Result<Outcome, HandBack> {
    bun::startup()?;
    match invocation {
        Invocation::Bare => {
            let red = bun::red_errors()?;
            Ok(Outcome { stdout: Vec::new(), stderr: bun::error_line(red, "Specify a command").into_bytes(), code: 1 })
        }
        Invocation::Logout => logout(),
        Invocation::Pair(url) => pair(&url),
        Invocation::List(daemon) => list(daemon.as_deref()),
        Invocation::Send { text, session } => send(&text, session.as_deref()),
        Invocation::Eval { script, session } => eval(&script, session.as_deref()),
        Invocation::Kill(session) => kill(session.as_deref()),
    }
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
    let (Some(text), Some(name)) = (json::pretty(&Value::Obj(fields), 0), name) else {
        return Ok(stopped(&format!("the daemon paired this session with a value nested deeper than {} levels", json::MAX_NEST)));
    };
    if write_state(&path, &format!("{text}\n")).is_err() {
        return Ok(stopped(&format!("the session was paired, but {} could not be written", path.display())));
    }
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
                        None => stopped(&format!("the daemon answered the eval with an error message nested deeper than {} levels", json::MAX_NEST)),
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
        assert_eq!(parse(&[]), Ok(Invocation::Bare));
        assert_eq!(parse(&words("logout")), Ok(Invocation::Logout));
        assert_eq!(parse(&words("pair http://x")), Ok(Invocation::Pair("http://x".into())));
        assert_eq!(parse(&words("list --daemon=http://y")), Ok(Invocation::List(Some("http://y".into()))));
        assert_eq!(parse(&words("send hi -s a")), Ok(Invocation::Send { text: "hi".into(), session: Some("a".into()) }));
        assert_eq!(parse(&words("send --session=a hi")), Ok(Invocation::Send { text: "hi".into(), session: Some("a".into()) }));
        assert_eq!(parse(&words("eval ls --session b")), Ok(Invocation::Eval { script: "ls".into(), session: Some("b".into()) }));
        assert_eq!(parse(&words("kill k")), Ok(Invocation::Kill(Some("k".into()))));
        for line in ["logout x", "pair", "pair a b", "pair help", "pair -x", "list --daemon", "list --daemon -x", "list x", "send", "send a b", "send a -s", "send a -s b -s c", "send -s a", "send a -sb", "send a --session", "kill a b", "kill --session a", "tail", "attach", "serve", "help", "--help", "--version", "send help", "send a --x", "eval a -s help"] {
            assert_eq!(parse(&words(line)), Err(HandBack), "{line}");
        }
        assert_eq!(parse(&["send".into(), String::new()]), Err(HandBack));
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
