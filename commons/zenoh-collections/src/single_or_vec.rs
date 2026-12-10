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

use alloc::vec;
#[cfg(not(feature = "std"))]
use alloc::vec::Vec;
use core::{
    cmp::PartialEq,
    fmt, iter, mem,
    ops::{Index, IndexMut, RangeBounds},
    slice,
};

#[derive(Clone, Eq)]
enum SingleOrVecInner<T> {
    Single(T),
    Vec(Vec<T>),
}

impl<T> SingleOrVecInner<T> {
    const fn empty() -> Self {
        SingleOrVecInner::Vec(Vec::new())
    }

    #[inline(always)]
    fn push(&mut self, value: T) {
        match self {
            SingleOrVecInner::Vec(vec) if vec.capacity() == 0 => *self = Self::Single(value),
            SingleOrVecInner::Single(_) => {
                if let SingleOrVecInner::Single(first) =
                    mem::replace(self, SingleOrVecInner::Vec(Vec::new()))
                {
                    *self = Self::Vec(vec![first, value]);
                }
            }
            SingleOrVecInner::Vec(vec) => vec.push(value),
        }
    }
}

impl<T> PartialEq for SingleOrVecInner<T>
where
    T: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.as_ref() == other.as_ref()
    }
}

impl<T> Default for SingleOrVecInner<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> AsRef<[T]> for SingleOrVecInner<T> {
    #[inline(always)]
    fn as_ref(&self) -> &[T] {
        match self {
            SingleOrVecInner::Single(t) => slice::from_ref(t),
            SingleOrVecInner::Vec(t) => t,
        }
    }
}

impl<T> AsMut<[T]> for SingleOrVecInner<T> {
    fn as_mut(&mut self) -> &mut [T] {
        match self {
            SingleOrVecInner::Single(t) => slice::from_mut(t),
            SingleOrVecInner::Vec(t) => t,
        }
    }
}

impl<T> fmt::Debug for SingleOrVecInner<T>
where
    T: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.as_ref())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SingleOrVec<T>(SingleOrVecInner<T>);

impl<T> SingleOrVec<T> {
    pub const fn empty() -> Self {
        Self(SingleOrVecInner::empty())
    }

    #[inline(always)]
    pub fn push(&mut self, value: T) {
        self.0.push(value);
    }

    pub fn truncate(&mut self, len: usize) {
        if let SingleOrVecInner::Vec(v) = &mut self.0 {
            v.truncate(len);
        } else if len == 0 {
            self.0 = SingleOrVecInner::Vec(Vec::new());
        }
    }

    pub fn clear(&mut self) {
        self.truncate(0);
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        match &self.0 {
            SingleOrVecInner::Single(_) => 1,
            SingleOrVecInner::Vec(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(&self.0, SingleOrVecInner::Vec(v) if v.is_empty())
    }

    fn vectorize(&mut self) -> &mut Vec<T> {
        if matches!(self.0, SingleOrVecInner::Single(_)) {
            if let SingleOrVecInner::Single(v) =
                mem::replace(&mut self.0, SingleOrVecInner::Vec(Vec::new()))
            {
                self.0 = SingleOrVecInner::Vec(vec![v]);
            }
        }
        match &mut self.0 {
            SingleOrVecInner::Vec(v) => v,
            SingleOrVecInner::Single(_) => unreachable!(),
        }
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        match &self.0 {
            SingleOrVecInner::Single(v) => (index == 0).then_some(v),
            SingleOrVecInner::Vec(v) => v.get(index),
        }
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        match &mut self.0 {
            SingleOrVecInner::Single(v) => (index == 0).then_some(v),
            SingleOrVecInner::Vec(v) => v.get_mut(index),
        }
    }

    pub fn last(&self) -> Option<&T> {
        match &self.0 {
            SingleOrVecInner::Single(v) => Some(v),
            SingleOrVecInner::Vec(v) => v.last(),
        }
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        match &mut self.0 {
            SingleOrVecInner::Single(v) => Some(v),
            SingleOrVecInner::Vec(v) => v.last_mut(),
        }
    }
    pub fn drain<Range: RangeBounds<usize>>(&mut self, range: Range) -> Drain<'_, T> {
        match &mut self.0 {
            this @ SingleOrVecInner::Single(_) if range.contains(&0) => Drain {
                inner: DrainInner::Single(this),
            },
            SingleOrVecInner::Vec(vec) => Drain {
                inner: DrainInner::Vec(vec.drain(range)),
            },
            _ => Drain {
                inner: DrainInner::Done,
            },
        }
    }
    pub fn insert(&mut self, at: usize, value: T) {
        assert!(at <= self.len());
        self.vectorize().insert(at, value);
    }
}

#[derive(Debug)]
enum DrainInner<'a, T> {
    Vec(alloc::vec::Drain<'a, T>),
    Single(&'a mut SingleOrVecInner<T>),
    Done,
}

#[derive(Debug)]
pub struct Drain<'a, T> {
    inner: DrainInner<'a, T>,
}

impl<T> Iterator for Drain<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            DrainInner::Vec(drain) => drain.next(),
            DrainInner::Single(_) => {
                let DrainInner::Single(inner) = mem::replace(&mut self.inner, DrainInner::Done)
                else {
                    unreachable!()
                };
                match mem::replace(inner, SingleOrVecInner::Vec(Vec::new())) {
                    SingleOrVecInner::Single(value) => Some(value),
                    SingleOrVecInner::Vec(_) => None,
                }
            }
            DrainInner::Done => None,
        }
    }
}
impl<T> Drop for Drain<'_, T> {
    fn drop(&mut self) {
        if let DrainInner::Single(_) = self.inner {
            self.next();
        }
    }
}

impl<T> Default for SingleOrVec<T> {
    fn default() -> Self {
        Self(SingleOrVecInner::default())
    }
}

impl<T> AsRef<[T]> for SingleOrVec<T> {
    #[inline(always)]
    fn as_ref(&self) -> &[T] {
        self.0.as_ref()
    }
}

impl<T> AsMut<[T]> for SingleOrVec<T> {
    fn as_mut(&mut self) -> &mut [T] {
        self.0.as_mut()
    }
}

impl<T> fmt::Debug for SingleOrVec<T>
where
    T: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T> IntoIterator for SingleOrVec<T> {
    type Item = T;
    type IntoIter = IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        match self.0 {
            SingleOrVecInner::Single(first) => IntoIter {
                last: Some(first),
                drain: Vec::new().into_iter(),
            },
            SingleOrVecInner::Vec(v) => {
                let mut it = v.into_iter();
                IntoIter {
                    last: it.next_back(),
                    drain: it,
                }
            }
        }
    }
}

impl<T> iter::Extend<T> for SingleOrVec<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for value in iter {
            self.push(value);
        }
    }
}

#[derive(Debug)]
pub struct IntoIter<T> {
    pub drain: alloc::vec::IntoIter<T>,
    pub last: Option<T>,
}

impl<T> Iterator for IntoIter<T> {
    type Item = T;
    fn next(&mut self) -> Option<Self::Item> {
        self.drain.next().or_else(|| self.last.take())
    }
}

impl<T> Index<usize> for SingleOrVec<T> {
    type Output = T;

    fn index(&self, index: usize) -> &Self::Output {
        &self.as_ref()[index]
    }
}

impl<T> IndexMut<usize> for SingleOrVec<T> {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.as_mut()[index]
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, sync::Arc, vec::Vec};
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct DropCounter(Arc<AtomicUsize>);

    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn push_and_insert_transitions() {
        let mut sov = SingleOrVec::empty();
        assert!(sov.is_empty());
        assert_eq!(sov.len(), 0);

        sov.push(String::from("one"));
        assert_eq!(sov.len(), 1);
        assert_eq!(sov.as_ref(), &["one"]);

        // Single -> Vec via push
        sov.push(String::from("two"));
        assert_eq!(sov.len(), 2);
        assert_eq!(sov.as_ref(), &["one", "two"]);

        // Single -> Vec via insert (vectorize)
        let mut sov2 = SingleOrVec::empty();
        sov2.push(String::from("b"));
        sov2.insert(0, String::from("a"));
        sov2.insert(2, String::from("c"));
        assert_eq!(sov2.as_ref(), &["a", "b", "c"]);
    }

    #[test]
    fn drain_single_exhausted_and_dropped_early() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut sov = SingleOrVec::empty();
        sov.push(DropCounter(drops.clone()));

        {
            let mut drain = sov.drain(..);
            let item = drain.next();
            assert!(item.is_some());
            // Repeated calls after exhaustion must return None cleanly.
            assert!(drain.next().is_none());
            assert!(drain.next().is_none());
            drop(item);
        }
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(sov.is_empty());

        // Dropping Drain without iterating must still remove and drop the single item once.
        sov.push(DropCounter(drops.clone()));
        drop(sov.drain(..));
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        assert!(sov.is_empty());

        // Non-matching range leaves Single intact.
        sov.push(DropCounter(drops.clone()));
        assert_eq!(sov.drain(1..).count(), 0);
        assert_eq!(sov.len(), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        drop(sov);
        assert_eq!(drops.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn drain_and_into_iter_vec() {
        let mut sov = SingleOrVec::empty();
        sov.push(String::from("a"));
        sov.push(String::from("b"));
        sov.push(String::from("c"));

        let drained: Vec<_> = sov.drain(1..2).collect();
        assert_eq!(drained, vec![String::from("b")]);
        assert_eq!(sov.as_ref(), &["a", "c"]);

        let collected: Vec<_> = sov.into_iter().collect();
        assert_eq!(collected, vec![String::from("a"), String::from("c")]);
    }
}
