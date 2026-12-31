//! Generated owners, mutable proxies and borrowed views.
//!
//! A fresh parse may keep a verified frame. The first operation that needs
//! slots publishes one arena through OnceLock. Readers may still borrow
//! slices from the frame at that point, so only exclusive access drops it.
//! Once published, the arena is authoritative for subsequent operations.

use super::{
    Arena, ArrayItems, AssociatedMiniTable, Deferred, FieldKind, FieldSlots, MessagePtr,
    MiniTablePtr, MsgData, RawMessage, StringView,
};
use crate::runtime::{
    FieldType,
    canonical::{self, Frame},
    decode,
};
use crate::wire::UnknownFields;
use std::{marker::PhantomData, sync::OnceLock};

#[derive(Debug)]
pub struct OwnedMessageInner<T> {
    state: State,
    _phantom: PhantomData<T>,
}

#[derive(Debug)]
struct State {
    table: MiniTablePtr,
    wire: Option<Frame>,
    root: OnceLock<(MessagePtr<()>, Arena)>,
}

impl<T: AssociatedMiniTable> Default for OwnedMessageInner<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: AssociatedMiniTable> OwnedMessageInner<T> {
    pub fn new() -> Self {
        Self {
            state: State {
                table: T::mini_table(),
                wire: None,
                root: OnceLock::new(),
            },
            _phantom: PhantomData,
        }
    }
}

impl<T> OwnedMessageInner<T> {
    #[doc(hidden)]
    #[inline]
    pub fn try_load_fresh(&mut self, data: &[u8]) -> bool {
        let Some(run) = canonical::verify(self.state.table, data) else {
            return false;
        };

        self.state.root.take();
        self.state.wire = Some(run);
        true
    }
    #[doc(hidden)]
    pub fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        self.state.verified()
    }
    #[doc(hidden)]
    #[inline]
    pub fn clone_wire(&self) -> Option<Self> {
        if self.state.root.get().is_some() {
            return self.clone_opened();
        }
        Some(Self {
            state: State {
                table: self.state.table,
                wire: Some(self.state.wire.as_ref()?.clone()),
                root: OnceLock::new(),
            },
            _phantom: PhantomData,
        })
    }

    // An edit is possible, but none was made. Keep this case out of line:
    // choosing between two sources of a frame copies it through memory.
    #[inline(never)]
    fn clone_opened(&self) -> Option<Self> {
        let (ptr, _) = self.state.root.get()?;
        let buf = ptr.local().deferred()?.whole_frame()?.clone();
        Some(Self {
            state: State {
                table: self.state.table,
                wire: Some(Frame::Shared {
                    field: u16::MAX,
                    start: 0,
                    buf,
                }),
                root: OnceLock::new(),
            },
            _phantom: PhantomData,
        })
    }

    #[doc(hidden)]
    pub fn reset_for_parse(&mut self) {
        self.state.wire = None;
        if let Some((ptr, arena)) = self.state.root.get_mut() {
            if arena.has_child_allocations() {
                // Allocate before releasing the old root. The incoming tree
                // must be independent even when the arena cache is empty.
                (*ptr, *arena) = State::empty_root(self.state.table);
            } else {
                ptr.local_mut().clear();
            }
        }
    }
    #[doc(hidden)]
    #[inline]
    pub fn repeated_bytes<U: 'static>(&self, index: u32) -> Option<crate::RepeatedView<'_, U>> {
        use std::any::TypeId;
        if self.state.root.get().is_some() {
            return None;
        }
        let ty = TypeId::of::<U>();
        if ty != TypeId::of::<crate::ProtoString>() && ty != TypeId::of::<crate::ProtoBytes>() {
            return None;
        }
        let frame = self.state.wire.as_ref()?;
        if let Some(only) = frame.is_only(index) {
            if only {
                return match frame {
                    Frame::Repeated { run, .. } => Some(crate::RepeatedView::run(run)),
                    _ => None,
                };
            }
        } else {
            // A mixed frame can contain this repeated field. Leave the
            // ordinary getter to materialize it when the lookup succeeds.
            let wire = frame.bytes();
            if !wire.is_empty() && canonical::lookup(self.state.table, index, wire)?.is_some() {
                return None;
            }
        }
        Some(crate::RepeatedView::from_slice(&[]))
    }
    #[inline]
    fn lookup(&self, index: u32) -> Option<Option<&[u8]>> {
        if self.state.root.get().is_some() {
            return None;
        }
        let frame = self.state.wire.as_ref()?;
        if frame.is_only(index) == Some(false) {
            return Some(None);
        }
        canonical::lookup(self.state.table, index, frame.bytes())
    }
    /// # Safety
    /// The index must designate the corresponding generated field.
    #[doc(hidden)]
    pub unsafe fn has_field_at_index(&self, index: u32) -> bool {
        if let Some(value) = self.lookup(index) {
            return value.is_some();
        }
        // SAFETY: the same index is valid in the decoded representation.
        unsafe { self.ptr().has_field_at_index(index) }
    }
    /// # Safety
    /// A generated getter supplies a singular bytes or string field. The view
    /// must not outlive this borrow or the supplied default.
    #[doc(hidden)]
    #[inline]
    pub unsafe fn get_string_at_index(&self, index: u32, default: StringView) -> StringView {
        if self.state.root.get().is_none() {
            if let Some(frame) = self.state.wire.as_ref() {
                if let Some(only) = frame.is_only(index) {
                    if !only {
                        return default;
                    }
                    match frame {
                        Frame::Inline {
                            len, start, buf, ..
                        } => return StringView::from(&buf[*start as usize..*len as usize]),
                        Frame::Shared { start, buf, .. } => {
                            return StringView::from(&buf[*start as usize..]);
                        }
                        Frame::Repeated { .. } => return default,
                    }
                }
                if let Some(value) = canonical::lookup(self.state.table, index, frame.bytes()) {
                    return value
                        .and_then(|v| crate::wire::read_len_bytes(v, &mut 0).ok())
                        .map_or(default, StringView::from);
                }
            }
        }
        // SAFETY: the same index and default are valid after decoding.
        unsafe { self.ptr().get_string_at_index(index, default) }
    }

    /// # Safety
    /// The generator must supply a singular message field and its declared type.
    #[doc(hidden)]
    #[inline]
    pub unsafe fn child_view<U>(&self, index: u32) -> Option<MessageViewInner<'_, U>> {
        if let Some(value) = self.lookup(index) {
            let input = value?;
            // SAFETY: the owner retains the linked type for its fields.
            let field = unsafe { self.state.table.0.as_ref() }?
                .fields
                .get(index as usize)?;
            if field.ty == FieldType::Message {
                let bytes =
                    crate::wire::read_len_bytes(input, &mut 0).expect("verified message field");
                return Some(MessageViewInner(ViewSource::Child {
                    state: &self.state,
                    table: field.sub,
                    index,
                    bytes,
                }));
            }
        }
        // SAFETY: this reads the same field once the tree is exposed.
        unsafe { self.ptr().get_message_at_index(index) }
            .map(|ptr| MessageViewInner(ViewSource::Tree(ptr)))
    }

    #[inline]
    fn unique(&mut self) -> (MessagePtr<T>, &Arena) {
        // Exclusive access cannot race a shared reader publishing a root.
        // Install an initialized lock directly instead of running the
        // synchronization protocol needed by shared getters.
        if self.state.root.get().is_none() {
            self.state.root = OnceLock::from(self.state.open_root());
        }
        self.state.wire = None;
        let (ptr, arena) = self.state.root.get().expect("materialized");
        (
            MessagePtr {
                raw: ptr.raw,
                _phantom: PhantomData,
            },
            arena,
        )
    }
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.unique().0
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        MessagePtr {
            raw: self.state.root().0.raw,
            _phantom: PhantomData,
        }
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr().raw()
    }
    pub fn arena(&mut self) -> &Arena {
        self.unique().1
    }
}

impl<T> MessagePtr<T> {
    // The bytes of a tree that was opened for edits, but not changed yet.
    fn verified<'a>(self) -> Option<(MiniTablePtr, &'a [u8])>
    where
        T: 'a,
    {
        // SAFETY: the callers bind the result to a shared borrow of the
        // message, which owns the frame and excludes any edit.
        let data = unsafe { &*self.raw };
        data.deferred()?.unedited()
    }
}

impl State {
    fn empty_root(table: MiniTablePtr) -> (MessagePtr<()>, Arena) {
        let (arena, raw) = Arena::with_message(table);
        (
            MessagePtr {
                raw,
                _phantom: PhantomData,
            },
            arena,
        )
    }

    fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        match self.root.get() {
            Some((ptr, _)) => ptr.verified(),
            None => Some((self.table, self.wire.as_ref()?.bytes())),
        }
    }
    #[inline]
    fn root(&self) -> &(MessagePtr<()>, Arena) {
        self.root.get_or_init(|| self.build_root())
    }

    // The root for an exclusive user, who may edit only a few fields.
    fn open_root(&self) -> (MessagePtr<()>, Arena) {
        if let Some(Frame::Shared {
            field: u16::MAX,
            buf,
            ..
        }) = &self.wire
        {
            let (ptr, arena) = Self::empty_root(self.table);
            let frame = Deferred::new(self.table, buf.clone());
            ptr.local_mut().slots = FieldSlots::Deferred(frame);
            return (ptr, arena);
        }
        self.build_root()
    }

    fn build_root(&self) -> (MessagePtr<()>, Arena) {
        let (ptr, arena) = Self::empty_root(self.table);
        match &self.wire {
            None => {}
            Some(Frame::Inline {
                field,
                start,
                len,
                buf,
            }) if *field != u16::MAX => {
                // Verification already located the only string or byte
                // field. The inline frame will move on the first edit.
                let payload = &buf[usize::from(*start)..usize::from(*len)];
                let index = u32::from(*field);
                ptr.set_slot(index, ptr.store_string(index, payload.into()));
            }
            Some(Frame::Shared { field, start, buf }) if *field != u16::MAX => {
                // A single shared field has a short tag. Retain its LEN
                // prefix just as the ordinary materializer does.
                let payload = &buf[usize::from(*start)..];
                let index = u32::from(*field);
                let value = ptr
                    .data_mut()
                    .strs
                    .window(buf, &buf[1..], payload.len())
                    .unwrap_or_else(|| ptr.store_string(index, payload.into()));
                ptr.set_slot(index, value);
            }
            Some(Frame::Repeated { field, run, .. }) => {
                // Reuse checked offsets and immutable backing. This
                // arena owns a separate overlay on the first edit.
                let storage = ArrayItems::parsed(run.clone());
                let array = arena.alloc_array_storage(storage);
                ptr.set_slot(u32::from(*field), FieldKind::Repeated(array));
            }
            Some(frame) => {
                // The whole frame was checked for required fields.
                // Merges still validate the complete edited tree.
                decode::materialize_frame(ptr.raw, frame, &arena).expect("verified message");
            }
        }
        (ptr, arena)
    }
}

/// A child prepared by the generated mutable accessor. A general
/// [`MessagePtr`] may be shared or no longer live.
#[repr(transparent)]
pub struct ChildMutPtr<T>(pub(super) MessagePtr<T>);

#[repr(C)]
#[derive(Debug)]
pub struct MessageMutInner<'msg, T> {
    pub(in crate::runtime) ptr: MessagePtr<T>,
    pub(in crate::runtime) arena: &'msg Arena,
}

impl<'msg, T> MessageMutInner<'msg, T> {
    pub fn mut_of_owned(msg: &'msg mut OwnedMessageInner<T>) -> Self {
        let (ptr, arena) = msg.unique();
        Self { ptr, arena }
    }
    pub fn from_parent<ParentT>(
        parent_msg: MessageMutInner<'msg, ParentT>,
        child: ChildMutPtr<T>,
    ) -> Self {
        Self {
            ptr: child.0,
            arena: parent_msg.arena,
        }
    }

    /// # Safety
    /// `ptr` must point to a live message of type `T` in `arena`. The caller
    /// must have exclusive access to the message for all of `'msg` and must
    /// prevent concurrent mutation of the arena.
    pub unsafe fn wrap(ptr: MessagePtr<T>, arena: &'msg Arena) -> Self {
        Self { ptr, arena }
    }
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr.raw()
    }
    pub fn arena(&self) -> &Arena {
        self.arena
    }
    pub fn as_view(&self) -> MessageViewInner<'_, T> {
        MessageViewInner(ViewSource::Tree(self.ptr))
    }
    pub fn into_view(self) -> MessageViewInner<'msg, T> {
        MessageViewInner(ViewSource::Tree(self.ptr))
    }
    pub fn reborrow(&mut self) -> MessageMutInner<'_, T> {
        Self {
            ptr: self.ptr,
            arena: self.arena,
        }
    }
}

#[derive(Debug)]
pub struct MessageViewInner<'msg, T>(ViewSource<'msg, T>);
#[derive(Debug)]
enum ViewSource<'a, T> {
    Tree(MessagePtr<T>),
    Owner(&'a State),
    Child {
        state: &'a State,
        table: MiniTablePtr,
        index: u32,
        bytes: &'a [u8],
    },
}
impl<T> Copy for ViewSource<'_, T> {}
impl<T> Clone for ViewSource<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for MessageViewInner<'_, T> {}
impl<T> Clone for MessageViewInner<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'msg, T> MessageViewInner<'msg, T> {
    /// # Safety
    /// The pointer must designate an immutable message of type T for all of
    /// the returned view's lifetime.
    pub unsafe fn wrap(ptr: MessagePtr<T>) -> Self {
        Self(ViewSource::Tree(ptr))
    }
    pub fn view_of_owned(owned: &'msg OwnedMessageInner<T>) -> Self {
        Self(ViewSource::Owner(&owned.state))
    }
    #[doc(hidden)]
    pub fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        match self.0 {
            ViewSource::Tree(ptr) => ptr.verified(),
            ViewSource::Owner(state) => state.verified(),
            ViewSource::Child { table, bytes, .. } => Some((table, bytes)),
        }
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        match self.0 {
            ViewSource::Tree(ptr) => ptr,
            ViewSource::Owner(state) => MessagePtr {
                raw: state.root().0.raw,
                _phantom: PhantomData,
            },
            ViewSource::Child { state, index, .. } => {
                // SAFETY: child_view established that the field has type T
                // and is present in the immutable owner for this lifetime.
                unsafe { state.root().0.get_message_at_index(index) }.expect("verified child")
            }
        }
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr().raw()
    }
    /// # Safety
    /// The generated accessor must provide a singular string or bytes field
    /// and bound the returned value by the lifetime of the view and default.
    #[doc(hidden)]
    #[inline]
    pub unsafe fn get_string_at_index(&self, index: u32, default: StringView) -> StringView {
        if let Some((table, bytes)) = self.verified() {
            if let Some(value) = canonical::lookup(table, index, bytes) {
                return value
                    .and_then(|v| crate::wire::read_len_bytes(v, &mut 0).ok())
                    .map_or(default, StringView::from);
            }
        }
        // SAFETY: the same index and default are valid in a materialized view.
        unsafe { self.ptr().get_string_at_index(index, default) }
    }
}

struct EmptyMsg(MsgData);
// SAFETY: the shared default has no fields, children or reachable mutable data.
unsafe impl Sync for EmptyMsg {}
// SAFETY: the empty default has no thread-local owners.
unsafe impl Send for EmptyMsg {}

impl<T: AssociatedMiniTable> Default for MessageViewInner<'static, T> {
    fn default() -> Self {
        static EMPTY: OnceLock<EmptyMsg> = OnceLock::new();
        let raw = EMPTY.get_or_init(|| {
            EmptyMsg(MsgData {
                slots: Vec::new().into(),
                strs: Default::default(),
                unknown: UnknownFields::default(),
                mt: MiniTablePtr::dangling(),
            })
        });
        MessageViewInner(ViewSource::Tree(MessagePtr {
            raw: &raw.0 as *const MsgData as *mut MsgData,
            _phantom: PhantomData,
        }))
    }
}
