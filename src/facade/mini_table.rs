//! What generated code builds from protoc's own descriptions.
//!
//! This kernel has its tables before the program starts, and nothing here takes
//! part in reading or writing. The functions run when someone asks for
//! `mini_table()`, which the checks of string extensions do.

use std::sync::OnceLock;

pub type MiniTableEnumPtr = *const MiniTableEnum;
/// Closed enums have their values in `AssociatedMiniTableEnum::VALUES`.
#[derive(Debug)]
pub struct MiniTableEnum(());

/// Stands for a message type. The children are in the order of the fields.
#[derive(Debug, Default)]
pub struct MiniTable {
    #[cfg_attr(
        not(feature = "rust-out-extensions"),
        allow(dead_code, reason = "only the check of string extensions reads it")
    )]
    extensions: &'static [u32],
    children: OnceLock<Box<[MiniTablePtr]>>,
}
impl MiniTable {
    /// Marks the number of an extension whose text is not checked.
    #[allow(dead_code, reason = "not every set of features uses it")]
    pub(crate) const UNCHECKED_EXTENSION: u32 = 1 << 31;
}
#[cfg(feature = "rust-out-extensions")]
impl MiniTable {
    pub(super) fn children(&self) -> &[MiniTablePtr] {
        self.children.get().map_or(&[], |children| children)
    }
    pub(super) fn has_extension_policy(&self, number: u32, verify: bool) -> bool {
        let entry = if verify {
            number
        } else {
            number | Self::UNCHECKED_EXTENSION
        };
        self.extensions.contains(&entry)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiniTablePtr(pub *const MiniTable);
// SAFETY: tables are shared and never freed.
unsafe impl Send for MiniTablePtr {}
// SAFETY: as above.
unsafe impl Sync for MiniTablePtr {}
impl MiniTablePtr {
    pub const fn dangling() -> Self {
        Self(std::ptr::null())
    }
}
#[derive(Clone, Copy, Debug)]
pub struct MiniTableInitPtr(pub MiniTablePtr);
#[derive(Clone, Copy, Debug)]
pub struct MiniTableEnumInitPtr(pub MiniTableEnumPtr);
// SAFETY: never read.
unsafe impl Send for MiniTableEnumInitPtr {}
// SAFETY: as above.
unsafe impl Sync for MiniTableEnumInitPtr {}

fn new_table(extensions: &'static [u32]) -> MiniTablePtr {
    MiniTablePtr(Box::leak(Box::new(MiniTable {
        extensions,
        children: OnceLock::new(),
    })))
}
/// # Safety
/// Safe. The function is unsafe in the interface of generated code.
pub unsafe fn build_mini_table(_: &'static str) -> MiniTablePtr {
    new_table(&[])
}
/// Numbers of string extensions: checked ones as they are, others with bit 31.
///
/// # Safety
/// As for [`build_mini_table`].
#[doc(hidden)]
#[cfg(feature = "rust-out-extensions")]
pub unsafe fn build_mini_table_with_extensions(
    extensions: &'static [u32],
    _: &'static str,
) -> MiniTablePtr {
    new_table(extensions)
}
/// # Safety
/// As for [`build_mini_table`].
pub unsafe fn build_enum_mini_table(_: &'static str) -> MiniTableEnumPtr {
    static TABLE: MiniTableEnum = MiniTableEnum(());
    &raw const TABLE
}
/// # Safety
/// `table` comes from [`build_mini_table`].
pub unsafe fn link_mini_table(
    table: MiniTablePtr,
    children: &[MiniTablePtr],
    _: &[MiniTableEnumPtr],
) {
    // SAFETY: tables are never freed.
    if let Some(table) = unsafe { table.0.as_ref() } {
        table.children.get_or_init(|| children.into());
    }
}

pub mod __unstable {
    /// The descriptor of a `.proto` file, as protoc embeds it.
    pub struct DescriptorInfo {
        pub descriptor: &'static [u8],
        pub deps: &'static [&'static DescriptorInfo],
    }
}
