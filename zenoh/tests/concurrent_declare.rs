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
#![cfg(feature = "unstable")]

//! Several threads declare a publisher, a querier or a key expression on the same key of one
//! session, and none of them has declared that key before. Each of them must get an entity that
//! works at once: its first sample is delivered once, its first query is answered, and it sees
//! the matching entity of the other session.

use std::{
    collections::HashMap,
    sync::{mpsc, Arc, Barrier, Mutex},
    thread,
    time::{Duration, Instant},
};

use zenoh::{Session, Wait};
use zenoh_config::WhatAmI;
use zenoh_test::TestSessions;

const THREADS: usize = 8;
const ROUNDS: usize = 300;
const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(1);

/// Opens a peer that listens and a session in `mode` connected to it.
fn open_pair(test_context: &mut TestSessions, mode: WhatAmI) -> (Session, Session) {
    let listener_config = test_context.get_listener_config("tcp/127.0.0.1:0", 1);
    let listener = test_context.open_listener_with_cfg_sync(listener_config);
    let mut connector_config = test_context.get_connector_config();
    connector_config.set_mode(Some(mode)).unwrap();
    let connector = test_context.open_connector_with_cfg_sync(connector_config);
    (listener, connector)
}

/// Runs `declare_and_use(session, key, thread)` on `THREADS` threads of `session` for `ROUNDS`
/// rounds, with a new key per round. The threads start each round at the same instant, and
/// `check` gets the results of a round before the next one starts. The threads are spawned once,
/// and exit once `race` returns or panics.
fn race<T: Send + 'static>(
    session: &Session,
    key_prefix: &str,
    declare_and_use: impl Fn(&Session, &str, usize) -> T + Send + Sync + 'static,
    mut check: impl FnMut(usize, &str, Vec<T>),
) {
    let start = Arc::new(Barrier::new(THREADS));
    let declare_and_use = Arc::new(declare_and_use);
    let (sender, results) = mpsc::channel();
    // The key of each round, one channel per thread.
    let rounds: Vec<mpsc::Sender<String>> = (0..THREADS)
        .map(|thread| {
            let (round_sender, keys) = mpsc::channel::<String>();
            let session = session.clone();
            let start = start.clone();
            let declare_and_use = declare_and_use.clone();
            let sender = sender.clone();
            thread::spawn(move || {
                while let Ok(key) = keys.recv() {
                    start.wait();
                    if sender
                        .send(declare_and_use(&session, &key, thread))
                        .is_err()
                    {
                        return;
                    }
                }
            });
            round_sender
        })
        .collect();
    for round in 0..ROUNDS {
        let key = format!("{key_prefix}/{round}");
        for round_sender in &rounds {
            round_sender
                .send(key.clone())
                .unwrap_or_else(|_| panic!("round {round}: a thread has exited"));
        }
        let round_results = (0..THREADS)
            .map(|_| {
                results
                    .recv_timeout(TIMEOUT)
                    .unwrap_or_else(|_| panic!("round {round}: a thread did not finish"))
            })
            .collect();
        check(round, &key, round_results);
    }
}

/// Polls `condition` until it holds or `TIMEOUT` elapses.
fn wait_for(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL);
    }
    true
}

/// The payload that each thread puts: its number.
fn payload_of_each_thread() -> Vec<String> {
    (0..THREADS).map(|thread| thread.to_string()).collect()
}

/// Payloads received by a subscriber, by key expression.
#[derive(Clone, Default)]
struct Received(Arc<Mutex<HashMap<String, Vec<String>>>>);

impl Received {
    /// Declares a subscriber of `session` on `key_expr` that records what it receives.
    fn subscribe(session: &Session, key_expr: &str) -> Self {
        let received = Self::default();
        let payloads = received.0.clone();
        session
            .declare_subscriber(key_expr)
            .callback(move |sample| {
                payloads
                    .lock()
                    .unwrap()
                    .entry(sample.key_expr().to_string())
                    .or_default()
                    .push(sample.payload().try_to_string().unwrap().into_owned());
            })
            .background()
            .wait()
            .unwrap();
        received
    }

    fn count(&self, key: &str) -> usize {
        self.0.lock().unwrap().get(key).map_or(0, Vec::len)
    }

    /// The payloads received on `key`, sorted.
    fn payloads(&self, key: &str) -> Vec<String> {
        let mut payloads = self.0.lock().unwrap().get(key).cloned().unwrap_or_default();
        payloads.sort();
        payloads
    }

    /// Waits until `THREADS` samples are received on `key`, and checks that they are the sample
    /// of each thread, once.
    fn check_one_sample_per_thread(&self, round: usize, key: &str) {
        assert!(
            wait_for(|| self.count(key) >= THREADS),
            "round {round}: {} of {THREADS} samples delivered",
            self.count(key)
        );
        assert_eq!(
            self.payloads(key),
            payload_of_each_thread(),
            "round {round}"
        );
    }

    /// Checks again that the sample of each thread was received once in each round, as a sample
    /// may be delivered twice after its round was checked.
    fn check_all_rounds(&self, key_prefix: &str) {
        for round in 0..ROUNDS {
            let key = format!("{key_prefix}/{round}");
            assert_eq!(
                self.payloads(&key),
                payload_of_each_thread(),
                "round {round}"
            );
        }
    }

    /// Waits until a `put` of `session` on `probe_key` reaches the subscriber. A `put` on a
    /// plain string declares nothing.
    fn wait_reachable_from(&self, session: &Session, probe_key: &str) {
        assert!(wait_for(|| {
            session.put(probe_key, "probe").wait().unwrap();
            self.count(probe_key) > 0
        }));
    }
}

fn concurrent_first_publishers(mode: WhatAmI) {
    zenoh::init_log_from_env_or("error");
    let mut test_context = TestSessions::new();
    let (subscriber_session, publisher_session) = open_pair(&mut test_context, mode);
    let received = Received::subscribe(&subscriber_session, "test/concurrent_declare/publisher/**");
    received.wait_reachable_from(
        &publisher_session,
        "test/concurrent_declare/publisher/probe",
    );

    race(
        &publisher_session,
        "test/concurrent_declare/publisher",
        |session, key, thread| {
            let publisher = session.declare_publisher(key.to_owned()).wait().unwrap();
            publisher.put(thread.to_string()).wait().unwrap();
            publisher
        },
        |round, key, publishers| {
            received.check_one_sample_per_thread(round, key);
            for publisher in &publishers {
                assert!(
                    wait_for(|| publisher.matching_status().wait().unwrap().matching()),
                    "round {round}: a publisher does not see the subscriber"
                );
            }
        },
    );
    received.check_all_rounds("test/concurrent_declare/publisher");
    test_context.close_sync();
}

fn concurrent_first_queriers(mode: WhatAmI) {
    zenoh::init_log_from_env_or("error");
    let mut test_context = TestSessions::new();
    let (queryable_session, querier_session) = open_pair(&mut test_context, mode);
    queryable_session
        .declare_queryable("test/concurrent_declare/querier/**")
        .callback(|query| {
            query
                .reply(query.key_expr().clone(), "reply")
                .wait()
                .unwrap()
        })
        .background()
        .wait()
        .unwrap();
    // A `get` on a plain string declares nothing.
    assert!(wait_for(|| {
        let replies = querier_session
            .get("test/concurrent_declare/querier/probe")
            .timeout(TIMEOUT)
            .wait()
            .unwrap();
        replies.into_iter().any(|reply| reply.result().is_ok())
    }));

    race(
        &querier_session,
        "test/concurrent_declare/querier",
        |session, key, _| {
            let querier = session
                .declare_querier(key.to_owned())
                .timeout(TIMEOUT)
                .wait()
                .unwrap();
            let replies = querier.get().wait().unwrap();
            let answered = replies.into_iter().any(|reply| reply.result().is_ok());
            (querier, answered)
        },
        |round, _, queriers| {
            let answered = queriers.iter().filter(|(_, answered)| *answered).count();
            assert_eq!(
                answered, THREADS,
                "round {round}: {answered} of {THREADS} first queries answered"
            );
            for (querier, _) in &queriers {
                assert!(
                    wait_for(|| querier.matching_status().wait().unwrap().matching()),
                    "round {round}: a querier does not see the queryable"
                );
            }
        },
    );
    test_context.close_sync();
}

#[test]
fn concurrent_first_publishers_peer() {
    concurrent_first_publishers(WhatAmI::Peer);
}

#[test]
fn concurrent_first_publishers_client() {
    concurrent_first_publishers(WhatAmI::Client);
}

#[test]
fn concurrent_first_queriers_peer() {
    concurrent_first_queriers(WhatAmI::Peer);
}

#[test]
fn concurrent_first_queriers_client() {
    concurrent_first_queriers(WhatAmI::Client);
}

#[test]
fn concurrent_first_key_expressions() {
    zenoh::init_log_from_env_or("error");
    let mut test_context = TestSessions::new();
    let (subscriber_session, publisher_session) = open_pair(&mut test_context, WhatAmI::Peer);
    let received = Received::subscribe(&subscriber_session, "test/concurrent_declare/keyexpr/**");
    received.wait_reachable_from(&publisher_session, "test/concurrent_declare/keyexpr/probe");

    race(
        &publisher_session,
        "test/concurrent_declare/keyexpr",
        |session, key, thread| {
            let key_expr = session.declare_keyexpr(key.to_owned()).wait().unwrap();
            session.put(&key_expr, thread.to_string()).wait().unwrap();
            key_expr
        },
        |round, key, key_exprs| {
            received.check_one_sample_per_thread(round, key);
            for key_expr in key_exprs {
                publisher_session.undeclare(key_expr).wait().unwrap();
            }
        },
    );
    received.check_all_rounds("test/concurrent_declare/keyexpr");
    test_context.close_sync();
}
