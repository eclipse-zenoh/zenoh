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
//! WebTransport links: with a configured certificate and a root CA, with a generated certificate
//! pinned by its hash, and a browser-like client (any request path, its own stream).
use std::time::Duration;

use wtransport::{tls::Sha256DigestFmt, ClientConfig, Endpoint};
use zenoh_link_commons::{tls::config::*, LinkAuthId, LinkManagerUnicastTrait, LinkUnicast};
use zenoh_link_wt::{LinkManagerUnicastWt, WT_SERVER_CERTIFICATE_HASH};
use zenoh_protocol::core::{EndPoint, Locator};

const TIMEOUT: Duration = Duration::from_secs(10);

// The target domain is localhost. Generated with https://github.com/jsha/minica
const KEY: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEAsfqAuhElN4HnyeqLovSd4Qe+nNv5AwCjSO+HFiF30x3vQ1Hi
qRA0UmyFlSqBnFH3TUHm4Jcad40QfrX8f11NKGZdpvKHsMYqYjZnYkRFGS2s4fQy
aDbV5M06s3UDX8ETPgY41Y8fCKTSVdi9iHkwcVrXMxUu4IBBx0C1r2GSo3gkIBnU
cELdFdaUOSbdCipJhbnkwixEr2h7PXxwba7SIZgZtRaQWak1VE9b716qe3iMuMha
Efo/UoFmeZCPu5spfwaOZsnCsxRPk2IjbzlsHTJ09lM9wmbEFHBMVAXejLTk++Sr
Xt8jASZhNen/2GzyLQNAquGn98lCMQ6SsE9vLQIDAQABAoIBAGQkKggHm6Q20L+4
2+bNsoOqguLplpvM4RMpyx11qWE9h6GeUmWD+5yg+SysJQ9aw0ZSHWEjRD4ePji9
lxvm2IIxzuIftp+NcM2gBN2ywhpfq9XbO/2NVR6PJ0dQQJzBG12bzKDFDdYkP0EU
WdiPL+WoEkvo0F57bAd77n6G7SZSgxYekBF+5S6rjbu5I1cEKW+r2vLehD4uFCVX
Q0Tu7TyIOE1KJ2anRb7ZXVUaguNj0/Er7EDT1+wN8KJKvQ1tYGIq/UUBtkP9nkOI
9XJd25k6m5AQPDddzd4W6/5+M7kjyVPi3CsQcpBPss6ueyecZOMaKqdWAHeEyaak
r67TofUCgYEA6GBa+YkRvp0Ept8cd5mh4gCRM8wUuhtzTQnhubCPivy/QqMWScdn
qD0OiARLAsqeoIfkAVgyqebVnxwTrKTvWe0JwpGylEVWQtpGz3oHgjST47yZxIiY
CSAaimi2CYnJZ+QB2oBkFVwNCuXdPEGX6LgnOGva19UKrm6ONsy6V9MCgYEAxBJu
fu4dGXZreARKEHa/7SQjI9ayAFuACFlON/EgSlICzQyG/pumv1FsMEiFrv6w7PRj
4AGqzyzGKXWVDRMrUNVeGPSKJSmlPGNqXfPaXRpVEeB7UQhAs5wyMrWDl8jEW7Ih
XcWhMLn1f/NOAKyrSDSEaEM+Nuu+xTifoAghvP8CgYEAlta9Fw+nihDIjT10cBo0
38w4dOP7bFcXQCGy+WMnujOYPzw34opiue1wOlB3FIfL8i5jjY/fyzPA5PhHuSCT
Ec9xL3B9+AsOFHU108XFi/pvKTwqoE1+SyYgtEmGKKjdKOfzYA9JaCgJe1J8inmV
jwXCx7gTJVjwBwxSmjXIm+sCgYBQF8NhQD1M0G3YCdCDZy7BXRippCL0OGxVfL2R
5oKtOVEBl9NxH/3+evE5y/Yn5Mw7Dx3ZPHUcygpslyZ6v9Da5T3Z7dKcmaVwxJ+H
n3wcugv0EIHvOPLNK8npovINR6rGVj6BAqD0uZHKYYYEioQxK5rGyGkaoDQ+dgHm
qku12wKBgQDem5FvNp5iW7mufkPZMqf3sEGtu612QeqejIPFM1z7VkUgetsgPBXD
tYsqC2FtWzY51VOEKNpnfH7zH5n+bjoI9nAEAW63TK9ZKkr2hRGsDhJdGzmLfQ7v
F6/CuIw9EsAq6qIB8O88FXQqald+BZOx6AzB8Oedsz/WtMmIEmr/+Q==
-----END RSA PRIVATE KEY-----";

const CERT: &str = "-----BEGIN CERTIFICATE-----
MIIDLjCCAhagAwIBAgIIeUtmIdFQznMwDQYJKoZIhvcNAQELBQAwIDEeMBwGA1UE
AxMVbWluaWNhIHJvb3QgY2EgMDc4ZGE3MCAXDTIzMDMwNjE2MDMxOFoYDzIxMjMw
MzA2MTYwMzE4WjAUMRIwEAYDVQQDEwlsb2NhbGhvc3QwggEiMA0GCSqGSIb3DQEB
AQUAA4IBDwAwggEKAoIBAQCx+oC6ESU3gefJ6oui9J3hB76c2/kDAKNI74cWIXfT
He9DUeKpEDRSbIWVKoGcUfdNQebglxp3jRB+tfx/XU0oZl2m8oewxipiNmdiREUZ
Lazh9DJoNtXkzTqzdQNfwRM+BjjVjx8IpNJV2L2IeTBxWtczFS7ggEHHQLWvYZKj
eCQgGdRwQt0V1pQ5Jt0KKkmFueTCLESvaHs9fHBtrtIhmBm1FpBZqTVUT1vvXqp7
eIy4yFoR+j9SgWZ5kI+7myl/Bo5mycKzFE+TYiNvOWwdMnT2Uz3CZsQUcExUBd6M
tOT75Kte3yMBJmE16f/YbPItA0Cq4af3yUIxDpKwT28tAgMBAAGjdjB0MA4GA1Ud
DwEB/wQEAwIFoDAdBgNVHSUEFjAUBggrBgEFBQcDAQYIKwYBBQUHAwIwDAYDVR0T
AQH/BAIwADAfBgNVHSMEGDAWgBTWfAmQ/BUIQm/9/llJJs2jUMWzGzAUBgNVHREE
DTALgglsb2NhbGhvc3QwDQYJKoZIhvcNAQELBQADggEBAG/POnBob0S7iYwsbtI2
3LTTbRnmseIErtJuJmI9yYzgVIm6sUSKhlIUfAIm4rfRuzE94KFeWR2w9RabxOJD
wjYLLKvQ6rFY5g2AV/J0TwDjYuq0absdaDPZ8MKJ+/lpGYK3Te+CTOfq5FJRFt1q
GOkXAxnNpGg0obeRWRKFiAMHbcw6a8LIMfRjCooo3+uSQGsbVzGxSB4CYo720KcC
9vB1K9XALwzoqCewP4aiQsMY1GWpAmzXJftY3w+lka0e9dBYcdEdOqxSoZb5OBBZ
p5e60QweRuJsb60aUaCG8HoICevXYK2fFqCQdlb5sIqQqXyN2K6HuKAFywsjsGyJ
abY=
-----END CERTIFICATE-----";

const CA: &str = "-----BEGIN CERTIFICATE-----
MIIDSzCCAjOgAwIBAgIIB42n1ZIkOakwDQYJKoZIhvcNAQELBQAwIDEeMBwGA1UE
AxMVbWluaWNhIHJvb3QgY2EgMDc4ZGE3MCAXDTIzMDMwNjE2MDMwN1oYDzIxMjMw
MzA2MTYwMzA3WjAgMR4wHAYDVQQDExVtaW5pY2Egcm9vdCBjYSAwNzhkYTcwggEi
MA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQDIuCq24O4P4Aep5vAVlrIQ7P8+
uWWgcHIFYa02TmhBUB/hjo0JANCQvAtpVNuQ8NyKPlqnnq1cttePbSYVeA0rrnOs
DcfySAiyGBEY9zMjFfHJtH1wtrPcJEU8XIEY3xUlrAJE2CEuV9dVYgfEEydnvgLc
8Ug0WXSiARjqbnMW3l8jh6bYCp/UpL/gSM4mxdKrgpfyPoweGhlOWXc3RTS7cqM9
T25acURGOSI6/g8GF0sNE4VZmUvHggSTmsbLeXMJzxDWO+xVehRmbQx3IkG7u++b
QdRwGIJcDNn7zHlDMHtQ0Z1DBV94fZNBwCULhCBB5g20XTGw//S7Fj2FPwyhAgMB
AAGjgYYwgYMwDgYDVR0PAQH/BAQDAgKEMB0GA1UdJQQWMBQGCCsGAQUFBwMBBggr
BgEFBQcDAjASBgNVHRMBAf8ECDAGAQH/AgEAMB0GA1UdDgQWBBTWfAmQ/BUIQm/9
/llJJs2jUMWzGzAfBgNVHSMEGDAWgBTWfAmQ/BUIQm/9/llJJs2jUMWzGzANBgkq
hkiG9w0BAQsFAAOCAQEAvtcZFAELKiTuOiAeYts6zeKxc+nnHCzayDeD/BDCbxGJ
e1n+xdHjLtWGd+/Anc+fvftSYBPTFQqCi84lPiUIln5z/rUxE+ke81hNPIfw2obc
yIg87xCabQpVyEh8s+MV+7YPQ1+fH4FuSi2Fck1FejxkVqN2uOZPvOYUmSTsaVr1
8SfRnwJNZ9UMRPM2bD4Jkvj0VcL42JM3QkOClOzYW4j/vll2cSs4kx7er27cIoo1
Ck0v2xSPAiVjg6w65rUQeW6uB5m0T2wyj+wm0At8vzhZPlgS1fKhcmT2dzOq3+oN
R+IdLiXcyIkg0m9N8I17p0ljCSkbrgGMD3bbePRTfg==
-----END CERTIFICATE-----";

fn endpoint(locator: &str, config: &[(&str, &str)]) -> EndPoint {
    let mut endpoint: EndPoint = locator.parse().unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(config.iter().copied())
        .unwrap();
    endpoint
}

/// The listener's address as `host:port`, with the host the test connects to.
fn address(locator: &Locator, host: &str) -> String {
    let port = locator
        .address()
        .as_str()
        .rsplit_once(':')
        .unwrap()
        .1
        .to_string();
    format!("{host}:{port}")
}

async fn accepted(links: &flume::Receiver<LinkUnicast>) -> LinkUnicast {
    tokio::time::timeout(TIMEOUT, links.recv_async())
        .await
        .expect("the listener accepted no link")
        .unwrap()
}

/// Bytes written on one side of a link arrive on the other, both ways.
async fn exchange(a: &LinkUnicast, b: &LinkUnicast) {
    let sent: Vec<u8> = (0..100_000u32).map(|i| i as u8).collect();
    let mut got = vec![0u8; sent.len()];
    let (w, r) = tokio::join!(a.write_all(&sent, None), b.read_exact(&mut got, None));
    w.unwrap();
    r.unwrap();
    assert_eq!(got, sent);
    let (w, r) = tokio::join!(
        b.write_all(b"pong", None),
        a.read_exact(&mut got[..4], None)
    );
    w.unwrap();
    r.unwrap();
    assert_eq!(&got[..4], b"pong");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wt_with_configured_certificate() {
    zenoh_util::init_log_from_env_or("error");
    let (tx, links) = flume::unbounded();
    let server = LinkManagerUnicastWt::new(tx);
    let locator = server
        .new_listener(endpoint(
            "wt/localhost:0",
            &[
                (TLS_LISTEN_CERTIFICATE_RAW, CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, KEY),
            ],
        ))
        .await
        .unwrap();

    let (tx, _) = flume::unbounded();
    let client = LinkManagerUnicastWt::new(tx);
    let link = client
        .new_link(endpoint(
            &format!("wt/{}", address(&locator, "localhost")),
            &[
                (TLS_ROOT_CA_CERTIFICATE_RAW, CA),
                (TLS_USE_PUBLIC_PKI, "false"),
            ],
        ))
        .await
        .unwrap();
    assert!(link.is_streamed() && link.is_reliable());
    assert!(matches!(link.get_auth_id(), LinkAuthId::Wt(Some(cn)) if cn == "localhost"));
    // The server sees the link once the client's first bytes open the stream on its side.
    let (w, accepted) = tokio::join!(link.write_all(b"x", None), accepted(&links));
    w.unwrap();
    let mut first = [0u8];
    accepted.read_exact(&mut first, None).await.unwrap();
    assert_eq!(&first, b"x");
    exchange(&link, &accepted).await;

    link.close().await.unwrap();
    let mut buf = [0u8; 1];
    assert!(
        accepted.read(&mut buf, None).await.is_err(),
        "closing ends the peer's link"
    );
    server.del_listener(&locator.into()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wt_with_generated_certificate_pinned_by_hash() {
    zenoh_util::init_log_from_env_or("error");
    let (tx, links) = flume::unbounded();
    let server = LinkManagerUnicastWt::new(tx);
    let locator = server
        .new_listener(endpoint("wt/127.0.0.1:0", &[]))
        .await
        .unwrap();
    let address = address(&locator, "127.0.0.1");

    // A browser-like client: it trusts the certificate by its hash (here, the one it is shown),
    // asks for some path, and opens its own stream.
    let browser = Endpoint::client(
        ClientConfig::builder()
            .with_bind_default()
            .with_no_cert_validation()
            .build(),
    )
    .unwrap();
    let session = browser
        .connect(format!("https://{address}/zenoh"))
        .await
        .unwrap();
    let certificate = session.peer_identity().unwrap().as_slice()[0].clone();
    let hash = certificate.hash().fmt(Sha256DigestFmt::DottedHex);
    let (mut send, mut recv) = session.open_bi().await.unwrap().await.unwrap();
    send.write_all(b"browser").await.unwrap();
    let link = accepted(&links).await;
    let mut got = [0u8; 7];
    link.read_exact(&mut got, None).await.unwrap();
    assert_eq!(&got, b"browser");
    link.write_all(b"router", None).await.unwrap();
    let mut got = [0u8; 6];
    recv.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"router");

    // A Zenoh client pins the same hash.
    let (tx, _) = flume::unbounded();
    let client = LinkManagerUnicastWt::new(tx);
    let pinned = client
        .new_link(endpoint(
            &format!("wt/{address}"),
            &[(WT_SERVER_CERTIFICATE_HASH, &hash)],
        ))
        .await
        .unwrap();
    pinned.write_all(b"x", None).await.unwrap();
    let accepted = accepted(&links).await;
    let mut first = [0u8];
    accepted.read_exact(&mut first, None).await.unwrap();
    exchange(&pinned, &accepted).await;

    // Any other hash is refused.
    let wrong = "00".repeat(32);
    assert!(client
        .new_link(endpoint(
            &format!("wt/{address}"),
            &[(WT_SERVER_CERTIFICATE_HASH, &wrong)],
        ))
        .await
        .is_err());

    // Without a pinned hash or a root CA that signed it, the generated certificate is not trusted.
    assert!(client
        .new_link(endpoint(&format!("wt/{address}"), &[]))
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wt_silent_connection_does_not_block_others() {
    zenoh_util::init_log_from_env_or("error");
    let (tx, links) = flume::unbounded();
    let server = LinkManagerUnicastWt::new(tx);
    let locator = server
        .new_listener(endpoint(
            "wt/localhost:0",
            &[
                (TLS_LISTEN_CERTIFICATE_RAW, CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, KEY),
            ],
        ))
        .await
        .unwrap();
    let address = address(&locator, "localhost");

    // A session that never opens a stream.
    let silent = Endpoint::client(
        ClientConfig::builder()
            .with_bind_default()
            .with_no_cert_validation()
            .build(),
    )
    .unwrap();
    let _session = silent.connect(format!("https://{address}/")).await.unwrap();

    let (tx, _) = flume::unbounded();
    let client = LinkManagerUnicastWt::new(tx);
    let link = client
        .new_link(endpoint(
            &format!("wt/{address}"),
            &[
                (TLS_ROOT_CA_CERTIFICATE_RAW, CA),
                (TLS_USE_PUBLIC_PKI, "false"),
            ],
        ))
        .await
        .unwrap();
    link.write_all(b"x", None).await.unwrap();
    accepted(&links).await;
}
