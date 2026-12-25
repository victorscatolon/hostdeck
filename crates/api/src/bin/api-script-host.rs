//! Stands for the app's executable, which is what runs the scripts, in the tests of this crate.
fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(hostdeck_script::ARGUMENT) {
        return hostdeck_script::child_main();
    }
    std::process::ExitCode::from(2)
}
