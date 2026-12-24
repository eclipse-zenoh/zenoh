//
// Copyright (c) 2023 ZettaScale Technology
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
use std::{borrow::Borrow, cell::UnsafeCell, fmt, net::SocketAddr, sync::Arc, time::Duration};
#[cfg(unix)]
use std::{
    io::Write,
    mem::ManuallyDrop,
    os::fd::{AsRawFd, FromRawFd, RawFd},
};

use async_trait::async_trait;
#[cfg(unix)]
use tokio::io::{unix::AsyncFd, Interest};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;
use zenoh_link_commons::{
    get_ip_interface_names,
    tcp::{get_tcp_addrs, TcpSocketConfig},
    LinkAuthId, LinkManagerUnicastTrait, LinkUnicast, LinkUnicastTrait, ListenersUnicastIP,
    NewLinkChannelSender, BIND_INTERFACE, BIND_SOCKET,
};
use zenoh_protocol::{
    core::{EndPoint, Locator, Priority},
    transport::BatchSize,
};
use zenoh_result::{bail, zerror, Error as ZError, ZResult};

use crate::{utils::TcpLinkConfig, TCP_ACCEPT_THROTTLE_TIME, TCP_DEFAULT_MTU, TCP_LOCATOR_PREFIX};

pub struct LinkUnicastTcp {
    // Declared before `socket` so that it is dropped first: it refers to its descriptor
    #[cfg(unix)]
    writer: Option<AsyncFd<SocketWriter>>,
    // The underlying socket, see `LinkUnicastTcp::new`
    socket: UnsafeCell<TcpStream>,
    // The source socket address of this link (address used on the local host)
    src_addr: SocketAddr,
    src_locator: Locator,
    // The destination socket address of this link (address used on the remote host)
    dst_addr: SocketAddr,
    dst_locator: Locator,
    // The computed mtu
    mtu: BatchSize,
}

unsafe impl Sync for LinkUnicastTcp {}

/// The socket of a `LinkUnicastTcp` for writing. It does not own the descriptor.
#[cfg(unix)]
struct SocketWriter(ManuallyDrop<std::net::TcpStream>);

#[cfg(unix)]
impl AsRawFd for SocketWriter {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// The runtime whose workers run the tasks spawned on `zrt`.
fn handed_over(zrt: zenoh_runtime::ZRuntime) -> zenoh_runtime::ZRuntime {
    let param: &zenoh_runtime::RuntimeParam = zrt.borrow();
    param.handover.unwrap_or(zrt)
}

impl LinkUnicastTcp {
    /// Builds a link on `socket` and registers the socket with the I/O drivers of the
    /// runtimes whose tasks use it.
    ///
    /// A socket is driven by the runtime it is created in: the Net runtime for an outgoing
    /// connection, the Acceptor runtime for an incoming one. Those runtimes have a single
    /// worker by default, and that worker also runs code that blocks: it sends the
    /// declarations of the session to a new transport, and it runs tasks that publish and
    /// therefore wait for the routing tables. While it is blocked nobody delivers the
    /// readiness events of the socket, so the TX task of the link never learns that the
    /// socket is writable again, and whoever holds the routing tables while pushing to
    /// that link is stuck until `wait_before_close` expires.
    ///
    /// On Unix, when the RX and TX runtimes are distinct, as by default, the socket is
    /// registered with the RX runtime, whose task reads the link, and once more, for
    /// writability only, with the TX runtime, whose task writes it. A readiness event then
    /// wakes a worker of the runtime that runs the waiting task, not a worker of another
    /// runtime that hands the task over. Reading does not depend on the TX workers, and
    /// writing does not depend on the RX workers, which run callbacks and routing that may
    /// block. The reads of the link establishment, which run on the Acceptor or Net runtime,
    /// depend on the RX workers then.
    ///
    /// Otherwise the socket is registered with the TX runtime only: tokio has no `AsyncFd`
    /// on other platforms, and the I/O driver of one runtime cannot hold two registrations
    /// of a socket. The workers of the TX runtime only run TX tasks, unless it is handed
    /// over to another runtime. A TX task can still block its worker: when its link is
    /// closed while senders wait for a batch of that link, it waits for them. That stops
    /// every TX task already, and with this registration the readiness events of the TCP
    /// links as well.
    fn new(
        socket: TcpStream,
        src_addr: SocketAddr,
        dst_addr: SocketAddr,
    ) -> std::io::Result<LinkUnicastTcp> {
        let split = cfg!(unix)
            && handed_over(zenoh_runtime::ZRuntime::RX) != handed_over(zenoh_runtime::ZRuntime::TX);
        let socket = socket.into_std()?;
        let socket = {
            let _guard = if split {
                zenoh_runtime::ZRuntime::RX.enter()
            } else {
                zenoh_runtime::ZRuntime::TX.enter()
            };
            TcpStream::from_std(socket)?
        };
        #[cfg(unix)]
        let writer = if split {
            // SAFETY: the descriptor stays open while `writer` exists: `socket` owns it and
            // is dropped after `writer`. `ManuallyDrop` keeps `writer` from closing it.
            let writer = SocketWriter(ManuallyDrop::new(unsafe {
                std::net::TcpStream::from_raw_fd(socket.as_raw_fd())
            }));
            let _guard = zenoh_runtime::ZRuntime::TX.enter();
            Some(AsyncFd::with_interest(writer, Interest::WRITABLE)?)
        } else {
            None
        };

        // Set the TCP nodelay option
        if let Err(err) = socket.set_nodelay(true) {
            tracing::warn!(
                "Unable to set NODEALY option on TCP link {} => {}: {}",
                src_addr,
                dst_addr,
                err
            );
        }

        // SO_LINGER is deliberately left unset. With linger enabled, the final close(2) of
        // the socket, run by whichever task drops the link (possibly a runtime worker),
        // blocks until the peer acknowledges our FIN or the timeout expires; meanwhile no
        // other link served by that worker is read. Without linger, close(2) returns at
        // once and the kernel still sends any queued data and the FIN in the background.
        // See https://github.com/eclipse-zenoh/zenoh/issues/1101.

        // Compute the MTU
        // See IETF RFC6691: https://datatracker.ietf.org/doc/rfc6691/
        let header = match src_addr.ip() {
            std::net::IpAddr::V4(_) => 40,
            std::net::IpAddr::V6(_) => 60,
        };
        #[allow(unused_mut)] // mut is not needed when target_family != unix
        let mut mtu = *TCP_DEFAULT_MTU - header;

        // target limitation of socket2: https://docs.rs/socket2/latest/src/socket2/sys/unix.rs.html#1544
        #[cfg(target_family = "unix")]
        {
            let socket = socket2::SockRef::from(&socket);
            // Get the MSS and divide it by 2 to ensure we can at least fill half the MSS
            let mss = socket.mss().unwrap_or(mtu as u32) / 2;
            // Compute largest multiple of TCP MSS that is smaller of default MTU
            let mut tgt = mss;
            while (tgt + mss) < mtu as u32 {
                tgt += mss;
            }
            mtu = (mtu as u32).min(tgt) as BatchSize;
        }

        // Build the Tcp object
        Ok(LinkUnicastTcp {
            #[cfg(unix)]
            writer,
            socket: UnsafeCell::new(socket),
            src_addr,
            src_locator: Locator::new(TCP_LOCATOR_PREFIX, src_addr.to_string(), "").unwrap(),
            dst_addr,
            dst_locator: Locator::new(TCP_LOCATOR_PREFIX, dst_addr.to_string(), "").unwrap(),
            mtu,
        })
    }

    #[allow(clippy::mut_from_ref)]
    fn get_mut_socket(&self) -> &mut TcpStream {
        unsafe { &mut *self.socket.get() }
    }

    async fn write_socket(&self, buffer: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        if let Some(writer) = &self.writer {
            return writer
                .async_io(Interest::WRITABLE, |writer| (&*writer.0).write(buffer))
                .await;
        }
        self.get_mut_socket().write(buffer).await
    }
}

#[async_trait]
impl LinkUnicastTrait for LinkUnicastTcp {
    async fn close(&self) -> ZResult<()> {
        tracing::trace!("Closing TCP link: {}", self);
        // Close the underlying TCP socket
        self.get_mut_socket().shutdown().await.map_err(|e| {
            let e = zerror!("TCP link shutdown {}: {:?}", self, e);
            tracing::trace!("{}", e);
            e.into()
        })
    }

    async fn write(&self, buffer: &[u8], _priority: Option<Priority>) -> ZResult<usize> {
        self.write_socket(buffer).await.map_err(|e| {
            let e = zerror!("Write error on TCP link {}: {}", self, e);
            tracing::trace!("{}", e);
            e.into()
        })
    }

    async fn write_all(&self, mut buffer: &[u8], _priority: Option<Priority>) -> ZResult<()> {
        while !buffer.is_empty() {
            let e = match self.write_socket(buffer).await {
                Ok(0) => std::io::ErrorKind::WriteZero.into(),
                Ok(n) => {
                    buffer = &buffer[n..];
                    continue;
                }
                Err(e) => e,
            };
            let e = zerror!("Write error on TCP link {}: {}", self, e);
            tracing::trace!("{}", e);
            return Err(e.into());
        }
        Ok(())
    }

    async fn read(&self, buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<usize> {
        self.get_mut_socket().read(buffer).await.map_err(|e| {
            let e = zerror!("Read error on TCP link {}: {}", self, e);
            tracing::trace!("{}", e);
            e.into()
        })
    }

    async fn read_exact(&self, buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<()> {
        let _ = self
            .get_mut_socket()
            .read_exact(buffer)
            .await
            .map_err(|e| {
                let e = zerror!("Read error on TCP link {}: {}", self, e);
                tracing::trace!("{}", e);
                e
            })?;
        Ok(())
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
        self.mtu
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
        &LinkAuthId::Tcp
    }

    #[cfg(all(feature = "uring", target_os = "linux"))]
    fn get_fd(&self) -> ZResult<RawFd> {
        match unsafe { &*self.socket.get() }.as_raw_fd() {
            fd if fd < 0 => bail!("FD unavailable"),
            fd => Ok(fd),
        }
    }
}

// // WARN: This sometimes causes timeout in routing test
// // WARN assume the drop of TcpStream would clean itself
// // https://docs.rs/tokio/latest/tokio/net/struct.TcpStream.html#method.into_split
// impl Drop for LinkUnicastTcp {
//     fn drop(&mut self) {
//         // Close the underlying TCP socket
//         zenoh_runtime::ZRuntime::Acceptor.block_in_place(async {
//             let _ = self.get_mut_socket().shutdown().await;
//         });
//     }
// }

impl fmt::Display for LinkUnicastTcp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} => {}", self.src_addr, self.dst_addr)?;
        Ok(())
    }
}

impl fmt::Debug for LinkUnicastTcp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tcp")
            .field("src", &self.src_addr)
            .field("dst", &self.dst_addr)
            .field("mtu", &self.get_mtu())
            .finish()
    }
}

pub struct LinkManagerUnicastTcp {
    manager: NewLinkChannelSender,
    listeners: ListenersUnicastIP,
}

impl fmt::Debug for LinkManagerUnicastTcp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkManagerUnicastTcp")
            .field("manager", &self.manager)
            .field("listeners", &self.listeners)
            .finish()
    }
}

impl LinkManagerUnicastTcp {
    pub fn new(manager: NewLinkChannelSender) -> Self {
        Self {
            manager,
            listeners: ListenersUnicastIP::new(),
        }
    }
}

#[async_trait]
impl LinkManagerUnicastTrait for LinkManagerUnicastTcp {
    async fn new_link(&self, endpoint: EndPoint) -> ZResult<LinkUnicast> {
        let dst_addrs = get_tcp_addrs(endpoint.address()).await?;

        let config = endpoint.config();

        // if both `iface`, and `bind` are present, return error
        if let (Some(_), Some(_)) = (config.get(BIND_INTERFACE), config.get(BIND_SOCKET)) {
            bail!(
                "Using Config options `iface` and `bind` in conjunction is unsupported at this time {} {:?}",
                BIND_INTERFACE,
                BIND_SOCKET
            )
        }

        let socket_config = TcpSocketConfig::from(TcpLinkConfig::new(&config).await?);

        let (stream, src_addr, dst_addr) = socket_config
            .new_link_first_reachable(dst_addrs)
            .await
            .map_err(|e| zerror!("Can not create a new TCP link bound to {}: {}", endpoint, e))?;

        let link = LinkUnicastTcp::new(stream, src_addr, dst_addr)
            .map_err(|e| zerror!("Can not create a new TCP link bound to {}: {}", endpoint, e))?;
        let link = Arc::new(link);
        Ok(LinkUnicast::from(link as Arc<dyn LinkUnicastTrait>))
    }

    async fn new_listener(&self, mut endpoint: EndPoint) -> ZResult<Locator> {
        let addrs = get_tcp_addrs(endpoint.address()).await?;

        let config = endpoint.config();

        let socket_config = TcpSocketConfig::from(TcpLinkConfig::new(&config).await?);

        let mut errs: Vec<ZError> = vec![];
        for da in addrs {
            match socket_config.new_listener(&da) {
                Ok((socket, local_addr)) => {
                    // Update the endpoint locator address
                    endpoint = EndPoint::new(
                        endpoint.protocol(),
                        format!("{local_addr}"),
                        endpoint.metadata(),
                        endpoint.config(),
                    )?;

                    let token = self.listeners.token.child_token();

                    let task = {
                        let token = token.clone();
                        let manager = self.manager.clone();

                        async move { accept_task(socket, token, manager).await }
                    };

                    let locator = endpoint.to_locator();
                    self.listeners
                        .add_listener(endpoint, local_addr, task, token)
                        .await?;

                    return Ok(locator);
                }
                Err(e) => {
                    errs.push(e);
                }
            }
        }

        if errs.is_empty() {
            errs.push(zerror!("No TCP unicast addresses available").into());
        }

        bail!(
            "Can not create a new TCP listener bound to {}: {:?}",
            endpoint,
            errs
        )
    }

    async fn del_listener(&self, endpoint: &EndPoint) -> ZResult<()> {
        let addrs = get_tcp_addrs(endpoint.address()).await?;

        // Stop the listener
        let mut errs: Vec<ZError> = vec![];
        let mut failed = true;
        for a in addrs {
            match self.listeners.del_listener(a).await {
                Ok(_) => {
                    failed = false;
                    break;
                }
                Err(err) => {
                    errs.push(zerror!("{}", err).into());
                }
            }
        }

        if failed {
            bail!(
                "Can not delete the TCP listener bound to {}: {:?}",
                endpoint,
                errs
            )
        }
        Ok(())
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

async fn accept_task(
    socket: TcpListener,
    token: CancellationToken,
    manager: NewLinkChannelSender,
) -> ZResult<()> {
    async fn accept(socket: &TcpListener) -> ZResult<(TcpStream, SocketAddr)> {
        let res = socket.accept().await.map_err(|e| zerror!(e))?;
        Ok(res)
    }

    let src_addr = socket.local_addr().map_err(|e| {
        let e = zerror!("Can not accept TCP connections: {}", e);
        tracing::warn!("{}", e);
        e
    })?;

    tracing::trace!("Ready to accept TCP connections on: {:?}", src_addr);
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            res = accept(&socket) => {
                match res {
                    Ok((stream, dst_addr)) => {
                        // Get the right source address in case an unsepecified IP (i.e. 0.0.0.0 or [::]) is used
                        let src_addr =  match stream.local_addr()  {
                            Ok(sa) => sa,
                            Err(e) => {
                                tracing::debug!("Can not accept TCP connection: {}", e);
                                continue;
                            }
                        };

                        tracing::debug!("Accepted TCP connection on {:?}: {:?}", src_addr, dst_addr);
                        // Create the new link object
                        let link: Arc<dyn LinkUnicastTrait> = match LinkUnicastTcp::new(stream, src_addr, dst_addr) {
                            Ok(link) => Arc::new(link),
                            Err(e) => {
                                tracing::warn!(
                                    "Dropping the TCP connection from {}: can not register it with the runtimes: {}",
                                    dst_addr, e
                                );
                                continue;
                            }
                        };

                        // Communicate the new link to the initial transport manager
                        if let Err(e) = manager.send_async(LinkUnicast::from(link)).await {
                            tracing::error!("{}-{}: {}", file!(), line!(), e)
                        }
                    },
                    Err(e) => {
                        tracing::warn!("{}. Hint: increase the system open file limit.", e);
                        // Throttle the accept loop upon an error
                        // NOTE: This might be due to various factors. However, the most common case is that
                        //       the process has reached the maximum number of open files in the system. On
                        //       Linux systems this limit can be changed by using the "ulimit" command line
                        //       tool. In case of systemd-based systems, this can be changed by using the
                        //       "sysctl" command line tool.
                        tokio::time::sleep(Duration::from_micros(*TCP_ACCEPT_THROTTLE_TIME)).await;
                    }

                }
            }
        };
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A TCP link must not set SO_LINGER, see the comment in `LinkUnicastTcp::new`.
    #[test]
    fn tcp_link_does_not_set_linger() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (connected, accepted) = tokio::join!(TcpStream::connect(addr), listener.accept());
            for stream in [connected.unwrap(), accepted.unwrap().0] {
                let src_addr = stream.local_addr().unwrap();
                let dst_addr = stream.peer_addr().unwrap();
                let link = LinkUnicastTcp::new(stream, src_addr, dst_addr).unwrap();
                let linger = socket2::SockRef::from(&*link.get_mut_socket())
                    .linger()
                    .unwrap();
                assert_eq!(linger, None);
            }
        });
    }

    const TIMEOUT: Duration = Duration::from_secs(10);

    // The tests that block runtime workers run one at a time: the runtimes are shared.
    static BLOCKING_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // Blocks every worker of `runtime` until the returned senders are dropped.
    fn block_workers(runtime: zenoh_runtime::ZRuntime) -> Vec<std::sync::mpsc::Sender<()>> {
        let count = runtime.metrics().num_workers();
        let (blocked_tx, blocked_rx) = std::sync::mpsc::channel();
        let releases = (0..count)
            .map(|_| {
                let (release, released) = std::sync::mpsc::channel::<()>();
                let blocked_tx = blocked_tx.clone();
                runtime.spawn(async move {
                    let _ = blocked_tx.send(());
                    let _ = released.recv();
                });
                release
            })
            .collect();
        for _ in 0..count {
            blocked_rx.recv_timeout(TIMEOUT).unwrap();
        }
        releases
    }

    // Opens a TCP link from the Net runtime and returns it with the accepted peer socket.
    fn open_link() -> (LinkUnicast, std::net::TcpStream) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint: EndPoint = format!("tcp/{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();

        let (new_link_tx, _new_link_rx) = flume::unbounded();
        let manager = LinkManagerUnicastTcp::new(new_link_tx);
        let (link_tx, link_rx) = std::sync::mpsc::channel();
        zenoh_runtime::ZRuntime::Net.spawn(async move {
            let _ = link_tx.send(manager.new_link(endpoint).await);
        });
        let link = link_rx.recv_timeout(TIMEOUT).unwrap().unwrap();
        let (peer, _) = listener.accept().unwrap();
        (link, peer)
    }

    // Fills the socket of `link` from the TX runtime and checks that the write resumes
    // once `peer` reads, although the runtime that created the socket is blocked.
    fn write_resumes(link: LinkUnicast, mut peer: std::net::TcpStream) {
        const SIZE: usize = 16 * 1024 * 1024;

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        zenoh_runtime::ZRuntime::TX.spawn(async move {
            let res = link.write_all(&vec![0u8; SIZE], None).await;
            let _ = done_tx.send(res.map_err(|e| e.to_string()));
        });
        // Let the write fill the socket buffers, so that it has to wait for the socket to
        // be writable. Some platforms take the whole buffer at once: nothing to check then.
        if let Ok(res) = done_rx.recv_timeout(Duration::from_millis(500)) {
            assert_eq!(res, Ok(()));
            return;
        }

        let reader = std::thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            let mut read = 0;
            while read < SIZE {
                match std::io::Read::read(&mut peer, &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => read += n,
                }
            }
            read
        });
        assert_eq!(done_rx.recv_timeout(TIMEOUT), Ok(Ok(())));
        assert_eq!(reader.join().unwrap(), SIZE);
    }

    // The link must make progress while the worker of the Net runtime, where an outgoing
    // connection is created, is blocked. See `LinkUnicastTcp::new`.
    #[test]
    fn outgoing_tcp_link_writes_while_net_runtime_is_blocked() {
        if handed_over(zenoh_runtime::ZRuntime::Net) == handed_over(zenoh_runtime::ZRuntime::TX) {
            return;
        }
        let _serial = BLOCKING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (link, peer) = open_link();
        let _release = block_workers(zenoh_runtime::ZRuntime::Net);
        write_resumes(link, peer);
    }

    // Same for the Acceptor runtime, where an incoming connection is accepted.
    #[test]
    fn incoming_tcp_link_writes_while_acceptor_runtime_is_blocked() {
        if handed_over(zenoh_runtime::ZRuntime::Acceptor)
            == handed_over(zenoh_runtime::ZRuntime::TX)
        {
            return;
        }
        let _serial = BLOCKING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (new_link_tx, new_link_rx) = flume::unbounded();
        let manager = LinkManagerUnicastTcp::new(new_link_tx);
        let (locator_tx, locator_rx) = std::sync::mpsc::channel();
        zenoh_runtime::ZRuntime::Application.spawn(async move {
            let endpoint: EndPoint = "tcp/127.0.0.1:0".parse().unwrap();
            let locator = manager.new_listener(endpoint).await;
            // Hand the manager back: dropping it would stop the listener.
            let _ = locator_tx.send((locator, manager));
        });
        let (locator, _manager) = locator_rx.recv_timeout(TIMEOUT).unwrap();
        let locator = locator.unwrap();

        let peer = std::net::TcpStream::connect(locator.address().as_str()).unwrap();
        let link = new_link_rx.recv_timeout(TIMEOUT).unwrap();

        let _release = block_workers(zenoh_runtime::ZRuntime::Acceptor);
        write_resumes(link, peer);
    }

    // Writing must not depend on the RX runtime, whose workers run callbacks and routing
    // that may block. See `LinkUnicastTcp::new`.
    #[cfg(unix)]
    #[test]
    fn tcp_link_writes_while_rx_runtime_is_blocked() {
        if handed_over(zenoh_runtime::ZRuntime::RX) == handed_over(zenoh_runtime::ZRuntime::TX) {
            return;
        }
        let _serial = BLOCKING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (link, peer) = open_link();
        let _release = block_workers(zenoh_runtime::ZRuntime::RX);
        write_resumes(link, peer);
    }

    // Reading must not depend on the TX runtime, whose worker may block while a link is
    // closed. See `LinkUnicastTcp::new`.
    #[cfg(unix)]
    #[test]
    fn tcp_link_reads_while_tx_runtime_is_blocked() {
        if handed_over(zenoh_runtime::ZRuntime::RX) == handed_over(zenoh_runtime::ZRuntime::TX) {
            return;
        }
        let _serial = BLOCKING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (link, mut peer) = open_link();
        let _release = block_workers(zenoh_runtime::ZRuntime::TX);

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        zenoh_runtime::ZRuntime::RX.spawn(async move {
            let mut buffer = [0u8; 4];
            let res = link.read_exact(&mut buffer, None).await;
            let _ = done_tx.send(res.map(|_| buffer).map_err(|e| e.to_string()));
        });
        std::io::Write::write_all(&mut peer, b"ping").unwrap();
        assert_eq!(done_rx.recv_timeout(TIMEOUT), Ok(Ok(*b"ping")));
    }
}
