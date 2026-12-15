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
    num::NonZeroUsize,
    sync::atomic::{AtomicU32, AtomicU8, AtomicUsize, Ordering},
};

use crate::api::provider::chunk::ChunkDescriptor;

// Chunk header
#[stabby::stabby]
#[derive(Debug)]
pub struct ChunkHeaderType {
    /*
    TODO: We don't really need 32 bits here, but access to 16-bit fields with 1 byte alignment is less performant on most of the platforms.
    We need to bench and select reasonable integer sizes here once we have an implementation to bench
    */
    pub refcount: AtomicU32,
    /// Uses `AtomicU8` instead of `AtomicBool` so loading from peer-writable
    /// shared memory cannot cause bit-validity UB if a byte other than 0 or 1
    /// is written. Preserves the 1-byte layout of `AtomicBool`.
    pub watchdog_invalidated: AtomicU8,
    pub generation: AtomicU32,

    /// Protocol identifier for particular SHM implementation
    pub protocol: AtomicU32,

    /// The data chunk descriptor
    segment: AtomicU32,
    chunk: AtomicU32,
    len: AtomicUsize,
}

// SAFETY: all fields are atomic types which are Send and Sync
// This prevents the Rust trait solver to out of recursion budget
unsafe impl Send for ChunkHeaderType {}
unsafe impl Sync for ChunkHeaderType {}

impl ChunkHeaderType {
    pub fn is_watchdog_invalidated(&self, ordering: Ordering) -> bool {
        self.watchdog_invalidated.load(ordering) != 0
    }

    pub fn set_watchdog_invalidated(&self, invalidated: bool, ordering: Ordering) {
        self.watchdog_invalidated
            .store(u8::from(invalidated), ordering);
    }

    pub fn len(&self) -> NonZeroUsize {
        // SAFETY: this is safe because Write access to self.len is available only from set_data_descriptor
        unsafe { NonZeroUsize::new_unchecked(self.len.load(Ordering::Relaxed)) }
    }

    pub fn set_data_descriptor(&self, descriptor: &ChunkDescriptor) {
        self.segment.store(descriptor.segment, Ordering::Relaxed);
        self.chunk.store(descriptor.chunk, Ordering::Relaxed);
        self.len.store(descriptor.len.into(), Ordering::Relaxed);
    }

    pub fn data_descriptor(&self) -> ChunkDescriptor {
        ChunkDescriptor::new(
            self.segment.load(Ordering::Relaxed),
            self.chunk.load(Ordering::Relaxed),
            self.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use super::ChunkHeaderType;

    #[test]
    fn watchdog_invalidated_layout_matches_atomic_bool() {
        assert_eq!(
            std::mem::size_of::<AtomicU8>(),
            std::mem::size_of::<AtomicBool>()
        );
        assert_eq!(
            std::mem::align_of::<AtomicU8>(),
            std::mem::align_of::<AtomicBool>()
        );
    }

    #[test]
    fn watchdog_invalidated_handles_arbitrary_bytes_safely() {
        // SAFETY: ChunkHeaderType consists solely of integer atomics for which
        // all-zeroes is a valid bit pattern.
        let header: ChunkHeaderType = unsafe { std::mem::zeroed() };
        assert!(!header.is_watchdog_invalidated(Ordering::SeqCst));

        header.set_watchdog_invalidated(true, Ordering::SeqCst);
        assert_eq!(header.watchdog_invalidated.load(Ordering::SeqCst), 1);
        assert!(header.is_watchdog_invalidated(Ordering::SeqCst));

        header.set_watchdog_invalidated(false, Ordering::SeqCst);
        assert_eq!(header.watchdog_invalidated.load(Ordering::SeqCst), 0);
        assert!(!header.is_watchdog_invalidated(Ordering::SeqCst));

        // Simulate a peer writing a non-0/1 byte into shared memory.
        header.watchdog_invalidated.store(2, Ordering::SeqCst);
        assert!(header.is_watchdog_invalidated(Ordering::SeqCst));

        header.watchdog_invalidated.store(u8::MAX, Ordering::SeqCst);
        assert!(header.is_watchdog_invalidated(Ordering::SeqCst));
    }
}
