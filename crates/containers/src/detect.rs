//! Finds the engines of this computer, of WSL and of a host. Nothing here turns a service or a
//! distribution on.
use crate::dial::{Dial, LocalDial, StdioDial, program, remote_command, remote_dial_command};
use crate::engine::Engine;
use crate::process::{Output, Process, explain};
use async_trait::async_trait;
use futures::future::join_all;
use portopus_core::containers::{ContainerEngine, ContainerEngineState};
use portopus_core::ssh::{BoxStream, SshChannels};
use portopus_core::{Error, ErrorCode, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// A distribution or a host under load takes a while to run anything.
const COMMAND: Duration = Duration::from_secs(20);
const ANSWER: Duration = Duration::from_secs(10);
const LOCAL_ANSWER: Duration = Duration::from_secs(4);

const ROOT_PODMAN: &str = "/run/podman/podman.sock";

/// Tells the versions, because `docker` may be a script that calls Podman, or one that only says
/// that Docker Desktop is not integrated with the distribution. No single quotes: see
/// `remote_command`.
const PROGRAMS: &str = r#"for p in docker podman; do v=$($p --version 2>/dev/null </dev/null) && echo "portopus:$p:$v"; done; echo portopus:end"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub engine: ContainerEngine,
    pub state: ContainerEngineState,
    pub version: Option<String>,
    /// Only on this computer. `None` when there is a program but no known address.
    pub local: Option<LocalDial>,
    /// Program to run on this computer, with its full path. `None` elsewhere or if missing.
    pub program: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub running: bool,
}

/// Which engine answers, and its version.
async fn identify(
    dial: Arc<dyn Dial>,
    limit: Duration,
    cancel: &CancellationToken,
) -> Result<(ContainerEngine, String)> {
    let engine = Engine::new(dial);
    let spoken = tokio::time::timeout(limit, engine.api().refresh(cancel))
        .await
        .map_err(|_| {
            Error::new(ErrorCode::Timeout, "the engine took too long to answer")
                .with_detail("detection")
        })??;
    Ok((spoken.engine, spoken.version))
}

/// Address where an engine may be, before asking who answers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    path: String,
    guess: ContainerEngine,
}

#[derive(Debug, Default)]
struct Programs {
    docker: Option<String>,
    podman: Option<String>,
}

type Answered = (Candidate, Result<(ContainerEngine, String)>);

/// `Ok` with an empty list says that there is none; an error says that it could not find out.
pub async fn detect_local(cancel: &CancellationToken) -> Result<Vec<Found>> {
    let look = tokio::task::spawn_blocking(|| (addresses(), programs()));
    let (candidates, programs) = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::cancelled()),
        r = look => r.map_err(|_| Error::internal("the detection failed"))?,
    };
    let answers = join_all(candidates.into_iter().map(|candidate| async {
        let dial = LocalDial {
            path: candidate.path.clone(),
        };
        let answer = identify(Arc::new(dial), LOCAL_ANSWER, cancel).await;
        (candidate, answer)
    }))
    .await;
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    Ok(conclude(answers, &programs))
}

/// `answers` come in order of preference.
fn conclude(answers: Vec<Answered>, programs: &Programs) -> Vec<Found> {
    let mut all = Vec::new();
    for engine in [ContainerEngine::Docker, ContainerEngine::Podman] {
        let program = match engine {
            ContainerEngine::Docker => programs.docker.clone(),
            ContainerEngine::Podman => programs.podman.clone(),
        };
        let ready = answers.iter().find_map(|(candidate, answer)| {
            let (found, version) = answer.as_ref().ok()?;
            (*found == engine).then(|| (candidate, version.clone()))
        });
        if let Some((candidate, version)) = ready {
            all.push(Found {
                engine,
                state: ContainerEngineState::Ready,
                version: Some(version),
                local: Some(LocalDial {
                    path: candidate.path.clone(),
                }),
                program,
            });
            continue;
        }
        // Without a program, a socket where nobody answers was left behind.
        if program.is_none() {
            continue;
        }
        let mine = || answers.iter().filter(|(c, _)| c.guess == engine);
        // The program is there to talk to the other engine, which is already in the list.
        if mine().any(|(_, answer)| answer.is_ok()) {
            continue;
        }
        let denied = mine().find(|(candidate, answer)| {
            let denied = answer.as_ref().err().map(|e| e.code);
            // That of root is another one: the user's own is just off.
            denied == Some(ErrorCode::PermissionDenied) && candidate.path != ROOT_PODMAN
        });
        let address = denied.or_else(|| mine().next());
        all.push(Found {
            engine,
            state: if denied.is_some() {
                ContainerEngineState::Denied
            } else {
                ContainerEngineState::Stopped
            },
            version: None,
            local: address.map(|(candidate, _)| LocalDial {
                path: candidate.path.clone(),
            }),
            program,
        });
    }
    all
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    variable(name).map(PathBuf::from)
}

/// Path of the socket or pipe in the address of an engine. `None` if it is not on this computer.
fn local_path(address: &str) -> Option<String> {
    let scheme = if cfg!(windows) { "npipe://" } else { "unix://" };
    let path = address.strip_prefix(scheme)?.replace('\\', "/");
    let valid = if cfg!(windows) {
        path.starts_with("//./pipe/")
    } else {
        path.starts_with('/')
    };
    valid.then_some(path)
}

/// Address of the context chosen with `docker context use`.
fn context_address(config: &Path) -> Option<String> {
    let read = |path: &Path| -> Option<serde_json::Value> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    };
    let name = variable("DOCKER_CONTEXT").or_else(|| {
        let chosen = read(&config.join("config.json"))?;
        Some(chosen.get("currentContext")?.as_str()?.to_owned())
    })?;
    std::fs::read_dir(config.join("contexts").join("meta"))
        .ok()?
        .flatten()
        .filter_map(|dir| read(&dir.path().join("meta.json")))
        .find(|meta| meta.get("Name").and_then(|n| n.as_str()) == Some(&name))?
        .pointer("/Endpoints/docker/Host")?
        .as_str()
        .map(ToOwned::to_owned)
}

/// Known addresses, the chosen ones first. Those that are not there are kept: they are where an
/// engine that is off would be.
fn addresses() -> Vec<Candidate> {
    let home = home();
    let docker_config = variable("DOCKER_CONFIG")
        .map(PathBuf::from)
        .or_else(|| Some(home.as_ref()?.join(".docker")));
    let chosen = match variable("DOCKER_HOST") {
        Some(host) => local_path(&host),
        None => docker_config
            .as_deref()
            .and_then(context_address)
            .and_then(|a| local_path(&a)),
    };
    let mut docker: Vec<String> = chosen.into_iter().collect();
    let mut podman: Vec<String> = variable("CONTAINER_HOST")
        .and_then(|a| local_path(&a))
        .into_iter()
        .collect();
    if cfg!(windows) {
        docker.extend(["docker_engine", "dockerDesktopLinuxEngine"].map(pipe));
        podman.push(pipe("podman-machine-default"));
    } else {
        let in_home = |paths: &[&str]| -> Vec<String> {
            let join = |p: &&str| Some(home.as_ref()?.join(p).to_string_lossy().into_owned());
            paths.iter().filter_map(join).collect()
        };
        let runtime = variable("XDG_RUNTIME_DIR");
        docker.push("/var/run/docker.sock".into());
        docker.extend(runtime.iter().map(|r| format!("{r}/docker.sock")));
        docker.extend(in_home(&[
            ".docker/run/docker.sock",
            ".docker/desktop/docker.sock",
            ".orbstack/run/docker.sock",
            ".colima/default/docker.sock",
            ".config/colima/default/docker.sock",
            ".rd/docker.sock",
        ]));
        podman.extend(runtime.iter().map(|r| format!("{r}/podman/podman.sock")));
        if cfg!(target_os = "macos") {
            let temp = variable("TMPDIR").unwrap_or_else(|| "/tmp".into());
            let temp = temp.trim_end_matches('/');
            podman.push(format!("{temp}/podman/podman-machine-default-api.sock"));
            podman.extend(in_home(&[
                ".local/share/containers/podman/machine/podman.sock",
                ".local/share/containers/podman/machine/podman-machine-default/podman.sock",
                ".local/share/containers/podman/machine/qemu/podman.sock",
            ]));
        } else {
            podman.push(ROOT_PODMAN.into());
        }
    }
    let docker = docker.into_iter().map(|p| (p, ContainerEngine::Docker));
    let podman = podman.into_iter().map(|p| (p, ContainerEngine::Podman));
    let mut seen = Vec::new();
    docker
        .chain(podman)
        .filter_map(|(path, guess)| {
            // `/var/run/docker.sock` may be a link to the socket of Podman.
            let real = if cfg!(windows) {
                PathBuf::from(&path)
            } else {
                std::fs::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(&path))
            };
            if seen.contains(&real) {
                return None;
            }
            let podman = real.to_string_lossy().contains("podman");
            seen.push(real);
            Some(Candidate {
                path,
                guess: if podman {
                    ContainerEngine::Podman
                } else {
                    guess
                },
            })
        })
        .collect()
}

fn pipe(name: &str) -> String {
    format!("//./pipe/{name}")
}

fn programs() -> Programs {
    let mut folders: Vec<PathBuf> = variable("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    // An app opened from the Finder does not have the PATH of the terminal, and one that was
    // already open does not see what an installer added.
    if cfg!(windows) {
        let under = |name: &str, path: &str| Some(PathBuf::from(variable(name)?).join(path));
        folders.extend(under("ProgramFiles", r"Docker\Docker\resources\bin"));
        folders.extend(under("ProgramFiles", r"RedHat\Podman"));
        folders.extend(under("ProgramFiles", "Podman"));
        folders.extend(under("LOCALAPPDATA", r"Programs\Podman"));
    } else {
        folders
            .extend(["/usr/local/bin", "/opt/homebrew/bin", "/opt/podman/bin"].map(PathBuf::from));
        let own = [".docker/bin", ".orbstack/bin", ".rd/bin", "bin"];
        folders.extend(own.iter().filter_map(|f| Some(home()?.join(f))));
    }
    let find = |name: &str| {
        folders
            .iter()
            // A relative entry would run whatever is in the current folder.
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
            .find(|path| runs(path))
    };
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    Programs {
        docker: find("docker").filter(|p| !is_shim(p)).map(text),
        podman: find("podman").map(text),
    }
}

#[cfg(unix)]
fn runs(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn runs(path: &Path) -> bool {
    path.is_file()
}

/// The `docker` of the package `podman-docker` is a small script, and others make a link.
fn is_shim(path: &Path) -> bool {
    use std::io::Read;
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if real.file_stem().is_some_and(|n| n == "podman") {
        return true;
    }
    let mut start = Vec::new();
    let read = std::fs::File::open(real).and_then(|f| f.take(4096).read_to_end(&mut start));
    read.is_ok() && start.starts_with(b"#!") && String::from_utf8_lossy(&start).contains("podman")
}

/// Distributions of WSL, without Docker Desktop's own. Empty outside Windows.
pub async fn wsl_distros(cancel: &CancellationToken) -> Result<Vec<Distro>> {
    if !cfg!(windows) {
        return Ok(Vec::new());
    }
    let list = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        async move {
            let process = Process::spawn("wsl.exe", &args)?;
            process.collect(COMMAND, cancel).await
        }
    };
    let all = match list(&["--list", "--quiet"]).await {
        Err(e) if e.code == ErrorCode::Unsupported => return Ok(Vec::new()),
        r => r?,
    };
    if all.code != Some(0) {
        // It also fails when there is none, and says so in the language of the system.
        return if registered(cancel).await? {
            Err(Error::new(
                ErrorCode::Unsupported,
                "WSL could not list the distributions",
            )
            .with_detail(told(&all)))
        } else {
            Ok(Vec::new())
        };
    }
    // With none running this one fails too, which is an answer.
    let running = list(&["--list", "--running", "--quiet"]).await?;
    let running = parse_distros(&running.stdout);
    Ok(parse_distros(&all.stdout)
        .into_iter()
        .map(|name| Distro {
            running: running.contains(&name),
            name,
        })
        .collect())
}

fn told(output: &Output) -> String {
    explain(&output.stderr, &output.stdout, output.code)
        .detail
        .unwrap_or_default()
}

/// Whether Windows has any distribution registered for this user.
async fn registered(cancel: &CancellationToken) -> Result<bool> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss";
    let args = ["query", key, "/s", "/v", "DistributionName"].map(String::from);
    let output = Process::spawn("reg.exe", &args)?
        .collect(COMMAND, cancel)
        .await?;
    Ok(output.code == Some(0))
}

/// `wsl --list` answers in UTF-16, unless `WSL_UTF8` is set and it is recent enough to know it.
fn parse_distros(output: &[u8]) -> Vec<String> {
    let text = if output.contains(&0) {
        let units: Vec<u16> = output
            .as_chunks()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(output).into_owned()
    };
    // Those of Docker Desktop, Podman and Rancher Desktop are reached from Windows, as local.
    let own = ["docker-desktop", "podman-machine", "rancher-desktop"];
    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))
        .filter(|l| !l.is_empty() && !own.iter().any(|o| l.starts_with(o)))
        .map(ToOwned::to_owned)
        .collect()
}

/// Engines whose program answered, without the scripts that only call another one. An error if
/// the output is not complete.
fn parse_programs(output: &Output) -> Result<Vec<ContainerEngine>> {
    let text = String::from_utf8_lossy(&output.stdout);
    if !text.lines().any(|l| l.trim_end() == "portopus:end") {
        return Err(explain(&output.stderr, &output.stdout, output.code));
    }
    let has = |engine| {
        let start = format!("portopus:{}:", program(engine));
        text.lines()
            .find_map(|l| l.strip_prefix(&start))
            .is_some_and(|version| {
                let version = version.to_lowercase();
                version.contains("version")
                    && (engine == ContainerEngine::Podman || !version.contains("podman"))
            })
    };
    Ok([ContainerEngine::Docker, ContainerEngine::Podman]
        .into_iter()
        .filter(|e| has(*e))
        .collect())
}

/// Joins what each program reached.
fn merge(answers: Vec<(ContainerEngine, Result<(ContainerEngine, String)>)>) -> Result<Vec<Found>> {
    let several = answers.len() > 1;
    let mut all = Vec::new();
    for (engine, answer) in answers {
        let (state, version) = match answer {
            // The program of Docker may be set up to talk to Podman. If the other one is also
            // there it tells it; if not, only this program reaches it.
            Ok((found, _)) if found != engine && several => continue,
            Ok((_, version)) => (ContainerEngineState::Ready, Some(version)),
            Err(e) if e.code == ErrorCode::PermissionDenied => (ContainerEngineState::Denied, None),
            // Without a detail, it was not the program that failed: nothing is known.
            Err(e) if e.code == ErrorCode::Cancelled || e.detail.is_none() => return Err(e),
            Err(_) => (ContainerEngineState::Stopped, None),
        };
        all.push(Found {
            engine,
            state,
            version,
            local: None,
            program: None,
        });
    }
    Ok(all)
}

/// Turns the distribution on if it is off: only call it for one that is running.
pub async fn detect_wsl(distro: &str, cancel: &CancellationToken) -> Result<Vec<Found>> {
    let args = ["-d", distro, "-e", "sh", "-c", PROGRAMS].map(String::from);
    let output = Process::spawn("wsl.exe", &args)?
        .collect(COMMAND, cancel)
        .await?;
    let programs = parse_programs(&output)?;
    let answers = join_all(programs.into_iter().map(|engine| async move {
        let dial = Arc::new(StdioDial::wsl(distro, engine));
        (engine, identify(dial, ANSWER, cancel).await)
    }));
    merge(answers.await)
}

/// Connection that is already open.
struct Once(Mutex<Option<BoxStream>>);

#[async_trait]
impl Dial for Once {
    async fn dial(&self) -> Result<BoxStream> {
        let mut stream = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        stream.take().ok_or_else(crate::client::dropped)
    }
}

pub async fn detect_remote(
    channels: &dyn SshChannels,
    cancel: &CancellationToken,
) -> Result<Vec<Found>> {
    let start = async |command: &str| {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = tokio::time::timeout(COMMAND, Process::remote(channels, command)) => {
                r.map_err(|_| Error::new(ErrorCode::Timeout, "the host took too long"))?
            }
        }
    };
    let output = start(&remote_command(PROGRAMS))
        .await?
        .collect(COMMAND, cancel)
        .await?;
    let programs = parse_programs(&output)?;
    let start = &start;
    let answers = join_all(programs.into_iter().map(|engine| async move {
        let answer = async {
            let process = start(&remote_dial_command(engine)).await?;
            let stream: BoxStream = Box::new(process.into_stream());
            identify(Arc::new(Once(Mutex::new(Some(stream)))), ANSWER, cancel).await
        };
        (engine, answer.await)
    }));
    merge(answers.await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContainerEngine::{Docker, Podman};
    use ContainerEngineState::{Denied, Ready, Stopped};

    type Answer = Result<(ContainerEngine, String)>;

    fn at(path: &str, guess: ContainerEngine, answer: Answer) -> Answered {
        let path = path.into();
        (Candidate { path, guess }, answer)
    }
    fn ok(engine: ContainerEngine) -> Answer {
        Ok((engine, "1.0".into()))
    }
    fn fails(code: ErrorCode) -> Answer {
        Err(Error::new(code, "").with_detail("x"))
    }
    fn programs(docker: bool, podman: bool) -> Programs {
        Programs {
            docker: docker.then(|| "/bin/docker".into()),
            podman: podman.then(|| "/bin/podman".into()),
        }
    }
    fn seen(found: &[Found]) -> Vec<(ContainerEngine, ContainerEngineState, Option<&str>)> {
        let path = |f: &Found| f.local.as_ref().map(|l| l.path.clone());
        found
            .iter()
            .map(|f| (f.engine, f.state, path(f).map(|p| &*p.leak())))
            .collect()
    }

    #[test]
    fn the_same_engine_is_not_found_twice() {
        // The program and the socket of Docker belong to Podman.
        let answers = vec![at("/d", Docker, ok(Podman)), at("/p", Podman, ok(Podman))];
        let found = conclude(answers.clone(), &programs(false, true));
        assert_eq!(seen(&found), [(Podman, Ready, Some("/d"))]);
        // The real program of Docker, but only Podman to talk to.
        let found = conclude(answers, &programs(true, true));
        assert_eq!(seen(&found), [(Podman, Ready, Some("/d"))]);
        let both = vec![
            at("/off", Docker, fails(ErrorCode::Network)),
            at("/d", Docker, ok(Docker)),
            at("/p", Podman, ok(Podman)),
        ];
        let found = conclude(both, &programs(true, false));
        assert_eq!(
            seen(&found),
            [(Docker, Ready, Some("/d")), (Podman, Ready, Some("/p"))]
        );
        assert_eq!(found[1].program, None);
    }

    #[test]
    fn off_denied_or_only_a_leftover() {
        let answers = || {
            vec![
                at("/d", Docker, fails(ErrorCode::PermissionDenied)),
                at("/p", Podman, fails(ErrorCode::Network)),
                at(ROOT_PODMAN, Podman, fails(ErrorCode::PermissionDenied)),
            ]
        };
        assert!(conclude(answers(), &programs(false, false)).is_empty());
        assert_eq!(
            seen(&conclude(answers(), &programs(true, true))),
            [(Docker, Denied, Some("/d")), (Podman, Stopped, Some("/p"))]
        );
        assert_eq!(
            seen(&conclude(Vec::new(), &programs(true, false))),
            [(Docker, Stopped, None)]
        );
    }

    #[test]
    fn tells_the_programs_of_a_host_apart() {
        let of = |text: &str| {
            parse_programs(&Output {
                stdout: text.into(),
                stderr: Vec::new(),
                code: Some(0),
            })
        };
        let docker = "portopus:docker:Docker version 29.1.3, build 1";
        let podman = "portopus:podman:podman version 5.8.0";
        let shim = "portopus:docker:podman version 5.8.0";
        let end = "portopus:end\n";
        assert_eq!(of(end).unwrap(), []);
        assert_eq!(of(&format!("motd\n{docker}\n{end}")).unwrap(), [Docker]);
        assert_eq!(of(&format!("{shim}\n{podman}\n{end}")).unwrap(), [Podman]);
        assert!(of(docker).is_err());
        assert!(of("").is_err());
    }

    #[test]
    fn a_failure_of_the_connection_is_not_a_stopped_engine() {
        let lost = || Err(crate::client::dropped());
        assert!(merge(vec![(Docker, lost())]).is_err());
        let found = merge(vec![(Docker, ok(Podman)), (Podman, ok(Podman))]).unwrap();
        assert_eq!(seen(&found), [(Podman, Ready, None)]);
        let found = merge(vec![
            (Docker, fails(ErrorCode::PermissionDenied)),
            (Podman, fails(ErrorCode::Network)),
        ])
        .unwrap();
        assert_eq!(
            seen(&found),
            [(Docker, Denied, None), (Podman, Stopped, None)]
        );
    }

    #[test]
    fn reads_both_encodings_of_the_distributions() {
        let utf16: Vec<u8> =
            "Ubuntu-24.04\r\ndocker-desktop-data\r\npodman-machine-default\r\nMy Distro\r\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
        assert_eq!(parse_distros(&utf16), ["Ubuntu-24.04", "My Distro"]);
        assert_eq!(parse_distros(b"Arch\n\n"), ["Arch"]);
    }

    #[test]
    fn reads_the_context_of_docker_without_going_to_the_network() {
        let own = std::env::temp_dir().join(format!("portopus-context-{}", std::process::id()));
        let meta = own.join("contexts/meta/abc");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(own.join("config.json"), r#"{"currentContext":"mine"}"#).unwrap();
        let host = r#"{"Name":"mine","Endpoints":{"docker":{"Host":"tcp://10.0.0.1:2375"}}}"#;
        std::fs::write(meta.join("meta.json"), host).unwrap();
        let address = context_address(&own);
        std::fs::remove_dir_all(&own).unwrap();
        assert_eq!(address.as_deref(), Some("tcp://10.0.0.1:2375"));
        assert_eq!(local_path("tcp://10.0.0.1:2375"), None);
        assert_eq!(local_path("ssh://me@host"), None);
        let (good, bad) = if cfg!(windows) {
            ("npipe:////./pipe/docker_engine", "npipe:////evil/pipe/x")
        } else {
            ("unix:///var/run/docker.sock", "unix://relative")
        };
        assert!(local_path(good).is_some());
        assert_eq!(local_path(bad), None);
    }

    #[test]
    fn the_script_survives_the_quotes_of_the_host() {
        assert!(!PROGRAMS.contains('\''));
    }
}
