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
use std::sync::Arc;

use arc_swap::ArcSwapOption;
use zenoh_config::Config;
use zenoh_core::zlock;
use zenoh_protocol::{
    core::{
        key_expr::keyexpr, Bound, ExprId, Region, Reliability, WhatAmI, WireExpr, ZenohIdProto,
        EMPTY_EXPR_ID,
    },
    network::{
        declare::{common::ext::WireExprType, queryable::ext::QueryableInfoType},
        ext::{self, NodeIdType},
        interest::{InterestMode, InterestOptions},
        request::ext::QueryTarget,
        Declare, DeclareBody, DeclareKeyExpr, Interest, Mapping, Push, Request, Response,
        UndeclareKeyExpr,
    },
    zenoh::{PushBody, Put, RequestBody, ResponseBody},
};

use crate::{
    key_expr::KeyExpr,
    net::{
        primitives::{DummyPrimitives, EPrimitives, Primitives},
        routing::{
            dispatcher::{
                face::{Face, FaceState, FaceStateBuilder, InterestState},
                pubsub::SubscriberInfo,
                queries::{route_send_response, route_send_response_final},
                resource::FaceContext,
                tables::TablesData,
            },
            gateway::*,
            interceptor::InterceptorsChain,
            RoutingContext,
        },
    },
};

fn new_router() -> Gateway {
    let mut config = Config::default().expanded();
    config.set_mode(Some(WhatAmI::Client)).unwrap();
    GatewayBuilder::new(&config)
        .subregions(vec![Region::Local])
        .build()
        .unwrap()
}

#[test]
fn base_test() {
    let router = new_router();
    let tables = router.tables.clone();

    let primitives = Arc::new(DummyPrimitives {});
    let face = router.new_session(primitives);
    register_expr(&tables, &mut face.state.clone(), 1, &"one/two/three".into());

    register_expr(
        &tables,
        &mut face.state.clone(),
        2,
        &"one/deux/trois".into(),
    );

    let sub_info = SubscriberInfo;

    face.declare_subscriber(
        0,
        &WireExpr::from(1).with_suffix("four/five"),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );

    TablesData::print(&zread!(tables.tables).data);
}

#[test]
fn multibyte_first_char_test() {
    // A key expression starting with a multibyte UTF-8 char, declared by a session, used to
    // panic in `Resource::split_first_chunk` (#2834).
    let router = new_router();
    let tables = router.tables.clone();

    let primitives = Arc::new(DummyPrimitives {});
    let face = router.new_session(primitives);
    register_expr(&tables, &mut face.state.clone(), 1, &"\u{232}/a".into());

    face.declare_subscriber(
        0,
        &WireExpr::from(1).with_suffix("/\u{1F600}"),
        &SubscriberInfo,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );

    assert!(Resource::get_resource(
        zread!(tables.tables).data._get_root(),
        "\u{232}/a/\u{1F600}"
    )
    .is_some());
}

#[test]
fn match_test() {
    let key_exprs = [
        "**",
        "a",
        "a/b",
        "*",
        "a/*",
        "a/b$*",
        "abc",
        "xx",
        "ab$*",
        "abcd",
        "ab$*d",
        "ab",
        "ab/*",
        "a/*/c/*/e",
        "a/b/c/d/e",
        "a/$*b/c/$*d/e",
        "a/xb/c/xd/e",
        "a/c/e",
        "a/b/c/d/x/e",
        "ab$*cd",
        "abxxcxxd",
        "abxxcxxcd",
        "abxxcxxcdx",
        "a/b/c",
        "ab/**",
        "**/xyz",
        "a/b/xyz/d/e/f/xyz",
        "**/xyz$*xyz",
        "a/b/xyz/d/e/f/xyz",
        "a/**/c/**/e",
        "a/b/b/b/c/d/d/d/e",
        "a/**/c/*/e/*",
        "a/b/b/b/c/d/d/c/d/e/f",
        "a/**/c/*/e/*",
        "x/abc",
        "x/*",
        "x/abc$*",
        "x/$*abc",
        "x/a$*",
        "x/a$*de",
        "x/abc$*de",
        "x/a$*d$*e",
        "x/a$*e",
        "x/a$*c$*e",
        "x/ade",
        "x/c$*",
        "x/$*d",
        "x/$*e",
        "@a",
        "**/@a",
        "@a/b",
    ]
    .map(|s| keyexpr::new(s).unwrap());

    let router = new_router();
    let tables = router.tables.clone();

    let primitives = Arc::new(DummyPrimitives {});
    let face = Arc::downgrade(&router.new_session(primitives).state);
    for (i, key_expr) in key_exprs.iter().enumerate() {
        register_expr(
            &tables,
            &mut face.upgrade().unwrap(),
            i.try_into().unwrap(),
            &(*key_expr).into(),
        );
    }

    for key_expr1 in key_exprs.iter() {
        let res_matches = Resource::get_matches(&zread!(tables.tables).data, key_expr1);
        for key_expr2 in key_exprs.iter() {
            if res_matches
                .iter()
                .any(|m| m.upgrade().unwrap().expr() == key_expr2.as_str())
            {
                assert!(dbg!(dbg!(key_expr1).intersects(dbg!(key_expr2))));
            } else {
                assert!(!dbg!(dbg!(key_expr1).intersects(dbg!(key_expr2))));
            }
        }
    }
}

#[test]
fn multisub_test() {
    let router = new_router();
    let tables = router.tables.clone();

    let primitives = Arc::new(DummyPrimitives {});
    let face0 = &router.new_session(primitives);

    // --------------
    let sub_info = SubscriberInfo;
    face0.declare_subscriber(
        0,
        &"sub".into(),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    let optres = Resource::get_resource(zread!(tables.tables).data._get_root(), "sub")
        .map(|res| Arc::downgrade(&res));
    assert!(optres.is_some());
    let res = optres.unwrap();
    assert!(res.upgrade().is_some());

    face0.declare_subscriber(
        1,
        &"sub".into(),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    assert!(res.upgrade().is_some());

    face0.undeclare_subscriber(0, &WireExpr::empty(), NodeId::default(), &mut |p, m| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    });
    assert!(res.upgrade().is_some());

    face0.undeclare_subscriber(1, &WireExpr::empty(), NodeId::default(), &mut |p, m| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    });
    assert!(res.upgrade().is_none());

    face0.send_close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn clean_test() {
    let router = new_router();
    let tables = router.tables.clone();

    let primitives = Arc::new(DummyPrimitives {});
    let face0 = &router.new_session(primitives);

    // --------------
    register_expr(&tables, &mut face0.state.clone(), 1, &"todrop1".into());
    let optres1 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop1")
        .map(|res| Arc::downgrade(&res));
    assert!(optres1.is_some());
    let res1 = optres1.unwrap();
    assert!(res1.upgrade().is_some());

    register_expr(
        &tables,
        &mut face0.state.clone(),
        2,
        &"todrop1/todrop11".into(),
    );
    let optres2 =
        Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop1/todrop11")
            .map(|res| Arc::downgrade(&res));
    assert!(optres2.is_some());
    let res2 = optres2.unwrap();
    assert!(res2.upgrade().is_some());

    register_expr(&tables, &mut face0.state.clone(), 3, &"**".into());
    let optres3 = Resource::get_resource(zread!(tables.tables).data._get_root(), "**")
        .map(|res| Arc::downgrade(&res));
    assert!(optres3.is_some());
    let res3 = optres3.unwrap();
    assert!(res3.upgrade().is_some());

    unregister_expr(&tables, &mut face0.state.clone(), 1);
    assert!(res1.upgrade().is_some());
    assert!(res2.upgrade().is_some());
    assert!(res3.upgrade().is_some());

    unregister_expr(&tables, &mut face0.state.clone(), 2);
    assert!(res1.upgrade().is_none());
    assert!(res2.upgrade().is_none());
    assert!(res3.upgrade().is_some());

    unregister_expr(&tables, &mut face0.state.clone(), 3);
    assert!(res1.upgrade().is_none());
    assert!(res2.upgrade().is_none());
    assert!(res3.upgrade().is_none());

    // --------------
    register_expr(&tables, &mut face0.state.clone(), 1, &"todrop1".into());
    let optres1 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop1")
        .map(|res| Arc::downgrade(&res));
    assert!(optres1.is_some());
    let res1 = optres1.unwrap();
    assert!(res1.upgrade().is_some());

    let sub_info = SubscriberInfo;

    face0.declare_subscriber(
        0,
        &"todrop1/todrop11".into(),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    let optres2 =
        Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop1/todrop11")
            .map(|res| Arc::downgrade(&res));
    assert!(optres2.is_some());
    let res2 = optres2.unwrap();
    assert!(res2.upgrade().is_some());

    face0.declare_subscriber(
        1,
        &WireExpr::from(1).with_suffix("/todrop12"),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    let optres3 =
        Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop1/todrop12")
            .map(|res| Arc::downgrade(&res));
    assert!(optres3.is_some());
    let res3 = optres3.unwrap();
    println!("COUNT: {}", res3.strong_count());
    assert!(res3.upgrade().is_some());

    face0.undeclare_subscriber(1, &WireExpr::empty(), NodeId::default(), &mut |p, m| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    });

    println!("COUNT2: {}", res3.strong_count());

    assert!(res1.upgrade().is_some());
    assert!(res2.upgrade().is_some());
    assert!(res3.upgrade().is_none());

    face0.undeclare_subscriber(0, &WireExpr::empty(), NodeId::default(), &mut |p, m| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    });
    assert!(res1.upgrade().is_some());
    assert!(res2.upgrade().is_none());
    assert!(res3.upgrade().is_none());

    unregister_expr(&tables, &mut face0.state.clone(), 1);
    assert!(res1.upgrade().is_none());
    assert!(res2.upgrade().is_none());
    assert!(res3.upgrade().is_none());

    // --------------
    register_expr(&tables, &mut face0.state.clone(), 2, &"todrop3".into());
    face0.declare_subscriber(
        2,
        &"todrop3".into(),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    let optres1 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop3")
        .map(|res| Arc::downgrade(&res));
    assert!(optres1.is_some());
    let res1 = optres1.unwrap();
    assert!(res1.upgrade().is_some());

    face0.undeclare_subscriber(2, &WireExpr::empty(), NodeId::default(), &mut |p, m| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    });
    assert!(res1.upgrade().is_some());

    unregister_expr(&tables, &mut face0.state.clone(), 2);
    assert!(res1.upgrade().is_none());

    // --------------
    register_expr(&tables, &mut face0.state.clone(), 3, &"todrop4".into());
    register_expr(&tables, &mut face0.state.clone(), 4, &"todrop5".into());
    register_expr(&tables, &mut face0.state.clone(), 5, &"todrop6".into());
    face0.declare_subscriber(
        3,
        &WireExpr::from(4),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    face0.declare_subscriber(
        4,
        &"todrop7".into(),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    face0.declare_token(
        5,
        &WireExpr::from(4),
        NodeId::default(),
        None,
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    face0.declare_token(
        4,
        &"todrop8".into(),
        NodeId::default(),
        None,
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );

    let optres1 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop4")
        .map(|res| Arc::downgrade(&res));
    assert!(optres1.is_some());
    let res1 = optres1.unwrap();
    let optres2 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop5")
        .map(|res| Arc::downgrade(&res));
    assert!(optres2.is_some());
    let res2 = optres2.unwrap();
    let optres3 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop6")
        .map(|res| Arc::downgrade(&res));
    assert!(optres3.is_some());
    let res3 = optres3.unwrap();
    let optres4 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop7")
        .map(|res| Arc::downgrade(&res));
    assert!(optres4.is_some());
    let res4 = optres4.unwrap();
    let optres5 = Resource::get_resource(zread!(tables.tables).data._get_root(), "todrop8")
        .map(|res| Arc::downgrade(&res));
    assert!(optres5.is_some());
    let res5 = optres5.unwrap();

    assert!(res1.upgrade().is_some());
    assert!(res2.upgrade().is_some());
    assert!(res3.upgrade().is_some());
    assert!(res4.upgrade().is_some());
    assert!(res5.upgrade().is_some());

    face0.send_close();
    assert!(res1.upgrade().is_none());
    assert!(res2.upgrade().is_none());
    assert!(res3.upgrade().is_none());
    assert!(res4.upgrade().is_none());
    assert!(res5.upgrade().is_none());
}

pub struct ClientPrimitives {
    data: std::sync::Mutex<Option<WireExpr<'static>>>,
    mapping: std::sync::Mutex<std::collections::HashMap<ExprId, String>>,
}

impl ClientPrimitives {
    pub fn new() -> ClientPrimitives {
        ClientPrimitives {
            data: std::sync::Mutex::new(None),
            mapping: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub fn clear_data(&self) {
        *self.data.lock().unwrap() = None;
    }
}

impl Default for ClientPrimitives {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientPrimitives {
    fn get_name(&self, key_expr: &WireExpr) -> String {
        let mapping = self.mapping.lock().unwrap();
        let (scope, suffix) = key_expr.as_id_and_suffix();
        if scope == EMPTY_EXPR_ID {
            suffix.to_string()
        } else if suffix.is_empty() {
            mapping.get(&scope).unwrap().clone()
        } else {
            format!("{}{}", mapping.get(&scope).unwrap(), suffix)
        }
    }

    fn get_last_name(&self) -> Option<String> {
        self.data
            .lock()
            .unwrap()
            .as_ref()
            .map(|data| self.get_name(data))
    }

    #[allow(dead_code)]
    fn get_last_key(&self) -> Option<WireExpr<'_>> {
        self.data.lock().unwrap().as_ref().cloned()
    }
}

impl Primitives for ClientPrimitives {
    fn send_interest(&self, _msg: &mut zenoh_protocol::network::Interest) {}

    fn send_declare(&self, msg: &mut zenoh_protocol::network::Declare) {
        match &msg.body {
            DeclareBody::DeclareKeyExpr(d) => {
                let name = self.get_name(&d.wire_expr);
                zlock!(self.mapping).insert(d.id, name);
            }
            DeclareBody::UndeclareKeyExpr(u) => {
                zlock!(self.mapping).remove(&u.id);
            }
            _ => (),
        }
    }

    fn send_push_consume(
        &self,
        msg: &mut zenoh_protocol::network::Push,
        _reliability: Reliability,
        _consume: bool,
    ) {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned());
    }

    fn send_request(&self, msg: &mut zenoh_protocol::network::Request) {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned())
    }

    fn send_response(&self, msg: &mut zenoh_protocol::network::Response) {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned())
    }

    fn send_response_final(&self, _msg: &mut zenoh_protocol::network::ResponseFinal) {}

    fn send_close(&self) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl EPrimitives for ClientPrimitives {
    fn send_interest(&self, _ctx: RoutingContext<&mut zenoh_protocol::network::Interest>) -> bool {
        false
    }

    fn send_declare(&self, ctx: RoutingContext<&mut zenoh_protocol::network::Declare>) -> bool {
        match &ctx.msg.body {
            DeclareBody::DeclareKeyExpr(d) => {
                let name = self.get_name(&d.wire_expr);
                zlock!(self.mapping).insert(d.id, name);
            }
            DeclareBody::UndeclareKeyExpr(u) => {
                zlock!(self.mapping).remove(&u.id);
            }
            _ => (),
        }
        false
    }

    fn send_push(
        &self,
        msg: &mut zenoh_protocol::network::Push,
        _reliability: Reliability,
    ) -> bool {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned());
        false
    }

    fn send_request(&self, msg: &mut zenoh_protocol::network::Request) -> bool {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned());
        false
    }

    fn send_response(&self, msg: &mut zenoh_protocol::network::Response) -> bool {
        *zlock!(self.data) = Some(msg.wire_expr.to_owned());
        false
    }

    fn send_response_final(&self, _msg: &mut zenoh_protocol::network::ResponseFinal) -> bool {
        false
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn test_response_wireexpr() {
    let router = new_router();
    let tables = router.tables.clone();
    let primitives0 = Arc::new(ClientPrimitives::new());
    let face0 = &router.new_session(primitives0.clone());

    let primitives1 = Arc::new(ClientPrimitives::new());
    let face1 = &router.new_session(primitives1.clone());

    let qinfo = QueryableInfoType {
        complete: true,
        distance: 1,
    };
    register_expr(
        &tables,
        &mut face0.state.clone(),
        11,
        &"test/queryable/reply".into(),
    );

    Primitives::send_declare(
        primitives0.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 11,
                wire_expr: "test/queryable/reply".into(),
            }),
        },
    );

    register_expr(
        &tables,
        &mut face1.state.clone(),
        12,
        &"test/queryable".into(),
    );

    Primitives::send_declare(
        primitives1.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 12,
                wire_expr: "test/queryable".into(),
            }),
        },
    );

    face0.declare_queryable(
        0,
        &WireExpr::from(11).with_suffix("/**"),
        &qinfo,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );

    face1.route_query(&mut Request {
        id: 1,
        wire_expr: "test/queryable/reply/*".into(),
        payload: RequestBody::Query(zenoh_protocol::zenoh::query::Query::default()),
        ext_qos: zenoh_protocol::network::request::ext::QoSType::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
        ext_target: QueryTarget::All,
        ext_budget: None,
        ext_timeout: None,
        ext_ts_stack: None,
    });

    route_send_response(
        &tables,
        &mut face0.state.clone(),
        &mut Response {
            rid: 1,
            wire_expr: WireExpr {
                scope: 11,
                suffix: "/1".into(),
                mapping: Mapping::Sender,
            },
            payload: ResponseBody::Reply(zenoh_protocol::zenoh::reply::Reply {
                consolidation: zenoh_protocol::zenoh::ConsolidationMode::None,
                ext_unknown: Vec::default(),
                payload: PushBody::Put(zenoh_protocol::zenoh::put::Put::default()),
            }),
            ext_qos: zenoh_protocol::network::response::ext::QoSType::default(),
            ext_tstamp: None,
            ext_respid: None,
            ext_ts_stack: None,
        },
    );
    assert_eq!(
        primitives1.get_last_name().unwrap(),
        "test/queryable/reply/1"
    );
    let we = primitives1.get_last_key().unwrap();
    // TODO: replace asserts with the ones commented below once optimization of reply wireexpr in route_send_response is enabled
    assert_eq!(we.suffix, "test/queryable/reply/1");
    assert_eq!(we.scope, 0);
    /*assert_eq!(we.suffix, "/reply/1");
    assert_eq!(we.scope, 12);
    assert_eq!(we.mapping, Mapping::Receiver);*/

    // unregister receiver mapping and validate that we is still correct
    unregister_expr(&tables, &mut face1.state.clone(), 12);

    Primitives::send_declare(
        primitives1.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::UndeclareKeyExpr(UndeclareKeyExpr { id: 12 }),
        },
    );

    route_send_response(
        &tables,
        &mut face0.state.clone(),
        &mut Response {
            rid: 1,
            wire_expr: WireExpr {
                scope: 11,
                suffix: "/1".into(),
                mapping: Mapping::Sender,
            },
            payload: ResponseBody::Reply(zenoh_protocol::zenoh::reply::Reply {
                consolidation: zenoh_protocol::zenoh::ConsolidationMode::None,
                ext_unknown: Vec::default(),
                payload: PushBody::Put(zenoh_protocol::zenoh::put::Put::default()),
            }),
            ext_qos: zenoh_protocol::network::response::ext::QoSType::default(),
            ext_tstamp: None,
            ext_respid: None,
            ext_ts_stack: None,
        },
    );
    assert_eq!(
        primitives1.get_last_name().unwrap(),
        "test/queryable/reply/1"
    );
    let we = primitives1.get_last_key().unwrap();
    assert_eq!(we.suffix, "test/queryable/reply/1");
    assert_eq!(we.scope, 0);
}

#[test]
fn client_test() {
    let router = new_router();
    let tables = router.tables.clone();

    let sub_info = SubscriberInfo;

    let primitives0 = Arc::new(ClientPrimitives::new());
    let face0 = router.new_session(primitives0.clone());
    register_expr(&tables, &mut face0.state.clone(), 11, &"test/client".into());
    Primitives::send_declare(
        primitives0.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 11,
                wire_expr: "test/client".into(),
            }),
        },
    );
    face0.declare_subscriber(
        0,
        &WireExpr::from(11).with_suffix("/**"),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    register_expr(
        &tables,
        &mut face0.state.clone(),
        12,
        &WireExpr::from(11).with_suffix("/z1_pub1"),
    );
    Primitives::send_declare(
        primitives0.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 12,
                wire_expr: WireExpr::from(11).with_suffix("/z1_pub1"),
            }),
        },
    );

    let primitives1 = Arc::new(ClientPrimitives::new());
    let face1 = router.new_session(primitives1.clone());
    register_expr(&tables, &mut face1.state.clone(), 21, &"test/client".into());
    Primitives::send_declare(
        primitives1.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 21,
                wire_expr: "test/client".into(),
            }),
        },
    );
    face1.declare_subscriber(
        0,
        &WireExpr::from(21).with_suffix("/**"),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );
    register_expr(
        &tables,
        &mut face1.state.clone(),
        22,
        &WireExpr::from(21).with_suffix("/z2_pub1"),
    );
    Primitives::send_declare(
        primitives1.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 22,
                wire_expr: WireExpr::from(21).with_suffix("/z2_pub1"),
            }),
        },
    );

    let primitives2 = Arc::new(ClientPrimitives::new());
    let face2 = router.new_session(primitives2.clone());
    register_expr(&tables, &mut face2.state.clone(), 31, &"test/client".into());
    Primitives::send_declare(
        primitives2.as_ref(),
        &mut Declare {
            interest_id: None,
            ext_qos: ext::QoSType::DECLARE,
            ext_tstamp: None,
            ext_nodeid: ext::NodeIdType::DEFAULT,
            body: DeclareBody::DeclareKeyExpr(DeclareKeyExpr {
                id: 31,
                wire_expr: "test/client".into(),
            }),
        },
    );
    face2.declare_subscriber(
        0,
        &WireExpr::from(31).with_suffix("/**"),
        &sub_info,
        NodeId::default(),
        &mut |p, m| {
            m.with_mut(|m| {
                p.send_declare(m);
            })
        },
    );

    primitives0.clear_data();
    primitives1.clear_data();
    primitives2.clear_data();

    let route_dummy_data = |face: &Arc<FaceState>, wire_expr| {
        route_data(
            &tables,
            face,
            &mut Push {
                wire_expr,
                ..Put::default().into()
            },
            Reliability::Reliable,
            true,
        );
    };

    route_dummy_data(&face0.state, "test/client/z1_wr1".into());

    // functional check
    assert!(primitives1.get_last_name().is_some());
    assert_eq!(primitives1.get_last_name().unwrap(), "test/client/z1_wr1");
    // mapping strategy check
    // assert_eq!(primitives1.get_last_key().unwrap(), KeyExpr::IdWithSuffix(21, "/z1_wr1".to_string()));

    // functional check
    assert!(primitives2.get_last_name().is_some());
    assert_eq!(primitives2.get_last_name().unwrap(), "test/client/z1_wr1");
    // mapping strategy check
    // assert_eq!(primitives2.get_last_key().unwrap(), KeyExpr::IdWithSuffix(31, "/z1_wr1".to_string()));

    primitives0.clear_data();
    primitives1.clear_data();
    primitives2.clear_data();
    route_dummy_data(&face0.state, WireExpr::from(11).with_suffix("/z1_wr2"));

    // functional check
    assert!(primitives1.get_last_name().is_some());
    assert_eq!(primitives1.get_last_name().unwrap(), "test/client/z1_wr2");
    // mapping strategy check
    // assert_eq!(primitives1.get_last_key().unwrap(), KeyExpr::IdWithSuffix(21, "/z1_wr2".to_string()));

    // functional check
    assert!(primitives2.get_last_name().is_some());
    assert_eq!(primitives2.get_last_name().unwrap(), "test/client/z1_wr2");
    // mapping strategy check
    // assert_eq!(primitives2.get_last_key().unwrap(), KeyExpr::IdWithSuffix(31, "/z1_wr2".to_string()));

    primitives0.clear_data();
    primitives1.clear_data();
    primitives2.clear_data();
    route_dummy_data(&face1.state, "test/client/**".into());

    // functional check
    assert!(primitives0.get_last_name().is_some());
    assert_eq!(primitives0.get_last_name().unwrap(), "test/client/**");
    // mapping strategy check
    // assert_eq!(primitives1.get_last_key().unwrap(), KeyExpr::IdWithSuffix(11, "/**".to_string()));

    // functional check
    assert!(primitives2.get_last_name().is_some());
    assert_eq!(primitives2.get_last_name().unwrap(), "test/client/**");
    // mapping strategy check
    // assert_eq!(primitives2.get_last_key().unwrap(), KeyExpr::IdWithSuffix(31, "/**".to_string()));

    primitives0.clear_data();
    primitives1.clear_data();
    primitives2.clear_data();
    route_dummy_data(&face0.state, 12.into());

    // functional check
    assert!(primitives1.get_last_name().is_some());
    assert_eq!(primitives1.get_last_name().unwrap(), "test/client/z1_pub1");
    // mapping strategy check
    // assert_eq!(primitives1.get_last_key().unwrap(), KeyExpr::IdWithSuffix(21, "/z1_pub1".to_string()));

    // functional check
    assert!(primitives2.get_last_name().is_some());
    assert_eq!(primitives2.get_last_name().unwrap(), "test/client/z1_pub1");
    // mapping strategy check
    // assert_eq!(primitives2.get_last_key().unwrap(), KeyExpr::IdWithSuffix(31, "/z1_pub1".to_string()));

    primitives0.clear_data();
    primitives1.clear_data();
    primitives2.clear_data();
    route_dummy_data(&face1.state, 22.into());

    // functional check
    assert!(primitives0.get_last_name().is_some());
    assert_eq!(primitives0.get_last_name().unwrap(), "test/client/z2_pub1");
    // mapping strategy check
    // assert_eq!(primitives1.get_last_key().unwrap(), KeyExpr::IdWithSuffix(11, "/z2_pub1".to_string()));

    // functional check
    assert!(primitives2.get_last_name().is_some());
    assert_eq!(primitives2.get_last_name().unwrap(), "test/client/z2_pub1");
    // mapping strategy check
    // assert_eq!(primitives2.get_last_key().unwrap(), KeyExpr::IdWithSuffix(31, "/z2_pub1".to_string()));
}

#[test]
fn get_best_key_test() {
    let router = new_router();

    let primitives = Arc::new(DummyPrimitives {});
    let face1 = router.new_session(primitives.clone());
    let face2 = router.new_session(primitives.clone());
    let face3 = router.new_session(primitives);

    let root = zread!(router.tables.tables).data._get_root().clone();
    let register_expr = |face: &Face, id: ExprId, expr: &str| {
        register_expr(&router.tables, &mut face.state.clone(), id, &expr.into());
    };
    let get_best_key = |resource, suffix, face: &Face| {
        Resource::get_resource(&root, resource)
            .unwrap()
            .get_best_key(suffix, face.state.id)
    };

    register_expr(&face1, 1, "a");
    register_expr(&face2, 2, "a/b");
    register_expr(&face2, 3, "a/b/c");
    register_expr(&face3, 4, "a/d");

    macro_rules! assert_wire_expr {
        ($key:expr, {scope: $scope:expr, suffix: $suffix:expr}) => {
            assert_eq!($key.scope, $scope);
            assert_eq!($key.suffix, $suffix);
        };
    }
    assert_wire_expr!(get_best_key("", "a", &face1), { scope: 1, suffix: "" });
    assert_wire_expr!(get_best_key("", "a/b", &face1), { scope: 1, suffix: "/b" });
    assert_wire_expr!(get_best_key("a", "", &face1), { scope: 1, suffix: "" });
    assert_wire_expr!(get_best_key("a", "/b", &face1), { scope: 1, suffix: "/b" });
    assert_wire_expr!(get_best_key("a/b", "", &face1), { scope: 1, suffix: "/b" });
    assert_wire_expr!(get_best_key("", "e", &face1), { scope: 0, suffix: "e" });
    assert_wire_expr!(get_best_key("", "a", &face2), { scope: 0, suffix: "a" });
    assert_wire_expr!(get_best_key("", "a/b", &face2), { scope: 2, suffix: "" });
    assert_wire_expr!(get_best_key("", "a/b/c", &face2), { scope: 3, suffix: "" });
    assert_wire_expr!(get_best_key("", "a/b/c/d", &face2), { scope: 3, suffix: "/d" });
    assert_wire_expr!(get_best_key("a", "", &face2), { scope: 0, suffix: "a" });
    assert_wire_expr!(get_best_key("a", "/b", &face2), { scope: 2, suffix: "" });
    assert_wire_expr!(get_best_key("a", "/d", &face2), { scope: 0, suffix: "a/d" });
    assert_wire_expr!(get_best_key("a/b", "", &face2), { scope: 2, suffix: "" });
}

#[test]
fn big_key_expr() {
    let router = new_router();

    let primitives = Arc::new(DummyPrimitives {});
    let face = router.new_session(primitives.clone());

    let root = zread!(router.tables.tables).data._get_root().clone();
    let key_expr = KeyExpr::new(vec!["a/"; 10000].concat() + "a").unwrap();
    let wire_expr = WireExpr::from(&**key_expr);
    register_expr(&router.tables, &mut face.state.clone(), 1, &wire_expr);
    let res = Resource::get_resource(&root, &key_expr).unwrap();
    root.get_best_key(&key_expr, face.state.id);
    res.get_best_key("/a", face.state.id + 1);
    Resource::get_matches(&face.tables.tables.read().unwrap().data, &key_expr);
}

fn new_gateway_with_south_clients() -> Gateway {
    let mut config = Config::default().expanded();
    config.set_mode(Some(WhatAmI::Client)).unwrap();
    GatewayBuilder::new(&config)
        .subregions(vec![Region::Local, Region::default_south(WhatAmI::Client)])
        .build()
        .unwrap()
}

fn new_south_client_face(gateway: &Gateway) -> Arc<Face> {
    let _ctrl_lock = zlock!(gateway.tables.ctrl_lock);
    let mut wtables = zwrite!(gateway.tables.tables);
    let tables = &mut *wtables;

    let fid = tables.data.new_face_id();
    let zid = ZenohIdProto::default();
    let region = Region::default_south(WhatAmI::Client);
    let builder = FaceStateBuilder::new(
        fid,
        zid,
        region,
        Bound::North,
        Arc::new(DummyPrimitives),
        tables.hats.map_ref(|hat| hat.new_face()),
    )
    .whatami(WhatAmI::Client);

    #[cfg(feature = "stats")]
    let builder = builder.stats(tables.data.stats.unicast_transport_stats(
        zid,
        WhatAmI::Client,
        None,
    ));

    let state = Arc::new(builder.build());
    tables.data.faces.insert(fid, state.clone());

    Arc::new(Face {
        tables: gateway.tables.clone(),
        state,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn shared_entity_face_ctx_cleaned_on_close_and_undeclare_test() {
    let peer = new_gateway_with_south_clients();
    let tables = peer.tables.clone();
    let send_declare = &mut |p: &Arc<dyn EPrimitives + Send + Sync>, m: RoutingContext<Declare>| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    };

    let local_face = peer.new_session(Arc::new(DummyPrimitives));
    let qinfo = QueryableInfoType {
        complete: true,
        distance: 0,
    };

    local_face.declare_subscriber(
        1,
        &"test/*/presence".into(),
        &SubscriberInfo,
        NodeId::default(),
        send_declare,
    );
    local_face.declare_queryable(
        1,
        &"test/*/qabl".into(),
        &qinfo,
        NodeId::default(),
        send_declare,
    );
    local_face.declare_token(
        1,
        &"test/*/token".into(),
        NodeId::default(),
        None,
        send_declare,
    );
    register_expr(
        &tables,
        &mut local_face.state.clone(),
        1,
        &"test/shared/key".into(),
    );
    register_expr(
        &tables,
        &mut local_face.state.clone(),
        2,
        &"test/a/presence".into(),
    );
    register_expr(
        &tables,
        &mut local_face.state.clone(),
        3,
        &"test/a/qabl".into(),
    );

    // Cover both cross-region (south client vs local) and same-region (local vs local) faces,
    // and both undeclare-then-close and close-without-undeclare paths.
    for same_region in [false, true] {
        for undeclare_first in [false, true] {
            let client = if same_region {
                peer.new_session(Arc::new(DummyPrimitives))
            } else {
                new_south_client_face(&peer)
            };
            let client_fid = client.state.id;
            let weak_state = Arc::downgrade(&client.state);

            client.declare_subscriber(
                10,
                &"test/*/presence".into(),
                &SubscriberInfo,
                NodeId::default(),
                send_declare,
            );
            client.declare_queryable(
                11,
                &"test/*/qabl".into(),
                &qinfo,
                NodeId::default(),
                send_declare,
            );
            client.declare_token(
                12,
                &"test/*/token".into(),
                NodeId::default(),
                None,
                send_declare,
            );
            register_expr(
                &tables,
                &mut client.state.clone(),
                13,
                &"test/shared/key".into(),
            );

            // Populate cached data and query routes so the test also verifies route invalidation
            // drops references to the departing face.
            route_data(
                &tables,
                &local_face.state,
                &mut Push {
                    wire_expr: WireExpr::from(2),
                    ..Put::default().into()
                },
                Reliability::Reliable,
                true,
            );
            local_face.route_query(&mut Request {
                id: 1,
                wire_expr: WireExpr::from(3),
                payload: RequestBody::Query(zenoh_protocol::zenoh::query::Query::default()),
                ext_qos: zenoh_protocol::network::request::ext::QoSType::default(),
                ext_tstamp: None,
                ext_nodeid: NodeIdType::DEFAULT,
                ext_target: QueryTarget::All,
                ext_budget: None,
                ext_timeout: None,
                ext_ts_stack: None,
            });
            route_send_response_final(&tables, &mut client.state.clone(), 1);
            route_send_response_final(&tables, &mut local_face.state.clone(), 1);

            if undeclare_first {
                client.undeclare_subscriber(
                    10,
                    &WireExpr::empty(),
                    NodeId::default(),
                    send_declare,
                );
                client.undeclare_queryable(11, &WireExpr::empty(), NodeId::default(), send_declare);
                client.undeclare_token(12, &WireExprType::null(), NodeId::default(), send_declare);
                unregister_expr(&tables, &mut client.state.clone(), 13);

                let rtables = zread!(tables.tables);
                let root = rtables.data._get_root();
                for expr in [
                    "test/*/presence",
                    "test/*/qabl",
                    "test/*/token",
                    "test/shared/key",
                ] {
                    let res = Resource::get_resource(root, expr).unwrap();
                    assert!(
                        !res.face_ctxs.contains_key(&client_fid),
                        "stale FaceContext left on {expr} after undeclare (same_region={same_region})"
                    );
                }
            }

            client.send_close();
            drop(client);

            assert!(
                weak_state.upgrade().is_none(),
                "FaceState leaked after close (same_region={same_region}, undeclare_first={undeclare_first})"
            );
        }
    }

    local_face.send_close();
}

#[test]
fn nested_resources_cleaned_on_close_test() {
    let peer = new_gateway_with_south_clients();
    let tables = peer.tables.clone();
    let send_declare = &mut |p: &Arc<dyn EPrimitives + Send + Sync>, m: RoutingContext<Declare>| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    };

    let qinfo = QueryableInfoType {
        complete: true,
        distance: 0,
    };

    for (round, (undeclare_first, parent_first)) in
        [(false, true), (true, true), (false, false), (true, false)]
            .into_iter()
            .enumerate()
    {
        let client = new_south_client_face(&peer);
        let weak_state = Arc::downgrade(&client.state);

        let prefix = format!("test/client{round}");
        let req = format!("{prefix}/req");
        let items = format!("{prefix}/req/items");
        let leaf = format!("{prefix}/req/items/leaf");

        let (id_req, id_items, id_leaf) = if parent_first { (1, 2, 3) } else { (3, 2, 1) };
        register_expr(
            &tables,
            &mut client.state.clone(),
            id_req,
            &req.as_str().into(),
        );
        register_expr(
            &tables,
            &mut client.state.clone(),
            id_items,
            &items.as_str().into(),
        );
        register_expr(
            &tables,
            &mut client.state.clone(),
            id_leaf,
            &leaf.as_str().into(),
        );

        client.declare_queryable(
            1,
            &WireExpr::from(id_req),
            &qinfo,
            NodeId::default(),
            send_declare,
        );
        client.declare_queryable(
            2,
            &WireExpr::from(id_items),
            &qinfo,
            NodeId::default(),
            send_declare,
        );
        client.declare_queryable(
            3,
            &WireExpr::from(id_leaf),
            &qinfo,
            NodeId::default(),
            send_declare,
        );

        let get_weak = |key: &str| {
            Arc::downgrade(
                &Resource::get_resource(zread!(tables.tables).data._get_root(), key).unwrap(),
            )
        };
        let weak_prefix = get_weak(&prefix);
        let weak_req = get_weak(&req);
        let weak_items = get_weak(&items);
        let weak_leaf = get_weak(&leaf);

        if undeclare_first {
            client.undeclare_queryable(1, &WireExpr::empty(), NodeId::default(), send_declare);
            client.undeclare_queryable(2, &WireExpr::empty(), NodeId::default(), send_declare);
            client.undeclare_queryable(3, &WireExpr::empty(), NodeId::default(), send_declare);
        }

        client.send_close();
        drop(client);

        assert!(
            weak_state.upgrade().is_none(),
            "FaceState leaked in round {round} (undeclare_first={undeclare_first}, parent_first={parent_first})"
        );
        assert!(
            weak_leaf.upgrade().is_none(),
            "leaf resource leaked in round {round} (undeclare_first={undeclare_first}, parent_first={parent_first})"
        );
        assert!(
            weak_items.upgrade().is_none(),
            "items resource leaked in round {round} (undeclare_first={undeclare_first}, parent_first={parent_first})"
        );
        assert!(
            weak_req.upgrade().is_none(),
            "req resource leaked in round {round} (undeclare_first={undeclare_first}, parent_first={parent_first})"
        );
        assert!(
            weak_prefix.upgrade().is_none(),
            "prefix resource leaked in round {round} (undeclare_first={undeclare_first}, parent_first={parent_first})"
        );
    }

    assert!(
        zread!(tables.tables).data._get_root().children.is_empty(),
        "root resource tree should be empty after all client sessions close"
    );
}

fn new_peer_gateway() -> Gateway {
    let mut config = Config::default().expanded();
    config.set_mode(Some(WhatAmI::Peer)).unwrap();
    let gw = GatewayBuilder::new(&config).build().unwrap();
    {
        let mut wtables = zwrite!(gw.tables.tables);
        if let Some(peer_hat) = wtables.hats[Region::North]
            .as_any_mut()
            .downcast_mut::<crate::net::routing::hat::peer::Hat>()
        {
            *peer_hat = crate::net::routing::hat::peer::Hat::Gossip { gossip: None };
        }
    }
    gw
}

fn new_peer_face(gateway: &Gateway, with_interceptor: bool) -> Arc<Face> {
    let _ctrl_lock = zlock!(gateway.tables.ctrl_lock);
    let mut wtables = zwrite!(gateway.tables.tables);
    let tables = &mut *wtables;

    let fid = tables.data.new_face_id();
    let zid = ZenohIdProto::rand();
    let mut builder = FaceStateBuilder::new(
        fid,
        zid,
        Region::North,
        Bound::North,
        Arc::new(DummyPrimitives),
        tables.hats.map_ref(|hat| hat.new_face()),
    )
    .whatami(WhatAmI::Peer);

    if with_interceptor {
        builder = builder.ingress_interceptors(Arc::new(ArcSwapOption::from_pointee(
            InterceptorsChain::new(vec![], 1),
        )));
    }

    #[cfg(feature = "stats")]
    let builder = builder.stats(tables.data.stats.unicast_transport_stats(
        zid,
        WhatAmI::Peer,
        None,
    ));

    let state = Arc::new(builder.build());
    tables.data.faces.insert(fid, state.clone());

    Arc::new(Face {
        tables: gateway.tables.clone(),
        state,
    })
}

#[test]
fn peer_hat_shared_queryable_and_interest_cleanup_test() {
    let gw = new_peer_gateway();
    let tables = gw.tables.clone();
    let send_declare = &mut |p: &Arc<dyn EPrimitives + Send + Sync>, m: RoutingContext<Declare>| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    };
    let qinfo = QueryableInfoType {
        complete: true,
        distance: 0,
    };

    let peer_a = new_peer_face(&gw, false);
    let peer_b = new_peer_face(&gw, false);
    let peer_b_fid = peer_b.state.id;
    let weak_peer_b = Arc::downgrade(&peer_b.state);

    // Both peers declare the same queryable; peer_b also declares a sole queryable and subscriber,
    // then undeclares via non-empty WireExpr and closes while peer_a stays alive.
    peer_a.declare_queryable(
        1,
        &"test/peer/qabl".into(),
        &qinfo,
        NodeId::default(),
        send_declare,
    );
    peer_b.declare_queryable(
        2,
        &"test/peer/qabl".into(),
        &qinfo,
        NodeId::default(),
        send_declare,
    );
    peer_b.declare_queryable(
        4,
        &"test/peer/sole_qabl".into(),
        &qinfo,
        NodeId::default(),
        send_declare,
    );
    peer_b.declare_subscriber(
        3,
        &"test/peer/sub".into(),
        &SubscriberInfo,
        NodeId::default(),
        send_declare,
    );

    // Populate cached query route targeting peer_a and peer_b.
    let local = gw.new_session(Arc::new(DummyPrimitives));
    register_expr(
        &tables,
        &mut local.state.clone(),
        1,
        &"test/peer/qabl".into(),
    );
    local.route_query(&mut Request {
        id: 1,
        wire_expr: WireExpr::from(1),
        payload: RequestBody::Query(zenoh_protocol::zenoh::query::Query::default()),
        ext_qos: zenoh_protocol::network::request::ext::QoSType::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
        ext_target: QueryTarget::All,
        ext_budget: None,
        ext_timeout: None,
        ext_ts_stack: None,
    });
    route_send_response_final(&tables, &mut peer_a.state.clone(), 1);
    route_send_response_final(&tables, &mut peer_b.state.clone(), 1);

    // Remote interest registered in hat/peer; closed without interest_final so close_face cleans it.
    peer_b.send_interest(&mut Interest {
        id: 7,
        mode: InterestMode::Future,
        options: InterestOptions::SUBSCRIBERS,
        wire_expr: Some("test/peer/interest".into()),
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    let weak_interest_res = Arc::downgrade(
        &Resource::get_resource(zread!(tables.tables).data._get_root(), "test/peer/interest")
            .unwrap(),
    );

    // Undeclare with non-empty WireExpr exercises removing the redundant Arc clone before clean().
    peer_b.undeclare_queryable(2, &"test/peer/qabl".into(), NodeId::default(), send_declare);
    peer_b.undeclare_queryable(
        4,
        &"test/peer/sole_qabl".into(),
        NodeId::default(),
        send_declare,
    );
    peer_b.undeclare_subscriber(3, &"test/peer/sub".into(), NodeId::default(), send_declare);
    {
        let rtables = zread!(tables.tables);
        let qres = Resource::get_resource(rtables.data._get_root(), "test/peer/qabl").unwrap();
        assert!(!qres.face_ctxs.contains_key(&peer_b_fid));
        assert!(Resource::get_resource(rtables.data._get_root(), "test/peer/sole_qabl").is_none());
        assert!(Resource::get_resource(rtables.data._get_root(), "test/peer/sub").is_none());
    }

    peer_b.send_close();
    drop(peer_b);
    assert!(
        weak_peer_b.upgrade().is_none(),
        "peer FaceState leaked after DisableRoutes undeclare and close"
    );
    assert!(
        weak_interest_res.upgrade().is_none(),
        "peer remote_interest resource leaked after close_face"
    );

    peer_a.send_close();
    local.send_close();
}

#[test]
fn interest_final_unset_finalized_and_interceptor_cleanup_test() {
    let gw = new_gateway_with_south_clients();
    let tables = gw.tables.clone();
    let send_declare = &mut |p: &Arc<dyn EPrimitives + Send + Sync>, m: RoutingContext<Declare>| {
        m.with_mut(|m| {
            p.send_declare(m);
        })
    };

    // 1. Keyexpr-only and subscriber-only interests cleaned on interest_final and on send_close.
    let client = new_south_client_face(&gw);
    client.send_interest(&mut Interest {
        id: 1,
        mode: InterestMode::Future,
        options: InterestOptions::KEYEXPRS,
        wire_expr: Some("test/key_only/final".into()),
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    let weak_key_final = Arc::downgrade(
        &Resource::get_resource(
            zread!(tables.tables).data._get_root(),
            "test/key_only/final",
        )
        .unwrap(),
    );
    client.send_interest(&mut Interest {
        id: 1,
        mode: InterestMode::Final,
        options: InterestOptions::empty(),
        wire_expr: None,
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    assert!(
        weak_key_final.upgrade().is_none(),
        "keyexpr-only interest resource leaked after interest_final"
    );

    client.send_interest(&mut Interest {
        id: 3,
        mode: InterestMode::Future,
        options: InterestOptions::SUBSCRIBERS,
        wire_expr: Some("test/sub_only/final".into()),
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    let weak_sub_final = Arc::downgrade(
        &Resource::get_resource(
            zread!(tables.tables).data._get_root(),
            "test/sub_only/final",
        )
        .unwrap(),
    );
    client.send_interest(&mut Interest {
        id: 3,
        mode: InterestMode::Final,
        options: InterestOptions::empty(),
        wire_expr: None,
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    assert!(
        weak_sub_final.upgrade().is_none(),
        "subscriber-only interest resource leaked after interest_final"
    );

    client.send_interest(&mut Interest {
        id: 2,
        mode: InterestMode::Future,
        options: InterestOptions::KEYEXPRS,
        wire_expr: Some("test/key_only/close".into()),
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    let weak_key_close = Arc::downgrade(
        &Resource::get_resource(
            zread!(tables.tables).data._get_root(),
            "test/key_only/close",
        )
        .unwrap(),
    );

    client.send_interest(&mut Interest {
        id: 4,
        mode: InterestMode::Future,
        options: InterestOptions::SUBSCRIBERS,
        wire_expr: Some("test/sub_only/close".into()),
        ext_qos: Default::default(),
        ext_tstamp: None,
        ext_nodeid: NodeIdType::DEFAULT,
    });
    let weak_sub_close = Arc::downgrade(
        &Resource::get_resource(
            zread!(tables.tables).data._get_root(),
            "test/sub_only/close",
        )
        .unwrap(),
    );

    // 2. InterestState::unset_finalized removes an otherwise empty FaceContext.
    let finalized_res = {
        let mut wtables = zwrite!(tables.tables);
        let mut root = wtables.data._get_root().clone();
        let mut res = Resource::make_resource(&mut wtables, &mut root, "test/unset/finalized");
        zenoh_sync::get_mut_unchecked(&mut res).face_ctxs.insert(
            client.state.id,
            Arc::new(FaceContext::new(client.state.clone())),
        );
        res
    };
    let mut istate = InterestState::new(
        client.state.id,
        InterestOptions::SUBSCRIBERS,
        Some(finalized_res.clone()),
        true,
    );
    assert!(
        finalized_res
            .face_ctxs
            .get(&client.state.id)
            .unwrap()
            .subscriber_interest_finalized
    );
    istate.unset_finalized();
    assert!(
        !finalized_res.face_ctxs.contains_key(&client.state.id),
        "empty FaceContext left after InterestState::unset_finalized"
    );
    drop(istate);
    {
        let _wtables = zwrite!(tables.tables);
        let mut res = finalized_res;
        Resource::clean(&mut res);
    }

    client.send_close();
    drop(client);
    assert!(
        weak_key_close.upgrade().is_none(),
        "remote_key_interests resource leaked after send_close"
    );
    assert!(
        weak_sub_close.upgrade().is_none(),
        "broker remote_interests resource leaked after send_close"
    );

    // 3. Active interceptor on unregister_expr does not panic after removing empty FaceContext,
    // and non-empty FaceContext is retained while remote_expr_id is still set.
    let peer_gw = new_peer_gateway();
    let peer_tables = peer_gw.tables.clone();
    let face = new_peer_face(&peer_gw, true);
    let fid = face.state.id;

    register_expr(
        &peer_tables,
        &mut face.state.clone(),
        42,
        &"test/kept/expr".into(),
    );
    face.declare_subscriber(
        1,
        &WireExpr::from(42),
        &SubscriberInfo,
        NodeId::default(),
        send_declare,
    );
    face.undeclare_subscriber(1, &WireExpr::from(42), NodeId::default(), send_declare);
    {
        let rtables = zread!(peer_tables.tables);
        let res = Resource::get_resource(rtables.data._get_root(), "test/kept/expr").unwrap();
        assert!(
            res.face_ctxs.contains_key(&fid),
            "FaceContext should stay while remote_expr_id is still registered"
        );
    }
    unregister_expr(&peer_tables, &mut face.state.clone(), 42);
    assert!(Resource::get_resource(
        zread!(peer_tables.tables).data._get_root(),
        "test/kept/expr"
    )
    .is_none());
    face.send_close();
}
