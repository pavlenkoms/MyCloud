use anyhow::{ensure, Context, Result};
use axum::serve::Listener;
use futures_util::{future::BoxFuture, stream::FuturesUnordered, StreamExt};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{
    rustls::{
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
        ServerConfig,
    },
    server::TlsStream,
    TlsAcceptor,
};

pub fn configured() -> Result<Option<TlsAcceptor>> {
    let pair = (
        std::env::var_os("CLOUD_TLS_CERT"),
        std::env::var_os("CLOUD_TLS_KEY"),
    );
    let (cert, key) = match pair {
        (None, None) => return Ok(None),
        (Some(c), Some(k)) => (c, k),
        _ => anyhow::bail!("set both CLOUD_TLS_CERT and CLOUD_TLS_KEY"),
    };
    let chain = CertificateDer::pem_file_iter(cert)?.collect::<std::result::Result<Vec<_>, _>>()?;
    ensure!(!chain.is_empty(), "empty TLS certificate chain");
    let key = PrivateKeyDer::from_pem_file(key).context("read TLS private key")?;
    // Use the workspace's existing ring provider for standalone development TLS.
    #[allow(deprecated)]
    let config = ServerConfig::builder_with_provider(
        tokio_rustls::rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(chain, key)?;
    Ok(Some(TlsAcceptor::from(Arc::new(config))))
}

type Accepted = (TlsStream<TcpStream>, SocketAddr);
pub struct Https {
    socket: TcpListener,
    tls: TlsAcceptor,
    handshakes: FuturesUnordered<BoxFuture<'static, Option<Accepted>>>,
}
impl Https {
    pub fn new(socket: TcpListener, tls: TlsAcceptor) -> Self {
        Self {
            socket,
            tls,
            handshakes: Default::default(),
        }
    }
}
impl Listener for Https {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;
    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }
    async fn accept(&mut self) -> Accepted {
        loop {
            tokio::select! {
                result=self.handshakes.next(),if !self.handshakes.is_empty()=>{
                    if let Some(Some(pair))=result{return pair;}
                }
                (stream,peer)=Listener::accept(&mut self.socket),if self.handshakes.len()<64=>{
                    let tls=self.tls.clone();
                    self.handshakes.push(Box::pin(async move {
                        let socket=tokio::time::timeout(Duration::from_secs(8),tls.accept(stream)).await.ok()?.ok()?;
                        Some((socket,peer))
                    }));
                }
            }
        }
    }
}

pub async fn secure_cookies(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut res = next.run(req).await;
    for (name, cookie) in res.headers_mut().iter_mut() {
        if name != axum::http::header::SET_COOKIE {
            continue;
        }
        if let Ok(value) = cookie.to_str() {
            if !value
                .split(';')
                .any(|s| s.trim().eq_ignore_ascii_case("secure"))
            {
                if let Ok(secure) = format!("{value}; Secure").parse() {
                    *cookie = secure
                }
            }
        }
    }
    res
}
