//! Maps whose types only the table knows. The contract is that of
//! [`map`](super), with `f` or `shape` in place of `K` and `V`.
use super::*;

/// The entries of a map as places in memory. A key is at the start of its entry
/// and the value at [`Entries::value`].
#[derive(Clone)]
pub struct Entries<'a> {
    list: List,
    width: usize,
    value: usize,
    i: usize,
    left: usize,
    hidden: *const u64,
    map: PhantomData<&'a u8>,
}
// SAFETY: shared entries that nobody changes for `'a`.
unsafe impl Send for Entries<'_> {}
// SAFETY: as above.
unsafe impl Sync for Entries<'_> {}
impl Entries<'_> {
    /// Bytes from an entry to its value.
    #[inline(always)]
    pub fn value(&self) -> usize {
        self.value
    }
}
impl Iterator for Entries<'_> {
    type Item = *const u8;
    #[inline(always)]
    fn next(&mut self) -> Option<*const u8> {
        self.left = self.left.checked_sub(1)?;
        // SAFETY: at least one entry that is not hidden follows.
        unsafe {
            while is_hidden(self.hidden, self.i) {
                self.i += 1;
            }
            let entry = self.list.ptr.add(self.i * self.width);
            self.i += 1;
            Some(entry)
        }
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
impl ExactSizeIterator for Entries<'_> {}

/// The caller chooses `'a`: the map does not change for that long. Builds the
/// index of a large map, which knows repeated keys.
#[inline]
pub unsafe fn entries<'a>(list: List, f: &Field) -> Entries<'a> {
    // SAFETY: by the contract.
    unsafe {
        let shape = Shape::of(f);
        let mut entries = Entries {
            list,
            width: shape.width,
            value: shape.offset,
            i: 0,
            left: list.len as usize,
            hidden: ptr::null(),
            map: PhantomData,
        };
        if entries.left > SMALL {
            let index = with_key!(shape.key.kind, K => ready::<K>(list, shape.width));
            entries.hidden = (*index).hidden;
            entries.left -= (*index).hidden_len as usize;
        }
        entries
    }
}

/// The entry whose key equals the one at `key`, which is stored in the same way.
pub unsafe fn lookup(list: List, f: &Field, key: *const u8) -> Option<*const u8> {
    // SAFETY: by the contract.
    unsafe {
        let shape = Shape::of(f);
        let width = shape.width;
        let i = with_key!(shape.key.kind, K => {
            let q = (*key.cast::<K>()).query();
            if list.len as usize <= SMALL {
                find_small::<K>(list, width, q)
            } else {
                find_large::<K>(ready::<K>(list, width), list, width, q).map(|found| found.0)
            }
        });
        i.map(|i| list.ptr.add(i * width).cast_const())
    }
}

/// Moves all entries of `from` to `list`. Their memory was joined to `h`, and
/// `from` is not used again. Entries with a known key replace the old value.
pub unsafe fn append(h: *mut Header, list: *mut List, from: List, f: &Field) {
    macro_rules! with_value {
        ($shape:expr, $V:ident => $e:expr) => {
            match $shape.value.kind {
                Kind::Str | Kind::Bytes => {
                    type $V = Str;
                    $e
                }
                Kind::Msg | Kind::Group => {
                    type $V = *mut Node;
                    $e
                }
                kind if kind.width() == 1 => {
                    type $V = u8;
                    $e
                }
                kind if kind.width() == 4 => {
                    type $V = u32;
                    $e
                }
                _ => {
                    type $V = u64;
                    $e
                }
            }
        };
    }
    // SAFETY: by the contract. Moved values keep their memory. The old map
    // leaves its entries, its index and its keys behind.
    unsafe {
        let shape = Shape::of(f);
        if from.ptr.is_null() {
            return;
        }
        if (*list).len == 0 {
            if !(*list).ptr.is_null() {
                Header::waste(h, shape.space((*list).cap as usize));
            }
            *list = from;
            return;
        }
        with_key!(shape.key.kind, K => with_value!(shape, V => {
            let entries = iter::<K, V>(from);
            reserve::<K, V>(h, list, entries.len());
            for entry in entries {
                insert::<K, V>(h, list, entry.key.query(), entry.value, f);
                Header::waste(h, entry.key.space());
            }
        }));
        let index = index(from);
        if !index.is_null() {
            Header::waste(h, Index::bytes(index));
        }
        Header::waste(h, shape.space(from.cap as usize));
    }
}
