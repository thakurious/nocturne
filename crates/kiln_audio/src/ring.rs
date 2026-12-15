//! Fixed-capacity lock-free single-producer / single-consumer ring buffer.
//!
//! Used to carry commands from the game thread to the audio callback (and sound data back for
//! dropping). Neither side ever allocates, locks or blocks: `push` fails when full, `pop` returns
//! `None` when empty. Informed by the command-at-callback-boundary idea in the SoLoud mixer guide
//! ("apply pending controls at the callback boundary"); the ring itself is textbook.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[repr(align(64))]
struct Padded(AtomicUsize);

struct Inner<T> {
    buf: Box<[UnsafeCell<MaybeUninit<T>>]>,
    mask: usize,
    /// Next slot the consumer will read (written only by the consumer).
    head: Padded,
    /// Next slot the producer will write (written only by the producer).
    tail: Padded,
}

// SAFETY: each slot is accessed by exactly one side at a time; ownership of a slot is handed over
// via the release/acquire pair on `tail` (producer -> consumer) and `head` (consumer -> producer).
unsafe impl<T: Send> Sync for Inner<T> {}
unsafe impl<T: Send> Send for Inner<T> {}

impl<T> Drop for Inner<T> {
    fn drop(&mut self) {
        let mut h = *self.head.0.get_mut();
        let t = *self.tail.0.get_mut();
        while h != t {
            // SAFETY: slots in [head, tail) are initialised and owned by the ring now.
            unsafe { (*self.buf[h & self.mask].get()).assume_init_drop() };
            h = h.wrapping_add(1);
        }
    }
}

pub struct Producer<T> {
    inner: Arc<Inner<T>>,
}
pub struct Consumer<T> {
    inner: Arc<Inner<T>>,
}

/// Create a ring with at least `capacity` slots (rounded up to a power of two).
pub fn channel<T>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let cap = capacity.max(2).next_power_of_two();
    let buf: Vec<UnsafeCell<MaybeUninit<T>>> = (0..cap).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect();
    let inner = Arc::new(Inner {
        buf: buf.into_boxed_slice(),
        mask: cap - 1,
        head: Padded(AtomicUsize::new(0)),
        tail: Padded(AtomicUsize::new(0)),
    });
    (Producer { inner: inner.clone() }, Consumer { inner })
}

impl<T> Producer<T> {
    pub fn capacity(&self) -> usize {
        self.inner.mask + 1
    }
    /// Push a value; returns it back if the ring is full.
    pub fn push(&mut self, v: T) -> Result<(), T> {
        let i = &*self.inner;
        let tail = i.tail.0.load(Ordering::Relaxed);
        let head = i.head.0.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > i.mask {
            return Err(v);
        }
        // SAFETY: the slot at `tail` is empty and only the producer writes it.
        unsafe { (*i.buf[tail & i.mask].get()).write(v) };
        i.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }
    pub fn len(&self) -> usize {
        let i = &*self.inner;
        i.tail.0.load(Ordering::Relaxed).wrapping_sub(i.head.0.load(Ordering::Acquire))
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Consumer<T> {
    pub fn pop(&mut self) -> Option<T> {
        let i = &*self.inner;
        let head = i.head.0.load(Ordering::Relaxed);
        let tail = i.tail.0.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: the slot at `head` was fully written before `tail` was published.
        let v = unsafe { (*i.buf[head & i.mask].get()).assume_init_read() };
        i.head.0.store(head.wrapping_add(1), Ordering::Release);
        Some(v)
    }
    pub fn is_empty(&self) -> bool {
        let i = &*self.inner;
        i.head.0.load(Ordering::Relaxed) == i.tail.0.load(Ordering::Acquire)
    }
}
