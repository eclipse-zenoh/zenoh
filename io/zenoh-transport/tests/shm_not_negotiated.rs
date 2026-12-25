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

//! A transport that does not use shared memory must not deliver SHM descriptors.
#[cfg(feature = "shared-memory")]
mod tests {
    use std::{
        any::Any,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use zenoh_buffers::{buffer::SplitBuffer, ZBuf, ZSliceKind};
    use zenoh_core::{zlock, ztimeout, Wait};
    use zenoh_link::Link;
    use zenoh_protocol::{
        core::{CongestionControl, EndPoint, Priority, WhatAmI, ZenohIdProto},
        network::{push::ext::QoSType, NetworkBodyMut, NetworkMessage, NetworkMessageMut, Push},
        zenoh::{ext::ShmType, PushBody, Put},
    };
    use zenoh_result::ZResult;
    use zenoh_shm::api::{
        protocol_implementations::posix::posix_shm_provider_backend_binary_heap::PosixShmProviderBackendBinaryHeap,
        provider::shm_provider::ShmProviderBuilder,
    };
    use zenoh_transport::{
        multicast::TransportMulticast, unicast::TransportUnicast, TransportEventHandler,
        TransportManager, TransportMulticastEventHandler, TransportPeer, TransportPeerEventHandler,
    };

    const TIMEOUT: Duration = Duration::from_secs(60);
    const SLEEP: Duration = Duration::from_millis(10);

    const PLAIN: &[u8] = b"plain payload";

    /// Keeps the payloads of all received messages.
    #[derive(Clone, Default)]
    struct Received(Arc<Mutex<Vec<Vec<u8>>>>);

    impl TransportEventHandler for Received {
        fn new_unicast(
            &self,
            _peer: TransportPeer,
            _transport: TransportUnicast,
        ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
            Ok(Arc::new(self.clone()))
        }

        fn new_multicast(
            &self,
            _transport: TransportMulticast,
        ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
            Ok(Arc::new(self.clone()))
        }
    }

    impl TransportMulticastEventHandler for Received {
        fn new_peer(&self, _peer: TransportPeer) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
            Ok(Arc::new(self.clone()))
        }
        fn closed(&self) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    impl TransportPeerEventHandler for Received {
        fn handle_message(&self, message: NetworkMessageMut) -> ZResult<()> {
            if let NetworkBodyMut::Push(Push {
                payload: PushBody::Put(Put { payload, .. }),
                ..
            }) = message.body
            {
                zlock!(self.0).push(payload.contiguous().into_owned());
            }
            Ok(())
        }
        fn new_link(&self, _link: Link) {}
        fn del_link(&self, _link: Link) {}
        fn closed(&self) {}
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn manager(id: u8, shm: bool, lowlatency: bool, handler: Received) -> TransportManager {
        let mut conf = zenoh_config::ShmConf::default();
        conf.set_enabled(shm).unwrap();
        TransportManager::builder()
            .whatami(WhatAmI::Peer)
            .zid(ZenohIdProto::try_from([id]).unwrap())
            .shm(conf)
            .unicast(
                TransportManager::config_unicast()
                    .lowlatency(lowlatency)
                    .qos(!lowlatency),
            )
            .build_test(Arc::new(handler))
            .unwrap()
    }

    fn message(put: Put) -> NetworkMessage {
        NetworkMessage::from(Push {
            wire_expr: "test".into(),
            ext_qos: QoSType::new(Priority::DEFAULT, CongestionControl::Block, false),
            ..Push::from(put)
        })
    }

    fn plain() -> NetworkMessage {
        message(Put {
            payload: PLAIN.to_vec().into(),
            ..Put::default()
        })
    }

    /// An SHM buffer, which the transport of the sender may or may not turn into a descriptor.
    fn shm_buffer() -> Put {
        let backend = PosixShmProviderBackendBinaryHeap::builder(4096)
            .wait()
            .unwrap();
        let provider = ShmProviderBuilder::backend(backend).wait();
        let mut buffer = provider.alloc(1024).wait().unwrap();
        buffer.fill(0xa5);
        Put {
            payload: buffer.into(),
            ..Put::default()
        }
    }

    /// What a sender that ignores the negotiation has: a payload to be written as a descriptor.
    fn descriptor() -> Put {
        let mut put = shm_buffer();
        let payload: &mut ZBuf = &mut put.payload;
        for slice in payload.zslices_mut() {
            slice.kind = ZSliceKind::ShmPtr;
        }
        put.ext_shm = Some(ShmType::new());
        put
    }

    /// The plain message is sent after the descriptor, so the latter had its turn when that arrives.
    async fn only_plain_arrives(received: &Received) {
        ztimeout!(async {
            while !zlock!(received.0).iter().any(|p| p == PLAIN) {
                tokio::time::sleep(SLEEP).await;
            }
        });
        let received = zlock!(received.0);
        assert!(
            received.iter().all(|p| p == PLAIN),
            "a descriptor was delivered as a payload: {received:?}"
        );
    }

    #[cfg(feature = "transport_tcp")]
    async fn run_unicast(lowlatency: bool) {
        let endpoint: EndPoint = format!("tcp/127.0.0.1:{}", zenoh_test::get_free_tcp_port())
            .parse()
            .unwrap();
        let received = Received::default();
        let receiver = manager(1, false, lowlatency, received.clone());
        let sender = manager(2, false, lowlatency, Received::default());

        ztimeout!(receiver.add_listener(endpoint.clone())).unwrap();
        let transport = ztimeout!(sender.open_transport_unicast(endpoint.clone())).unwrap();
        assert!(!transport.is_shm().unwrap());

        transport.schedule(message(descriptor()).as_mut()).unwrap();
        transport.schedule(plain().as_mut()).unwrap();
        only_plain_arrives(&received).await;

        ztimeout!(transport.close()).unwrap();
        ztimeout!(sender.close());
        ztimeout!(receiver.close());
    }

    #[cfg(feature = "transport_tcp")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn descriptor_is_dropped_unicast() {
        zenoh_util::init_log_from_env_or("error");
        run_unicast(false).await;
    }

    #[cfg(feature = "transport_tcp")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn descriptor_is_dropped_unicast_lowlatency() {
        zenoh_util::init_log_from_env_or("error");
        run_unicast(true).await;
    }

    // Nothing is negotiated in a multicast group, so a sender with SHM sends descriptors to everybody.
    #[cfg(target_family = "unix")]
    #[cfg(all(feature = "transport_compression", feature = "transport_udp"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn descriptor_is_dropped_multicast() {
        zenoh_util::init_log_from_env_or("error");
        let endpoint: EndPoint = format!(
            "udp/224.{}.{}.{}:{}",
            rand::random::<u8>(),
            rand::random::<u8>(),
            rand::random::<u8>(),
            zenoh_test::get_free_udp_port()
        )
        .parse()
        .unwrap();
        let received = Received::default();
        let receiver = manager(1, false, false, received.clone());
        let sender = manager(2, true, false, Received::default());

        ztimeout!(receiver.open_transport_multicast(endpoint.clone())).unwrap();
        ztimeout!(sender.open_transport_multicast(endpoint.clone())).unwrap();
        let receiver_id = ZenohIdProto::try_from([1]).unwrap();
        let sender_id = ZenohIdProto::try_from([2]).unwrap();
        ztimeout!(async {
            while sender.get_transport_multicast(&receiver_id).await.is_none()
                || receiver.get_transport_multicast(&sender_id).await.is_none()
            {
                tokio::time::sleep(SLEEP).await;
            }
        });
        let transport = ztimeout!(sender.get_transport_multicast(&receiver_id)).unwrap();

        transport.schedule(message(shm_buffer()).as_mut()).unwrap();
        transport.schedule(plain().as_mut()).unwrap();
        only_plain_arrives(&received).await;

        ztimeout!(transport.close()).unwrap();
        ztimeout!(sender.close());
        ztimeout!(receiver.close());
    }
}
