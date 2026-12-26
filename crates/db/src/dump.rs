//! Dump and restore with the database's own tools, on the server (SSH) or local, and through
//! `VACUUM INTO` in SQLite.
use crate::driver::{Conn, Interrupt, exec, scalar, sqlite};
use crate::export::{PendingFile, Progress};
use portopus_core::db::{DbTarget, JobProgress};
use portopus_core::model::{DbDriver, TlsMode};
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result, Secret, new_id};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const CHUNK: usize = 128 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;
/// Only the preparation has a deadline; the work itself takes as long as it takes.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Runs the tools on the server, over SSH, with the database address as seen from there.
#[derive(Clone)]
pub struct RemoteTools {
    pub ssh: Arc<dyn SshChannels>,
    pub address: String,
    pub port: u16,
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Dump,
    Restore,
}

struct Process {
    stdin: Box<dyn AsyncWrite + Unpin + Send>,
    stdout: Box<dyn AsyncRead + Unpin + Send>,
    stderr: Box<dyn AsyncRead + Unpin + Send>,
    exit: oneshot::Receiver<Option<u32>>,
    /// Ends the local process when dropped.
    kill: Option<tokio_util::sync::DropGuard>,
}

/// End of a process whose transfer failed: if it ended by itself, what matters is what it said; if
/// it is still alive, nothing else will come and it is terminated.
async fn exit_or_kill(
    exit: &mut oneshot::Receiver<Option<u32>>,
    kill: &mut Option<tokio_util::sync::DropGuard>,
    grace: Duration,
) -> Option<Option<u32>> {
    let ended = timeout(grace, &mut *exit)
        .await
        .ok()
        .map(|e| e.unwrap_or(None));
    if ended.is_none() && kill.take().is_some() {
        // The input can only close after it is dead: the client would run the half-received
        // statement.
        let _ = timeout(Duration::from_secs(10), exit).await;
    }
    ended
}

/// The other databases have tools of their own, with formats of their own.
fn supported(driver: DbDriver) -> Result<()> {
    if matches!(
        driver,
        DbDriver::Mysql | DbDriver::Postgres | DbDriver::Sqlite
    ) {
        return Ok(());
    }
    Err(Error::new(
        ErrorCode::Unsupported,
        "dump and restore are not available for this database",
    ))
}

const GRACE: Duration = Duration::from_secs(5);

/// Writes the database to `path` (SQL text; in SQLite, a compacted database file).
pub async fn dump(
    target: &DbTarget,
    remote: Option<&RemoteTools>,
    path: &Path,
    progress: mpsc::Sender<JobProgress>,
    cancel: CancellationToken,
) -> Result<()> {
    supported(target.driver)?;
    if target.driver == DbDriver::Sqlite {
        return sqlite_dump(&sqlite_path(target)?, path, &progress, &cancel).await;
    }
    let mut pending = PendingFile::create(path)?;
    let mut report = Progress::new(&progress, "bytes", None);
    let tool = Tool::prepare(target, remote, Task::Dump, &cancel).await?;
    let mut process = tool.start().await?;
    let mut stdout = process.stdout;
    let mut errors = tokio::spawn(collect_errors(process.stderr));
    let copy = async {
        process
            .stdin
            .write_all(tool.preamble.expose().as_bytes())
            .await?;
        process.stdin.shutdown().await?;
        let mut buffer = vec![0; CHUNK];
        let mut done = 0u64;
        loop {
            let n = stdout.read(&mut buffer).await?;
            if n == 0 {
                return Ok::<u64, Error>(done);
            }
            pending.file.write_all(&buffer[..n]).await?;
            done += n as u64;
            report.update(done);
        }
    };
    let copied = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::cancelled()),
        r = copy => r,
    };
    let done = match copied {
        Ok(n) => n,
        Err(e) => {
            let ended = exit_or_kill(&mut process.exit, &mut process.kill, GRACE).await;
            if let Some(exit) = ended {
                tool.check(exit, &(&mut errors).await.unwrap_or_default())?;
            }
            return Err(e);
        }
    };
    let exit = wait_exit(&mut process.exit, &cancel).await?;
    tool.check(exit, &(&mut errors).await.unwrap_or_default())?;
    pending.commit(path).await?;
    report.finish(done).await;
    Ok(())
}

/// Restores `path` into the target database. Existing tables that are in the dump are replaced.
pub async fn restore(
    target: &DbTarget,
    remote: Option<&RemoteTools>,
    path: &Path,
    progress: mpsc::Sender<JobProgress>,
    cancel: CancellationToken,
) -> Result<()> {
    supported(target.driver)?;
    if target.read_only {
        return Err(Error::new(
            ErrorCode::ReadOnly,
            "this connection is read-only",
        ));
    }
    if target.driver == DbDriver::Sqlite {
        return sqlite_restore(path, &sqlite_path(target)?, &progress, &cancel).await;
    }
    let mut file = tokio::fs::File::open(path).await?;
    let total = file.metadata().await?.len();
    let mut report = Progress::new(&progress, "bytes", Some(total));
    let tool = Tool::prepare(target, remote, Task::Restore, &cancel).await?;
    let mut process = tool.start().await?;
    let mut errors = tokio::spawn(collect_errors(process.stderr));
    let mut stdout = process.stdout;
    let output =
        tokio::spawn(async move { tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await });
    let mut stdin = process.stdin;
    let (before, after) = tool.wrapping();
    let mut feed = Box::pin(async {
        stdin.write_all(tool.preamble.expose().as_bytes()).await?;
        stdin.write_all(before.as_bytes()).await?;
        let mut buffer = vec![0; CHUNK];
        let mut done = 0u64;
        loop {
            let n = file.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            let mut chunk = &buffer[..n];
            if done == 0 && !tool.mariadb {
                chunk = strip_sandbox_line(chunk);
            }
            stdin.write_all(chunk).await?;
            done += n as u64;
            report.update(done);
        }
        stdin.write_all(after.as_bytes()).await?;
        stdin.shutdown().await?;
        Ok::<(), Error>(())
    });
    // `None`: the tool ended before receiving everything.
    let fed = tokio::select! {
        biased;
        () = cancel.cancelled() => Some(Err(cancelled_restore(target.driver))),
        r = &mut feed => Some(r),
        e = &mut process.exit => {
            tool.check(e.unwrap_or(None), &(&mut errors).await.unwrap_or_default())?;
            None
        }
    };
    let Some(fed) = fed else {
        return Err(Error::new(
            ErrorCode::Database,
            format!("{} stopped before reading the whole file", tool.name),
        ));
    };
    if let Err(e) = fed {
        let grace = if cancel.is_cancelled() {
            Duration::ZERO
        } else {
            GRACE
        };
        let ended = exit_or_kill(&mut process.exit, &mut process.kill, grace).await;
        if let (Some(exit), false) = (ended, cancel.is_cancelled()) {
            tool.check(exit, &(&mut errors).await.unwrap_or_default())?;
        }
        return Err(e);
    }
    match wait_exit(&mut process.exit, &cancel).await {
        Ok(exit) => tool.check(exit, &(&mut errors).await.unwrap_or_default())?,
        Err(_) => {
            exit_or_kill(&mut process.exit, &mut process.kill, Duration::ZERO).await;
            return Err(cancelled_restore(target.driver));
        }
    }
    drop(feed);
    output.abort();
    report.finish(total).await;
    Ok(())
}

fn cancelled_restore(driver: DbDriver) -> Error {
    let message = match driver {
        // MySQL's DDL commits the transaction on every command.
        DbDriver::Mysql => "restore cancelled; what was already restored stays in the database",
        _ => "restore cancelled; nothing was changed",
    };
    Error::new(ErrorCode::Cancelled, message)
}

/// `mariadb-dump` starts with a command only the MariaDB client understands.
fn strip_sandbox_line(chunk: &[u8]) -> &[u8] {
    if chunk.starts_with(b"/*M!999999\\- enable the sandbox mode")
        || chunk.starts_with(b"/*!999999\\- enable the sandbox mode")
    {
        let end = chunk
            .iter()
            .position(|b| *b == b'\n')
            .map_or(chunk.len(), |i| i + 1);
        return &chunk[end..];
    }
    chunk
}

async fn wait_exit(
    exit: &mut oneshot::Receiver<Option<u32>>,
    cancel: &CancellationToken,
) -> Result<Option<u32>> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        e = exit => Ok(e.unwrap_or(None)),
    }
}

/// Keeps the end of the error output and consumes the rest, so that the tool does not hang.
async fn collect_errors(mut stderr: Box<dyn AsyncRead + Unpin + Send>) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = vec![0; 8192];
    while let Ok(n) = stderr.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buffer[..n]);
        if kept.len() > STDERR_LIMIT {
            kept.drain(..kept.len() - STDERR_LIMIT / 2);
        }
    }
    kept
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Value in a MySQL option file.
fn option_value(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

struct Tool {
    name: String,
    mariadb: bool,
    task: Task,
    driver: DbDriver,
    password: Secret,
    /// What goes first into the remote script's input: credentials and CA, never in arguments.
    preamble: Secret,
    place: Place,
}

enum Place {
    Remote {
        ssh: Arc<dyn SshChannels>,
        script: String,
    },
    Local {
        program: PathBuf,
        args: Vec<String>,
        env: Vec<(&'static str, Secret)>,
        /// Option file (0600), deleted together with `Tool`.
        _options: Option<tempfile::NamedTempFile>,
    },
}

impl Tool {
    async fn prepare(
        target: &DbTarget,
        remote: Option<&RemoteTools>,
        task: Task,
        cancel: &CancellationToken,
    ) -> Result<Self> {
        // Also refuses the TLS combination that would verify nothing.
        crate::driver::tls_name(target)?;
        let database = target.database.as_deref().filter(|d| !d.is_empty());
        let database = database.ok_or_else(|| {
            Error::invalid("choose a database in the connection to dump or restore")
        })?;
        let password = target.password.clone().unwrap_or_default();
        let (address, port) = remote.map_or((target.address.as_str(), target.port), |r| {
            (r.address.as_str(), r.port)
        });
        for (what, v) in [
            ("address", address),
            ("user", target.username.as_str()),
            ("password", password.expose()),
            ("database", database),
        ] {
            if v.chars().any(char::is_control) {
                return Err(Error::invalid(format!(
                    "the {what} contains control characters, which the database tools do not accept"
                )));
            }
        }
        let names: &[&str] = match (target.driver, task) {
            (DbDriver::Mysql, Task::Dump) => &["mysqldump", "mariadb-dump"],
            (DbDriver::Mysql, Task::Restore) => &["mysql", "mariadb"],
            (_, Task::Dump) => &["pg_dump"],
            (_, Task::Restore) => &["psql"],
        };
        let probe = async {
            match remote {
                Some(r) => probe_remote(r, names).await,
                None => probe_local(names).await,
            }
        };
        let (name, version) = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::cancelled()),
            r = timeout(PROBE_TIMEOUT, probe) => {
                r.map_err(|_| Error::new(ErrorCode::Timeout, format!("timed out looking for {}", names[0])))??
            }
        };
        let ca = match (&target.ca_cert_path, target.tls) {
            (Some(p), TlsMode::VerifyCa | TlsMode::VerifyFull) => Some(p.clone()),
            _ => None,
        };
        let connection = Connection {
            target,
            address,
            port,
            database,
            password: &password,
            ca,
        };
        let mariadb = version.contains("MariaDB");
        let (preamble, place) = match remote {
            Some(r) => {
                let (preamble, script) = connection.remote(&name, task, mariadb).await?;
                (
                    preamble,
                    Place::Remote {
                        ssh: r.ssh.clone(),
                        script,
                    },
                )
            }
            None => (Secret::default(), connection.local(&name, task, mariadb)?),
        };
        let name = Path::new(&name)
            .file_stem()
            .map_or(name.clone(), |n| n.to_string_lossy().into_owned());
        Ok(Self {
            name,
            mariadb,
            task,
            driver: target.driver,
            password,
            preamble,
            place,
        })
    }

    async fn start(&self) -> Result<Process> {
        match &self.place {
            Place::Remote { ssh, script } => {
                let p = ssh
                    .exec(&format!("exec sh -c {}", sh_quote(script)))
                    .await?;
                Ok(Process {
                    stdin: p.stdin,
                    stdout: p.stdout,
                    stderr: p.stderr,
                    exit: p.exit,
                    kill: None,
                })
            }
            Place::Local {
                program, args, env, ..
            } => {
                let mut command = tokio::process::Command::new(program);
                command
                    .args(args)
                    .envs(env.iter().map(|(k, v)| (*k, v.expose())))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                hide_window(&mut command);
                let mut child = command.spawn()?;
                let missing = || Error::internal("child process without pipes");
                let stdin = child.stdin.take().ok_or_else(missing)?;
                let stdout = child.stdout.take().ok_or_else(missing)?;
                let stderr = child.stderr.take().ok_or_else(missing)?;
                let (tx, exit) = oneshot::channel();
                let kill = CancellationToken::new();
                let killed = kill.clone();
                tokio::spawn(async move {
                    let status = tokio::select! {
                        s = child.wait() => s.ok().and_then(|s| s.code()).map(i32::cast_unsigned),
                        () = killed.cancelled() => {
                            let _ = child.kill().await;
                            None
                        }
                    };
                    let _ = tx.send(status);
                });
                Ok(Process {
                    stdin: Box::new(stdin),
                    stdout: Box::new(stdout),
                    stderr: Box::new(stderr),
                    exit,
                    kill: Some(kill.drop_guard()),
                })
            }
        }
    }

    /// What goes before and after the file in the restore.
    fn wrapping(&self) -> (&'static str, &'static str) {
        match (self.task, self.driver, &self.place) {
            (Task::Dump, ..) => ("", ""),
            // Without the COMMIT, which only goes after the last byte, a drop undoes everything.
            // With `--single-transaction`, psql would commit at the premature end of the input.
            (_, DbDriver::Postgres, _) => ("BEGIN;\n", "\nCOMMIT;\n"),
            // Goes out before the invalid text the remote script appends.
            (_, _, Place::Remote { .. }) => ("", "\n;\n\\q\n"),
            _ => ("", ""),
        }
    }

    fn check(&self, exit: Option<u32>, stderr: &[u8]) -> Result<()> {
        if exit == Some(0) {
            return Ok(());
        }
        let mut text = String::from_utf8_lossy(stderr).into_owned();
        if !self.password.is_empty() {
            text = text.replace(self.password.expose(), "***");
        }
        let noise = [
            "Deprecated program name",
            "Using a password on the command line",
            "[Warning]",
        ];
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty() && !noise.iter().any(|n| l.contains(n)))
            .collect();
        let summary: String = lines.join("\n").chars().take(2000).collect();
        let denied = [
            "ERROR 1045",
            "error: 1045",
            "password authentication failed",
        ];
        let code = if denied.iter().any(|d| summary.contains(d)) {
            ErrorCode::AuthFailed
        } else if exit.is_none() {
            ErrorCode::Network
        } else {
            ErrorCode::Database
        };
        let status = exit.map_or_else(
            || "ended without a status".to_owned(),
            |c| format!("failed with code {c}"),
        );
        let separator = if summary.is_empty() { "" } else { ": " };
        Err(Error::new(
            code,
            format!("{} {status}{separator}{summary}", self.name),
        ))
    }
}

#[cfg(windows)]
fn hide_window(command: &mut tokio::process::Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
fn hide_window(_: &mut tokio::process::Command) {}

fn missing(names: &[&str], place: &str) -> Error {
    Error::new(
        ErrorCode::NotFound,
        format!(
            "{} was not found {place}; install the database client tools",
            names.join(" / ")
        ),
    )
}

async fn probe_remote(r: &RemoteTools, names: &[&str]) -> Result<(String, String)> {
    let script = format!(
        "for t in {}; do if command -v \"$t\" >/dev/null 2>&1; then echo \"$t\"; \"$t\" --version 2>/dev/null; exit 0; fi; done; exit 127",
        names.join(" ")
    );
    let mut p = r
        .ssh
        .exec(&format!("exec sh -c {}", sh_quote(&script)))
        .await?;
    let mut text = String::new();
    (&mut p.stdout).take(4096).read_to_string(&mut text).await?;
    let (name, version) = text
        .split_once('\n')
        .ok_or_else(|| missing(names, "on the server"))?;
    if !names.contains(&name) {
        return Err(missing(names, "on the server"));
    }
    Ok((name.to_owned(), version.to_owned()))
}

/// Installation folders that are often missing from PATH.
fn tool_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in [
        "/usr/local/bin",
        "/usr/local/mysql/bin",
        "/opt/homebrew/bin",
        "/opt/homebrew/opt/libpq/bin",
        "/opt/homebrew/opt/mysql-client/bin",
        "/usr/local/opt/libpq/bin",
        "/usr/local/opt/mysql-client/bin",
    ] {
        dirs.push(d.into());
    }
    for root in ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
    {
        for vendor in ["PostgreSQL", "MySQL", ""] {
            let Ok(entries) = std::fs::read_dir(Path::new(&root).join(vendor)) else {
                continue;
            };
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .filter(|e| {
                    !vendor.is_empty() || e.file_name().to_string_lossy().starts_with("MariaDB")
                })
                .map(|e| e.path().join("bin"))
                .collect();
            // The newest version understands old servers; the reverse does not hold.
            found.sort();
            dirs.extend(found.into_iter().rev());
        }
    }
    dirs
}

async fn probe_local(names: &[&str]) -> Result<(String, String)> {
    let dirs = tool_dirs();
    let path = names
        .iter()
        .flat_map(|n| {
            dirs.iter()
                .map(move |d| d.join(format!("{n}{}", std::env::consts::EXE_SUFFIX)))
        })
        .find(|p| p.is_file())
        .ok_or_else(|| missing(names, "on this computer"))?;
    let mut command = tokio::process::Command::new(&path);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    hide_window(&mut command);
    let out = command.output().await?;
    Ok((
        path.to_string_lossy().into_owned(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

struct Connection<'a> {
    target: &'a DbTarget,
    address: &'a str,
    port: u16,
    database: &'a str,
    password: &'a Secret,
    ca: Option<String>,
}

impl Connection<'_> {
    fn mysql_options(&self, mariadb: bool) -> Secret {
        let mut o = format!(
            "[client]\nhost={}\nport={}\nuser={}\npassword={}\nprotocol=tcp\ndefault-character-set=utf8mb4\n",
            option_value(self.address),
            self.port,
            option_value(&self.target.username),
            option_value(self.password.expose()),
        );
        o.push_str(match (mariadb, self.target.tls) {
            (true, TlsMode::Disabled) => "skip-ssl\n",
            // Without this, client 11.4+ refuses the certificate MySQL itself generates.
            (true, TlsMode::Preferred) => "skip-ssl-verify-server-cert\n",
            (true, TlsMode::Required) => "ssl\nskip-ssl-verify-server-cert\n",
            // The MariaDB client does not separate CA from name: verify both, never less.
            (true, TlsMode::VerifyCa | TlsMode::VerifyFull) => "ssl\nssl-verify-server-cert\n",
            (false, TlsMode::Disabled) => "ssl-mode=DISABLED\n",
            (false, TlsMode::Preferred) => "ssl-mode=PREFERRED\n",
            (false, TlsMode::Required) => "ssl-mode=REQUIRED\n",
            (false, TlsMode::VerifyCa) => "ssl-mode=VERIFY_CA\n",
            (false, TlsMode::VerifyFull) => "ssl-mode=VERIFY_IDENTITY\n",
        });
        Secret::new(o)
    }

    fn mysql_args(&self, task: Task, mariadb: bool) -> Vec<String> {
        let mut a: Vec<String> = vec!["--max-allowed-packet=1G".into()];
        if task == Task::Dump {
            for o in [
                "--single-transaction",
                "--quick",
                "--routines",
                "--triggers",
                "--events",
                "--hex-blob",
                "--no-tablespaces",
            ] {
                a.push(o.into());
            }
            if !mariadb {
                // The GTID would tie the dump to the source server's replication.
                a.push("--set-gtid-purged=OFF".into());
                a.push("--loose-column-statistics=0".into());
            }
        }
        a.push("--".into());
        a.push(self.database.to_owned());
        a
    }

    fn pg_env(&self, ca: Option<&str>) -> Vec<(&'static str, String)> {
        let mode = match self.target.tls {
            TlsMode::Disabled => "disable",
            TlsMode::Preferred => "prefer",
            TlsMode::Required => "require",
            TlsMode::VerifyCa => "verify-ca",
            TlsMode::VerifyFull => "verify-full",
        };
        let mut env = vec![
            ("PGHOST", self.address.to_owned()),
            ("PGPORT", self.port.to_string()),
            ("PGUSER", self.target.username.clone()),
            ("PGDATABASE", self.database.to_owned()),
            ("PGSSLMODE", mode.to_owned()),
            ("PGAPPNAME", "Portopus".to_owned()),
            ("PGCONNECT_TIMEOUT", "20".to_owned()),
            ("PGCLIENTENCODING", "UTF8".to_owned()),
        ];
        match (ca, self.target.tls) {
            (Some(p), _) => env.push(("PGSSLROOTCERT", p.to_owned())),
            // Public authorities (libpq 16+); old versions fail instead of accepting.
            (None, TlsMode::VerifyFull) => env.push(("PGSSLROOTCERT", "system".to_owned())),
            _ => {}
        }
        env
    }

    fn pg_args(task: Task) -> Vec<String> {
        let list: &[&str] = match task {
            Task::Dump => &[
                "--no-password",
                "--format=plain",
                "--encoding=UTF8",
                "--no-owner",
                "--no-privileges",
                "--clean",
                "--if-exists",
            ],
            Task::Restore => &[
                "--no-password",
                "--no-psqlrc",
                "--quiet",
                "--set=ON_ERROR_STOP=1",
                "--file=-",
            ],
        };
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Initial input and `sh` script. The secrets arrive through standard input, in sections.
    async fn remote(&self, name: &str, task: Task, mariadb: bool) -> Result<(Secret, String)> {
        let mark = format!("PORTOPUS-{}", new_id());
        let ca = match &self.ca {
            Some(p) => tokio::fs::read_to_string(p).await?.replace("\r\n", "\n"),
            None => String::new(),
        };
        let mysql = self.target.driver == DbDriver::Mysql;
        let first = if mysql {
            self.mysql_options(mariadb)
        } else {
            self.password.clone()
        };
        let preamble = Secret::new(format!("{}\n{mark}\n{ca}\n{mark}\n", first.expose()));
        let mut s = format!(
            "umask 077\n\
             d=$(mktemp -d \"${{TMPDIR:-/tmp}}/portopus.XXXXXX\") || exit 1\n\
             trap 'rm -rf \"$d\"' EXIT\n\
             trap 'exit 129' HUP INT TERM PIPE\n\
             section() {{ while IFS= read -r l; do [ \"$l\" = {mark} ] && return 0; printf '%s\\n' \"$l\"; done; return 1; }}\n"
        );
        let has_ca = self.ca.is_some();
        if mysql {
            s.push_str("section > \"$d/options\" && section > \"$d/ca\" || exit 1\n");
        } else {
            // The password stays only in the process environment, never on disk.
            s.push_str("p=$(section) && section > \"$d/ca\" || exit 1\n");
            if !self.password.is_empty() {
                s.push_str("PGPASSWORD=$p; export PGPASSWORD\n");
            }
            for (k, v) in self.pg_env(None) {
                if !(has_ca && k == "PGSSLROOTCERT") {
                    s.push_str(&format!("{k}={}; export {k}\n", sh_quote(&v)));
                }
            }
            if has_ca {
                s.push_str("PGSSLROOTCERT=\"$d/ca\"; export PGSSLROOTCERT\n");
            }
        }
        let mut command = name.to_owned();
        if mysql {
            // `--defaults-file` ignores the server's ~/.my.cnf, which would take precedence.
            command.push_str(" --defaults-file=\"$d/options\"");
            if has_ca {
                command.push_str(" --ssl-ca=\"$d/ca\"");
            }
        }
        for a in if mysql {
            self.mysql_args(task, mariadb)
        } else {
            Self::pg_args(task)
        } {
            command.push(' ');
            command.push_str(&sh_quote(&a));
        }
        match (task, mysql) {
            (Task::Dump, _) => s.push_str(&format!("{command} </dev/null\n")),
            // If the connection dropped in the middle of a command, the client would run the piece
            // received (a DELETE without its WHERE); the invalid text at the end prevents that.
            (Task::Restore, true) => {
                s.push_str(&format!("{{ cat; printf '\\n) )\\n'; }} | {command}\n"))
            }
            (Task::Restore, false) => s.push_str(&format!("{command}\n")),
        }
        Ok((preamble, s))
    }

    fn local(&self, program: &str, task: Task, mariadb: bool) -> Result<Place> {
        if self.target.driver == DbDriver::Mysql {
            // Created with 0600; on Windows it inherits the user's own temporary folder.
            let mut file = tempfile::Builder::new()
                .prefix("portopus-")
                .suffix(".cnf")
                .tempfile()?;
            file.write_all(self.mysql_options(mariadb).expose().as_bytes())?;
            file.flush()?;
            let mut args = vec![format!("--defaults-file={}", file.path().display())];
            args.extend(self.ca.iter().map(|p| format!("--ssl-ca={p}")));
            args.extend(self.mysql_args(task, mariadb));
            return Ok(Place::Local {
                program: program.into(),
                args,
                env: Vec::new(),
                _options: Some(file),
            });
        }
        let mut env: Vec<(&'static str, Secret)> = self
            .pg_env(self.ca.as_deref())
            .into_iter()
            .map(|(k, v)| (k, Secret::new(v)))
            .collect();
        env.push(("PGPASSWORD", self.password.clone()));
        Ok(Place::Local {
            program: program.into(),
            args: Self::pg_args(task),
            env,
            _options: None,
        })
    }
}

fn sqlite_path(target: &DbTarget) -> Result<PathBuf> {
    let path = target.file_path.as_deref().filter(|p| !p.is_empty());
    path.map(PathBuf::from)
        .ok_or_else(|| Error::invalid("SQLite connection without a file path"))
}

/// Consistent, compacted copy of `from` into `to`, even with the database in use.
async fn vacuum_into(
    from: &Path,
    to: &Path,
    report: &mut Progress<'_>,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut source = sqlite::open(from, false).await?;
    let target = to
        .to_str()
        .ok_or_else(|| Error::invalid("the path is not valid Unicode"))?;
    let sql = format!("VACUUM INTO '{}'", target.replace('\'', "''"));
    let mut cancelled = false;
    let result = {
        let work = exec(source.conn.as_mut(), &sql);
        tokio::pin!(work);
        loop {
            tokio::select! {
                r = &mut work => break r,
                () = cancel.cancelled(), if !cancelled => {
                    cancelled = true;
                    if let Interrupt::Flag(f) = &source.interrupt {
                        f.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(200)) => {
                    report.update(std::fs::metadata(to).map_or(0, |m| m.len()));
                }
            }
        }
    };
    if cancelled {
        return Err(Error::cancelled());
    }
    result?;
    source.conn.close().await;
    Ok(())
}

fn temp_beside(path: &Path) -> Result<tempfile::TempPath> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // VACUUM INTO accepts an existing file as long as it is empty.
    Ok(tempfile::Builder::new()
        .prefix(".portopus-")
        .suffix(".part")
        .tempfile_in(dir)?
        .into_temp_path())
}

async fn sync_file(path: &Path) -> Result<u64> {
    let file = tokio::fs::OpenOptions::new().write(true).open(path).await?;
    file.sync_all().await?;
    let size = file.metadata().await?.len();
    drop(file.into_std().await);
    Ok(size)
}

async fn sqlite_dump(
    from: &Path,
    to: &Path,
    progress: &mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<()> {
    if std::fs::canonicalize(from)
        .ok()
        .is_some_and(|f| std::fs::canonicalize(to).is_ok_and(|t| t == f))
    {
        return Err(Error::invalid(
            "the dump cannot overwrite the database itself",
        ));
    }
    let mut report = Progress::new(progress, "bytes", None);
    let temp = temp_beside(to)?;
    vacuum_into(from, &temp, &mut report, cancel).await?;
    let size = sync_file(&temp).await?;
    temp.persist(to).map_err(|e| Error::from(e.error))?;
    report.finish(size).await;
    Ok(())
}

async fn sqlite_restore(
    from: &Path,
    to: &Path,
    progress: &mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut source = sqlite::open(from, true).await?;
    let check = scalar(source.conn.as_mut(), "PRAGMA quick_check(1)").await?;
    source.conn.close().await;
    if check != "ok" {
        return Err(Error::new(
            ErrorCode::Corrupted,
            format!("the backup is damaged: {check}"),
        ));
    }
    let mut report = Progress::new(progress, "bytes", None);
    let temp = temp_beside(to)?;
    vacuum_into(from, &temp, &mut report, cancel).await?;
    let size = sync_file(&temp).await?;
    let mut wal = false;
    if to.is_file() {
        let mut current = sqlite::open(to, false).await?;
        let conn = current.conn.as_mut();
        wal = scalar(conn, "PRAGMA journal_mode").await? == "wal";
        let free = release_database(conn, wal).await;
        if free.is_err() && wal {
            let _ = exec(conn, "PRAGMA journal_mode = WAL").await;
        }
        current.conn.close().await;
        free?;
        std::fs::set_permissions(&temp, std::fs::metadata(to)?.permissions())?;
    }
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    temp.persist(to).map_err(|e| {
        Error::new(
            ErrorCode::Conflict,
            format!(
                "could not replace the database; close every program using it ({})",
                e.error
            ),
        )
    })?;
    if wal {
        let mut restored = sqlite::open(to, false).await?;
        exec(restored.conn.as_mut(), "PRAGMA journal_mode = WAL").await?;
        restored.conn.close().await;
    }
    report.finish(size).await;
    Ok(())
}

/// Ensures nobody is using the database and no `-wal` is left over, which would corrupt the new
/// file.
async fn release_database(conn: &mut dyn Conn, wal: bool) -> Result<()> {
    let in_use = || {
        Error::new(
            ErrorCode::Conflict,
            "the database is in use; close every session on it and try again",
        )
    };
    if wal {
        exec(conn, "PRAGMA wal_checkpoint(TRUNCATE)")
            .await
            .map_err(|_| in_use())?;
        // Leaving WAL requires being the only connection.
        if scalar(conn, "PRAGMA journal_mode = DELETE")
            .await
            .map_err(|_| in_use())?
            != "delete"
        {
            return Err(in_use());
        }
    }
    exec(conn, "BEGIN EXCLUSIVE").await.map_err(|_| in_use())?;
    exec(conn, "ROLLBACK").await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a'b $x"), r"'a'\''b $x'");
        assert_eq!(option_value(r#"a"b\c#"#), r#""a\"b\\c#""#);
    }

    #[test]
    fn sandbox_line() {
        assert_eq!(
            strip_sandbox_line(b"/*M!999999\\- enable the sandbox mode */ \nSELECT 1"),
            b"SELECT 1"
        );
        assert_eq!(strip_sandbox_line(b"SELECT 1"), b"SELECT 1");
    }

    fn target(driver: DbDriver) -> DbTarget {
        DbTarget {
            connection_id: String::new(),
            driver,
            address: "127.0.0.1".into(),
            port: 1,
            server_name: None,
            username: "u".into(),
            password: Some(Secret::new("s3gr3do'\"")),
            database: Some("-d'b".into()),
            file_path: None,
            tls: TlsMode::Preferred,
            ca_cert_path: None,
            read_only: false,
        }
    }

    #[tokio::test]
    async fn password_only_travels_by_stdin() {
        for driver in [DbDriver::Mysql, DbDriver::Postgres] {
            let t = target(driver);
            let password = t.password.clone().unwrap();
            let c = Connection {
                target: &t,
                address: "db",
                port: 5,
                database: "-d'b",
                password: &password,
                ca: None,
            };
            for task in [Task::Dump, Task::Restore] {
                let (preamble, script) = c.remote("tool", task, false).await.unwrap();
                assert!(preamble.expose().contains("s3gr3do") && !script.contains("s3gr3do"));
                let Place::Local { args, .. } = c.local("tool", task, false).unwrap() else {
                    panic!()
                };
                assert!(args.iter().all(|a| !a.contains("s3gr3do")));
            }
        }
    }

    #[test]
    fn errors_hide_the_password() {
        let tool = Tool {
            name: "pg_dump".into(),
            mariadb: false,
            task: Task::Dump,
            driver: DbDriver::Postgres,
            password: Secret::new("abc123"),
            preamble: Secret::default(),
            place: Place::Local {
                program: PathBuf::new(),
                args: vec![],
                env: vec![],
                _options: None,
            },
        };
        let e = tool
            .check(
                Some(1),
                b"oops abc123\nmysqldump: Deprecated program name. x\n",
            )
            .unwrap_err();
        assert_eq!(e.message, "pg_dump failed with code 1: oops ***");
        assert_eq!(tool.check(None, b"").unwrap_err().code, ErrorCode::Network);
        assert!(tool.check(Some(0), b"warning").is_ok());
    }

    #[tokio::test]
    async fn missing_tool_is_a_clear_error() {
        let e = probe_local(&["portopus-missing"]).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(e.message.contains("portopus-missing"));
    }
}
