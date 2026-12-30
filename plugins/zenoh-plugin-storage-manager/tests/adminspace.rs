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

// Test that the admin space doesn't show the `private` values of the configuration.

use zenoh::{key_expr::KeyExpr, Config};
use zenoh_plugin_trait::Plugin;

#[tokio::test(flavor = "multi_thread")]
async fn adminspace_without_private_values() {
    let mut config = Config::default();
    config
        .insert_json5(
            "plugins/storage-manager",
            r#"{
                    storages: {
                        private_test: {
                            key_expr: "private/test/**",
                            volume: {
                                id: "memory",
                                db: "public_value",
                                private: { password: "private_value" }
                            }
                        }
                    }
                }"#,
        )
        .unwrap();
    config.insert_json5("timestamping/enabled", "true").unwrap();

    let runtime = zenoh::internal::runtime::RuntimeBuilder::new(config)
        .build()
        .await
        .unwrap()
        .into();
    let plugin =
        zenoh_plugin_storage_manager::StoragesPlugin::start("storage-manager", &runtime).unwrap();

    let key_expr = KeyExpr::try_from("status/storages/private_test").unwrap();
    let responses = plugin.adminspace_getter(&key_expr, "status").unwrap();
    let status = format!("{responses:?}");
    assert!(status.contains("public_value"), "{status}");
    assert!(!status.contains("private_value"), "{status}");
}
