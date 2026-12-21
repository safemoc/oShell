use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::system::{
    credentials::{Secret, Source},
    logging::{self, Event},
};

use super::{Auth, Endpoint};

const HELPER: &str = "OSHELL_SSH_ASKPASS_SOCKET";
const TOKEN: &str = "OSHELL_SSH_ASKPASS_TOKEN";
const MAX_PROMPT: u64 = 8192;

pub(super) struct Bridge {
    port: u16,
    token: String,
    incoming: mpsc::Receiver<Prompt>,
    _keep_alive: mpsc::Sender<()>,
}

#[derive(Debug, Clone)]
pub(crate) struct Prompt {
    pub(crate) kind: PromptKind,
    pub(crate) reply: mpsc::Sender<Secret>,
}

#[derive(Debug, Clone)]
pub(crate) enum PromptKind {
    HostKey {
        algorithm: String,
        fingerprint: String,
        server: String,
    },
    Input {
        text: String,
        password: bool,
    },
}

struct PasswordAttempt {
    id: Uuid,
    source: Source,
    sent: bool,
}

impl PasswordAttempt {
    fn next(&mut self) -> Result<(Secret, Event), &'static str> {
        let source = std::mem::take(&mut self.source);
        let saved = matches!(source, Source::Saved(_));
        match source.resolve() {
            Ok(Some(secret)) if secret.valid() && !secret.expose().is_empty() => {
                let event = if saved {
                    Event::SshSavedPasswordSent
                } else {
                    Event::SshEnteredPasswordSent
                };
                return Ok((secret, event));
            }
            Err(keyring::Error::NoEntry) => {
                logging::record_ssh(Event::SshSavedPasswordMissing, self.id);
            }
            _ if saved => {
                logging::record_ssh(Event::SshSavedPasswordUnreadable, self.id);
            }
            _ => {}
        }
        let event = if self.sent {
            Event::SshPasswordRetry
        } else {
            Event::SshPasswordPrompt
        };
        logging::record_ssh(event, self.id);
        Err(if self.sent {
            "上一次密码未通过认证，请重新输入。"
        } else if saved {
            "无法读取已保存的密码，请重新输入。"
        } else {
            "请输入该主机的 SSH 密码。"
        })
    }

    fn deliver(&mut self, stream: TcpStream, value: &Secret, event: Event) -> io::Result<()> {
        let result = answer(stream, value);
        if result.is_ok() {
            self.sent = true;
            logging::record_ssh(event, self.id);
        } else {
            logging::record_ssh(Event::SshAskpassReplyFailed, self.id);
        }
        result
    }
}

struct PendingCredential {
    auth: Auth,
    identity: String,
}

impl PendingCredential {
    fn matches(&self, method: Option<&str>, hint: &str, prompt: &str) -> bool {
        if hint != "input" {
            return false;
        }
        match (self.auth, method) {
            (Auth::Password, Some("password")) => prompt.ends_with("'s password:"),
            (Auth::IdentityFile, Some("publickey")) => {
                let Some(path) = prompt
                    .strip_prefix("Enter passphrase for key '")
                    .and_then(|path| path.strip_suffix("':"))
                else {
                    return false;
                };
                path == self.identity
                    || self
                        .identity
                        .strip_prefix("~/")
                        .and_then(|relative| env::home_dir().map(|home| home.join(relative)))
                        .is_some_and(|expanded| expanded == Path::new(path))
            }
            _ => false,
        }
    }
}

impl Bridge {
    pub(super) fn start(
        trace: PathBuf,
        endpoint: &Endpoint,
        source: Source,
        attempt: Uuid,
    ) -> io::Result<Self> {
        let credential = PendingCredential {
            auth: endpoint.auth,
            identity: endpoint.key_path.clone(),
        };
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = Uuid::new_v4().to_string();
        let worker_token = token.clone();
        let (prompts, incoming) = mpsc::channel();
        let (keep_alive, stop) = mpsc::channel();
        thread::Builder::new()
            .name("oshell-askpass".into())
            .spawn(move || {
                let mut password = PasswordAttempt {
                    id: attempt,
                    source,
                    sent: false,
                };
                loop {
                    match stop.recv_timeout(Duration::from_millis(40)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = handle(
                                stream,
                                &worker_token,
                                &trace,
                                &credential,
                                &mut password,
                                &prompts,
                                &stop,
                            );
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            port,
            token,
            incoming,
            _keep_alive: keep_alive,
        })
    }

    pub(super) fn environment(&self) -> io::Result<HashMap<String, String>> {
        let executable = env::current_exe()?;
        let executable = executable
            .to_str()
            .ok_or_else(|| io::Error::other("应用路径不是有效的 Unicode"))?;
        Ok(HashMap::from([
            ("SSH_ASKPASS".into(), executable.to_owned()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (HELPER.into(), self.port.to_string()),
            (TOKEN.into(), self.token.clone()),
        ]))
    }

    pub(super) fn next_prompt(&self) -> Option<Prompt> {
        self.incoming.try_recv().ok()
    }
}

pub(crate) fn helper() -> Option<io::Result<()>> {
    let port = env::var_os(HELPER)?;
    Some((|| {
        let port = port
            .to_str()
            .and_then(|port| port.parse().ok())
            .ok_or_else(|| io::Error::other("invalid askpass port"))?;
        let token = env::var(TOKEN).map_err(io::Error::other)?;
        let prompt = env::args_os()
            .nth(1)
            .ok_or_else(|| io::Error::other("missing prompt"))?;
        let mut connection = TcpStream::connect_timeout(
            &SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_secs(2),
        )?;
        let hint = if env::var("SSH_ASKPASS_PROMPT").as_deref() == Ok("confirm") {
            "confirm"
        } else {
            "input"
        };
        write!(connection, "{token}\n{hint}\n{}", prompt.to_string_lossy())?;
        connection.shutdown(Shutdown::Write)?;
        let mut response = Zeroizing::new(Vec::new());
        connection.take(1024).read_to_end(&mut response)?;
        if response.last() != Some(&b'\n') {
            return Err(io::Error::other("SSH prompt cancelled"));
        }
        let mut stdout = io::stdout().lock();
        stdout.write_all(&response)?;
        stdout.flush()
    })())
}

fn handle(
    mut connection: TcpStream,
    token: &str,
    trace: &Path,
    credential: &PendingCredential,
    password: &mut PasswordAttempt,
    prompts: &mpsc::Sender<Prompt>,
    stop: &mpsc::Receiver<()>,
) -> io::Result<()> {
    connection.set_read_timeout(Some(Duration::from_secs(1)))?;
    connection.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut request = Zeroizing::new(String::new());
    (&mut connection)
        .take(MAX_PROMPT + 1)
        .read_to_string(&mut request)?;
    if request.len() as u64 > MAX_PROMPT {
        return Ok(());
    }
    let mut fields = request.splitn(3, '\n');
    if fields.next() != Some(token) {
        return Ok(());
    }
    let hint = fields.next().unwrap_or_default();
    let text = fields.next().unwrap_or_default().trim();
    let log = fs::read(trace).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let method = log
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("debug1: Next authentication method: "));
    let is_password =
        hint == "input" && method == Some("password") && text.ends_with("'s password:");
    if !is_password
        && credential.matches(method, hint, text)
        && let Ok(Some(secret)) = std::mem::take(&mut password.source).resolve()
        && secret.valid()
        && !secret.expose().is_empty()
    {
        return answer(connection, &secret);
    }
    let kind = if let Some(trust) = host_key(text) {
        // OpenSSH completes host verification before starting user authentication.
        if method.is_some() {
            return Ok(());
        }
        trust
    } else if hint == "confirm" || text.contains("Are you sure you want to continue connecting") {
        return Ok(());
    } else if is_password && credential.matches(method, hint, text) {
        match password.next() {
            Ok((secret, event)) => return password.deliver(connection, &secret, event),
            Err(reason) => PromptKind::Input {
                text: reason.to_owned(),
                password: true,
            },
        }
    } else {
        PromptKind::Input {
            text: text
                .chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .take(360)
                .collect(),
            password: is_password,
        }
    };
    let (reply, decision) = mpsc::channel();
    if prompts.send(Prompt { kind, reply }).is_err() {
        return Ok(());
    }
    loop {
        match decision.recv_timeout(Duration::from_millis(200)) {
            Ok(value) if is_password => {
                return password.deliver(connection, &value, Event::SshEnteredPasswordSent);
            }
            Ok(value) => return answer(connection, &value),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout)
                if stop
                    .try_recv()
                    .is_err_and(|error| error == mpsc::TryRecvError::Empty) => {}
            Err(_) => return Ok(()),
        }
    }
}

fn answer(mut stream: TcpStream, value: &Secret) -> io::Result<()> {
    stream.write_all(value.expose().as_bytes())?;
    stream.write_all(b"\n")
}

fn host_key(prompt: &str) -> Option<PromptKind> {
    let mut lines = prompt.lines();
    let server = lines
        .next()?
        .strip_prefix("The authenticity of host '")?
        .split('\'')
        .next()?;
    let server = match server.rsplit_once(" (") {
        Some((name, address)) if address.strip_suffix(')') == Some(name) => name,
        _ => server,
    };
    if !prompt.ends_with("(yes/no/[fingerprint])?") {
        return None;
    }
    let (algorithm, fingerprint) =
        lines.find_map(|line| line.split_once(" key fingerprint is "))?;
    let fingerprint = fingerprint.strip_suffix('.')?;
    let encoded = fingerprint.strip_prefix("SHA256:")?;
    if encoded.len() != 43
        || !encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
    {
        return None;
    }
    Some(PromptKind::HostKey {
        algorithm: algorithm.to_owned(),
        fingerprint: fingerprint.to_owned(),
        server: server
            .chars()
            .filter(|c| !c.is_control())
            .take(240)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_passphrase_is_only_for_the_selected_identity() {
        let key = PendingCredential {
            auth: Auth::IdentityFile,
            identity: "/keys/test key".to_owned(),
        };
        let prompt = "Enter passphrase for key '/keys/test key':";
        assert!(key.matches(Some("publickey"), "input", prompt));
        assert!(!key.matches(Some("publickey"), "confirm", prompt));
        assert!(!key.matches(Some("keyboard-interactive"), "input", prompt));
        assert!(!key.matches(Some("password"), "input", "test's password:"));
        assert!(!key.matches(
            Some("publickey"),
            "input",
            "Enter passphrase for key '/keys/other':"
        ));
        let password = PendingCredential {
            auth: Auth::Password,
            ..key
        };
        assert!(!password.matches(Some("publickey"), "input", prompt));
        assert!(password.matches(Some("password"), "input", "test's password:"));
    }

    #[test]
    fn a_rejected_password_is_not_sent_again() {
        let mut password = PasswordAttempt {
            id: Uuid::nil(),
            source: Source::Supplied(Secret::new("local test password".into())),
            sent: false,
        };
        assert!(password.next().is_ok());
        password.sent = true;
        assert!(matches!(
            password.next(),
            Err("上一次密码未通过认证，请重新输入。")
        ));
    }

    #[test]
    fn only_offers_trust_for_a_fingerprinted_first_connection() {
        let prompt = "The authenticity of host 'localhost (127.0.0.1)' can't be established.\nED25519 key fingerprint is SHA256:0123456789012345678901234567890123456789012.\nAre you sure you want to continue connecting (yes/no/[fingerprint])?";
        assert!(
            matches!(host_key(prompt), Some(PromptKind::HostKey { algorithm, .. }) if algorithm == "ED25519")
        );
        assert!(host_key("Are you sure you want to continue connecting (yes/no)?").is_none());
        assert!(host_key(&prompt.replace("9012.", "9012;.")).is_none());
    }
}
