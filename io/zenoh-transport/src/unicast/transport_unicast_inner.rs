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

use std::{fmt::DebugStruct, sync::Arc, time::Duration};

use async_trait::async_trait;
use futures::future::BoxFuture;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard};
use zenoh_link::Link;
use zenoh_protocol::{
    core::{Bound, RegionName, WhatAmI, ZenohIdProto},
    network::NetworkMessageMut,
    transport::TransportSn,
};
use zenoh_result::ZResult;

use super::link::{LinkUnicastWithOpenAck, MaybeOpenAck};
use crate::{
    unicast::{link::TransportLinkUnicast, TransportConfigUnicast},
    TransportPeerEventHandler,
};

pub(crate) type LinkError = (
    zenoh_result::Error,
    TransportLinkUnicast,
    Option<TransportLinkUnicast>,
    u8,
);
pub(crate) type TransportError = (zenoh_result::Error, Arc<dyn TransportUnicastTrait>, u8);
pub(crate) enum InitTransportError {
    Link(Box<LinkError>),
    Transport(TransportError),
}

pub(crate) type AddLinkResult<'a> = Result<
    (
        Box<dyn FnOnce() + Send + Sync + 'a>,
        Box<dyn FnOnce() + Send + Sync + 'a>,
        MaybeOpenAck,
        AsyncMutexGuard<'a, TransportStatus>,
    ),
    LinkError,
>;
pub(crate) type InitTransportResult = Result<Arc<dyn TransportUnicastTrait>, InitTransportError>;

pub(crate) enum TransportStatus {
    Uninitialized,
    Alive,
    // Keep the link shutdown future alive if the caller stops waiting for close.
    Closing(BoxFuture<'static, Option<Arc<dyn TransportPeerEventHandler>>>),
    // Links are down and the close notification has been claimed. Deregistration
    // can still be pending while the status lock is held.
    Closed,
}

tokio::task_local! {
    static CLOSE_NOTIFICATIONS: Vec<Arc<AsyncMutex<TransportStatus>>>;
}

pub(super) fn is_notifying_closed(status: &Arc<AsyncMutex<TransportStatus>>) -> bool {
    CLOSE_NOTIFICATIONS
        .try_with(|active| active.iter().any(|other| Arc::ptr_eq(other, status)))
        .unwrap_or(false)
}

pub(super) fn notify_closed(
    status: &Arc<AsyncMutex<TransportStatus>>,
    callback: &dyn TransportPeerEventHandler,
) {
    // A synchronous close from this callback can skip the transports already being
    // closed on its call stack. Other tasks still wait for the status lock.
    let mut active = CLOSE_NOTIFICATIONS
        .try_with(Clone::clone)
        .unwrap_or_default();
    active.push(status.clone());
    CLOSE_NOTIFICATIONS.sync_scope(active, || callback.closed());
}

/*************************************/
/*      UNICAST TRANSPORT TRAIT      */
/*************************************/
#[async_trait]
pub(crate) trait TransportUnicastTrait: Send + Sync {
    /*************************************/
    /*            ACCESSORS              */
    /*************************************/
    fn set_callback(&self, callback: Arc<dyn TransportPeerEventHandler>);

    fn status(&self) -> &Arc<AsyncMutex<TransportStatus>>;
    fn get_zid(&self) -> ZenohIdProto;
    fn get_whatami(&self) -> WhatAmI;
    fn get_callback(&self) -> Option<Arc<dyn TransportPeerEventHandler>>;
    fn get_links(&self) -> Vec<Link>;
    fn get_auth_ids(&self) -> super::authentication::TransportAuthId;
    #[cfg(feature = "shared-memory")]
    fn is_shm(&self) -> bool;
    fn is_qos(&self) -> bool;
    fn region_name(&self) -> Option<RegionName>;
    fn get_bound(&self) -> Option<Bound>;
    fn get_config(&self) -> &TransportConfigUnicast;
    #[cfg(feature = "stats")]
    fn stats(&self) -> zenoh_stats::TransportStats;

    /*************************************/
    /*               LINK                */
    /*************************************/
    async fn add_link(
        &self,
        link: LinkUnicastWithOpenAck,
        other_initial_sn: TransportSn,
        other_lease: Duration,
    ) -> AddLinkResult;

    /*************************************/
    /*                TX                 */
    /*************************************/
    /// Returns if the message has successfully been sent.
    fn schedule(&self, msg: NetworkMessageMut) -> ZResult<bool>;

    /*************************************/
    /*            TERMINATION            */
    /*************************************/
    async fn close(&self, reason: u8) -> ZResult<()>;

    /// Close a specific link within this transport.
    ///
    /// If the transport has multiple links (multilink), only the specified
    /// link is closed and the transport remains alive. If this is the last
    /// link, the entire transport is closed.
    async fn close_link(&self, link: Link) -> ZResult<()>;

    fn add_debug_fields<'a, 'b: 'a, 'c>(
        &self,
        s: &'c mut DebugStruct<'a, 'b>,
    ) -> &'c mut DebugStruct<'a, 'b> {
        s
    }
}
