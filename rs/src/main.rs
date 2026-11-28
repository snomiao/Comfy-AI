//! comfy-ai — Rust entry point.
//!
//! Installed from npm, this binary is the command users run. A command runs
//! here once it has been ported and a parity test shows it behaves like the
//! TypeScript; until then it is handed back to the JavaScript the package
//! still ships, so nothing changes for users.

mod bun;
mod cli;
mod js_fallback;
mod json;
mod net;
mod state;
mod url;

use std::io::Write;

/// The package's JavaScript entry, relative to the package root.
const JS_ENTRY: &str = "dist/cli.js";

/// `COMFY_AI_NO_NATIVE=1` hands every command back to the JavaScript: the way
/// out for a user if a ported command misbehaves.
fn native() -> bool {
    std::env::var_os("COMFY_AI_NO_NATIVE").is_none()
}

fn main() {
    // Arguments that are not valid UTF-8 are for the JavaScript to deal with.
    let args: Option<Vec<String>> = std::env::args_os().skip(1).map(|arg| arg.into_string().ok()).collect();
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
            std::process::exit(outcome.code);
        }
    }
    js_fallback::run(JS_ENTRY)
}
