use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::ProxyKind;
use crate::system::credentials::{Secret, Source};

pub(super) struct SecretServer {
    _keep_alive: mpsc::Sender<()>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SecretAccess {
    port: u16,
    token: String,
}

impl SecretServer {
    pub(super) fn start(source: Source) -> io::Result<(Self, SecretAccess)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let access = SecretAccess {
            port: listener.local_addr()?.port(),
            token: Uuid::new_v4().to_string(),
        };
        let token = access.token.clone();
        let (keep_alive, stop) = mpsc::channel();
        thread::Builder::new()
            .name("oshell-proxy-secret".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    stop.recv_timeout(Duration::from_millis(30))
                {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let mut request = [0; 36];
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                            if stream.read_exact(&mut request).is_ok()
                                && request == token.as_bytes()
                            {
                                match source.resolve() {
                                    Ok(secret) => {
                                        let _ = stream.write_all(&[1]);
                                        if let Some(secret) = secret {
                                            let _ = stream.write_all(secret.expose().as_bytes());
                                        }
                                    }
                                    Err(_) => {
                                        let _ = stream.write_all(&[0]);
                                    }
                                }
                                break;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                        Err(_) => break,
                    }
                }
            })?;
        Ok((
            Self {
                _keep_alive: keep_alive,
            },
            access,
        ))
    }
}

impl SecretAccess {
    fn read(&self) -> io::Result<Secret> {
        let mut stream = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            Duration::from_secs(2),
        )?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(self.token.as_bytes())?;
        let mut status = [0];
        stream.read_exact(&mut status)?;
        if status != [1] {
            return Err(failure("无法读取代理密码。"));
        }
        let mut value = Zeroizing::new(String::new());
        stream.take(1023).read_to_string(&mut value)?;
        let secret = Secret::new(std::mem::take(&mut *value));
        if !secret.valid() {
            return Err(failure("代理密码无效。"));
        }
        Ok(secret)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Transport {
    pub(super) kind: ProxyKind,
    pub(super) address: String,
    pub(super) port: u16,
    pub(super) user: String,
    pub(super) target: String,
    pub(super) target_port: u16,
    pub(super) timeout: u32,
    pub(super) trace: PathBuf,
    pub(super) credential: SecretAccess,
}

impl Transport {
    pub(super) fn run(self) -> io::Result<()> {
        let socket = self.connect().inspect_err(|error| {
            let _ = std::fs::write(&self.trace, format!("代理连接失败。{error}"));
        })?;
        let mut writer = socket.try_clone()?;
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut writer);
            let _ = writer.shutdown(Shutdown::Both);
        });
        let mut reader = &socket;
        let mut stdout = io::stdout().lock();
        let mut buffer = [0; 16 * 1024];
        loop {
            let length = reader.read(&mut buffer)?;
            if length == 0 {
                return Ok(());
            }
            stdout.write_all(&buffer[..length])?;
            stdout.flush()?;
        }
    }

    fn connect(&self) -> io::Result<TcpStream> {
        let timeout = Duration::from_secs(u64::from(self.timeout));
        let mut result = Err(failure("找不到代理地址。"));
        let deadline = std::time::Instant::now() + timeout;
        for address in (self.address.as_str(), self.port).to_socket_addrs()? {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            result = TcpStream::connect_timeout(&address, remaining);
            if result.is_ok() {
                break;
            }
        }
        let mut stream = result?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let secret = self.credential.read()?;
        match self.kind {
            ProxyKind::Socks5 => socks5(
                &mut stream,
                &self.target,
                self.target_port,
                &self.user,
                secret.expose(),
            )?,
            ProxyKind::Http => http_connect(
                &mut stream,
                &self.target,
                self.target_port,
                &self.user,
                secret.expose(),
            )?,
        }
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(stream)
    }
}

fn socks5(
    stream: &mut impl ReadWrite,
    host: &str,
    port: u16,
    user: &str,
    password: &str,
) -> io::Result<()> {
    let authenticated = !user.is_empty() || !password.is_empty();
    stream.write_all(&[5, 1, if authenticated { 2 } else { 0 }])?;
    let mut reply = [0; 2];
    stream.read_exact(&mut reply)?;
    match reply {
        [5, 0] if !authenticated => {}
        [5, 2] if authenticated => {
            let mut request = Zeroizing::new(vec![1, wire_len(user)?]);
            request.extend_from_slice(user.as_bytes());
            request.push(wire_len(password)?);
            request.extend_from_slice(password.as_bytes());
            stream.write_all(&request)?;
            stream.read_exact(&mut reply)?;
            if reply != [1, 0] {
                return Err(failure("SOCKS5 代理认证失败。"));
            }
        }
        _ => return Err(failure("SOCKS5 代理拒绝所选的认证方式。")),
    }
    let mut request = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            request.extend([3, wire_len(host)?]);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request)?;
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    if header[..3] != [5, 0, 0] {
        return Err(failure("SOCKS5 代理无法连接目标。"));
    }
    let address_len = match header[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut length = [0];
            stream.read_exact(&mut length)?;
            usize::from(length[0])
        }
        _ => return Err(failure("无效的 SOCKS5 响应。")),
    };
    stream.read_exact(&mut [0; 257][..address_len + 2])
}

fn http_connect(
    stream: &mut impl ReadWrite,
    host: &str,
    port: u16,
    user: &str,
    password: &str,
) -> io::Result<()> {
    let destination = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    write!(
        stream,
        "CONNECT {destination} HTTP/1.1\r\nHost: {destination}\r\n"
    )?;
    if !user.is_empty() || !password.is_empty() {
        let value = Zeroizing::new(format!("{user}:{password}"));
        let value = Zeroizing::new(STANDARD.encode(value.as_bytes()));
        write!(stream, "Proxy-Authorization: Basic {}\r\n", value.as_str())?;
    }
    stream.write_all(b"\r\n")?;
    // Read only the headers. A proxy may send the SSH banner in the same packet.
    let mut response = Vec::new();
    for byte in stream.bytes().take(16 * 1024) {
        response.push(byte?);
        if response.ends_with(b"\r\n\r\n") {
            let first = response
                .split(|&byte| byte == b'\n')
                .next()
                .unwrap_or_default();
            let status = std::str::from_utf8(first).ok().and_then(|line| {
                let mut fields = line.split_ascii_whitespace();
                fields.next()?.starts_with("HTTP/").then_some(())?;
                fields.next()?.parse::<u16>().ok()
            });
            return match status {
                Some(200..=299) => Ok(()),
                Some(407) => Err(failure("HTTP 代理认证失败。")),
                _ => Err(failure("HTTP 代理拒绝建立连接。")),
            };
        }
    }
    Err(failure("HTTP 代理响应不完整。"))
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn wire_len(value: &str) -> io::Result<u8> {
    u8::try_from(value.len()).map_err(|_| failure("SOCKS5 字段不能超过 255 字节。"))
}

fn failure(detail: &str) -> io::Error {
    io::Error::other(detail)
}
