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

//! ⚠️ WARNING ⚠️
//!
//! This module is intended for Zenoh's internal use.
//!
//! [Click here for Zenoh's documentation](https://docs.rs/zenoh/latest/zenoh)
mod adminspace;
pub mod orchestrator;
mod region;
mod scouting;

#[cfg(all(feature = "unstable", feature = "shared-memory"))]
use std::future::IntoFuture;
#[cfg(all(feature = "plugins", feature = "unstable"))]
use std::sync::{Mutex, MutexGuard};
#[cfg(feature = "unstable")]
use std::sync::{OnceLock, RwLock};
use std::{
    any::Any,
    collections::HashSet,
    fmt,
    ops::Deref,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Weak,
    },
    time::Duration,
};

pub use adminspace::AdminSpace;
use async_trait::async_trait;
use futures::Future;
pub use scouting::Scouting;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uhlc::{HLCBuilder, HLC};
use zenoh_config::{
    unwrap_or_default, ExpandedConfig, GenericConfig, IConfig, ModeDependent, ZenohId,
};
#[allow(unused_imports)]
use zenoh_core::polyfill::*;
#[cfg(all(feature = "unstable", feature = "shared-memory"))]
use zenoh_core::{Resolvable, Wait};
use zenoh_keyexpr::OwnedNonWildKeyExpr;
use zenoh_link::EndPoint;
use zenoh_plugin_trait::{PluginStartArgs, StructVersion};
use zenoh_protocol::{
    core::{Locator, Region, WhatAmI, ZenohIdProto},
    network::NetworkMessageMut,
};
use zenoh_result::{bail, ZResult};
use zenoh_runtime::ZRuntime;
#[cfg(feature = "shared-memory")]
use zenoh_shm::api::{
    client_storage::ShmClientStorage,
    protocol_implementations::posix::posix_shm_provider_backend::PosixShmProviderBackend,
    provider::shm_provider::ShmProvider,
};
#[cfg(feature = "shared-memory")]
use zenoh_shm::reader::ShmReader;
use zenoh_sync::get_mut_unchecked;
use zenoh_task::TaskController;
use zenoh_transport::{
    multicast::TransportMulticast, unicast::TransportUnicast, TransportEventHandler,
    TransportManager, TransportMulticastEventHandler, TransportPeer, TransportPeerEventHandler,
};
#[cfg(unix)]
use zenoh_util::net::update_iface_cache;

use self::orchestrator::StartConditions;
use super::{
    primitives::{DeMux, EPrimitives, Primitives},
    routing::{
        self,
        gateway::Gateway,
        namespace::{ENamespace, Namespace},
    },
};
#[cfg(feature = "plugins")]
use crate::api::loader::{load_plugins, start_plugins};
#[cfg(feature = "plugins")]
use crate::api::plugins::PluginsManager;
#[cfg(feature = "unstable")]
use crate::api::timestamp_stack::{GetTimestampCallback, TimestampContext};
#[cfg(feature = "internal")]
use crate::session::CloseBuilder;
use crate::{
    api::{
        builders::close::{Closeable, Closee},
        config::{Config, Notifier},
        info::{Link, Transport},
    },
    net::routing::{
        gateway::GatewayBuilder,
        hat::{self, HatTrait},
    },
    GIT_VERSION,
};

/// State of current lazily-initialized [`ShmProvider`](ShmProvider) associated with [`Runtime`](Runtime)
#[cfg(feature = "shared-memory")]
#[zenoh_macros::unstable]
#[derive(Debug)]
pub enum ShmProviderState {
    Disabled,
    Initializing(flume::Receiver<Option<Arc<ShmProvider<PosixShmProviderBackend>>>>),
    Ready(Arc<ShmProvider<PosixShmProviderBackend>>),
    Error,
}

#[cfg(feature = "shared-memory")]
#[zenoh_macros::unstable]
impl ShmProviderState {
    pub fn into_option(self) -> <Self as Resolvable>::To {
        match self {
            ShmProviderState::Ready(provider) => Some(provider),
            _ => None,
        }
    }
}

#[cfg(feature = "shared-memory")]
#[zenoh_macros::unstable]
impl Resolvable for ShmProviderState {
    type To = Option<Arc<ShmProvider<PosixShmProviderBackend>>>;
}

#[cfg(feature = "shared-memory")]
#[zenoh_macros::unstable]
impl Wait for ShmProviderState {
    fn wait(self) -> <Self as Resolvable>::To {
        match self {
            ShmProviderState::Ready(provider) => Some(provider),
            ShmProviderState::Initializing(receiver) => receiver.recv().ok().flatten(),
            ShmProviderState::Disabled | ShmProviderState::Error => None,
        }
    }
}

#[cfg(feature = "shared-memory")]
#[zenoh_macros::unstable]
impl IntoFuture for ShmProviderState {
    type Output = <Self as Resolvable>::To;
    type IntoFuture = std::pin::Pin<Box<dyn Future<Output = <Self as IntoFuture>::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            match self {
                ShmProviderState::Ready(provider) => Some(provider),
                ShmProviderState::Initializing(receiver) => {
                    receiver.recv_async().await.ok().flatten()
                }
                ShmProviderState::Disabled | ShmProviderState::Error => None,
            }
        })
    }
}

#[cfg(feature = "unstable")]
#[derive(Default)]
struct RuntimeCallbacks {
    timestamp: Option<GetTimestampCallback>,
}

pub(crate) struct RuntimeState {
    zid: ZenohId,
    whatami: WhatAmI,
    next_id: AtomicU32,
    router: Arc<Gateway>,
    config: Notifier<ExpandedConfig>,
    manager: TransportManager,
    transport_handlers: std::sync::RwLock<Vec<Arc<dyn TransportEventHandler>>>,
    locators: std::sync::RwLock<Vec<Locator>>,
    locators_noloopback: std::sync::RwLock<Vec<Locator>>,
    hlc: Option<Arc<HLC>>,
    // TODO: lazy_hlc is added for timestamp instrumentation feature, in order to avoid breaking
    // existing logic that relies on state of hlc Option to check if timestamping is enabled or
    // not. Once ts_instrumentation is stabilized, hlc should be changed to use OnceLock instead.
    #[cfg(feature = "unstable")]
    lazy_hlc: OnceLock<Arc<HLC>>,
    #[cfg(feature = "unstable")]
    callbacks: RwLock<RuntimeCallbacks>,
    task_controller: TaskController,
    #[cfg(feature = "plugins")]
    plugins_manager: Mutex<PluginsManager>,
    start_conditions: Arc<StartConditions>,
    pending_connections: tokio::sync::Mutex<HashSet<ZenohIdProto>>,
    scouting: tokio::sync::Mutex<Option<Scouting>>,
    namespace: Option<OwnedNonWildKeyExpr>,
    #[cfg(feature = "stats")]
    stats: zenoh_stats::StatsRegistry,
    span: tracing::Span,
}

#[allow(private_interfaces)]
pub trait IRuntime: Send + Sync {
    fn hlc(&self) -> Option<&HLC>;
    fn zid(&self) -> ZenohId;
    fn whatami(&self) -> WhatAmI;
    fn next_id(&self) -> u32;
    fn is_closed(&self) -> bool;
    fn new_timestamp(&self) -> Option<uhlc::Timestamp>;
    /// Returns a timestamp for timestamp instrumentation. The boolean indicates whether the timestamp
    /// is the result of a custom user-callback or a Zenoh UHLC timestamp.
    #[cfg(feature = "unstable")]
    fn get_ts_stack_timestamp(&self, context: TimestampContext) -> (Vec<u8>, bool);
    fn get_locators(&self) -> Vec<Locator>;
    fn get_locators_noloopback(&self) -> Vec<Locator>;
    fn get_zids(&self, whatami: WhatAmI) -> Box<dyn Iterator<Item = ZenohId> + Send + Sync>;
    fn new_handler(&self, handler: Arc<dyn TransportEventHandler>);

    #[cfg(feature = "shared-memory")]
    #[zenoh_macros::unstable]
    fn get_shm_provider(&self) -> ShmProviderState;

    fn get_transports(&self) -> Box<dyn Iterator<Item = Transport> + Send + Sync>;

    fn get_transports_blocking(&self) -> Vec<Transport>;

    fn get_links(
        &self,
        transport: Option<&Transport>,
    ) -> Box<dyn Iterator<Item = Link> + Send + Sync>;

    fn new_primitives(
        &self,
        e_primitives: Arc<dyn EPrimitives + Send + Sync>,
    ) -> (usize, Arc<dyn Primitives>);

    fn matching_status_remote(
        &self,
        key_expr: &crate::key_expr::KeyExpr,
        destination: crate::sample::Locality,
        matching_type: crate::api::matching::MatchingStatusType,
        face_id: usize,
    ) -> crate::matching::MatchingStatus;

    fn get_config(&self) -> GenericConfig;
}

impl IConfig for Notifier<ExpandedConfig> {
    fn get(&self, key: &str) -> ZResult<String> {
        self.lock()
            .get_json(key)
            .map_err(|err| zerror!("{err}").into())
    }

    fn queries_default_timeout_ms(&self) -> u64 {
        let guard = self.lock();
        let config = &guard;
        unwrap_or_default!(config.queries_default_timeout())
    }

    fn insert_json5(&self, key: &str, value: &str) -> ZResult<()> {
        self.insert_json5(key, value)
    }

    fn to_json(&self) -> String {
        self.lock().to_string()
    }
}

impl IRuntime for RuntimeState {
    fn next_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    fn is_closed(&self) -> bool {
        self.task_controller.get_cancellation_token().is_cancelled()
    }

    fn new_timestamp(&self) -> Option<uhlc::Timestamp> {
        self.hlc.as_ref().map(|hlc| hlc.new_timestamp())
    }

    #[cfg(feature = "unstable")]
    fn get_ts_stack_timestamp(&self, context: TimestampContext) -> (Vec<u8>, bool) {
        let callback = zread!(self.callbacks).timestamp.clone();
        if let Some(cb) = callback {
            return (cb(context), true);
        }

        let hlc = self.hlc.as_ref().unwrap_or_else(|| {
            self.lazy_hlc.get_or_init(|| {
                Arc::new(HLCBuilder::new().with_id(uhlc::ID::from(self.zid)).build())
            })
        });

        let ts = hlc.new_timestamp();

        use zenoh_codec::{WCodec, Zenoh080};
        let mut buf = Vec::new();
        if Zenoh080.write(&mut buf, &ts).is_err() {
            return (Vec::new(), false);
        }
        (buf, false)
    }

    fn get_locators(&self) -> Vec<Locator> {
        self.locators.read().unwrap().clone()
    }

    fn get_locators_noloopback(&self) -> Vec<Locator> {
        self.locators_noloopback.read().unwrap().clone()
    }

    fn hlc(&self) -> Option<&HLC> {
        self.hlc.as_ref().map(Arc::as_ref)
    }

    fn zid(&self) -> ZenohId {
        self.zid
    }

    fn whatami(&self) -> WhatAmI {
        self.whatami
    }

    fn get_zids(&self, whatami: WhatAmI) -> Box<dyn Iterator<Item = ZenohId> + Send + Sync> {
        Box::new(
            zenoh_runtime::ZRuntime::Application
                .block_in_place(self.manager().get_transports_unicast())
                .into_iter()
                .filter_map(move |s| {
                    s.get_whatami()
                        .ok()
                        .and_then(|what| (what == whatami).then_some(()))
                        .and_then(|_| s.get_zid().map(Into::into).ok())
                }),
        )
    }

    fn new_handler(&self, handler: Arc<dyn TransportEventHandler>) {
        zwrite!(self.transport_handlers).push(handler);
    }

    fn get_transports(&self) -> Box<dyn Iterator<Item = Transport> + Send + Sync> {
        let unicast_transports = zenoh_runtime::ZRuntime::Net
            .block_in_place(self.manager.get_transports_unicast())
            .into_iter()
            .filter_map(|t| t.get_peer().ok())
            .map(|ref peer| Transport::new(peer, false));

        let multicast_transports = zenoh_runtime::ZRuntime::Net
            .block_in_place(self.manager.get_transports_multicast())
            .into_iter()
            .flat_map(|t| t.get_peers().ok().unwrap_or_default())
            .map(|ref peer| Transport::new(peer, true));

        Box::new(unicast_transports.chain(multicast_transports))
    }

    fn get_transports_blocking(&self) -> Vec<Transport> {
        self.manager
            .get_transports_unicast_blocking()
            .into_iter()
            .filter_map(|t| t.get_peer().ok())
            .map(|peer| Transport::new(&peer, false))
            .chain(
                self.manager
                    .get_transports_multicast_blocking()
                    .into_iter()
                    .flat_map(|t| t.get_peers().ok().unwrap_or_default())
                    .map(|peer| Transport::new(&peer, true)),
            )
            .collect()
    }

    fn get_links(
        &self,
        transport: Option<&Transport>,
    ) -> Box<dyn Iterator<Item = Link> + Send + Sync> {
        match transport {
            None => self.get_links_all(),
            Some(t) if t.is_multicast => self.get_links_transport_multicast(&t.zid),
            Some(t) => self.get_links_transport_unicast(&t.zid),
        }
    }

    fn matching_status_remote(
        &self,
        key_expr: &crate::key_expr::KeyExpr,
        destination: crate::sample::Locality,
        matching_type: crate::api::matching::MatchingStatusType,
        face_id: usize,
    ) -> crate::matching::MatchingStatus {
        use crate::matching::MatchingStatus;

        let ns_key_expr = self
            .namespace
            .as_ref()
            .map(|ns| (ns / key_expr.deref()).into());

        let router = self.router();
        let tables = zread!(router.tables.tables);

        let (broker_hat, other_hats) = tables
            .hats
            .partition(&Region::Local)
            .expect("the local region should always have a corresponding hat");
        let local_broker = broker_hat
            .as_any()
            .downcast_ref::<hat::broker::Hat>()
            .expect("the local region's hat should always be the broker hat");

        let key_expr = match &ns_key_expr {
            Some(ns_ke) => ns_ke,
            None => key_expr,
        };

        let Some(src_face) = tables.data.faces.get(&face_id) else {
            tracing::error!(fid = face_id, "Unknown session face");
            return MatchingStatus { matching: false };
        };

        let matching = match matching_type {
            crate::api::matching::MatchingStatusType::Subscribers => {
                local_broker.remote_subscriber_matching_status(
                    &tables.data,
                    src_face,
                    other_hats.map(|hat| &**hat as &dyn HatTrait), // FIXME(regions)
                    destination,
                    key_expr,
                )
            }
            crate::api::matching::MatchingStatusType::Queryables(complete) => {
                local_broker.remote_queryable_matching_status(
                    &tables.data,
                    src_face,
                    other_hats.map(|hat| &**hat as &dyn HatTrait), // FIXME(regions)
                    destination,
                    key_expr,
                    complete,
                )
            }
        };

        MatchingStatus { matching }
    }

    fn new_primitives(
        &self,
        e_primitives: Arc<dyn EPrimitives + Send + Sync>,
    ) -> (usize, Arc<dyn Primitives>) {
        match &self.namespace {
            Some(ns) => {
                let face = self
                    .router
                    .new_session(Arc::new(ENamespace::new(ns.clone(), e_primitives)));
                (face.state.id, Arc::new(Namespace::new(ns.clone(), face)))
            }
            None => {
                let face = self.router.new_session(e_primitives);
                (face.state.id, face)
            }
        }
    }

    fn get_config(&self) -> GenericConfig {
        GenericConfig::new(Arc::new(self.config.clone()))
    }

    #[cfg(feature = "shared-memory")]
    #[zenoh_macros::unstable]
    fn get_shm_provider(&self) -> ShmProviderState {
        use zenoh_transport::common::shm::ProviderInitState;

        match &self.manager.get_shm_context() {
            Some(ctx) => match ctx.shm_provider() {
                Some(provider) => match provider.try_get_provider() {
                    ProviderInitState::Initializing(recv) => ShmProviderState::Initializing(recv),
                    ProviderInitState::Ready(provider) => ShmProviderState::Ready(provider),
                    ProviderInitState::Error => ShmProviderState::Error,
                },
                None => ShmProviderState::Disabled,
            },
            None => ShmProviderState::Disabled,
        }
    }
}

impl RuntimeState {
    #[inline(always)]
    fn manager(&self) -> &TransportManager {
        &self.manager
    }

    #[cfg(feature = "plugins")]
    #[inline(always)]
    fn plugins_manager(&self) -> MutexGuard<'_, PluginsManager> {
        zlock!(self.plugins_manager)
    }

    /// Spawns a task within runtime.
    /// Upon close runtime will block until this task completes
    fn spawn<F, T>(&self, future: F) -> JoinHandle<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.task_controller
            .spawn_with_rt(zenoh_runtime::ZRuntime::Net, future)
    }

    /// Spawns a task within runtime.
    /// Upon runtime close the task will be automatically aborted.
    fn spawn_abortable<F, T>(&self, future: F) -> JoinHandle<Option<T>>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.task_controller
            .spawn_abortable_with_rt(zenoh_runtime::ZRuntime::Net, future)
    }

    fn router(&self) -> Arc<Gateway> {
        self.router.clone()
    }

    fn config(&self) -> &Notifier<ExpandedConfig> {
        &self.config
    }

    fn get_cancellation_token(&self) -> CancellationToken {
        self.task_controller.get_cancellation_token()
    }

    fn start_conditions(&self) -> &Arc<StartConditions> {
        &self.start_conditions
    }

    async fn insert_pending_connection(&self, zid: ZenohIdProto) -> bool {
        self.pending_connections.lock().await.insert(zid)
    }

    async fn remove_pending_connection(&self, zid: &ZenohIdProto) -> bool {
        self.pending_connections.lock().await.remove(zid)
    }

    fn get_transports_unicast_peers(&self) -> Vec<TransportPeer> {
        zenoh_runtime::ZRuntime::Net
            .block_in_place(self.manager.get_transports_unicast())
            .into_iter()
            .filter_map(|t| t.get_peer().ok())
            .collect::<Vec<_>>()
    }

    fn get_transports_multicast_peers(&self) -> Vec<Vec<TransportPeer>> {
        zenoh_runtime::ZRuntime::Net
            .block_in_place(self.manager.get_transports_multicast())
            .into_iter()
            .filter_map(|t| t.get_peers().ok())
            .collect::<Vec<_>>()
    }

    fn get_links_all(&self) -> Box<dyn Iterator<Item = Link> + Send + Sync> {
        let peer_to_links = |peer: TransportPeer| -> Vec<Link> {
            let zid: ZenohId = peer.zid.into();
            let is_qos = peer.is_qos;
            peer.links
                .into_iter()
                .map(|ref link| Link::new(zid, link, is_qos))
                .collect()
        };

        let unicast_links = self
            .get_transports_unicast_peers()
            .into_iter()
            .flat_map(peer_to_links);

        let multicast_links = self
            .get_transports_multicast_peers()
            .into_iter()
            .flatten()
            .flat_map(peer_to_links);

        Box::new(unicast_links.chain(multicast_links))
    }

    fn get_links_transport_unicast(
        &self,
        zid: &ZenohId,
    ) -> Box<dyn Iterator<Item = Link> + Send + Sync> {
        let links = self
            .get_transports_unicast_peers()
            .into_iter()
            .find(|peer| &ZenohId::from(peer.zid) == zid)
            .map(|peer| {
                let zid: ZenohId = peer.zid.into();
                let is_qos = peer.is_qos;
                peer.links
                    .into_iter()
                    .map(move |ref link| Link::new(zid, link, is_qos))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Box::new(links.into_iter())
    }

    fn get_links_transport_multicast(
        &self,
        zid: &ZenohId,
    ) -> Box<dyn Iterator<Item = Link> + Send + Sync> {
        let links = self
            .get_transports_multicast_peers()
            .into_iter()
            .flatten()
            .find(|peer| &ZenohId::from(peer.zid) == zid)
            .map(|peer| {
                let zid: ZenohId = peer.zid.into();
                let is_qos = peer.is_qos;
                peer.links
                    .into_iter()
                    .map(move |ref link| Link::new(zid, link, is_qos))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Box::new(links.into_iter())
    }
}

#[derive(Clone)]
pub struct WeakRuntime {
    state: Weak<RuntimeState>,
}

impl fmt::Debug for WeakRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeakRuntime")
            .field("is_live", &self.state.strong_count().gt(&0))
            .finish()
    }
}

impl WeakRuntime {
    pub fn upgrade(&self) -> Option<Runtime> {
        self.state.upgrade().map(|state| Runtime { state })
    }
}

pub struct RuntimeBuilder {
    config: zenoh_config::ExpandedConfig,
    #[cfg(feature = "plugins")]
    plugins_manager: Option<PluginsManager>,
    #[cfg(feature = "shared-memory")]
    shm_clients: Option<Arc<ShmClientStorage>>,
    #[cfg(feature = "unstable")]
    callbacks: RuntimeCallbacks,
    #[cfg(test)]
    subregions: Option<Vec<Region>>,
    #[cfg(test)]
    disable_async_tree_computation: bool,
}

impl fmt::Debug for RuntimeBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("RuntimeBuilder");
        debug.field("config", &self.config);
        #[cfg(feature = "plugins")]
        debug.field(
            "plugins_manager",
            &self.plugins_manager.as_ref().map(|_| ".."),
        );
        #[cfg(feature = "shared-memory")]
        debug.field("shm_clients", &self.shm_clients.as_ref().map(|_| ".."));
        #[cfg(test)]
        debug.field("subregions", &self.subregions);
        #[cfg(test)]
        debug.field(
            "disable_async_tree_computation",
            &self.disable_async_tree_computation,
        );
        debug.finish()
    }
}

impl RuntimeBuilder {
    pub fn new(config: Config) -> Self {
        Self {
            config: config.0.expanded(),
            #[cfg(feature = "plugins")]
            plugins_manager: None,
            #[cfg(feature = "shared-memory")]
            shm_clients: None,
            #[cfg(feature = "unstable")]
            callbacks: RuntimeCallbacks::default(),
            #[cfg(test)]
            subregions: None,
            #[cfg(test)]
            disable_async_tree_computation: false,
        }
    }

    #[cfg(all(feature = "plugins", feature = "internal"))]
    pub fn plugins_manager<T: Into<Option<PluginsManager>>>(mut self, plugins_manager: T) -> Self {
        self.plugins_manager = plugins_manager.into();
        self
    }

    #[cfg(feature = "shared-memory")]
    pub fn shm_clients(mut self, shm_clients: Option<Arc<ShmClientStorage>>) -> Self {
        self.shm_clients = shm_clients;
        self
    }

    #[cfg(feature = "unstable")]
    pub fn timestamp_callback(mut self, cb: Option<GetTimestampCallback>) -> Self {
        self.callbacks.timestamp = cb;
        self
    }

    #[allow(dead_code)]
    #[cfg(test)]
    pub fn subregions(mut self, subregions: Vec<Region>) -> Self {
        self.subregions.replace(subregions);
        self
    }

    #[allow(dead_code)]
    #[cfg(test)]
    pub fn disable_async_tree_computation(mut self, value: bool) -> Self {
        self.disable_async_tree_computation = value;
        self
    }

    pub async fn build(self) -> ZResult<Runtime> {
        let RuntimeBuilder {
            config,
            #[cfg(feature = "plugins")]
            mut plugins_manager,
            #[cfg(feature = "shared-memory")]
            shm_clients,
            #[cfg(feature = "unstable")]
            callbacks,
            #[cfg(test)]
            subregions,
            #[cfg(test)]
            disable_async_tree_computation,
        } = self;

        tracing::debug!("Zenoh Rust API {}", GIT_VERSION);
        let zid = ZenohIdProto::from(config.id());
        tracing::info!("Using ZID: {}", zid);

        let whatami = config.mode();

        #[cfg(feature = "stats")]
        let stats = zenoh_stats::StatsRegistry::new(zid, whatami, &*crate::LONG_VERSION);

        let hlc = (*unwrap_or_default!(config.timestamping().enabled().get(whatami)))
            .then(|| Arc::new(HLCBuilder::new().with_id(uhlc::ID::from(&zid)).build()));

        let mut gateway_builder = GatewayBuilder::new(&config);

        if let Some(hlc) = hlc.as_ref().cloned() {
            gateway_builder = gateway_builder.hlc(hlc.clone());
        }

        #[cfg(feature = "stats")]
        let gateway_builder = gateway_builder.stats(stats.clone());

        #[cfg(test)]
        let gateway_builder = if let Some(subregions) = subregions {
            gateway_builder.subregions(subregions)
        } else {
            gateway_builder
        };

        #[cfg(test)]
        let gateway_builder =
            gateway_builder.disable_async_tree_computation(disable_async_tree_computation);

        let gateway = Arc::new(gateway_builder.build()?);

        let handler = Arc::new(RuntimeTransportEventHandler {
            runtime: std::sync::RwLock::new(WeakRuntime { state: Weak::new() }),
        });

        let transport_manager_builder = TransportManager::builder()
            .from_config(&config)
            .await?
            .whatami(whatami)
            .bound_callback({
                let config = config.clone();
                move |p| region::compute_transient_bound_of(&p, &config)
            });

        #[cfg(feature = "shared-memory")]
        let transport_manager_builder =
            transport_manager_builder.shm_reader(shm_clients.map(ShmReader::new));

        let transport_manager = transport_manager_builder.build(
            handler.clone(),
            #[cfg(feature = "stats")]
            stats.clone(),
        )?;

        // Plugins manager
        #[cfg(feature = "plugins")]
        let plugins_manager = plugins_manager
            .take()
            .unwrap_or_else(|| load_plugins(&config));
        // Admin space creation flag
        let start_admin_space = *config.adminspace.enabled();
        // SHM lazy init flag
        #[cfg(feature = "shared-memory")]
        let shm_init_mode = *config.transport.shared_memory.mode();
        let endpoint_poll_interval = config.listen.endpoint_poll_interval_ms().unwrap_or(10_000);

        let namespace = config.namespace().clone();
        let config = Notifier::new(config);
        let span = tracing::debug_span!("rt", zid = %zid.short());
        let runtime = Runtime {
            state: Arc::new(RuntimeState {
                zid: zid.into(),
                whatami,
                next_id: AtomicU32::new(1), // 0 is reserved for routing core
                router: gateway,
                config,
                manager: transport_manager,
                transport_handlers: std::sync::RwLock::new(vec![]),
                locators: std::sync::RwLock::new(vec![]),
                locators_noloopback: std::sync::RwLock::new(vec![]),
                hlc,
                #[cfg(feature = "unstable")]
                lazy_hlc: OnceLock::new(),
                #[cfg(feature = "unstable")]
                callbacks: RwLock::new(callbacks),
                task_controller: TaskController::default(),
                #[cfg(feature = "plugins")]
                plugins_manager: Mutex::new(plugins_manager),
                start_conditions: Arc::new(StartConditions::default()),
                pending_connections: tokio::sync::Mutex::new(HashSet::new()),
                scouting: tokio::sync::Mutex::new(None),
                namespace,
                #[cfg(feature = "stats")]
                stats,
                span,
            }),
        };
        *handler.runtime.write().unwrap() = Runtime::downgrade(&runtime);
        get_mut_unchecked(&mut runtime.state.router.clone()).init_hats(runtime.clone())?;

        // Admin space
        if start_admin_space {
            AdminSpace::start(&runtime).await;
        }

        // Start plugins
        #[cfg(feature = "plugins")]
        start_plugins(&runtime);

        #[cfg(feature = "shared-memory")]
        match shm_init_mode {
            zenoh_config::ShmInitMode::Init => zenoh_shm::init::init(),
            zenoh_config::ShmInitMode::Lazy => {}
        };

        if endpoint_poll_interval > 0 {
            let poll_interval = Duration::from_millis(endpoint_poll_interval as u64);
            runtime.spawn({
                let runtime2 = Runtime::downgrade(&runtime);
                let token = runtime.get_cancellation_token();
                async move { Runtime::monitor_available_addrs(runtime2, poll_interval, token).await }
            });
        }

        Ok(runtime)
    }
}

#[derive(Clone)]
pub struct Runtime {
    pub(crate) state: Arc<RuntimeState>,
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime")
            .field("zid", &self.state.zid)
            .field("whatami", &self.state.whatami)
            .field("namespace", &self.state.namespace)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct DynamicRuntime(Arc<dyn IRuntime>);

impl DynamicRuntime {
    pub(crate) fn downgrade(&self) -> WeakDynamicRuntime {
        WeakDynamicRuntime(Arc::downgrade(&self.0))
    }

    pub(crate) fn get_inner(&self) -> Arc<dyn IRuntime> {
        self.0.clone()
    }
}

impl fmt::Debug for DynamicRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DynamicRuntime").field(&"..").finish()
    }
}

impl Deref for DynamicRuntime {
    type Target = Arc<dyn IRuntime>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl StructVersion for DynamicRuntime {
    fn struct_version() -> &'static str {
        crate::GIT_VERSION
    }
    fn struct_features() -> &'static str {
        crate::FEATURES
    }
}

impl PluginStartArgs for DynamicRuntime {}

#[derive(Clone)]
pub struct WeakDynamicRuntime(pub(crate) Weak<dyn IRuntime>);

impl WeakDynamicRuntime {
    pub(crate) fn upgrade(&self) -> Option<DynamicRuntime> {
        self.0.upgrade().map(DynamicRuntime)
    }
}

impl Runtime {
    #[inline(always)]
    pub(crate) fn manager(&self) -> &TransportManager {
        self.state.manager()
    }

    #[cfg(feature = "plugins")]
    #[inline(always)]
    pub fn plugins_manager(&self) -> MutexGuard<'_, PluginsManager> {
        self.state.plugins_manager()
    }

    #[inline]
    pub fn next_id(&self) -> u32 {
        self.state.next_id()
    }

    #[cfg(feature = "internal")]
    pub fn close(&self) -> CloseBuilder<Self> {
        CloseBuilder::new(self)
    }

    pub fn is_closed(&self) -> bool {
        self.state.is_closed()
    }

    #[allow(dead_code)]
    pub fn new_timestamp(&self) -> Option<uhlc::Timestamp> {
        self.state.new_timestamp()
    }

    pub fn get_locators(&self) -> Vec<Locator> {
        self.state.get_locators()
    }

    pub fn get_locators_noloopback(&self) -> Vec<Locator> {
        self.state.get_locators_noloopback()
    }

    /// Spawns a task within runtime.
    /// Upon close runtime will block until this task completes
    pub(crate) fn spawn<F, T>(&self, future: F) -> JoinHandle<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.state.spawn(future)
    }

    /// Spawns a task within runtime.
    /// Upon runtime close the task will be automatically aborted.
    pub(crate) fn spawn_abortable<F, T>(&self, future: F) -> JoinHandle<Option<T>>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.state.spawn_abortable(future)
    }

    pub(crate) fn router(&self) -> Arc<Gateway> {
        self.state.router()
    }

    pub fn config(&self) -> &Notifier<ExpandedConfig> {
        self.state.config()
    }

    #[allow(dead_code)]
    pub fn hlc(&self) -> Option<&HLC> {
        self.state.hlc()
    }

    pub fn zid(&self) -> ZenohId {
        self.state.zid()
    }

    pub fn whatami(&self) -> WhatAmI {
        self.state.whatami()
    }

    pub fn downgrade(this: &Runtime) -> WeakRuntime {
        WeakRuntime {
            state: Arc::downgrade(&this.state),
        }
    }

    pub fn get_cancellation_token(&self) -> CancellationToken {
        self.state.get_cancellation_token()
    }

    #[cfg(feature = "shared-memory")]
    #[zenoh_macros::unstable]
    #[allow(dead_code)]
    pub fn get_shm_provider(&self) -> ShmProviderState {
        self.state.get_shm_provider()
    }

    pub(crate) fn start_conditions(&self) -> &Arc<StartConditions> {
        self.state.start_conditions()
    }

    pub(crate) async fn insert_pending_connection(&self, zid: ZenohIdProto) -> bool {
        self.state.insert_pending_connection(zid).await
    }

    pub(crate) async fn remove_pending_connection(&self, zid: &ZenohIdProto) -> bool {
        self.state.remove_pending_connection(zid).await
    }

    #[cfg(feature = "stats")]
    pub fn stats(&self) -> &zenoh_stats::StatsRegistry {
        &self.state.stats
    }

    #[cfg(feature = "test")]
    #[allow(dead_code)]
    pub(crate) fn state_weak(&self) -> Weak<RuntimeState> {
        Arc::downgrade(&self.state)
    }

    async fn monitor_available_addrs(
        this: WeakRuntime,
        poll_interval: Duration,
        token: CancellationToken,
    ) {
        token
            .run_until_cancelled_owned(async {
                loop {
                    tokio::time::sleep(poll_interval).await;
                    if let Some(runtime) = this.upgrade() {
                        runtime.update_available_addrs().await;
                    } else {
                        return;
                    }
                }
            })
            .await;
    }

    async fn update_available_addrs(&self) {
        #[cfg(unix)]
        update_iface_cache();

        if self.update_locators() {
            let tables_lock = &self.state.router.tables;
            let _ctrl_lock = zlock!(tables_lock.ctrl_lock);
            let mut tables = zwrite!(tables_lock.tables);
            tables
                .hats
                .iter_mut()
                .for_each(|(_region, hat)| hat.update_self_locators());
        }

        let scouting = self.state.scouting.lock().await;
        if let Some(scouting) = scouting.as_ref() {
            scouting.update_addrs_if_needed().await;
        }
    }
}

impl From<Runtime> for DynamicRuntime {
    fn from(value: Runtime) -> Self {
        DynamicRuntime(value.state)
    }
}

struct RuntimeTransportEventHandler {
    runtime: std::sync::RwLock<WeakRuntime>,
}

impl TransportEventHandler for RuntimeTransportEventHandler {
    #[tracing::instrument(level = "trace", skip_all)]
    fn new_unicast(
        &self,
        peer: TransportPeer,
        transport: TransportUnicast,
    ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        match zread!(self.runtime).upgrade().as_ref() {
            Some(runtime) => {
                let _span = runtime.state.span.enter();
                let slave_handlers: Vec<Arc<dyn TransportPeerEventHandler>> =
                    zread!(runtime.state.transport_handlers)
                        .iter()
                        .filter_map(|handler| {
                            handler.new_unicast(peer.clone(), transport.clone()).ok()
                        })
                        .collect();

                let config = runtime.config().lock().clone();

                let (region, remote_bound) =
                    region::compute_region_of(&peer, &config, transport.get_bound()?.as_ref())?;

                fn north_bound_transport_peer_count(
                    runtime: &Runtime,
                    new_peer: &TransportPeer,
                ) -> usize {
                    ZRuntime::Application.block_in_place(async {
                        runtime
                            .manager()
                            .get_transports_unicast()
                            .await
                            .iter()
                            .filter(|transport| {
                                let Ok(peer) = transport.get_peer() else {
                                    tracing::error!(
                                        "Could not get transport peer \
                                        while computing north-bound transport count. \
                                        Will ignore this transport"
                                    );
                                    return false;
                                };

                                let Ok(remote_bound) = transport.get_bound() else {
                                    tracing::error!(
                                        "Could not get transport remote bound \
                                        while computing north-bound transport count. \
                                        Will ignore this transport"
                                    );
                                    return false;
                                };

                                if &peer == new_peer {
                                    return false;
                                }

                                // NOTE(regions): compute bound instead of querying the router as
                                // the corresponding transport face might not exist yet
                                let Ok((region, _)) = region::compute_region_of(
                                    &peer,
                                    &runtime.config().lock(),
                                    remote_bound.as_ref(),
                                ) else {
                                    tracing::error!(
                                        zid = %peer.zid.short(),
                                        wai = %peer.whatami,
                                        "Could not get transport peer region \
                                        while computing north-bound transport count. \
                                        Will ignore this transport"
                                    );
                                    return false;
                                };

                                region.bound().is_north()
                            })
                            .count()
                    })
                }

                if region.bound().is_north()
                    && runtime.whatami() == WhatAmI::Client
                    && north_bound_transport_peer_count(runtime, &peer) > 0
                {
                    bail!("Client runtimes only accept one north-bound transport");
                }

                Ok(Arc::new(RuntimeSession {
                    runtime: runtime.clone(),
                    endpoints: std::sync::RwLock::new(HashSet::new()),
                    main_handler: runtime
                        .state
                        .router
                        .new_transport_unicast(transport, region, remote_bound)
                        .unwrap(),
                    slave_handlers,
                }))
            }
            None => bail!("Runtime not yet ready!"),
        }
    }

    fn new_multicast(
        &self,
        transport: TransportMulticast,
    ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
        match zread!(self.runtime).upgrade().as_ref() {
            Some(runtime) => {
                let _span = runtime.state.span.enter();
                let slave_handlers: Vec<Arc<dyn TransportMulticastEventHandler>> =
                    zread!(runtime.state.transport_handlers)
                        .iter()
                        .filter_map(|handler| handler.new_multicast(transport.clone()).ok())
                        .collect();

                let region = region::compute_multicast_region(&runtime.config().lock())?;

                runtime
                    .state
                    .router
                    .new_transport_multicast(transport.clone(), region)?;
                Ok(Arc::new(RuntimeMulticastGroup {
                    runtime: runtime.clone(),
                    transport,
                    slave_handlers,
                }))
            }
            None => bail!("Runtime not yet ready!"),
        }
    }
}

pub(super) struct RuntimeSession {
    pub(super) runtime: Runtime,
    pub(super) endpoints: std::sync::RwLock<HashSet<EndPoint>>,
    pub(super) main_handler: Arc<DeMux>,
    pub(super) slave_handlers: Vec<Arc<dyn TransportPeerEventHandler>>,
}

impl TransportPeerEventHandler for RuntimeSession {
    fn handle_message(&self, msg: NetworkMessageMut) -> ZResult<()> {
        self.main_handler.handle_message(msg)
    }

    fn new_link(&self, link: zenoh_link::Link) {
        let _span = self.runtime.state.span.enter();
        self.main_handler.new_link(link.clone());
        for handler in &self.slave_handlers {
            handler.new_link(link.clone());
        }
    }

    fn del_link(&self, link: zenoh_link::Link) {
        let _span = self.runtime.state.span.enter();
        self.main_handler.del_link(link.clone());
        for handler in &self.slave_handlers {
            handler.del_link(link.clone());
        }
        Runtime::closed_link(self, link.dst.to_endpoint());
    }

    fn closed(&self) {
        let _span = self.runtime.state.span.enter();
        self.main_handler.closed();
        Runtime::closed_session(self);
        for handler in &self.slave_handlers {
            handler.closed();
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) struct RuntimeMulticastGroup {
    pub(super) runtime: Runtime,
    pub(super) transport: TransportMulticast,
    pub(super) slave_handlers: Vec<Arc<dyn TransportMulticastEventHandler>>,
}

impl TransportMulticastEventHandler for RuntimeMulticastGroup {
    fn new_peer(&self, peer: TransportPeer) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        let slave_handlers: Vec<Arc<dyn TransportPeerEventHandler>> = self
            .slave_handlers
            .iter()
            .filter_map(|handler| handler.new_peer(peer.clone()).ok())
            .collect();

        let (region, remote_bound) =
            region::compute_multicast_region_of(&peer, &self.runtime.config().lock())?;

        Ok(Arc::new(RuntimeMulticastSession {
            main_handler: self.runtime.state.router.new_peer_multicast(
                self.transport.clone(),
                peer,
                region,
                remote_bound,
            )?,
            slave_handlers,
        }))
    }

    fn closed(&self) {
        for handler in &self.slave_handlers {
            handler.closed();
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) struct RuntimeMulticastSession {
    pub(super) main_handler: Arc<DeMux>,
    pub(super) slave_handlers: Vec<Arc<dyn TransportPeerEventHandler>>,
}

impl TransportPeerEventHandler for RuntimeMulticastSession {
    fn handle_message(&self, msg: NetworkMessageMut) -> ZResult<()> {
        self.main_handler.handle_message(msg)
    }

    fn new_link(&self, link: zenoh_link::Link) {
        self.main_handler.new_link(link.clone());
        for handler in &self.slave_handlers {
            handler.new_link(link.clone());
        }
    }

    fn del_link(&self, link: zenoh_link::Link) {
        self.main_handler.del_link(link.clone());
        for handler in &self.slave_handlers {
            handler.del_link(link.clone());
        }
    }

    fn closed(&self) {
        self.main_handler.closed();
        for handler in &self.slave_handlers {
            handler.closed();
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[async_trait]
impl Closee for Arc<RuntimeState> {
    type CloseArgs = ();
    async fn close_inner(&self, _: ()) {
        tracing::trace!("Runtime::close()");
        // TODO: Plugins should be stopped
        // TODO: Check this whether is able to terminate all spawned task by Runtime::spawn
        self.task_controller.terminate_all_async().await;
        self.manager.close().await;
        #[cfg(feature = "unstable")]
        {
            // Like SessionInner::state (RwLock<SessionState>) in session shutdown,
            // take the callbacks under the write lock, then drop them outside it.
            // Captured values can reenter the runtime during destruction.
            let mut state = zwrite!(self.callbacks);
            let _callbacks = std::mem::take(&mut *state);
            drop(state);
        }
        // clean up to break cyclic reference of self.state to itself
        self.transport_handlers.write().unwrap().clear();
        zasynclock!(self.scouting).take();
        // TODO: the call below is needed to prevent intermittent leak
        // due to not freed resource Arc, that apparently happens because
        // the task responsible for resource clean up was aborted earlier than expected.
        // This should be resolved by identifying corresponding task, and placing
        // cancellation token manually inside it.
        let mut tables = self.router.tables.tables.write().unwrap();
        tables.data.root_res.close();
        tables.data.faces.clear();
    }
}

impl Closeable for Runtime {
    type TClosee = Arc<RuntimeState>;

    fn get_closee(&self) -> Self::TClosee {
        self.state.clone()
    }
}

#[derive(Clone)]
pub(crate) struct GenericRuntime {
    dynamic_runtime: DynamicRuntime,
    static_runtime: Option<Runtime>,
}

impl Deref for GenericRuntime {
    type Target = DynamicRuntime;

    fn deref(&self) -> &Self::Target {
        &self.dynamic_runtime
    }
}

impl GenericRuntime {
    pub(crate) fn static_runtime(&self) -> Option<&Runtime> {
        self.static_runtime.as_ref()
    }
}

impl From<Runtime> for GenericRuntime {
    fn from(value: Runtime) -> Self {
        let static_runtime = value.clone();
        GenericRuntime {
            dynamic_runtime: value.into(),
            static_runtime: Some(static_runtime),
        }
    }
}

impl From<DynamicRuntime> for GenericRuntime {
    fn from(value: DynamicRuntime) -> Self {
        GenericRuntime {
            dynamic_runtime: value,
            static_runtime: None,
        }
    }
}

#[cfg(all(test, feature = "unstable"))]
mod runtime_callback_tests {
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    use super::*;

    fn callback_config() -> Config {
        let mut config = Config::default();
        config.listen.endpoints.set(vec![]).unwrap();
        config.connect.endpoints.set(vec![]).unwrap();
        config.scouting.multicast.set_enabled(Some(false)).unwrap();
        config.scouting.gossip.set_enabled(Some(false)).unwrap();
        config
    }

    fn timestamp_context(runtime: &Runtime) -> TimestampContext {
        TimestampContext {
            zid: runtime.zid(),
            whatami: runtime.whatami(),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_preserves_an_in_flight_callback() {
        let timeout = Duration::from_secs(10);
        let (started, wait_started) = flume::bounded(1);
        let (finish, wait_finish) = flume::bounded(1);
        let capture = Arc::new(());
        let weak_capture = Arc::downgrade(&capture);
        let runtime = RuntimeBuilder::new(callback_config())
            .timestamp_callback(Some(Arc::new(move |_| {
                let _ = &capture;
                started.send(()).unwrap();
                wait_finish.recv_timeout(timeout).unwrap();
                vec![42]
            })))
            .build()
            .await
            .unwrap();
        let worker = {
            let runtime = runtime.clone();
            std::thread::spawn(move || {
                runtime
                    .state
                    .get_ts_stack_timestamp(timestamp_context(&runtime))
            })
        };
        wait_started.recv_timeout(timeout).unwrap();

        runtime.get_closee().close_inner(()).await;
        assert!(zread!(runtime.state.callbacks).timestamp.is_none());
        assert!(weak_capture.upgrade().is_some());
        finish.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), (vec![42], true));
        assert!(weak_capture.upgrade().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_drops_callback_captures_outside_the_lock() {
        struct Capture {
            runtime: Arc<OnceLock<WeakRuntime>>,
            dropped: Arc<AtomicBool>,
        }

        impl Drop for Capture {
            fn drop(&mut self) {
                if let Some(runtime) = self.runtime.get().and_then(WeakRuntime::upgrade) {
                    let callbacks = runtime.state.callbacks.try_read().unwrap();
                    assert!(callbacks.timestamp.is_none());
                    self.dropped.store(true, Ordering::SeqCst);
                }
            }
        }

        let weak_runtime = Arc::new(OnceLock::new());
        let dropped = Arc::new(AtomicBool::new(false));
        let capture = Capture {
            runtime: weak_runtime.clone(),
            dropped: dropped.clone(),
        };
        let runtime = RuntimeBuilder::new(callback_config())
            .timestamp_callback(Some(Arc::new(move |_| {
                let _ = &capture;
                Vec::new()
            })))
            .build()
            .await
            .unwrap();
        weak_runtime.set(Runtime::downgrade(&runtime)).unwrap();

        runtime.get_closee().close_inner(()).await;
        assert!(dropped.load(Ordering::SeqCst));
    }
}
