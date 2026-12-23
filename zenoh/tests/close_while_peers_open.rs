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

//! A transport whose handshake completes while its session is closing must be refused.
//! Otherwise the closed session's new link tasks keep running after `close()` returns.

use std::collections::HashSet;
use std::thread;
use std::time::{Duration, Instant};

use zenoh::{Config, Session, Wait};

fn config(mode: &str, listen: &str, connect: &str) -> Config {
    let mut config = Config::default();
    config
        .insert_json5("mode", &format!(r#""{mode}""#))
        .unwrap();
    config
        .insert_json5("scouting/multicast/enabled", "false")
        .unwrap();
    config.insert_json5("listen/endpoints", listen).unwrap();
    config.insert_json5("connect/endpoints", connect).unwrap();
    config
}

fn open_peers(connect: &str, n: usize) -> Vec<thread::JoinHandle<Session>> {
    (0..n)
        .map(|_| {
            // Gossip connects each new peer to every other, closing ones included.
            let mut config = config("peer", r#"["tcp/127.0.0.1:0"]"#, connect);
            config
                .insert_json5("scouting/gossip/enabled", "true")
                .unwrap();
            thread::spawn(move || zenoh::open(config).wait().unwrap())
        })
        .collect()
}

fn peers_of_closed(live: &[Session], closed: &HashSet<zenoh::session::ZenohId>) -> usize {
    live.iter()
        .map(|s| {
            s.info()
                .peers_zid()
                .wait()
                .filter(|z| closed.contains(z))
                .count()
        })
        .sum()
}

#[test]
fn sessions_closing_while_peers_open_to_them_leave_no_transport() {
    const PEERS: usize = 16;
    const ROUNDS: usize = 20;

    let router = zenoh::open(config("router", r#"["tcp/127.0.0.1:0"]"#, "[]"))
        .wait()
        .unwrap();
    let connect = format!(r#"["{}"]"#, router.info().locators().wait()[0]);

    let mut closed = HashSet::new();
    let mut live: Vec<Session> = open_peers(&connect, PEERS)
        .into_iter()
        .map(|p| p.join().unwrap())
        .collect();
    for round in 0..ROUNDS {
        let opening = open_peers(&connect, PEERS);
        let closing: Vec<_> = live
            .drain(..)
            .map(|s| {
                closed.insert(s.zid());
                thread::spawn(move || s.close().wait().unwrap())
            })
            .collect();
        closing.into_iter().for_each(|c| c.join().unwrap());
        live = opening.into_iter().map(|p| p.join().unwrap()).collect();

        // A peer drops a closed session on its close message; one with a transport the closed
        // session never closed keeps it for good. Gossip can still open a short-lived one after
        // the count reached zero, so the assert takes that count rather than a fresh one.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut left = peers_of_closed(&live, &closed);
        while left > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            left = peers_of_closed(&live, &closed);
        }
        assert_eq!(left, 0, "round {round}");
    }
    live.into_iter().for_each(|s| s.close().wait().unwrap());
    router.close().wait().unwrap();
}
