//! Generated owners, mutable proxies and borrowed views.
//!
//! A fresh parse may keep a verified frame. The first operation that needs
//! slots publishes one arena through `Root`. Readers may still borrow
//! slices from the frame at that point, so only exclusive access drops it.
//! Once published, the arena is authoritative for subsequent operations.

use super::{
    Arena, ArrayItems, AssociatedMiniTable, Deferred, FieldKind, FieldSlots, MessagePtr,
    MiniTablePtr, MsgData, RawMessage, Root, StringView,
};
use crate::runtime::{
    ByteRun, FieldType,
    canonical::{self, Frame, Wire},
    decode, usage,
};
use crate::wire::UnknownFields;
use std::{marker::PhantomData, sync::OnceLock};

#[derive(Debug)]
pub struct OwnedMessageInner<T> {
    state: State,
    _phantom: PhantomData<T>,
}

// In this order, a short frame is 16 bytes from the start. See `Short`.
#[derive(Debug)]
#[repr(C)]
struct State {
    table: MiniTablePtr,
    wire: Wire,
    root: Root,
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
                wire: Wire::new(None),
                root: Root::default(),
            },
            _phantom: PhantomData,
        }
    }
}

impl<T> OwnedMessageInner<T> {
    #[doc(hidden)]
    #[inline]
    pub fn try_load_fresh(&mut self, data: &[u8]) -> bool {
        if usage::wants_slots(self.state.table) {
            let Some(arena) = decode::build_checked(self.state.table, data) else {
                usage::keep_deferring(self.state.table);
                return false;
            };
            *self.state.wire = None;
            self.state.root.set(arena);
            return true;
        }
        if canonical::verify(self.state.table, data, &mut self.state.wire).is_none() {
            return false;
        }
        self.state.root.clear();
        true
    }
    #[doc(hidden)]
    #[inline]
    pub fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        self.state.verified()
    }
    #[doc(hidden)]
    #[inline]
    pub fn clone_wire(&self) -> Option<Self> {
        let frame = match self.state.root.get() {
            // SAFETY: the root lives as long as this shared borrow. It was
            // opened for edits, but may still be what was parsed.
            Some((raw, _)) => unsafe { &*raw }.deferred()?.whole_frame()?,
            None => self.state.wire.as_ref()?,
        };
        Some(Self {
            state: State {
                table: self.state.table,
                wire: Wire::new(Some(frame.clone())),
                root: Root::default(),
            },
            _phantom: PhantomData,
        })
    }

    #[doc(hidden)]
    pub fn reset_for_parse(&mut self) {
        *self.state.wire = None;
        if let Some((raw, arena)) = self.state.root.get() {
            if arena.has_children() {
                // Allocate before releasing the old root. The incoming tree
                // must be independent even when the arena cache is empty.
                self.state.root.set(Arena::with_message(self.state.table).0);
            } else {
                MessagePtr::<()>::at(raw).local_mut().clear();
            }
        }
    }
    #[doc(hidden)]
    #[inline]
    pub fn repeated_bytes<U: 'static>(&self, index: u32) -> Option<crate::RepeatedView<'_, U>> {
        use std::any::TypeId;
        if self.state.root.is_set() {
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
        self.lookup_with(index, canonical::lookup)
    }
    #[inline(always)]
    fn lookup_with(
        &self,
        index: u32,
        lookup: impl for<'a> Fn(MiniTablePtr, u32, &'a [u8]) -> Option<Option<&'a [u8]>>,
    ) -> Option<Option<&[u8]>> {
        if self.state.root.is_set() {
            return None;
        }
        let frame = self.state.wire.as_ref()?;
        if frame.is_only(index) == Some(false) {
            return Some(None);
        }
        lookup(self.state.table, index, frame.bytes())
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
        if !self.state.root.is_set() {
            if let Some(frame) = self.state.wire.as_ref() {
                if let Some(only) = frame.is_only(index) {
                    if !only {
                        return default;
                    }
                    match frame {
                        Frame::Inline(short) => {
                            return StringView::from(&short.bytes()[short.start()..]);
                        }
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
        if let Some((raw, _)) = self.state.root.get() {
            // The message may be open for edits with this child untouched.
            // SAFETY: the root lives as long as this shared borrow.
            let root = unsafe { &*raw };
            if let Some(child) = root.deferred().and_then(|d| d.child(index)) {
                let (table, bytes) = child?;
                return Some(MessageViewInner(ViewSource::Child {
                    state: &self.state,
                    table,
                    index,
                    bytes,
                }));
            }
        }
        if let Some(value) = self.lookup_with(index, canonical::lookup_child) {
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
        if !self.state.root.is_set() {
            let arena = self.state.open_root();
            self.state.root.set(arena);
        }
        if self.state.wire.is_some() {
            *self.state.wire = None;
        }
        let (raw, arena) = self.state.root.get().expect("materialized");
        (MessagePtr::at(raw), arena)
    }
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.unique().0
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        MessagePtr {
            raw: self.state.root(),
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
    #[inline]
    fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        match self.root.get() {
            Some((raw, _)) => MessagePtr::<()>::at(raw).verified(),
            None => Some((self.table, self.wire.as_ref()?.bytes())),
        }
    }
    #[inline]
    fn root(&self) -> *mut MsgData {
        self.root.get_or_init(|| self.build_root()).0
    }

    // The root for an exclusive user, who may edit only a few fields.
    fn open_root(&self) -> Arena {
        match &*self.wire {
            Some(Frame::Shared {
                field: u16::MAX,
                buf,
                ..
            // SAFETY: this writes all of the slots, as it does below.
            }) => unsafe {
                Arena::with_root(self.table, |to| {
                    to.write(FieldSlots::Deferred(Deferred::new(self.table, buf.clone())));
                })
                .0
            },
            // SAFETY: as above.
            Some(Frame::Inline(short)) => unsafe {
                Arena::with_root(self.table, |to| {
                    to.write(FieldSlots::Deferred(Deferred::short(self.table, short)));
                })
                .0
            },
            None => Arena::with_new_message(self.table).0,
            Some(Frame::Repeated { field, run }) => self.open_list(*field, run),
            _ => self.build_root(),
        }
    }

    /// The root of a message with one list, whose slots the next edit needs.
    fn open_list(&self, field: u16, run: &ByteRun) -> Arena {
        if run.is_few() {
            usage::needed_slots(self.table);
        }
        let (arena, raw) = Arena::with_message(self.table);
        let array = arena.edit_run(run);
        MessagePtr::<()>::at(raw).set_fresh(field.into(), FieldKind::Repeated(array));
        arena
    }

    fn build_root(&self) -> Arena {
        let (arena, raw) = Arena::with_message(self.table);
        let ptr = MessagePtr::<()>::at(raw);
        match &*self.wire {
            None => {}
            Some(Frame::Inline(short)) if short.field() != u16::MAX => {
                // Verification already located the only string or byte
                // field. The inline frame will move on the first edit.
                let payload = &short.bytes()[short.start()..];
                let index = u32::from(short.field());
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
        arena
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
    /// For the fixed-offset kernel. Here it is the same as `mut_of_owned`.
    #[doc(hidden)]
    pub fn mut_afresh(msg: &'msg mut OwnedMessageInner<T>) -> Self {
        Self::mut_of_owned(msg)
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
                raw: state.root(),
                _phantom: PhantomData,
            },
            ViewSource::Child {
                state,
                index,
                bytes,
                ..
            } => {
                if let Some((raw, _)) = state.root.get() {
                    // SAFETY: the root lives as long as this shared borrow.
                    let root = unsafe { &*raw };
                    if let Some(raw) = root.deferred().and_then(|d| d.first_child(index, bytes)) {
                        return MessagePtr::at(raw);
                    }
                }
                // SAFETY: child_view established that the field has type T
                // and is present in the immutable owner for this lifetime.
                unsafe { MessagePtr::<()>::at(state.root()).get_message_at_index(index) }
                    .expect("verified child")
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
