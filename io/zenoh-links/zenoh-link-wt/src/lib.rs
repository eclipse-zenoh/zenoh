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

//! ⚠️ WARNING ⚠️
//!
//! This crate is intended for Zenoh's internal use.
//!
//! [Click here for Zenoh's documentation](https://docs.rs/zenoh/latest/zenoh)
//!
//! # WebTransport link (`wt/<host>:<port>`)
//!
//! [WebTransport](https://www.w3.org/TR/webtransport/) over HTTP/3, so that web browsers can open
//! a native Zenoh session with a router, peer or client, without a protocol bridge.
//!
//! A link is one WebTransport session carrying one bidirectional stream, opened by the connecting
//! side. The stream carries Zenoh batches exactly like a TCP or QUIC stream does (each batch
//! prefixed by its length as a little-endian `u16`), so a browser can run the same codec it would
//! run over any stream link. The listener accepts a session on any request path.
//!
//! TLS is configured like the `quic` and `tls` links (`transport/link/tls` in the configuration).
//! When a listener has no certificate configured, it generates a self-signed ECDSA P-256
//! certificate valid for [`SELF_SIGNED_VALIDITY_DAYS`] days, which browsers accept through
//! [`serverCertificateHashes`](https://www.w3.org/TR/webtransport/#dom-webtransportoptions-servercertificatehashes),
//! and renews it every [`SELF_SIGNED_RENEW_DAYS`] days. Each certificate's SHA-256 is logged;
//! a Rust client pins it with the [`WT_SERVER_CERTIFICATE_HASH`] endpoint option.
use std::str::FromStr;

use async_trait::async_trait;
use zenoh_core::zconfigurable;
use zenoh_link_commons::LocatorInspector;
use zenoh_protocol::{
    core::{Locator, Metadata, Reliability},
    transport::BatchSize,
};
use zenoh_result::ZResult;

mod cert;
mod unicast;
pub use cert::SelfSignedCertificate;
pub use unicast::*;
/// The WebTransport link reads the same TLS configuration as the QUIC link.
pub use zenoh_link_commons::quic::TlsConfigurator as WtConfigurator;

// A WebTransport stream is a byte stream: Zenoh prefixes each batch with its length on 16 bits,
// which bounds the batch size (see the QUIC link).
const WT_MAX_MTU: BatchSize = BatchSize::MAX;
pub const WT_LOCATOR_PREFIX: &str = "wt";

const IS_RELIABLE: bool = true;

/// Endpoint configuration key: the SHA-256 (hex, `:` separators allowed) of the certificate a
/// client accepts from the server, instead of verifying it against root certificates. Several
/// hashes may be given, separated by `,`. This is what browsers do with `serverCertificateHashes`.
pub const WT_SERVER_CERTIFICATE_HASH: &str = "server_certificate_hash";

/// Browsers accept a certificate by its hash only when it is valid for at most 14 days.
pub const SELF_SIGNED_VALIDITY_DAYS: u32 = 13;
/// A listener with a generated certificate replaces it this often (in days). Established links
/// keep the certificate they were opened with.
pub const SELF_SIGNED_RENEW_DAYS: u32 = 6;

#[derive(Default, Clone, Copy, Debug)]
pub struct WtLocatorInspector;

#[async_trait]
impl LocatorInspector for WtLocatorInspector {
    fn protocol(&self) -> &str {
        WT_LOCATOR_PREFIX
    }

    async fn is_multicast(&self, _locator: &Locator) -> ZResult<bool> {
        Ok(false)
    }

    fn is_reliable(&self, locator: &Locator) -> ZResult<bool> {
        if let Some(reliability) = locator
            .metadata()
            .get(Metadata::RELIABILITY)
            .map(Reliability::from_str)
            .transpose()?
        {
            Ok(reliability == Reliability::Reliable)
        } else {
            Ok(IS_RELIABLE)
        }
    }
}

zconfigurable! {
    // Default MTU (WebTransport stream) in bytes.
    static ref WT_DEFAULT_MTU: BatchSize = WT_MAX_MTU;
    // Time in milliseconds a new connection has to complete the QUIC, TLS and HTTP/3 handshakes
    // and to open its stream. Pending handshakes never hold up other connections.
    static ref WT_ACCEPT_TIMEOUT_MS: u64 = 10_000;
    // Interval in milliseconds between QUIC keep-alive packets. They keep the connection open
    // while Zenoh is idle, independently of the peer's timers (a browser throttles the timers
    // of a hidden page).
    static ref WT_KEEP_ALIVE_MS: u64 = 4_000;
    // Time in milliseconds after which a silent connection is closed.
    static ref WT_IDLE_TIMEOUT_MS: u64 = 20_000;
}
