#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use super::collection::take;
use crate::string::ProtoString;
use std::fmt::Debug;

use super::{
    Arena, FieldKind, KernelCodec, RawMap, kernel_collection_value_to_view, release_bytes,
    retain_bytes,
};

#[derive(Clone, Copy, Debug)]
pub struct InnerMapMut<'msg> {
    pub raw: RawMap,
    pub arena: &'msg Arena,
}

impl<'msg> InnerMapMut<'msg> {
    pub fn new(raw: RawMap, arena: &'msg Arena) -> Self {
        Self { raw, arena }
    }
}

pub fn empty_map<K: crate::map::MapKey, V: crate::map::MapValue>()
-> crate::map::MapView<'static, K, V> {
    crate::map::MapView::from_slice(&[])
}

pub(crate) fn kernel_key_bytes<K: 'static>(key: K) -> Vec<u8> {
    let key: &mut dyn std::any::Any = &mut Some(key);
    if let Some(k) = take::<ProtoString>(key) {
        k.into_vec()
    } else if let Some(k) = take::<i32>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<i64>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<u32>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<u64>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<bool>(key) {
        vec![k as u8]
    } else {
        Vec::new()
    }
}

pub(crate) fn kernel_map_len(raw: RawMap) -> usize {
    unsafe {
        let e = (*raw).entries.borrow();
        let mut n = 0;
        for (i, (k, _)) in e.iter().enumerate() {
            if e[i + 1..].iter().all(|(k2, _)| k2 != k) {
                n += 1;
            }
        }
        n
    }
}

pub(crate) fn kernel_map_insert<K: 'static, V: 'static>(
    raw: RawMap,
    key: K,
    value: V,
    arena: Option<&Arena>,
    kernel_codec: Option<KernelCodec<'_, V>>,
) -> bool {
    let kb = kernel_key_bytes(key);
    // SAFETY: the map mutator retains its arena throughout insertion.
    let map = unsafe { &*raw };
    let fk = super::collection::store(
        value,
        kernel_codec,
        arena,
        || map.owner(),
        |bytes| FieldKind::Bytes(retain_bytes(&map.strs, bytes)),
    );
    {
        let mut entries = map.entries.borrow_mut();
        if let Some(e) = entries.iter_mut().rev().find(|(k, _)| *k == kb) {
            let old = std::mem::replace(&mut e.1, fk);
            drop(entries);
            kernel_map_release_value(raw, old);
            false
        } else {
            entries.push((kb, fk));
            true
        }
    }
}

pub(crate) fn kernel_map_release_value(raw: RawMap, kind: FieldKind) {
    // SAFETY: callers hold a live arena-owned raw map while replacing or removing its entry.
    unsafe { release_bytes(&(*raw).strs, kind) };
}

pub(crate) unsafe fn kernel_map_get_bytes<'msg, V>(
    raw: RawMap,
    kb: &[u8],
    kernel_codec: Option<KernelCodec<'_, V>>,
) -> Option<crate::proxied::View<'msg, V>>
where
    V: crate::proxied::Proxied + 'static,
{
    unsafe {
        let entries = (*raw).entries.borrow();
        let fk = entries
            .iter()
            .rev()
            .find(|(k, _)| k == kb)
            .map(|(_, v)| *v)?;
        kernel_collection_value_to_view::<V>(fk, kernel_codec)
    }
}
