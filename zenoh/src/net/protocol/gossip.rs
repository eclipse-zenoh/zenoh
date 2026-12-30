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
use std::{collections::HashMap, convert::TryInto};

use petgraph::graph::NodeIndex;
use vec_map::VecMap;
use zenoh_buffers::{
    writer::{DidntWrite, HasWriter},
    ZBuf,
};
use zenoh_codec::WCodec;
#[allow(unused_imports)]
use zenoh_core::polyfill::*;
use zenoh_link::Locator;
use zenoh_protocol::{
    common::ZExtBody,
    core::{Bound, WhatAmI, WhatAmIMatcher, ZenohIdProto},
    network::{
        oam::{self, id::OAM_LINKSTATE},
        NetworkBody, NetworkMessage, Oam,
    },
};
use zenoh_transport::unicast::TransportUnicast;

use crate::net::{
    codec::Zenoh080Routing,
    common::AutoConnect,
    protocol::linkstate::{LinkState, LinkStateList},
    runtime::{Runtime, WeakRuntime},
};

#[derive(Clone)]
struct Details {
    zid: bool,
    locators: bool,
    links: bool,
}

#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) zid: ZenohIdProto,
    pub(crate) whatami: Option<WhatAmI>,
    pub(crate) locators: Option<Vec<Locator>>,
    pub(crate) sn: u64,
    /// Whether this node is a peer region gateway.
    ///
    /// Multiple nodes within the peer-to-peer network may set this flag to `true`.
    pub(crate) is_gateway: bool,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.zid)
    }
}

pub(crate) struct Link {
    transport: TransportUnicast,
    zid: ZenohIdProto,
    mappings: HashMap<u64, ZenohIdProto>,
    local_mappings: HashMap<u64, u64>,
    remote_bound: Bound,
}

impl Link {
    fn new(transport: TransportUnicast, remote_bound: Bound) -> Self {
        let zid = transport.get_zid().unwrap();
        Link {
            transport,
            zid,
            mappings: HashMap::new(),
            local_mappings: HashMap::new(),
            remote_bound,
        }
    }

    #[inline]
    fn set_zid_mapping(&mut self, psid: u64, zid: ZenohIdProto) {
        self.mappings.insert(psid, zid);
    }

    #[inline]
    fn get_zid(&self, psid: &u64) -> Option<&ZenohIdProto> {
        self.mappings.get(psid)
    }

    #[inline]
    fn set_local_psid_mapping(&mut self, psid: u64, local_psid: u64) {
        self.local_mappings.insert(psid, local_psid);
    }
}

pub(crate) struct Gossip {
    pub(crate) name: String,
    pub(crate) gossip_target: WhatAmIMatcher,
    pub(crate) autoconnect: AutoConnect,
    pub(crate) wait_declares: bool,
    pub(crate) idx: NodeIndex,
    pub(crate) links: VecMap<Link>,
    pub(crate) graph: petgraph::stable_graph::StableUnGraph<Node, f64>,
    pub(crate) runtime: WeakRuntime,
}

impl Gossip {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        name: String,
        zid: ZenohIdProto,
        runtime: Runtime,
        gossip_target: WhatAmIMatcher,
        autoconnect: AutoConnect,
        wait_declares: bool,
    ) -> Self {
        let mut graph = petgraph::stable_graph::StableGraph::default();
        tracing::debug!("{} Add node (self) {}", name, zid);
        let idx = graph.add_node(Node {
            zid,
            whatami: Some(runtime.whatami()),
            locators: None,
            sn: 1,
            is_gateway: false,
        });
        Gossip {
            name,
            gossip_target,
            autoconnect,
            wait_declares,
            idx,
            links: VecMap::new(),
            graph,
            runtime: Runtime::downgrade(&runtime),
        }
    }

    pub(crate) fn dot(&self) -> String {
        std::format!("{:?}", petgraph::dot::Dot::new(&self.graph))
    }

    #[inline]
    fn get_idx(&self, zid: &ZenohIdProto) -> Option<NodeIndex> {
        self.graph
            .node_indices()
            .find(|idx| self.graph[*idx].zid == *zid)
    }

    fn add_node(&mut self, node: Node) -> NodeIndex {
        let zid = node.zid;
        let idx = self.graph.add_node(node);
        for link in self.links.values_mut() {
            for (&psid, p) in &link.mappings {
                if *p == zid {
                    link.local_mappings.insert(psid, idx.index() as u64);
                }
            }
        }
        idx
    }

    fn make_link_state(&self, idx: NodeIndex, details: Details) -> LinkState {
        let links = if details.links && idx == self.idx {
            self.links
                .iter()
                .filter_map(|(_, link)| {
                    if let Some(idx2) = self.get_idx(&link.zid) {
                        Some(idx2.index().try_into().unwrap())
                    } else {
                        tracing::error!(
                            "{} Internal error building link state: cannot get index of {}",
                            self.name,
                            link.zid,
                        );
                        None
                    }
                })
                .collect()
        } else {
            vec![]
        };
        LinkState {
            psid: idx.index().try_into().unwrap(),
            sn: self.graph[idx].sn,
            zid: if details.zid {
                Some(self.graph[idx].zid)
            } else {
                None
            },
            whatami: self.graph[idx].whatami,
            locators: if details.locators {
                if idx == self.idx {
                    Some(self.runtime.upgrade().unwrap().get_locators_noloopback())
                } else {
                    self.graph[idx].locators.clone()
                }
            } else {
                None
            },
            links,
            link_weights: None,
            is_gateway: self.graph[idx].is_gateway,
        }
    }

    fn make_msg(&self, idxs: Vec<(NodeIndex, Details)>) -> Result<NetworkMessage, DidntWrite> {
        let mut link_states = vec![];
        for (idx, details) in idxs {
            link_states.push(self.make_link_state(idx, details));
        }
        let codec = Zenoh080Routing::new();
        let mut buf = ZBuf::empty();
        codec.write(&mut buf.writer(), &LinkStateList { link_states })?;
        Ok(NetworkBody::OAM(Oam {
            id: OAM_LINKSTATE,
            body: ZExtBody::ZBuf(buf),
            ext_qos: oam::ext::QoSType::OAM,
            ext_tstamp: None,
        })
        .into())
    }

    fn send_on_link(&self, idxs: Vec<(NodeIndex, Details)>, transport: &TransportUnicast) {
        if transport
            .get_whatami()
            .is_ok_and(|w| self.gossip_target.matches(w))
        {
            if let Ok(mut msg) = self.make_msg(idxs) {
                tracing::trace!("{} Send to {:?} {:?}", self.name, transport.get_zid(), msg);
                if let Err(e) = transport.schedule(msg.as_mut()) {
                    tracing::debug!("{} Error sending LinkStateList: {}", self.name, e);
                }
            } else {
                tracing::error!("Failed to encode Linkstate message");
            }
        }
    }

    fn send_on_links<P>(&self, idxs: Vec<(NodeIndex, Details)>, mut parameters: P)
    where
        P: FnMut(&Link) -> bool,
    {
        if let Ok(msg) = self.make_msg(idxs) {
            for link in self.links.values() {
                if link
                    .transport
                    .get_whatami()
                    .is_ok_and(|w| self.gossip_target.matches(w))
                    && parameters(link)
                {
                    tracing::trace!("{} Send to {} {:?}", self.name, link.zid, msg);
                    if let Err(e) = link.transport.schedule(msg.clone().as_mut()) {
                        tracing::debug!("{} Error sending LinkStateList: {}", self.name, e);
                    }
                }
            }
        } else {
            tracing::error!("Failed to encode Linkstate message");
        }
    }

    pub(crate) fn link_states(
        &mut self,
        link_states: Vec<LinkState>,
        src: ZenohIdProto,
        src_whatami: WhatAmI,
    ) {
        tracing::trace!("{} Received from {} raw: {:?}", self.name, src, link_states);
        let strong_runtime = self.runtime.upgrade().unwrap();

        let graph = &self.graph;
        let links = &mut self.links;

        let src_link = match links.values_mut().find(|link| link.zid == src) {
            Some(link) => link,
            None => {
                tracing::error!(
                    "{} Received LinkStateList from unknown link {}",
                    self.name,
                    src
                );
                return;
            }
        };

        // register psid<->zid mappings & apply mapping to nodes
        let link_states = link_states
            .into_iter()
            .filter_map(|link_state| {
                if let Some(zid) = link_state.zid {
                    src_link.set_zid_mapping(link_state.psid, zid);
                    if let Some(idx) = graph.node_indices().find(|idx| graph[*idx].zid == zid) {
                        src_link.set_local_psid_mapping(link_state.psid, idx.index() as u64);
                    }
                    Some((
                        zid,
                        link_state.whatami.unwrap_or(WhatAmI::Router),
                        link_state.locators,
                        link_state.sn,
                        link_state.links,
                        link_state.is_gateway,
                    ))
                } else {
                    match src_link.get_zid(&link_state.psid) {
                        Some(zid) => Some((
                            *zid,
                            link_state.whatami.unwrap_or(WhatAmI::Router),
                            link_state.locators,
                            link_state.sn,
                            link_state.links,
                            link_state.is_gateway,
                        )),
                        None => {
                            tracing::error!(
                                "Received LinkState from {} with unknown node mapping {}",
                                src,
                                link_state.psid
                            );
                            None
                        }
                    }
                }
            })
            .collect::<Vec<_>>();

        for link_state in &link_states {
            tracing::trace!(
                "{} Received from {} mapped: {:?}",
                self.name,
                src,
                link_state
            );
        }

        for (zid, whatami, locators, sn, _links, is_gateway) in link_states.into_iter() {
            if zid == src {
                let idx = match self.get_idx(&zid) {
                    None => {
                        let idx = self.add_node(Node {
                            zid,
                            whatami: Some(whatami),
                            locators: locators.clone(),
                            sn,
                            is_gateway,
                        });
                        locators.is_some().then_some(idx)
                    }
                    Some(idx) => {
                        let node = &mut self.graph[idx];
                        let oldsn = node.sn;
                        (oldsn < sn)
                            .then(|| {
                                node.sn = sn;
                                (node.locators != locators && locators.is_some()).then(|| {
                                    node.locators.clone_from(&locators);
                                    idx
                                })
                            })
                            .flatten()
                    }
                };

                if let Some(idx) = idx {
                    self.send_on_links(
                        vec![(
                            idx,
                            Details {
                                zid: true,
                                locators: true,
                                links: false,
                            },
                        )],
                        |link| link.zid != zid,
                    );
                }
            }

            if self.autoconnect.should_autoconnect(zid, whatami) {
                // Connect discovered peers (only if locators are available)
                if let Some(locators) = locators {
                    let runtime = strong_runtime.clone();
                    let wait_declares = self.wait_declares;
                    strong_runtime.spawn_abortable(async move {
                        if runtime
                            .manager()
                            .get_transport_unicast(&zid)
                            .await
                            .is_none()
                        {
                            runtime.start_conditions().add_peer_connector_zid(zid);
                            if runtime.connect_peer(&zid, &locators).await
                                && ((!wait_declares) || whatami != WhatAmI::Peer)
                            {
                                runtime.start_conditions().terminate_peer_connector_zid(zid);
                            }
                        }
                    });
                }
            }
        }
        // NOTE: link_states() is called from OAM handling with the router
        // ctrl_lock and the tables write lock held. It must never block on
        // work scheduled on another runtime (e.g. via block_in_place): the
        // Net runtime concurrently runs autoconnect connectors that block
        // synchronously on the ctrl_lock in Router::new_transport_unicast,
        // which deadlocks the whole session. terminate_peer_connector_zid
        // is a sync call precisely so that it is safe to invoke here.
        if (!self.wait_declares) || src_whatami != WhatAmI::Peer {
            strong_runtime
                .start_conditions()
                .terminate_peer_connector_zid(src);
        }
    }

    #[allow(clippy::incompatible_msrv)]
    pub(crate) fn add_link(&mut self, transport: TransportUnicast, remote_bound: Bound) -> usize {
        let free_index = {
            let mut i = 0;
            while self.links.contains_key(i) {
                i += 1;
            }
            i
        };
        self.links
            .insert(free_index, Link::new(transport.clone(), remote_bound));

        let zid = transport.get_zid().unwrap();
        let whatami = transport.get_whatami().unwrap();

        let (idx, new) = match self.get_idx(&zid) {
            Some(idx) => (idx, false),
            None => {
                tracing::debug!(
                    ?zid,
                    ?whatami,
                    ?remote_bound,
                    "{} Add node (link)",
                    self.name
                );
                (
                    self.add_node(Node {
                        zid,
                        whatami: Some(whatami),
                        locators: None,
                        sn: 0,
                        is_gateway: remote_bound.is_south(),
                    }),
                    true,
                )
            }
        };
        self.graph[self.idx].sn += 1;

        // Send updated self linkstate on all existing links except new one
        self.links
            .values()
            .filter(|link| link.zid != zid && link.remote_bound.is_south())
            .for_each(|link| {
                self.send_on_link(
                    if new {
                        vec![
                            (
                                idx,
                                Details {
                                    zid: true,
                                    locators: false,
                                    links: false,
                                },
                            ),
                            (
                                self.idx,
                                Details {
                                    zid: false,
                                    locators: true,
                                    links: true,
                                },
                            ),
                        ]
                    } else {
                        vec![(
                            self.idx,
                            Details {
                                zid: false,
                                locators: true,
                                links: true,
                            },
                        )]
                    },
                    &link.transport,
                )
            });

        // Send all nodes linkstate on new link
        let idxs = self
            .graph
            .node_indices()
            .map(|idx| {
                (
                    idx,
                    Details {
                        zid: true,
                        locators: true,
                        // NOTE(regions): peer gateway hats need link information to de-duplicate
                        // data/queries in the presence of multiple gateways. Links information is
                        // ignored by non-gateway peer remotes.
                        links: remote_bound.is_south(),
                    },
                )
            })
            .collect();

        self.send_on_link(idxs, &transport);
        free_index
    }

    pub(crate) fn remove_link(&mut self, zid: &ZenohIdProto) -> Vec<(NodeIndex, ZenohIdProto)> {
        tracing::trace!("{} remove_link {}", self.name, zid);
        self.links.retain(|_, link| link.zid != *zid);

        if let Some(idx) = self.get_idx(zid) {
            self.graph.remove_node(idx);
        }

        vec![]
    }
}

#[cfg(all(test, feature = "test"))]
mod tests {
    use std::{mem, sync::Arc};

    use futures::executor::block_on;
    use zenoh_config::Config;
    use zenoh_protocol::core::{Bound, WhatAmI, WhatAmIMatcher, ZenohIdProto};

    use super::Gossip;
    use crate::net::{
        common::AutoConnect,
        protocol::linkstate::LinkState,
        runtime::{Runtime, RuntimeBuilder},
    };

    fn minimal_runtime(mode: WhatAmI) -> Runtime {
        let mut config = Config::default();
        config.set_mode(Some(mode)).unwrap();
        config.listen.endpoints.set(vec![]).unwrap();
        config.connect.endpoints.set(vec![]).unwrap();
        config.scouting.multicast.set_enabled(Some(false)).unwrap();
        config.adminspace.set_enabled(false).unwrap();
        config.plugins_loading.set_enabled(false).unwrap();
        block_on(
            RuntimeBuilder::new(crate::api::config::Config(config))
                .subregions(vec![])
                .disable_async_tree_computation(true)
                .build(),
        )
        .unwrap()
    }

    #[test]
    fn test_gossip_link_states_handles_u64_max_and_sparse_psid() {
        use zenoh_transport::unicast::test_helpers::mock_transport_unicast;

        let p0_zid = "a0".parse::<ZenohIdProto>().unwrap();
        let p1_zid = "a1".parse::<ZenohIdProto>().unwrap();
        let p2_zid = "a2".parse::<ZenohIdProto>().unwrap();

        let _runtime = minimal_runtime(WhatAmI::Peer);
        let mut gossip = Gossip::new(
            "[GossipTest]".to_string(),
            p0_zid,
            _runtime.clone(),
            WhatAmIMatcher::empty(),
            AutoConnect::disabled(),
            false,
        );

        let (transport, transport_guard) =
            mock_transport_unicast(p1_zid, WhatAmI::Peer, Arc::new(|_| {}));
        mem::forget(transport_guard);
        let link_id = gossip.add_link(transport, Bound::North);

        let sparse_psid = 1_000_000_000u64;
        gossip.link_states(
            vec![
                LinkState {
                    psid: u64::MAX,
                    sn: 1,
                    zid: Some(p1_zid),
                    whatami: Some(WhatAmI::Peer),
                    locators: None,
                    links: vec![],
                    link_weights: None,
                    is_gateway: false,
                },
                LinkState {
                    psid: sparse_psid,
                    sn: 1,
                    zid: Some(p2_zid),
                    whatami: Some(WhatAmI::Peer),
                    locators: None,
                    links: vec![],
                    link_weights: None,
                    is_gateway: false,
                },
            ],
            p1_zid,
            WhatAmI::Peer,
        );

        let link = gossip.links.get(link_id).unwrap();
        assert_eq!(link.get_zid(&u64::MAX), Some(&p1_zid));
        assert_eq!(link.get_zid(&sparse_psid), Some(&p2_zid));

        // Follow-up lookup without zid
        gossip.link_states(
            vec![LinkState {
                psid: u64::MAX,
                sn: 2,
                zid: None,
                whatami: Some(WhatAmI::Peer),
                locators: None,
                links: vec![],
                link_weights: None,
                is_gateway: false,
            }],
            p1_zid,
            WhatAmI::Peer,
        );
        let p1_idx = gossip.get_idx(&p1_zid).unwrap();
        assert_eq!(gossip.graph[p1_idx].sn, 2);

        gossip.remove_link(&p1_zid);
        assert!(gossip.links.get(link_id).is_none());
    }
}
