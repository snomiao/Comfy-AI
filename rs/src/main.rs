//! comfy-ai — Rust entry point.
//!
//! Installed from npm, this binary is the command users run. A command runs
//! here once it has been ported and a parity test shows it behaves like the
//! TypeScript; until then it is handed back to the JavaScript the package
//! still ships, so nothing changes for users.

mod bun;
mod cli;
mod help;
mod js_fallback;
mod json;
mod net;
mod state;
// `poll` and `TEMPLATE` go unused: the daemon (`serve`) is the JavaScript's.
#[allow(dead_code)]
mod update_check;
mod url;
mod version;
mod versions;

use std::io::Write;

/// The package's JavaScript entry, relative to the package root.
const JS_ENTRY: &str = "dist/cli.js";

/// `COMFY_AI_NO_NATIVE=1` hands every command back to the JavaScript: the way
/// out for a user if a ported command misbehaves.
fn native() -> bool {
    std::env::var_os("COMFY_AI_NO_NATIVE").is_none()
}

fn main() {
    // At most once a day the registry is asked, in the background, for the
    // latest version; a notice comes after the command's output, on stderr
    // and only on a terminal (README, "Updates").
    let config = update_check::Config {
        tool: "comfy-ai",
        package: "comfy-ai",
        current: env!("CARGO_PKG_VERSION"),
        root: js_fallback::package_root(),
        level: update_check::Level::Notify,
        interval: update_check::DAY,
    };
    // Arguments that are not valid UTF-8 are for the JavaScript to deal with.
    let args: Option<Vec<String>> = std::env::args_os().skip(1).map(|arg| arg.into_string().ok()).collect();
    // `upgrade` (after a leading `--`, as bun reads it) checks for itself, and
    // starts no background check beside its install; handed back, neither
    // does dist/cli.js. It needs node or bun, not the package's JavaScript,
    // so it works on a machine with node and no bun too.
    let upgrading = args.as_deref().is_some_and(update_check::is_upgrade);
    // Only a plain upgrade line goes to it, with the arguments cmdUpgrade
    // would give it. yargs's help, version and usage errors for any other
    // (`upgrade --help`, `upgrade x`, `UPGRADE`) are answered below, as
    // dist/cli.js answers them, and other spellings (`upgrade --check=true`,
    // `-- upgrade`) go to dist/cli.js.
    if let Some(rest) = args.as_deref().and_then(cli::plain_upgrade).filter(|_| native()) {
        std::process::exit(update_check::upgrade(&config, &rest));
    }
    let updates = (!upgrading).then(|| update_check::start(&config));
    if let Some(args) = args.filter(|_| native()) {
        // Everything the binary answers itself is in cli.rs: the command
        // lines it takes (`cli::parse`) and the situations it implements.
        // The rest falls through, before anything has been printed, written
        // or sent, and the JavaScript answers. `js_fallback::attempt` is the
        // guard for that: a command works out its whole answer first and
        // returns it, or returns `Err(js_fallback::HandBack)`; and should it
        // panic before it has sent anything, the invocation is handed back
        // just the same.
        if let Some(outcome) = js_fallback::attempt(|| cli::parse(&args).and_then(cli::run)) {
            // A reader that has gone away (`| head`) is not an error.
            let _ = std::io::stdout().write_all(&outcome.stdout);
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().write_all(&outcome.stderr);
            if let Some(updates) = updates {
                updates.finish();
            }
            std::process::exit(outcome.code);
        }
    }
    // Handed back, the notice (if any) is printed by dist/cli.js's onStart.
    js_fallback::run(JS_ENTRY)
}
