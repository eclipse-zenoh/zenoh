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

use std::sync::atomic::{AtomicUsize, Ordering};

use zenoh::sample::SampleKind;

use super::*;
use crate::MissDetectionConfig;

#[derive(Clone, Copy)]
enum Shutdown {
    Undeclare,
    Drop,
    Session,
    BackgroundSession,
}

async fn check_recovery_shutdown(shutdown: Shutdown, periodic: bool) {
    let session = isolated_session().await;
    let key = "test/ext/recovery/shutdown";
    let delay = Duration::from_millis(10);
    let publisher = session
        .declare_publisher(key)
        .advanced()
        .sample_miss_detection(MissDetectionConfig::default())
        .publisher_detection()
        .wait()
        .unwrap();
    let id = publisher.id();
    let observer = session
        .liveliness()
        .declare_subscriber(format!("{key}/@adv/sub/**"))
        .wait()
        .unwrap();
    let query_count = Arc::new(AtomicUsize::new(0));
    let _cache = session
        .declare_queryable(format!("{key}/@adv/**"))
        .callback({
            let query_count = query_count.clone();
            move |query| {
                if query.parameters().get("_sn").is_some() {
                    query_count.fetch_add(1, Ordering::SeqCst);
                }
            }
        })
        .wait()
        .unwrap();
    let recovery = if periodic {
        RecoveryConfig::default().periodic_queries(delay)
    } else {
        RecoveryConfig::default().fragments_recovery_delay(delay)
    };
    let mut sub = session
        .declare_subscriber(key)
        .advanced()
        .history(HistoryConfig::default().detect_late_publishers())
        .recovery(recovery)
        .subscriber_detection()
        .wait()
        .unwrap();
    assert_eq!(
        ztimeout!(observer.recv_async()).unwrap().kind(),
        SampleKind::Put
    );
    wait_for(|| {
        zlock!(sub.statesref)
            .sequenced_states
            .peek(&id)
            .is_some_and(|source| source.alive && source.pending_queries == 0)
    })
    .await;

    // Keep an independent State owner alive through shutdown: token release
    // and cancellation must not depend on the last Arc being dropped.
    let misses = sub.sample_miss_listener().wait().unwrap();
    let weak_state = Arc::downgrade(&sub.statesref);
    let publication = session.put(key, "ab").source_info(SourceInfo::new(id, 0));
    if periodic {
        publication.wait().unwrap();
    } else {
        publication.frag_info(FragInfo::new(2, 0)).wait().unwrap();
    }
    wait_for(|| query_count.load(Ordering::SeqCst) != 0).await;
    let (dispatch_cancel, timers) = {
        let states = zlock!(sub.statesref);
        let source = states.sequenced_states.peek(&id).unwrap();
        let timers: Vec<_> = [
            source.frag_recovery_task.as_ref(),
            source.periodic_task.as_ref(),
            Some(&states._gc_task),
        ]
        .into_iter()
        .flatten()
        .map(AbortOnDropHandle::abort_handle)
        .collect();
        (source.frag_dispatch_cancel.clone(), timers)
    };

    match shutdown {
        Shutdown::Undeclare => sub.undeclare().wait().unwrap(),
        Shutdown::Drop => drop(sub),
        Shutdown::Session => {
            ztimeout!(session.close()).unwrap();
            drop(sub);
        }
        Shutdown::BackgroundSession => {
            sub.set_background_impl(true);
            drop(sub);
            ztimeout!(session.close()).unwrap();
        }
    }
    if matches!(shutdown, Shutdown::Undeclare | Shutdown::Drop) {
        assert_eq!(
            ztimeout!(observer.recv_async()).unwrap().kind(),
            SampleKind::Delete
        );
    }
    {
        let states = weak_state.upgrade().unwrap();
        let states = zlock!(states);
        assert!(states.callback.is_none());
        assert!(states.miss_handlers.is_empty());
        assert!(states.subscriber_liveliness_token.is_none());
        assert!(states.sequenced_states.is_empty());
        assert!(states.timestamped_states.is_empty());
        assert!(states.query_cancel.is_cancelled());
        assert!(dispatch_cancel.is_cancelled());
    }
    // Wait for abort to finish any synchronous tick already executing before
    // checking that no new recovery is issued.
    wait_for(|| timers.iter().all(tokio::task::AbortHandle::is_finished)).await;
    let stopped_at = query_count.load(Ordering::SeqCst);
    tokio::time::sleep(delay * 10).await;
    assert_eq!(query_count.load(Ordering::SeqCst), stopped_at);
    assert!(misses.try_recv().is_err());
    drop(misses);
    wait_for(|| weak_state.upgrade().is_none()).await;
    ztimeout!(session.close()).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undeclare_stops_recovery_and_releases_liveliness() {
    for periodic in [false, true] {
        check_recovery_shutdown(Shutdown::Undeclare, periodic).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drop_stops_recovery_and_releases_liveliness() {
    for periodic in [false, true] {
        check_recovery_shutdown(Shutdown::Drop, periodic).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_close_stops_recovery() {
    for shutdown in [Shutdown::Session, Shutdown::BackgroundSession] {
        for periodic in [false, true] {
            check_recovery_shutdown(shutdown, periodic).await;
        }
    }
}

/// Held queries must release their handlers on undeclaration, well before the
/// query timeout. Global-history completion must not restart recovery.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undeclare_cancels_outstanding_history_and_fragment_queries() {
    for history in [false, true] {
        let session = isolated_session().await;
        let key = KeyExpr::try_from("test/ext/recovery/held").unwrap();
        let id = EntityGlobalId::new(session.zid(), 7);
        let cache = session
            .declare_queryable(format!("{key}/@adv/**"))
            .wait()
            .unwrap();
        let builder = session
            .declare_subscriber(&key)
            .advanced()
            .query_timeout(Duration::from_secs(60))
            .recovery(
                RecoveryConfig::default()
                    .periodic_queries(Duration::from_secs(60))
                    .fragments_recovery_delay(Duration::from_secs(60)),
            );
        let builder = if history {
            builder.history(HistoryConfig::default())
        } else {
            builder
        };
        let sub = builder.wait().unwrap();
        if !history {
            session
                .put(&key, "cd")
                .source_info(SourceInfo::new(id, 0))
                .frag_info(FragInfo::new(2, 1))
                .wait()
                .unwrap();
        }
        let query = ztimeout!(cache.recv_async()).unwrap();
        if history {
            query
                .reply_sample(fragment(&key, id, 0, 0, 2, "ab"))
                .wait()
                .unwrap();
        }
        let weak_state = Arc::downgrade(&sub.statesref);
        let before = Instant::now();
        sub.undeclare().wait().unwrap();
        assert!(before.elapsed() < Duration::from_secs(5));
        tokio::time::timeout(
            Duration::from_secs(5),
            wait_for(|| weak_state.upgrade().is_none()),
        )
        .await
        .expect("held query retained the undeclared subscriber");
        // The queryable still owns its query; a late reply/completion is harmless.
        query
            .reply_sample(whole(&key, id, 0, "abcd"))
            .wait()
            .unwrap();
        drop(query);
        assert!(cache.try_recv().unwrap().is_none());
        ztimeout!(session.close()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_timers_do_not_own_subscriber_state() {
    let session = isolated_session().await;
    let key = KeyExpr::try_from("test/ext/recovery/weak").unwrap();
    let id = EntityGlobalId::new(session.zid(), 7);
    let statesref = frag_recovery_state(&session, &key, Arc::new(Mutex::new(Vec::new())));
    let delay = Duration::from_secs(60);
    {
        let mut states = zlock!(statesref);
        handle_sample(&mut states, fragment(&key, id, 0, 0, 2, "ab"));
        let source = states.sequenced_states.peek_mut(&id).unwrap();
        source.arm_fragment_recovery(&statesref, id, delay);
        source.periodic_task = RepliesHandler::spawn_periodic(&statesref, Some(delay), id);
    }
    let weak_state = Arc::downgrade(&statesref);
    drop(statesref);
    assert!(weak_state.upgrade().is_none());
    ztimeout!(session.close()).unwrap();
}

/// Auxiliary callbacks can outlive the data callback while the subscriber's
/// fields are being dropped. They must not recreate sources after shutdown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn late_discovery_and_heartbeats_do_not_restart_recovery() {
    let session = isolated_session().await;
    let key = "test/ext/recovery/late";
    let queries = Arc::new(AtomicUsize::new(0));
    let _cache = session
        .declare_queryable(format!("{key}/@adv/**"))
        .callback({
            let queries = queries.clone();
            move |_| {
                queries.fetch_add(1, Ordering::SeqCst);
            }
        })
        .wait()
        .unwrap();
    let AdvancedSubscriber {
        subscriber,
        statesref,
        liveliness_subscriber: _liveliness,
        heartbeat_subscriber: _heartbeat,
        ..
    } = session
        .declare_subscriber(key)
        .advanced()
        .history(HistoryConfig::default().detect_late_publishers())
        .recovery(RecoveryConfig::default().heartbeat())
        .wait()
        .unwrap();
    subscriber.undeclare().wait().unwrap();
    let stopped_at = queries.load(Ordering::SeqCst);
    let zid = session.zid();
    let heartbeat_key = format!("{key}/@adv/pub/{zid}/7/_");
    let mut tokens = Vec::new();
    for token_key in [
        heartbeat_key.clone(),
        format!("{key}/@adv/pub/{zid}/uhlc/_"),
        format!("{key}/@adv/pub/not-a-zid/7/_"),
    ] {
        tokens.push(
            session
                .liveliness()
                .declare_token(token_key)
                .wait()
                .unwrap(),
        );
    }
    session
        .put(heartbeat_key, crate::z_serialize(&1u32))
        .wait()
        .unwrap();
    {
        let states = zlock!(statesref);
        assert!(states.sequenced_states.is_empty());
        assert!(states.timestamped_states.is_empty());
        assert_eq!(states.global_pending_queries, 0);
    }
    assert_eq!(queries.load(Ordering::SeqCst), stopped_at);
    drop(tokens);
    ztimeout!(session.close()).unwrap();
}
