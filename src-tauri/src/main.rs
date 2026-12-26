#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::process::ExitCode;

fn main() -> ExitCode {
    // This program is also the process where the scripts of the API client run, and the one the AI
    // agents talk to.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == portopus_script::ARGUMENT => return portopus_script::child_main(),
        Some(a) if a == portopus_mcp::ARGUMENT => {
            return portopus_app::mcp_bridge(args.next().map(Into::into));
        }
        _ => {}
    }
    portopus_app::run();
    ExitCode::SUCCESS
}
