pub type MiniTableExtensionPtr = *const ();
pub type ExtensionRegistryPtr = *const ();

#[cfg(feature = "rust-out-extensions")]
mod utf8 {
    use super::super::{AssociatedMiniTable, MiniTable, MiniTablePtr};
    use std::collections::BTreeMap;
    use std::sync::OnceLock;

    type TableFor = fn() -> MiniTablePtr;

    // Store only the generated OnceLock getters. Match the actual
    // MiniTable, including when two crates generate the same schema.
    #[derive(Debug, Default)]
    struct Hosts(BTreeMap<u32, Vec<TableFor>>);

    impl Hosts {
        fn contains(&self, table: *const MiniTable, number: u32) -> bool {
            self.0
                .get(&number)
                .is_some_and(|hosts| hosts.binary_search_by_key(&table, |get| get().0).is_ok())
        }

        fn insert<M: AssociatedMiniTable>(&mut self, table: *const MiniTable, number: u32) {
            let hosts = self.0.entry(number).or_default();
            if let Err(index) = hosts.binary_search_by_key(&table, |get| get().0) {
                hosts.insert(index, M::mini_table);
            }
        }
    }

    static REGISTRY: OnceLock<Hosts> = OnceLock::new();

    /// UTF-8 policies for string extensions of Google's `protoc --rust_out` types.
    ///
    /// Public protoc 35.1 and 36.1 emit the file descriptor separately from
    /// the message MiniTable. A string extension therefore looks like an
    /// unknown byte sequence to the generated parser. The build helper
    /// `pbrs::codegen::prepare_rust_out_with_extensions` embeds the policy.
    /// For additional schemas register verified string extensions here,
    /// including repeated ones. Other fields need no registration.
    ///
    /// This adds validation only. Valid extensions retain the same wire
    /// storage as unknown fields. No typed extension accessors are generated.
    /// Native pbrs bindings and dynamic messages use their own decoders.
    ///
    /// Libraries can add entries to a shared builder. The executable should
    /// install it once, before parsing any messages or starting worker threads.
    ///
    /// ```no_run
    /// use pbrs::{Message, RustOutUtf8Extensions, runtime::AssociatedMiniTable};
    ///
    /// fn initialize<Host: Message + AssociatedMiniTable>(
    ///     verified_tags: &[u32],
    /// ) -> Result<(), &'static str> {
    ///     let mut registry = RustOutUtf8Extensions::default();
    ///     for &number in verified_tags {
    ///         registry.register::<Host>(number)?;
    ///     }
    ///     registry.install()
    /// }
    /// ```
    #[derive(Debug, Default)]
    pub struct RustOutUtf8Extensions {
        verified: Hosts,
        // Remember explicit non-verifying declarations only while building.
        // Unknown tags stay available for registration by another library.
        #[cfg(feature = "reflect")]
        unchecked: Hosts,
    }

    impl RustOutUtf8Extensions {
        /// Register every verified string extension of the generated host `M`.
        ///
        /// Use the exact host type you parse, prepared with
        /// `pbrs::codegen::prepare_rust_out`. The host may live in another
        /// crate. Include every file declaring its extensions in the pool.
        /// A missing host or an invalid verified string tag is an error. All
        /// matching numbers must fall inside the host's extension ranges.
        /// A declaration that conflicts with a compiled UTF-8 check or
        /// an earlier registration for this host and tag fails before
        /// adding any of the pool's tags.
        /// Missing declarations leave earlier decisions alone. The count
        /// includes verified tags already registered for this type.
        ///
        /// With `reflect` enabled, use [`crate::DescriptorPool::from_rust_out`]
        /// to read the descriptors embedded in Google's bindings. A pool from
        /// a descriptor set works too. Drop the pool after registration.
        #[cfg(feature = "reflect")]
        pub fn register_from_pool<M: crate::Message + AssociatedMiniTable>(
            &mut self,
            pool: &crate::DescriptorPool,
        ) -> Result<usize, &'static str> {
            if M::PROTO_FULL_NAME.is_empty() {
                return Err("missing generated message name, run prepare_rust_out");
            }
            let host = pool
                .get_message(M::PROTO_FULL_NAME)
                .ok_or("missing extension host")?;
            let tags = host
                .verified_string_extensions()
                .map_err(|_| "invalid extension field number")?;
            let unchecked = host.fields.values().filter_map(|field| {
                (field.extension_utf8_policy() == Some(false)).then_some(field.number)
            });
            self.register_tags::<M>(&tags, unchecked)?;
            Ok(tags.len())
        }

        /// Mark an extension of `M` as a verified string. Use the declaring
        /// schema's UTF-8 policy and the extended message's generated type.
        /// Use the exact generated type that will be parsed. Separately
        /// generated copies of a schema have distinct MiniTables.
        /// Repeated registration of the same pair is harmless. An explicit
        /// unchecked declaration in a generated table or pool cannot be
        /// overridden. Ordinary fields take precedence over registrations.
        pub fn register<M: crate::Message + AssociatedMiniTable>(
            &mut self,
            number: u32,
        ) -> Result<(), &'static str> {
            if number == 0
                || number > crate::wire::MAX_FIELD_NUMBER
                || (19_000..=19_999).contains(&number)
            {
                return Err("invalid extension field number");
            }
            self.register_tags::<M>(&[number], std::iter::empty())
        }

        fn register_tags<M: AssociatedMiniTable>(
            &mut self,
            verified: &[u32],
            unchecked: impl Iterator<Item = u32> + Clone,
        ) -> Result<(), &'static str> {
            // SAFETY: AssociatedMiniTable returns the generated table after
            // OnceLock finishes linking it. The allocation stays live and
            // immutable. This borrow is local and only getters are stored.
            let table =
                unsafe { M::mini_table().0.as_ref() }.ok_or("missing extendee MiniTable")?;
            if verified.iter().any(|&n| self.is_unchecked(table, n))
                || unchecked.clone().any(|n| {
                    table.has_extension_policy(n, true) || self.verified.contains(table, n)
                })
            {
                return Err("conflicting extension UTF-8 policy");
            }
            for &n in verified {
                self.verified.insert::<M>(table, n);
            }
            #[cfg(feature = "reflect")]
            for n in unchecked {
                self.unchecked.insert::<M>(table, n);
            }
            Ok(())
        }

        fn is_unchecked(&self, table: &MiniTable, number: u32) -> bool {
            #[cfg(feature = "reflect")]
            if self.unchecked.contains(table, number) {
                return true;
            }
            table.has_extension_policy(number, false)
        }

        /// Publish the complete registry. The first lookup freezes the policy
        /// even if empty, so later merges never reinterpret an earlier parse.
        pub fn install(self) -> Result<(), &'static str> {
            REGISTRY
                .set(self.verified)
                .map_err(|_| "extension policies already in use")
        }
    }

    pub(crate) fn verifies_utf8(table: &MiniTable, number: u32) -> bool {
        let registry = REGISTRY.get_or_init(Hosts::default);
        table.has_extension_policy(number, true)
            || registry.contains(std::ptr::from_ref(table), number)
    }
}

#[cfg(feature = "rust-out-extensions")]
pub use utf8::RustOutUtf8Extensions;
#[cfg(feature = "rust-out-extensions")]
pub(crate) use utf8::verifies_utf8;
