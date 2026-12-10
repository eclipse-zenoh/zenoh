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

use std::{
    any::Any,
    future::{pending, poll_fn, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::Poll,
    time::Duration,
};

use async_trait::async_trait;
use tokio::sync::oneshot;
use zenoh_core::ztimeout;
use zenoh_link::{Link, LinkAuthId, LinkUnicast, LinkUnicastTrait};
use zenoh_protocol::{
    core::{Bits, Locator, Priority, WhatAmI, ZenohIdProto},
    network::NetworkMessageMut,
    transport::{init::ext::PatchType, BatchSize},
};
use zenoh_result::ZResult;

#[cfg(feature = "auth_usrpwd")]
use super::establishment::ext::auth::UsrPwdId;
use super::{
    link::{
        LinkUnicastWithOpenAck, TransportLinkUnicast, TransportLinkUnicastConfig,
        TransportLinkUnicastDirection,
    },
    TransportConfigUnicast, TransportUnicast,
};
use crate::{
    multicast::TransportMulticast, TransportEventHandler, TransportManager,
    TransportMulticastEventHandler, TransportPeer, TransportPeerEventHandler,
};

const TIMEOUT: Duration = Duration::from_secs(10);

struct CloseGate {
    entered: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
}

struct TestLink {
    src: Locator,
    dst: Locator,
    gate: Mutex<Option<CloseGate>>,
    closed: AtomicUsize,
}

impl TestLink {
    fn new(gate: Option<CloseGate>) -> Arc<Self> {
        Arc::new(Self {
            src: "tcp/127.0.0.1:1".parse().unwrap(),
            dst: "tcp/127.0.0.1:2".parse().unwrap(),
            gate: Mutex::new(gate),
            closed: AtomicUsize::new(0),
        })
    }

    fn negotiated_link(self: &Arc<Self>) -> LinkUnicastWithOpenAck {
        let link: Arc<dyn LinkUnicastTrait> = self.clone();
        LinkUnicastWithOpenAck::new(
            TransportLinkUnicast::new(
                LinkUnicast::from(link),
                TransportLinkUnicastConfig {
                    direction: TransportLinkUnicastDirection::Inbound,
                    batch: Default::default(),
                    priorities: None,
                    reliability: None,
                },
                #[cfg(feature = "shared-memory")]
                crate::common::shm::interop::LinkShmHandoffConfig::new_disabled().into(),
            ),
            None,
            None,
        )
    }
}

#[async_trait]
impl LinkUnicastTrait for TestLink {
    fn get_mtu(&self) -> BatchSize {
        1024
    }
    fn get_src(&self) -> &Locator {
        &self.src
    }
    fn get_dst(&self) -> &Locator {
        &self.dst
    }
    fn is_reliable(&self) -> bool {
        true
    }
    fn is_streamed(&self) -> bool {
        false
    }
    fn get_interface_names(&self) -> Vec<String> {
        Vec::new()
    }
    fn get_auth_id(&self) -> &LinkAuthId {
        &LinkAuthId::Tcp
    }

    async fn write(&self, buffer: &[u8], _priority: Option<Priority>) -> ZResult<usize> {
        Ok(buffer.len())
    }
    async fn write_all(&self, _buffer: &[u8], _priority: Option<Priority>) -> ZResult<()> {
        Ok(())
    }
    async fn read(&self, _buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<usize> {
        pending().await
    }
    async fn read_exact(&self, _buffer: &mut [u8], _priority: Option<Priority>) -> ZResult<()> {
        pending().await
    }
    async fn close(&self) -> ZResult<()> {
        let gate = self.gate.lock().unwrap().take();
        if let Some(CloseGate { entered, release }) = gate {
            entered.send(()).unwrap();
            release.await.unwrap();
        }
        self.closed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    #[cfg(all(feature = "uring", target_os = "linux"))]
    fn get_fd(&self) -> ZResult<std::os::fd::RawFd> {
        Err(zenoh_result::zerror!("test link has no socket").into())
    }
}

#[derive(Default)]
struct Notifications {
    opened: AtomicUsize,
    closed: AtomicUsize,
}

struct Handler(Arc<Notifications>);

impl TransportEventHandler for Handler {
    fn new_unicast(
        &self,
        _peer: TransportPeer,
        _transport: TransportUnicast,
    ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        self.0.opened.fetch_add(1, Ordering::Relaxed);
        Ok(self.0.clone())
    }

    fn new_multicast(
        &self,
        _transport: TransportMulticast,
    ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
        unreachable!()
    }
}

impl TransportPeerEventHandler for Notifications {
    fn handle_message(&self, _message: NetworkMessageMut) -> ZResult<()> {
        Ok(())
    }
    fn new_link(&self, _link: Link) {}
    fn del_link(&self, _link: Link) {}
    fn closed(&self) {
        self.closed.fetch_add(1, Ordering::Relaxed);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_close_blocks_peer_reuse() {
    check_cancelled_close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_lowlatency_close_blocks_peer_reuse() {
    check_cancelled_close(true).await;
}

async fn check_cancelled_close(lowlatency: bool) {
    let notifications = Arc::new(Notifications::default());
    let builder = TransportManager::builder();
    let manager = builder
        .build(
            Arc::new(Handler(notifications.clone())),
            #[cfg(feature = "stats")]
            zenoh_stats::StatsRegistry::new(ZenohIdProto::rand(), WhatAmI::Peer, "test"),
        )
        .unwrap();
    let config = TransportConfigUnicast {
        zid: ZenohIdProto::rand(),
        whatami: WhatAmI::Peer,
        region_name: None,
        bound: None,
        sn_resolution: Bits::U32,
        tx_initial_sn: 0,
        is_qos: false,
        #[cfg(feature = "transport_multilink")]
        multilink: None,
        #[cfg(feature = "shared-memory")]
        shm: None,
        is_lowlatency: lowlatency,
        #[cfg(feature = "auth_usrpwd")]
        auth_id: UsrPwdId(None),
        patch: PatchType::NONE,
    };
    let connect =
        |link| manager.init_transport_unicast(config.clone(), link, 0, Duration::from_secs(60));

    let (entered, close_entered) = oneshot::channel();
    let (release_close, release) = oneshot::channel();
    let old_link = TestLink::new(Some(CloseGate { entered, release }));
    let old = ztimeout!(connect(old_link.negotiated_link())).unwrap();
    let old_inner = old.get_inner().unwrap();
    let mut close = Box::pin(old.close());
    ztimeout!(async {
        tokio::select! {
            entered = close_entered => entered.unwrap(),
            _ = &mut close => panic!("close completed before link shutdown"),
        }
    });

    // Queue a same-peer handshake on the status lock before cancelling the
    // first close. It must reject the old transport as soon as the lock is freed.
    let mut reconnect = std::pin::pin!(connect(TestLink::new(None).negotiated_link()));
    assert!(poll_fn(|cx| Poll::Ready(reconnect.as_mut().poll(cx).is_pending())).await);
    drop(close);
    assert!(ztimeout!(reconnect).is_err());
    let registered = ztimeout!(manager.get_transport_unicast(&config.zid)).unwrap();
    assert!(Arc::ptr_eq(&old_inner, &registered.get_inner().unwrap()));
    assert_eq!(old_link.closed.load(Ordering::Relaxed), 0);
    assert_eq!(notifications.closed.load(Ordering::Relaxed), 0);

    let mut retry = std::pin::pin!(old.close());
    assert!(poll_fn(|cx| Poll::Ready(retry.as_mut().poll(cx).is_pending())).await);
    release_close.send(()).unwrap();
    ztimeout!(retry).unwrap();
    assert_eq!(old_link.closed.load(Ordering::Relaxed), 1);
    assert_eq!(notifications.closed.load(Ordering::Relaxed), 1);
    assert!(ztimeout!(manager.get_transport_unicast(&config.zid)).is_none());

    let replacement = ztimeout!(connect(TestLink::new(None).negotiated_link())).unwrap();
    assert!(!Arc::ptr_eq(&old_inner, &replacement.get_inner().unwrap()));
    assert_eq!(notifications.opened.load(Ordering::Relaxed), 2);
    ztimeout!(manager.close());
}
