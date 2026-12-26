//! Bounded drop-oldest RAM ring buffer with explicit memory clearing
//! for Invariant 2 (no latency accumulation) and Invariant 4 (ephemeral privacy).

use std::collections::VecDeque;

/// Fixed-capacity FIFO buffer that evicts the oldest entry on push.
#[derive(Debug)]
pub struct RingBuffer<T> {
    inner: VecDeque<T>,
    capacity: usize,
    evicted_count: u64,
}

impl<T> RingBuffer<T> {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            inner: VecDeque::with_capacity(cap),
            capacity: cap,
            evicted_count: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn evicted_count(&self) -> u64 {
        self.evicted_count
    }

    /// Inserts an item, dropping and returning the oldest item if full.
    pub fn push_overwrite(&mut self, item: T) -> Option<T> {
        let evicted = if self.inner.len() >= self.capacity {
            self.evicted_count += 1;
            self.inner.pop_front()
        } else {
            None
        };
        self.inner.push_back(item);
        evicted
    }

    pub fn pop_oldest(&mut self) -> Option<T> {
        self.inner.pop_front()
    }

    pub fn latest(&self) -> Option<&T> {
        self.inner.back()
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }
}

/// Drop-oldest RAM-only byte buffer with zeroization on wipe.
#[derive(Debug)]
pub struct EphemeralFrameRing {
    inner: VecDeque<Vec<u8>>,
    capacity: usize,
    evicted_count: u64,
}

impl EphemeralFrameRing {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.clamp(1, 4);
        Self {
            inner: VecDeque::with_capacity(cap),
            capacity: cap,
            evicted_count: 0,
        }
    }

    pub fn push_frame(&mut self, frame: Vec<u8>) {
        if self.inner.len() >= self.capacity {
            if let Some(mut old) = self.inner.pop_front() {
                zeroize_slice(&mut old);
            }
            self.evicted_count += 1;
        }
        self.inner.push_back(frame);
    }

    pub fn latest(&self) -> Option<&[u8]> {
        self.inner.back().map(Vec::as_slice)
    }

    pub fn pop_latest_and_drain(&mut self) -> Option<Vec<u8>> {
        let latest = self.inner.pop_back();
        self.wipe();
        latest
    }

    pub fn evicted_count(&self) -> u64 {
        self.evicted_count
    }

    pub fn wipe(&mut self) {
        for mut buf in self.inner.drain(..) {
            zeroize_slice(&mut buf);
        }
    }
}

impl Drop for EphemeralFrameRing {
    fn drop(&mut self) {
        self.wipe();
    }
}

fn zeroize_slice(buf: &mut [u8]) {
    use zeroize::Zeroize;
    buf.zeroize();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_oldest_never_exceeds_capacity() {
        let mut ring = RingBuffer::new(3);
        for i in 0..10 {
            ring.push_overwrite(i);
            assert!(ring.len() <= 3);
        }
        assert_eq!(ring.evicted_count(), 7);
        assert_eq!(ring.pop_oldest(), Some(7));
        assert_eq!(ring.pop_oldest(), Some(8));
        assert_eq!(ring.pop_oldest(), Some(9));
        assert_eq!(ring.pop_oldest(), None);
    }
}
