#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::process::ExitCode;

fn main() -> ExitCode {
    // This program is also the process where the scripts of the API client run.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == portopus_script::ARGUMENT)
    {
        return portopus_script::child_main();
    }
    portopus_app::run();
    ExitCode::SUCCESS
}
