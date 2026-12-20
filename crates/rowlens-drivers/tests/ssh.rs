//! SSH tunnel tests against an in-process SSH server (always run), plus
//! PostgreSQL / MySQL through the tunnel when the test databases are set.

mod common;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use rowlens_core::{ConnectionConfig, Error, SshAuth, SshConfig, Value};
use rowlens_drivers::ssh::{Tunnel, TunnelOptions};
use russh::server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, keys};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// Throwaway keys generated for these tests only.
const HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACB1KH0ka0QTcCguzMuajkZ8K0l+VoTnAaS2Ie5NZI2xtAAAAJj7lyKI+5ci
iAAAAAtzc2gtZWQyNTUxOQAAACB1KH0ka0QTcCguzMuajkZ8K0l+VoTnAaS2Ie5NZI2xtA
AAAEDnLg8MUYtBpFC8TXn4PcOvT+be2xRBTBwzpyPWDfZ97nUofSRrRBNwKC7My5qORnwr
SX5WhOcBpLYh7k1kjbG0AAAAEHRhYnVsYS10ZXN0LWhvc3QBAgMEBQ==
-----END OPENSSH PRIVATE KEY-----
";
/// Encrypted with the passphrase `test-pass`.
const CLIENT_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0AAAAGAAAABB4KB3mul
gxMttCymqzJ+XyAAAAGAAAAAEAAAAzAAAAC3NzaC1lZDI1NTE5AAAAIB9KSD3MFFZL5Dgp
C0+0GES8UlGgbuEcp2FIiZHNnZBBAAAAoF0uJYMwaJHLCZu8mGQhTvfn4s/2t8KSRCTzEG
x3KjsBec3B/NB4asiIDpLB2ixn2xSAJ/hYDIoKeyfKM1YVWojHkd73tUbLtLcLILRoQtcs
3JYuMRCut2llvSBGef5R+VhyvBb3sDsMUTaAHWTAwcn4Z/U9WKghqIFDLDEjTEPeAFYtgF
aSwjWp8Ml8GNLLfhUswbdKxgCVBvZcC3PV87s=
-----END OPENSSH PRIVATE KEY-----
";
const CLIENT_PUB: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIB9KSD3MFFZL5DgpC0+0GES8UlGgbuEcp2FIiZHNnZBB";

/// Counts the `direct-tcpip` channels it was asked to open.
#[derive(Clone, Default)]
struct TestServer {
    forwards: Arc<AtomicUsize>,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "tunnel" && password == "secret" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let allowed = keys::parse_public_key_base64(CLIENT_PUB).unwrap();
        Ok(if user == "tunnel" && *key.public_key == allowed {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.forwards.fetch_add(1, Ordering::SeqCst);
        match TcpStream::connect((host, port as u16)).await {
            Ok(mut target) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut target).await;
                });
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// Start the SSH server on a random local port.
async fn start_ssh_server() -> u16 {
    start_counting_ssh_server().await.0
}

/// Like [`start_ssh_server`], also returning how many channels it has forwarded.
async fn start_counting_ssh_server() -> (u16, Arc<AtomicUsize>) {
    let config = Arc::new(server::Config {
        keys: vec![keys::decode_secret_key(HOST_KEY, None).unwrap()],
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = TestServer::default();
    let forwards = server.forwards.clone();
    tokio::spawn(async move {
        let mut server = server;
        let _ = server.run_on_socket(config, &listener).await;
    });
    (port, forwards)
}

/// A TCP server that echoes what it receives.
async fn start_echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = socket.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

fn ssh_config(port: u16, auth: SshAuth, secret: Option<&str>) -> SshConfig {
    SshConfig {
        host: "127.0.0.1".into(),
        port,
        user: "tunnel".into(),
        auth,
        key_path: None,
        secret: secret.map(Into::into),
        jumps: Vec::new(),
    }
}

fn options(known_hosts: &Path) -> TunnelOptions {
    TunnelOptions {
        known_hosts: Some(known_hosts.to_owned()),
        use_user_known_hosts: false,
        trust_new_hosts: true,
        connect_timeout: Duration::from_secs(5),
    }
}

async fn echo_through(tunnel: &Tunnel, message: &[u8]) -> Vec<u8> {
    let mut socket = TcpStream::connect(tunnel.local_addr()).await.unwrap();
    socket.write_all(message).await.unwrap();
    let mut buf = vec![0; message.len()];
    socket.read_exact(&mut buf).await.unwrap();
    buf
}

fn connect_error(result: Result<Tunnel, Error>) -> String {
    match result {
        Err(Error::Connect(message)) => message,
        Err(e) => panic!("expected a connect error, got {e:?}"),
        Ok(_) => panic!("expected an error"),
    }
}

#[tokio::test]
async fn password_auth_forwards_and_learns_the_host_key() {
    let ssh_port = start_ssh_server().await;
    let echo_port = start_echo_server().await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");
    let ssh = ssh_config(ssh_port, SshAuth::Password, Some("secret"));

    let tunnel = Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts))
        .await
        .unwrap();
    assert!(tunnel.local_addr().ip().is_loopback());
    let fingerprint = tunnel.new_host_key().expect("first visit").to_owned();
    assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
    assert_eq!(echo_through(&tunnel, b"hello").await, b"hello");
    // Several sockets share the session.
    let (a, b) = tokio::join!(
        echo_through(&tunnel, b"first"),
        echo_through(&tunnel, b"second")
    );
    assert_eq!(
        (a.as_slice(), b.as_slice()),
        (&b"first"[..], &b"second"[..])
    );
    assert!(!tunnel.is_closed());
    drop(tunnel);

    // Second visit: the key is known now.
    assert!(
        std::fs::read_to_string(&known_hosts)
            .unwrap()
            .contains("ssh-ed25519")
    );
    let again = Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts))
        .await
        .unwrap();
    assert_eq!(again.new_host_key(), None);

    let wrong = ssh_config(ssh_port, SshAuth::Password, Some("nope"));
    let message =
        connect_error(Tunnel::open(&wrong, "127.0.0.1", echo_port, &options(&known_hosts)).await);
    assert!(message.contains("authentication failed"), "{message}");
}

#[tokio::test]
async fn encrypted_key_file_auth() {
    let ssh_port = start_ssh_server().await;
    let echo_port = start_echo_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY).unwrap();
    let known_hosts = dir.path().join("known_hosts");

    let mut ssh = ssh_config(ssh_port, SshAuth::Key, Some("test-pass"));
    ssh.key_path = Some(key_path.clone());
    let tunnel = Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts))
        .await
        .unwrap();
    assert_eq!(echo_through(&tunnel, b"key").await, b"key");

    ssh.secret = None;
    let message =
        connect_error(Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts)).await);
    assert!(message.contains("passphrase"), "{message}");

    ssh.key_path = Some(dir.path().join("missing"));
    assert!(matches!(
        Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts)).await,
        Err(Error::Config(_))
    ));
}

#[tokio::test]
async fn changed_host_key_is_rejected() {
    let ssh_port = start_ssh_server().await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");
    // Record a different key for this host and port.
    let other = keys::parse_public_key_base64(CLIENT_PUB).unwrap();
    keys::known_hosts::learn_known_hosts_path("127.0.0.1", ssh_port, &other, &known_hosts).unwrap();

    let ssh = ssh_config(ssh_port, SshAuth::Password, Some("secret"));
    // Same algorithm (ed25519) but another key: a changed host key.
    let message = connect_error(Tunnel::open(&ssh, "127.0.0.1", 1, &options(&known_hosts)).await);
    assert!(message.contains("CHANGED"), "{message}");

    // Without a Rowlens known_hosts file, unknown hosts are refused.
    let strict = TunnelOptions {
        known_hosts: None,
        use_user_known_hosts: false,
        trust_new_hosts: true,
        connect_timeout: Duration::from_secs(5),
    };
    let message = connect_error(Tunnel::open(&ssh, "127.0.0.1", 1, &strict).await);
    assert!(message.contains("unknown SSH host"), "{message}");
    // Trusting new hosts turned off: refused even with a Rowlens file.
    let no_tofu = TunnelOptions {
        known_hosts: Some(dir.path().join("empty_known_hosts")),
        trust_new_hosts: false,
        ..options(&known_hosts)
    };
    let message = connect_error(Tunnel::open(&ssh, "127.0.0.1", 1, &no_tofu).await);
    assert!(message.contains("turned off"), "{message}");
}

#[tokio::test]
async fn unreachable_ssh_server() {
    let dir = tempfile::tempdir().unwrap();
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let ssh = ssh_config(port, SshAuth::Password, Some("secret"));
    let message =
        connect_error(Tunnel::open(&ssh, "127.0.0.1", 1, &options(&dir.path().join("kh"))).await);
    assert!(message.starts_with("SSH tunnel@127.0.0.1"), "{message}");
}

/// Connect to a database URL through the in-process SSH server.
async fn database_through_tunnel(url_var: &str) {
    let Ok(url) = std::env::var(url_var) else {
        eprintln!("{url_var} not set; skipping");
        return;
    };
    let ssh_port = start_ssh_server().await;
    let dir = tempfile::tempdir().unwrap();
    let config = ConnectionConfig::from_url(&url).unwrap();
    let ssh = ssh_config(ssh_port, SshAuth::Password, Some("secret"));
    let tunnel = Arc::new(
        Tunnel::open(
            &ssh,
            &config.host,
            config.port_or_default().unwrap(),
            &options(&dir.path().join("kh")),
        )
        .await
        .unwrap(),
    );
    let conn = rowlens_drivers::connect(&config, Some(tunnel.clone()))
        .await
        .unwrap();
    assert_eq!(scalar(&*conn, "SELECT 1 + 1").await, Value::Int(2));
    // The connection keeps the tunnel alive on its own.
    drop(tunnel);
    assert_eq!(scalar(&*conn, "SELECT 40 + 2").await, Value::Int(42));
    assert!(!conn.list_schemas().await.unwrap().is_empty());

    // Every Connection method reaches the real connection, including the
    // ones with trait defaults (a missing forward would silently fall back
    // to "unsupported" / empty results).
    let prefix = if url_var.contains("PG") {
        "tdrv_ssh_pg"
    } else {
        "tdrv_ssh_my"
    };
    check_params(&*conn, prefix).await;
    check_foreign_keys(&*conn, prefix).await;
    assert!(conn.current_database().await.unwrap().is_some());
}

#[tokio::test]
async fn postgres_through_tunnel() {
    database_through_tunnel("ROWLENS_TEST_PG_URL").await;
}

#[tokio::test]
async fn mysql_through_tunnel() {
    database_through_tunnel("ROWLENS_TEST_MYSQL_URL").await;
}

#[tokio::test]
async fn a_jump_host_carries_the_session_to_the_bastion() {
    let (jump_port, jump_forwards) = start_counting_ssh_server().await;
    let (bastion_port, bastion_forwards) = start_counting_ssh_server().await;
    let echo_port = start_echo_server().await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");

    let mut ssh = ssh_config(bastion_port, SshAuth::Password, Some("secret"));
    // No secret of its own: it signs in like the bastion, with its password.
    ssh.jumps = vec![ssh_config(jump_port, SshAuth::Password, None)];

    let tunnel = Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts))
        .await
        .unwrap();
    assert_eq!(echo_through(&tunnel, b"via a jump").await, b"via a jump");
    // The bastion was reached through the jump host, the database through the bastion.
    assert_eq!(jump_forwards.load(Ordering::SeqCst), 1, "bastion via jump");
    assert_eq!(
        bastion_forwards.load(Ordering::SeqCst),
        1,
        "echo via bastion"
    );
    // Both hosts were new: both fingerprints are reported.
    let learned = tunnel.new_host_key().expect("first visit");
    assert_eq!(learned.matches("SHA256:").count(), 2, "{learned}");
    assert!(
        tunnel.ssh_target().contains(" → "),
        "{}",
        tunnel.ssh_target()
    );
    assert!(!tunnel.is_closed());
}

#[tokio::test]
async fn several_jump_hosts_are_chained_in_order() {
    let (first, first_forwards) = start_counting_ssh_server().await;
    let (second, second_forwards) = start_counting_ssh_server().await;
    let (bastion, bastion_forwards) = start_counting_ssh_server().await;
    let echo_port = start_echo_server().await;
    let dir = tempfile::tempdir().unwrap();

    let mut ssh = ssh_config(bastion, SshAuth::Password, Some("secret"));
    ssh.jumps = vec![
        ssh_config(first, SshAuth::Password, None),
        ssh_config(second, SshAuth::Password, None),
    ];
    let tunnel = Tunnel::open(
        &ssh,
        "127.0.0.1",
        echo_port,
        &options(&dir.path().join("known_hosts")),
    )
    .await
    .unwrap();
    assert_eq!(echo_through(&tunnel, b"two hops").await, b"two hops");
    let counts =
        [&first_forwards, &second_forwards, &bastion_forwards].map(|c| c.load(Ordering::SeqCst));
    assert_eq!(counts, [1, 1, 1], "each host forwards to the next");
}

#[tokio::test]
async fn a_failing_jump_host_is_named_in_the_error() {
    let jump_port = start_ssh_server().await;
    let bastion_port = start_ssh_server().await;
    let echo_port = start_echo_server().await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");

    // The jump host rejects the password it is given (its own, not the bastion's).
    let mut ssh = ssh_config(bastion_port, SshAuth::Password, Some("secret"));
    ssh.jumps = vec![SshConfig {
        secret: Some("wrong".into()),
        ..ssh_config(jump_port, SshAuth::Password, None)
    }];
    let message =
        connect_error(Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts)).await);
    assert!(
        message.contains(&format!("127.0.0.1:{jump_port}")) && message.contains("authentication"),
        "{message}"
    );

    // The jump host works but cannot reach the bastion (nothing listens there).
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut ssh = ssh_config(closed, SshAuth::Password, Some("secret"));
    ssh.jumps = vec![ssh_config(jump_port, SshAuth::Password, None)];
    let message =
        connect_error(Tunnel::open(&ssh, "127.0.0.1", echo_port, &options(&known_hosts)).await);
    assert!(message.contains("refused to reach"), "{message}");
}
