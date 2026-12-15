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
use std::{
    any::Any,
    cell::OnceCell,
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
};

use arc_swap::ArcSwapOption;
use zenoh_protocol::{
    core::Reliability,
    network::{
        interest::Interest, Declare, NetworkBodyMut, NetworkMessage, NetworkMessageExt as _,
        NetworkMessageMut, Push, Request, Response, ResponseFinal,
    },
};
use zenoh_transport::{multicast::TransportMulticast, unicast::TransportUnicast};

use super::{EPrimitives, Primitives};
use crate::net::routing::{
    dispatcher::face::{Face, WeakFace},
    gateway::{InterceptorCacheValueType, Resource},
    interceptor::{has_interceptor, InterceptorContext, InterceptorTrait, InterceptorsChain},
    RoutingContext,
};

pub struct Mux {
    pub handler: TransportUnicast,
    pub(crate) interceptor: ArcSwapOption<InterceptorsChain>,
    pub(crate) face: OnceLock<WeakFace>,
    /// Whether the messages of the face are still deferred. See [`Mux::new_deferred`].
    deferred: AtomicBool,
    /// Messages held while `deferred`, in the order they were sent.
    /// `None` once they have all been handed to the transport.
    pending: Mutex<Option<VecDeque<NetworkMessage>>>,
    /// Notified when `pending` becomes `None`.
    flushed: Condvar,
}

impl Mux {
    /// Creates a [`Mux`] that defers outgoing messages until [`Mux::flush`] is called.
    ///
    /// When a transport is established, the router sends the declarations of the whole
    /// session to the new face from the thread that establishes the transport, part of them
    /// while holding the routing tables. Scheduling them right away blocks that thread as
    /// soon as they exceed what the transmission queue and the socket can hold. The
    /// thread is a worker of the runtime that drives the I/O of the link, and the link does
    /// not read until that thread returns, so the transport can no longer make progress
    /// and neither can the publications that wait for the routing tables.
    ///
    /// Deferring lets the router return without blocking. The caller then schedules the
    /// held messages with [`Mux::flush`], away from the async runtime workers. Until then:
    ///
    /// - Declarations, interests and responses are held in order, whatever their priority
    ///   and congestion control. Their sender cannot wait: it may be the task that reads
    ///   the link of this face, and two peers that stop reading while they flush stall each
    ///   other. Their number is bounded by the routing state and by the requests of the
    ///   peer, but the size of the responses is not.
    /// - Data and requests follow their congestion control: the sender waits for the flush
    ///   if they are not droppable, and they are dropped otherwise. They are never sent to
    ///   the face they come from, so the link keeps reading while a sender waits.
    ///
    /// Later messages may refer to key expressions declared by held ones, so nothing goes
    /// to the transport before the held messages.
    pub(crate) fn new_deferred(handler: TransportUnicast, interceptor: InterceptorsChain) -> Mux {
        Mux {
            handler,
            face: OnceLock::new(),
            interceptor: ArcSwapOption::new(interceptor.into()),
            deferred: AtomicBool::new(true),
            pending: Mutex::new(Some(VecDeque::new())),
            flushed: Condvar::new(),
        }
    }

    /// Schedules the messages held since [`Mux::new_deferred`], then lets the following
    /// ones go straight to the transport.
    ///
    /// This blocks while the transmission queue is full.
    pub(crate) fn flush(&self) {
        loop {
            let messages = {
                let mut pending = zlock!(self.pending);
                match pending.as_mut() {
                    Some(messages) if !messages.is_empty() => std::mem::take(messages),
                    _ => {
                        // Stop holding under the same lock that found nothing held, or
                        // a message held in between would be lost.
                        *pending = None;
                        break;
                    }
                }
            };
            for mut msg in messages {
                if self.handler.schedule(msg.as_mut()).is_err() {
                    tracing::debug!("Transport closed while flushing the deferred messages");
                    return self.discard_deferred();
                }
            }
        }
        self.deferred.store(false, Ordering::Release);
        self.flushed.notify_all();
    }

    /// Stops deferring and drops the messages that are still held.
    pub(crate) fn discard_deferred(&self) {
        *zlock!(self.pending) = None;
        self.deferred.store(false, Ordering::Release);
        self.flushed.notify_all();
    }

    /// Whether `msg` would be dropped instead of being sent because the face is deferred.
    #[inline(always)]
    fn drops_deferred(&self, msg: &NetworkMessageMut) -> bool {
        self.deferred.load(Ordering::Acquire) && msg.is_droppable()
    }

    #[inline(always)]
    fn transmit(&self, msg: NetworkMessageMut) -> bool {
        if self.deferred.load(Ordering::Acquire) {
            return self.transmit_deferred(msg);
        }
        self.handler.schedule(msg).unwrap_or(false)
    }

    #[cold]
    fn transmit_deferred(&self, msg: NetworkMessageMut) -> bool {
        let mut pending = zlock!(self.pending);
        if matches!(
            msg.body,
            NetworkBodyMut::Push(_) | NetworkBodyMut::Request(_)
        ) {
            // The face is congested until the held messages are scheduled.
            if pending.is_some() && msg.is_droppable() {
                return false;
            }
            while pending.is_some() {
                pending = self
                    .flushed
                    .wait(pending)
                    .expect("waiting on `Mux::flushed` should not fail");
            }
        } else if let Some(messages) = pending.as_mut() {
            messages.push_back(msg.to_owned());
            return true;
        }
        drop(pending);
        self.handler.schedule(msg).unwrap_or(false)
    }

    #[inline(always)]
    fn can_schedule(&self, msg: &mut NetworkMessageMut) -> bool {
        if !has_interceptor(&self.interceptor) {
            return true;
        }
        match self.interceptor.load().as_ref() {
            Some(interceptor) => interceptor.intercept(
                msg,
                &mut MuxContext {
                    mux: self,
                    cache: OnceCell::new(),
                    expr: OnceCell::new(),
                },
            ),
            None => true,
        }
    }

    #[inline(always)]
    fn schedule(&self, mut msg: NetworkMessageMut) -> bool {
        self.can_schedule(&mut msg) && self.transmit(msg)
    }
}

struct MuxContext<'a> {
    mux: &'a Mux,
    cache: OnceCell<InterceptorCacheValueType>,
    expr: OnceCell<String>,
}

impl MuxContext<'_> {
    fn prefix(&self, msg: &NetworkMessageMut) -> Option<Arc<Resource>> {
        if let Some(wire_expr) = msg.wire_expr() {
            let wire_expr = wire_expr.to_owned();
            if let Some(face) = self.mux.face.get().and_then(|f| f.upgrade()) {
                let rtables = zread!(face.tables.tables);
                if let Some(prefix) = rtables
                    .data
                    .get_sent_mapping(&face.state, &wire_expr.scope, wire_expr.mapping)
                    .cloned()
                {
                    return Some(prefix);
                }
            }
        }
        None
    }
}

impl InterceptorContext for MuxContext<'_> {
    fn face(&self) -> Option<Face> {
        self.mux.face.get().and_then(|f| f.upgrade())
    }

    fn full_expr(&self, msg: &NetworkMessageMut) -> Option<&str> {
        if self.expr.get().is_none() {
            if let Some(wire_expr) = msg.wire_expr() {
                if let Some(prefix) = self.prefix(msg) {
                    self.expr
                        .set(prefix.expr().to_string() + wire_expr.suffix.as_ref())
                        .ok();
                }
            }
        }
        self.expr.get().map(|x| x.as_str())
    }
    fn get_cache(&self, msg: &NetworkMessageMut) -> Option<&Box<dyn Any + Send + Sync>> {
        if self.cache.get().is_none() && msg.wire_expr().is_some_and(|we| !we.has_suffix()) {
            if let Some(prefix) = self.prefix(msg) {
                if let Some(face) = self.mux.face.get().and_then(|f| f.upgrade()) {
                    // TODO interceptor can change between the initial load and the cache load
                    if let Some(cache) = self
                        .mux
                        .interceptor
                        .load()
                        .as_ref()
                        .and_then(|i| prefix.get_egress_cache(&face, i))
                    {
                        self.cache.set(cache).ok();
                    }
                }
            }
        }
        self.cache.get().and_then(|c| c.get_ref().as_ref())
    }
}

impl EPrimitives for Mux {
    fn send_interest(&self, ctx: RoutingContext<&mut Interest>) -> bool {
        let interest_id = ctx.msg.id;

        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Interest(ctx.msg),
            reliability: Reliability::Reliable,
        };
        let mut ctx = RoutingContext {
            msg: (),
            full_expr: ctx.full_expr,
        };

        if self.interceptor.load().intercept(&mut msg, &mut ctx) {
            self.transmit(msg)
        } else {
            // send declare final to avoid timeout on blocked interest
            if let Some(face) = self.face.get().and_then(|f| f.upgrade()) {
                face.reject_interest(interest_id);
            }
            false
        }
    }

    fn send_declare(&self, ctx: RoutingContext<&mut Declare>) -> bool {
        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Declare(ctx.msg),
            reliability: Reliability::Reliable,
        };
        let mut ctx = RoutingContext {
            msg: (),
            full_expr: ctx.full_expr,
        };

        self.interceptor.load().intercept(&mut msg, &mut ctx) && self.transmit(msg)
    }

    fn send_push(&self, msg: &mut Push, reliability: Reliability) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::Push(msg),
            reliability,
        };
        self.schedule(msg)
    }

    fn send_request(&self, msg: &mut Request) -> bool {
        let qos = msg.ext_qos;
        let request_id = msg.id;
        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Request(msg),
            reliability: Reliability::Reliable,
        };
        // A request dropped while the face is deferred is answered like a rejected one,
        // so that the querier does not wait for its timeout.
        if self.can_schedule(&mut msg) && !self.drops_deferred(&msg) {
            self.transmit(msg)
        } else {
            match self.face.get().and_then(|f| f.upgrade()) {
                Some(face) => face.send_response_final(&mut ResponseFinal {
                    rid: request_id,
                    ext_qos: qos,
                    ext_tstamp: None,
                }),
                None => tracing::error!("Uninitialized multiplexer!"),
            }
            false
        }
    }

    fn send_response(&self, msg: &mut Response) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::Response(msg),
            reliability: Reliability::Reliable,
        };
        self.schedule(msg)
    }

    fn send_response_final(&self, msg: &mut ResponseFinal) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::ResponseFinal(msg),
            reliability: Reliability::Reliable,
        };
        self.schedule(msg)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub struct McastMux {
    pub handler: TransportMulticast,
    pub(crate) face: OnceLock<Face>,
    pub(crate) interceptor: ArcSwapOption<InterceptorsChain>,
}

impl McastMux {
    pub(crate) fn new(handler: TransportMulticast, interceptor: InterceptorsChain) -> McastMux {
        McastMux {
            handler,
            face: OnceLock::new(),
            interceptor: ArcSwapOption::new(interceptor.into()),
        }
    }

    #[inline(always)]
    fn can_schedule(&self, msg: &mut NetworkMessageMut) -> bool {
        match self.interceptor.load().as_ref() {
            Some(interceptor) => interceptor.intercept(
                msg,
                &mut McastMuxContext {
                    mux: self,
                    cache: OnceCell::new(),
                    expr: OnceCell::new(),
                },
            ),
            None => true,
        }
    }

    #[inline(always)]
    fn schedule(&self, mut msg: NetworkMessageMut) -> bool {
        self.can_schedule(&mut msg) && self.handler.schedule(msg).unwrap_or(false)
    }
}

struct McastMuxContext<'a> {
    mux: &'a McastMux,
    cache: OnceCell<InterceptorCacheValueType>,
    expr: OnceCell<String>,
}

impl McastMuxContext<'_> {
    fn prefix(&self, msg: &NetworkMessageMut) -> Option<Arc<Resource>> {
        if let Some(wire_expr) = msg.wire_expr() {
            let wire_expr = wire_expr.to_owned();
            if let Some(face) = self.mux.face.get() {
                let rtables = zread!(face.tables.tables);

                if let Some(prefix) = rtables
                    .data
                    .get_sent_mapping(&face.state, &wire_expr.scope, wire_expr.mapping)
                    .cloned()
                {
                    return Some(prefix);
                }
            }
        }
        None
    }
}

impl InterceptorContext for McastMuxContext<'_> {
    fn face(&self) -> Option<Face> {
        self.mux.face.get().cloned()
    }

    fn full_expr(&self, msg: &NetworkMessageMut) -> Option<&str> {
        if self.expr.get().is_none() {
            if let Some(wire_expr) = msg.wire_expr() {
                if let Some(prefix) = self.prefix(msg) {
                    self.expr
                        .set(prefix.expr().to_string() + wire_expr.suffix.as_ref())
                        .ok();
                }
            }
        }
        self.expr.get().map(|x| x.as_str())
    }
    fn get_cache(&self, msg: &NetworkMessageMut) -> Option<&Box<dyn Any + Send + Sync>> {
        if self.cache.get().is_none() && msg.wire_expr().is_some_and(|we| !we.has_suffix()) {
            if let Some(prefix) = self.prefix(msg) {
                if let Some(face) = self.mux.face.get() {
                    // TODO interceptor can change between the initial load and the cache load
                    if let Some(cache) = self
                        .mux
                        .interceptor
                        .load()
                        .as_ref()
                        .and_then(|i| prefix.get_egress_cache(face, i))
                    {
                        self.cache.set(cache).ok();
                    }
                }
            }
        }
        self.cache.get().and_then(|c| c.get_ref().as_ref())
    }
}

impl EPrimitives for McastMux {
    fn send_interest(&self, ctx: RoutingContext<&mut Interest>) -> bool {
        let interest_id = ctx.msg.id;

        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Interest(ctx.msg),
            reliability: Reliability::Reliable,
        };
        let mut ctx = RoutingContext {
            msg: (),
            full_expr: ctx.full_expr,
        };

        if self.interceptor.load().intercept(&mut msg, &mut ctx) {
            self.handler.schedule(msg).unwrap_or(false)
        } else {
            // send declare final to avoid timeout on blocked interest
            if let Some(face) = self.face.get() {
                face.reject_interest(interest_id);
            }
            false
        }
    }

    fn send_declare(&self, ctx: RoutingContext<&mut Declare>) -> bool {
        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Declare(ctx.msg),
            reliability: Reliability::Reliable,
        };
        let mut ctx = RoutingContext {
            msg: (),
            full_expr: ctx.full_expr,
        };

        if self.interceptor.load().intercept(&mut msg, &mut ctx) {
            self.handler.schedule(msg).unwrap_or(false)
        } else {
            false
        }
    }

    fn send_push(&self, msg: &mut Push, reliability: Reliability) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::Push(msg),
            reliability,
        };
        self.schedule(msg)
    }

    fn send_request(&self, msg: &mut Request) -> bool {
        let request_id = msg.id;
        let qos = msg.ext_qos;
        let mut msg = NetworkMessageMut {
            body: NetworkBodyMut::Request(msg),
            reliability: Reliability::Reliable,
        };
        if self.can_schedule(&mut msg) {
            self.handler.schedule(msg).unwrap_or(false)
        } else {
            match self.face.get() {
                Some(face) => face.send_response_final(&mut ResponseFinal {
                    rid: request_id,
                    ext_qos: qos,
                    ext_tstamp: None,
                }),
                None => tracing::error!("Uninitialized multiplexer!"),
            }
            false
        }
    }

    fn send_response(&self, msg: &mut Response) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::Response(msg),
            reliability: Reliability::Reliable,
        };
        self.schedule(msg)
    }

    fn send_response_final(&self, msg: &mut ResponseFinal) -> bool {
        let msg = NetworkMessageMut {
            body: NetworkBodyMut::ResponseFinal(msg),
            reliability: Reliability::Reliable,
        };
        self.schedule(msg)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(all(test, feature = "test"))]
mod tests {
    use std::{
        sync::{mpsc, Arc, Mutex},
        thread,
        time::Duration,
    };

    use zenoh_protocol::{
        core::{CongestionControl, Priority, Reliability, WhatAmI, ZenohIdProto},
        network::{
            push::ext::QoSType, Declare, NetworkBody, NetworkBodyMut, NetworkMessage,
            NetworkMessageMut, Push, ResponseFinal,
        },
    };
    use zenoh_transport::unicast::test_helpers::mock_transport_unicast;

    use super::Mux;
    use crate::net::routing::interceptor::InterceptorsChain;

    fn qos(congestion_control: CongestionControl) -> QoSType {
        QoSType::new(Priority::DEFAULT, congestion_control, false)
    }

    fn push(congestion_control: CongestionControl) -> Push {
        let mut push = Push::rand();
        push.ext_qos = qos(congestion_control);
        push
    }

    fn kind(msg: &NetworkMessage) -> &'static str {
        match msg.body {
            NetworkBody::Declare(_) => "declare",
            NetworkBody::Push(_) => "push",
            NetworkBody::ResponseFinal(_) => "response_final",
            _ => "other",
        }
    }

    #[test]
    fn deferred_mux_holds_control_and_applies_congestion_control_to_data() {
        let scheduled = Arc::new(Mutex::new(Vec::new()));
        let (transport, _inner) = mock_transport_unicast(
            ZenohIdProto::default(),
            WhatAmI::Peer,
            Arc::new({
                let scheduled = scheduled.clone();
                move |msg| scheduled.lock().unwrap().push(kind(&msg))
            }),
        );
        let mux = Arc::new(Mux::new_deferred(transport, InterceptorsChain::empty()));

        // Control messages are held, even when they are droppable
        assert!(mux.transmit(NetworkMessageMut {
            body: NetworkBodyMut::Declare(&mut Declare::rand()),
            reliability: Reliability::Reliable,
        }));
        let mut response_final = ResponseFinal::rand();
        response_final.ext_qos = qos(CongestionControl::Drop);
        assert!(mux.transmit(NetworkMessageMut {
            body: NetworkBodyMut::ResponseFinal(&mut response_final),
            reliability: Reliability::Reliable,
        }));

        // Droppable data is dropped
        assert!(!mux.transmit(NetworkMessageMut {
            body: NetworkBodyMut::Push(&mut push(CongestionControl::Drop)),
            reliability: Reliability::Reliable,
        }));

        // Non droppable data waits for the flush
        let (done_tx, done_rx) = mpsc::channel();
        let sender = thread::spawn({
            let mux = mux.clone();
            move || {
                let sent = mux.transmit(NetworkMessageMut {
                    body: NetworkBodyMut::Push(&mut push(CongestionControl::Block)),
                    reliability: Reliability::Reliable,
                });
                done_tx.send(sent).unwrap();
            }
        });
        assert!(done_rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(scheduled.lock().unwrap().is_empty());

        mux.flush();
        assert!(done_rx.recv_timeout(Duration::from_secs(10)).unwrap());
        sender.join().unwrap();
        assert_eq!(
            *scheduled.lock().unwrap(),
            ["declare", "response_final", "push"]
        );

        // Once flushed, messages go straight to the transport
        assert!(mux.transmit(NetworkMessageMut {
            body: NetworkBodyMut::Push(&mut push(CongestionControl::Drop)),
            reliability: Reliability::Reliable,
        }));
        assert_eq!(scheduled.lock().unwrap().len(), 4);
    }
}
