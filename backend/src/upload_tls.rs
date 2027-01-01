//! HTTPS listeners for uploads and the loopback sign-in preview.
//! Check the original TCP peer before negotiating TLS.
use axum::serve::Listener;
use std::{
    env, fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    os::unix::fs::PermissionsExt,
    path::Path,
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
        client::verify_server_name,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
        server::ParsedCertificate,
    },
    server::TlsStream,
};

pub struct TlsListener {
    tcp: TcpListener,
    peers: Vec<Ipv4Addr>,
    tls: TlsAcceptor,
}

fn private(value: &str) -> Option<Ipv4Addr> {
    let addr: Ipv4Addr = value.parse().ok()?;
    (addr.is_private() || addr.is_loopback()).then_some(addr)
}

fn tls_config(chain: &Path, key: &Path, name: Option<ServerName<'_>>) -> Option<ServerConfig> {
    let meta = fs::symlink_metadata(key).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return None;
    }
    let certificates = CertificateDer::pem_file_iter(chain)
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if let Some(name) = name {
        let leaf = ParsedCertificate::try_from(certificates.first()?).ok()?;
        verify_server_name(&leaf, &name).ok()?;
    }
    let key = PrivateKeyDer::from_pem_file(key).ok()?;
    ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .ok()
}

pub async fn listen() -> Result<TlsListener, &'static str> {
    // The host address is applied by Compose, outside the container.
    let address = |name| {
        env::var(name)
            .ok()
            .and_then(|v| private(&v))
            .ok_or("Expected private IPv4 addresses for upload host and phone")
    };
    address("HINDSIGHT_UPLOAD_BIND")?;
    let peer = address("HINDSIGHT_UPLOAD_PEER")?;
    let config = tls_config(Path::new("/run/chain.pem"), Path::new("/run/key.pem"), None)
        .ok_or("Invalid upload certificate or private key")?;
    let tcp = TcpListener::bind(("0.0.0.0", 3443))
        .await
        .map_err(|_| "Cannot bind HTTPS uploads")?;
    Ok(TlsListener {
        tcp,
        peers: vec![peer],
        tls: TlsAcceptor::from(Arc::new(config)),
    })
}

pub async fn listen_preview(chain: &Path, key: &Path) -> Result<TlsListener, &'static str> {
    let loopback = Ipv4Addr::LOCALHOST;
    let config = tls_config(chain, key, Some(ServerName::from(IpAddr::V4(loopback))))
        .ok_or("Invalid sign-in preview certificate or private key")?;
    let tcp = TcpListener::bind((loopback, 0))
        .await
        .map_err(|_| "Cannot bind sign-in preview")?;
    Ok(TlsListener {
        tcp,
        peers: vec![loopback],
        tls: TlsAcceptor::from(Arc::new(config)),
    })
}

pub async fn listen_pilot(
    browser_address: &str,
    upload_port: &str,
    peer_addresses: &str,
    chain: &Path,
    key: &Path,
) -> Result<(TlsListener, TlsListener), &'static str> {
    let bind: SocketAddrV4 = browser_address
        .parse()
        .map_err(|_| "Use an explicit private IPv4 and port")?;
    let host = private(&bind.ip().to_string()).ok_or("Use an explicit private IPv4 and port")?;
    let port: u16 = upload_port
        .parse()
        .map_err(|_| "Invalid pilot upload port")?;
    let peers = peer_addresses
        .split(',')
        .map(private)
        .collect::<Option<Vec<_>>>()
        .filter(|peers| {
            peers.len() <= 16 && peers.iter().all(|p| p.is_loopback() == host.is_loopback())
        })
        .ok_or("List up to 16 permitted IPv4 peers on the selected network")?;
    let config = tls_config(chain, key, Some(ServerName::from(IpAddr::V4(host))))
        .ok_or("Invalid pilot certificate or private key for the selected IP address")?;
    let tls = TlsAcceptor::from(Arc::new(config));
    let browser = TcpListener::bind(bind)
        .await
        .map_err(|_| "Cannot bind pilot journal")?;
    let upload = TcpListener::bind((host, port))
        .await
        .map_err(|_| "Cannot bind pilot uploads")?;
    Ok((
        TlsListener {
            tcp: browser,
            peers: peers.clone(),
            tls: tls.clone(),
        },
        TlsListener {
            tcp: upload,
            peers,
            tls,
        },
    ))
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (socket, addr) = Listener::accept(&mut self.tcp).await;
            if !matches!(addr.ip(), IpAddr::V4(peer) if self.peers.contains(&peer)) {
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
