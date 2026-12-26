#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::process::ExitCode;

fn main() -> ExitCode {
    // This program is also the process where the scripts of the API client run, and the one the AI
    // agents talk to.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == hostdeck_script::ARGUMENT => return hostdeck_script::child_main(),
        Some(a) if a == hostdeck_mcp::ARGUMENT => {
            return hostdeck_app::mcp_bridge(args.next().map(Into::into));
        }
        _ => {}
    }
    hostdeck_app::run();
    ExitCode::SUCCESS
}
