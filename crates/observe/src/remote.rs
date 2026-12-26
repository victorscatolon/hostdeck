//! Fixed, read-only commands on a host.
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result};
use std::time::Duration;
use tokio::io::AsyncReadExt;

const TIMEOUT: Duration = Duration::from_secs(25);
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

pub struct Output {
    /// `None` when the server does not say.
    pub code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
}

/// Dropping it, or running out of time, closes the channel and ends the command.
pub async fn run(channels: &dyn SshChannels, command: &str) -> Result<Output> {
    let work = async {
        let mut process = channels.exec(command).await?;
        // No command here reads its input.
        drop(process.stdin);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut stdout = (&mut process.stdout).take(MAX_OUTPUT);
        let mut stderr = (&mut process.stderr).take(64 * 1024);
        tokio::try_join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err))?;
        let full = out.len() as u64 == MAX_OUTPUT;
        drop(process.stdout);
        drop(process.stderr);
        let code = if full {
            None
        } else {
            process.exit.await.ok().flatten()
        };
        Ok(Output {
            code,
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).trim().to_owned(),
        })
    };
    tokio::time::timeout(TIMEOUT, work)
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, "the host took too long to answer"))?
}

/// Text as a single word of a POSIX shell.
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::DirectChannels;

    #[tokio::test]
    async fn returns_output_and_code() {
        let channels = DirectChannels::with_commands([("ok", 0, "fine\n"), ("no", 3, "denied\n")]);
        let ok = run(&channels, "ok 1").await.unwrap();
        assert_eq!((ok.code, ok.stdout.as_str()), (Some(0), "fine\n"));
        let no = run(&channels, "no").await.unwrap();
        assert_eq!((no.code, no.stderr.as_str()), (Some(3), "denied"));
    }

    #[test]
    fn quoting_leaves_no_way_out() {
        assert_eq!(quote("a'; rm -rf / #"), r"'a'\''; rm -rf / #'");
    }
}
