use crate::error::from_russh;
use crate::manager::SshOptions;
use crate::session::{ClientHandler, Waiting, lock};
use hostdeck_core::ssh::{AuthPrompt, AuthPromptField, SshAuth, SshDelegate, SshTarget};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse as Kbd, Prompt};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, decode_secret_key};
use russh::{MethodKind, MethodSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// OpenSSH cuts the connection at 6 failures; with other methods in the list, the agent must not
/// spend them all.
const AGENT_KEYS_BEFORE_OTHERS: usize = 4;
const KEYBOARD_ATTEMPTS: usize = 3;
const KEYBOARD_ROUNDS: usize = 10;

enum Outcome {
    Success,
    Rejected {
        methods: MethodSet,
        note: String,
    },
    /// Nothing was sent to the server.
    Skipped(String),
}

impl Outcome {
    fn from_result(result: AuthResult, what: &str) -> Self {
        match result {
            AuthResult::Success => Self::Success,
            AuthResult::Failure {
                remaining_methods,
                partial_success,
            } => Self::rejected(remaining_methods, partial_success, what),
        }
    }
    fn rejected(methods: MethodSet, partial: bool, what: &str) -> Self {
        let verb = if partial {
            "accepted, more required"
        } else {
            "rejected"
        };
        Self::Rejected {
            methods,
            note: format!("{what}: {verb}"),
        }
    }
}

struct Login<'a> {
    handle: &'a mut Handle<ClientHandler>,
    hop: &'a SshTarget,
    delegate: &'a Arc<dyn SshDelegate>,
    options: &'a SshOptions,
    waiting: &'a AtomicBool,
}

fn usable(auth: &SshAuth, methods: &MethodSet) -> bool {
    let has = |m| methods.is_empty() || methods.contains(&m);
    match auth {
        SshAuth::Agent | SshAuth::PrivateKey { .. } => has(MethodKind::PublicKey),
        SshAuth::Password(_) => has(MethodKind::Password) || has(MethodKind::KeyboardInteractive),
        SshAuth::KeyboardInteractive => has(MethodKind::KeyboardInteractive),
    }
}

fn names(methods: &MethodSet) -> String {
    let names: Vec<String> = methods.iter().map(String::from).collect();
    names.join(", ")
}

pub(crate) async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    hop: &SshTarget,
    delegate: &Arc<dyn SshDelegate>,
    options: &SshOptions,
    waiting: &AtomicBool,
    reason: &Mutex<Option<String>>,
) -> Result<()> {
    // "none" reveals what the server accepts, without counting as an attempt.
    let mut methods = match handle
        .authenticate_none(&hop.username)
        .await
        .map_err(from_russh)?
    {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };
    let mut accepted = methods.clone();
    let mut notes = Vec::new();
    let mut pending: Vec<&SshAuth> = hop.auth.iter().collect();
    let mut login = Login {
        handle,
        hop,
        delegate,
        options,
        waiting,
    };
    // Starts from the beginning on each round: after a partial success, the server may ask for a
    // method that was not acceptable before.
    while let Some(i) = pending.iter().position(|a| usable(a, &methods)) {
        if login.handle.is_closed() {
            break;
        }
        let auth = pending.remove(i);
        let attempt = login.attempt(auth, &methods, !pending.is_empty()).await;
        match attempt {
            Ok(Outcome::Success) => return Ok(()),
            Ok(Outcome::Rejected {
                methods: next,
                note,
            }) => {
                notes.push(note);
                if !next.is_empty() {
                    accepted = next.clone();
                    methods = next;
                }
            }
            Ok(Outcome::Skipped(note)) => notes.push(note),
            // Drop in the middle of authentication: below, it is reported along with the attempts
            // already refused.
            Err(_) if login.handle.is_closed() => break,
            Err(e) => return Err(e),
        }
    }
    let closed = login.handle.is_closed();
    // The reason is recorded by the session task, a moment after the channel closes.
    if closed {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let cut = lock(reason).clone();
    if closed && notes.is_empty() {
        let mut e = Error::new(
            ErrorCode::Network,
            "connection closed during authentication",
        );
        e.detail = cut;
        return Err(e);
    }
    if notes.is_empty() {
        notes.push("no configured method is accepted".into());
    }
    if let Some(cut) = cut.filter(|_| closed) {
        notes.push(cut);
    }
    let accepted = names(&accepted);
    Err(Error::new(
        ErrorCode::AuthFailed,
        format!(
            "authentication failed for {}@{}; the server accepts: {accepted} ({})",
            hop.username,
            hop.address,
            notes.join("; ")
        ),
    )
    .with_detail(accepted))
}

impl Login<'_> {
    async fn attempt(
        &mut self,
        auth: &SshAuth,
        methods: &MethodSet,
        others: bool,
    ) -> Result<Outcome> {
        match auth {
            SshAuth::Agent => self.agent(others).await,
            SshAuth::PrivateKey { pem, passphrase } => {
                self.private_key(pem, passphrase.as_ref()).await
            }
            SshAuth::Password(password) => {
                if methods.is_empty() || methods.contains(&MethodKind::Password) {
                    let result = self
                        .handle
                        .authenticate_password(&self.hop.username, password.expose())
                        .await
                        .map_err(from_russh)?;
                    Ok(Outcome::from_result(result, "password"))
                } else {
                    // Servers with PAM often accept the password only through keyboard-interactive.
                    self.keyboard(Some(password)).await
                }
            }
            SshAuth::KeyboardInteractive => {
                let mut attempt = 1;
                loop {
                    let outcome = self.keyboard(None).await?;
                    let again = matches!(&outcome, Outcome::Rejected { methods, note }
                        if note.ends_with("rejected") && methods.contains(&MethodKind::KeyboardInteractive));
                    if !again || attempt == KEYBOARD_ATTEMPTS || self.handle.is_closed() {
                        return Ok(outcome);
                    }
                    attempt += 1;
                }
            }
        }
    }

    /// `Err` with the explanation when the server only accepts RSA with SHA-1, which we do not use.
    async fn rsa_hash(&self) -> Result<Result<HashAlg, String>> {
        Ok(
            match self
                .handle
                .best_supported_rsa_hash()
                .await
                .map_err(from_russh)?
            {
                Some(Some(hash)) => Ok(hash),
                Some(None) => Err("RSA key: the server only accepts SHA-1 signatures".into()),
                None => Ok(HashAlg::Sha256),
            },
        )
    }

    async fn private_key(&mut self, pem: &Secret, passphrase: Option<&Secret>) -> Result<Outcome> {
        let (pem, passphrase) = (pem.clone(), passphrase.cloned());
        // Deriving the key from the passphrase takes hundreds of milliseconds of CPU.
        let decoded: Result<PrivateKey, _> = tokio::task::spawn_blocking(move || {
            decode_secret_key(pem.expose(), passphrase.as_ref().map(Secret::expose))
        })
        .await
        .map_err(|_| Error::internal("key decoding was interrupted"))?;
        let key = match decoded {
            Ok(key) => key,
            Err(russh::keys::Error::KeyIsEncrypted) => {
                return Ok(Outcome::Skipped("private key: passphrase required".into()));
            }
            Err(_) => {
                return Ok(Outcome::Skipped(
                    "private key: unreadable or wrong passphrase".into(),
                ));
            }
        };
        let hash = if key.algorithm().is_rsa() {
            match self.rsa_hash().await? {
                Ok(hash) => Some(hash),
                Err(note) => return Ok(Outcome::Skipped(note)),
            }
        } else {
            None
        };
        let result = self
            .handle
            .authenticate_publickey(
                &self.hop.username,
                PrivateKeyWithHashAlg::new(Arc::new(key), hash),
            )
            .await
            .map_err(from_russh)?;
        Ok(Outcome::from_result(result, "private key"))
    }

    async fn agent(&mut self, others: bool) -> Result<Outcome> {
        // The agent may ask for confirmation or a touch on a physical token.
        let _waiting = Waiting::start(self.waiting);
        let mut rejected = None;
        let mut offered = 0;
        let agents = connect_agents(self.options).await;
        if agents.is_empty() {
            return Ok(Outcome::Skipped("agent: not running".into()));
        }
        for mut agent in agents {
            let request = tokio::time::timeout(Duration::from_secs(10), agent.request_identities());
            let Ok(Ok(identities)) = request.await else {
                continue;
            };
            for identity in identities {
                if others && offered == AGENT_KEYS_BEFORE_OTHERS {
                    break;
                }
                let is_rsa = match &identity {
                    AgentIdentity::PublicKey { key, .. } => key.algorithm().is_rsa(),
                    AgentIdentity::Certificate { certificate, .. } => {
                        certificate.algorithm().is_rsa()
                    }
                };
                let hash = if is_rsa {
                    match self.rsa_hash().await? {
                        Ok(hash) => Some(hash),
                        Err(_) => continue,
                    }
                } else {
                    None
                };
                offered += 1;
                let user = &self.hop.username;
                let result = match identity {
                    AgentIdentity::PublicKey { key, .. } => {
                        self.handle
                            .authenticate_publickey_with(user, key, hash, &mut agent)
                            .await
                    }
                    AgentIdentity::Certificate { certificate, .. } => {
                        self.handle
                            .authenticate_certificate_with(user, certificate, hash, &mut agent)
                            .await
                    }
                };
                match result.map(|r| Outcome::from_result(r, "agent")) {
                    Ok(Outcome::Rejected { methods, note }) => {
                        let stop = methods.is_empty() || !note.ends_with("rejected");
                        rejected = Some(Outcome::Rejected { methods, note });
                        if stop {
                            return Ok(rejected.unwrap_or(Outcome::Skipped("agent".into())));
                        }
                    }
                    Ok(done) => return Ok(done),
                    // Signature denied by the user or key removed: move on to the next one.
                    Err(_) if !self.handle.is_closed() => {}
                    Err(_) => return Err(crate::error::connection_lost()),
                }
            }
        }
        Ok(rejected.unwrap_or_else(|| Outcome::Skipped("agent: no usable key".into())))
    }

    async fn keyboard(&mut self, password: Option<&Secret>) -> Result<Outcome> {
        let mut password = password;
        let mut reply = self
            .handle
            .authenticate_keyboard_interactive_start(&self.hop.username, None)
            .await
            .map_err(from_russh)?;
        for _ in 0..KEYBOARD_ROUNDS {
            let (name, instructions, prompts) = match reply {
                Kbd::Success => return Ok(Outcome::Success),
                Kbd::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    return Ok(Outcome::rejected(
                        remaining_methods,
                        partial_success,
                        "keyboard-interactive",
                    ));
                }
                Kbd::InfoRequest {
                    name,
                    instructions,
                    prompts,
                } => (name, instructions, prompts),
            };
            let answers = if prompts.is_empty() {
                Vec::new()
            } else if let Some(p) = password.take_if(|_| asks_password(&prompts)) {
                vec![p.expose().to_owned()]
            } else {
                self.ask(name, instructions, prompts).await?
            };
            reply = self
                .handle
                .authenticate_keyboard_interactive_respond(answers)
                .await
                .map_err(from_russh)?;
        }
        Err(Error::new(
            ErrorCode::AuthFailed,
            "too many prompts from the server",
        ))
    }

    async fn ask(
        &self,
        name: String,
        instructions: String,
        prompts: Vec<Prompt>,
    ) -> Result<Vec<String>> {
        let _waiting = Waiting::start(self.waiting);
        let expected = prompts.len();
        let answers = self
            .delegate
            .answer_prompts(AuthPrompt {
                host_label: self.hop.label.clone(),
                name,
                instructions,
                prompts: prompts
                    .into_iter()
                    .map(|p| AuthPromptField {
                        label: p.prompt,
                        echo: p.echo,
                    })
                    .collect(),
            })
            .await?;
        if answers.len() != expected {
            return Err(Error::invalid(
                "wrong number of answers to the server prompts",
            ));
        }
        Ok(answers.iter().map(|a| a.expose().to_owned()).collect())
    }
}

/// Only answers with the saved password to a question that is clearly about a password, never to a
/// 2FA code.
fn asks_password(prompts: &[Prompt]) -> bool {
    let [prompt] = prompts else { return false };
    let label = prompt.prompt.to_lowercase();
    !prompt.echo
        && ["passw", "senha", "contrase"]
            .iter()
            .any(|w| label.contains(w))
}

async fn connect_agents(options: &SshOptions) -> Vec<Agent> {
    let mut agents = Vec::new();
    let limit = Duration::from_secs(3);
    #[cfg(unix)]
    {
        let path = options
            .agent_path
            .clone()
            .or_else(|| std::env::var_os("SSH_AUTH_SOCK").map(Into::into));
        if let Some(path) = path
            && let Ok(Ok(agent)) = tokio::time::timeout(limit, AgentClient::connect_uds(path)).await
        {
            agents.push(agent.dynamic());
        }
    }
    #[cfg(windows)]
    {
        // SSH_AUTH_SOCK on Windows is usually a Git Bash socket; only a named pipe works here.
        let pipe = options
            .agent_path
            .clone()
            .or_else(|| {
                std::env::var_os("SSH_AUTH_SOCK")
                    .filter(|v| {
                        v.to_string_lossy()
                            .replace('/', "\\")
                            .starts_with(r"\\.\pipe\")
                    })
                    .map(Into::into)
            })
            .unwrap_or_else(|| r"\\.\pipe\openssh-ssh-agent".into());
        if let Ok(Ok(agent)) =
            tokio::time::timeout(limit, AgentClient::connect_named_pipe(pipe)).await
        {
            agents.push(agent.dynamic());
        }
        if options.agent_path.is_none()
            && let Ok(Ok(agent)) = tokio::time::timeout(limit, AgentClient::connect_pageant()).await
        {
            agents.push(agent.dynamic());
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = (options, limit);
    agents
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(label: &str, echo: bool) -> Prompt {
        Prompt {
            prompt: label.into(),
            echo,
        }
    }

    #[test]
    fn saved_password_never_answers_a_code() {
        assert!(asks_password(&[prompt("(deck@host) Password: ", false)]));
        assert!(!asks_password(&[prompt("Verification code: ", false)]));
        assert!(!asks_password(&[prompt("Password: ", true)]));
        assert!(!asks_password(&[
            prompt("Password: ", false),
            prompt("Code: ", false)
        ]));
    }

    #[test]
    fn methods_are_filtered_by_what_the_server_accepts() {
        let only_key = MethodSet::from(&[MethodKind::PublicKey][..]);
        assert!(usable(&SshAuth::Agent, &only_key));
        assert!(!usable(&SshAuth::Password(Secret::new("x")), &only_key));
        assert!(usable(&SshAuth::KeyboardInteractive, &MethodSet::empty()));
    }
}
