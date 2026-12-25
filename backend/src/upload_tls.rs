//! Only the import router is served here. Docker publishes this port on one
//! private host address. Check the original TCP peer before negotiating TLS.
use axum::serve::Listener;
use std::{
    env, fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::unix::fs::PermissionsExt,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
    server::TlsStream,
};

pub struct UploadListener {
    tcp: TcpListener,
    peer: Ipv4Addr,
    tls: TlsAcceptor,
}

fn private(value: &str) -> Option<Ipv4Addr> {
    let addr: Ipv4Addr = value.parse().ok()?;
    (addr.is_private() || addr.is_loopback()).then_some(addr)
}

fn tls_config(chain: &str, key: &str) -> Option<ServerConfig> {
    let meta = fs::symlink_metadata(key).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return None;
    }
    let certificates = CertificateDer::pem_file_iter(chain)
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let key = PrivateKeyDer::from_pem_file(key).ok()?;
    ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .ok()
}

pub async fn listen() -> Result<UploadListener, &'static str> {
    // The host address is applied by Compose, outside the container.
    let address = |name| {
        env::var(name)
            .ok()
            .and_then(|v| private(&v))
            .ok_or("Expected private IPv4 addresses for upload host and phone")
    };
    address("HINDSIGHT_UPLOAD_BIND")?;
    let peer = address("HINDSIGHT_UPLOAD_PEER")?;
    let config = tls_config("/run/chain.pem", "/run/key.pem")
        .ok_or("Invalid upload certificate or private key")?;
    let tcp = TcpListener::bind(("0.0.0.0", 3443))
        .await
        .map_err(|_| "Cannot bind HTTPS uploads")?;
    Ok(UploadListener {
        tcp,
        peer,
        tls: TlsAcceptor::from(Arc::new(config)),
    })
}

impl Listener for UploadListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (socket, addr) = Listener::accept(&mut self.tcp).await;
            if addr.ip() != IpAddr::V4(self.peer) {
                continue;
            }
            if let Ok(Ok(stream)) = timeout(Duration::from_secs(5), self.tls.accept(socket)).await {
                return (stream, addr);
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.tcp.local_addr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_private_ipv4_or_loopback() {
        for addr in ["127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.0.1"] {
            assert!(private(addr).is_some());
        }
        for addr in [
            "",
            "0.0.0.0",
            "::",
            "::1",
            "192.0.2.1",
            "172.32.0.1",
            "255.255.255.255",
        ] {
            assert!(private(addr).is_none());
        }
    }
}
