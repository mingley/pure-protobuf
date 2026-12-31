//! A generated message by hand, for tests inside this crate. What generated
//! code does with it is tested in `rust_out_shared` and `v4_parity`.

use super::{
    Arena, AssociatedMiniTable, InnerMapMut, InnerRepeatedMut, MiniTablePtr, OwnedMessageInner,
    message_layout,
};
use crate::internal::{EntityType, entity_tag::PrimitiveTag};
use crate::map::MapMut;
use crate::repeated::RepeatedMut;

/// An entry of `map<int32, int32>`.
struct Entry;
// SAFETY: the layout has the two fields of an entry.
unsafe impl AssociatedMiniTable for Entry {
    message_layout! { Entry { hash: 1 >> 31, is: [MAP_ENTRY] }
        1 = V32 [SIGNED];
        2 = V32 [SIGNED];
    }
    fn mini_table() -> MiniTablePtr {
        MiniTablePtr::dangling()
    }
}
/// The type of [`Message`].
pub(crate) struct Sample;
// SAFETY: nothing but `Message` uses the fields.
unsafe impl AssociatedMiniTable for Sample {
    message_layout! { Sample { hash: 1 >> 31, is: [] }
        1 = Msg(Entry) [REPEATED];
        2 = Bytes [REPEATED];
    }
    fn mini_table() -> MiniTablePtr {
        MiniTablePtr::dangling()
    }
}

/// `map<int32, int32> numbers = 1; repeated bytes texts = 2;`
#[derive(Default)]
pub(crate) struct Message(OwnedMessageInner<Sample>);
impl Message {
    pub(crate) fn numbers(&mut self) -> MapMut<'_, i32, i32> {
        let ptr = self.0.ptr_mut();
        let arena: &Arena = self.0.arena();
        // SAFETY: the first field has this type, and `self` is borrowed.
        let map = unsafe { ptr.get_or_create_mutable_map_at_index(0, arena) }.expect("a map");
        let inner = InnerMapMut::new(map, arena);
        // SAFETY: as above.
        unsafe { MapMut::from_inner(crate::internal::Private, inner) }
    }
    pub(crate) fn texts<T>(&mut self) -> RepeatedMut<'_, T>
    where
        T: EntityType<Tag = PrimitiveTag> + 'static,
    {
        assert!(super::collection::is_text::<T>());
        let ptr = self.0.ptr_mut();
        let arena: &Arena = self.0.arena();
        // SAFETY: the second field stores strings, and `self` is borrowed.
        let list = unsafe { ptr.get_or_create_mutable_array_at_index(1, arena) }.expect("a list");
        let inner = InnerRepeatedMut::new(list, arena);
        // SAFETY: as above.
        unsafe { RepeatedMut::from_inner(crate::internal::Private, inner) }
    }
}
