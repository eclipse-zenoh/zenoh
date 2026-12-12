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

//! Regression test for entities of UDP multicast peers missing from "current" interest replies.
//!
//! Two peers share a UDP multicast transport. A client attached to peer02 subscribes first. Only
//! afterwards a client connects to peer01 and declares a publisher. The publisher's initial
//! interest is answered from peer01's view of the subscribers it already knows; the subscriber
//! learned over multicast must be part of that reply, otherwise the publisher reports no
//! matching subscriber (and, with write-side filtering, may never send).
//! See eclipse-zenoh/zenoh#2818.
//!
//! Subscribers are only propagated to multicast groups on non-Windows targets.
#![cfg(not(target_os = "windows"))]

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

use zenoh::{Config, Session};
use zenoh_core::ztimeout;
use zenoh_test::{get_free_udp_port, get_tcp_locator};

const TIMEOUT: Duration = Duration::from_secs(60);
const JOIN_INTERVAL_MS: u64 = 500;
// Time for the subscriber declaration to reach peer01 over the multicast group.
const PROPAGATION: Duration = Duration::from_secs(1);
// How long the late publisher may take to report the existing subscriber as matching.
const MATCHING: Duration = Duration::from_secs(3);

fn peer_config(group: SocketAddrV4) -> Config {
    let mut config = Config::default();
    config.insert_json5("mode", r#""peer""#).unwrap();
    config
        .insert_json5(
            "listen/endpoints",
            &format!(r#"["udp/{group}#iface=127.0.0.1", "tcp/127.0.0.1:0"]"#),
        )
        .unwrap();
    config
        .insert_json5("scouting/multicast/enabled", "false")
        .unwrap();
    config
        .insert_json5("scouting/gossip/enabled", "false")
        .unwrap();
    config
        .insert_json5(
            "transport/multicast/join_interval",
            &JOIN_INTERVAL_MS.to_string(),
        )
        .unwrap();
    config
}

async fn open_client(peer: &Session) -> Session {
    let mut config = Config::default();
    config.insert_json5("mode", r#""client""#).unwrap();
    config
        .insert_json5(
            "connect/endpoints",
            &format!(r#"["{}"]"#, get_tcp_locator(peer).await),
        )
        .unwrap();
    config
        .insert_json5("scouting/multicast/enabled", "false")
        .unwrap();
    ztimeout!(zenoh::open(config)).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_client_publisher_matches_multicast_subscriber() {
    zenoh::init_log_from_env_or("error");
    let key_expr = "test/multicast/late_client";
    let group = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 1), get_free_udp_port());

    let peer01 = ztimeout!(zenoh::open(peer_config(group))).unwrap();
    let peer02 = ztimeout!(zenoh::open(peer_config(group))).unwrap();
    let (zid01, zid02) = (peer01.zid(), peer02.zid());
    ztimeout!(async {
        while !peer01.info().transports().await.any(|t| t.zid() == &zid02)
            || !peer02.info().transports().await.any(|t| t.zid() == &zid01)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    // The subscriber is declared before the publishing client exists.
    let client02 = open_client(&peer02).await;
    let _sub = ztimeout!(client02.declare_subscriber(key_expr)).unwrap();
    tokio::time::sleep(PROPAGATION).await;

    // Late client: connects to peer01 only now and publishes through a declared publisher.
    let client01 = open_client(&peer01).await;
    let publisher = ztimeout!(client01.declare_publisher(key_expr)).unwrap();
    let start = Instant::now();
    let mut matching = false;
    while !matching && start.elapsed() < MATCHING {
        matching = ztimeout!(publisher.matching_status()).unwrap().matching();
        if !matching {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    assert!(
        matching,
        "The late client's publisher does not see the subscriber known from the multicast \
         peer within {MATCHING:?}"
    );

    ztimeout!(publisher.undeclare()).unwrap();
    for session in [client01, client02, peer01, peer02] {
        ztimeout!(session.close()).unwrap();
    }
}

/// Every subscriber of a multicast peer must be remembered, not only the last declared one:
/// declarations sent to the group need distinct ids. Undeclaring one must not affect the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_client_publishers_match_all_multicast_subscribers() {
    zenoh::init_log_from_env_or("error");
    let key_exprs = [
        "test/multicast/many/a",
        "test/multicast/many/b",
        "test/multicast/many/c",
    ];
    let group = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 1), get_free_udp_port());

    let peer01 = ztimeout!(zenoh::open(peer_config(group))).unwrap();
    let peer02 = ztimeout!(zenoh::open(peer_config(group))).unwrap();
    let (zid01, zid02) = (peer01.zid(), peer02.zid());
    ztimeout!(async {
        while !peer01.info().transports().await.any(|t| t.zid() == &zid02)
            || !peer02.info().transports().await.any(|t| t.zid() == &zid01)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    let client02 = open_client(&peer02).await;
    let mut subs = Vec::new();
    for key_expr in key_exprs {
        subs.push(ztimeout!(client02.declare_subscriber(key_expr)).unwrap());
    }
    tokio::time::sleep(PROPAGATION).await;

    let client01 = open_client(&peer01).await;
    assert_eq!(matching(&client01, key_exprs).await, [true, true, true]);

    // Undeclare the first subscriber only. A new client gets a fresh snapshot.
    ztimeout!(subs.remove(0).undeclare()).unwrap();
    tokio::time::sleep(PROPAGATION).await;
    let client03 = open_client(&peer01).await;
    assert_eq!(matching(&client03, key_exprs).await, [false, true, true]);

    // Declare it again.
    subs.push(ztimeout!(client02.declare_subscriber(key_exprs[0])).unwrap());
    tokio::time::sleep(PROPAGATION).await;
    let client04 = open_client(&peer01).await;
    assert_eq!(matching(&client04, key_exprs).await, [true, true, true]);

    for session in [client01, client03, client04, client02, peer01, peer02] {
        ztimeout!(session.close()).unwrap();
    }
}

/// A peer that joins the group after the subscribers were declared must learn about them. The same
/// holds for a peer that restarted, or that dropped the subscribers' node after a lease expiration.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_peer_learns_multicast_subscribers() {
    zenoh::init_log_from_env_or("error");
    let key_exprs = [
        "test/multicast/late_peer/a",
        "test/multicast/late_peer/b",
        "test/multicast/late_peer/c",
    ];
    let group = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 1), get_free_udp_port());
    // Subscribers are declared again once per lease.
    let lease = Duration::from_secs(2);
    let config = || {
        let mut config = peer_config(group);
        config
            .insert_json5("transport/link/tx/lease", &lease.as_millis().to_string())
            .unwrap();
        config
    };

    let peer02 = ztimeout!(zenoh::open(config())).unwrap();
    let client02 = open_client(&peer02).await;
    let mut subs = Vec::new();
    for key_expr in key_exprs {
        subs.push(ztimeout!(client02.declare_subscriber(key_expr)).unwrap());
    }
    tokio::time::sleep(PROPAGATION).await;

    // Two rounds: a late peer, and the same peer restarted.
    for _ in 0..2 {
        let peer01 = ztimeout!(zenoh::open(config())).unwrap();
        tokio::time::sleep(lease * 2 + PROPAGATION).await;
        let client01 = open_client(&peer01).await;
        assert_eq!(matching(&client01, key_exprs).await, [true, true, true]);
        ztimeout!(client01.close()).unwrap();
        ztimeout!(peer01.close()).unwrap();
    }

    for session in [client02, peer02] {
        ztimeout!(session.close()).unwrap();
    }
}

/// Declares one publisher per key expression and reports which of them have a matching subscriber.
async fn matching<const N: usize>(client: &Session, key_exprs: [&'static str; N]) -> [bool; N] {
    let mut publishers = Vec::new();
    for key_expr in key_exprs {
        publishers.push(ztimeout!(client.declare_publisher(key_expr)).unwrap());
    }
    tokio::time::sleep(PROPAGATION).await;
    let mut result = [false; N];
    for (result, publisher) in result.iter_mut().zip(&publishers) {
        *result = ztimeout!(publisher.matching_status()).unwrap().matching();
    }
    result
}
