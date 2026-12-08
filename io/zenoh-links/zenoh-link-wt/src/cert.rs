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

//! Self-signed certificates for listeners without a configured one, in the form browsers accept
//! through `serverCertificateHashes`: ECDSA P-256, valid for at most 14 days.
use time::{Duration, OffsetDateTime};
use wtransport::{
    tls::{rustls::ServerConfig, Sha256DigestFmt},
    Identity,
};
use zenoh_result::{zerror, ZResult};

use crate::SELF_SIGNED_VALIDITY_DAYS;

/// A generated certificate: the TLS configuration that presents it, and its SHA-256.
pub struct SelfSignedCertificate {
    pub tls_config: ServerConfig,
    /// SHA-256 of the DER certificate, lowercase hex.
    pub sha256: String,
    pub not_after: OffsetDateTime,
}

impl SelfSignedCertificate {
    /// A certificate for `names`, valid from one hour ago (so that a peer whose clock is slightly
    /// behind still accepts it) for [`SELF_SIGNED_VALIDITY_DAYS`] days.
    pub fn generate<I, S>(names: I) -> ZResult<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let not_before = OffsetDateTime::now_utc() - Duration::hours(1);
        let not_after = not_before + Duration::days(SELF_SIGNED_VALIDITY_DAYS as i64);
        let identity = Identity::self_signed_builder()
            .subject_alt_names(names)
            .not_before(not_before)
            .not_after(not_after)
            .build()
            .map_err(|e| zerror!("Cannot generate a WebTransport certificate: {e}"))?;
        let sha256 = identity
            .certificate_chain()
            .as_slice()
            .first()
            .map(|c| c.hash().fmt(Sha256DigestFmt::DottedHex).replace(':', ""))
            .ok_or_else(|| zerror!("Generated WebTransport certificate is empty"))?;
        // TLS 1.3 only, with the HTTP/3 ALPN.
        let tls_config = wtransport::tls::server::build_default_tls_config(identity);
        Ok(Self {
            tls_config,
            sha256,
            not_after,
        })
    }
}

/// Parses the hashes of the [`crate::WT_SERVER_CERTIFICATE_HASH`] option: SHA-256 digests in hex,
/// `:` separators allowed, several separated by `,`.
pub(crate) fn parse_certificate_hashes(value: &str) -> ZResult<Vec<[u8; 32]>> {
    value
        .split(',')
        .map(|h| h.trim().replace(':', ""))
        .filter(|h| !h.is_empty())
        .map(|h| {
            let mut digest = [0u8; 32];
            hex::decode_to_slice(&h, &mut digest)
                .map_err(|e| zerror!("Invalid WebTransport certificate hash '{h}': {e}"))?;
            Ok(digest)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_certificate_fits_browser_rules() {
        let cert = SelfSignedCertificate::generate(["localhost"]).unwrap();
        assert_eq!(cert.sha256.len(), 64);
        assert!(cert.not_after - OffsetDateTime::now_utc() < Duration::days(14));
        assert_eq!(cert.tls_config.alpn_protocols, vec![b"h3".to_vec()]);
    }

    #[test]
    fn certificate_hashes_parse() {
        let h = "ab".repeat(32);
        let dotted = (0..32).map(|_| "cd").collect::<Vec<_>>().join(":");
        let parsed = parse_certificate_hashes(&format!("{h}, {dotted}")).unwrap();
        assert_eq!(parsed, vec![[0xab; 32], [0xcd; 32]]);
        assert!(parse_certificate_hashes("abc").is_err());
    }
}
