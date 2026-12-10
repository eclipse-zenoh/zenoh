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
use zenoh_buffers::{
    reader::{HasReader, Reader, SiphonableReader},
    writer::{BacktrackableWriter, HasWriter, Writer},
    BBuf, ZBuf, ZSlice,
};

const BYTES: usize = 18;

const WBS0: u8 = 0;
const WBS1: u8 = 1;
const WBS2: [u8; 4] = [2, 3, 4, 5];
const WBS3: [u8; 4] = [6, 7, 8, 9];
const WBS4: [u8; 4] = [10, 11, 12, 13];
const WBS5: [u8; 4] = [14, 15, 16, 17];
const WBSN: [u8; 4] = [u8::MAX, u8::MAX, u8::MAX, u8::MAX];

macro_rules! run_write {
    ($buffer:expr) => {
        println!(">>> Write");
        #[allow(unused_mut)]
        let mut writer = $buffer.writer();

        writer.write_u8(WBS0).unwrap();
        writer.write_u8(WBS1).unwrap();

        let w = writer.write(&WBS2).unwrap();
        assert_eq!(4, w.get());

        writer.write_exact(&WBS3).unwrap();

        let mark = writer.mark();
        writer.write_exact(&WBSN).unwrap();
        writer.rewind(mark);

        writer.write_exact(&WBS4).unwrap();

        // SAFETY: callback returns the length of the buffer, which is guaranteed to be 4.
        unsafe {
            writer.with_slot(4, |mut buffer| {
                let w = buffer.write(&WBS5).unwrap();
                assert_eq!(4, w.get());
                w.get()
            })
        }
        .unwrap();
    };
}

macro_rules! run_read {
    ($buffer:expr) => {
        println!(">>> Read");
        #[allow(unused_mut)]
        let mut reader = $buffer.reader();

        let b = reader.read_u8().unwrap();
        assert_eq!(WBS0, b);
        assert_eq!(BYTES - 1, reader.remaining());
        let b = reader.read_u8().unwrap();
        assert_eq!(WBS1, b);
        assert_eq!(BYTES - 2, reader.remaining());

        let mut rbs: [u8; 4] = [0, 0, 0, 0];
        let r = reader.read(&mut rbs).unwrap();
        assert_eq!(4, r.get());
        assert_eq!(BYTES - 6, reader.remaining());
        assert_eq!(WBS2, rbs);

        reader.read_exact(&mut rbs).unwrap();
        assert_eq!(BYTES - 10, reader.remaining());
        assert_eq!(WBS3, rbs);

        reader.read_exact(&mut rbs).unwrap();
        assert_eq!(BYTES - 14, reader.remaining());
        assert_eq!(WBS4, rbs);

        reader.read_exact(&mut rbs).unwrap();
        assert_eq!(BYTES - 18, reader.remaining());
        assert_eq!(WBS5, rbs);

        assert!(reader.read(&mut rbs).is_err());
        assert!(reader.read_u8().is_err());
        assert!(reader.read_exact(&mut rbs).is_err());
    };
}

macro_rules! run_empty {
    ($buffer:expr) => {
        let mut s = [0u8; 64];

        println!(">>> Read empty");
        #[allow(unused_mut)]
        let mut reader = $buffer.reader();
        assert!(reader.read_u8().is_err());
        assert!(reader.read(&mut s).is_err());
        assert!(reader.read_exact(&mut s).is_err());
    };
}

macro_rules! run_bound {
    ($buffer:expr, $capacity:expr) => {
        println!(">>> Write bound");
        let writer = $buffer.writer();

        for i in 0..$capacity {
            writer.write_u8(i as u8).unwrap();
        }
        assert!(writer.write_u8(0).is_err());

        println!(">>> Read bound");
        let mut reader = $buffer.reader();

        for i in 0..$capacity {
            let j = reader.read_u8().unwrap();
            assert_eq!(i as u8, j);
        }
        assert!(reader.read_u8().is_err());
    };
}

macro_rules! run_siphon {
    ($from:expr, $fcap:expr, $into:expr, $icap:expr) => {
        println!(">>> Write siphon");
        #[allow(unused_mut)]
        let mut writer = $from.writer();
        for i in 0..$fcap {
            writer.write_u8(i as u8).unwrap();
        }

        println!(">>> Read siphon");
        let mut reader = $from.reader();

        let mut read = 0;
        while read < $fcap {
            $into.clear();

            let mut writer = $into.writer();
            let written = reader.siphon(&mut writer).unwrap();

            let mut reader = $into.reader();
            for i in read..read + written.get() {
                let j = reader.read_u8().unwrap();
                assert_eq!(i as u8, j);
            }
            assert!(reader.read_u8().is_err());

            read += written.get();
        }
        assert_eq!(read, $fcap);
    };
}

#[test]
fn buffer_slice() {
    println!("Buffer Slice");
    let mut sbuf = [0u8; BYTES];
    run_write!(sbuf.as_mut());
    run_read!(sbuf.as_mut());
}

#[test]
fn buffer_vec() {
    println!("Buffer Vec");
    let mut vbuf = vec![];
    run_empty!(vbuf);
    run_write!(&mut vbuf);
    run_read!(&vbuf);
}

#[test]
fn buffer_bbuf() {
    println!("Buffer BBuf");
    let capacity = 1 + u8::MAX as usize;
    let mut bbuf = BBuf::with_capacity(capacity);
    run_empty!(bbuf);
    run_write!(bbuf);
    run_read!(bbuf);

    bbuf.clear();

    run_bound!(bbuf, capacity);
}

#[test]
fn buffer_zbuf() {
    println!("Buffer ZBuf");
    let mut zbuf = ZBuf::empty();
    run_empty!(zbuf);
    run_write!(zbuf);
    run_read!(zbuf);

    let zbuf = ZBuf::from(vec![]);
    run_empty!(zbuf);
}

#[test]
fn buffer_zslice() {
    println!("Buffer ZSlice");
    let mut vbuf = vec![];
    run_write!(&mut vbuf);

    let mut zslice = ZSlice::from(vbuf);
    run_read!(zslice);

    let mut zslice = ZSlice::from(vec![]);
    run_empty!(zslice);
}

#[test]
fn read_zslice_oversized_length_fails_without_consuming() {
    // This test targets the reader-layer contract directly.
    // In real packet decoding, a length is first decoded from the wire and then
    // passed into `read_zslice(len)`. Here we inject the oversized `len`
    // directly to verify the readers reject it before trying to allocate.
    let bytes = [1_u8];

    let mut slice_reader = bytes.as_slice().reader();
    assert!(slice_reader.read_zslice(2).is_err());
    assert_eq!(slice_reader.remaining(), 1);

    let mut zslice_reader = ZSlice::from(bytes.to_vec());
    assert!(zslice_reader.read_zslice(2).is_err());
    assert_eq!(zslice_reader.remaining(), 1);

    let mut zbuf = ZBuf::empty();
    zbuf.push_zslice(bytes.to_vec().into());
    let mut zbuf_reader = zbuf.reader();
    assert!(zbuf_reader.read_zslice(2).is_err());
    assert_eq!(zbuf_reader.remaining(), 1);
}

#[test]
fn buffer_siphon() {
    let capacity = 1 + u8::MAX as usize;

    println!("Buffer Siphon BBuf({capacity}) -> BBuf({capacity})");
    let mut bbuf1 = BBuf::with_capacity(capacity);
    let mut bbuf2 = BBuf::with_capacity(capacity);
    run_siphon!(bbuf1, capacity, bbuf2, capacity);

    println!("Buffer Siphon ZBuf({capacity}) -> ZBuf({capacity})");
    let mut zbuf1 = ZBuf::empty();
    let mut zbuf2 = ZBuf::empty();
    run_siphon!(zbuf1, capacity, zbuf2, capacity);

    println!("Buffer Siphon ZBuf({capacity}) -> BBuf({capacity})");
    let mut zbuf1 = ZBuf::empty();
    let mut bbuf1 = BBuf::with_capacity(capacity);
    run_siphon!(zbuf1, capacity, bbuf1, capacity);

    let capacity2 = 1 + capacity / 2;
    println!("Buffer Siphon BBuf({capacity}) -> BBuf({capacity2})");
    let mut bbuf1 = BBuf::with_capacity(capacity);
    let mut bbuf2 = BBuf::with_capacity(capacity2);
    run_siphon!(bbuf1, capacity, bbuf2, capacity2);

    println!("Buffer Siphon ZBuf({capacity}) -> BBuf({capacity2})");
    let mut zbuf1 = ZBuf::empty();
    let mut bbuf1 = BBuf::with_capacity(capacity2);
    run_siphon!(zbuf1, capacity, bbuf1, capacity2);
}

#[test]
fn bbuf_rewind_rejects_out_of_bounds_mark() {
    let mut bbuf = BBuf::with_capacity(8);
    bbuf.write_exact(&[1, 2, 3]).unwrap();

    assert!(!bbuf.rewind(8));
    assert!(!bbuf.rewind(usize::MAX));
    assert_eq!(bbuf.as_slice(), &[1, 2, 3]);

    assert!(bbuf.rewind(2));
    assert_eq!(bbuf.as_slice(), &[1, 2]);
}

#[test]
fn slice_writer_mark_and_rewind_bounds() {
    let mut buf = [0u8; 8];
    let mut writer = buf.as_mut_slice().writer();

    writer.write_exact(&[1, 2, 3]).unwrap();
    let mark = writer.mark();
    writer.write_exact(&[4, 5]).unwrap();

    assert!(!writer.rewind(6));
    assert!(!writer.rewind(usize::MAX));
    assert!(writer.rewind(mark));

    writer.write_exact(&[9, 8]).unwrap();
    assert_eq!(buf, [1, 2, 3, 9, 8, 0, 0, 0]);
}

#[test]
fn zbuf_writer_mark_rewind_across_slices_and_invalid_marks() {
    use zenoh_buffers::buffer::SplitBuffer;

    // Rewind across a shared ZSlice back into an earlier writable tail slice.
    let shared = ZSlice::from(vec![10, 11, 12]);
    let mut zbuf = ZBuf::empty();
    let mut writer = zbuf.writer();
    writer.write_exact(&[1, 2]).unwrap();
    let mark = writer.mark();
    writer.write_exact(&[3, 4]).unwrap();
    writer.write_zslice(&shared).unwrap();
    writer.write_exact(&[5, 6]).unwrap();

    assert!(writer.rewind(mark));
    writer.write_exact(&[7, 8]).unwrap();
    assert_eq!(zbuf.contiguous().as_ref(), &[1, 2, 7, 8]);

    // Shared ZSlice becoming uniquely owned before mark/rewind must preserve its bytes.
    let mut zbuf = ZBuf::empty();
    let mut writer = zbuf.writer();
    {
        let tmp = ZSlice::from(vec![1, 2, 3]);
        writer.write_zslice(&tmp).unwrap();
    }
    let mark = writer.mark();
    writer.write_u8(4).unwrap();
    assert!(writer.rewind(mark));
    assert_eq!(zbuf.contiguous().as_ref(), &[1, 2, 3]);

    // Foreign mark with byte < slice.start must be rejected instead of creating start > end.
    let mut other = ZBuf::from(vec![0u8; 1]);
    let mut other_writer = other.writer();
    let foreign_low_byte_mark = other_writer.mark();

    let mut larger = ZBuf::empty();
    larger.push_zslice(vec![0u8; 1].into());
    larger.push_zslice(vec![0u8; 1].into());
    let mut larger_writer = larger.writer();
    let foreign_high_slice_mark = larger_writer.mark();

    let subslice = ZSlice::from(vec![0, 1, 2, 3]).subslice(2..4).unwrap();
    let mut zbuf = ZBuf::from(subslice);
    let mut writer = zbuf.writer();
    assert!(!writer.rewind(foreign_low_byte_mark));
    assert!(!writer.rewind(foreign_high_slice_mark));
    assert_eq!(zbuf.contiguous().as_ref(), &[2, 3]);

    // Multi-slice read_zslice reads all bytes without uninitialized memory.
    let mut multi = ZBuf::empty();
    multi.push_zslice(vec![1, 2].into());
    multi.push_zslice(vec![3, 4, 5].into());
    let mut reader = multi.reader();
    let combined = reader.read_zslice(4).unwrap();
    assert_eq!(combined.as_slice(), &[1, 2, 3, 4]);
    assert_eq!(reader.read_u8().unwrap(), 5);
}

#[test]
fn zbuf_reader_rewind_rejects_invalid_mark() {
    use zenoh_buffers::reader::BacktrackableReader;

    let mut big = ZBuf::empty();
    big.push_zslice(vec![1, 2, 3, 4, 5, 6].into());
    big.push_zslice(vec![7, 8, 9, 10].into());
    let mut big_reader = big.reader();
    let mut tmp = [0u8; 5];
    big_reader.read_exact(&mut tmp).unwrap();
    let oob_byte_mark = big_reader.mark(); // slice 0, byte 5
    big_reader.read_exact(&mut tmp).unwrap();
    let oob_slice_mark = big_reader.mark(); // slice 2, byte 0

    let small = ZBuf::from(vec![42u8, 43]);
    let mut small_reader = small.reader();
    assert!(!small_reader.rewind(oob_byte_mark));
    assert!(!small_reader.rewind(oob_slice_mark));
    assert_eq!(small_reader.remaining(), 2);
    assert_eq!(small_reader.read_u8().unwrap(), 42);
}

#[test]
fn split_buffer_contiguous_handles_dishonest_exact_size_iterator() {
    use zenoh_buffers::buffer::{Buffer, SplitBuffer};

    struct LyingIter<'a>(std::marker::PhantomData<&'a [u8]>);
    impl<'a> Iterator for LyingIter<'a> {
        type Item = &'a [u8];
        fn next(&mut self) -> Option<Self::Item> {
            None
        }
        fn size_hint(&self) -> (usize, Option<usize>) {
            (1, Some(1))
        }
    }
    impl ExactSizeIterator for LyingIter<'_> {}

    struct LyingBuf;
    impl Buffer for LyingBuf {
        fn len(&self) -> usize {
            0
        }
    }
    impl SplitBuffer for LyingBuf {
        type Slices<'a> = LyingIter<'a>;
        fn slices(&self) -> Self::Slices<'_> {
            LyingIter(std::marker::PhantomData)
        }
    }

    assert_eq!(LyingBuf.contiguous().as_ref(), b"");
}

#[test]
#[should_panic]
fn zslice_as_slice_panics_on_shrinking_buffer() {
    use std::{
        any::Any,
        sync::atomic::{AtomicBool, Ordering},
    };

    use zenoh_buffers::ZSliceBuffer;

    #[derive(Debug)]
    struct ShrinkingBuf(AtomicBool);

    impl ZSliceBuffer for ShrinkingBuf {
        fn as_slice(&self) -> &[u8] {
            if self.0.swap(true, Ordering::SeqCst) {
                &[]
            } else {
                &[1, 2, 3, 4]
            }
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    }

    let zslice = ZSlice::from(ShrinkingBuf(AtomicBool::new(false)));
    let _ = zslice.as_slice();
}

struct OversizedWriter;

impl Writer for OversizedWriter {
    fn write(
        &mut self,
        _bytes: &[u8],
    ) -> Result<std::num::NonZeroUsize, zenoh_buffers::writer::DidntWrite> {
        Ok(std::num::NonZeroUsize::new(100).unwrap())
    }
    fn write_exact(&mut self, _bytes: &[u8]) -> Result<(), zenoh_buffers::writer::DidntWrite> {
        Ok(())
    }
    fn remaining(&self) -> usize {
        usize::MAX
    }
    unsafe fn with_slot<F>(
        &mut self,
        _len: usize,
        _write: F,
    ) -> Result<std::num::NonZeroUsize, zenoh_buffers::writer::DidntWrite>
    where
        F: FnOnce(&mut [u8]) -> usize,
    {
        Err(zenoh_buffers::writer::DidntWrite)
    }
}

#[test]
#[should_panic]
fn slice_siphon_panics_on_oversized_writer_return() {
    let mut reader: &[u8] = &[1, 2, 3, 4];
    let _ = reader.siphon(&mut OversizedWriter);
}

#[test]
#[should_panic]
fn zbuf_siphon_panics_on_oversized_writer_return() {
    let zbuf = ZBuf::from(vec![1, 2, 3, 4]);
    let mut reader = zbuf.reader();
    let _ = reader.siphon(&mut OversizedWriter);
}

#[test]
fn vec_uninit_and_with_slot_initialize_memory() {
    let v = zenoh_buffers::vec::uninit(16);
    assert_eq!(v, vec![0u8; 16]);

    let mut out = Vec::new();
    // SAFETY: callback returns written length (2) <= requested slot length (4).
    let written = unsafe {
        out.with_slot(4, |slot| {
            // Reading the slot slice must be sound (initialized bytes).
            assert_eq!(slot, &[0, 0, 0, 0]);
            slot[0] = 0xAA;
            slot[1] = 0xBB;
            2
        })
    }
    .unwrap();
    assert_eq!(written.get(), 2);
    assert_eq!(out, vec![0xAA, 0xBB]);
}
