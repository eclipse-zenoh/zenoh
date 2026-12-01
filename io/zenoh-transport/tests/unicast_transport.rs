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

#[cfg(feature = "transport_tcp")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn independent_close_waits_for_unicast_notification() {
    for lowlatency in [false, true] {
        check_independent_close(lowlatency).await;
    }
}

#[cfg(feature = "transport_tcp")]
async fn check_independent_close(lowlatency: bool) {
    use std::{
        future::{poll_fn, Future},
        sync::mpsc,
        task::Poll,
    };

    use tokio::sync::oneshot;
    use zenoh_transport::unicast::test_helpers::make_basic_transport_manager_builder;

    struct CloseHandler(Arc<CloseNotification>);
    struct CloseNotification(Mutex<Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>>);

    impl TransportEventHandler for CloseHandler {
        fn new_unicast(
            &self,
            _peer: TransportPeer,
            _transport: TransportUnicast,
        ) -> ZResult<Arc<dyn TransportPeerEventHandler>> {
            Ok(self.0.clone())
        }

        fn new_multicast(
            &self,
            _transport: TransportMulticast,
        ) -> ZResult<Arc<dyn TransportMulticastEventHandler>> {
            unreachable!()
        }
    }

    impl TransportPeerEventHandler for CloseNotification {
        fn handle_message(&self, _message: NetworkMessageMut) -> ZResult<()> {
            Ok(())
        }

        fn new_link(&self, _link: Link) {}
        fn del_link(&self, _link: Link) {}

        fn closed(&self) {
            let notification = self.0.lock().unwrap().take();
            if let Some((entered, release)) = notification {
                entered.send(()).unwrap();
                release.recv_timeout(TIMEOUT).unwrap();
            }
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    let (entered, callback_entered) = oneshot::channel();
    let (release_callback, release) = mpsc::channel();
    let notification = Arc::new(CloseNotification(Mutex::new(Some((entered, release)))));
    let server = TransportManager::builder()
        .unicast(make_basic_transport_manager_builder(lowlatency))
        .build_test(Arc::new(CloseHandler(notification)))
        .unwrap();
    let client = TransportManager::builder()
        .unicast(make_basic_transport_manager_builder(lowlatency))
        .build_test(Arc::new(SHClient))
        .unwrap();
    let locator = ztimeout!(server.add_listener("tcp/127.0.0.1:0".parse().unwrap())).unwrap();
    let endpoint: EndPoint = locator.as_str().parse().unwrap();
    let client_transport = ztimeout!(client.open_transport_unicast(endpoint.clone())).unwrap();
    let server_transport = ztimeout!(server.get_transport_unicast(&client.zid())).unwrap();
    let first_close = tokio::spawn({
        let transport = server_transport.clone();
        async move { transport.close().await }
    });
    ztimeout!(callback_entered).unwrap();

    // Poll the independent close while the notification is held open.
    let mut independent_close = std::pin::pin!(server_transport.close());
    let pending = poll_fn(|cx| Poll::Ready(independent_close.as_mut().poll(cx).is_pending())).await;
    let registered = ztimeout!(server.get_transport_unicast(&client.zid())).is_some();
    release_callback.send(()).unwrap();
    assert!(pending, "independent close completed during notification");
    assert!(
        registered,
        "peer registration was released during notification"
    );

    ztimeout!(independent_close).unwrap();
    assert!(ztimeout!(server.get_transport_unicast(&client.zid())).is_none());
    ztimeout!(first_close).unwrap().unwrap();

    ztimeout!(client_transport.close()).unwrap();
    ztimeout!(client.open_transport_unicast(endpoint)).unwrap();
    ztimeout!(client.close());
    ztimeout!(server.close());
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
        let provider = Arc::new(rustls::crypto::ring::default_provider());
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
