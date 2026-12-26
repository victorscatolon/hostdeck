//! The script process on its own, for the tests of this crate.
fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(portopus_script::ARGUMENT) {
        return portopus_script::child_main();
    }
    std::process::ExitCode::from(2)
}
