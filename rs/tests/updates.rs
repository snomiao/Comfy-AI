//! The update check (updates.mjs and src/update_check.rs, README "Updates")
//! against a registry on 127.0.0.1: through the binary, and through
//! dist/cli.js where it has been built (`bun run build:cli`) and bun is on
//! PATH. The binary starts updates.mjs with node or bun from PATH; with
//! neither, there is nothing to start it with and these tests pass.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_comfy-ai");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// The version in package.json, which dist/cli.js reports.
fn package_version() -> String {
    let text = std::fs::read_to_string(repo().join("package.json")).unwrap();
    let at = text.find("\"version\"").unwrap();
    text[at..].split('"').nth(3).unwrap().to_string()
}

/// A registry answering `/comfy-ai/latest` with 9.9.9 and `/comfy-ai/<v>`
/// with v; it keeps the request line of each request.
struct Registry {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Registry {
    fn start() -> Registry {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(head.lines().next().unwrap_or("").trim_end_matches(" HTTP/1.1").to_string());
                let (status, body) = match path.strip_prefix("/comfy-ai/") {
                    Some("latest") => ("200 OK", r#"{"version":"9.9.9"}"#.to_string()),
                    Some(v) if !v.is_empty() && !v.contains('/') => ("200 OK", format!(r#"{{"version":"{v}"}}"#)),
                    _ => ("404 Not Found", "{}".to_string()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Registry { base, seen }
    }

    fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// A program on PATH, as the binary looks for node and bun.
fn find(name: &str) -> Option<PathBuf> {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(format!("{name}{ext}"))).find(|p| p.is_file())
}

fn runtime_on_path() -> bool {
    let found = find("node").or_else(|| find("bun")).is_some();
    if !found {
        eprintln!("no node or bun on PATH: nothing to start updates.mjs with");
    }
    found
}

/// bun and dist/cli.js, for the JavaScript's side.
fn bun_and_dist() -> Option<PathBuf> {
    let bun = find("bun");
    if bun.is_none() || !repo().join("dist").join("cli.js").is_file() {
        eprintln!("no bun on PATH, or no dist/cli.js (bun run build:cli): the JavaScript's side is not tested here");
        return None;
    }
    bun
}

struct Home {
    dir: PathBuf,
}

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("comfy-ai-updates-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The real path, as the check and pwd report it (macOS's /var is
        // /private/var); on Windows that would be a \\?\ path, which is not.
        let dir = if cfg!(unix) { std::fs::canonicalize(&dir).unwrap() } else { dir };
        Home { dir }
    }

    /// The records in the cache directory, one per copy (`update-check-<id>.txt`).
    fn records(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.dir.join("cache").join("comfy-ai")) else { return Vec::new() };
        let mut found: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("update-check")))
            .collect();
        found.sort();
        found
    }

    /// The record of the one copy a test checks, if there is one.
    fn state(&self) -> String {
        self.records().iter().map(|path| std::fs::read_to_string(path).unwrap_or_default()).collect()
    }

    /// comfy-ai as `bun add -g comfy-ai` lays it out.
    fn global_install(&self) -> PathBuf {
        let root = self.dir.join(".bun").join("install").join("global").join("node_modules").join("comfy-ai");
        std::fs::create_dir_all(root.join("dist")).unwrap();
        for file in ["package.json", "updates.mjs"] {
            std::fs::copy(repo().join(file), root.join(file)).unwrap();
        }
        if repo().join("dist").join("cli.js").is_file() {
            std::fs::copy(repo().join("dist").join("cli.js"), root.join("dist").join("cli.js")).unwrap();
        }
        root
    }

    /// A user's shell: no CI, no test runner, no update switches; this home,
    /// cache and comfy-ai config.
    fn command(&self, program: &Path, registry: &Registry) -> Command {
        let mut cmd = Command::new(program);
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy().to_string();
            let drop = ["CI", "CONTINUOUS_INTEGRATION", "GITHUB_ACTIONS", "GITLAB_CI", "BUILDKITE", "TF_BUILD", "JENKINS_URL", "NODE_ENV", "NO_UPDATE_NOTIFIER", "SUDO_USER", "BUN_OPTIONS", "NODE_OPTIONS", "BUN_ENV"];
            if drop.contains(&key.as_str()) || key.starts_with("COMFY_AI_") || key.eq_ignore_ascii_case("npm_config_registry") {
                cmd.env_remove(&key);
            }
        }
        cmd.current_dir(&self.dir)
            .env("HOME", &self.dir)
            .env("USERPROFILE", &self.dir)
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("LOCALAPPDATA", self.dir.join("cache"))
            .env("COMFY_AI_CONFIG_DIR", self.dir.join("config"))
            .env("npm_config_registry", &registry.base);
        cmd
    }

    fn binary(&self, registry: &Registry, root: &Path) -> Command {
        let mut cmd = self.command(Path::new(BIN), registry);
        cmd.env("COMFY_AI_PACKAGE_ROOT", root);
        cmd
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text(output: &Output) -> (String, String) {
    (String::from_utf8_lossy(&output.stdout).to_string(), String::from_utf8_lossy(&output.stderr).to_string())
}

fn until(what: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    what()
}

#[test]
fn upgrade_check_says_that_9_9_9_is_available() {
    if !runtime_on_path() {
        return;
    }
    let home = Home::new("check");
    let registry = Registry::start();
    let output = home.binary(&registry, &repo()).args(["upgrade", "--check"]).output().unwrap();
    let (out, err) = text(&output);
    assert_eq!(err, "");
    assert_eq!(out, format!("comfy-ai 9.9.9 is available (this is {VERSION}).\nUpdate it where it was installed (a checkout).\n"));
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{VERSION}")]);
}

/// `upgrade --help` is yargs's help, and `upgrade --bogus` its usage error,
/// as dist/cli.js prints them (the binary answers the first itself and
/// hands the second to dist/cli.js); neither reaches updates.mjs.
#[test]
fn upgrade_help_prints_the_usage_and_asks_and_installs_nothing() {
    if !runtime_on_path() {
        return;
    }
    let home = Home::new("help");
    let registry = Registry::start();
    let root = home.global_install();
    if let Some(bun) = bun_and_dist() {
        let output = home.binary(&registry, &root).env("COMFY_AI_UPDATES", "off").args(["upgrade", "--help"]).output().unwrap();
        let js = home.command(&bun, &registry).env("COMFY_AI_UPDATES", "off").arg(root.join("dist").join("cli.js")).args(["upgrade", "--help"]).output().unwrap();
        assert_eq!(text(&output), text(&js));
        assert!(text(&output).0.starts_with("comfy-ai upgrade\n\nUpdate comfy-ai to the latest version\n"), "{}", text(&output).0);
        assert_eq!(output.status.code(), Some(0));
    }
    if let Some(bun) = bun_and_dist() {
        let output = home.binary(&registry, &root).env("COMFY_AI_UPDATES", "off").args(["upgrade", "--bogus"]).output().unwrap();
        let js = home.command(&bun, &registry).env("COMFY_AI_UPDATES", "off").arg(root.join("dist").join("cli.js")).args(["upgrade", "--bogus"]).output().unwrap();
        assert_eq!(text(&output), (String::new(), "Unknown argument: bogus\n".to_string()));
        assert_eq!(text(&output), text(&js));
        assert_eq!(output.status.code(), Some(1));
    }
    assert_eq!(registry.requests(), Vec::<String>::new());
    assert!(!home.state().contains("installed="), "{}", home.state());
}

#[test]
fn a_global_install_is_checked_in_the_background_and_told_how_to_update() {
    if !runtime_on_path() {
        return;
    }
    let home = Home::new("background");
    let registry = Registry::start();
    let root = home.global_install();
    // `comfy-ai` alone: the binary answers it on every system.
    let output = home.binary(&registry, &root).output().unwrap();
    let (out, err) = text(&output);
    assert_eq!((out.as_str(), err.as_str()), ("", "Specify a command\n"), "not a terminal: no notice, and nothing else");
    assert_eq!(output.status.code(), Some(1));
    assert!(until(|| home.state().contains("checked=")), "no check recorded: {}", home.state());
    let state = home.state();
    assert!(state.contains("latest=9.9.9\n"), "{state}");
    assert!(state.contains("command=bun add -g comfy-ai@latest\n"), "{state}");
    assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{VERSION}")]);

    let output = home.binary(&registry, &root).args(["upgrade", "--check"]).output().unwrap();
    assert_eq!(text(&output).0, format!("comfy-ai 9.9.9 is available (this is {VERSION}).\nUpdate: bun add -g comfy-ai@latest\n"));
}

#[test]
fn with_ci_set_or_under_sudo_nothing_is_asked_written_or_printed() {
    if !runtime_on_path() {
        return;
    }
    for (name, (key, value)) in [("ci", ("CI", "true")), ("sudo", ("SUDO_USER", "someone"))] {
        let home = Home::new(name);
        let registry = Registry::start();
        let root = home.global_install();
        let output = home.binary(&registry, &root).env(key, value).output().unwrap();
        assert_eq!(text(&output), (String::new(), "Specify a command\n".to_string()), "{key}");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(home.records(), Vec::<PathBuf>::new(), "{key}");
        assert_eq!(registry.requests(), Vec::<String>::new(), "{key}");
    }
}

#[test]
fn upgrade_starts_no_background_check_beside_it() {
    if !runtime_on_path() {
        return;
    }
    // A global install whose check is due: `upgrade` asks for itself, once.
    // After `--` it is dist/cli.js's (yargs's) to read, which names the
    // version in package.json.
    let js = bun_and_dist().is_some();
    for (name, args, version) in [("own-check", &["upgrade", "--check"][..], VERSION.to_string()), ("own-check-after-dashes", &["--", "upgrade", "--check"], package_version())] {
        if args[0] == "--" && !js {
            continue;
        }
        let home = Home::new(name);
        let registry = Registry::start();
        let root = home.global_install();
        let output = home.binary(&registry, &root).args(args).output().unwrap();
        assert_eq!(text(&output).0, format!("comfy-ai 9.9.9 is available (this is {version}).\nUpdate: bun add -g comfy-ai@latest\n"), "{args:?}");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{version}")], "{args:?}");
    }
}

#[test]
fn dist_cli_js_upgrade_check_says_that_9_9_9_is_available() {
    let Some(bun) = bun_and_dist() else { return };
    let home = Home::new("js-check");
    let registry = Registry::start();
    let output = home.command(&bun, &registry).arg(repo().join("dist").join("cli.js")).args(["upgrade", "--check"]).output().unwrap();
    let (out, err) = text(&output);
    assert_eq!(err, "");
    let version = package_version();
    assert_eq!(out, format!("comfy-ai 9.9.9 is available (this is {version}).\nUpdate it where it was installed (a checkout).\n"));
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{version}")]);
}

#[test]
fn dist_cli_js_of_a_global_install_checks_in_the_background() {
    let Some(bun) = bun_and_dist() else { return };
    let home = Home::new("js-background");
    let registry = Registry::start();
    let root = home.global_install();
    let output = home.command(&bun, &registry).arg(root.join("dist").join("cli.js")).arg("logout").output().unwrap();
    assert_eq!(text(&output), ("cleared local pairing state.\n".to_string(), String::new()));
    assert!(until(|| home.state().contains("checked=")), "no check recorded: {}", home.state());
    let state = home.state();
    assert!(state.contains("latest=9.9.9\n"), "{state}");
    assert!(state.contains("command=bun add -g comfy-ai@latest\n"), "{state}");
    let version = package_version();
    assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{version}")]);
}

#[test]
fn dist_cli_js_upgrade_help_is_yargs_help_and_installs_nothing() {
    let Some(bun) = bun_and_dist() else { return };
    let home = Home::new("js-help");
    let registry = Registry::start();
    let root = home.global_install();
    let output = home.command(&bun, &registry).env("COMFY_AI_UPDATES", "off").arg(root.join("dist").join("cli.js")).args(["upgrade", "--help"]).output().unwrap();
    let (out, err) = text(&output);
    assert!(out.starts_with("comfy-ai upgrade\n"), "{out}");
    assert!(out.contains("--check") && out.contains("--to"), "{out}");
    assert_eq!(err, "");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(registry.requests(), Vec::<String>::new());
    assert!(!home.state().contains("installed="), "{}", home.state());
}

#[test]
fn dist_cli_js_in_ci_or_under_sudo_asks_nothing() {
    let Some(bun) = bun_and_dist() else { return };
    for (name, (key, value)) in [("js-ci", ("CI", "true")), ("js-sudo", ("SUDO_USER", "someone"))] {
        let home = Home::new(name);
        let registry = Registry::start();
        let root = home.global_install();
        let output = home.command(&bun, &registry).env(key, value).arg(root.join("dist").join("cli.js")).arg("logout").output().unwrap();
        assert_eq!(text(&output), ("cleared local pairing state.\n".to_string(), String::new()), "{key}");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(home.records(), Vec::<PathBuf>::new(), "{key}");
        assert_eq!(registry.requests(), Vec::<String>::new(), "{key}");
    }
}

#[test]
fn dist_cli_js_upgrade_starts_no_background_check_beside_it() {
    let Some(bun) = bun_and_dist() else { return };
    let home = Home::new("js-own-check");
    let registry = Registry::start();
    let root = home.global_install();
    let output = home.command(&bun, &registry).arg(root.join("dist").join("cli.js")).args(["upgrade", "--check"]).output().unwrap();
    let version = package_version();
    assert_eq!(text(&output).0, format!("comfy-ai 9.9.9 is available (this is {version}).\nUpdate: bun add -g comfy-ai@latest\n"));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(registry.requests(), ["GET /comfy-ai/latest".to_string(), format!("GET /comfy-ai/{version}")]);
}

/// Runs in a directory whose .env names a registry, a proxy and a cache of its
/// own; that registry is never asked, and that cache never written.
fn in_a_project_with_an_env_file(name: &str, run: impl Fn(&Home, &Registry, &Path, &dyn Fn(Command) -> Output)) {
    let home = Home::new(name);
    let (registry, projects) = (Registry::start(), Registry::start());
    let root = home.global_install();
    let project = home.dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let cache = project.join("cache");
    std::fs::write(
        project.join(".env"),
        format!("npm_config_registry={0}\nHTTP_PROXY={0}\nBUN_INSTALL={1}\nXDG_CACHE_HOME={1}\nLOCALAPPDATA={1}\n", projects.base, cache.display()),
    )
    .unwrap();
    run(&home, &registry, &root, &|mut cmd: Command| {
        for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy", "BUN_INSTALL", "UPDATES_ENV"] {
            cmd.env_remove(name);
        }
        cmd.current_dir(&project).output().unwrap()
    });
    assert_eq!(projects.requests(), Vec::<String>::new());
    assert!(!cache.exists());
}

/// The binary's own environment is the user's, on every system.
#[test]
fn a_project_s_env_file_does_not_steer_the_binary_s_updates() {
    if !runtime_on_path() {
        return;
    }
    in_a_project_with_an_env_file("project-env", |home, registry, root, run| {
        let mut upgrade = home.binary(registry, root);
        upgrade.args(["upgrade", "--check"]);
        assert_eq!(text(&run(upgrade)), (format!("comfy-ai 9.9.9 is available (this is {VERSION}).\nUpdate: bun add -g comfy-ai@latest\n"), String::new()));
        assert_eq!(registry.requests()[0], "GET /comfy-ai/latest");
    });
}

/// bun loads the file into dist/cli.js's: on Linux the user's own variables
/// are told from it, and elsewhere nothing is asked. ts/updates.test.ts holds
/// `serve` to the same.
#[test]
fn a_project_s_env_file_does_not_steer_dist_cli_js_s_updates() {
    let Some(bun) = bun_and_dist() else { return };
    in_a_project_with_an_env_file("js-project-env", |home, registry, root, run| {
        let cli = root.join("dist").join("cli.js");
        let mut logout = home.command(&bun, registry);
        logout.arg(&cli).arg("logout");
        assert_eq!(text(&run(logout)), ("cleared local pairing state.\n".to_string(), String::new()));
        let mut upgrade = home.command(&bun, registry);
        upgrade.arg(&cli).args(["upgrade", "--check"]);
        if cfg!(target_os = "linux") {
            assert!(until(|| home.state().contains("checked=")), "no check recorded: {}", home.state());
            assert_eq!(registry.requests()[0], "GET /comfy-ai/latest");
            let output = run(upgrade);
            assert_eq!(text(&output), (format!("comfy-ai 9.9.9 is available (this is {}).\nUpdate: bun add -g comfy-ai@latest\n", package_version()), String::new()));
        } else {
            std::thread::sleep(Duration::from_secs(1));
            let output = run(upgrade);
            let (out, err) = text(&output);
            assert_eq!((out.as_str(), output.status.code()), ("", Some(1)), "{err}");
            assert!(err.contains("./.env sets "), "{err}");
            assert_eq!(home.records(), Vec::<PathBuf>::new());
            assert_eq!(registry.requests(), Vec::<String>::new());
        }
    });
}
