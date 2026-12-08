//
// Copyright (c) 2026 ZettaScale Technology
//
// This program and the accompanying materials are made available under the
// terms of the Eclipse Public License 2.0 which is available at
// http://www.eclipse.org/legal/epl-2.0, or the Apache License, Version 2.0
// which is available at https://www.apache.org/licenses/LICENSE-2.0.
//
// SPDX-License-Identifier: EPL-2.0 OR Apache-2.0
//
// Contributors:
//   ZettaScale Zenoh Team, <zenoh@zettascale.tech>
//

#[cfg(all(feature = "uring", target_os = "linux"))]
use std::os::fd::RawFd;
use std::{
    fmt,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use time::OffsetDateTime;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use wtransport::{
    endpoint::{endpoint_side::Server, IncomingSession},
    tls::{rustls, Sha256Digest, WEBTRANSPORT_ALPN},
    ClientConfig, Connection, Endpoint, RecvStream, SendStream, ServerConfig, VarInt,
};
use zenoh_link_commons::{
    get_ip_interface_names,
    quic::{
        get_cert_chain_expiration, get_cert_common_name, get_quic_addr, get_quic_host,
        TlsClientConfig, TlsServerConfig,
    },
    tls::{
        config::{
            TLS_LISTEN_CERTIFICATE_BASE64, TLS_LISTEN_CERTIFICATE_FILE, TLS_LISTEN_CERTIFICATE_RAW,
        },
        expiration::{LinkCertExpirationManager, LinkWithCertExpiration},
    },
    LinkAuthId, LinkManagerUnicastTrait, LinkUnicast, LinkUnicastTrait, ListenersUnicastIP,
    NewLinkChannelSender,
};
use zenoh_protocol::{
    core::{EndPoint, Locator, Priority},
    transport::BatchSize,
};
#[cfg(all(feature = "uring", target_os = "linux"))]
use zenoh_result::bail;
use zenoh_result::{zerror, ZResult};

use crate::{
    cert::{parse_certificate_hashes, SelfSignedCertificate},
    SELF_SIGNED_RENEW_DAYS, WT_ACCEPT_TIMEOUT_MS, WT_DEFAULT_MTU, WT_IDLE_TIMEOUT_MS,
    WT_KEEP_ALIVE_MS, WT_LOCATOR_PREFIX, WT_SERVER_CERTIFICATE_HASH,
};

/*************************************/
/*              LINK                 */
/*************************************/

/// One WebTransport session and the bidirectional stream its client opened.
pub struct LinkUnicastWt {
    connection: Connection,
    send: AsyncMutex<SendStream>,
    recv: AsyncMutex<RecvStream>,
    src_addr: SocketAddr,
    src_locator: Locator,
    dst_locator: Locator,
    auth_identifier: LinkAuthId,
    expiration_manager: Option<LinkCertExpirationManager>,
}

impl LinkUnicastWt {
    fn new(
        connection: Connection,
        (send, recv): (SendStream, RecvStream),
        src_addr: SocketAddr,
        dst_locator: Locator,
        auth_identifier: LinkAuthId,
        expiration_manager: Option<LinkCertExpirationManager>,
    ) -> LinkUnicastWt {
        LinkUnicastWt {
            connection,
            send: AsyncMutex::new(send),
            recv: AsyncMutex::new(recv),
            src_addr,
            src_locator: Locator::new(WT_LOCATOR_PREFIX, src_addr.to_string(), "").unwrap(),
            dst_locator,
            auth_identifier,
            expiration_manager,
        }
    }

    async fn close(&self) -> ZResult<()> {
        tracing::trace!("Closing WebTransport link: {}", self);
        self.connection.close(VarInt::from_u32(0), b"");
        Ok(())
    }
}

#[async_trait]
impl LinkUnicastTrait for LinkUnicastWt {
    async fn close(&self) -> ZResult<()> {
        if let Some(expiration_manager) = &self.expiration_manager {
            if !expiration_manager.set_closing() {
                // expiration_task is closing link, return its returned ZResult to Transport
                return expiration_manager.wait_for_expiration_task().await;
            }
            // cancel the expiration task and close link
            expiration_manager.cancel_expiration_task();
            let res = self.close().await;
            let _ = expiration_manager.wait_for_expiration_task().await;
            return res;
        }
        self.close().await
    }

    async fn write(&self, buffer: &[u8], _priority: Option<Priority>) -> ZResult<usize> {
        self.send.lock().await.write(buffer).await.map_err(|e| {
            let e = zerror!("Write error on WebTransport link {}: {}", self, e);
            tracing::trace!("{}", &e);
            e.into()
        })
    }

    async fn write_all(&self, buffer: &[u8], _priority: Option<Priority>) -> ZResult<()> {
        self.send.lock().await.write_all(buffer).await.map_err(|e| {
            let e = zerror!("Write error on WebTransport link {}: {}", self, e);
            tracing::trace!("{}", &e);
            e.into()
        })
    }

    async fn read(&self, buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<usize> {
        match self.recv.lock().await.read(buffer).await {
            Ok(Some(n)) => Ok(n),
            Ok(None) => {
                let e = zerror!("Read error on WebTransport link {}: stream finished", self);
                tracing::trace!("{}", &e);
                Err(e.into())
            }
            Err(e) => {
                let e = zerror!("Read error on WebTransport link {}: {}", self, e);
                tracing::trace!("{}", &e);
                Err(e.into())
            }
        }
    }

    async fn read_exact(&self, buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<()> {
        self.recv
            .lock()
            .await
            .read_exact(buffer)
            .await
            .map_err(|e| {
                let e = zerror!("Read error on WebTransport link {}: {}", self, e);
                tracing::trace!("{}", &e);
                e.into()
            })
    }

    #[inline(always)]
    fn get_src(&self) -> &Locator {
        &self.src_locator
    }

    #[inline(always)]
    fn get_dst(&self) -> &Locator {
        &self.dst_locator
    }

    #[inline(always)]
    fn get_mtu(&self) -> BatchSize {
        *WT_DEFAULT_MTU
    }

    #[inline(always)]
    fn get_interface_names(&self) -> Vec<String> {
        get_ip_interface_names(&self.src_addr)
    }

    #[inline(always)]
    fn is_reliable(&self) -> bool {
        super::IS_RELIABLE
    }

    #[inline(always)]
    fn is_streamed(&self) -> bool {
        true
    }

    #[inline(always)]
    fn get_auth_id(&self) -> &LinkAuthId {
        &self.auth_identifier
    }

    #[cfg(all(feature = "uring", target_os = "linux"))]
    fn get_fd(&self) -> ZResult<RawFd> {
        bail!("Not supported");
    }
}

#[async_trait]
impl LinkWithCertExpiration for LinkUnicastWt {
    async fn expire(&self) -> ZResult<()> {
        let expiration_manager = self
            .expiration_manager
            .as_ref()
            .expect("expiration_manager should be set");
        if expiration_manager.set_closing() {
            return self.close().await;
        }
        // Transport is already closing the link
        Ok(())
    }
}

impl Drop for LinkUnicastWt {
    fn drop(&mut self) {
        self.connection.close(VarInt::from_u32(0), b"");
    }
}

impl fmt::Display for LinkUnicastWt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} => {}",
            self.src_addr,
            self.connection.remote_address()
        )
    }
}

impl fmt::Debug for LinkUnicastWt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebTransport")
            .field("src", &self.src_addr)
            .field("dst", &self.connection.remote_address())
            .finish()
    }
}

/// Builds a link over an established session, with the auth id and certificate expiration
/// monitoring of the peer's certificate chain (as the QUIC link does).
fn make_link(
    connection: Connection,
    streams: (SendStream, RecvStream),
    src_addr: SocketAddr,
    dst_locator: Locator,
    close_link_on_expiration: bool,
) -> ZResult<Arc<LinkUnicastWt>> {
    let dst_addr = connection.remote_address();
    let auth_id = LinkAuthId::Wt(
        get_cert_common_name(connection.quic_connection())?
            .common_name()
            .map(str::to_string),
    );
    let mut expiration: Option<OffsetDateTime> = None;
    if close_link_on_expiration {
        expiration = get_cert_chain_expiration(connection.quic_connection())?;
        if expiration.is_none() {
            tracing::warn!(
                "Cannot monitor expiration for WebTransport link {} => {}: the peer has no certificate",
                src_addr,
                dst_addr,
            );
        }
    }
    Ok(Arc::<LinkUnicastWt>::new_cyclic(|weak_link| {
        let expiration_manager = expiration.map(|expiration_time| {
            LinkCertExpirationManager::new(
                weak_link.clone(),
                src_addr,
                dst_addr,
                WT_LOCATOR_PREFIX,
                expiration_time,
            )
        });
        LinkUnicastWt::new(
            connection,
            streams,
            src_addr,
            dst_locator,
            auth_id,
            expiration_manager,
        )
    }))
}

/*************************************/
/*            MANAGER                */
/*************************************/

#[derive(Debug)]
pub struct LinkManagerUnicastWt {
    manager: NewLinkChannelSender,
    listeners: ListenersUnicastIP,
}

impl LinkManagerUnicastWt {
    pub fn new(manager: NewLinkChannelSender) -> Self {
        Self {
            manager,
            listeners: ListenersUnicastIP::new(),
        }
    }
}

fn millis(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn server_config(socket: UdpSocket, tls: rustls::ServerConfig) -> ZResult<ServerConfig> {
    Ok(ServerConfig::builder()
        .with_bind_socket(socket)
        .with_custom_tls(tls)
        .keep_alive_interval(Some(millis(*WT_KEEP_ALIVE_MS)))
        .max_idle_timeout(Some(millis(*WT_IDLE_TIMEOUT_MS)))
        .map_err(|e| zerror!("Invalid WebTransport idle timeout: {e}"))?
        .build())
}

fn log_certificate(addr: &SocketAddr, cert: &SelfSignedCertificate) {
    tracing::info!(
        "WebTransport listener {}/{} uses a self-signed certificate valid until {}: SHA-256 {} \
         (WebTransport serverCertificateHashes, or '{}' on a Zenoh endpoint)",
        WT_LOCATOR_PREFIX,
        addr,
        cert.not_after,
        cert.sha256,
        WT_SERVER_CERTIFICATE_HASH,
    );
}

#[async_trait]
impl LinkManagerUnicastTrait for LinkManagerUnicastWt {
    async fn new_link(&self, endpoint: EndPoint) -> ZResult<LinkUnicast> {
        let address = endpoint.address();
        let config = endpoint.config();
        let dst_addr = get_quic_addr(&address).await?;
        let bind_addr = if dst_addr.is_ipv4() {
            SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)
        } else {
            SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), 0)
        };
        let builder = ClientConfig::builder().with_bind_address(bind_addr);
        let (builder, close_link_on_expiration) = match config.get(WT_SERVER_CERTIFICATE_HASH) {
            // Pinned certificate, as browsers do with serverCertificateHashes.
            Some(hashes) => {
                let hashes = parse_certificate_hashes(hashes)?;
                let builder = builder
                    .with_server_certificate_hashes(hashes.into_iter().map(Sha256Digest::from));
                (builder, false)
            }
            None => {
                let mut tls = TlsClientConfig::new(&config, true).await?;
                tls.client_config.alpn_protocols = vec![WEBTRANSPORT_ALPN.to_vec()];
                let builder = builder.with_custom_tls(tls.client_config);
                (builder, tls.tls_close_link_on_expiration)
            }
        };
        let client_config = builder
            .keep_alive_interval(Some(millis(*WT_KEEP_ALIVE_MS)))
            .max_idle_timeout(Some(millis(*WT_IDLE_TIMEOUT_MS)))
            .map_err(|e| zerror!("Invalid WebTransport idle timeout: {e}"))?
            .build();

        let wt_endpoint = Endpoint::client(client_config)
            .map_err(|e| zerror!("Cannot create a WebTransport client for {endpoint}: {e}"))?;
        let url = format!("https://{}/", address.as_str());
        let connection = wt_endpoint
            .connect(&url)
            .await
            .map_err(|e| zerror!("Cannot open a WebTransport session with {url}: {e}"))?;
        let streams = connection
            .open_bi()
            .await
            .map_err(|e| zerror!("Cannot open a WebTransport stream to {url}: {e}"))?
            .await
            .map_err(|e| zerror!("Cannot open a WebTransport stream to {url}: {e}"))?;
        let src_addr = wt_endpoint
            .local_addr()
            .map_err(|e| zerror!("Cannot get the local address of {url}: {e}"))?;

        let link = make_link(
            connection,
            streams,
            src_addr,
            endpoint.into(),
            close_link_on_expiration,
        )?;
        Ok(LinkUnicast::from(link as Arc<dyn LinkUnicastTrait>))
    }

    async fn new_listener(&self, endpoint: EndPoint) -> ZResult<Locator> {
        let address = endpoint.address();
        let config = endpoint.config();
        let addr = get_quic_addr(&address).await?;
        let socket = UdpSocket::bind(addr)
            .map_err(|e| zerror!("Cannot create a WebTransport listener on {addr}: {e}"))?;
        let local_addr = socket
            .local_addr()
            .map_err(|e| zerror!("Cannot create a WebTransport listener on {addr}: {e}"))?;

        let configured = [
            TLS_LISTEN_CERTIFICATE_RAW,
            TLS_LISTEN_CERTIFICATE_FILE,
            TLS_LISTEN_CERTIFICATE_BASE64,
        ]
        .iter()
        .any(|k| config.get(k).is_some());
        let (tls, close_link_on_expiration, renewal) = if configured {
            let mut tls = TlsServerConfig::new(&config, true).await?;
            tls.server_config.alpn_protocols = vec![WEBTRANSPORT_ALPN.to_vec()];
            (tls.server_config, tls.tls_close_link_on_expiration, None)
        } else {
            let names = vec![
                "localhost".to_string(),
                get_quic_host(&address)?.to_string(),
            ];
            let cert = SelfSignedCertificate::generate(&names)?;
            log_certificate(&local_addr, &cert);
            let renewal_socket = socket
                .try_clone()
                .map_err(|e| zerror!("Cannot create a WebTransport listener on {addr}: {e}"))?;
            (cert.tls_config, false, Some((renewal_socket, names)))
        };

        let wt_endpoint = Endpoint::server(server_config(socket, tls)?)
            .map_err(|e| zerror!("Cannot create a WebTransport listener on {addr}: {e}"))?;

        // Update the endpoint locator address
        let endpoint = EndPoint::new(
            endpoint.protocol(),
            local_addr.to_string(),
            endpoint.metadata(),
            endpoint.config(),
        )?;
        let locator = endpoint.to_locator();

        let token = self.listeners.token.child_token();
        let task = accept_task(
            Arc::new(wt_endpoint),
            token.clone(),
            self.manager.clone(),
            local_addr,
            close_link_on_expiration,
            renewal,
        );
        self.listeners
            .add_listener(endpoint, local_addr, task, token)
            .await?;

        Ok(locator)
    }

    async fn del_listener(&self, endpoint: &EndPoint) -> ZResult<()> {
        let addr = get_quic_addr(&endpoint.address()).await?;
        self.listeners.del_listener(addr).await
    }

    async fn get_listeners(&self) -> Vec<EndPoint> {
        self.listeners.get_endpoints()
    }

    /// See [`zenoh_link_commons::ListenersUnicastIP::get_locators`].
    async fn get_locators(&self) -> Vec<Locator> {
        self.listeners.get_locators()
    }

    /// See [`zenoh_link_commons::ListenersUnicastIP::get_locators_noloopback`].
    async fn get_locators_noloopback(&self) -> Vec<Locator> {
        self.listeners.get_locators_noloopback()
    }
}

/*************************************/
/*            LISTENER               */
/*************************************/

async fn accept_task(
    endpoint: Arc<Endpoint<Server>>,
    token: CancellationToken,
    manager: NewLinkChannelSender,
    src_addr: SocketAddr,
    close_link_on_expiration: bool,
    renewal: Option<(UdpSocket, Vec<String>)>,
) -> ZResult<()> {
    if let Some((socket, names)) = renewal {
        zenoh_runtime::ZRuntime::Acceptor.spawn(renew_certificate(
            endpoint.clone(),
            socket,
            names,
            src_addr,
            token.clone(),
        ));
    }
    tracing::trace!("Ready to accept WebTransport sessions on: {:?}", src_addr);

    loop {
        let incoming = tokio::select! {
            incoming = endpoint.accept() => incoming,
            _ = token.cancelled() => break,
        };
        // Each connection completes its handshakes in its own task: a slow or silent client never
        // holds up the others.
        let manager = manager.clone();
        let token = token.clone();
        zenoh_runtime::ZRuntime::Acceptor.spawn(async move {
            let accepted = tokio::select! {
                res = tokio::time::timeout(
                    millis(*WT_ACCEPT_TIMEOUT_MS),
                    accept_link(incoming, src_addr, close_link_on_expiration),
                ) => res,
                _ = token.cancelled() => return,
            };
            match accepted {
                Ok(Ok(link)) => {
                    if let Err(e) = manager.send_async(link).await {
                        tracing::error!("{}-{}: {}", file!(), line!(), e)
                    }
                }
                Ok(Err(e)) => tracing::debug!("WebTransport session refused: {e}"),
                Err(_) => tracing::debug!(
                    "WebTransport session on {src_addr} not established within {} ms",
                    *WT_ACCEPT_TIMEOUT_MS
                ),
            }
        });
    }
    Ok(())
}

/// QUIC, TLS and HTTP/3 handshakes, the session request (any path), then the client's stream.
async fn accept_link(
    incoming: IncomingSession,
    src_addr: SocketAddr,
    close_link_on_expiration: bool,
) -> ZResult<LinkUnicast> {
    let request = incoming
        .await
        .map_err(|e| zerror!("WebTransport handshake failed: {e}"))?;
    let dst_addr = request.remote_address();
    tracing::debug!(
        "WebTransport session request on {:?} from {:?}: {}{} (origin {:?})",
        src_addr,
        dst_addr,
        request.authority(),
        request.path(),
        request.origin(),
    );
    let connection = request
        .accept()
        .await
        .map_err(|e| zerror!("WebTransport session with {dst_addr} failed: {e}"))?;
    let streams = connection
        .accept_bi()
        .await
        .map_err(|e| zerror!("WebTransport session with {dst_addr} opened no stream: {e}"))?;
    let dst_locator = Locator::new(WT_LOCATOR_PREFIX, dst_addr.to_string(), "")?;
    let link = make_link(
        connection,
        streams,
        src_addr,
        dst_locator,
        close_link_on_expiration,
    )?;
    Ok(LinkUnicast::from(link as Arc<dyn LinkUnicastTrait>))
}

/// Replaces a generated certificate before it expires. Established links keep theirs.
async fn renew_certificate(
    endpoint: Arc<Endpoint<Server>>,
    socket: UdpSocket,
    names: Vec<String>,
    addr: SocketAddr,
    token: CancellationToken,
) {
    let every = Duration::from_secs(u64::from(SELF_SIGNED_RENEW_DAYS) * 24 * 3600);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(every) => {}
            _ = token.cancelled() => return,
        }
        let renewed = SelfSignedCertificate::generate(&names).and_then(|cert| {
            let bind = socket
                .try_clone()
                .map_err(|e| zerror!("Cannot reuse the listener socket: {e}"))?;
            // Without rebinding, the bind settings of the configuration are ignored.
            endpoint
                .reload_config(server_config(bind, cert.tls_config.clone())?, false)
                .map_err(|e| zerror!("Cannot reload the listener configuration: {e}"))?;
            Ok(cert)
        });
        match renewed {
            Ok(cert) => log_certificate(&addr, &cert),
            Err(e) => tracing::warn!(
                "Cannot renew the certificate of WebTransport listener {}/{}: {}",
                WT_LOCATOR_PREFIX,
                addr,
                e
            ),
        }
    }
}
