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
#![cfg(all(feature = "unstable", feature = "transport_tcp"))]

use std::time::{Duration, Instant};

use zenoh::{config::WhatAmI, sample::SampleKind, Wait};
use zenoh_core::ztimeout;
use zenoh_test::TestSessions;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_from_liveliness_callback_on_peer_close() {
    close_from_liveliness_callback(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_from_liveliness_callback_on_lowlatency_peer_close() {
    close_from_liveliness_callback(true).await;
}

async fn close_from_liveliness_callback(lowlatency: bool) {
    const TIMEOUT: Duration = Duration::from_secs(15);
    const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
    const KEY: &str = "test/close/from/transport/callback";

    let mut sessions = TestSessions::new();
    let mut listener_config = sessions.get_listener_config("tcp/127.0.0.1:0", 1);
    listener_config.set_mode(Some(WhatAmI::Peer)).unwrap();
    configure_transport(&mut listener_config, lowlatency);
    let listener = sessions.open_listener_with_cfg(listener_config).await;
    let mut connector_config = sessions.get_connector_config();
    connector_config.set_mode(Some(WhatAmI::Peer)).unwrap();
    configure_transport(&mut connector_config, lowlatency);
    let connector = sessions.open_connector_with_cfg(connector_config).await;

    let _token = ztimeout!(connector.liveliness().declare_token(KEY)).unwrap();
    let (put_tx, mut put_rx) = tokio::sync::mpsc::unbounded_channel();
    let (close_tx, mut close_rx) = tokio::sync::mpsc::unbounded_channel();
    let closer = listener.clone();
    let _subscriber = ztimeout!(listener
        .liveliness()
        .declare_subscriber(KEY)
        .history(true)
        .callback(move |sample| match sample.kind() {
            SampleKind::Put => {
                let _ = put_tx.send(());
            }
            SampleKind::Delete => {
                let start = Instant::now();
                let result = closer.close().wait();
                let _ = close_tx.send((result, start.elapsed()));
            }
        }))
    .unwrap();
    ztimeout!(put_rx.recv()).expect("the remote token was never observed");

    ztimeout!(connector.close()).unwrap();
    let (result, elapsed) = tokio::time::timeout(CLOSE_TIMEOUT, close_rx.recv())
        .await
        .expect("closing the session from the callback took more than five seconds")
        .expect("the Delete callback never ran");
    result.expect("closing the session from the Delete callback failed");
    assert!(
        elapsed < CLOSE_TIMEOUT,
        "close from the callback took {elapsed:?}"
    );
    assert!(listener.is_closed());
}

fn configure_transport(config: &mut zenoh_config::Config, lowlatency: bool) {
    config.transport.unicast.set_lowlatency(lowlatency).unwrap();
    config
        .transport
        .unicast
        .qos
        .set_enabled(!lowlatency)
        .unwrap();
}
