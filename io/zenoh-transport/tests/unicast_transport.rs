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
    collections::HashSet,
    convert::TryFrom,
    fmt::Write as _,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use zenoh_core::ztimeout;
use zenoh_link::Link;
use zenoh_protocol::{
    core::{Channel, CongestionControl, EndPoint, Priority, Reliability, WhatAmI, ZenohIdProto},
    network::{push::ext::QoSType, NetworkMessage, NetworkMessageMut, Push},
};
use zenoh_result::ZResult;
use zenoh_test::{get_free_tcp_port, get_free_udp_port};
use zenoh_transport::{
    multicast::TransportMulticast,
    unicast::{test_helpers::make_transport_manager_builder, TransportUnicast},
    TransportEventHandler, TransportManager, TransportMulticastEventHandler, TransportPeer,
    TransportPeerEventHandler,
};

// These keys and certificates below are purposely generated to run TLS and mTLS tests.
//
// With 2 way authentication (mTLS), using TLS 1.3, we need two pairs of keys and certificates: one
// for the "server" and another one for the "client".
//
// The keys and certificates below were auto-generated using https://github.com/jsha/minica and
// target the localhost domain, so it has no real mapping to any existing domain.
//
// The keys and certificates generated map as follows to the constants below:
//
//   certificates
//   ├── client
//   │   ├── localhost
//   │   │   ├── cert.pem <------- CLIENT_CERT
//   │   │   └── key.pem <-------- CLIENT_KEY
//   │   ├── minica-key.pem
//   │   └── minica.pem <--------- CLIENT_CA
//   └── server
//       ├── localhost
//       │   ├── cert.pem <------- SERVER_CERT
//       │   └── key.pem <-------- SERVER_KEY
//       ├── minica-key.pem
//       └── minica.pem <--------- SERVER_CA
//
// The way it works is that the client's certificate authority will validate in front of the server
// the key and certificate brought in by the client. Similarly the server's certificate authority
// will validate the key and certificate brought in by the server in front of the client.
//
#[cfg(all(
    any(
        feature = "transport_tls",
        feature = "transport_quic",
        feature = "transport_quic_datagram"
    ),
    target_family = "unix"
))]
const CLIENT_KEY: &str = "-----BEGIN RSA PRIVATE KEY-----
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

#[cfg(all(
    any(
        feature = "transport_tls",
        feature = "transport_quic",
        feature = "transport_quic_datagram"
    ),
    target_family = "unix"
))]
const CLIENT_CERT: &str = "-----BEGIN CERTIFICATE-----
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

#[cfg(all(
    any(
        feature = "transport_tls",
        feature = "transport_quic",
        feature = "transport_quic_datagram"
    ),
    target_family = "unix"
))]
const CLIENT_CA: &str = "-----BEGIN CERTIFICATE-----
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

#[cfg(any(
    feature = "transport_tls",
    feature = "transport_quic",
    feature = "transport_quic_datagram"
))]
const SERVER_KEY: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEAmDCySqKHPmEZShDH3ldPaV/Zsh9+HlHFLk9H10vJZj5WfzVu
5puZQ8GvBFIOtVrl0L9qLkA6bZiHHXm/8OEVvd135ZMp4NV23fdTsEASXfvGVQY8
y+4UkZN0Dw6sfwlQVPyNRplys2+nFs6tX05Dp9VizV39tSOqe/jd6hyzxSUHqFat
RwQRXAI04CZ6ckDb0Riw7i0yvjrFhBom9lPKq4IkXZGgS5MRl0pRgAZTqHEMlv8z
oX+KcG9mfyQIHtpkVuSHHsQjwVop7fMnT7KCQ3bPI+fgMmAg+h1IR19Dm0JM+9zl
u39j0IbkytrsystGM+pTRbdp7s2lgtOMCFt0+wIDAQABAoIBADNTSO2uvlmlOXgn
DKDJZTiuYKaXxFrJTOx/REUxg+x9XYJtLMeM9jVJnpKgceFrlFHAHDkY5BuN8xNX
ugmsfz6W8BZ2eQsgMoRNIuYv1YHopUyLW/mSg1FNHzjsw/Pb2kGvIp4Kpgopv3oL
naCkrmBtsHJ+Hk/2hUpl9cE8iMwVWcVevLzyHi98jNy1IDdIPhRtl0dhMiqC5MRr
4gLJ5gNkLYX7xf3tw5Hmfk/bVNProqZXDIQVI7rFvItX586nvQ3LNQkmW/D2ShZf
3FEqMu6EdA2Ycc4UZgAlQNGV0VBrWWVXizOQ+9gjLnBk3kJjqfigCU6NG94bTJ+H
0YIhsGECgYEAwdSSyuMSOXgzZQ7Vv+GsNn/7ivi/H8eb/lDzksqS/JroA2ciAmHG
2OF30eUJKRg+STqBTpOfXgS4QUa8QLSwBSnwcw6579x9bYGUhqD2Ypaw9uCnOukA
CwwggZ9cDmF0tb5rYjqkW3bFPqkCnTGb0ylMFaYRhRDU20iG5t8PQckCgYEAyQEM
KK18FLQUKivGrQgP5Ib6IC3myzlHGxDzfobXGpaQntFnHY7Cxp/6BBtmASzt9Jxu
etnrevmzrbKqsLTJSg3ivbiq0YTLAJ1FsZrCp71dx49YR/5o9QFiq0nQoKnwUVeb
/hrDjMAokNkjFL5vouXO711GSS6YyM4WzAKZAqMCgYEAhqGxaG06jmJ4SFx6ibIl
nSFeRhQrJNbP+mCeHrrIR98NArgS/laN+Lz7LfaJW1r0gIa7pCmTi4l5thV80vDu
RlfwJOr4qaucD4Du+mg5WxdSSdiXL6sBlarRtVdMaMy2dTqTegJDgShJLxHTt/3q
P0yzBWJ5TtT3FG0XDqum/EkCgYAYNHwWWe3bQGQ9P9BI/fOL/YUZYu2sA1XAuKXZ
0rsMhJ0dwvG76XkjGhitbe82rQZqsnvLZ3qn8HHmtOFBLkQfGtT3K8nGOUuI42eF
H7HZKUCly2lCIizZdDVBkz4AWvaJlRc/3lE2Hd3Es6E52kTvROVKhdz06xuS8t5j
6twqKQKBgQC01AeiWL6Rzo+yZNzVgbpeeDogaZz5dtmURDgCYH8yFX5eoCKLHfnI
2nDIoqpaHY0LuX+dinuH+jP4tlyndbc2muXnHd9r0atytxA69ay3sSA5WFtfi4ef
ESElGO6qXEA821RpQp+2+uhL90+iC294cPqlS5LDmvTMypVDHzrxPQ==
-----END RSA PRIVATE KEY-----";

#[cfg(any(
    feature = "transport_tls",
    feature = "transport_quic",
    feature = "transport_quic_datagram"
))]
const SERVER_CERT: &str = "-----BEGIN CERTIFICATE-----
MIIDLjCCAhagAwIBAgIIW1mAtJWJAJYwDQYJKoZIhvcNAQELBQAwIDEeMBwGA1UE
AxMVbWluaWNhIHJvb3QgY2EgNGRjYzJmMCAXDTIzMDMwNjE2NDEwNloYDzIxMjMw
MzA2MTY0MTA2WjAUMRIwEAYDVQQDEwlsb2NhbGhvc3QwggEiMA0GCSqGSIb3DQEB
AQUAA4IBDwAwggEKAoIBAQCYMLJKooc+YRlKEMfeV09pX9myH34eUcUuT0fXS8lm
PlZ/NW7mm5lDwa8EUg61WuXQv2ouQDptmIcdeb/w4RW93Xflkyng1Xbd91OwQBJd
+8ZVBjzL7hSRk3QPDqx/CVBU/I1GmXKzb6cWzq1fTkOn1WLNXf21I6p7+N3qHLPF
JQeoVq1HBBFcAjTgJnpyQNvRGLDuLTK+OsWEGib2U8qrgiRdkaBLkxGXSlGABlOo
cQyW/zOhf4pwb2Z/JAge2mRW5IcexCPBWint8ydPsoJDds8j5+AyYCD6HUhHX0Ob
Qkz73OW7f2PQhuTK2uzKy0Yz6lNFt2nuzaWC04wIW3T7AgMBAAGjdjB0MA4GA1Ud
DwEB/wQEAwIFoDAdBgNVHSUEFjAUBggrBgEFBQcDAQYIKwYBBQUHAwIwDAYDVR0T
AQH/BAIwADAfBgNVHSMEGDAWgBTX46+p+Po1npE6QLQ7mMI+83s6qDAUBgNVHREE
DTALgglsb2NhbGhvc3QwDQYJKoZIhvcNAQELBQADggEBAAxrmQPG54ybKgMVliN8
Mg5povSdPIVVnlU/HOVG9yxzAOav/xQP003M4wqpatWxI8tR1PcLuZf0EPmcdJgb
tVl9nZMVZtveQnYMlU8PpkEVu56VM4Zr3rH9liPRlr0JEAXODdKw76kWKzmdqWZ/
rzhup3Ek7iEX6T5j/cPUvTWtMD4VEK2I7fgoKSHIX8MIVzqM7cuboGWPtS3eRNXl
MgvahA4TwLEXPEe+V1WAq6nSb4g2qSXWIDpIsy/O1WGS/zzRnKvXu9/9NkXWqZMl
C1LSpiiQUaRSglOvYf/Zx6r+4BOS4OaaArwHkecZQqBSCcBLEAyb/FaaXdBowI0U
PQ4=
-----END CERTIFICATE-----";

#[cfg(any(
    feature = "transport_tls",
    feature = "transport_quic",
    feature = "transport_quic_datagram"
))]
const SERVER_CA: &str = "-----BEGIN CERTIFICATE-----
MIIDSzCCAjOgAwIBAgIITcwv1N10nqEwDQYJKoZIhvcNAQELBQAwIDEeMBwGA1UE
AxMVbWluaWNhIHJvb3QgY2EgNGRjYzJmMCAXDTIzMDMwNjE2NDEwNloYDzIxMjMw
MzA2MTY0MTA2WjAgMR4wHAYDVQQDExVtaW5pY2Egcm9vdCBjYSA0ZGNjMmYwggEi
MA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQC2WUgN7NMlXIknew1cXiTWGmS0
1T1EjcNNDAq7DqZ7/ZVXrjD47yxTt5EOiOXK/cINKNw4Zq/MKQvq9qu+Oax4lwiV
Ha0i8ShGLSuYI1HBlXu4MmvdG+3/SjwYoGsGaShr0y/QGzD3cD+DQZg/RaaIPHlO
MdmiUXxkMcy4qa0hFJ1imlJdq/6Tlx46X+0vRCh8nkekvOZR+t7Z5U4jn4XE54Kl
0PiwcyX8vfDZ3epa/FSHZvVQieM/g5Yh9OjIKCkdWRg7tD0IEGsaW11tEPJ5SiQr
mDqdRneMzZKqY0xC+QqXSvIlzpOjiu8PYQx7xugaUFE/npKRQdvh8ojHJMdNAgMB
AAGjgYYwgYMwDgYDVR0PAQH/BAQDAgKEMB0GA1UdJQQWMBQGCCsGAQUFBwMBBggr
BgEFBQcDAjASBgNVHRMBAf8ECDAGAQH/AgEAMB0GA1UdDgQWBBTX46+p+Po1npE6
QLQ7mMI+83s6qDAfBgNVHSMEGDAWgBTX46+p+Po1npE6QLQ7mMI+83s6qDANBgkq
hkiG9w0BAQsFAAOCAQEAaN0IvEC677PL/JXzMrXcyBV88IvimlYN0zCt48GYlhmx
vL1YUDFLJEB7J+dyERGE5N6BKKDGblC4WiTFgDMLcHFsMGRc0v7zKPF1PSBwRYJi
ubAmkwdunGG5pDPUYtTEDPXMlgClZ0YyqSFJMOqA4IzQg6exVjXtUxPqzxNhyC7S
vlgUwPbX46uNi581a9+Ls2V3fg0ZnhkTSctYZHGZNeh0Nsf7Am8xdUDYG/bZcVef
jbQ9gpChosdjF0Bgblo7HSUct/2Va+YlYwW+WFjJX8k4oN6ZU5W5xhdfO8Czmgwk
US5kJ/+1M0uR8zUhZHL61FbsdPxEj+fYKrHv4woo+A==
-----END CERTIFICATE-----";

const TIMEOUT: Duration = Duration::from_secs(60);
const SLEEP: Duration = Duration::from_secs(1);
const SLEEP_COUNT: Duration = Duration::from_millis(10);

const MSG_COUNT: usize = 1_000;
const MSG_SIZE_ALL: [usize; 3] = [1_024, 131_072, 100 * 1024 * 1024];
// One datagram per send without UDP segmentation offload: 100 MiB messages exceed the CI time budget.
#[cfg(any(feature = "transport_udp", feature = "transport_quic"))]
const MSG_SIZE_NO_SEGMENTATION_OFFLOAD: [usize; 2] = [1_024, 131_072];
// Windows of tens of KiB turn a 100 MiB message into thousands of waits for credit.
#[cfg(any(feature = "transport_udp", feature = "transport_quic"))]
const MSG_SIZE_SMALL_WINDOWS: [usize; 2] = [1_024, 131_072];
#[cfg(any(
    feature = "transport_tcp",
    feature = "transport_udp",
    feature = "transport_quic_datagram",
    feature = "transport_unixsock-stream",
    feature = "transport_ws",
))]
const MSG_SIZE_NOFRAG: [usize; 1] = [1_024];
#[cfg(any(
    feature = "transport_tcp",
    feature = "transport_udp",
    feature = "transport_unixsock-stream",
    feature = "transport_ws",
))]
const MSG_SIZE_LOWLATENCY: [usize; 1] = MSG_SIZE_NOFRAG;

// Transport Handler for the router
struct SHRouter {
    count: Arc<AtomicUsize>,
}

impl Default for SHRouter {
    fn default() -> Self {
        Self {
            count: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl SHRouter {
    fn get_count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

impl TransportEventHandler for SHRouter {
    fn new_unicast(
        &self,
        _peer: TransportPeer,
        _transport: TransportUnicast,
    ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        let arc = Arc::new(SCRouter::new(self.count.clone()));
        Ok(arc)
    }

    fn new_multicast(
        &self,
        _transport: TransportMulticast,
    ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
        panic!();
    }
}

// Transport Callback for the router
#[derive(Debug)]
pub struct SCRouter {
    count: Arc<AtomicUsize>,
}

impl SCRouter {
    pub fn new(count: Arc<AtomicUsize>) -> Self {
        Self { count }
    }
}

impl TransportPeerEventHandler for SCRouter {
    fn handle_message(&self, _message: NetworkMessageMut) -> ZResult<()> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn new_link(&self, _link: Link) {}
    fn del_link(&self, _link: Link) {}
    fn closed(&self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// Transport Handler for the client
#[derive(Default)]
struct SHClient;

impl TransportEventHandler for SHClient {
    fn new_unicast(
        &self,
        _peer: TransportPeer,
        _transport: TransportUnicast,
    ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        Ok(Arc::new(SCClient))
    }

    fn new_multicast(
        &self,
        _transport: TransportMulticast,
    ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
        panic!();
    }
}

// Transport Callback for the client
#[derive(Default, Debug)]
pub struct SCClient;

impl TransportPeerEventHandler for SCClient {
    fn handle_message(&self, _message: NetworkMessageMut) -> ZResult<()> {
        Ok(())
    }

    fn new_link(&self, _link: Link) {}
    fn del_link(&self, _link: Link) {}
    fn closed(&self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

async fn open_transport_unicast(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    lowlatency_transport: bool,
    #[cfg(feature = "transport_multilink")] max_router_links: usize,
    #[cfg(feature = "transport_multilink")] max_client_links: usize,
) -> (
    TransportManager,
    Arc<SHRouter>,
    TransportManager,
    TransportUnicast,
) {
    // Define client and router IDs
    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let router_id = ZenohIdProto::try_from([2]).unwrap();

    // Create the router transport manager
    let router_handler = Arc::new(SHRouter::default());
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        max_router_links,
        lowlatency_transport,
    );
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(router_handler.clone())
        .unwrap();

    // Create the listener on the router
    for e in server_endpoints.iter() {
        println!("Add endpoint: {e}");
        let _ = ztimeout!(router_manager.add_listener(e.clone())).unwrap();
    }

    // Create the client transport manager
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        max_client_links,
        lowlatency_transport,
    );
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();

    // Create an empty transport with the client
    // Open transport -> This should be accepted
    for e in client_endpoints.iter() {
        println!("Opening transport with {e}");
        let _ = ztimeout!(client_manager.open_transport_unicast(e.clone())).unwrap();
    }

    let client_transport = ztimeout!(client_manager.get_transport_unicast(&router_id)).unwrap();

    // Return the handlers
    (
        router_manager,
        router_handler,
        client_manager,
        client_transport,
    )
}

async fn close_transport(
    router_manager: TransportManager,
    client_manager: TransportManager,
    client_transport: TransportUnicast,
    endpoints: &[EndPoint],
) {
    // Close the client transport
    let mut ee = String::new();
    for e in endpoints.iter() {
        let _ = write!(ee, "{e} ");
    }
    println!("Closing transport with {ee}");
    ztimeout!(client_transport.close()).unwrap();

    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });

    // Stop the locators on the manager
    for e in endpoints.iter() {
        println!("Del locator: {e}");
        ztimeout!(router_manager.del_listener(e)).unwrap();
    }

    ztimeout!(async {
        while !router_manager.get_listeners().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });

    // Wait a little bit
    tokio::time::sleep(SLEEP).await;

    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());

    // Wait a little bit
    tokio::time::sleep(SLEEP).await;
}

async fn test_transport(
    router_handler: Arc<SHRouter>,
    client_transport: TransportUnicast,
    channel: Channel,
    msg_size: usize,
) {
    let msg_count = if msg_size > 1024 * 1024 {
        10
    } else {
        MSG_COUNT
    };

    println!("Sending {msg_count} messages... {channel:?} {msg_size}");
    let cctrl = match channel.reliability {
        Reliability::Reliable => CongestionControl::Block,
        Reliability::BestEffort => CongestionControl::Drop,
    };

    // Create the message to send
    let mut message = NetworkMessage::from(Push {
        wire_expr: "test".into(),
        ext_qos: QoSType::new(channel.priority, cctrl, false),
        ..Push::from(vec![0u8; msg_size])
    });
    message.reliability = channel.reliability;

    for _ in 0..msg_count {
        let _ = client_transport.schedule(message.clone().as_mut());
    }

    ztimeout!(async {
        match channel.reliability {
            Reliability::Reliable => {
                while router_handler.get_count() != msg_count {
                    tokio::time::sleep(SLEEP_COUNT).await;
                }
            }
            Reliability::BestEffort => {
                if msg_size > 1024 * 1024 {
                    tokio::time::sleep(SLEEP_COUNT).await;
                } else {
                    while router_handler.get_count() == 0 {
                        // A droppable burst may enqueue nothing; retry until receipt.
                        client_transport.schedule(message.clone().as_mut()).unwrap();
                        tokio::time::sleep(SLEEP_COUNT).await;
                    }
                }
            }
        };
    });

    // Wait a little bit
    tokio::time::sleep(SLEEP).await;
}

#[tokio::test]
async fn transport_test_retries_dropped_burst() {
    let router_handler = Arc::new(SHRouter::default());
    let received = router_handler.count.clone();
    let attempts = AtomicUsize::new(0);
    let (transport, _inner) = zenoh_transport::unicast::test_helpers::mock_transport_unicast(
        ZenohIdProto::try_from([2]).unwrap(),
        WhatAmI::Router,
        Arc::new(move |_| {
            if attempts.fetch_add(1, Ordering::SeqCst) >= MSG_COUNT {
                received.fetch_add(1, Ordering::SeqCst);
            }
        }),
    );

    tokio::time::timeout(
        Duration::from_secs(3),
        test_transport(
            router_handler.clone(),
            transport,
            Channel {
                priority: Priority::DEFAULT,
                reliability: Reliability::BestEffort,
            },
            131_072,
        ),
    )
    .await
    .expect("delivery should resume after an entirely dropped burst");
    assert_eq!(router_handler.get_count(), 1);
}

async fn run_single(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    channel: Channel,
    msg_size: usize,
    lowlatency_transport: bool,
) {
    println!(
        "\n>>> Running test for:  {client_endpoints:?}, {server_endpoints:?}, {channel:?}, {msg_size}"
    );

    #[allow(unused_variables)] // Used when stats feature is enabled
    let (router_manager, router_handler, client_manager, client_transport) =
        open_transport_unicast(
            client_endpoints,
            server_endpoints,
            lowlatency_transport,
            #[cfg(feature = "transport_multilink")]
            server_endpoints.len(),
            #[cfg(feature = "transport_multilink")]
            client_endpoints.len(),
        )
        .await;

    test_transport(
        router_handler.clone(),
        client_transport.clone(),
        channel,
        msg_size,
    )
    .await;

    close_transport(
        router_manager,
        client_manager,
        client_transport,
        client_endpoints,
    )
    .await;
}

async fn run_internal(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    channel: &[Channel],
    msg_size: &[usize],
    lowlatency_transport: bool,
) {
    for ch in channel.iter() {
        for ms in msg_size.iter() {
            run_single(
                client_endpoints,
                server_endpoints,
                *ch,
                *ms,
                lowlatency_transport,
            )
            .await;
        }
    }
}

async fn run_with_universal_transport(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    channel: &[Channel],
    msg_size: &[usize],
) {
    run_internal(client_endpoints, server_endpoints, channel, msg_size, false).await;
}

async fn run_with_lowlatency_transport(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    channel: &[Channel],
    msg_size: &[usize],
) {
    if client_endpoints.len() > 1 || server_endpoints.len() > 1 {
        println!("LowLatency transport doesn't support more than one link, so this test would produce MAX_LINKS error!");
        panic!();
    }
    run_internal(client_endpoints, server_endpoints, channel, msg_size, true).await;
}

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tcp_only() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locators
    let endpoints: Vec<EndPoint> = vec![
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("tcp/[::1]:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tcp_only_with_lowlatency_transport() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locators
    let endpoints: Vec<EndPoint> = vec![format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap()];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    run_with_lowlatency_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_LOWLATENCY).await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_only() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        format!("udp/127.0.0.1:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("udp/[::1]:{}", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_reliable() {
    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let endpoint: EndPoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_reliable_without_segmentation_offload() {
    use zenoh_link_commons::quic::QUIC_SEGMENTATION_OFFLOAD;

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter([(QUIC_SEGMENTATION_OFFLOAD, "false")].iter().copied())
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(
        &endpoints,
        &endpoints,
        &channel,
        &MSG_SIZE_NO_SEGMENTATION_OFFLOAD,
    )
    .await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_reliable_with_small_windows() {
    use zenoh_link_commons::quic::{
        QUIC_RECEIVE_WINDOW, QUIC_SEND_WINDOW, QUIC_STREAM_RECEIVE_WINDOW,
    };

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (QUIC_SEND_WINDOW, "65536"),
                (QUIC_STREAM_RECEIVE_WINDOW, "32768"),
                (QUIC_RECEIVE_WINDOW, "131072"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_SMALL_WINDOWS).await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_only_with_lowlatency_transport() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let endpoints: Vec<EndPoint> = vec![format!("udp/127.0.0.1:{}", get_free_udp_port())
        .parse()
        .unwrap()];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_lowlatency_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

#[cfg(all(feature = "transport_unixsock-stream", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_unix_only() {
    zenoh_util::init_log_from_env_or("error");

    let f1 = "zenoh-test-unix-socket-5.sock";
    let _ = std::fs::remove_file(f1);
    // Define the locator
    let endpoints: Vec<EndPoint> = vec![format!("unixsock-stream/{f1}").parse().unwrap()];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
    let _ = std::fs::remove_file(f1);
    let _ = std::fs::remove_file(format!("{f1}.lock"));
}

#[cfg(all(feature = "transport_unixsock-stream", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_unix_only_with_lowlatency_transport() {
    zenoh_util::init_log_from_env_or("error");

    let f1 = "zenoh-test-unix-socket-5-lowlatency.sock";
    let _ = std::fs::remove_file(f1);
    // Define the locator
    let endpoints: Vec<EndPoint> = vec![format!("unixsock-stream/{f1}").parse().unwrap()];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_lowlatency_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_LOWLATENCY).await;
    let _ = std::fs::remove_file(f1);
    let _ = std::fs::remove_file(format!("{f1}.lock"));
}

#[cfg(feature = "transport_ws")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_ws_only() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locators
    let endpoints: Vec<EndPoint> = vec![
        format!("ws/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("ws/[::1]:{}", get_free_tcp_port()).parse().unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_ws")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_ws_only_with_lowlatency_transport() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locators
    let endpoints: Vec<EndPoint> = vec![format!("ws/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap()];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_lowlatency_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_LOWLATENCY).await;
}

#[cfg(feature = "transport_unixpipe")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_unixpipe_only() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        "unixpipe/transport_unicast_unixpipe_only".parse().unwrap(),
        "unixpipe/transport_unicast_unixpipe_only2".parse().unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_unixpipe")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_unixpipe_only_with_lowlatency_transport() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        "unixpipe/transport_unicast_unixpipe_only_with_lowlatency_transport"
            .parse()
            .unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    run_with_lowlatency_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_LOWLATENCY).await;
}

#[cfg(all(feature = "transport_tcp", feature = "transport_udp"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tcp_udp() {
    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("udp/127.0.0.1:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("tcp/[::1]:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("udp/[::1]:{}", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

#[cfg(all(
    feature = "transport_tcp",
    feature = "transport_unixsock-stream",
    target_family = "unix"
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tcp_unix() {
    zenoh_util::init_log_from_env_or("error");

    let f1 = "zenoh-test-unix-socket-6.sock";
    let _ = std::fs::remove_file(f1);
    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("tcp/[::1]:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("unixsock-stream/{f1}").parse().unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
    let _ = std::fs::remove_file(f1);
    let _ = std::fs::remove_file(format!("{f1}.lock"));
}

#[cfg(all(
    feature = "transport_udp",
    feature = "transport_unixsock-stream",
    target_family = "unix"
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_unix() {
    zenoh_util::init_log_from_env_or("error");

    let f1 = "zenoh-test-unix-socket-7.sock";
    let _ = std::fs::remove_file(f1);
    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        format!("udp/127.0.0.1:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("udp/[::1]:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("unixsock-stream/{f1}").parse().unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
    let _ = std::fs::remove_file(f1);
    let _ = std::fs::remove_file(format!("{f1}.lock"));
}

#[cfg(all(
    feature = "transport_tcp",
    feature = "transport_udp",
    feature = "transport_unixsock-stream",
    target_family = "unix"
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tcp_udp_unix() {
    zenoh_util::init_log_from_env_or("error");

    let f1 = "zenoh-test-unix-socket-8.sock";
    let _ = std::fs::remove_file(f1);
    // Define the locator
    let endpoints: Vec<EndPoint> = vec![
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("udp/127.0.0.1:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("tcp/[::1]:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("udp/[::1]:{}", get_free_udp_port())
            .parse()
            .unwrap(),
        format!("unixsock-stream/{f1}").parse().unwrap(),
    ];
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
    let _ = std::fs::remove_file(f1);
    let _ = std::fs::remove_file(format!("{f1}.lock"));
}

#[cfg(all(feature = "transport_tls", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tls_only_server() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let mut endpoint: EndPoint = format!("tls/localhost:{}", get_free_tcp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_only_server() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

/// Regression test for https://github.com/eclipse-zenoh/zenoh/issues/2719:
/// a connection that completes QUIC's TLS handshake but never opens its first bi-stream
/// must not prevent the QUIC listener from admitting other connections.
#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_no_bi_stream_does_not_block_admission() {
    use std::net::SocketAddr;

    use zenoh_link_commons::{
        quic::PROTOCOL_SINGLE_STREAM, tls::config::TLS_VERIFY_NAME_ON_CONNECT,
    };

    zenoh_util::init_log_from_env_or("error");

    const ATTACKER_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    /// Victim connection should succeed relatively quickly.
    /// Using 5s here which is half Zenoh's default accept_timeout.
    const VICTIM_OPEN_TIMEOUT: Duration = Duration::from_secs(5);

    /// A `ServerCertVerifier` accepting any server certificate, for the attacker client:
    /// no client certificate is needed as mTLS is disabled by default.
    #[derive(Debug)]
    struct AcceptAnyServerCert(Arc<rustls::crypto::CryptoProvider>);

    impl rustls::client::danger::ServerCertVerifier for AcceptAnyServerCert {
        fn verify_server_cert(
            &self,
            _end_entity: &rustls::pki_types::CertificateDer<'_>,
            _intermediates: &[rustls::pki_types::CertificateDer<'_>],
            _server_name: &rustls::pki_types::ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &rustls::pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &rustls::pki_types::CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    /// Builds the QUIC client config of the attacker: a plain quinn client accepting any
    /// server certificate and negotiating a Zenoh ALPN (required for the handshake to
    /// succeed), but performing no Zenoh exchange.
    fn quic_attacker_client_config() -> quinn::ClientConfig {
        let provider = Arc::new(zenoh_link_commons::tls::default_crypto_provider());
        let mut crypto = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert(provider)))
            .with_no_client_auth();
        crypto.alpn_protocols = vec![PROTOCOL_SINGLE_STREAM.to_vec()];
        quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(crypto).unwrap(),
        ))
    }

    let port = get_free_udp_port();
    let mut endpoint = quic_endpoint(&format!("quic/127.0.0.1:{port}"));
    endpoint
        .config_mut()
        .extend_from_iter([(TLS_VERIFY_NAME_ON_CONNECT, "false")].iter().copied())
        .unwrap();

    // Create the router transport manager and the listener
    let router_id = ZenohIdProto::try_from([2]).unwrap();
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(Arc::new(SHRouter::default()))
        .unwrap();
    println!("Add endpoint: {endpoint}");
    ztimeout!(router_manager.add_listener(endpoint.clone())).unwrap();

    // Attacker: completes the QUIC handshake but never opens any stream.
    // A connection handle is kept alive for the whole test.
    let mut attacker_endpoint = quinn::Endpoint::client("0.0.0.0:0".parse().unwrap()).unwrap();
    attacker_endpoint.set_default_client_config(quic_attacker_client_config());
    let dst_addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    println!("Attacker connects to {dst_addr} without opening any stream");
    let _attacker_conn = tokio::time::timeout(ATTACKER_CONNECT_TIMEOUT, {
        attacker_endpoint.connect(dst_addr, "localhost").unwrap()
    })
    .await
    .expect("attacker connection should complete its handshake")
    .expect("attacker connection should be accepted");

    // Victim: the same listener should still admit a transport with a QUIC link.
    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();
    println!("Victim opens transport while the attacker connection is parked");
    tokio::time::timeout(
        VICTIM_OPEN_TIMEOUT,
        client_manager.open_transport_unicast(endpoint.clone()),
    )
    .await
    .expect("QUIC listener should admit connections while a stream-less connection is parked")
    .unwrap();

    // Cleanup
    ztimeout!(router_manager.del_listener(&endpoint)).unwrap();
    ztimeout!(client_manager.close());
    ztimeout!(router_manager.close());
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_only_server_with_small_windows() {
    use zenoh_link_commons::{
        quic::{QUIC_RECEIVE_WINDOW, QUIC_SEND_WINDOW, QUIC_STREAM_RECEIVE_WINDOW},
        tls::config::*,
    };

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}", get_free_udp_port())
        .parse()
        .unwrap();
    // Smaller than the larger message, so writes wait for credit and for the window to drain.
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (QUIC_SEND_WINDOW, "65536"),
                (QUIC_STREAM_RECEIVE_WINDOW, "32768"),
                (QUIC_RECEIVE_WINDOW, "131072"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_SMALL_WINDOWS).await;
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_only_server_without_segmentation_offload() {
    use zenoh_link_commons::{quic::QUIC_SEGMENTATION_OFFLOAD, tls::config::*};

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (QUIC_SEGMENTATION_OFFLOAD, "false"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(
        &endpoints,
        &endpoints,
        &channel,
        &MSG_SIZE_NO_SEGMENTATION_OFFLOAD,
    )
    .await;
}

#[cfg(all(feature = "transport_tls", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tls_only_mutual_success() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_tcp_port();
    let mut client_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_CONNECT_CERTIFICATE_RAW, CLIENT_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, CLIENT_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    run_with_universal_transport(
        &client_endpoints,
        &server_endpoints,
        &channel,
        &MSG_SIZE_ALL,
    )
    .await;
}

#[cfg(all(feature = "transport_tls", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_tls_only_mutual_no_client_certs_failure() {
    use std::vec;

    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let port = get_free_tcp_port();
    let mut client_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter([(TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA)].iter().copied())
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, "true"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_ALL,
            ))
    });
    assert!(result.is_err());
}

#[cfg(all(feature = "transport_tls", target_family = "unix"))]
#[test]
fn transport_unicast_tls_only_mutual_wrong_client_certs_failure() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_tcp_port();
    let mut client_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                // Using the SERVER_CERT and SERVER_KEY in the client to simulate the case the client has
                // wrong certificates and keys. The SERVER_CA (cetificate authority) will not recognize
                // these certificates as it is expecting to receive CLIENT_CERT and CLIENT_KEY from the
                // client.
                (TLS_CONNECT_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("tls/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_ALL,
            ))
    });
    assert!(result.is_err());
}

#[cfg(all(feature = "transport_quic", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_only_mutual_success() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_CONNECT_CERTIFICATE_RAW, CLIENT_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, CLIENT_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    run_with_universal_transport(
        &client_endpoints,
        &server_endpoints,
        &channel,
        &MSG_SIZE_ALL,
    )
    .await;
}

#[cfg(all(feature = "transport_quic", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_only_mutual_no_client_certs_failure() {
    use std::vec;

    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter([(TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA)].iter().copied())
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, "true"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_ALL,
            ))
    });
    assert!(result.is_err());
}

#[cfg(all(feature = "transport_quic", target_family = "unix"))]
#[test]
fn transport_unicast_quic_only_mutual_wrong_client_certs_failure() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                // Using the SERVER_CERT and SERVER_KEY in the client to simulate the case the client has
                // wrong certificates and keys. The SERVER_CA (cetificate authority) will not recognize
                // these certificates as it is expecting to receive CLIENT_CERT and CLIENT_KEY from the
                // client.
                (TLS_CONNECT_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_ALL,
            ))
    });
    assert!(result.is_err());
}

#[test]
fn transport_unicast_qos_and_lowlatency_failure() {
    struct TestPeer;
    impl TransportEventHandler for TestPeer {
        fn new_unicast(
            &self,
            _: TransportPeer,
            _: TransportUnicast,
        ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
            panic!();
        }

        fn new_multicast(
            &self,
            _: TransportMulticast,
        ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
            panic!();
        }
    }

    let peer_shm02_handler = Arc::new(TestPeer);

    let failing_manager = TransportManager::builder()
        .whatami(WhatAmI::Peer)
        .unicast(
            TransportManager::config_unicast()
                .lowlatency(true)
                .qos(true),
        )
        .build_test(peer_shm02_handler.clone());
    assert!(failing_manager.is_err());

    let good_manager1 = TransportManager::builder()
        .whatami(WhatAmI::Peer)
        .unicast(
            TransportManager::config_unicast()
                .lowlatency(false)
                .qos(true),
        )
        .build_test(peer_shm02_handler.clone());
    assert!(good_manager1.is_ok());

    let good_manager2 = TransportManager::builder()
        .whatami(WhatAmI::Peer)
        .unicast(
            TransportManager::config_unicast()
                .lowlatency(true)
                .qos(false),
        )
        .build_test(peer_shm02_handler.clone());
    assert!(good_manager2.is_ok());
}

#[cfg(all(feature = "transport_quic_datagram", target_family = "unix"))]
#[test]
fn transport_unicast_quic_datagram_only_mutual_wrong_client_certs_failure() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                // Using the SERVER_CERT and SERVER_KEY in the client to simulate the case the client has
                // wrong certificates and keys. The SERVER_CA (cetificate authority) will not recognize
                // these certificates as it is expecting to receive CLIENT_CERT and CLIENT_KEY from the
                // client.
                (TLS_CONNECT_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_NOFRAG,
            ))
    });
    assert!(result.is_err());
}

#[cfg(all(feature = "transport_quic_datagram", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_datagram_only_mutual_no_client_certs_failure() {
    use std::vec;

    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter([(TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA)].iter().copied())
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, "true"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_with_universal_transport(
                &client_endpoints,
                &server_endpoints,
                &channel,
                &MSG_SIZE_ALL,
            ))
    });
    assert!(result.is_err());
}

#[cfg(all(feature = "transport_quic_datagram", target_family = "unix"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_datagram_only_mutual_success() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");

    let client_auth = "true";

    // Define the locator
    let port = get_free_udp_port();
    let mut client_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    client_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_CONNECT_CERTIFICATE_RAW, CLIENT_CERT),
                (TLS_CONNECT_PRIVATE_KEY_RAW, CLIENT_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the locator
    let mut server_endpoint: EndPoint = format!("quic/localhost:{port}?rel=0").parse().unwrap();
    server_endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, CLIENT_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (TLS_ENABLE_MTLS, client_auth),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::default(),
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let client_endpoints = vec![client_endpoint];
    let server_endpoints = vec![server_endpoint];
    run_with_universal_transport(
        &client_endpoints,
        &server_endpoints,
        &channel,
        &MSG_SIZE_NOFRAG,
    )
    .await;
}

#[cfg(feature = "transport_quic_datagram")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_datagram_only_server() {
    use zenoh_link_commons::tls::config::*;

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}?rel=0", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

#[cfg(feature = "transport_quic_datagram")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_datagram_only_server_without_segmentation_offload() {
    use zenoh_link_commons::{quic::QUIC_SEGMENTATION_OFFLOAD, tls::config::*};

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}?rel=0", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (QUIC_SEGMENTATION_OFFLOAD, "false"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

#[cfg(feature = "transport_quic_datagram")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_datagram_only_server_with_small_windows() {
    use zenoh_link_commons::{
        quic::{QUIC_RECEIVE_WINDOW, QUIC_SEND_WINDOW, QUIC_STREAM_RECEIVE_WINDOW},
        tls::config::*,
    };

    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let mut endpoint: EndPoint = format!("quic/localhost:{}?rel=0", get_free_udp_port())
        .parse()
        .unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
                (QUIC_SEND_WINDOW, "65536"),
                (QUIC_STREAM_RECEIVE_WINDOW, "32768"),
                (QUIC_RECEIVE_WINDOW, "131072"),
            ]
            .iter()
            .copied(),
        )
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_NOFRAG).await;
}

// Transport Handler for multi-rx test server
struct MultiRxHandler {
    callback: Arc<MultiRxCallback>,
}

impl Default for MultiRxHandler {
    fn default() -> Self {
        Self {
            callback: Arc::new(MultiRxCallback::default()),
        }
    }
}

impl TransportEventHandler for MultiRxHandler {
    fn new_unicast(
        &self,
        _peer: TransportPeer,
        _transport: TransportUnicast,
    ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
        Ok(self.callback.clone())
    }

    fn new_multicast(
        &self,
        _transport: TransportMulticast,
    ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
        unreachable!();
    }
}

// Transport Callback for multistream and mixed-reliability tests
#[derive(Default, Debug)]
pub struct MultiRxCallback {
    msg_count: AtomicUsize,
    rx_task_ids: Mutex<HashSet<tokio::task::Id>>,
}

impl TransportPeerEventHandler for MultiRxCallback {
    fn handle_message(&self, _message: NetworkMessageMut) -> ZResult<()> {
        self.msg_count.fetch_add(1, Ordering::Relaxed);
        let rx_id = tokio::task::id();
        let mut ids = self.rx_task_ids.lock().unwrap();
        ids.insert(rx_id);
        Ok(())
    }

    fn new_link(&self, _link: Link) {}
    fn del_link(&self, _link: Link) {}
    fn closed(&self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

async fn open_transport_unicast_multi_rx_tests(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    lowlatency_transport: bool,
) -> (
    TransportManager,
    Arc<MultiRxHandler>,
    TransportManager,
    TransportUnicast,
) {
    // Define client and router IDs
    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let router_id = ZenohIdProto::try_from([2]).unwrap();

    // Create the router transport manager
    let router_handler = Arc::new(MultiRxHandler::default());
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        server_endpoints.len(),
        lowlatency_transport,
    );
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(router_handler.clone())
        .unwrap();

    // Create the listener on the router
    for e in server_endpoints.iter() {
        println!("Add endpoint: {e}");
        let _ = ztimeout!(router_manager.add_listener(e.clone())).unwrap();
    }

    // Create the client transport manager
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        client_endpoints.len(),
        lowlatency_transport,
    );
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();

    // Create an empty transport with the client
    // Open transport -> This should be accepted
    for e in client_endpoints.iter() {
        println!("Opening transport with {e}");
        let _ = ztimeout!(client_manager.open_transport_unicast(e.clone())).unwrap();
    }

    let client_transport = ztimeout!(client_manager.get_transport_unicast(&router_id)).unwrap();

    // Return the handlers
    (
        router_manager,
        router_handler,
        client_manager,
        client_transport,
    )
}

#[cfg(feature = "transport_quic")]
fn quic_endpoint(locator: &str) -> EndPoint {
    use zenoh_link_commons::tls::config::*;

    let mut endpoint: EndPoint = locator.parse().unwrap();
    endpoint
        .config_mut()
        .extend_from_iter(
            [
                (TLS_ROOT_CA_CERTIFICATE_RAW, SERVER_CA),
                (TLS_LISTEN_CERTIFICATE_RAW, SERVER_CERT),
                (TLS_LISTEN_PRIVATE_KEY_RAW, SERVER_KEY),
            ]
            .iter()
            .copied(),
        )
        .unwrap();
    endpoint
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_default() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, false).await;
    assert!(
        is_multistream,
        "default endpoint config (auto) should enable multistream"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_enabled() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?multistream=1",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, false).await;
    assert!(is_multistream, "'?multistream=1' should enable multistream");
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_disabled() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?multistream=0",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_mutlistream = run_multistream_test(endpoint, endpoint, false).await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' should disable multistream"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_auto_explicit() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?multistream=1"
        ))],
        &[quic_endpoint(&format!("quic/localhost:{port}"))],
        false,
    )
    .await;
    assert!(
        is_mutlistream,
        "'?multistream=1' with auto listener should enable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?multistream=0"
        ))],
        &[quic_endpoint(&format!("quic/localhost:{port}"))],
        false,
    )
    .await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' with auto listener should disable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[quic_endpoint(&format!("quic/localhost:{port}"))],
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?multistream=1"
        ))],
        false,
    )
    .await;
    assert!(
        is_mutlistream,
        "'?multistream=1' with auto connect should enable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[quic_endpoint(&format!("quic/localhost:{port}"))],
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?multistream=0"
        ))],
        false,
    )
    .await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' with auto connect should disable multistream"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_auto() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?multistream=auto",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, false).await;
    assert!(
        is_multistream,
        "'?multistream=auto' endpoint should enable multistream"
    );
}

#[cfg(feature = "transport_quic")]
#[test]
fn transport_unicast_multistream_quic_incompatible() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_multistream_test(
                &[quic_endpoint(&format!(
                    "quic/localhost:{port}?multistream=1"
                ))],
                &[quic_endpoint(&format!(
                    "quic/localhost:{port}?multistream=0"
                ))],
                false,
            ))
    });
    assert!(
        result.is_err(),
        "incompatible multistream config should fail to connect"
    );

    let port = get_free_udp_port();
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_multistream_test(
                &[quic_endpoint(&format!(
                    "quic/localhost:{port}?multistream=0"
                ))],
                &[quic_endpoint(&format!(
                    "quic/localhost:{port}?multistream=1"
                ))],
                false,
            ))
    });
    assert!(
        result.is_err(),
        "incompatible multistream config should fail to connect"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_quic_lowlatency() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?multistream=1",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, true).await;
    assert!(
        !is_multistream,
        "lowlatency should not support priority-based multistream"
    );

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?multistream=0",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, true).await;
    assert!(
        !is_multistream,
        "lowlatency should not support priority-based multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_enabled() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;multistream=1", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, false).await;
    assert!(is_multistream, "'?multistream=1' should enable multistream");
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_disabled() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;multistream=0", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_mutlistream = run_multistream_test(&endpoint, &endpoint, false).await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' should disable multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_auto_explicit() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[format!("udp/localhost:{port}?rel=1;multistream=1")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1").parse().unwrap()],
        false,
    )
    .await;
    assert!(
        is_mutlistream,
        "'?multistream=1' with auto listener should enable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[format!("udp/localhost:{port}?rel=1;multistream=0")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1").parse().unwrap()],
        false,
    )
    .await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' with auto listener should disable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[format!("udp/localhost:{port}?rel=1").parse().unwrap()],
        &[format!("udp/localhost:{port}?rel=1;multistream=1")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        is_mutlistream,
        "'?multistream=1' with auto connect should enable multistream"
    );

    let port = get_free_udp_port();
    let is_mutlistream = run_multistream_test(
        &[format!("udp/localhost:{port}?rel=1").parse().unwrap()],
        &[format!("udp/localhost:{port}?rel=1;multistream=0")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        !is_mutlistream,
        "'?multistream=0' with auto connect should disable multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_auto() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [format!(
        "udp/localhost:{}?rel=1;multistream=auto",
        get_free_udp_port()
    )
    .parse()
    .unwrap()];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, false).await;
    assert!(
        is_multistream,
        "'?multistream=auto' endpoint should enable multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[test]
fn transport_unicast_multistream_udp_incompatible() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_multistream_test(
                &[format!("udp/localhost:{port}?rel=1;multistream=1")
                    .parse()
                    .unwrap()],
                &[format!("udp/localhost:{port}?rel=1;multistream=0")
                    .parse()
                    .unwrap()],
                false,
            ))
    });
    assert!(
        result.is_err(),
        "incompatible multistream config should fail to connect"
    );

    let port = get_free_udp_port();
    let result = std::panic::catch_unwind(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_multistream_test(
                &[format!("udp/localhost:{port}?rel=1;multistream=0")
                    .parse()
                    .unwrap()],
                &[format!("udp/localhost:{port}?rel=1;multistream=1")
                    .parse()
                    .unwrap()],
                false,
            ))
    });
    assert!(
        result.is_err(),
        "incompatible multistream config should fail to connect"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_lowlatency() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;multistream=1", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, true).await;
    assert!(
        !is_multistream,
        "lowlatency should not support priority-based multistream"
    );

    let endpoint = [
        format!("udp/localhost:{}?rel=1;multistream=0", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, true).await;
    assert!(
        !is_multistream,
        "lowlatency should not support priority-based multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_multistream_udp_default() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap()];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, false).await;
    assert!(
        is_multistream,
        "default endpoint config (auto) should enable multistream"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_mixed_rel = run_mixed_reliability_test(endpoint, endpoint, false).await;
    assert!(is_mixed_rel, "mixed_rel=1 should enable mixed reliability");
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_default() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_mixed_rel = run_mixed_reliability_test(endpoint, endpoint, false).await;
    assert!(!is_mixed_rel, "default should disable mixed reliability");
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_auto() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=auto",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_mixed_rel = run_mixed_reliability_test(endpoint, endpoint, false).await;
    assert!(
        is_mixed_rel,
        "mixed_rel=auto should enable mixed reliability"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_mixed_rel = run_mixed_reliability_test(&endpoint, &endpoint, false).await;
    assert!(is_mixed_rel, "mixed_rel=1 should enable mixed reliability");
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_default() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap()];
    let is_mixed_rel = run_mixed_reliability_test(&endpoint, &endpoint, false).await;
    assert!(!is_mixed_rel, "default should disable mixed reliability");
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_auto() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;mixed_rel=auto", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_mixed_rel = run_mixed_reliability_test(&endpoint, &endpoint, false).await;
    assert!(
        is_mixed_rel,
        "mixed_rel=auto should enable mixed reliability"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_multistream() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint = std::slice::from_ref(&endpoint_quic);
    let is_multistream = run_multistream_test(endpoint, endpoint, false).await;
    assert!(
        is_multistream,
        "mixed_rel should be compatible with multistream"
    );
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_multistream() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint = [
        format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
            .parse()
            .unwrap(),
    ];
    let is_multistream = run_multistream_test(&endpoint, &endpoint, false).await;
    assert!(
        is_multistream,
        "mixed_rel should be compatible with multistream"
    );
}

#[cfg(all(feature = "transport_quic", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_multilink() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic_mixed_rel = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoints = [endpoint_quic, endpoint_quic_mixed_rel];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;

    let endpoint_quic_mixed_rel = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoints = [endpoint_quic_mixed_rel, endpoint_quic];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;
}

#[cfg(all(feature = "transport_udp", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_multilink() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_mixed_rel = format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoints = [endpoint, endpoint_mixed_rel];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;

    let endpoint_mixed_rel = format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoints = [endpoint_mixed_rel, endpoint];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;
}

#[cfg(all(feature = "transport_quic", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_multilink_limit() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_quic_mixed_rel = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoints = [endpoint_quic, endpoint_quic_mixed_rel];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;

    let endpoint_quic_mixed_rel = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));
    let endpoint_quic = quic_endpoint(&format!("quic/localhost:{}", get_free_udp_port()));
    let endpoints = [endpoint_quic_mixed_rel, endpoint_quic];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;
}

#[cfg(all(feature = "transport_udp", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_multilink_limit() {
    zenoh_util::init_log_from_env_or("error");

    let endpoint_mixed_rel = format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoints = [endpoint, endpoint_mixed_rel];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;

    let endpoint_mixed_rel = format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoint = format!("udp/localhost:{}?rel=1", get_free_udp_port())
        .parse()
        .unwrap();
    let endpoints = [endpoint_mixed_rel, endpoint];

    let (router_manager, client_manager, client_transport) =
        test_multilink_max_links(&endpoints, &endpoints, false, 2).await;
    close_transport(router_manager, client_manager, client_transport, &endpoints).await;
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_quic_mixedrel() {
    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let endpoint = quic_endpoint(&format!(
        "quic/localhost:{}?mixed_rel=1",
        get_free_udp_port()
    ));

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_udp_mixedrel() {
    zenoh_util::init_log_from_env_or("error");
    // Define the locator
    let endpoint: EndPoint = format!("udp/localhost:{}?rel=1;mixed_rel=1", get_free_udp_port())
        .parse()
        .unwrap();

    // Define the reliability and congestion control
    let channel = [
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::BestEffort,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::Reliable,
        },
        Channel {
            priority: Priority::RealTime,
            reliability: Reliability::BestEffort,
        },
    ];
    // Run
    let endpoints = vec![endpoint];
    run_with_universal_transport(&endpoints, &endpoints, &channel, &MSG_SIZE_ALL).await;
}

#[cfg(any(feature = "transport_quic", feature = "transport_udp"))]
mod mixedrel_mtu {
    use zenoh_link_commons::quic::QUIC_INITIAL_MTU;

    use super::*;

    fn assert_companion_mtu(transport: &TransportUnicast) {
        let links = transport.get_links().unwrap();
        assert_eq!(links.len(), 2);
        let mut companions = links.iter().filter(|link| !link.is_streamed);
        assert_eq!(companions.next().unwrap().mtu, 1_150);
        assert!(companions.next().is_none());
    }

    async fn run(protocol: &str, endpoint: impl Fn(&str) -> EndPoint) {
        zenoh_util::init_log_from_env_or("error");

        let client_id = ZenohIdProto::try_from([1]).unwrap();
        // Both peers must expose the fixed companion MTU with defaults, equal
        // overrides and asymmetric initial MTUs, for explicit and auto mode.
        for (client_mtu, router_mtu, mixed_rel, multistream) in [
            (None, None, "1", "1"),
            (Some(1350), Some(1350), "1", "0"),
            (Some(1472), Some(1200), "1", "1"),
            (Some(1200), Some(1472), "auto", "0"),
            (Some(1472), Some(1200), "auto", "1"),
        ] {
            let locator = format!(
                "{protocol}/localhost:{}?rel=1;mixed_rel={mixed_rel};multistream={multistream}",
                get_free_udp_port()
            );
            let mut client_endpoint = endpoint(&locator);
            let mut router_endpoint = endpoint(&locator);
            for (endpoint, mtu) in [
                (&mut client_endpoint, client_mtu),
                (&mut router_endpoint, router_mtu),
            ] {
                if let Some(mtu) = mtu {
                    endpoint
                        .config_mut()
                        .insert(QUIC_INITIAL_MTU, mtu.to_string())
                        .unwrap();
                }
            }

            let (router_manager, _, client_manager, client_transport) = open_transport_unicast(
                &[client_endpoint],
                &[router_endpoint],
                false,
                #[cfg(feature = "transport_multilink")]
                1,
                #[cfg(feature = "transport_multilink")]
                1,
            )
            .await;
            let router_transport =
                ztimeout!(router_manager.get_transport_unicast(&client_id)).unwrap();

            assert_companion_mtu(&client_transport);
            assert_companion_mtu(&router_transport);

            ztimeout!(client_transport.close()).unwrap();
            ztimeout!(client_manager.close());
            ztimeout!(router_manager.close());
        }
    }

    #[cfg(feature = "transport_quic")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_mixedrel_mtu_quic() {
        run("quic", quic_endpoint).await;
    }

    #[cfg(feature = "transport_udp")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_mixedrel_mtu_udp() {
        run("udp", |locator| locator.parse().unwrap()).await;
    }
}

#[cfg(feature = "transport_udp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_udp_auto_explicit() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=1")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=auto")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        is_mixedrel,
        "'?mixed_rel=1' with auto listener should enable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=0")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=auto")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        !is_mixedrel,
        "'?mixed_rel=0' with auto listener should disable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=auto")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=1")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        is_mixedrel,
        "'?mixed_rel=1' with auto connect should enable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=auto")
            .parse()
            .unwrap()],
        &[format!("udp/localhost:{port}?rel=1;mixed_rel=0")
            .parse()
            .unwrap()],
        false,
    )
    .await;
    assert!(
        !is_mixedrel,
        "'?mixed_rel=0' with auto connect should disable mixed reliability"
    );
}

#[cfg(feature = "transport_quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_unicast_mixedrel_quic_auto_explicit() {
    zenoh_util::init_log_from_env_or("error");

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[quic_endpoint(&format!("quic/localhost:{port}?mixed_rel=1"))],
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?mixed_rel=auto"
        ))],
        false,
    )
    .await;
    assert!(
        is_mixedrel,
        "'?mixed_rel=1' with auto listener should enable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[quic_endpoint(&format!("quic/localhost:{port}?mixed_rel=0"))],
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?mixed_rel=auto"
        ))],
        false,
    )
    .await;
    assert!(
        !is_mixedrel,
        "'?mixed_rel=0' with auto listener should disable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?mixed_rel=auto"
        ))],
        &[quic_endpoint(&format!("quic/localhost:{port}?mixed_rel=1"))],
        false,
    )
    .await;
    assert!(
        is_mixedrel,
        "'?mixed_rel=1' with auto connect should enable mixed reliability"
    );

    let port = get_free_udp_port();
    let is_mixedrel = run_mixed_reliability_test(
        &[quic_endpoint(&format!(
            "quic/localhost:{port}?mixed_rel=auto"
        ))],
        &[quic_endpoint(&format!("quic/localhost:{port}?mixed_rel=0"))],
        false,
    )
    .await;
    assert!(
        !is_mixedrel,
        "'?mixed_rel=0' with auto connect should disable mixed reliability"
    );
}

async fn run_multistream_test(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    lowlatency_transport: bool,
) -> bool {
    let (router_manager, router_handler, client_manager, client_transport) =
        open_transport_unicast_multi_rx_tests(
            client_endpoints,
            server_endpoints,
            lowlatency_transport,
        )
        .await;

    let result = test_multi_rx_transport(
        router_handler.clone(),
        client_transport.clone(),
        (Priority::RealTime, Reliability::Reliable),
        (Priority::Background, Reliability::Reliable),
    )
    .await;

    close_transport(
        router_manager,
        client_manager,
        client_transport,
        client_endpoints,
    )
    .await;

    result
}

async fn run_mixed_reliability_test(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    lowlatency_transport: bool,
) -> bool {
    let (router_manager, router_handler, client_manager, client_transport) =
        open_transport_unicast_multi_rx_tests(
            client_endpoints,
            server_endpoints,
            lowlatency_transport,
        )
        .await;

    let result = test_multi_rx_transport(
        router_handler.clone(),
        client_transport.clone(),
        (Priority::Data, Reliability::Reliable),
        (Priority::Data, Reliability::BestEffort),
    )
    .await;

    close_transport(
        router_manager,
        client_manager,
        client_transport,
        client_endpoints,
    )
    .await;

    result
}

/// checks if two messages are handled by different RX tasks.
async fn test_multi_rx_transport(
    router_handler: Arc<MultiRxHandler>,
    client_transport: TransportUnicast,
    msg1_qos: (Priority, Reliability),
    msg2_qos: (Priority, Reliability),
) -> bool {
    let mut message = Push {
        wire_expr: "test".into(),
        ext_qos: QoSType::new(msg1_qos.0, CongestionControl::Drop, false),
        ..Push::from(vec![0u8; 8])
    };
    let mut network_msg = NetworkMessage::from(message.clone());
    network_msg.reliability = msg1_qos.1;
    client_transport.schedule(network_msg.as_mut()).unwrap();

    message.ext_qos = QoSType::new(msg2_qos.0, CongestionControl::Drop, false);
    let mut network_msg = NetworkMessage::from(message.clone());
    network_msg.reliability = msg2_qos.1;
    client_transport.schedule(network_msg.as_mut()).unwrap();

    tokio::time::sleep(Duration::from_secs(1)).await;

    assert!(
        router_handler.callback.msg_count.load(Ordering::Relaxed) == 2,
        "router should have received both messages"
    );

    router_handler.callback.rx_task_ids.lock().unwrap().len() > 1
}

#[cfg(feature = "transport_multilink")]
async fn test_multilink_max_links(
    client_endpoints: &[EndPoint],
    server_endpoints: &[EndPoint],
    lowlatency_transport: bool,
    max_links: usize,
) -> (TransportManager, TransportManager, TransportUnicast) {
    let (router_manager, _router_handler, client_manager, client_transport) =
        open_transport_unicast(
            client_endpoints,
            server_endpoints,
            lowlatency_transport,
            max_links,
            max_links,
        )
        .await;
    (router_manager, client_manager, client_transport)
}

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_with_zid_matching() {
    zenoh_util::init_log_from_env_or("error");

    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let router_id = ZenohIdProto::try_from([2]).unwrap();

    let router_handler = Arc::new(SHRouter::default());
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(router_handler.clone())
        .unwrap();

    let endpoint: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();

    let _ = ztimeout!(router_manager.add_listener(endpoint.clone())).unwrap();

    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();

    // Open transport with expected ZID - should succeed
    let transport =
        ztimeout!(client_manager.open_transport_unicast_with_zid(endpoint.clone(), &router_id))
            .unwrap();
    assert_eq!(transport.get_zid().unwrap(), router_id);

    ztimeout!(transport.close()).unwrap();
    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });
    ztimeout!(router_manager.del_listener(&endpoint)).unwrap();
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

// Test that open_transport_unicast_with_zid fails when connecting to a peer with non-matching ZID
#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_with_zid_mismatch() {
    zenoh_util::init_log_from_env_or("error");

    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let router_id = ZenohIdProto::try_from([2]).unwrap();
    let wrong_zid = ZenohIdProto::try_from([99]).unwrap();

    let router_handler = Arc::new(SHRouter::default());
    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(router_handler.clone())
        .unwrap();

    let endpoint: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();

    let _ = ztimeout!(router_manager.add_listener(endpoint.clone())).unwrap();

    let unicast = make_transport_manager_builder(
        #[cfg(feature = "transport_multilink")]
        1,
        false,
    );
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();

    // Open transport with wrong expected ZID - should fail
    let result =
        ztimeout!(client_manager.open_transport_unicast_with_zid(endpoint.clone(), &wrong_zid));
    assert!(
        result.is_err(),
        "Expected connection to fail with wrong ZID"
    );

    // Cleanup
    ztimeout!(router_manager.del_listener(&endpoint)).unwrap();
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

// Test that multilink scenario works with open_transport_unicast_with_zid
// When connecting to multiple endpoints of the same peer, the same ZID should be enforced
#[cfg(all(feature = "transport_tcp", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_with_zid_multilink() {
    zenoh_util::init_log_from_env_or("error");

    let client_id = ZenohIdProto::try_from([1]).unwrap();
    let router_id = ZenohIdProto::try_from([2]).unwrap();

    let router_handler = Arc::new(SHRouter::default());
    let unicast = make_transport_manager_builder(2, false);
    let router_manager = TransportManager::builder()
        .zid(router_id)
        .whatami(WhatAmI::Router)
        .unicast(unicast)
        .build_test(router_handler.clone())
        .unwrap();

    let endpoints: Vec<EndPoint> = vec![
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
        format!("tcp/127.0.0.1:{}", get_free_tcp_port())
            .parse()
            .unwrap(),
    ];

    for e in endpoints.iter() {
        let _ = ztimeout!(router_manager.add_listener(e.clone())).unwrap();
    }

    let unicast = make_transport_manager_builder(2, false);
    let client_manager = TransportManager::builder()
        .whatami(WhatAmI::Client)
        .zid(client_id)
        .unicast(unicast)
        .build_test(Arc::new(SHClient))
        .unwrap();

    // Open first transport with expected ZID - should succeed
    let transport1 =
        ztimeout!(client_manager.open_transport_unicast_with_zid(endpoints[0].clone(), &router_id))
            .unwrap();
    assert_eq!(transport1.get_zid().unwrap(), router_id);

    // Open second transport with the same expected ZID - should succeed
    let transport2 =
        ztimeout!(client_manager.open_transport_unicast_with_zid(endpoints[1].clone(), &router_id))
            .unwrap();
    assert_eq!(transport2.get_zid().unwrap(), router_id);

    ztimeout!(transport1.close()).unwrap();
    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });
    for e in endpoints.iter() {
        ztimeout!(router_manager.del_listener(e)).unwrap();
    }
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

#[cfg(all(feature = "transport_tcp", feature = "transport_multilink"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_close_link_multilink() {
    zenoh_util::init_log_from_env_or("error");

    // Set up two endpoints on the router
    let ep1: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();
    let ep2: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();
    let endpoints = vec![ep1.clone(), ep2.clone()];

    // Open a multilink transport (max_links=2)
    let (router_manager, _router_handler, client_manager, client_transport) =
        open_transport_unicast(&endpoints, &endpoints, false, 2, 2).await;

    // Verify we have 2 links
    let links = client_transport.get_links().unwrap();
    assert_eq!(links.len(), 2, "should have 2 links after multilink open");

    // Close one link via close_link — transport should survive
    let link_to_close = links[0].clone();
    ztimeout!(client_transport.close_link(link_to_close)).unwrap();

    // Give the transport time to process the link closure
    tokio::time::sleep(SLEEP).await;

    // Verify transport is still alive (not closed)
    assert!(
        client_transport.get_links().is_ok(),
        "transport should still be alive after closing one of two links"
    );

    // Verify only 1 link remains
    let remaining_links = client_transport.get_links().unwrap();
    assert_eq!(
        remaining_links.len(),
        1,
        "should have 1 remaining link after close_link"
    );

    // Close the last link — transport should be fully closed now
    let last_link = remaining_links[0].clone();
    ztimeout!(client_transport.close_link(last_link)).unwrap();

    tokio::time::sleep(SLEEP).await;

    // Verify transport is closed
    assert!(
        client_transport.get_links().is_err(),
        "transport should be closed after last link removed"
    );

    // Clean up
    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });
    for e in endpoints.iter() {
        ztimeout!(router_manager.del_listener(e)).unwrap();
    }
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_close_link_single_link() {
    zenoh_util::init_log_from_env_or("error");

    // Set up a single endpoint (no multilink)
    let endpoint: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();
    let endpoints = vec![endpoint.clone()];

    let (router_manager, _router_handler, client_manager, client_transport) =
        open_transport_unicast(&endpoints, &endpoints, false, 1, 1).await;

    // Verify we have 1 link
    let links = client_transport.get_links().unwrap();
    assert_eq!(links.len(), 1);

    // Close the only link — should close the entire transport
    ztimeout!(client_transport.close_link(links[0].clone())).unwrap();

    tokio::time::sleep(SLEEP).await;

    // Verify transport is closed
    assert!(
        client_transport.get_links().is_err(),
        "transport should be closed after closing the only link"
    );

    // Clean up
    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });
    ztimeout!(router_manager.del_listener(&endpoint)).unwrap();
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transport_unicast_close_link_lowlatency() {
    zenoh_util::init_log_from_env_or("error");

    // Set up a single endpoint with lowlatency transport
    let endpoint: EndPoint = format!("tcp/127.0.0.1:{}", get_free_tcp_port())
        .parse()
        .unwrap();
    let endpoints = vec![endpoint.clone()];

    let (router_manager, _router_handler, client_manager, client_transport) =
        open_transport_unicast(&endpoints, &endpoints, true, 1, 1).await;

    // Verify we have 1 link
    let links = client_transport.get_links().unwrap();
    assert_eq!(links.len(), 1);

    // Close the only link via close_link — should close the entire transport
    // (lowlatency transport has at most one link)
    ztimeout!(client_transport.close_link(links[0].clone())).unwrap();

    tokio::time::sleep(SLEEP).await;

    // Verify transport is closed
    assert!(
        client_transport.get_links().is_err(),
        "lowlatency transport should be closed after closing the only link"
    );

    // Clean up
    ztimeout!(async {
        while !router_manager.get_transports_unicast().await.is_empty() {
            tokio::time::sleep(SLEEP).await;
        }
    });
    ztimeout!(router_manager.del_listener(&endpoint)).unwrap();
    ztimeout!(router_manager.close());
    ztimeout!(client_manager.close());
}

/// TLS and QUIC links authenticated with ML-DSA certificates, which require the aws-lc-rs
/// crypto provider.
#[cfg(all(
    feature = "aws_lc_rs",
    any(feature = "transport_tls", feature = "transport_quic"),
    target_family = "unix"
))]
mod ml_dsa {
    use zenoh_link_commons::tls::config::*;

    use super::*;

    // ML-DSA-44 keys and certificates generated with OpenSSL 3.5 for the localhost domain,
    // valid for 100 years. A single CA (ML_DSA_CA) issued both the server and the client
    // certificates.
    //
    //   openssl genpkey -algorithm ML-DSA-44 -out ca.key
    //   openssl req -x509 -new -key ca.key -out ca.pem -days 36500 \
    //     -subj "/CN=zenoh ML-DSA test CA" \
    //     -addext "basicConstraints=critical,CA:TRUE" \
    //     -addext "keyUsage=critical,keyCertSign,cRLSign"
    //
    // and, for each of server (serverAuth) and client (clientAuth):
    //
    //   openssl genpkey -algorithm ML-DSA-44 -out server.key
    //   openssl req -new -key server.key -out server.csr -subj "/CN=localhost"
    //   openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
    //     -out server.pem -days 36500 -extfile server.ext
    //
    // where server.ext contains:
    //
    //   basicConstraints=critical,CA:FALSE
    //   keyUsage=critical,digitalSignature
    //   extendedKeyUsage=serverAuth
    //   subjectAltName=DNS:localhost,IP:127.0.0.1
    const ML_DSA_CA: &str = "-----BEGIN CERTIFICATE-----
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
-----END CERTIFICATE-----";

    const ML_DSA_SERVER_CERT: &str = "-----BEGIN CERTIFICATE-----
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
GCNIhJKetNje8AAAAAAAAAAAAAAAABgtOEQ=
-----END CERTIFICATE-----";

    const ML_DSA_SERVER_KEY: &str = "-----BEGIN PRIVATE KEY-----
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
-----END PRIVATE KEY-----";

    const ML_DSA_CLIENT_CERT: &str = "-----BEGIN CERTIFICATE-----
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
bIOIkpqqr9XZ3t/v8AAAAAAAAAAAABEdL0c=
-----END CERTIFICATE-----";

    const ML_DSA_CLIENT_KEY: &str = "-----BEGIN PRIVATE KEY-----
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
-----END PRIVATE KEY-----";

    /// Opens a link authenticated with ML-DSA certificates and exchanges messages over it.
    ///
    /// With `verify_name_on_connect` set to false, the client checks the server certificate
    /// with Zenoh's own `WebPkiVerifierAnyServerName` instead of rustls's verifier.
    async fn run_ml_dsa(locator: &str, mtls: bool, verify_name_on_connect: bool) {
        zenoh_util::init_log_from_env_or("error");

        let mtls = if mtls { "true" } else { "false" };
        let verify_name_on_connect = if verify_name_on_connect {
            "true"
        } else {
            "false"
        };

        let mut client_endpoint: EndPoint = locator.parse().unwrap();
        client_endpoint
            .config_mut()
            .extend_from_iter(
                [
                    (TLS_ROOT_CA_CERTIFICATE_RAW, ML_DSA_CA),
                    (TLS_CONNECT_CERTIFICATE_RAW, ML_DSA_CLIENT_CERT),
                    (TLS_CONNECT_PRIVATE_KEY_RAW, ML_DSA_CLIENT_KEY),
                    (TLS_ENABLE_MTLS, mtls),
                    (TLS_VERIFY_NAME_ON_CONNECT, verify_name_on_connect),
                    (TLS_USE_PUBLIC_PKI, "false"),
                ]
                .iter()
                .copied(),
            )
            .unwrap();

        let mut server_endpoint: EndPoint = locator.parse().unwrap();
        server_endpoint
            .config_mut()
            .extend_from_iter(
                [
                    (TLS_ROOT_CA_CERTIFICATE_RAW, ML_DSA_CA),
                    (TLS_LISTEN_CERTIFICATE_RAW, ML_DSA_SERVER_CERT),
                    (TLS_LISTEN_PRIVATE_KEY_RAW, ML_DSA_SERVER_KEY),
                    (TLS_ENABLE_MTLS, mtls),
                ]
                .iter()
                .copied(),
            )
            .unwrap();

        let channel = [Channel {
            priority: Priority::DEFAULT,
            reliability: Reliability::Reliable,
        }];
        run_with_universal_transport(
            &[client_endpoint],
            &[server_endpoint],
            &channel,
            &MSG_SIZE_NOFRAG,
        )
        .await;
    }

    #[cfg(feature = "transport_tls")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_tls_ml_dsa_server() {
        run_ml_dsa(
            &format!("tls/localhost:{}", get_free_tcp_port()),
            false,
            true,
        )
        .await;
    }

    #[cfg(feature = "transport_tls")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_tls_ml_dsa_server_any_name() {
        run_ml_dsa(
            &format!("tls/localhost:{}", get_free_tcp_port()),
            false,
            false,
        )
        .await;
    }

    #[cfg(feature = "transport_tls")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_tls_ml_dsa_mutual() {
        run_ml_dsa(
            &format!("tls/localhost:{}", get_free_tcp_port()),
            true,
            true,
        )
        .await;
    }

    #[cfg(feature = "transport_quic")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_quic_ml_dsa_server() {
        run_ml_dsa(
            &format!("quic/localhost:{}", get_free_udp_port()),
            false,
            true,
        )
        .await;
    }

    #[cfg(feature = "transport_quic")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_quic_ml_dsa_server_any_name() {
        run_ml_dsa(
            &format!("quic/localhost:{}", get_free_udp_port()),
            false,
            false,
        )
        .await;
    }

    #[cfg(feature = "transport_quic")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transport_unicast_quic_ml_dsa_mutual() {
        run_ml_dsa(
            &format!("quic/localhost:{}", get_free_udp_port()),
            true,
            true,
        )
        .await;
    }
}
