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
use core::convert::TryFrom;

use zenoh_buffers::{
    reader::{DidntRead, Reader},
    writer::{DidntWrite, Writer},
};
use zenoh_codec::{RCodec, WCodec, Zenoh080, Zenoh080Bounded};
use zenoh_protocol::{
    common::imsg,
    core::{Locator, WhatAmI, ZenohIdProto},
};

use super::Zenoh080Routing;
use crate::net::protocol::{
    linkstate,
    linkstate::{LinkState, LinkStateList},
};

/// Cap initial pre-allocation for wire-decoded collections to avoid memory amplification
/// on large malformed buffers; valid larger lists grow dynamically as elements are decoded.
const MAX_PREALLOC_LEN: usize = 64;

/// Minimum encoded byte size of a `LinkState`: `options`, `psid`, `sn`, and `links_len`
/// (each VLE field consumes at least 1 byte on the wire).
const MIN_LINK_STATE_WIRE_SIZE: usize = 4;

// LinkState
impl<W> WCodec<&LinkState, &mut W> for Zenoh080Routing
where
    W: Writer,
{
    type Output = Result<(), DidntWrite>;

    fn write(self, writer: &mut W, x: &LinkState) -> Self::Output {
        let codec = Zenoh080::new();
        // Options
        let mut options = 0;
        if x.zid.is_some() {
            options |= linkstate::PID;
        }
        if x.whatami.is_some() {
            options |= linkstate::WAI;
        }
        if x.locators.is_some() {
            options |= linkstate::LOC;
        }
        if x.link_weights.is_some() {
            options |= linkstate::WGT;
        }
        if x.is_gateway {
            options |= linkstate::GWY;
        }
        codec.write(&mut *writer, options)?;

        // Body
        codec.write(&mut *writer, x.psid)?;
        codec.write(&mut *writer, x.sn)?;
        if let Some(zid) = x.zid.as_ref() {
            codec.write(&mut *writer, zid)?;
        }
        if let Some(wai) = x.whatami {
            let wai: u8 = wai.into();
            codec.write(&mut *writer, wai)?;
        }
        if let Some(locators) = x.locators.as_ref() {
            codec.write(&mut *writer, locators.as_slice())?;
        }
        codec.write(&mut *writer, x.links.len())?;
        for l in x.links.iter() {
            codec.write(&mut *writer, *l)?;
        }
        if let Some(link_weights) = x.link_weights.as_ref() {
            // do not write len since it is the same as that of links
            for w in link_weights.iter() {
                codec.write(&mut *writer, w)?;
            }
        }

        Ok(())
    }
}

impl<R> RCodec<LinkState, &mut R> for Zenoh080Routing
where
    R: Reader,
{
    type Error = DidntRead;

    fn read(self, reader: &mut R) -> Result<LinkState, Self::Error> {
        let codec = Zenoh080::new();
        let options: u64 = codec.read(&mut *reader)?;
        let psid: u64 = codec.read(&mut *reader)?;
        let sn: u64 = codec.read(&mut *reader)?;
        let zid = if imsg::has_option(options, linkstate::PID) {
            let zid: ZenohIdProto = codec.read(&mut *reader)?;
            Some(zid)
        } else {
            None
        };
        let whatami = if imsg::has_option(options, linkstate::WAI) {
            let wai: u8 = codec.read(&mut *reader)?;
            Some(WhatAmI::try_from(wai).map_err(|_| DidntRead)?)
        } else {
            None
        };
        let locators = if imsg::has_option(options, linkstate::LOC) {
            let locs: Vec<Locator> = codec.read(&mut *reader)?;
            Some(locs)
        } else {
            None
        };
        let links_len: usize = Zenoh080Bounded::<usize>::new().read(&mut *reader)?;
        let has_weights = imsg::has_option(options, linkstate::WGT);
        // Each link is a u64 VLE (>= 1 byte); when WGT is set, each weight is also a u16 VLE (>= 1 byte).
        let min_bytes_per_link = if has_weights { 2 } else { 1 };
        if links_len > reader.remaining() / min_bytes_per_link {
            return Err(DidntRead);
        }
        let mut links: Vec<u64> = Vec::with_capacity(links_len.min(MAX_PREALLOC_LEN));
        for _ in 0..links_len {
            let l: u64 = codec.read(&mut *reader)?;
            links.push(l);
        }

        let link_weights = if has_weights {
            // number of weights is the same as number of links
            if links_len > reader.remaining() {
                return Err(DidntRead);
            }
            let mut weights: Vec<u16> = Vec::with_capacity(links_len.min(MAX_PREALLOC_LEN));
            for _ in 0..links_len {
                let w: u16 = codec.read(&mut *reader)?;
                weights.push(w);
            }
            Some(weights)
        } else {
            None
        };

        let is_gateway = imsg::has_option(options, linkstate::GWY);

        Ok(LinkState {
            psid,
            sn,
            zid,
            whatami,
            locators,
            links,
            link_weights,
            is_gateway,
        })
    }
}

// LinkStateList
impl<W> WCodec<&LinkStateList, &mut W> for Zenoh080Routing
where
    W: Writer,
{
    type Output = Result<(), DidntWrite>;

    fn write(self, writer: &mut W, x: &LinkStateList) -> Self::Output {
        let codec = Zenoh080::new();

        codec.write(&mut *writer, x.link_states.len())?;
        for ls in x.link_states.iter() {
            self.write(&mut *writer, ls)?;
        }

        Ok(())
    }
}

impl<R> RCodec<LinkStateList, &mut R> for Zenoh080Routing
where
    R: Reader,
{
    type Error = DidntRead;

    fn read(self, reader: &mut R) -> Result<LinkStateList, Self::Error> {
        let len: usize = Zenoh080Bounded::<usize>::new().read(&mut *reader)?;
        if len > reader.remaining() / MIN_LINK_STATE_WIRE_SIZE {
            return Err(DidntRead);
        }
        let mut link_states = Vec::with_capacity(len.min(MAX_PREALLOC_LEN));
        for _ in 0..len {
            let ls: LinkState = self.read(&mut *reader)?;
            link_states.push(ls);
        }

        Ok(LinkStateList { link_states })
    }
}

#[cfg(test)]
mod tests {
    use zenoh_buffers::{
        reader::{DidntRead, HasReader},
        writer::HasWriter,
    };
    use zenoh_codec::{RCodec, WCodec, Zenoh080};
    use zenoh_protocol::core::{Locator, WhatAmI, ZenohIdProto};

    use super::Zenoh080Routing;
    use crate::net::protocol::linkstate::{self, LinkState, LinkStateList};

    #[test]
    fn test_link_state_list_decode_rejects_huge_len() {
        let codec = Zenoh080::new();
        let routing_codec = Zenoh080Routing::new();

        for bad_len in [u64::MAX, usize::MAX as u64, (usize::MAX / 2) as u64, 10] {
            let mut buf = Vec::new();
            codec.write(&mut buf.writer(), bad_len).unwrap();
            let mut reader = buf.reader();
            let res: Result<LinkStateList, DidntRead> = routing_codec.read(&mut reader);
            assert!(
                res.is_err(),
                "expected DidntRead for malformed LinkStateList len={bad_len}"
            );
        }
    }

    #[test]
    fn test_link_state_decode_rejects_huge_links_len() {
        let codec = Zenoh080::new();
        let routing_codec = Zenoh080Routing::new();

        for bad_links_len in [u64::MAX, usize::MAX as u64, (usize::MAX / 2) as u64, 100] {
            let mut buf = Vec::new();
            {
                let mut writer = buf.writer();
                codec.write(&mut writer, 0u64).unwrap(); // options
                codec.write(&mut writer, 1u64).unwrap(); // psid
                codec.write(&mut writer, 1u64).unwrap(); // sn
                codec.write(&mut writer, bad_links_len).unwrap(); // links_len
            }
            let mut reader = buf.reader();
            let res: Result<LinkState, DidntRead> = routing_codec.read(&mut reader);
            assert!(
                res.is_err(),
                "expected DidntRead for malformed LinkState links_len={bad_links_len}"
            );
        }
    }

    #[test]
    fn test_link_state_decode_rejects_huge_link_weights_len() {
        let codec = Zenoh080::new();
        let routing_codec = Zenoh080Routing::new();

        // Huge links_len with WGT option set
        {
            let mut buf = Vec::new();
            {
                let mut writer = buf.writer();
                codec.write(&mut writer, linkstate::WGT).unwrap(); // options
                codec.write(&mut writer, 1u64).unwrap(); // psid
                codec.write(&mut writer, 1u64).unwrap(); // sn
                codec.write(&mut writer, u64::MAX).unwrap(); // links_len
            }
            let mut reader = buf.reader();
            let res: Result<LinkState, DidntRead> = routing_codec.read(&mut reader);
            assert!(res.is_err());
        }

        // Valid links bytes present, but missing link_weights bytes
        {
            let mut buf = Vec::new();
            {
                let mut writer = buf.writer();
                codec.write(&mut writer, linkstate::WGT).unwrap(); // options
                codec.write(&mut writer, 1u64).unwrap(); // psid
                codec.write(&mut writer, 1u64).unwrap(); // sn
                codec.write(&mut writer, 4usize).unwrap(); // links_len
                for l in 0..4u64 {
                    codec.write(&mut writer, l).unwrap();
                }
                // Only 1 weight instead of 4
                codec.write(&mut writer, 10u16).unwrap();
            }
            let mut reader = buf.reader();
            let res: Result<LinkState, DidntRead> = routing_codec.read(&mut reader);
            assert!(res.is_err());
        }
    }

    #[test]
    fn test_link_state_decode_rejects_huge_locators_len() {
        let codec = Zenoh080::new();
        let routing_codec = Zenoh080Routing::new();

        let mut buf = Vec::new();
        {
            let mut writer = buf.writer();
            codec.write(&mut writer, linkstate::LOC).unwrap(); // options
            codec.write(&mut writer, 1u64).unwrap(); // psid
            codec.write(&mut writer, 1u64).unwrap(); // sn
            codec.write(&mut writer, u64::MAX).unwrap(); // locators len
        }
        let mut reader = buf.reader();
        let res: Result<LinkState, DidntRead> = routing_codec.read(&mut reader);
        assert!(res.is_err());
    }

    #[test]
    fn test_link_state_list_roundtrip_and_empty() {
        let routing_codec = Zenoh080Routing::new();

        // Empty list
        let empty = LinkStateList {
            link_states: vec![],
        };
        let mut buf = Vec::new();
        routing_codec.write(&mut buf.writer(), &empty).unwrap();
        let decoded: LinkStateList = routing_codec.read(&mut buf.reader()).unwrap();
        assert_eq!(decoded, empty);

        // Populated list with all optional fields
        let list = LinkStateList {
            link_states: vec![LinkState {
                psid: 42,
                sn: 7,
                zid: Some("a0".parse::<ZenohIdProto>().unwrap()),
                whatami: Some(WhatAmI::Router),
                locators: Some(vec!["tcp/127.0.0.1:7447".parse::<Locator>().unwrap()]),
                links: vec![1, 2, 3],
                link_weights: Some(vec![10, 20, 30]),
                is_gateway: true,
            }],
        };
        let mut buf = Vec::new();
        routing_codec.write(&mut buf.writer(), &list).unwrap();
        let decoded: LinkStateList = routing_codec.read(&mut buf.reader()).unwrap();
        assert_eq!(decoded, list);

        // Large valid list (> MAX_PREALLOC_LEN) still round-trips cleanly
        let large = LinkStateList {
            link_states: (0..100u64)
                .map(|i| LinkState {
                    psid: i,
                    sn: i,
                    zid: None,
                    whatami: None,
                    locators: None,
                    links: (0..80u64).collect(),
                    link_weights: Some((0..80u16).collect()),
                    is_gateway: false,
                })
                .collect(),
        };
        let mut buf = Vec::new();
        routing_codec.write(&mut buf.writer(), &large).unwrap();
        let decoded: LinkStateList = routing_codec.read(&mut buf.reader()).unwrap();
        assert_eq!(decoded, large);
    }
}
