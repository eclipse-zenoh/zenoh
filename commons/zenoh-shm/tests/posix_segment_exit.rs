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
#![cfg(all(feature = "test", target_os = "linux"))]
use std::sync::Mutex;

use static_init::destructor;
use zenoh_shm::{
    exit_test,
    posix_shm::segment::Segment,
    shm::{self, SegmentCreateError},
};

const CHILD_ENV: &str = "ZENOH_SHM_TEST_SEGMENT_AFTER_EXIT_CHILD";
const SUCCESS_MARKER: &str = "segment access after exit returned errors";
const SEGMENT_LEN: usize = 64;

// Holds the segment and its lock past the SHM cleanup at exit, until the destructor drops it
struct PersistentSegment(shm::Segment<u32>);

// SAFETY: the segment is only moved from the test thread to the exit destructor, never shared
unsafe impl Send for PersistentSegment {}

static PERSISTENT_SEGMENT: Mutex<Option<PersistentSegment>> = Mutex::new(None);

// Runs after the priority 0 destructors that finalize the SHM statics
#[destructor(1)]
extern "C" fn access_segments_after_statics_are_finalized() {
    let Some(PersistentSegment(persistent)) = PERSISTENT_SEGMENT.lock().unwrap().take() else {
        return;
    };
    let id = persistent.id();

    let len = SEGMENT_LEN.try_into().unwrap();
    let created = Segment::<u32>::create(len);
    let opened = Segment::<u32>::open(id);
    shm::Segment::<u32>::ensure_not_persistent(id);
    // Unlinks the segment, as no one else holds its lock
    drop(persistent);

    if created.is_err() && opened.is_err() {
        exit_test::report_child_success(SUCCESS_MARKER);
    }
}

fn create_persistent_segment() -> PersistentSegment {
    let len = SEGMENT_LEN.try_into().unwrap();
    std::iter::repeat_with(rand::random::<u32>)
        .find_map(|id| match shm::Segment::create(id, len) {
            Ok(segment) => Some(PersistentSegment(segment)),
            Err(SegmentCreateError::SegmentExists) => None,
            Err(e) => panic!("Unable to create SHM segment {id}: {e:?}"),
        })
        .unwrap()
}

#[test]
fn posix_segment_access_after_exit() {
    if !exit_test::is_child(CHILD_ENV) {
        exit_test::assert_child_succeeds(
            "posix_segment_access_after_exit",
            CHILD_ENV,
            SUCCESS_MARKER,
        );
        return;
    }

    // Initialize the SHM statics so that they are finalized at exit
    let _segment = Segment::<u32>::create(SEGMENT_LEN.try_into().unwrap()).unwrap();
    *PERSISTENT_SEGMENT.lock().unwrap() = Some(create_persistent_segment());
}
