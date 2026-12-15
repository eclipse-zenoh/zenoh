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
#![cfg(feature = "internal")]

use std::{net::TcpListener, time::Duration};

use zenoh::{
    config::WhatAmI, handlers::FifoChannel, internal::runtime::RuntimeBuilder,
    liveliness::LivelinessToken, qos::CongestionControl, Config, Session,
};

const TOKENS: usize = 2000;
const KEY_PADDING: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(10);

fn peer_config() -> Config {
    let mut config = Config::default();
    config.set_mode(Some(WhatAmI::Peer)).unwrap();
    config.scouting.multicast.set_enabled(Some(false)).unwrap();
    // A stall must outlast TIMEOUT instead of being hidden by a transport close.
    config
        .insert_json5(
            "transport/link/tx/queue/congestion_control/block/wait_before_close",
            "60000000",
        )
        .unwrap();
    config
}

async fn declare_tokens(session: &Session, prefix: &str) -> Vec<LivelinessToken> {
    let padding = "x".repeat(KEY_PADDING);
    let mut tokens = Vec::with_capacity(TOKENS);
    for i in 0..TOKENS {
        let key = format!("{prefix}/{i:06}/{padding}");
        tokens.push(session.liveliness().declare_token(key).await.unwrap());
    }
    tokens
}

async fn expect_tokens(session: &Session, prefix: &str) {
    let sub = session
        .liveliness()
        .declare_subscriber(format!("{prefix}/**"))
        .history(true)
        // Tokens that are already known are delivered while declaring the subscriber
        .with(FifoChannel::new(TOKENS))
        .await
        .unwrap();
    let received = tokio::time::timeout(TIMEOUT, async {
        for _ in 0..TOKENS {
            sub.recv_async().await.unwrap();
        }
    })
    .await;
    assert!(
        received.is_ok(),
        "{} did not receive every token under {prefix}",
        session.zid()
    );
    sub.undeclare().await.unwrap();
}

/// Publishes from one session until the other one receives it: the subscriber takes
/// some time to be known by the publishing side.
async fn expect_delivery(from: &Session, to: &Session, key: &str) {
    let sub = to.declare_subscriber(key).await.unwrap();
    let delivered = tokio::time::timeout(TIMEOUT, async {
        loop {
            from.put(key, "probe")
                .congestion_control(CongestionControl::Block)
                .await
                .unwrap();
            if let Ok(sample) =
                tokio::time::timeout(Duration::from_millis(100), sub.recv_async()).await
            {
                sample.unwrap();
                break;
            }
        }
    })
    .await;
    assert!(
        delivered.is_ok(),
        "{} could not publish to {} after the initial declarations",
        from.zid(),
        to.zid()
    );
    sub.undeclare().await.unwrap();
}

/// Connects two peers once the declarations are in place and checks that they reach
/// the other side. The initial declarations exceed what the socket buffers can hold.
async fn late_connect(listener_declares: bool) {
    zenoh_util::init_log_from_env_or("error");

    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    // Small socket buffers make the test independent of the system defaults.
    let endpoint = format!("tcp/127.0.0.1:{port}#so_sndbuf=65536;so_rcvbuf=65536");

    // The runtimes are started, and so connected, only after the declarations.
    let mut config = peer_config();
    config
        .insert_json5("connect/endpoints", &format!("[\"{endpoint}\"]"))
        .unwrap();
    let mut connector_runtime = RuntimeBuilder::new(config).build().await.unwrap();
    let connector = zenoh::session::init(connector_runtime.clone().into())
        .await
        .unwrap();
    let connector_tokens = declare_tokens(&connector, "test/late_connect/connector").await;

    let mut config = peer_config();
    config
        .insert_json5("listen/endpoints", &format!("[\"{endpoint}\"]"))
        .unwrap();
    let mut listener_runtime = RuntimeBuilder::new(config).build().await.unwrap();
    let listener = zenoh::session::init(listener_runtime.clone().into())
        .await
        .unwrap();
    let listener_tokens = if listener_declares {
        declare_tokens(&listener, "test/late_connect/listener").await
    } else {
        vec![]
    };

    listener_runtime.start().await.unwrap();
    connector_runtime.start().await.unwrap();

    expect_tokens(&listener, "test/late_connect/connector").await;
    if listener_declares {
        expect_tokens(&connector, "test/late_connect/listener").await;
    }

    // Both peers must still be able to publish to each other.
    expect_delivery(&connector, &listener, "test/late_connect/probe/listener").await;
    expect_delivery(&listener, &connector, "test/late_connect/probe/connector").await;

    drop(connector_tokens);
    drop(listener_tokens);
    connector.close().await.unwrap();
    listener.close().await.unwrap();
}

/// Only the connecting peer holds many declarations: the other peer reads them as
/// they come, so they must all be delivered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_connect_one_peer_with_many_declarations() {
    late_connect(false).await;
}

/// Both peers hold many declarations: neither can send all of its own before it
/// starts to read those of the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_connect_both_peers_with_many_declarations() {
    late_connect(true).await;
}
