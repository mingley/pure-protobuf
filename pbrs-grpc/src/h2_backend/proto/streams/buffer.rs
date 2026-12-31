/// Buffers frames for multiple streams.
#[derive(Debug)]
pub struct Buffer<T> {
    slab: FrameSlab<Slot<T>>,
}

/// A sequence of frames in a `Buffer`
#[derive(Debug)]
pub struct Deque {
    indices: Option<Indices>,
}

/// Tracks the head & tail for a sequence of frames in a `Buffer`.
#[derive(Debug, Default, Copy, Clone)]
struct Indices {
    head: usize,
    tail: usize,
}

#[derive(Debug)]
struct Slot<T> {
    value: T,
    next: Option<usize>,
}

/// All stream queues share one free list. The next vacant index equals
/// `entries.len()` when every slot is occupied.
#[derive(Debug)]
struct FrameSlab<T> {
    entries: Vec<Entry<T>>,
    next: usize,
    len: usize,
}

#[derive(Debug)]
enum Entry<T> {
    Vacant(usize),
    Occupied(T),
}

impl<T> FrameSlab<T> {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            next: 0,
            len: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline(always)]
    fn insert(&mut self, val: T) -> usize {
        let key = self.next;
        self.len += 1;
        let Some(entry) = self.entries.get_mut(key) else {
            self.insert_new(key, val);
            return key;
        };
        let Entry::Vacant(next) = entry else {
            broken_frame_slab()
        };
        self.next = *next;
        *entry = Entry::Occupied(val);
        key
    }

    #[cold]
    #[inline(never)]
    fn insert_new(&mut self, key: usize, val: T) {
        if key != self.entries.len() {
            broken_frame_slab();
        }
        self.entries.push(Entry::Occupied(val));
        self.next = key + 1;
    }

    fn get(&self, key: usize) -> Option<&T> {
        match self.entries.get(key) {
            Some(Entry::Occupied(val)) => Some(val),
            _ => None,
        }
    }

    #[inline(always)]
    fn remove(&mut self, key: usize) -> T {
        let Some(entry) = self.entries.get_mut(key) else {
            broken_frame_slab()
        };
        let Entry::Occupied(value) = std::mem::replace(entry, Entry::Vacant(self.next)) else {
            broken_frame_slab()
        };
        self.len -= 1;
        self.next = key;
        value
    }
}

impl<T> std::ops::Index<usize> for FrameSlab<T> {
    type Output = T;

    fn index(&self, key: usize) -> &T {
        match self.entries.get(key) {
            Some(Entry::Occupied(val)) => val,
            _ => broken_frame_slab(),
        }
    }
}

impl<T> std::ops::IndexMut<usize> for FrameSlab<T> {
    fn index_mut(&mut self, key: usize) -> &mut T {
        match self.entries.get_mut(key) {
            Some(Entry::Occupied(val)) => val,
            _ => broken_frame_slab(),
        }
    }
}

#[cold]
#[inline(never)]
fn broken_frame_slab() -> ! {
    panic!("http2 frame slab is corrupt");
}

impl<T> Buffer<T> {
    pub fn new() -> Self {
        Buffer {
            slab: FrameSlab::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.slab.is_empty()
    }

    /// Frames held for every stream sharing this buffer.
    pub fn len(&self) -> usize {
        self.slab.len
    }
}

impl Deque {
    pub fn new() -> Self {
        Deque { indices: None }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_none()
    }

    /// The front value, if the queue is non-empty.
    ///
    /// Callers that only need the kind of the next frame use this so a
    /// rejected front is not removed and inserted again.
    pub fn front<'a, T>(&self, buf: &'a Buffer<T>) -> Option<&'a T> {
        let idxs = self.indices?;
        buf.slab.get(idxs.head).map(|slot| &slot.value)
    }

    #[inline(always)]
    pub fn push_back<T>(&mut self, buf: &mut Buffer<T>, value: T) {
        let key = buf.slab.insert(Slot { value, next: None });

        match self.indices {
            Some(ref mut idxs) => {
                buf.slab[idxs.tail].next = Some(key);
                idxs.tail = key;
            }
            None => {
                self.indices = Some(Indices {
                    head: key,
                    tail: key,
                });
            }
        }
    }

    pub fn push_front<T>(&mut self, buf: &mut Buffer<T>, value: T) {
        let key = buf.slab.insert(Slot { value, next: None });

        match self.indices {
            Some(ref mut idxs) => {
                buf.slab[key].next = Some(idxs.head);
                idxs.head = key;
            }
            None => {
                self.indices = Some(Indices {
                    head: key,
                    tail: key,
                });
            }
        }
    }

    #[inline]
    pub fn pop_front<T>(&mut self, buf: &mut Buffer<T>) -> Option<T> {
        let Some(mut idxs) = self.indices else {
            return None;
        };
        let Slot { value, next } = buf.slab.remove(idxs.head);

        if idxs.head == idxs.tail {
            if next.is_some() {
                broken_frame_deque();
            }
            self.indices = None;
        } else {
            let Some(head) = next else {
                broken_frame_deque();
            };
            idxs.head = head;
            self.indices = Some(idxs);
        }

        Some(value)
    }
}

#[cold]
#[inline(never)]
fn broken_frame_deque() -> ! {
    panic!("http2 stream frame deque is corrupt");
}

#[cfg(test)]
mod tests {
    use super::{Buffer, Deque};
    use std::cell::Cell;

    #[test]
    fn reusing_slots_keeps_each_frame_alive_until_its_owner_drops() {
        struct Frame<'a>(usize, &'a Cell<u8>);

        impl Drop for Frame<'_> {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }

        let drops = [const { Cell::new(0) }; 5];
        let frame = |id: usize| Frame(id, &drops[id]);
        let mut buffer = Buffer::new();
        let mut first = Deque::new();
        let mut second = Deque::new();
        first.push_back(&mut buffer, frame(0));
        second.push_back(&mut buffer, frame(1));
        first.push_back(&mut buffer, frame(2));

        // Reuse a popped slot on the other stream while its owner is held.
        let held = first.pop_front(&mut buffer);
        second.push_back(&mut buffer, frame(3));
        assert_eq!(second.pop_front(&mut buffer).map(|f| f.0), Some(1));
        first.push_front(&mut buffer, frame(4));
        assert_eq!(buffer.slab.entries.len(), 3);
        assert_eq!(held.as_ref().map(|f| f.0), Some(0));
        assert_eq!(first.pop_front(&mut buffer).map(|f| f.0), Some(4));
        assert_eq!(second.pop_front(&mut buffer).map(|f| f.0), Some(3));
        assert_eq!(drops.each_ref().map(Cell::get), [0, 1, 0, 1, 1]);

        drop(buffer);
        assert_eq!(drops.each_ref().map(Cell::get), [0, 1, 1, 1, 1]);
        drop(held);
        assert_eq!(drops.each_ref().map(Cell::get), [1; 5]);
    }
}
