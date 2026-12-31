//! Runtime descriptors and `DynamicMessage`.

use crate::error::{ParseError, SerializeError};
use crate::internal::SealedInternal;
use crate::message::{
    Clear, ClearAndParse, CopyFrom, MergeFrom, Message, MessageMut, MessageName, MessageView,
    Serialize, TakeFrom,
};
use crate::proxied::{AsMut, AsView, IntoMut, IntoView, MutProxied, Proxied};
use crate::string::{ProtoBytes, ProtoString};
use crate::table::{DynamicParseCtx, DynamicTable, compile_dynamic_table, merge_dynamic_loop};
use crate::wire::{
    self, UnknownFields, WIRE_EGROUP, WIRE_I32, WIRE_I64, WIRE_LEN, WIRE_SGROUP, WIRE_VARINT,
    decode_tag, decode_varint, encode_len_field, encode_tag, encode_varint, encode_zigzag32,
    encode_zigzag64, key_len_value_len, read_fixed32, read_fixed64, read_len_bytes, tag_len,
    varint_len,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, OnceLock};

/// Maximum nesting depth for binary, JSON, and text parse.
/// A payload nested more than this many messages returns [`ParseError`].
pub const RECURSION_LIMIT: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Double = 1,
    Float = 2,
    Int64 = 3,
    Uint64 = 4,
    Int32 = 5,
    Fixed64 = 6,
    Fixed32 = 7,
    Bool = 8,
    String = 9,
    Group = 10,
    Message = 11,
    Bytes = 12,
    Uint32 = 13,
    Enum = 14,
    Sfixed32 = 15,
    Sfixed64 = 16,
    Sint32 = 17,
    Sint64 = 18,
}

impl FieldType {
    fn from_i32(v: i32) -> Option<Self> {
        Some(match v {
            1 => Self::Double,
            2 => Self::Float,
            3 => Self::Int64,
            4 => Self::Uint64,
            5 => Self::Int32,
            6 => Self::Fixed64,
            7 => Self::Fixed32,
            8 => Self::Bool,
            9 => Self::String,
            10 => Self::Group,
            11 => Self::Message,
            12 => Self::Bytes,
            13 => Self::Uint32,
            14 => Self::Enum,
            15 => Self::Sfixed32,
            16 => Self::Sfixed64,
            17 => Self::Sint32,
            18 => Self::Sint64,
            _ => return None,
        })
    }

    pub(crate) fn is_packable(self) -> bool {
        !matches!(
            self,
            Self::String | Self::Bytes | Self::Message | Self::Group
        )
    }

    fn default_wire(self) -> u32 {
        match self {
            Self::Fixed64 | Self::Sfixed64 | Self::Double => WIRE_I64,
            Self::Fixed32 | Self::Sfixed32 | Self::Float => WIRE_I32,
            Self::String | Self::Bytes | Self::Message | Self::Group => WIRE_LEN,
            _ => WIRE_VARINT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cardinality {
    Optional,
    Required,
    Repeated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Implicit,
    Explicit,
}

/// Source code information for a protobuf file, containing source locations with paths, spans, and comments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceCodeInfo {
    /// List of source locations in the file.
    pub locations: Vec<SourceLocation>,
}

impl SourceCodeInfo {
    /// Find the first [`SourceLocation`] matching the given descriptor path.
    pub fn find_location(&self, path: &[i32]) -> Option<&SourceLocation> {
        self.locations
            .iter()
            .find(|loc| loc.path.as_slice() == path)
    }
}

/// A location in a source protobuf file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceLocation {
    /// Path of field numbers and indexes leading from the file root to this element.
    pub path: Vec<i32>,
    /// Line and column span in the source file: `[start_line, start_col, end_line, end_col]` or `[start_line, start_col, end_col]`.
    pub span: Vec<i32>,
    /// Leading comment block directly preceding the element.
    pub leading_comments: Option<String>,
    /// Trailing comment on the same line after the element.
    pub trailing_comments: Option<String>,
    /// Detached comment blocks preceding the element.
    pub leading_detached_comments: Vec<String>,
}

/// Comments and span associated with a descriptor element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    /// Leading comment block directly preceding the element.
    pub leading_comments: Option<String>,
    /// Trailing comment on the same line after the element.
    pub trailing_comments: Option<String>,
    /// Detached comment blocks preceding the element.
    pub leading_detached_comments: Vec<String>,
    /// Leading comment (alias for [`Self::leading_comments`]).
    pub leading: Option<String>,
    /// Trailing comment (alias for [`Self::trailing_comments`]).
    pub trailing: Option<String>,
    /// Line and column span in the source file, if available.
    pub span: Vec<i32>,
}

impl Comments {
    /// Returns the leading comment, if any.
    pub fn leading(&self) -> Option<&str> {
        self.leading_comments.as_deref()
    }

    /// Returns the trailing comment, if any.
    pub fn trailing(&self) -> Option<&str> {
        self.trailing_comments.as_deref()
    }

    /// Returns `true` if there are no comments.
    pub fn is_empty(&self) -> bool {
        self.leading_comments.as_ref().is_none_or(String::is_empty)
            && self.trailing_comments.as_ref().is_none_or(String::is_empty)
            && self.leading_detached_comments.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct FieldDescriptor {
    pub name: String,
    pub number: u32,
    pub field_type: FieldType,
    pub cardinality: Cardinality,
    pub presence: Presence,
    pub packed: bool,
    pub type_name: Option<String>,
    pub json_name: String,
    pub is_map: bool,
    pub message: Option<Arc<MessageDescriptor>>,
    pub enum_ty: Option<Arc<EnumDescriptor>>,
    pub oneof_index: Option<u32>,
    pub utf8_validate: bool,
    pub default: Option<String>,
    pub extendee: Option<String>,
    pub delimited: bool,
    pub extension_name: Option<String>,
    /// Unrecognized `FieldOptions` tags (custom options). Payload is the option
    /// body: length-delimited bytes, or the varint/fixed encoding.
    pub options: Vec<DescriptorOption>,
    /// Comments associated with this field.
    pub comments: Comments,
    /// Whether this field is marked deprecated in `FieldOptions`.
    pub deprecated: bool,
}

impl FieldDescriptor {
    // Ordinary fields use the MiniTable's own policy. An explicitly
    // unchecked extension is a different case from an absent declaration.
    #[cfg(any(feature = "codegen", feature = "rust-out-extensions"))]
    pub(crate) fn extension_utf8_policy(&self) -> Option<bool> {
        self.extension_name
            .as_ref()
            .map(|_| self.field_type == FieldType::String && self.utf8_validate)
    }

    pub fn new(
        name: impl Into<String>,
        number: u32,
        field_type: FieldType,
        cardinality: Cardinality,
        presence: Presence,
    ) -> Self {
        let name = name.into();
        Self {
            json_name: name.clone(),
            name,
            number,
            field_type,
            cardinality,
            presence,
            packed: cardinality == Cardinality::Repeated && field_type.is_packable(),
            type_name: None,
            is_map: false,
            message: None,
            enum_ty: None,
            oneof_index: None,
            utf8_validate: true,
            default: None,
            extendee: None,
            delimited: field_type == FieldType::Group,
            extension_name: None,
            options: Vec::new(),
            comments: Comments::default(),
            deprecated: false,
        }
    }

    /// Custom `FieldOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Source span `[start_line, start_col, end_line, end_col]`, if available.
    pub fn span(&self) -> &[i32] {
        &self.comments.span
    }

    /// Whether this field is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }
}

#[derive(Clone, Debug)]
pub struct MessageDescriptor {
    pub name: String,
    pub full_name: String,
    pub fields: BTreeMap<u32, FieldDescriptor>,
    pub fields_by_name: BTreeMap<String, u32>,
    pub is_map_entry: bool,
    pub oneofs: Vec<Vec<u32>>,
    pub fields_by_json_name: BTreeMap<String, u32>,
    pub extension_ranges: Vec<(u32, u32)>,
    pub reserved_names: BTreeSet<String>,
    pub file_name: String,
    pub message_set_wire_format: bool,
    /// Unrecognized `MessageOptions` tags (custom options).
    pub options: Vec<DescriptorOption>,
    /// Comments associated with this message.
    pub comments: Comments,
    /// Whether this message is marked deprecated in `MessageOptions`.
    pub deprecated: bool,
}

impl MessageDescriptor {
    // The resolved field includes features inherited from the extension
    // declaration's scope, which can be in a different file from its host.
    #[cfg(any(feature = "codegen", feature = "rust-out-extensions"))]
    pub(crate) fn verified_string_extensions(&self) -> Result<Vec<u32>, u32> {
        // Validate both kinds before using a field number as a policy key.
        // Manually assembled pools can disagree with the field map's keys.
        let mut tags = Vec::new();
        for (&key, field) in &self.fields {
            let Some(verify) = field.extension_utf8_policy() else {
                continue;
            };
            let number = field.number;
            if key != number
                || !(1..=wire::MAX_FIELD_NUMBER).contains(&number)
                || (19_000..=19_999).contains(&number)
            {
                return Err(number);
            }
            if verify {
                // A declaration can come from a file compiled against a
                // wider extension range than the current host.
                if !self.in_extension_range(number) {
                    return Err(number);
                }
                tags.push(number);
            }
        }
        Ok(tags)
    }

    #[cfg(any(feature = "codegen", feature = "rust-out-extensions"))]
    pub(crate) fn in_extension_range(&self, number: u32) -> bool {
        self.extension_ranges
            .iter()
            .any(|&(start, end)| (start..end).contains(&number))
    }

    pub fn builder(full_name: impl Into<String>) -> MessageDescriptorBuilder {
        let full_name = full_name.into();
        let name = full_name
            .rsplit('.')
            .next()
            .unwrap_or(full_name.as_str())
            .to_string();
        MessageDescriptorBuilder {
            desc: MessageDescriptor {
                name,
                full_name,
                fields: BTreeMap::new(),
                fields_by_name: BTreeMap::new(),
                is_map_entry: false,
                oneofs: Vec::new(),
                fields_by_json_name: BTreeMap::new(),
                extension_ranges: Vec::new(),
                reserved_names: BTreeSet::new(),
                file_name: String::new(),
                message_set_wire_format: false,
                options: Vec::new(),
                comments: Comments::default(),
                deprecated: false,
            },
        }
    }

    #[inline]
    pub fn field(&self, number: u32) -> Option<&FieldDescriptor> {
        self.fields.get(&number)
    }

    pub fn field_by_name(&self, name: &str) -> Option<&FieldDescriptor> {
        let name = name
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(name);
        self.fields_by_name
            .get(name)
            .or_else(|| self.fields_by_json_name.get(name))
            .or_else(|| self.field_name_fallback(name))
            .and_then(|n| self.fields.get(n))
    }

    // Brackets designate a fully qualified extension. Reflection's short
    // name fallback could otherwise resolve another package's extension or
    // even an ordinary field. A known extension of another message is an
    // error even when the JSON reader skips unknown names.
    #[cfg(any(feature = "json", feature = "text"))]
    pub(crate) fn format_field(
        &self,
        key: &str,
        pool: Option<&DescriptorPool>,
    ) -> Result<Option<&FieldDescriptor>, ParseError> {
        let Some(name) = key.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            return Ok(self.field_by_name(key).filter(|field| {
                // Keep the existing unbracketed MessageSet JSON alias.
                if let Some(name) = &field.extension_name {
                    return self.message_set_wire_format && name == key;
                }
                // A custom JSON name may contain dots. Other qualified keys
                // cannot address ordinary fields by their last component.
                field.name == key || field.json_name == key || !key.contains('.')
            }));
        };
        if let Some((host, _)) = pool.and_then(|p| p.extension_by_name(name)) {
            if host.full_name != self.full_name {
                return Err(ParseError::new("extension belongs to another message"));
            }
        }
        Ok(self
            .fields_by_name
            .get(name)
            .and_then(|&number| self.field(number))
            .filter(|field| field.extension_name.as_deref() == Some(name)))
    }

    fn field_name_fallback(&self, name: &str) -> Option<&u32> {
        // Only a qualified name has a distinct short form. Fold at most once,
        // and keep the full name ahead of either short name.
        let folded = name
            .bytes()
            .any(|byte| byte.is_ascii_uppercase())
            .then(|| name.to_ascii_lowercase());
        if let Some(number) = folded.as_ref().and_then(|key| self.fields_by_name.get(key)) {
            return Some(number);
        }
        let (_, short) = name.rsplit_once('.')?;
        self.fields_by_name.get(short).or_else(|| {
            let (_, short) = folded.as_deref()?.rsplit_once('.')?;
            self.fields_by_name.get(short)
        })
    }

    pub fn is_reserved_name(&self, name: &str) -> bool {
        self.reserved_names.contains(name)
    }

    /// Custom `MessageOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Source span `[start_line, start_col, end_line, end_col]`, if available.
    pub fn span(&self) -> &[i32] {
        &self.comments.span
    }

    /// Whether this message is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }
}

/// One custom option on a file, message, field, enum, or method descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorOption {
    pub number: u32,
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct EnumDescriptor {
    pub name: String,
    pub full_name: String,
    pub file_name: String,
    pub values: BTreeMap<i32, String>,
    pub names: BTreeMap<String, i32>,
    /// Proto-order (number, original name). First entry is the default.
    pub listed: Vec<(i32, String)>,
    pub closed: bool,
    /// Unrecognized `EnumOptions` tags (custom options).
    pub options: Vec<DescriptorOption>,
    /// Comments associated with this enum.
    pub comments: Comments,
    /// Comments on individual enum values by number.
    pub value_comments: BTreeMap<i32, Comments>,
    /// Comments on individual enum values by name.
    pub value_comments_by_name: BTreeMap<String, Comments>,
    /// Whether this enum is marked deprecated in `EnumOptions`.
    pub deprecated: bool,
    /// Enum values marked deprecated.
    pub deprecated_values: BTreeSet<i32>,
}

impl EnumDescriptor {
    /// Custom `EnumOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Source span `[start_line, start_col, end_line, end_col]`, if available.
    pub fn span(&self) -> &[i32] {
        &self.comments.span
    }

    /// Comments for an enum value by number.
    pub fn value_comments(&self, number: i32) -> Option<&Comments> {
        self.value_comments.get(&number)
    }

    /// Comments for an enum value by name.
    pub fn value_comments_by_name(&self, name: &str) -> Option<&Comments> {
        self.value_comments_by_name.get(name)
    }

    /// Whether this enum is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }

    /// Whether an enum value is marked deprecated.
    pub fn is_value_deprecated(&self, number: i32) -> bool {
        self.deprecated_values.contains(&number)
    }
}

pub struct MessageDescriptorBuilder {
    desc: MessageDescriptor,
}

impl MessageDescriptorBuilder {
    pub fn field(mut self, field: FieldDescriptor) -> Self {
        self.desc
            .fields_by_name
            .insert(field.name.clone(), field.number);
        self.desc
            .fields_by_json_name
            .insert(field.json_name.clone(), field.number);
        self.desc.fields.insert(field.number, field);
        self
    }

    pub fn map_entry(mut self, yes: bool) -> Self {
        self.desc.is_map_entry = yes;
        self
    }

    /// Set comments on the message being built.
    pub fn comments(mut self, comments: Comments) -> Self {
        self.desc.comments = comments;
        self
    }

    /// Set whether the message being built is deprecated.
    pub fn deprecated(mut self, deprecated: bool) -> Self {
        self.desc.deprecated = deprecated;
        self
    }

    pub fn build(self) -> MessageDescriptor {
        self.desc
    }
}

#[derive(Clone, Debug, Default)]
pub struct MethodDescriptor {
    pub name: String,
    pub input_type: String,
    pub output_type: String,
    pub client_streaming: bool,
    pub server_streaming: bool,
    /// Unrecognized `MethodOptions` tags (custom options).
    pub options: Vec<DescriptorOption>,
    /// Comments associated with this method.
    pub comments: Comments,
    /// Whether this method is marked deprecated in `MethodOptions`.
    pub deprecated: bool,
}

impl MethodDescriptor {
    /// Custom `MethodOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Source span `[start_line, start_col, end_line, end_col]`, if available.
    pub fn span(&self) -> &[i32] {
        &self.comments.span
    }

    /// Whether this method is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }
}

#[derive(Clone, Debug, Default)]
pub struct ServiceDescriptor {
    pub name: String,
    pub full_name: String,
    pub file_name: String,
    pub methods: Vec<MethodDescriptor>,
    /// Comments associated with this service.
    pub comments: Comments,
    /// Whether this service is marked deprecated in `ServiceOptions`.
    pub deprecated: bool,
    /// Unrecognized `ServiceOptions` tags (custom options).
    pub options: Vec<DescriptorOption>,
}

impl ServiceDescriptor {
    /// Custom `ServiceOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Source span `[start_line, start_col, end_line, end_col]`, if available.
    pub fn span(&self) -> &[i32] {
        &self.comments.span
    }

    /// Whether this service is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }
}

#[derive(Clone, Debug, Default)]
pub struct FileDescriptor {
    pub name: String,
    pub package: String,
    /// Unrecognized `FileOptions` tags (custom options).
    pub options: Vec<DescriptorOption>,
    /// Source code information, if available.
    pub source_code_info: Option<SourceCodeInfo>,
    /// Comments associated with the file.
    pub comments: Comments,
    /// Whether this file is marked deprecated in `FileOptions`.
    pub deprecated: bool,
}

impl FileDescriptor {
    /// Custom `FileOptions` tag payload, if present.
    pub fn custom_option(&self, number: u32) -> Option<&[u8]> {
        self.options
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.value.as_slice())
    }

    /// Source code information, if present.
    pub fn source_code_info(&self) -> Option<&SourceCodeInfo> {
        self.source_code_info.as_ref()
    }

    /// Leading comment, if present.
    pub fn leading_comments(&self) -> Option<&str> {
        self.comments.leading()
    }

    /// Trailing comment, if present.
    pub fn trailing_comments(&self) -> Option<&str> {
        self.comments.trailing()
    }

    /// Whether this file is marked deprecated.
    pub fn is_deprecated(&self) -> bool {
        self.deprecated
    }
}

#[derive(Clone, Copy, Debug)]
struct FileMetadata {
    edition: i32,
    features: RawFeatures,
}

#[derive(Clone, Copy, Debug)]
struct SymbolMetadata {
    features: RawFeatures,
    declared_visibility: u32,
    effective_visibility: u32,
}

/// Resolved descriptor data shared by every [`DescriptorPool`] parsed from
/// identical `FileDescriptorSet` bytes (see the pool cache below).
///
/// `Clone` is manual: the parse-table cache starts empty in the clone, since
/// tables are a pure function of the (cloned) descriptors and recompile on
/// demand.
#[derive(Debug, Default)]
struct PoolInner {
    messages: BTreeMap<String, Arc<MessageDescriptor>>,
    enums: BTreeMap<String, Arc<EnumDescriptor>>,
    extensions_by_name: BTreeMap<String, (String, u32, String)>,
    services: BTreeMap<String, Arc<ServiceDescriptor>>,
    files: BTreeMap<String, Arc<FileDescriptor>>,
    /// file name -> public import file names
    public_imports: BTreeMap<String, Vec<String>>,
    file_metadata: BTreeMap<String, FileMetadata>,
    symbol_metadata: BTreeMap<String, SymbolMetadata>,
    /// Message full name -> oneof names by index. The oneof that protoc adds
    /// for a proto3 `optional` field has an empty name.
    oneof_names: BTreeMap<String, Vec<String>>,
    /// Only descriptors registered in this pool can own a cached table.
    parse_tables: ParseTableCache,
}

impl Clone for PoolInner {
    fn clone(&self) -> Self {
        Self {
            messages: self.messages.clone(),
            enums: self.enums.clone(),
            extensions_by_name: self.extensions_by_name.clone(),
            services: self.services.clone(),
            files: self.files.clone(),
            public_imports: self.public_imports.clone(),
            file_metadata: self.file_metadata.clone(),
            symbol_metadata: self.symbol_metadata.clone(),
            oneof_names: self.oneof_names.clone(),
            // Copy-on-write shares descriptor allocations but starts with cold tables.
            parse_tables: ParseTableCache::new(&self.messages),
        }
    }
}

/// Address key for the pool parse-table cache.
fn parse_table_key(desc: &Arc<MessageDescriptor>) -> usize {
    Arc::as_ptr(desc) as usize
}

/// A pool owns the registered descriptors, pinning the addresses used as keys.
/// Registration and replacement require exclusive access. Readers may race
/// for the two inline slots. Later types initialize independently.
#[derive(Debug, Default)]
struct ParseTableCache {
    /// The first two warmed types skip the map lookup.
    inline: [OnceLock<Arc<DynamicTable>>; 2],
    /// Also serves as the membership index for pool-owned descriptors.
    /// Inline types leave their map slots empty.
    slots: HashMap<usize, OnceLock<Arc<DynamicTable>>>,
}

impl ParseTableCache {
    fn new(messages: &BTreeMap<String, Arc<MessageDescriptor>>) -> Self {
        Self {
            inline: Default::default(),
            slots: messages
                .values()
                .map(|d| (parse_table_key(d), OnceLock::new()))
                .collect(),
        }
    }

    fn table_for(&self, desc: &Arc<MessageDescriptor>) -> Option<&Arc<DynamicTable>> {
        for hot in &self.inline {
            if let Some(table) = hot.get() {
                if Arc::ptr_eq(table.descriptor(), desc) {
                    return Some(table);
                }
            }
        }
        // Foreign descriptors may change between parses. Never pin them.
        let slot = self.slots.get(&parse_table_key(desc))?;
        // Compilation snapshots one type. Resolving children later in the
        // parse prevents recursive schemas from reentering a OnceLock.
        let compile = || Arc::new(compile_dynamic_table(desc));
        // A replacement can leave a hole before a warm entry. Reuse the
        // existing table before considering an empty inline slot.
        if let Some(table) = slot.get() {
            return Some(table);
        }
        for hot in &self.inline {
            let table = hot.get_or_init(compile);
            if Arc::ptr_eq(table.descriptor(), desc) {
                return Some(table);
            }
        }
        Some(slot.get_or_init(compile))
    }

    fn remove(&mut self, old: &Arc<MessageDescriptor>) {
        for hot in &mut self.inline {
            if hot
                .get()
                .is_some_and(|table| Arc::ptr_eq(table.descriptor(), old))
            {
                hot.take();
                break;
            }
        }
        self.slots.remove(&parse_table_key(old));
    }
}

/// Process-wide cache of parsed descriptor pools keyed by the exact
/// `FileDescriptorSet` bytes they were built from.
///
/// Generated files can embed identical bytes. Each slot retains the first
/// successful registration for the process lifetime. A collision falls back
/// to parsing the supplied bytes without replacing that registration.
struct PoolCacheSlot {
    bytes: Vec<u8>,
    inner: Arc<PoolInner>,
}

const POOL_CACHE_SLOTS: usize = 64;

static POOL_CACHE: [OnceLock<PoolCacheSlot>; POOL_CACHE_SLOTS] =
    [const { OnceLock::new() }; POOL_CACHE_SLOTS];

fn fds_slot(bytes: &[u8]) -> usize {
    // The original rolling hash uses h = 31*h + byte. Since 31² ≡ 1
    // modulo 64, each pair adds 31*a + b independently. Byte arithmetic
    // preserves the low six bits and lets the compiler sum pairs in parallel.
    const { assert!(POOL_CACHE_SLOTS == 64) };
    let mut pairs = bytes.chunks_exact(2);
    let (mut even, mut odd) = (0u8, 0u8);
    for pair in &mut pairs {
        even = even.wrapping_add(pair[0]);
        odd = odd.wrapping_add(pair[1]);
    }
    let mut hash = even.wrapping_mul(31).wrapping_add(odd);
    if let [last] = pairs.remainder() {
        hash = hash.wrapping_mul(31).wrapping_add(*last);
    }
    usize::from(hash) % POOL_CACHE_SLOTS
}

fn load_pool(slot: &OnceLock<PoolCacheSlot>, bytes: &[u8]) -> Result<Arc<PoolInner>, ParseError> {
    if let Some(entry) = slot.get() {
        if entry.bytes == bytes {
            return Ok(entry.inner.clone());
        }
        // An occupied slot can't accept a different schema.
        return parse_pool_inner(bytes).map(Arc::new);
    }

    let inner = Arc::new(parse_pool_inner(bytes)?);
    let entry = slot.get_or_init(|| PoolCacheSlot {
        bytes: bytes.to_vec(),
        inner: inner.clone(),
    });
    // Another thread may have filled the slot while we parsed.
    Ok(if entry.bytes == bytes {
        entry.inner.clone()
    } else {
        inner
    })
}

/// A registry of message, enum and service descriptors for runtime reflection.
///
/// Load a binary `FileDescriptorSet` with its imports once. For repeated
/// messages, keep the pool and descriptor together so
/// [`DynamicMessage::parse_with_pool`] can reuse the compiled field table.
///
/// # Read and edit a message without generated bindings
///
/// Here `descriptors` is a byte slice containing the descriptor set for
/// `google.protobuf.Duration`. The input message has `seconds = 7`.
///
/// ```
/// use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
/// use std::sync::Arc;
///
/// # let descriptors = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/google/conformance_fds.bin"));
/// let pool = Arc::new(DescriptorPool::from_file_descriptor_set(descriptors)?);
/// let duration = pool.get_message("google.protobuf.Duration").ok_or("missing Duration")?;
/// let field = duration.field_by_name("seconds").ok_or("missing seconds")?.number;
///
/// let mut message = DynamicMessage::parse_with_pool(duration, Some(pool), &[8, 7])?;
/// assert_eq!(message.get_singular(field), Some(&Value::Int64(7)));
/// message.set(field, Value::Int64(42));
/// assert_eq!(message.serialize()?, [8, 42]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct DescriptorPool {
    inner: Arc<PoolInner>,
}

impl fmt::Debug for DescriptorPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Same shape as the pre-sharing derived `Debug` so existing
        // diagnostics and log snapshots are unaffected.
        f.debug_struct("DescriptorPool")
            .field("messages", &self.inner.messages)
            .field("enums", &self.inner.enums)
            .field("extensions_by_name", &self.inner.extensions_by_name)
            .field("services", &self.inner.services)
            .field("files", &self.inner.files)
            .field("public_imports", &self.inner.public_imports)
            .field("file_metadata", &self.inner.file_metadata)
            .field("symbol_metadata", &self.inner.symbol_metadata)
            .finish()
    }
}

impl DescriptorPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fully-qualified names of every message in the pool.
    pub fn collect_names(&self) -> Vec<String> {
        self.inner.messages.keys().cloned().collect()
    }

    pub fn get_message(&self, full_name: &str) -> Option<Arc<MessageDescriptor>> {
        self.inner
            .messages
            .get(full_name.trim_start_matches('.'))
            .cloned()
    }

    /// Declared oneof names of a message, by oneof index. Synthetic oneofs
    /// have an empty name.
    #[cfg(feature = "codegen")]
    pub(crate) fn oneof_names(&self, full_name: &str) -> &[String] {
        self.inner
            .oneof_names
            .get(full_name.trim_start_matches('.'))
            .map_or(&[], Vec::as_slice)
    }

    pub fn get_enum(&self, full_name: &str) -> Option<Arc<EnumDescriptor>> {
        self.enum_ref(full_name).cloned()
    }

    pub(crate) fn enum_ref(&self, full_name: &str) -> Option<&Arc<EnumDescriptor>> {
        self.inner.enums.get(full_name.trim_start_matches('.'))
    }

    /// Compiled parse table for `desc` (PK-18).
    ///
    /// Pool-owned descriptors share the pool cache; foreign or hand-built
    /// descriptors compile fresh per parse (through the per-parse memo), so
    /// descriptor mutation stays visible exactly as before.
    pub(crate) fn parse_table_for(&self, desc: &Arc<MessageDescriptor>) -> Arc<DynamicTable> {
        self.inner
            .parse_tables
            .table_for(desc)
            .cloned()
            .unwrap_or_else(|| Arc::new(compile_dynamic_table(desc)))
    }

    fn lookup_file_metadata(&self, file_name: &str) -> Option<&FileMetadata> {
        let file = self.get_file(file_name)?;
        self.inner.file_metadata.get(&file.name)
    }

    /// Edition number for a file loaded from a descriptor set.
    pub fn file_edition(&self, file_name: &str) -> Option<i32> {
        self.lookup_file_metadata(file_name).map(|m| m.edition)
    }

    /// Resolved file JSON format (`ALLOW = 1`, `LEGACY_BEST_EFFORT = 2`).
    pub fn file_json_format(&self, file_name: &str) -> Option<u32> {
        self.lookup_file_metadata(file_name)
            .map(|m| m.features.json_format)
    }

    /// Resolved file naming style (`STYLE2024 = 1`, `STYLE_LEGACY = 2`).
    pub fn file_naming_style(&self, file_name: &str) -> Option<u32> {
        self.lookup_file_metadata(file_name)
            .map(|m| m.features.naming_style)
    }

    /// Resolved file default visibility (`EXPORT_ALL = 1`, `EXPORT_TOP_LEVEL = 2`,
    /// `LOCAL_ALL = 3`, `STRICT = 4`).
    pub fn file_default_symbol_visibility(&self, file_name: &str) -> Option<u32> {
        self.lookup_file_metadata(file_name)
            .map(|m| m.features.default_symbol_visibility)
    }

    /// Resolved JSON format of a message or enum loaded from a descriptor set.
    pub fn symbol_json_format(&self, full_name: &str) -> Option<u32> {
        self.inner
            .symbol_metadata
            .get(full_name.trim_start_matches('.'))
            .map(|m| m.features.json_format)
    }

    /// Resolved naming style of a message or enum loaded from a descriptor set.
    pub fn symbol_naming_style(&self, full_name: &str) -> Option<u32> {
        self.inner
            .symbol_metadata
            .get(full_name.trim_start_matches('.'))
            .map(|m| m.features.naming_style)
    }

    /// Declared visibility (`UNSET = 0`, `LOCAL = 1`, `EXPORT = 2`) of a message or enum.
    pub fn declared_symbol_visibility(&self, full_name: &str) -> Option<u32> {
        self.inner
            .symbol_metadata
            .get(full_name.trim_start_matches('.'))
            .map(|m| m.declared_visibility)
    }

    /// Effective visibility (`LOCAL = 1`, `EXPORT = 2`) of a message or enum.
    pub fn effective_symbol_visibility(&self, full_name: &str) -> Option<u32> {
        self.inner
            .symbol_metadata
            .get(full_name.trim_start_matches('.'))
            .map(|m| m.effective_visibility)
    }

    /// Fully-qualified names of every enum in the pool.
    pub fn collect_enum_names(&self) -> Vec<String> {
        self.inner.enums.keys().cloned().collect()
    }

    #[cfg(feature = "codegen")]
    pub(crate) fn public_import_files(&self, targets: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for t in targets {
            for (file, pubs) in &self.inner.public_imports {
                if file_name_matches(t, file) {
                    for p in pubs {
                        if !out.contains(p) {
                            out.push(p.clone());
                        }
                    }
                }
            }
        }
        out
    }

    /// Look up an extension by its full name (`package.field`).
    pub fn get_extension(
        &self,
        full_name: &str,
    ) -> Option<(Arc<MessageDescriptor>, FieldDescriptor)> {
        let (host, field) = self.extension_by_name(full_name.trim_start_matches('.'))?;
        Some((host.clone(), field.clone()))
    }

    #[cfg(feature = "codegen")]
    pub(crate) fn extension_names(&self) -> impl Iterator<Item = &str> {
        self.inner.extensions_by_name.keys().map(String::as_str)
    }

    // The file index outlives message replacements. Only expose a declaration
    // while the current message still contains that exact extension.
    fn extension_by_name(&self, key: &str) -> Option<(&Arc<MessageDescriptor>, &FieldDescriptor)> {
        let (extendee, number, _) = self.inner.extensions_by_name.get(key)?;
        let host = self.inner.messages.get(extendee)?;
        let field = host.field(*number)?;
        (field.extension_name.as_deref() == Some(key)).then_some((host, field))
    }

    fn extension_file(&self, host: &MessageDescriptor, field: &FieldDescriptor) -> Option<&str> {
        let name = field.extension_name.as_ref()?;
        let (owner, tag, file) = self.inner.extensions_by_name.get(name)?;
        (owner == &host.full_name && *tag == field.number).then_some(file)
    }

    /// File that declares the extension of `containing_type` numbered `number`.
    pub fn file_for_extension(&self, containing_type: &str, number: u32) -> Option<&str> {
        let host = self
            .inner
            .messages
            .get(containing_type.trim_start_matches('.'))?;
        self.extension_file(host, host.field(number)?)
            .filter(|file| !file.is_empty())
    }

    /// Field numbers of known extensions of `containing_type`, sorted.
    pub fn extension_numbers_of(&self, containing_type: &str) -> Vec<u32> {
        let Some(host) = self
            .inner
            .messages
            .get(containing_type.trim_start_matches('.'))
        else {
            return Vec::new();
        };
        host.fields
            .values()
            .filter_map(|field| self.extension_file(host, field).map(|_| field.number))
            .collect()
    }

    /// Register or replace a message by its fully qualified name and return the pool-owned descriptor.
    /// Replacement releases this pool's cached table for the previous descriptor.
    pub fn register_message(&mut self, desc: MessageDescriptor) -> Arc<MessageDescriptor> {
        // Copy-on-write: pools parsed from identical bytes share one `Arc`,
        // so a mutation must not disturb the cached entry or its siblings.
        let inner = Arc::make_mut(&mut self.inner);
        let key = desc.full_name.clone();
        let _ = inner.symbol_metadata.remove(&key);
        let arc = Arc::new(desc);
        if let Some(old) = inner.messages.insert(key, arc.clone()) {
            inner.parse_tables.remove(&old);
        }
        inner
            .parse_tables
            .slots
            .insert(parse_table_key(&arc), OnceLock::new());
        arc
    }

    pub fn get_service(&self, full_name: &str) -> Option<Arc<ServiceDescriptor>> {
        self.inner
            .services
            .get(full_name.trim_start_matches('.'))
            .cloned()
    }

    pub fn get_file(&self, name: &str) -> Option<Arc<FileDescriptor>> {
        self.inner.files.get(name).cloned().or_else(|| {
            self.inner
                .files
                .values()
                .find(|f| file_name_matches(name, &f.name))
                .cloned()
        })
    }

    pub fn collect_services(&self) -> Vec<Arc<ServiceDescriptor>> {
        self.inner.services.values().cloned().collect()
    }

    pub fn register_enum(&mut self, desc: EnumDescriptor) -> Arc<EnumDescriptor> {
        // Copy-on-write: see `register_message`.
        let inner = Arc::make_mut(&mut self.inner);
        let key = desc.full_name.clone();
        let _ = inner.symbol_metadata.remove(&key);
        let arc = Arc::new(desc);
        inner.enums.insert(key, arc.clone());
        arc
    }

    /// Parse a serialized `google.protobuf.FileDescriptorSet`.
    ///
    /// Include imports when generating the descriptor set, for example with
    /// `protoc --include_imports --descriptor_set_out=schema.fds service.proto`.
    ///
    /// Repeated named files must agree byte for byte except for source
    /// locations and comments. The first copy with source information wins.
    /// Message and enum names must be unique across the resulting files.
    ///
    /// Sharing is best effort. A process-wide cache keeps the original bytes
    /// and parsed data for up to 64 descriptor sets. Identical bytes can reuse
    /// an entry. A different set mapping to an occupied slot is parsed on
    /// every call. Keep the returned pool to avoid repeated lookups or parsing.
    /// Malformed input returns an error without claiming a slot.
    ///
    /// [`register_message`](Self::register_message) and
    /// [`register_enum`](Self::register_enum) copy shared data on write.
    pub fn from_file_descriptor_set(bytes: &[u8]) -> Result<Self, ParseError> {
        let slot = &POOL_CACHE[fds_slot(bytes)];
        Ok(Self {
            inner: load_pool(slot, bytes)?,
        })
    }

    /// Read the file descriptors embedded by Google's Rust generator.
    ///
    /// Pass the generated `__unstable::..._DESCRIPTOR_INFO` statics for the
    /// files declaring the extensions. Their imports are included automatically.
    /// Use a single coherent set of generated schemas. Conflicting definitions
    /// of a file are an error. Source information alone can differ, as with
    /// [descriptor sets](Self::from_file_descriptor_set). This does not populate
    /// the descriptor set cache.
    /// See [`RustOutUtf8Extensions::register_from_pool`](crate::RustOutUtf8Extensions::register_from_pool).
    #[cfg(feature = "rust-out-extensions")]
    pub fn from_rust_out(
        roots: &[&crate::runtime::__unstable::DescriptorInfo],
    ) -> Result<Self, ParseError> {
        let mut imports = FileImports::default();
        let mut pending = roots.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(info) = pending.pop() {
            // Identical descriptor bytes can come from independent crates
            // with different imports. Traverse each graph node once.
            if !seen.insert(std::ptr::from_ref(info)) {
                continue;
            }
            pending.extend_from_slice(info.deps);
            imports.add(info.descriptor)?;
        }
        for file in &imports.files {
            if file.name.is_empty() {
                return Err(ParseError::new("missing generated file name"));
            }
            if file
                .dependencies
                .iter()
                .any(|dep| !imports.by_name.contains_key(dep))
            {
                return Err(ParseError::new("missing generated import"));
            }
        }
        Ok(Self {
            inner: Arc::new(resolve_files(imports.files)?),
        })
    }
}

fn parse_pool_inner(bytes: &[u8]) -> Result<PoolInner, ParseError> {
    resolve_files(parse_file_descriptor_set(bytes)?)
}

fn resolve_files(mut files: Vec<RawFile>) -> Result<PoolInner, ParseError> {
    let mut raw = RawIndex::default();
    for file in &files {
        raw.collect(file.features, &file.messages, &file.enums, &file.extensions)?;
    }
    let edition2024_files: BTreeSet<String> = files
        .iter()
        .filter(|file| file.edition == 1001)
        .map(|file| file.name.clone())
        .collect();
    let mut pool = resolve_pool(raw, &edition2024_files)?;
    for file in &mut files {
        pool.file_metadata.insert(
            file.name.clone(),
            FileMetadata {
                edition: file.edition,
                features: file.features,
            },
        );
        pool.files.insert(
            file.name.clone(),
            Arc::new(FileDescriptor {
                name: file.name.clone(),
                package: file.package.clone(),
                options: file.options.clone(),
                source_code_info: file.source_code_info.take(),
                comments: file.comments.clone(),
                deprecated: file.deprecated,
            }),
        );
        let pubs: Vec<String> = file
            .public_dependency
            .iter()
            .filter_map(|&i| file.dependencies.get(i as usize).cloned())
            .collect();
        if !pubs.is_empty() {
            pool.public_imports.insert(file.name.clone(), pubs);
        }
        for svc in &file.services {
            for method in &svc.methods {
                for name in [&method.input_type, &method.output_type] {
                    if let Some(target) = pool.messages.get(name.trim_start_matches('.')).cloned() {
                        check_symbol_visible_from_file(
                            &file.name,
                            &target.file_name,
                            name.trim_start_matches('.'),
                            &pool.symbol_metadata,
                        )?;
                    }
                }
            }
            let desc = Arc::new(ServiceDescriptor {
                name: svc.name.clone(),
                full_name: svc.full_name.clone(),
                file_name: file.name.clone(),
                methods: svc.methods.clone(),
                comments: svc.comments.clone(),
                deprecated: svc.deprecated,
                options: svc.options.clone(),
            });
            pool.services.insert(desc.full_name.clone(), desc);
        }
    }
    validate_edition2024_references(&files, &pool)?;
    Ok(pool)
}

#[derive(Clone, Debug)]
pub enum Value {
    Double(f64),
    Float(f32),
    Int32(i32),
    Int64(i64),
    Uint32(u32),
    Uint64(u64),
    Bool(bool),
    String(ProtoString),
    Bytes(ProtoBytes),
    Enum(i32),
    Message(DynamicMessage),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Double(a), Self::Double(b)) => a.to_bits() == b.to_bits(),
            (Self::Float(a), Self::Float(b)) => a.to_bits() == b.to_bits(),
            (Self::Int32(a), Self::Int32(b)) => a == b,
            (Self::Int64(a), Self::Int64(b)) => a == b,
            (Self::Uint32(a), Self::Uint32(b)) => a == b,
            (Self::Uint64(a), Self::Uint64(b)) => a == b,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Bytes(a), Self::Bytes(b)) => a == b,
            (Self::Enum(a), Self::Enum(b)) => a == b,
            (Self::Message(a), Self::Message(b)) => a == b,
            _ => false,
        }
    }
}

impl Value {
    pub(crate) fn is_implicit_default(&self) -> bool {
        match self {
            Self::Double(v) => v.to_bits() == 0f64.to_bits(),
            Self::Float(v) => v.to_bits() == 0f32.to_bits(),
            Self::Int32(v) | Self::Enum(v) => *v == 0,
            Self::Int64(v) => *v == 0,
            Self::Uint32(v) => *v == 0,
            Self::Uint64(v) => *v == 0,
            Self::Bool(v) => !*v,
            Self::String(v) => v.is_empty(),
            Self::Bytes(v) => v.is_empty(),
            Self::Message(_) => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MergeSource {
    Message,
    ParsedFields,
}

impl MergeSource {
    fn copy_value(self, value: &Value) -> Value {
        // A new child is present even if every field in it is omitted.
        // This also applies to list elements and replacement map values.
        let (Self::Message, Value::Message(child)) = (self, value) else {
            return value.clone();
        };
        let mut copy = DynamicMessage::new(child.desc.clone());
        copy.pool = child.pool.clone();
        copy.merge_fields(child, self);
        Value::Message(copy)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FieldValue {
    Singular(Value),
    Repeated(Vec<Value>),
    Map(BTreeMap<MapKeyValue, Value>),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MapKeyValue {
    I32(i32),
    I64(i64),
    U32(u32),
    U64(u64),
    Bool(bool),
    String(ProtoString),
}

/// A protobuf message whose fields are described at runtime.
///
/// See [`DescriptorPool`] for a complete binary read, edit and write example.
#[derive(Clone)]
pub struct DynamicMessage {
    desc: Arc<MessageDescriptor>,
    pool: Option<Arc<DescriptorPool>>,
    fields: BTreeMap<u32, FieldValue>,
    unknown: UnknownFields,
}

fn clear_siblings(fields: &mut BTreeMap<u32, FieldValue>, number: u32, members: &[u32]) {
    for other in members {
        if *other != number {
            fields.remove(other);
        }
    }
}

impl PartialEq for DynamicMessage {
    fn eq(&self, other: &Self) -> bool {
        self.desc.full_name == other.desc.full_name
            && self.fields == other.fields
            && self.unknown == other.unknown
    }
}

impl fmt::Debug for DynamicMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynamicMessage")
            .field("type", &self.desc.full_name)
            .field("fields", &self.fields)
            .finish()
    }
}

impl DynamicMessage {
    pub fn new(desc: Arc<MessageDescriptor>) -> Self {
        Self {
            desc,
            pool: None,
            fields: BTreeMap::new(),
            unknown: UnknownFields::default(),
        }
    }

    pub fn set_pool(&mut self, pool: Arc<DescriptorPool>) {
        self.pool = Some(pool);
    }

    pub fn pool(&self) -> Option<&Arc<DescriptorPool>> {
        self.pool.as_ref()
    }

    pub fn descriptor(&self) -> &Arc<MessageDescriptor> {
        &self.desc
    }

    pub(crate) fn raw_fields(&self) -> &BTreeMap<u32, FieldValue> {
        &self.fields
    }

    /// Convert a generated message using its protobuf full name in `pool`.
    ///
    /// This serializes once and parses the wire data with the selected schema.
    /// Keep the pool for the lifetime of the application to reuse compiled
    /// tables. The pool must contain a wire-compatible version of the message.
    /// Bindings from Google's Rust generator can provide [`MessageName`] in
    /// the crate defining the generated type.
    pub fn from_message<M: Message + MessageName>(
        pool: Arc<DescriptorPool>,
        message: &M,
    ) -> Result<Self, SerializeError> {
        let desc = pool
            .get_message(M::FULL_NAME)
            .filter(|desc| desc.full_name == M::FULL_NAME)
            .ok_or_else(|| SerializeError::new("missing message descriptor"))?;
        Self::parse_with_pool(desc, Some(pool), &message.serialize()?)
            .map_err(|_| SerializeError::new("message does not match descriptor"))
    }

    /// Convert to a generated message through its binary parser. The protobuf
    /// full names must match even when two types share the same wire layout.
    pub fn to_message<M: Message + MessageName>(&self) -> Result<M, ParseError> {
        if self.desc.full_name != M::FULL_NAME {
            return Err(ParseError::new("message name mismatch"));
        }
        let bytes = self
            .serialize()
            .map_err(|_| ParseError::new("message serialization"))?;
        M::parse(&bytes)
    }

    /// Parse using the descriptor's linked types. Nonempty input compiles a field table per call.
    /// To reuse tables across messages, pass the owning pool to [`Self::parse_with_pool`].
    pub fn parse_with(desc: Arc<MessageDescriptor>, data: &[u8]) -> Result<Self, ParseError> {
        Self::parse_with_pool(desc, None, data)
    }

    /// Parse with an optional pool for nested type resolution. Passing the descriptor returned by
    /// that pool's [`DescriptorPool::get_message`] or [`DescriptorPool::register_message`]
    /// lets subsequent parses reuse its compiled table. Foreign descriptors are never cached.
    /// Empty input still checks required fields, even when no table is needed.
    pub fn parse_with_pool(
        desc: Arc<MessageDescriptor>,
        pool: Option<Arc<DescriptorPool>>,
        data: &[u8],
    ) -> Result<Self, ParseError> {
        Self::parse_with_pool_depth(desc, pool, data, 0, true)
    }

    #[inline]
    pub(crate) fn parse_with_pool_depth(
        desc: Arc<MessageDescriptor>,
        pool: Option<Arc<DescriptorPool>>,
        data: &[u8],
        depth: u32,
        enforce_required: bool,
    ) -> Result<Self, ParseError> {
        let mut msg = Self::new(desc);
        if data.is_empty() && msg.accepts_empty(pool.is_some(), enforce_required, depth) {
            msg.pool = pool;
        } else {
            msg.merge_in_pool(data, enforce_required, depth, pool)?;
        }
        Ok(msg)
    }

    pub fn unknown_fields(&self) -> &UnknownFields {
        &self.unknown
    }

    pub fn has(&self, number: u32) -> bool {
        self.fields.contains_key(&number)
    }

    pub fn get_singular(&self, number: u32) -> Option<&Value> {
        match self.fields.get(&number) {
            Some(FieldValue::Singular(v)) => Some(v),
            _ => None,
        }
    }

    pub fn get_repeated(&self, number: u32) -> Option<&[Value]> {
        match self.fields.get(&number) {
            Some(FieldValue::Repeated(v)) => Some(v),
            _ => None,
        }
    }

    pub fn get_map(&self, number: u32) -> Option<&BTreeMap<MapKeyValue, Value>> {
        match self.fields.get(&number) {
            Some(FieldValue::Map(v)) => Some(v),
            _ => None,
        }
    }

    pub fn set(&mut self, number: u32, value: Value) {
        self.clear_oneof_siblings(number);
        self.fields.insert(number, FieldValue::Singular(value));
    }

    fn clear_oneof_siblings(&mut self, number: u32) {
        if let Some(members) = self
            .desc
            .field(number)
            .and_then(|field| field.oneof_index)
            .and_then(|index| self.desc.oneofs.get(index as usize))
        {
            clear_siblings(&mut self.fields, number, members);
        }
    }

    /// Unknown-field sink for the table-driven parse loop.
    pub(crate) fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }

    /// Singular assignment with pre-resolved oneof membership from the parse
    /// table. Identical to [`Self::set`] without the descriptor lookup.
    pub(crate) fn set_prepared(&mut self, number: u32, oneof: Option<&[u32]>, value: Value) {
        self.clear_prepared_oneof(number, oneof);
        self.fields.insert(number, FieldValue::Singular(value));
    }

    pub(crate) fn clear_prepared_oneof(&mut self, number: u32, oneof: Option<&[u32]>) {
        if let Some(members) = oneof {
            clear_siblings(&mut self.fields, number, members);
        }
    }

    /// Reuse a singular child's final storage while parsing another occurrence.
    /// The flag identifies a new child to discard if its wire parse fails.
    /// The caller clears oneof siblings once the occurrence parses correctly.
    pub(crate) fn message_mut_prepared(
        &mut self,
        number: u32,
        desc: Arc<MessageDescriptor>,
        pool: Option<&Arc<DescriptorPool>>,
    ) -> Result<(&mut DynamicMessage, bool), ParseError> {
        let created = !matches!(
            self.fields.get(&number),
            Some(FieldValue::Singular(Value::Message(_)))
        );
        if created {
            let mut child = Self::new(desc);
            child.pool = pool.cloned();
            self.fields
                .insert(number, FieldValue::Singular(Value::Message(child)));
        }
        match self.fields.get_mut(&number) {
            Some(FieldValue::Singular(Value::Message(child))) => Ok((child, created)),
            _ => Err(ParseError::new("dynamic message storage mismatch")),
        }
    }

    /// Move unknown fields out of the message (table-driver split contract).
    pub(crate) fn take_unknown(&mut self) -> UnknownFields {
        std::mem::take(&mut self.unknown)
    }

    pub fn set_extension(&mut self, number: u32, value: Value) {
        self.set(number, value);
    }

    pub fn get_extension(&self, number: u32) -> Option<&Value> {
        self.get_singular(number)
    }

    pub fn has_extension(&self, number: u32) -> bool {
        self.has(number)
    }

    pub fn clear_extension(&mut self, number: u32) {
        self.clear_field(number);
    }

    #[cfg(feature = "json")]
    pub fn to_json(&self) -> Result<String, SerializeError> {
        crate::json::encode(self)
    }

    #[cfg(feature = "json")]
    pub fn from_json(desc: Arc<MessageDescriptor>, json: &str) -> Result<Self, ParseError> {
        crate::json::decode(desc, json, false, None)
    }

    #[cfg(feature = "json")]
    pub fn from_json_ignore_unknown(
        desc: Arc<MessageDescriptor>,
        json: &str,
    ) -> Result<Self, ParseError> {
        crate::json::decode(desc, json, true, None)
    }

    #[cfg(feature = "json")]
    pub fn from_json_with_pool(
        desc: Arc<MessageDescriptor>,
        pool: Option<Arc<DescriptorPool>>,
        json: &str,
        ignore_unknown: bool,
    ) -> Result<Self, ParseError> {
        crate::json::decode(desc, json, ignore_unknown, pool)
    }

    #[cfg(feature = "text")]
    pub fn to_text(&self) -> Result<String, SerializeError> {
        crate::text::encode(self)
    }

    #[cfg(feature = "text")]
    pub fn to_text_with_unknown(&self) -> Result<String, SerializeError> {
        crate::text::encode_with_unknown(self)
    }

    #[cfg(feature = "text")]
    pub fn from_text(desc: Arc<MessageDescriptor>, text: &str) -> Result<Self, ParseError> {
        crate::text::decode(desc, text)
    }

    #[cfg(feature = "text")]
    pub fn from_text_with_pool(
        desc: Arc<MessageDescriptor>,
        pool: Option<Arc<DescriptorPool>>,
        text: &str,
    ) -> Result<Self, ParseError> {
        crate::text::decode_with_pool(desc, text, pool)
    }

    pub fn push(&mut self, number: u32, value: Value) {
        self.push_repeated(number, value);
    }

    /// Keep the destination available for the rest of a packed run.
    pub(crate) fn push_repeated(&mut self, number: u32, value: Value) -> &mut FieldValue {
        match self.fields.entry(number) {
            std::collections::btree_map::Entry::Occupied(e) => {
                let field = e.into_mut();
                if let FieldValue::Repeated(items) = field {
                    items.push(value);
                } else {
                    *field = FieldValue::Repeated(vec![value]);
                }
                field
            }
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(FieldValue::Repeated(vec![value]))
            }
        }
    }

    pub fn insert_map(&mut self, number: u32, key: MapKeyValue, value: Value) {
        match self.fields.entry(number) {
            std::collections::btree_map::Entry::Occupied(mut e) => match e.get_mut() {
                FieldValue::Map(m) => {
                    m.insert(key, value);
                }
                other => {
                    let mut m = BTreeMap::new();
                    m.insert(key, value);
                    *other = FieldValue::Map(m);
                }
            },
            std::collections::btree_map::Entry::Vacant(e) => {
                let mut m = BTreeMap::new();
                m.insert(key, value);
                e.insert(FieldValue::Map(m));
            }
        }
    }

    pub fn clear_field(&mut self, number: u32) {
        self.fields.remove(&number);
    }

    /// Without children to visit, only the root's required fields matter.
    fn accepts_empty(&self, pooled: bool, enforce_required: bool, depth: u32) -> bool {
        if !self.fields.is_empty() || depth > RECURSION_LIMIT {
            return false;
        }
        // Scanning a wide schema can cost more than a pool cache hit. Without
        // a pool we would compile the entire table on every call anyway.
        const MAX_POOLED_SCAN: usize = 16;
        let fields = &self.desc.fields;
        !enforce_required
            || ((!pooled || fields.len() <= MAX_POOLED_SCAN)
                && fields
                    .values()
                    .all(|field| field.cardinality != Cardinality::Required))
    }

    fn merge_bytes(
        &mut self,
        data: &[u8],
        enforce_required: bool,
        depth: u32,
    ) -> Result<(), ParseError> {
        if data.is_empty() && self.accepts_empty(self.pool.is_some(), enforce_required, depth) {
            return Ok(());
        }
        // Keep the pool on an existing message even when a merge fails.
        self.merge_in_pool(data, enforce_required, depth, self.pool.clone())
    }

    fn merge_in_pool(
        &mut self,
        data: &[u8],
        enforce_required: bool,
        depth: u32,
        pool: Option<Arc<DescriptorPool>>,
    ) -> Result<(), ParseError> {
        // PK-18: binary parsing runs on the shared table-driven engine. The
        // root table comes from the pool cache (or compiles fresh for
        // pool-less descriptors); nested types resolve through the per-parse
        // context, so no per-occurrence descriptor clones or pool lookups
        // remain on the hot path.
        // Borrow a cached root through the caller's pool for the entire
        // merge. An uncached root lives in this frame for the same duration.
        let local;
        let table = match pool
            .as_ref()
            .and_then(|p| p.inner.parse_tables.table_for(&self.desc))
        {
            Some(cached) => cached,
            None => {
                local = Arc::new(compile_dynamic_table(&self.desc));
                &local
            }
        };
        let mut ctx = DynamicParseCtx::new(pool.as_ref(), table);
        let mut pos = 0;
        merge_dynamic_loop(
            &mut ctx,
            table,
            self,
            data,
            &mut pos,
            depth,
            enforce_required,
            None,
        )?;
        // Fresh reads transfer the caller's pool to the result after validation.
        // Only an in-place merge needs a second handle during the parse.
        self.pool = pool;
        Ok(())
    }

    /// Binary map entries and text fragments retain every supplied field,
    /// including implicit defaults that a message would omit on serialization.
    pub(crate) fn merge_from_dyn(&mut self, src: &DynamicMessage) {
        self.merge_fields(src, MergeSource::ParsedFields);
    }

    fn merge_fields(&mut self, src: &DynamicMessage, source: MergeSource) {
        for (n, val) in &src.fields {
            match val {
                FieldValue::Singular(value) => {
                    if source == MergeSource::Message
                        && value.is_implicit_default()
                        && src
                            .desc
                            .field(*n)
                            .is_some_and(|field| field.presence == Presence::Implicit)
                    {
                        continue;
                    }
                    self.clear_oneof_siblings(*n);

                    if let Value::Message(child) = value {
                        if let Some(FieldValue::Singular(Value::Message(dst))) =
                            self.fields.get_mut(n)
                        {
                            dst.merge_fields(child, source);
                            continue;
                        }
                    }
                    self.fields
                        .insert(*n, FieldValue::Singular(source.copy_value(value)));
                }
                FieldValue::Repeated(items) => {
                    let copies = items.iter().map(|v| source.copy_value(v));
                    match self.fields.get_mut(n) {
                        Some(FieldValue::Repeated(dst)) => dst.extend(copies),
                        _ => {
                            self.fields
                                .insert(*n, FieldValue::Repeated(copies.collect()));
                        }
                    }
                }
                FieldValue::Map(items) => {
                    let copies = items.iter().map(|(k, v)| (k.clone(), source.copy_value(v)));
                    match self.fields.get_mut(n) {
                        Some(FieldValue::Map(dst)) => dst.extend(copies),
                        _ => {
                            self.fields.insert(*n, FieldValue::Map(copies.collect()));
                        }
                    }
                }
            }
        }
        self.unknown
            .fields
            .extend(src.unknown.fields.iter().cloned());
    }

    fn compute_size(&self) -> u64 {
        self.size_with(|_, _| {})
    }

    fn size_with<'a>(&'a self, mut remember: impl FnMut(&'a DynamicMessage, u64)) -> u64 {
        if self.fields.is_empty() {
            return self.unknown.encoded_len();
        }
        if self.desc.message_set_wire_format {
            return self.message_set_size() + self.unknown.encoded_len();
        }
        let mut n = 0u64;
        for (number, val) in &self.fields {
            if let Some(field) = self.desc.field(*number) {
                n += field_value_size(field, val, &mut remember);
            } else {
                n += untyped_size(*number, val);
            }
        }
        if !self.unknown.fields.is_empty() {
            n += self.unknown.encoded_len();
        }
        n
    }

    // Owned vectors can reserve the header and payload together. Passing
    // the reservation here keeps WireOut unchanged for caller-provided sinks.
    fn write_to<W: wire::WireOut>(&self, out: &mut W, reserve: impl Fn(&mut W, usize) + Copy) {
        self.write_with(out, reserve, |_, _, _| false);
    }

    // The callback returns true only after writing the entire field.
    // Fallback and recursive writes stay on the ordinary buffered path.
    fn write_with<W: wire::WireOut>(
        &self,
        out: &mut W,
        reserve: impl Fn(&mut W, usize) + Copy,
        try_write_child: impl Fn(&DynamicMessage, &mut W, &FieldDescriptor) -> bool + Copy,
    ) {
        // Skip the descriptor and map walk for empty and unknown-only messages.
        if self.fields.is_empty() {
            self.unknown.encode(out);
            return;
        }
        if self.desc.message_set_wire_format {
            self.write_message_set(out);
            self.unknown.encode(out);
            return;
        }
        for (number, val) in &self.fields {
            if let Some(field) = self.desc.field(*number) {
                write_field_value(field, val, out, reserve, try_write_child);
            } else {
                write_untyped(*number, val, out);
            }
        }
        self.unknown.encode(out);
    }

    // Keep the single-field writer out of the general path. Resolving the
    // field once saves a second descriptor lookup even for nonpacked values.
    #[inline(never)]
    fn encode_one<W: wire::WireOut>(&self, out: &mut W) -> Result<(), SerializeError> {
        let Some((&number, value)) = self.fields.first_key_value() else {
            return self.encode_fields(out);
        };
        if self.desc.message_set_wire_format {
            return self.encode_fields(out);
        }
        let Some(field) = self.desc.field(number) else {
            return self.encode_fields(out);
        };

        let unknown = self.unknown.encoded_len();
        match value {
            FieldValue::Repeated(items) if field.packed && field.field_type.is_packable() => {
                // The length and writer skip the same mismatched variants.
                // A zero-length payload contributes no tag or length prefix.
                let (len, write) = packed_payload::<W>(field.field_type, items);
                let size = if len == 0 {
                    0
                } else {
                    key_len_value_len(field.number, len)
                };
                wire::check_size(size + unknown)?;
                if len != 0 {
                    wire::encode_len_header(out, field.number, len);
                    write(items, out);
                }
            }
            _ => {
                let mut child = None;
                let size = field_value_size(field, value, &mut |m, len| child = Some((m, len)));
                wire::check_size(size + unknown)?;
                // Only a singular, length-prefixed child can be remembered
                // here. Writing it directly keeps the general writer free
                // to inline its own child path for short mixed records.
                if let Some((m, len)) = child {
                    wire::encode_len_header(out, field.number, len);
                    m.write_to(out, |_, _| {});
                } else {
                    write_field_value(field, value, out, |_, _| {}, |_, _, _| false);
                }
            }
        }
        self.unknown.encode(out);
        Ok(())
    }

    fn encode_fields(&self, out: &mut impl wire::WireOut) -> Result<(), SerializeError> {
        // Keep the last singular child's length from preflight. Match by
        // identity so siblings cannot swap prefixes. Descendants stay on
        // the original writer, with no further size walks.
        let mut last = None;
        let total = self.size_with(|m, len| last = Some((m, len)));
        wire::check_size(total)?;
        self.write_with(
            out,
            |_, _| {},
            |m, out, field| {
                let Some((_, len)) = last.filter(|(child, _)| std::ptr::eq(*child, m)) else {
                    return false;
                };
                m.write_prefixed(out, field.number, len);
                true
            },
        );
        Ok(())
    }

    // Look through just one field of an immediate child. Reuse the
    // packed length for both prefixes without sizing any descendants.
    fn try_write_single_field_child(&self, out: &mut Vec<u8>, parent: &FieldDescriptor) -> bool {
        if self.fields.len() != 1 || uses_group_encoding(parent) {
            return false;
        }
        let Some((&number, value)) = self.fields.first_key_value() else {
            return false;
        };
        if matches!(value, FieldValue::Singular(Value::Message(_)))
            || !self.unknown.fields.is_empty()
            || self.desc.message_set_wire_format
        {
            return false;
        }
        let Some(field) = self.desc.field(number) else {
            return false;
        };
        match value {
            FieldValue::Singular(value) => {
                if field.presence == Presence::Implicit && value.is_implicit_default() {
                    return false;
                }
                let len = scalar_size(field, value);
                out.reserve(key_len_value_len(parent.number, len) as usize);
                wire::encode_len_header(out, parent.number, len);
                write_scalar(field, value, out);
            }
            FieldValue::Repeated(items) if field.packed && field.field_type.is_packable() => {
                let (payload, write) = packed_payload::<Vec<u8>>(field.field_type, items);
                if payload == 0 {
                    // An omitted packed field still leaves a present child.
                    wire::encode_len_header(out, parent.number, 0);
                } else {
                    let len = key_len_value_len(field.number, payload);
                    wire::encode_len_header(out, parent.number, len);
                    out.reserve(len as usize);
                    wire::encode_len_header(out, field.number, payload);
                    write(items, out);
                }
            }
            _ => return false,
        }
        true
    }

    fn write_prefixed(&self, out: &mut impl wire::WireOut, number: u32, len: u64) {
        wire::encode_len_header(out, number, len);
        self.write_to(out, |_, _| {});
    }

    fn message_set_items(&self) -> impl Iterator<Item = (u32, &DynamicMessage)> {
        self.fields
            .iter()
            .filter_map(|(&number, value)| match value {
                FieldValue::Singular(Value::Message(m)) => Some((number, m)),
                _ => None,
            })
    }

    fn message_set_size(&self) -> u64 {
        self.message_set_items()
            .map(|(number, m)| {
                tag_len(1, WIRE_SGROUP)
                    + tag_len(2, WIRE_VARINT)
                    + varint_len(u64::from(number))
                    + key_len_value_len(3, m.compute_size())
                    + tag_len(1, WIRE_EGROUP)
            })
            .sum()
    }

    fn write_message_set(&self, out: &mut impl crate::wire::WireOut) {
        for (number, m) in self.message_set_items() {
            let mut inner = Vec::new();
            m.write_to(&mut inner, Vec::reserve);
            encode_tag(out, 1, WIRE_SGROUP);
            encode_tag(out, 2, WIRE_VARINT);
            encode_varint(out, u64::from(number));
            encode_len_field(out, 3, &inner);
            encode_tag(out, 1, WIRE_EGROUP);
        }
    }
}

pub(crate) fn field_message_desc(
    field: &FieldDescriptor,
    pool: Option<&Arc<DescriptorPool>>,
) -> Result<Arc<MessageDescriptor>, ParseError> {
    if let (Some(tn), Some(pool)) = (field.type_name.as_deref(), pool) {
        if let Some(m) = pool.get_message(tn.trim_start_matches('.')) {
            return Ok(m);
        }
    }
    if let Some(m) = &field.message {
        return Ok(m.clone());
    }
    Err(ParseError::new("unresolved message type"))
}

pub(crate) fn value_to_map_key(v: &Value) -> Result<MapKeyValue, ParseError> {
    Ok(match v {
        Value::Int32(n) => MapKeyValue::I32(*n),
        Value::Int64(n) => MapKeyValue::I64(*n),
        Value::Uint32(n) => MapKeyValue::U32(*n),
        Value::Uint64(n) => MapKeyValue::U64(*n),
        Value::Bool(n) => MapKeyValue::Bool(*n),
        Value::String(s) => MapKeyValue::String(s.clone()),
        _ => return Err(ParseError::new("invalid map key type")),
    })
}

pub(crate) fn default_map_key(ty: FieldType) -> Result<MapKeyValue, ParseError> {
    Ok(match ty {
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => MapKeyValue::I32(0),
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => MapKeyValue::I64(0),
        FieldType::Uint32 | FieldType::Fixed32 => MapKeyValue::U32(0),
        FieldType::Uint64 | FieldType::Fixed64 => MapKeyValue::U64(0),
        FieldType::Bool => MapKeyValue::Bool(false),
        FieldType::String => MapKeyValue::String(ProtoString::new()),
        _ => return Err(ParseError::new("invalid map key type")),
    })
}

pub(crate) fn default_value(
    field: &FieldDescriptor,
    pool: Option<&Arc<DescriptorPool>>,
) -> Result<Value, ParseError> {
    Ok(match field.field_type {
        FieldType::Double => Value::Double(0.0),
        FieldType::Float => Value::Float(0.0),
        FieldType::Int32 | FieldType::Sint32 | FieldType::Sfixed32 => Value::Int32(0),
        FieldType::Int64 | FieldType::Sint64 | FieldType::Sfixed64 => Value::Int64(0),
        FieldType::Uint32 | FieldType::Fixed32 => Value::Uint32(0),
        FieldType::Uint64 | FieldType::Fixed64 => Value::Uint64(0),
        FieldType::Bool => Value::Bool(false),
        FieldType::String => Value::String(ProtoString::new()),
        FieldType::Bytes => Value::Bytes(ProtoBytes::new()),
        FieldType::Enum => Value::Enum(0),
        FieldType::Message | FieldType::Group => {
            let desc = field_message_desc(field, pool)?;
            Value::Message(DynamicMessage::new(desc))
        }
    })
}

fn synthetic(number: u32, v: &Value) -> FieldDescriptor {
    let ty = match v {
        Value::Double(_) => FieldType::Double,
        Value::Float(_) => FieldType::Float,
        Value::Int32(_) => FieldType::Int32,
        Value::Int64(_) => FieldType::Int64,
        Value::Uint32(_) => FieldType::Uint32,
        Value::Uint64(_) => FieldType::Uint64,
        Value::Bool(_) => FieldType::Bool,
        Value::String(_) => FieldType::String,
        Value::Bytes(_) => FieldType::Bytes,
        Value::Enum(_) => FieldType::Enum,
        Value::Message(_) => FieldType::Message,
    };
    let mut f = FieldDescriptor::new("ext", number, ty, Cardinality::Optional, Presence::Explicit);
    if let Value::Message(m) = v {
        f.message = Some(m.descriptor().clone());
    }
    f
}

// Synthetic descriptors have explicit presence. Size and write each value
// directly, without constructing a temporary FieldValue for each occurrence.
fn untyped_size(number: u32, val: &FieldValue) -> u64 {
    let size = |v: &Value| scalar_size(&synthetic(number, v), v);
    match val {
        FieldValue::Singular(v) => size(v),
        FieldValue::Repeated(items) => items.iter().map(size).sum(),
        FieldValue::Map(_) => 0,
    }
}

fn write_untyped(number: u32, val: &FieldValue, out: &mut impl wire::WireOut) {
    let mut emit = |v: &Value| write_scalar(&synthetic(number, v), v, out);
    match val {
        FieldValue::Singular(v) => emit(v),
        FieldValue::Repeated(items) => items.iter().for_each(emit),
        FieldValue::Map(_) => {}
    }
}

fn field_value_size<'a>(
    field: &FieldDescriptor,
    val: &'a FieldValue,
    remember: &mut impl FnMut(&'a DynamicMessage, u64),
) -> u64 {
    match val {
        FieldValue::Singular(Value::Message(m)) if !uses_group_encoding(field) => {
            let len = m.compute_size();
            remember(m, len);
            key_len_value_len(field.number, len)
        }
        FieldValue::Singular(v) => {
            if field.presence == Presence::Implicit && v.is_implicit_default() {
                0
            } else {
                scalar_size(field, v)
            }
        }
        FieldValue::Repeated(items) => {
            if field.packed && field.field_type.is_packable() {
                packed_field_size(field, items)
            } else {
                items.iter().map(|v| scalar_size(field, v)).sum()
            }
        }
        FieldValue::Map(items) => items
            .iter()
            .map(|(k, v)| key_len_value_len(field.number, map_entry_len(field, k, v)))
            .sum(),
    }
}

fn write_field_value<W: wire::WireOut>(
    field: &FieldDescriptor,
    val: &FieldValue,
    out: &mut W,
    reserve: impl FnOnce(&mut W, usize),
    try_write_child: impl Fn(&DynamicMessage, &mut W, &FieldDescriptor) -> bool + Copy,
) {
    match val {
        FieldValue::Singular(v) => {
            if field.presence == Presence::Implicit && v.is_implicit_default() {
                return;
            }
            if let Value::Message(m) = v {
                if try_write_child(m, out, field) {
                    return;
                }
            }
            write_scalar(field, v, out);
        }
        FieldValue::Repeated(items) => {
            if field.packed && field.field_type.is_packable() {
                let (payload, write) = packed_payload::<W>(field.field_type, items);
                if payload != 0 {
                    reserve(out, key_len_value_len(field.number, payload) as usize);
                    wire::encode_len_header(out, field.number, payload);
                    write(items, out);
                }
            } else {
                write_scalars(field, items, out);
            }
        }
        FieldValue::Map(items) => {
            for (k, v) in items {
                let mut payload = Vec::new();
                write_map_entry(field, k, v, &mut payload);
                encode_len_field(out, field.number, &payload);
            }
        }
    }
}

// Map entries suppress delimited encoding. A hand-built map may also
// omit the entry descriptor or one of its fields. Size and write must
// resolve the same wire type in all three cases.
fn map_field<'a>(
    field: &'a FieldDescriptor,
    number: u32,
    value: &Value,
) -> std::borrow::Cow<'a, FieldDescriptor> {
    use std::borrow::Cow;
    match field.message.as_ref().and_then(|entry| entry.field(number)) {
        Some(f) if !f.delimited => Cow::Borrowed(f),
        Some(f) => {
            let mut f = f.clone();
            f.delimited = false;
            Cow::Owned(f)
        }
        None => Cow::Owned(synthetic(number, value)),
    }
}

fn map_entry_len(field: &FieldDescriptor, key: &MapKeyValue, value: &Value) -> u64 {
    let kv = map_key_to_value(key);
    scalar_size(&map_field(field, 1, &kv), &kv) + scalar_size(&map_field(field, 2, value), value)
}

fn write_map_entry(
    field: &FieldDescriptor,
    key: &MapKeyValue,
    value: &Value,
    out: &mut impl crate::wire::WireOut,
) {
    let kv = map_key_to_value(key);
    write_scalar(&map_field(field, 1, &kv), &kv, out);
    write_scalar(&map_field(field, 2, value), value, out);
}

fn map_key_to_value(key: &MapKeyValue) -> Value {
    match key {
        MapKeyValue::I32(n) => Value::Int32(*n),
        MapKeyValue::I64(n) => Value::Int64(*n),
        MapKeyValue::U32(n) => Value::Uint32(*n),
        MapKeyValue::U64(n) => Value::Uint64(*n),
        MapKeyValue::Bool(n) => Value::Bool(*n),
        MapKeyValue::String(s) => Value::String(s.clone()),
    }
}

fn uses_group_encoding(field: &FieldDescriptor) -> bool {
    field.delimited || field.field_type == FieldType::Group
}

fn scalar_size(field: &FieldDescriptor, v: &Value) -> u64 {
    match v {
        Value::Message(m) if uses_group_encoding(field) => {
            tag_len(field.number, WIRE_SGROUP)
                + m.compute_size()
                + tag_len(field.number, WIRE_EGROUP)
        }
        Value::Message(m) => key_len_value_len(field.number, m.compute_size()),
        Value::String(s) => key_len_value_len(field.number, s.as_bytes().len() as u64),
        Value::Bytes(b) => key_len_value_len(field.number, b.as_bytes().len() as u64),
        other => {
            tag_len(field.number, field.field_type.default_wire())
                + packed_scalar_len(field.field_type, other)
        }
    }
}

// A fixed-width group uses at most 64 stack bytes and crosses the
// sink boundary once. After a mismatch or a partial group, let the
// scalar writer check every remaining value, including the first one.
#[inline(always)]
fn write_packed_values(ty: FieldType, mut items: &[Value], out: &mut impl wire::WireOut) {
    macro_rules! groups {
        ($variant:ident) => {
            while let [
                Value::$variant(a),
                Value::$variant(b),
                Value::$variant(c),
                Value::$variant(d),
                Value::$variant(e),
                Value::$variant(f),
                Value::$variant(g),
                Value::$variant(h),
                rest @ ..,
            ] = items
            {
                let block = [
                    a.to_le_bytes(),
                    b.to_le_bytes(),
                    c.to_le_bytes(),
                    d.to_le_bytes(),
                    e.to_le_bytes(),
                    f.to_le_bytes(),
                    g.to_le_bytes(),
                    h.to_le_bytes(),
                ];
                out.extend_from_slice(block.as_flattened());
                items = rest;
            }
        };
    }
    match ty {
        FieldType::Fixed32 => groups!(Uint32),
        FieldType::Fixed64 => groups!(Uint64),
        FieldType::Sfixed32 => groups!(Int32),
        FieldType::Sfixed64 => groups!(Int64),
        FieldType::Float => groups!(Float),
        FieldType::Double => groups!(Double),
        _ => {}
    }
    for v in items {
        write_packed_scalar(ty, v, out);
    }
}

type PackedWriter<W> = fn(&[Value], &mut W);

// Check a group before advancing. If a value has the wrong variant,
// include the whole mixed group in the remaining scalar pass.
#[inline(never)]
fn grouped_fixed_len(items: &[Value], width: u64, len: impl Fn(&Value) -> u64 + Copy) -> u64 {
    let mut rest = items;
    while let Some((chunk, tail)) = rest.split_first_chunk::<8>() {
        if !chunk.iter().all(|item| len(item) != 0) {
            break;
        }
        rest = tail;
    }
    (items.len() - rest.len()) as u64 * width + rest.iter().map(len).sum::<u64>()
}

#[inline(always)]
fn packed_field_size(field: &FieldDescriptor, items: &[Value]) -> u64 {
    let number = field.number;
    let ty = field.field_type;
    macro_rules! fixed {
        ($kind:ident) => {{
            let width = if FieldType::$kind.default_wire() == WIRE_I32 {
                4
            } else {
                8
            };
            let len = |v: &Value| packed_scalar_len(FieldType::$kind, v);
            match items {
                [only] => {
                    return if len(only) == 0 {
                        0
                    } else {
                        // A single fixed-width value has a one-byte length.
                        tag_len(number, WIRE_LEN) + 1 + width
                    };
                }
                _ if items.len() >= 8 => grouped_fixed_len(items, width, len),
                _ => items.iter().map(len).sum(),
            }
        }};
    }
    let payload = match ty {
        FieldType::Double => fixed!(Double),
        FieldType::Float => fixed!(Float),
        FieldType::Fixed64 => fixed!(Fixed64),
        FieldType::Sfixed64 => fixed!(Sfixed64),
        FieldType::Fixed32 => fixed!(Fixed32),
        FieldType::Sfixed32 => fixed!(Sfixed32),
        // The varint path reuses the writer's sizing loop. Naming a sink
        // here does not construct a vector or call the returned writer.
        _ => packed_payload::<Vec<u8>>(ty, items).0,
    };
    if payload == 0 {
        0
    } else {
        key_len_value_len(number, payload)
    }
}

// Select a length loop and its writer together. Both scalar helpers see
// the same constant field type. DynamicMessage::push accepts any Value,
// so each loop must still check the variant even on fixed-width fields.
// Inlining lets size-only callers discard the writer.
#[inline(always)]
fn packed_payload<W: wire::WireOut>(ty: FieldType, items: &[Value]) -> (u64, PackedWriter<W>) {
    macro_rules! codecs {
        ($($kind:ident),+ $(,)?) => {
            match ty {
                $(FieldType::$kind => (
                    // Avoid loop setup for a single fixed-width value.
                    match items {
                        [only] if matches!(FieldType::$kind.default_wire(), WIRE_I32 | WIRE_I64) => {
                            packed_scalar_len(FieldType::$kind, only)
                        }
                        _ => items.iter().map(|v| packed_scalar_len(FieldType::$kind, v)).sum(),
                    },
                    |values, out| write_packed_values(FieldType::$kind, values, out),
                ),)+
                FieldType::String | FieldType::Bytes | FieldType::Message | FieldType::Group => {
                    (0, |_, _| {})
                }
            }
        };
    }
    codecs!(
        Double, Float, Fixed32, Sfixed32, Fixed64, Sfixed64, Bool, Int32, Int64, Uint32, Uint64,
        Sint32, Sint64, Enum,
    )
}

// Keep both scalar matches visible to the packed loops. Out-of-line calls
// per element cost more than the temporary buffer this path avoids.
#[inline(always)]
fn packed_scalar_len(ty: FieldType, v: &Value) -> u64 {
    match (ty, v) {
        (FieldType::Double, Value::Double(_))
        | (FieldType::Fixed64, Value::Uint64(_))
        | (FieldType::Sfixed64, Value::Int64(_)) => 8,
        (FieldType::Float, Value::Float(_))
        | (FieldType::Fixed32, Value::Uint32(_))
        | (FieldType::Sfixed32, Value::Int32(_)) => 4,
        (FieldType::Bool, Value::Bool(b)) => varint_len(u64::from(*b)),
        (FieldType::Int32, Value::Int32(n)) => varint_len(*n as u64),
        (FieldType::Int64, Value::Int64(n)) => varint_len(*n as u64),
        (FieldType::Uint32, Value::Uint32(n)) => varint_len(u64::from(*n)),
        (FieldType::Uint64, Value::Uint64(n)) => varint_len(*n),
        (FieldType::Sint32, Value::Int32(n)) => varint_len(encode_zigzag32(*n)),
        (FieldType::Sint64, Value::Int64(n)) => varint_len(encode_zigzag64(*n)),
        (FieldType::Enum, Value::Enum(n)) => varint_len(*n as u64),
        (FieldType::String, Value::String(s)) => {
            varint_len(s.as_bytes().len() as u64) + s.as_bytes().len() as u64
        }
        (FieldType::Bytes, Value::Bytes(b)) => {
            varint_len(b.as_bytes().len() as u64) + b.as_bytes().len() as u64
        }
        _ => 0,
    }
}

fn write_scalar(field: &FieldDescriptor, v: &Value, out: &mut impl crate::wire::WireOut) {
    write_scalars(field, std::slice::from_ref(v), out);
}

fn write_scalars(field: &FieldDescriptor, values: &[Value], out: &mut impl crate::wire::WireOut) {
    for v in values {
        match v {
            Value::Message(m) if uses_group_encoding(field) => {
                encode_tag(out, field.number, WIRE_SGROUP);
                m.write_to(out, |_, _| {});
                encode_tag(out, field.number, WIRE_EGROUP);
            }
            Value::Message(m) => {
                let mut inner = Vec::new();
                m.write_to(&mut inner, Vec::reserve);
                encode_len_field(out, field.number, &inner);
            }
            Value::String(s) => encode_len_field(out, field.number, s.as_bytes()),
            Value::Bytes(b) => encode_len_field(out, field.number, b.as_bytes()),
            _ => {
                encode_tag(out, field.number, field.field_type.default_wire());
                write_packed_scalar(field.field_type, v, out);
            }
        }
    }
}

#[inline(always)]
fn write_packed_scalar(ty: FieldType, v: &Value, out: &mut impl crate::wire::WireOut) {
    match (ty, v) {
        (FieldType::Double, Value::Double(n)) => out.extend_from_slice(&n.to_bits().to_le_bytes()),
        (FieldType::Float, Value::Float(n)) => out.extend_from_slice(&n.to_bits().to_le_bytes()),
        (FieldType::Fixed64, Value::Uint64(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (FieldType::Sfixed64, Value::Int64(n)) => out.extend_from_slice(&(*n as u64).to_le_bytes()),
        (FieldType::Fixed32, Value::Uint32(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (FieldType::Sfixed32, Value::Int32(n)) => out.extend_from_slice(&(*n as u32).to_le_bytes()),
        (FieldType::Bool, Value::Bool(b)) => encode_varint(out, u64::from(*b)),
        (FieldType::Int32, Value::Int32(n)) => encode_varint(out, *n as u64),
        (FieldType::Int64, Value::Int64(n)) => encode_varint(out, *n as u64),
        (FieldType::Uint32, Value::Uint32(n)) => encode_varint(out, u64::from(*n)),
        (FieldType::Uint64, Value::Uint64(n)) => encode_varint(out, *n),
        (FieldType::Sint32, Value::Int32(n)) => encode_varint(out, encode_zigzag32(*n)),
        (FieldType::Sint64, Value::Int64(n)) => encode_varint(out, encode_zigzag64(*n)),
        (FieldType::Enum, Value::Enum(n)) => encode_varint(out, *n as u64),
        (FieldType::String, Value::String(s)) => {
            encode_varint(out, s.as_bytes().len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        (FieldType::Bytes, Value::Bytes(b)) => {
            encode_varint(out, b.as_bytes().len() as u64);
            out.extend_from_slice(b.as_bytes());
        }
        _ => {}
    }
}

// --- Message trait impls ----------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct DynamicMessageView<'msg> {
    inner: &'msg DynamicMessage,
}

impl Default for DynamicMessageView<'_> {
    fn default() -> Self {
        Self {
            inner: crate::gen_support::default_instance_of::<DynamicMessage>(),
        }
    }
}

pub struct DynamicMessageMut<'msg> {
    inner: &'msg mut DynamicMessage,
}

impl SealedInternal for DynamicMessage {}
impl crate::internal::EntityType for DynamicMessage {
    type Tag = crate::internal::entity_tag::MessageTag;
}
impl crate::IntoProxied<DynamicMessage> for DynamicMessageView<'_> {
    fn into_proxied(self, _: crate::__internal::Private) -> DynamicMessage {
        self.inner.clone()
    }
}
impl crate::IntoProxied<DynamicMessage> for DynamicMessageMut<'_> {
    fn into_proxied(self, _: crate::__internal::Private) -> DynamicMessage {
        self.inner.clone()
    }
}
impl Proxied for DynamicMessage {
    type View<'msg> = DynamicMessageView<'msg>;
}
impl MutProxied for DynamicMessage {
    type Mut<'msg> = DynamicMessageMut<'msg>;
}
impl AsView for DynamicMessage {
    type Proxied = Self;
    fn as_view(&self) -> DynamicMessageView<'_> {
        DynamicMessageView { inner: self }
    }
}
impl AsMut for DynamicMessage {
    type MutProxied = Self;
    fn as_mut(&mut self) -> DynamicMessageMut<'_> {
        DynamicMessageMut { inner: self }
    }
}

impl SealedInternal for DynamicMessageView<'_> {}
impl AsView for DynamicMessageView<'_> {
    type Proxied = DynamicMessage;
    fn as_view(&self) -> DynamicMessageView<'_> {
        *self
    }
}
impl<'msg> IntoView<'msg> for DynamicMessageView<'msg> {
    fn into_view<'shorter>(self) -> DynamicMessageView<'shorter>
    where
        'msg: 'shorter,
    {
        DynamicMessageView { inner: self.inner }
    }
}

impl SealedInternal for DynamicMessageMut<'_> {}
impl AsView for DynamicMessageMut<'_> {
    type Proxied = DynamicMessage;
    fn as_view(&self) -> DynamicMessageView<'_> {
        DynamicMessageView { inner: self.inner }
    }
}
impl AsMut for DynamicMessageMut<'_> {
    type MutProxied = DynamicMessage;
    fn as_mut(&mut self) -> DynamicMessageMut<'_> {
        DynamicMessageMut { inner: self.inner }
    }
}
impl<'msg> IntoView<'msg> for DynamicMessageMut<'msg> {
    fn into_view<'shorter>(self) -> DynamicMessageView<'shorter>
    where
        'msg: 'shorter,
    {
        DynamicMessageView { inner: self.inner }
    }
}
impl<'msg> IntoMut<'msg> for DynamicMessageMut<'msg> {
    fn into_mut<'shorter>(self) -> DynamicMessageMut<'shorter>
    where
        'msg: 'shorter,
    {
        DynamicMessageMut { inner: self.inner }
    }
}

impl Serialize for DynamicMessage {
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        let mut out = Vec::new();
        self.write_with(
            &mut out,
            Vec::reserve,
            DynamicMessage::try_write_single_field_child,
        );
        wire::check_size(out.len() as u64)?;
        Ok(out)
    }
    fn serialized_len(&self) -> usize {
        self.compute_size() as usize
    }
    fn encode(&self, out: &mut impl crate::wire::WireOut) -> Result<(), SerializeError> {
        match self.fields.len() {
            0 if self.unknown.fields.is_empty() => Ok(()),
            1 => self.encode_one(out),
            _ => self.encode_fields(out),
        }
    }
}

impl Serialize for DynamicMessageView<'_> {
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        self.inner.serialize()
    }
    fn serialized_len(&self) -> usize {
        self.inner.serialized_len()
    }
    fn encode(&self, out: &mut impl crate::wire::WireOut) -> Result<(), SerializeError> {
        self.inner.encode(out)
    }
}

impl Serialize for DynamicMessageMut<'_> {
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        self.inner.serialize()
    }
    fn serialized_len(&self) -> usize {
        self.inner.serialized_len()
    }
    fn encode(&self, out: &mut impl crate::wire::WireOut) -> Result<(), SerializeError> {
        self.inner.encode(out)
    }
}

impl Clear for DynamicMessage {
    fn clear(&mut self) {
        self.fields.clear();
        self.unknown.clear();
    }
}
impl Clear for DynamicMessageMut<'_> {
    fn clear(&mut self) {
        self.inner.clear();
    }
}

impl ClearAndParse for DynamicMessage {
    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.clear();
        self.merge_bytes(data, true, 0)
    }
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.clear();
        self.merge_bytes(data, false, 0)
    }
    fn merge_from_bytes(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.merge_bytes(data, true, 0)
    }
    fn merge_from_bytes_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.merge_bytes(data, false, 0)
    }
}
impl ClearAndParse for DynamicMessageMut<'_> {
    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.inner.clear_and_parse(data)
    }
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.inner.clear_and_parse_dont_enforce_required(data)
    }
    fn merge_from_bytes(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.inner.merge_from_bytes(data)
    }
    fn merge_from_bytes_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        self.inner.merge_from_bytes_dont_enforce_required(data)
    }
}

impl CopyFrom for DynamicMessage {
    fn copy_from(&mut self, src: impl AsView<Proxied = Self>) {
        let src = src.as_view();
        *self = src.inner.clone();
    }
}
impl CopyFrom for DynamicMessageMut<'_> {
    fn copy_from(&mut self, src: impl AsView<Proxied = DynamicMessage>) {
        let src = src.as_view();
        *self.inner = src.inner.clone();
    }
}

impl TakeFrom for DynamicMessage {
    fn take_from(&mut self, mut src: impl AsMut<MutProxied = Self>) {
        let src = src.as_mut();
        *self = std::mem::take(src.inner);
        // std::mem::take needs Default. Provide it.
    }
}

impl Default for DynamicMessage {
    fn default() -> Self {
        let desc = Arc::new(MessageDescriptor::builder("_Unset").build());
        Self::new(desc)
    }
}

impl TakeFrom for DynamicMessageMut<'_> {
    fn take_from(&mut self, mut src: impl AsMut<MutProxied = DynamicMessage>) {
        let src = src.as_mut();
        *self.inner = std::mem::take(src.inner);
    }
}

impl MergeFrom for DynamicMessage {
    fn merge_from(&mut self, src: impl AsView<Proxied = Self>) {
        let src = src.as_view();
        self.merge_fields(src.inner, MergeSource::Message);
    }
}
impl MergeFrom for DynamicMessageMut<'_> {
    fn merge_from(&mut self, src: impl AsView<Proxied = DynamicMessage>) {
        self.inner.merge_from(src);
    }
}

impl Message for DynamicMessage {
    type MessageView<'msg> = DynamicMessageView<'msg>;
    type MessageMut<'msg> = DynamicMessageMut<'msg>;
}
impl<'msg> MessageView<'msg> for DynamicMessageView<'msg> {
    type Message = DynamicMessage;
}
impl<'msg> MessageMut<'msg> for DynamicMessageMut<'msg> {
    type Message = DynamicMessage;
}

impl fmt::Debug for DynamicMessageMut<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.inner, f)
    }
}

// --- FileDescriptorSet bootstrap -------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct RawFeatures {
    presence: u32,
    enum_type: u32,
    repeated_encoding: u32,
    utf8: u32,
    message_encoding: u32,
    json_format: u32,
    naming_style: u32,
    default_symbol_visibility: u32,
}

const VISIBILITY_LOCAL: u32 = 1;
const VISIBILITY_EXPORT: u32 = 2;
const DEFAULT_VISIBILITY_STRICT: u32 = 4;

fn parse_declared_visibility(bytes: &[u8], pos: &mut usize) -> Result<u32, ParseError> {
    match decode_varint(bytes, pos)? {
        0 => Ok(0),
        1 => Ok(VISIBILITY_LOCAL),
        2 => Ok(VISIBILITY_EXPORT),
        _ => Err(ParseError::new("unknown symbol visibility")),
    }
}

fn resolve_visibility(declared: u32, default: u32, nested: bool) -> Result<u32, ParseError> {
    match declared {
        VISIBILITY_LOCAL | VISIBILITY_EXPORT => Ok(declared),
        0 => match default {
            1 => Ok(VISIBILITY_EXPORT),
            2 if nested => Ok(VISIBILITY_LOCAL),
            2 => Ok(VISIBILITY_EXPORT),
            3 | DEFAULT_VISIBILITY_STRICT => Ok(VISIBILITY_LOCAL),
            _ => Err(ParseError::new("unresolved default symbol visibility")),
        },
        _ => Err(ParseError::new("unknown symbol visibility")),
    }
}

impl RawFeatures {
    fn merge(self, over: Self) -> Self {
        Self {
            presence: if over.presence != 0 {
                over.presence
            } else {
                self.presence
            },
            enum_type: if over.enum_type != 0 {
                over.enum_type
            } else {
                self.enum_type
            },
            repeated_encoding: if over.repeated_encoding != 0 {
                over.repeated_encoding
            } else {
                self.repeated_encoding
            },
            utf8: if over.utf8 != 0 { over.utf8 } else { self.utf8 },
            message_encoding: if over.message_encoding != 0 {
                over.message_encoding
            } else {
                self.message_encoding
            },
            json_format: if over.json_format != 0 {
                over.json_format
            } else {
                self.json_format
            },
            naming_style: if over.naming_style != 0 {
                over.naming_style
            } else {
                self.naming_style
            },
            default_symbol_visibility: if over.default_symbol_visibility != 0 {
                over.default_symbol_visibility
            } else {
                self.default_symbol_visibility
            },
        }
    }
}

fn edition_defaults(syntax: &str, edition: i32) -> RawFeatures {
    if syntax == "proto3" || edition == 999 {
        RawFeatures {
            presence: 2,
            enum_type: 1,
            repeated_encoding: 1,
            utf8: 2,
            message_encoding: 1,
            json_format: 1,
            naming_style: 2,
            default_symbol_visibility: 1,
        }
    } else if edition == 1001 {
        RawFeatures {
            presence: 1,
            enum_type: 1,
            repeated_encoding: 1,
            utf8: 2,
            message_encoding: 1,
            json_format: 1,
            naming_style: 1,
            default_symbol_visibility: 2,
        }
    } else if syntax == "editions" || edition == 1000 {
        RawFeatures {
            presence: 1,
            enum_type: 1,
            repeated_encoding: 1,
            utf8: 2,
            message_encoding: 1,
            json_format: 1,
            naming_style: 2,
            default_symbol_visibility: 1,
        }
    } else {
        RawFeatures {
            presence: 1,
            enum_type: 2,
            repeated_encoding: 2,
            utf8: 3,
            message_encoding: 1,
            json_format: 2,
            naming_style: 2,
            default_symbol_visibility: 1,
        }
    }
}

#[derive(Default)]
struct RawFile {
    name: String,
    package: String,
    syntax: String,
    edition: i32,
    features: RawFeatures,
    messages: Vec<RawMessage>,
    enums: Vec<RawEnum>,
    extensions: Vec<RawField>,
    services: Vec<RawService>,
    dependencies: Vec<String>,
    public_dependency: Vec<i32>,
    weak_dependency: Vec<i32>,
    options: Vec<DescriptorOption>,
    source_code_info: Option<SourceCodeInfo>,
    comments: Comments,
    deprecated: bool,
}

#[derive(Default, Clone)]
struct RawService {
    name: String,
    full_name: String,
    methods: Vec<MethodDescriptor>,
    method_features: Vec<RawFeatures>,
    features: RawFeatures,
    comments: Comments,
    deprecated: bool,
    options: Vec<DescriptorOption>,
}

#[derive(Default, Clone)]
struct RawField {
    name: String,
    number: u32,
    label: i32,
    ty: i32,
    type_name: String,
    json_name: String,
    proto3_optional: bool,
    packed: Option<bool>,
    oneof_index: Option<u32>,
    default_value: Option<String>,
    extendee: String,
    features: RawFeatures,
    full_ext_name: String,
    file_name: String,
    options: Vec<DescriptorOption>,
    comments: Comments,
    deprecated: bool,
}

#[derive(Default, Clone)]
struct RawMessage {
    name: String,
    full_name: String,
    fields: Vec<RawField>,
    nested: Vec<RawMessage>,
    is_map_entry: bool,
    syntax_proto3: bool,
    oneofs: Vec<RawOneof>,
    enums: Vec<RawEnum>,
    features: RawFeatures,
    declared_visibility: u32,
    effective_visibility: u32,
    extensions: Vec<RawField>,
    extension_ranges: Vec<(u32, u32)>,
    reserved_names: Vec<String>,
    has_namespace_range: bool,
    file_name: String,
    message_set_wire_format: bool,
    options: Vec<DescriptorOption>,
    comments: Comments,
    deprecated: bool,
}

#[derive(Default, Clone)]
struct RawOneof {
    name: String,
    features: RawFeatures,
}

#[derive(Default, Clone)]
struct RawEnum {
    name: String,
    full_name: String,
    file_name: String,
    values: Vec<(i32, String)>,
    value_features: Vec<RawFeatures>,
    closed: bool,
    features: RawFeatures,
    declared_visibility: u32,
    effective_visibility: u32,
    options: Vec<DescriptorOption>,
    comments: Comments,
    value_comments: BTreeMap<i32, Comments>,
    value_comments_by_name: BTreeMap<String, Comments>,
    deprecated: bool,
    deprecated_values: BTreeSet<i32>,
}

fn file_name_matches(wanted: &str, file_name: &str) -> bool {
    if wanted == file_name {
        return true;
    }
    let w = std::path::Path::new(wanted);
    let f = std::path::Path::new(file_name);
    w.file_name() == f.file_name() || wanted.ends_with(file_name) || file_name.ends_with(wanted)
}

// FileDescriptorProto.source_code_info (9) is optional tooling metadata.
// Compare the other fields on the wire so we cannot discard a difference in
// an option or future field that the current descriptor reader skips.
fn same_schema(mut left: &[u8], mut right: &[u8]) -> Result<bool, ParseError> {
    fn next<'a>(bytes: &mut &'a [u8]) -> Result<Option<&'a [u8]>, ParseError> {
        while !bytes.is_empty() {
            let mut pos = 0;
            let tag = decode_tag(bytes, &mut pos)?;
            wire::skip_field(bytes, &mut pos, tag.1)?;
            let (field, rest) = bytes.split_at(pos);
            *bytes = rest;
            if tag != (9, WIRE_LEN) {
                return Ok(Some(field));
            }
        }
        Ok(None)
    }
    loop {
        match (next(&mut left)?, next(&mut right)?) {
            (None, None) => return Ok(true),
            (Some(a), Some(b)) if a == b => {}
            _ => return Ok(false),
        }
    }
}

#[derive(Default)]
struct FileImports<'a> {
    files: Vec<RawFile>,
    by_name: BTreeMap<String, (usize, &'a [u8])>,
    seen: BTreeSet<&'a [u8]>,
}

impl<'a> FileImports<'a> {
    fn add(&mut self, bytes: &'a [u8]) -> Result<(), ParseError> {
        if !self.seen.insert(bytes) {
            return Ok(());
        }
        let file = parse_file(bytes)?;
        if let Some(&(index, other)) = self.by_name.get(&file.name) {
            if !same_schema(bytes, other)? {
                return Err(ParseError::new("conflicting file descriptors"));
            }
            if self.files[index].source_code_info.is_none() {
                self.files[index] = file;
            }
            return Ok(());
        }
        // Anonymous files in descriptor sets have no import identity.
        if !file.name.is_empty() {
            self.by_name
                .insert(file.name.clone(), (self.files.len(), bytes));
        }
        self.files.push(file);
        Ok(())
    }
}

fn parse_file_descriptor_set(bytes: &[u8]) -> Result<Vec<RawFile>, ParseError> {
    let mut imports = FileImports::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 1 && w == WIRE_LEN {
            imports.add(read_len_bytes(bytes, &mut pos)?)?;
        } else {
            wire::skip_field(bytes, &mut pos, w)?;
        }
    }
    Ok(imports.files)
}

fn descriptor_identifier_is_valid(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn validate_descriptor_identifier(name: &str) -> Result<(), ParseError> {
    if descriptor_identifier_is_valid(name) {
        Ok(())
    } else {
        Err(ParseError::new("invalid protobuf descriptor identifier"))
    }
}

fn parse_file(bytes: &[u8]) -> Result<RawFile, ParseError> {
    let mut file = RawFile::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => file.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => file.package = read_string(bytes, &mut pos)?,
            (3, WIRE_LEN) => file.dependencies.push(read_string(bytes, &mut pos)?),
            (10, WIRE_VARINT) => file
                .public_dependency
                .push(decode_varint(bytes, &mut pos)? as i32),
            (11, WIRE_VARINT) => file
                .weak_dependency
                .push(decode_varint(bytes, &mut pos)? as i32),
            (4, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                file.messages.push(parse_descriptor(payload, true)?);
            }
            (5, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                file.enums.push(parse_enum(payload, false)?);
            }
            (6, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                file.services.push(parse_service(payload)?);
            }
            (7, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                file.extensions.push(parse_field(payload)?);
            }
            (8, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (features, deprecated, options) = parse_file_options(payload)?;
                file.features = features;
                file.deprecated = deprecated;
                file.options = options;
            }
            (9, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                file.source_code_info = Some(parse_source_code_info(payload)?);
            }
            (12, WIRE_LEN) => file.syntax = read_string(bytes, &mut pos)?,
            (14, WIRE_VARINT) => {
                file.edition = i32::try_from(decode_varint(bytes, &mut pos)?)
                    .map_err(|_| ParseError::new("protobuf edition out of range"))?;
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    // A package is empty or a sequence of identifiers. Validate before adding
    // prefixes: leading dots or control bytes can otherwise create symbol
    // table keys that normal absolute-name lookup cannot resolve.
    if !file.package.is_empty() && !file.package.split('.').all(descriptor_identifier_is_valid) {
        return Err(ParseError::new("invalid protobuf descriptor package"));
    }
    // Edition 9999 is the known unstable conformance sentinel, not a future release.
    if (file.edition > 1001 && file.edition != 9999)
        || (file.syntax == "editions" && !matches!(file.edition, 1000 | 1001 | 9999))
        || (file.edition == 1001 && file.syntax != "editions")
        || (file.edition != 1001
            && file.features.default_symbol_visibility == DEFAULT_VISIBILITY_STRICT)
    {
        return Err(ParseError::new("unsupported or missing protobuf edition"));
    }
    if file.source_code_info.is_some() {
        attach_source_code_info(&mut file);
    }
    let defaults = edition_defaults(&file.syntax, file.edition);
    file.features = defaults.merge(file.features);
    let proto3 = file.syntax == "proto3" || file.edition == 999;
    mark_syntax(&mut file.messages, proto3, file.features, false)?;
    prefix_names(&mut file.messages, &file.package);
    for e in &mut file.enums {
        e.features = file.features.merge(e.features);
        e.closed = e.features.enum_type == 2;
        e.effective_visibility = resolve_visibility(
            e.declared_visibility,
            e.features.default_symbol_visibility,
            false,
        )?;
        e.file_name = file.name.clone();
        e.full_name = if file.package.is_empty() {
            e.name.clone()
        } else {
            format!("{}.{}", file.package, e.name)
        };
    }
    prefix_enums_in_messages(&mut file.messages)?;
    for ext in &mut file.extensions {
        if ext.extendee.starts_with('.') {
            ext.extendee = ext.extendee.trim_start_matches('.').to_string();
        } else if !file.package.is_empty() && !ext.extendee.contains('.') {
            ext.extendee = format!("{}.{}", file.package, ext.extendee);
        }
        ext.full_ext_name = if file.package.is_empty() {
            ext.name.clone()
        } else {
            format!("{}.{}", file.package, ext.name)
        };
        ext.file_name = file.name.clone();
    }
    stamp_file(&mut file.messages, &file.name);
    for svc in &mut file.services {
        svc.full_name = if file.package.is_empty() {
            svc.name.clone()
        } else {
            format!("{}.{}", file.package, svc.name)
        };
        for m in &mut svc.methods {
            m.input_type = m.input_type.trim_start_matches('.').to_string();
            m.output_type = m.output_type.trim_start_matches('.').to_string();
        }
    }
    if file.edition == 1001 {
        validate_edition2024_file(&file)?;
    }
    Ok(file)
}

#[derive(Clone, Copy)]
enum Edition2024NameCase {
    Title,
    LowerSnake,
    UpperSnake,
}

fn validate_edition2024_name(
    name: &str,
    naming_style: u32,
    case: Edition2024NameCase,
) -> Result<(), ParseError> {
    if naming_style == 2 {
        return Ok(());
    }
    if naming_style != 1 {
        return Err(ParseError::new("unresolved Edition 2024 naming style"));
    }
    let valid = match case {
        Edition2024NameCase::Title => {
            let mut bytes = name.bytes();
            bytes.next().is_some_and(|c| c.is_ascii_uppercase())
                && bytes.all(|c| c.is_ascii_alphanumeric())
        }
        Edition2024NameCase::LowerSnake => edition2024_snake_case(name, false),
        Edition2024NameCase::UpperSnake => edition2024_snake_case(name, true),
    };
    if valid {
        Ok(())
    } else {
        Err(ParseError::new("invalid Edition 2024 identifier"))
    }
}

fn edition2024_snake_case(name: &str, upper: bool) -> bool {
    let is_letter = |c: u8| {
        if upper {
            c.is_ascii_uppercase()
        } else {
            c.is_ascii_lowercase()
        }
    };
    let mut bytes = name.bytes();
    if !bytes.next().is_some_and(is_letter) {
        return false;
    }
    let mut underscore = false;
    for c in bytes {
        if c == b'_' {
            if underscore {
                return false;
            }
            underscore = true;
        } else if is_letter(c) {
            underscore = false;
        } else if c.is_ascii_digit() && !underscore {
            // Digits may follow a word, but not an underscore.
        } else {
            return false;
        }
    }
    !underscore
}

fn validate_edition2024_field(f: &RawField, parent: RawFeatures) -> Result<(), ParseError> {
    if !matches!(f.label, 1 | 3)
        || f.number == 0
        || f.number > 536_870_911
        || (19_000..=19_999).contains(&f.number)
        || matches!(FieldType::from_i32(f.ty), None | Some(FieldType::Group))
        || f.proto3_optional
        || f.packed.is_some()
        || f.options.iter().any(|option| option.number == 1)
    {
        return Err(ParseError::new("unsupported Edition 2024 field"));
    }
    validate_edition2024_name(
        &f.name,
        parent.merge(f.features).naming_style,
        Edition2024NameCase::LowerSnake,
    )
}

fn validate_edition2024_enum(en: &RawEnum) -> Result<(), ParseError> {
    validate_edition2024_name(
        &en.name,
        en.features.naming_style,
        Edition2024NameCase::Title,
    )?;
    for ((_, name), features) in en.values.iter().zip(&en.value_features) {
        validate_edition2024_name(
            name,
            en.features.merge(*features).naming_style,
            Edition2024NameCase::UpperSnake,
        )?;
    }
    Ok(())
}

fn validate_edition2024_message(msg: &RawMessage) -> Result<(), ParseError> {
    validate_edition2024_name(
        &msg.name,
        msg.features.naming_style,
        Edition2024NameCase::Title,
    )?;
    for field in msg.fields.iter().chain(&msg.extensions) {
        validate_edition2024_field(field, msg.features)?;
        if field
            .oneof_index
            .is_some_and(|index| index as usize >= msg.oneofs.len())
        {
            return Err(ParseError::new("unresolved Edition 2024 oneof"));
        }
    }
    for oneof in &msg.oneofs {
        validate_edition2024_name(
            &oneof.name,
            msg.features.merge(oneof.features).naming_style,
            Edition2024NameCase::LowerSnake,
        )?;
    }
    let strict = msg.features.default_symbol_visibility == DEFAULT_VISIBILITY_STRICT;
    // Upstream SymbolChecker permits a top-level local message reserving
    // 1 to max to act as a namespace for exported enums.
    let enum_namespace = msg.has_namespace_range
        && msg.effective_visibility == VISIBILITY_LOCAL
        && msg.fields.is_empty()
        && msg.extension_ranges.is_empty();
    for en in &msg.enums {
        if strict && !enum_namespace && en.declared_visibility == VISIBILITY_EXPORT {
            return Err(ParseError::new("STRICT forbids this nested enum export"));
        }
        validate_edition2024_enum(en)?;
    }
    for nested in &msg.nested {
        if strict && nested.declared_visibility == VISIBILITY_EXPORT {
            return Err(ParseError::new("STRICT forbids nested message exports"));
        }
        validate_edition2024_message(nested)?;
    }
    Ok(())
}

fn validate_edition2024_file(file: &RawFile) -> Result<(), ParseError> {
    if !file.weak_dependency.is_empty() || file.options.iter().any(|option| option.number == 10) {
        return Err(ParseError::new("unsupported Edition 2024 file option"));
    }
    for msg in &file.messages {
        validate_edition2024_message(msg)?;
    }
    for en in &file.enums {
        validate_edition2024_enum(en)?;
    }
    for ext in &file.extensions {
        validate_edition2024_field(ext, file.features)?;
    }
    for svc in &file.services {
        let features = file.features.merge(svc.features);
        validate_edition2024_name(&svc.name, features.naming_style, Edition2024NameCase::Title)?;
        // protoc uses TitleCase for RPC methods under STYLE2024.
        for (method, method_features) in svc.methods.iter().zip(&svc.method_features) {
            validate_edition2024_name(
                &method.name,
                features.merge(*method_features).naming_style,
                Edition2024NameCase::Title,
            )?;
        }
    }
    Ok(())
}

// Several source locations can share a path. Borrow the first available
// value of each component, keeping all raw locations in their original order.
#[derive(Default)]
struct CommentParts<'a> {
    leading: Option<&'a str>,
    trailing: Option<&'a str>,
    detached: &'a [String],
    span: &'a [i32],
}

impl CommentParts<'_> {
    fn to_comments(&self) -> Comments {
        let leading = self.leading.map(str::to_owned);
        let trailing = self.trailing.map(str::to_owned);
        Comments {
            leading_comments: leading.clone(),
            trailing_comments: trailing.clone(),
            leading_detached_comments: self.detached.to_vec(),
            leading,
            trailing,
            span: self.span.to_vec(),
        }
    }
}

type CommentIndex<'a> = BTreeMap<&'a [i32], CommentParts<'a>>;

fn attach_source_code_info(file: &mut RawFile) {
    let Some(sci) = file.source_code_info.as_ref() else {
        return;
    };
    let mut path_map = CommentIndex::new();
    for loc in &sci.locations {
        let parts = path_map.entry(loc.path.as_slice()).or_default();
        parts.leading = parts.leading.or(loc.leading_comments.as_deref());
        parts.trailing = parts.trailing.or(loc.trailing_comments.as_deref());
        if parts.detached.is_empty() {
            parts.detached = &loc.leading_detached_comments;
        }
        if parts.span.is_empty() {
            parts.span = &loc.span;
        }
    }

    let file_c = lookup_comments(&path_map, &[]);
    if !file_c.is_empty() {
        file.comments = file_c;
    } else {
        let syntax_c = lookup_comments(&path_map, &[12]);
        if !syntax_c.is_empty() {
            file.comments = syntax_c;
        } else {
            let pkg_c = lookup_comments(&path_map, &[2]);
            if !pkg_c.is_empty() {
                file.comments = pkg_c;
            }
        }
    }

    for (i, msg) in file.messages.iter_mut().enumerate() {
        let path = [4, i as i32];
        attach_message_comments(msg, &path, &path_map);
    }

    for (i, e) in file.enums.iter_mut().enumerate() {
        let path = [5, i as i32];
        attach_enum_comments(e, &path, &path_map);
    }

    for (i, svc) in file.services.iter_mut().enumerate() {
        let path = [6, i as i32];
        attach_service_comments(svc, &path, &path_map);
    }

    for (i, ext) in file.extensions.iter_mut().enumerate() {
        let path = [7, i as i32];
        ext.comments = lookup_comments(&path_map, &path);
    }
}

fn attach_message_comments(msg: &mut RawMessage, path: &[i32], path_map: &CommentIndex<'_>) {
    msg.comments = lookup_comments(path_map, path);

    for (j, field) in msg.fields.iter_mut().enumerate() {
        let mut field_path = path.to_vec();
        field_path.push(2);
        field_path.push(j as i32);
        field.comments = lookup_comments(path_map, &field_path);
    }

    for (j, nested) in msg.nested.iter_mut().enumerate() {
        let mut nested_path = path.to_vec();
        nested_path.push(3);
        nested_path.push(j as i32);
        attach_message_comments(nested, &nested_path, path_map);
    }

    for (j, e) in msg.enums.iter_mut().enumerate() {
        let mut enum_path = path.to_vec();
        enum_path.push(4);
        enum_path.push(j as i32);
        attach_enum_comments(e, &enum_path, path_map);
    }

    for (j, ext) in msg.extensions.iter_mut().enumerate() {
        let mut ext_path = path.to_vec();
        ext_path.push(6);
        ext_path.push(j as i32);
        ext.comments = lookup_comments(path_map, &ext_path);
    }
}

fn attach_enum_comments(e: &mut RawEnum, path: &[i32], path_map: &CommentIndex<'_>) {
    e.comments = lookup_comments(path_map, path);

    for (j, val) in e.values.iter().enumerate() {
        let mut val_path = path.to_vec();
        val_path.push(2);
        val_path.push(j as i32);
        let comments = lookup_comments(path_map, &val_path);
        e.value_comments.insert(val.0, comments.clone());
        e.value_comments_by_name.insert(val.1.clone(), comments);
    }
}

fn attach_service_comments(svc: &mut RawService, path: &[i32], path_map: &CommentIndex<'_>) {
    svc.comments = lookup_comments(path_map, path);

    for (j, method) in svc.methods.iter_mut().enumerate() {
        let mut method_path = path.to_vec();
        method_path.push(2);
        method_path.push(j as i32);
        method.comments = lookup_comments(path_map, &method_path);
    }
}

fn lookup_comments(path_map: &CommentIndex<'_>, path: &[i32]) -> Comments {
    let declaration = path_map
        .get(path)
        .map(CommentParts::to_comments)
        .unwrap_or_default();
    if !declaration.is_empty() {
        return declaration;
    }

    // A name (field 1) can supply the comments. Keep the declaration's
    // span when available, even if the name covers only a single token.
    let mut name_path = path.to_vec();
    name_path.push(1);
    let name = path_map
        .get(name_path.as_slice())
        .map(CommentParts::to_comments)
        .unwrap_or_default();
    if declaration.span.is_empty() {
        name
    } else if name.is_empty() {
        declaration
    } else {
        Comments {
            span: declaration.span,
            ..name
        }
    }
}

fn parse_source_code_info(bytes: &[u8]) -> Result<SourceCodeInfo, ParseError> {
    let mut info = SourceCodeInfo::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                info.locations.push(parse_source_location(payload)?);
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    // File descriptors can retain these vectors for the process lifetime.
    info.locations.shrink_to_fit();
    Ok(info)
}

fn parse_source_location(bytes: &[u8]) -> Result<SourceLocation, ParseError> {
    let mut loc = SourceLocation::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let mut p_pos = 0;
                while p_pos < payload.len() {
                    let v = decode_varint(payload, &mut p_pos)? as i32;
                    loc.path.push(v);
                }
            }
            (1, WIRE_VARINT) => {
                let v = decode_varint(bytes, &mut pos)? as i32;
                loc.path.push(v);
            }
            (2, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let mut p_pos = 0;
                while p_pos < payload.len() {
                    let v = decode_varint(payload, &mut p_pos)? as i32;
                    loc.span.push(v);
                }
            }
            (2, WIRE_VARINT) => {
                let v = decode_varint(bytes, &mut pos)? as i32;
                loc.span.push(v);
            }
            (3, WIRE_LEN) => {
                loc.leading_comments = Some(read_string(bytes, &mut pos)?);
            }
            (4, WIRE_LEN) => {
                loc.trailing_comments = Some(read_string(bytes, &mut pos)?);
            }
            (6, WIRE_LEN) => {
                loc.leading_detached_comments
                    .push(read_string(bytes, &mut pos)?);
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    loc.path.shrink_to_fit();
    loc.span.shrink_to_fit();
    loc.leading_detached_comments.shrink_to_fit();
    Ok(loc)
}

fn parse_service(bytes: &[u8]) -> Result<RawService, ParseError> {
    let mut svc = RawService::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => svc.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (method, features) = parse_method(payload)?;
                svc.methods.push(method);
                svc.method_features.push(features);
            }
            (3, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (deprecated, features, options) = parse_service_options(payload)?;
                svc.deprecated = deprecated;
                svc.features = features;
                svc.options = options;
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&svc.name)?;
    Ok(svc)
}

fn parse_method(bytes: &[u8]) -> Result<(MethodDescriptor, RawFeatures), ParseError> {
    let mut m = MethodDescriptor::default();
    let mut features = RawFeatures::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => m.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => m.input_type = read_string(bytes, &mut pos)?,
            (3, WIRE_LEN) => m.output_type = read_string(bytes, &mut pos)?,
            (5, WIRE_VARINT) => m.client_streaming = decode_varint(bytes, &mut pos)? != 0,
            (6, WIRE_VARINT) => m.server_streaming = decode_varint(bytes, &mut pos)? != 0,
            (4, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (deprecated, method_features, options) = parse_method_options(payload)?;
                m.deprecated = deprecated;
                features = method_features;
                m.options = options;
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&m.name)?;
    Ok((m, features))
}

fn stamp_file(msgs: &mut [RawMessage], file_name: &str) {
    for m in msgs {
        m.file_name = file_name.to_string();
        stamp_file(&mut m.nested, file_name);
        for e in &mut m.enums {
            e.file_name = file_name.to_string();
        }
        for ext in &mut m.extensions {
            ext.full_ext_name = format!("{}.{}", m.full_name, ext.name);
            ext.file_name = file_name.to_string();
        }
    }
}

fn prefix_enums_in_messages(msgs: &mut [RawMessage]) -> Result<(), ParseError> {
    for m in msgs {
        for e in &mut m.enums {
            e.features = m.features.merge(e.features);
            e.closed = e.features.enum_type == 2;
            e.effective_visibility = resolve_visibility(
                e.declared_visibility,
                e.features.default_symbol_visibility,
                true,
            )?;
            e.full_name = format!("{}.{}", m.full_name, e.name);
        }
        prefix_enums_in_messages(&mut m.nested)?;
    }
    Ok(())
}

fn parse_descriptor(bytes: &[u8], top_level: bool) -> Result<RawMessage, ParseError> {
    let mut msg = RawMessage::default();
    let mut reserved_range = None;
    let mut multiple_ranges = false;
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => msg.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                msg.fields.push(parse_field(payload)?);
            }
            (3, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                msg.nested.push(parse_descriptor(payload, false)?);
            }
            (4, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                msg.enums.push(parse_enum(payload, false)?);
            }
            (5, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                if let Some(range) = parse_extension_range(payload)? {
                    msg.extension_ranges.push(range);
                }
            }
            (6, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                msg.extensions.push(parse_field(payload)?);
            }
            (8, WIRE_LEN) => {
                msg.oneofs
                    .push(parse_oneof(read_len_bytes(bytes, &mut pos)?)?);
            }
            (7, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (map_entry, message_set, deprecated, features, options) =
                    parse_message_options(payload)?;
                msg.is_map_entry = map_entry;
                msg.message_set_wire_format = message_set;
                msg.deprecated = deprecated;
                msg.features = features;
                msg.options = options;
            }
            (9, WIRE_LEN) if top_level => {
                let range = read_len_bytes(bytes, &mut pos)?;
                multiple_ranges |= reserved_range.replace(range).is_some();
            }
            (10, WIRE_LEN) => msg.reserved_names.push(read_string(bytes, &mut pos)?),
            (11, WIRE_VARINT) => {
                msg.declared_visibility = parse_declared_visibility(bytes, &mut pos)?;
            }
            (11, _) => return Err(ParseError::new("invalid message visibility wire type")),
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&msg.name)?;
    // Inspect a reserved range only for a potential exported enum namespace.
    if let Some(range) = reserved_range {
        msg.has_namespace_range = !multiple_ranges
            && msg
                .enums
                .iter()
                .any(|en| en.declared_visibility == VISIBILITY_EXPORT)
            && reserves_all_fields(range)?;
    }
    Ok(msg)
}

fn parse_oneof(bytes: &[u8]) -> Result<RawOneof, ParseError> {
    let mut oneof = RawOneof::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => oneof.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => {
                let options = read_len_bytes(bytes, &mut pos)?;
                let mut options_pos = 0;
                while options_pos < options.len() {
                    let (n, w) = decode_tag(options, &mut options_pos)?;
                    if n == 1 && w == WIRE_LEN {
                        oneof.features = oneof.features.merge(parse_features(
                            read_len_bytes(options, &mut options_pos)?,
                            FeatureTarget::Oneof,
                        )?);
                    } else if n == 1 {
                        return Err(ParseError::new("invalid OneofOptions.features wire type"));
                    } else {
                        wire::skip_field(options, &mut options_pos, w)?;
                    }
                }
            }
            (2, _) => return Err(ParseError::new("invalid oneof options wire type")),
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&oneof.name)?;
    Ok(oneof)
}

fn parse_field(bytes: &[u8]) -> Result<RawField, ParseError> {
    let mut f = RawField::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => f.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => f.extendee = read_string(bytes, &mut pos)?,
            (3, WIRE_VARINT) => {
                f.number = u32::try_from(decode_varint(bytes, &mut pos)?)
                    .map_err(|_| ParseError::new("field number out of range"))?;
            }
            (4, WIRE_VARINT) => {
                f.label = i32::try_from(decode_varint(bytes, &mut pos)?)
                    .map_err(|_| ParseError::new("field label out of range"))?;
            }
            (5, WIRE_VARINT) => {
                f.ty = i32::try_from(decode_varint(bytes, &mut pos)?)
                    .map_err(|_| ParseError::new("field type out of range"))?;
            }
            (6, WIRE_LEN) => f.type_name = read_string(bytes, &mut pos)?,
            (7, WIRE_LEN) => f.default_value = Some(read_string(bytes, &mut pos)?),
            (9, WIRE_VARINT) => {
                f.oneof_index = Some(
                    u32::try_from(decode_varint(bytes, &mut pos)?)
                        .map_err(|_| ParseError::new("oneof index out of range"))?,
                );
            }
            (10, WIRE_LEN) => f.json_name = read_string(bytes, &mut pos)?,
            (8, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (packed, deprecated, features, options) = parse_field_options(payload)?;
                f.packed = packed;
                f.deprecated = deprecated;
                f.features = features;
                f.options = options;
            }
            (17, WIRE_VARINT) => f.proto3_optional = decode_varint(bytes, &mut pos)? != 0,
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&f.name)?;
    Ok(f)
}

fn parse_message_options(
    bytes: &[u8],
) -> Result<(bool, bool, bool, RawFeatures, Vec<DescriptorOption>), ParseError> {
    let mut map_entry = false;
    let mut message_set = false;
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_VARINT) => message_set = decode_varint(bytes, &mut pos)? != 0,
            (3, WIRE_VARINT) => deprecated = decode_varint(bytes, &mut pos)? != 0,
            (7, WIRE_VARINT) => map_entry = decode_varint(bytes, &mut pos)? != 0,
            (12, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                features = features.merge(parse_features(payload, FeatureTarget::Message)?);
            }
            (12, _) => return Err(ParseError::new("invalid MessageOptions.features wire type")),
            _ => options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            }),
        }
    }
    Ok((map_entry, message_set, deprecated, features, options))
}

fn parse_field_options(
    bytes: &[u8],
) -> Result<(Option<bool>, bool, RawFeatures, Vec<DescriptorOption>), ParseError> {
    let mut packed = None;
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (2, WIRE_VARINT) => packed = Some(decode_varint(bytes, &mut pos)? != 0),
            (3, WIRE_VARINT) => deprecated = decode_varint(bytes, &mut pos)? != 0,
            (21, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                features = features.merge(parse_features(payload, FeatureTarget::Field)?);
            }
            (21, _) => return Err(ParseError::new("invalid FieldOptions.features wire type")),
            _ => options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            }),
        }
    }
    Ok((packed, deprecated, features, options))
}

fn capture_option_value(bytes: &[u8], pos: &mut usize, w: u32) -> Result<Vec<u8>, ParseError> {
    match w {
        WIRE_VARINT => {
            let v = decode_varint(bytes, pos)?;
            let mut out = Vec::new();
            encode_varint(&mut out, v);
            Ok(out)
        }
        WIRE_LEN => Ok(read_len_bytes(bytes, pos)?.to_vec()),
        WIRE_I32 => {
            let v = read_fixed32(bytes, pos)?;
            Ok(v.to_le_bytes().to_vec())
        }
        WIRE_I64 => {
            let v = read_fixed64(bytes, pos)?;
            Ok(v.to_le_bytes().to_vec())
        }
        _ => {
            wire::skip_field(bytes, pos, w)?;
            Ok(Vec::new())
        }
    }
}

fn parse_file_options(
    bytes: &[u8],
) -> Result<(RawFeatures, bool, Vec<DescriptorOption>), ParseError> {
    let mut features = RawFeatures::default();
    let mut deprecated = false;
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 50 {
            if w != WIRE_LEN {
                return Err(ParseError::new("invalid FileOptions.features wire type"));
            }
            let payload = read_len_bytes(bytes, &mut pos)?;
            features = features.merge(parse_features(payload, FeatureTarget::File)?);
        } else if n == 23 && w == WIRE_VARINT {
            deprecated = decode_varint(bytes, &mut pos)? != 0;
        } else {
            options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            });
        }
    }
    Ok((features, deprecated, options))
}

fn parse_enum_options(
    bytes: &[u8],
) -> Result<(bool, RawFeatures, Vec<DescriptorOption>), ParseError> {
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 7 {
            if w != WIRE_LEN {
                return Err(ParseError::new("invalid EnumOptions.features wire type"));
            }
            features = features.merge(parse_features(
                read_len_bytes(bytes, &mut pos)?,
                FeatureTarget::Enum,
            )?);
        } else if n == 3 && w == WIRE_VARINT {
            deprecated = decode_varint(bytes, &mut pos)? != 0;
        } else {
            options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            });
        }
    }
    Ok((deprecated, features, options))
}

fn parse_method_options(
    bytes: &[u8],
) -> Result<(bool, RawFeatures, Vec<DescriptorOption>), ParseError> {
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 35 {
            if w != WIRE_LEN {
                return Err(ParseError::new("invalid MethodOptions.features wire type"));
            }
            features = features.merge(parse_features(
                read_len_bytes(bytes, &mut pos)?,
                FeatureTarget::Method,
            )?);
        } else if n == 33 && w == WIRE_VARINT {
            deprecated = decode_varint(bytes, &mut pos)? != 0;
        } else {
            options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            });
        }
    }
    Ok((deprecated, features, options))
}

fn parse_service_options(
    bytes: &[u8],
) -> Result<(bool, RawFeatures, Vec<DescriptorOption>), ParseError> {
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut options = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 34 && w == WIRE_LEN {
            features = features.merge(parse_features(
                read_len_bytes(bytes, &mut pos)?,
                FeatureTarget::Service,
            )?);
        } else if n == 34 {
            return Err(ParseError::new("invalid ServiceOptions.features wire type"));
        } else if n == 33 && w == WIRE_VARINT {
            deprecated = decode_varint(bytes, &mut pos)? != 0;
        } else {
            options.push(DescriptorOption {
                number: n,
                value: capture_option_value(bytes, &mut pos, w)?,
            });
        }
    }
    Ok((deprecated, features, options))
}

#[derive(Clone, Copy)]
enum FeatureTarget {
    File,
    Message,
    Field,
    Enum,
    EnumValue,
    Oneof,
    ExtensionRange,
    Service,
    Method,
}

fn parse_features(bytes: &[u8], target: FeatureTarget) -> Result<RawFeatures, ParseError> {
    let mut f = RawFeatures::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if (1000..=1004).contains(&n) && w == WIRE_LEN {
            // Language-specific feature extensions do not affect Rust wire semantics.
            wire::skip_field(bytes, &mut pos, w)?;
            continue;
        }
        let allowed = match n {
            1 | 3..=5 => matches!(target, FeatureTarget::File | FeatureTarget::Field),
            2 => matches!(target, FeatureTarget::File | FeatureTarget::Enum),
            6 => matches!(
                target,
                FeatureTarget::File | FeatureTarget::Message | FeatureTarget::Enum
            ),
            7 => true,
            8 => matches!(target, FeatureTarget::File),
            _ => return Err(ParseError::new("unrecognized protobuf feature")),
        };
        if !allowed || w != WIRE_VARINT {
            return Err(ParseError::new(
                "invalid protobuf feature target or wire type",
            ));
        }
        let v = u32::try_from(decode_varint(bytes, &mut pos)?)
            .map_err(|_| ParseError::new("protobuf feature value out of range"))?;
        let valid = match n {
            1 => matches!(v, 1..=3),
            2 | 3 | 5 | 6 | 7 => matches!(v, 1 | 2),
            4 => matches!(v, 2 | 3),
            8 => matches!(v, 1..=DEFAULT_VISIBILITY_STRICT),
            _ => false,
        };
        if !valid {
            return Err(ParseError::new("unsupported protobuf feature value"));
        }
        match n {
            1 => f.presence = v,
            2 => f.enum_type = v,
            3 => f.repeated_encoding = v,
            4 => f.utf8 = v,
            5 => f.message_encoding = v,
            6 => f.json_format = v,
            7 => f.naming_style = v,
            8 => f.default_symbol_visibility = v,
            _ => return Err(ParseError::new("unrecognized protobuf feature")),
        }
    }
    Ok(f)
}

// DescriptorProto.ReservedRange has an exclusive end. Keep only the
// predicate needed for STRICT visibility, without storing any ranges.
fn reserves_all_fields(bytes: &[u8]) -> Result<bool, ParseError> {
    let (mut start, mut end, mut pos) = (0, 0, 0);
    while pos < bytes.len() {
        match decode_tag(bytes, &mut pos)? {
            (1, WIRE_VARINT) => start = decode_varint(bytes, &mut pos)?,
            (2, WIRE_VARINT) => end = decode_varint(bytes, &mut pos)?,
            (_, w) => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    Ok(start == 1 && end == u64::from(wire::MAX_FIELD_NUMBER) + 1)
}

fn parse_extension_range(bytes: &[u8]) -> Result<Option<(u32, u32)>, ParseError> {
    let mut start = 0u32;
    let mut end = 0u32;
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_VARINT) => start = decode_varint(bytes, &mut pos)? as u32,
            (2, WIRE_VARINT) => end = decode_varint(bytes, &mut pos)? as u32,
            (3, WIRE_LEN) => {
                let options = read_len_bytes(bytes, &mut pos)?;
                let mut options_pos = 0;
                while options_pos < options.len() {
                    let (n, w) = decode_tag(options, &mut options_pos)?;
                    if n == 50 && w == WIRE_LEN {
                        let _ = parse_features(
                            read_len_bytes(options, &mut options_pos)?,
                            FeatureTarget::ExtensionRange,
                        )?;
                    } else if n == 50 {
                        return Err(ParseError::new("invalid ExtensionRangeOptions.features"));
                    } else {
                        wire::skip_field(options, &mut options_pos, w)?;
                    }
                }
            }
            (3, _) => return Err(ParseError::new("invalid extension range options wire type")),
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    Ok(if end > start {
        Some((start, end))
    } else {
        None
    })
}

fn parse_enum(bytes: &[u8], closed: bool) -> Result<RawEnum, ParseError> {
    let mut e = RawEnum {
        closed,
        ..RawEnum::default()
    };
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => e.name = read_string(bytes, &mut pos)?,
            (2, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (num, name, dep, features) = parse_enum_value(payload)?;
                e.values.push((num, name));
                e.value_features.push(features);
                if dep {
                    e.deprecated_values.insert(num);
                }
            }
            (3, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                let (deprecated, features, options) = parse_enum_options(payload)?;
                e.deprecated = deprecated;
                e.features = features;
                e.options = options;
            }
            (6, WIRE_VARINT) => {
                e.declared_visibility = parse_declared_visibility(bytes, &mut pos)?;
            }
            (6, _) => return Err(ParseError::new("invalid enum visibility wire type")),
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&e.name)?;
    Ok(e)
}

fn parse_enum_value(bytes: &[u8]) -> Result<(i32, String, bool, RawFeatures), ParseError> {
    let mut name = String::new();
    let mut number = 0i32;
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        match (n, w) {
            (1, WIRE_LEN) => name = read_string(bytes, &mut pos)?,
            (2, WIRE_VARINT) => number = decode_varint(bytes, &mut pos)? as i32,
            (3, WIRE_LEN) => {
                let payload = read_len_bytes(bytes, &mut pos)?;
                (deprecated, features) = parse_enum_value_options(payload)?;
            }
            _ => wire::skip_field(bytes, &mut pos, w)?,
        }
    }
    validate_descriptor_identifier(&name)?;
    Ok((number, name, deprecated, features))
}

fn parse_enum_value_options(bytes: &[u8]) -> Result<(bool, RawFeatures), ParseError> {
    let mut deprecated = false;
    let mut features = RawFeatures::default();
    let mut pos = 0;
    while pos < bytes.len() {
        let (n, w) = decode_tag(bytes, &mut pos)?;
        if n == 2 && w == WIRE_LEN {
            features = features.merge(parse_features(
                read_len_bytes(bytes, &mut pos)?,
                FeatureTarget::EnumValue,
            )?);
        } else if n == 2 {
            return Err(ParseError::new(
                "invalid EnumValueOptions.features wire type",
            ));
        } else if n == 1 && w == WIRE_VARINT {
            deprecated = decode_varint(bytes, &mut pos)? != 0;
        } else {
            wire::skip_field(bytes, &mut pos, w)?;
        }
    }
    Ok((deprecated, features))
}

fn read_string(bytes: &[u8], pos: &mut usize) -> Result<String, ParseError> {
    let b = read_len_bytes(bytes, pos)?;
    Ok(String::from_utf8_lossy(b).into_owned())
}

fn mark_syntax(
    msgs: &mut [RawMessage],
    proto3: bool,
    features: RawFeatures,
    nested: bool,
) -> Result<(), ParseError> {
    for m in msgs {
        m.syntax_proto3 = proto3;
        m.features = features.merge(m.features);
        m.effective_visibility = resolve_visibility(
            m.declared_visibility,
            m.features.default_symbol_visibility,
            nested,
        )?;
        mark_syntax(&mut m.nested, proto3, m.features, true)?;
    }
    Ok(())
}

fn prefix_names(msgs: &mut [RawMessage], package: &str) {
    for m in msgs {
        m.full_name = if package.is_empty() {
            m.name.clone()
        } else {
            format!("{package}.{}", m.name)
        };
        prefix_names(&mut m.nested, &m.full_name);
    }
}

// Resolution only reads the parsed definitions. Borrow them here so indexing
// a parent does not copy its entire subtree, including every child's comments.
#[derive(Default)]
struct RawIndex<'a> {
    messages: BTreeMap<&'a str, &'a RawMessage>,
    enums: BTreeMap<&'a str, &'a RawEnum>,
    extensions: Vec<(RawFeatures, &'a RawField)>,
}

impl<'a> RawIndex<'a> {
    fn collect(
        &mut self,
        features: RawFeatures,
        messages: &'a [RawMessage],
        enums: &'a [RawEnum],
        extensions: &'a [RawField],
    ) -> Result<(), ParseError> {
        for e in enums {
            if self.messages.contains_key(e.full_name.as_str())
                || self.enums.insert(&e.full_name, e).is_some()
            {
                return Err(ParseError::new("duplicate type name"));
            }
        }
        for ext in extensions {
            self.extensions.push((features, ext));
        }
        for m in messages {
            if self.enums.contains_key(m.full_name.as_str())
                || self.messages.insert(&m.full_name, m).is_some()
            {
                return Err(ParseError::new("duplicate type name"));
            }
            self.collect(m.features, &m.nested, &m.enums, &m.extensions)?;
        }
        Ok(())
    }
}

fn check_visible_from_file(
    source_file: &str,
    target_file: &str,
    target_visibility: u32,
) -> Result<(), ParseError> {
    if source_file != target_file && target_visibility == VISIBILITY_LOCAL {
        Err(ParseError::new("cross-file reference to local symbol"))
    } else {
        Ok(())
    }
}

fn check_symbol_visible_from_file(
    source_file: &str,
    target_file: &str,
    full_name: &str,
    metadata: &BTreeMap<String, SymbolMetadata>,
) -> Result<(), ParseError> {
    let visibility = metadata
        .get(full_name)
        .ok_or_else(|| ParseError::new("unresolved symbol visibility"))?;
    check_visible_from_file(source_file, target_file, visibility.effective_visibility)
}

fn check_edition2024_reference(
    pool: &PoolInner,
    source_file: &str,
    imports: &BTreeSet<String>,
    name: &str,
    expected_type: FieldType,
) -> Result<(), ParseError> {
    let name = name.trim_start_matches('.');
    let target_file = match expected_type {
        FieldType::Message => pool.messages.get(name).map(|desc| desc.file_name.as_str()),
        FieldType::Enum => pool.enums.get(name).map(|desc| desc.file_name.as_str()),
        _ => return Err(ParseError::new("unsupported Edition 2024 reference type")),
    }
    .ok_or_else(|| ParseError::new("unresolved Edition 2024 type reference"))?;
    if source_file != target_file {
        if !imports.contains(target_file) {
            return Err(ParseError::new("Edition 2024 type is not imported"));
        }
        check_symbol_visible_from_file(source_file, target_file, name, &pool.symbol_metadata)?;
    }
    Ok(())
}

fn check_edition2024_field_references(
    field: &RawField,
    source_file: &str,
    imports: &BTreeSet<String>,
    pool: &PoolInner,
) -> Result<(), ParseError> {
    match FieldType::from_i32(field.ty) {
        Some(ty @ (FieldType::Message | FieldType::Enum)) => {
            check_edition2024_reference(pool, source_file, imports, &field.type_name, ty)?;
        }
        Some(_) if field.type_name.is_empty() => {}
        _ => return Err(ParseError::new("invalid Edition 2024 field type reference")),
    }
    if !field.extendee.is_empty() {
        check_edition2024_reference(
            pool,
            source_file,
            imports,
            &field.extendee,
            FieldType::Message,
        )?;
    }
    Ok(())
}

fn check_edition2024_message_references(
    msg: &RawMessage,
    source_file: &str,
    imports: &BTreeSet<String>,
    pool: &PoolInner,
) -> Result<(), ParseError> {
    for field in msg.fields.iter().chain(&msg.extensions) {
        check_edition2024_field_references(field, source_file, imports, pool)?;
    }
    for nested in &msg.nested {
        check_edition2024_message_references(nested, source_file, imports, pool)?;
    }
    Ok(())
}

fn validate_edition2024_references(files: &[RawFile], pool: &PoolInner) -> Result<(), ParseError> {
    let by_name: BTreeMap<&str, &RawFile> = files
        .iter()
        .map(|file| (file.name.as_str(), file))
        .collect();
    for file in files.iter().filter(|file| file.edition == 1001) {
        let mut imports = BTreeSet::new();
        let mut pending = file.dependencies.clone();
        while let Some(name) = pending.pop() {
            if !imports.insert(name.clone()) {
                continue;
            }
            if let Some(imported) = by_name.get(name.as_str()) {
                for index in &imported.public_dependency {
                    if let Some(dependency) = usize::try_from(*index)
                        .ok()
                        .and_then(|index| imported.dependencies.get(index))
                    {
                        pending.push(dependency.clone());
                    }
                }
            }
        }
        for msg in &file.messages {
            check_edition2024_message_references(msg, &file.name, &imports, pool)?;
        }
        for field in &file.extensions {
            check_edition2024_field_references(field, &file.name, &imports, pool)?;
        }
        for service in &file.services {
            for method in &service.methods {
                for name in [&method.input_type, &method.output_type] {
                    check_edition2024_reference(
                        pool,
                        &file.name,
                        &imports,
                        name,
                        FieldType::Message,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn resolve_pool(
    raw: RawIndex<'_>,
    edition2024_files: &BTreeSet<String>,
) -> Result<PoolInner, ParseError> {
    // First pass: skeleton descriptors (no nested message arcs).
    let mut oneof_names = BTreeMap::new();
    let mut skeletons: BTreeMap<String, MessageDescriptor> = BTreeMap::new();
    let mut symbol_metadata = BTreeMap::new();
    for (&name, &raw_msg) in &raw.messages {
        symbol_metadata.insert(
            name.to_owned(),
            SymbolMetadata {
                features: raw_msg.features,
                declared_visibility: raw_msg.declared_visibility,
                effective_visibility: raw_msg.effective_visibility,
            },
        );
        let mut b = MessageDescriptor::builder(name).map_entry(raw_msg.is_map_entry);
        let mut oneofs: Vec<Vec<u32>> = vec![Vec::new(); raw_msg.oneofs.len()];
        if !raw_msg.oneofs.is_empty() {
            let mut names: Vec<String> = raw_msg.oneofs.iter().map(|o| o.name.clone()).collect();
            for f in raw_msg.fields.iter().filter(|f| f.proto3_optional) {
                if let Some(name) = f.oneof_index.and_then(|i| names.get_mut(i as usize)) {
                    name.clear();
                }
            }
            oneof_names.insert(name.to_owned(), names);
        }
        for f in &raw_msg.fields {
            let fd = raw_field_to_desc(
                f,
                raw_msg.features,
                edition2024_files.contains(&raw_msg.file_name),
            );
            if let Some(idx) = fd.oneof_index {
                if let Some(slot) = oneofs.get_mut(idx as usize) {
                    slot.push(fd.number);
                }
            }
            b = b.field(fd);
        }
        let mut built = b.build();
        built.oneofs = oneofs;
        built.extension_ranges = raw_msg.extension_ranges.clone();
        built.reserved_names = raw_msg.reserved_names.iter().cloned().collect();
        built.message_set_wire_format = raw_msg.message_set_wire_format;
        built.file_name = raw_msg.file_name.clone();
        built.options = raw_msg.options.clone();
        built.comments = raw_msg.comments.clone();
        built.deprecated = raw_msg.deprecated;
        skeletons.insert(name.to_owned(), built);
    }
    let mut enum_arcs: BTreeMap<String, Arc<EnumDescriptor>> = BTreeMap::new();
    for (name, raw_e) in raw.enums {
        symbol_metadata.insert(
            name.to_owned(),
            SymbolMetadata {
                features: raw_e.features,
                declared_visibility: raw_e.declared_visibility,
                effective_visibility: raw_e.effective_visibility,
            },
        );
        let mut ed = EnumDescriptor {
            name: raw_e.name.clone(),
            full_name: name.to_owned(),
            file_name: raw_e.file_name.clone(),
            values: BTreeMap::new(),
            names: BTreeMap::new(),
            listed: raw_e.values.clone(),
            closed: raw_e.closed,
            options: raw_e.options.clone(),
            comments: raw_e.comments.clone(),
            value_comments: raw_e.value_comments.clone(),
            value_comments_by_name: raw_e.value_comments_by_name.clone(),
            deprecated: raw_e.deprecated,
            deprecated_values: raw_e.deprecated_values.clone(),
        };
        for (num, n) in &raw_e.values {
            ed.values.entry(*num).or_insert_with(|| n.clone());
            ed.names.insert(n.clone(), *num);
        }
        enum_arcs.insert(name.to_owned(), Arc::new(ed));
    }
    let mut ext_index: BTreeMap<String, (String, u32, String)> = BTreeMap::new();
    for (parent_feat, ext) in raw.extensions {
        let fd = raw_field_to_desc(ext, parent_feat, edition2024_files.contains(&ext.file_name));
        let extendee = fd
            .extendee
            .as_deref()
            .unwrap_or("")
            .trim_start_matches('.')
            .to_string();
        if let Some(type_name) = fd.type_name.as_deref() {
            let key = type_name.trim_start_matches('.');
            if let Some(target) = skeletons.get(key) {
                check_symbol_visible_from_file(
                    &ext.file_name,
                    &target.file_name,
                    key,
                    &symbol_metadata,
                )?;
            }
            if let Some(target) = enum_arcs.get(key) {
                check_symbol_visible_from_file(
                    &ext.file_name,
                    &target.file_name,
                    key,
                    &symbol_metadata,
                )?;
            }
        }
        if let Some(desc) = skeletons.get_mut(&extendee) {
            if !ext.file_name.is_empty() {
                check_symbol_visible_from_file(
                    &ext.file_name,
                    &desc.file_name,
                    &extendee,
                    &symbol_metadata,
                )?;
            }
            desc.fields_by_name
                .entry(fd.name.clone())
                .or_insert(fd.number);
            if !fd.json_name.is_empty() {
                desc.fields_by_json_name
                    .entry(fd.json_name.clone())
                    .or_insert(fd.number);
            }
            let full = format!("{extendee}.{}", fd.name);
            desc.fields_by_name.insert(full, fd.number);
            if !ext.full_ext_name.is_empty() {
                desc.fields_by_name
                    .insert(ext.full_ext_name.clone(), fd.number);
                let file = if ext.file_name.is_empty() {
                    desc.file_name.clone()
                } else {
                    ext.file_name.clone()
                };
                let binding = (extendee, fd.number, file);
                if ext_index
                    .insert(ext.full_ext_name.clone(), binding)
                    .is_some()
                {
                    return Err(ParseError::new("duplicate extension name"));
                }
            }
            // A conflicting extension must never change the wire type or
            // UTF-8 policy of another extension or an ordinary field.
            if desc.fields.insert(fd.number, fd).is_some() {
                return Err(ParseError::new("duplicate extension number"));
            }
        }
    }
    // A poolless reader follows the parent's shallow map-entry descriptor.
    // Link its closed enum value before taking that snapshot. Enum descriptors are
    // already complete and contain no message graph.
    for entry in skeletons.values_mut().filter(|entry| entry.is_map_entry) {
        let Some(value) = entry.fields.get_mut(&2) else {
            continue;
        };
        let Some(name) = value
            .type_name
            .as_deref()
            .map(|n| n.trim_start_matches('.'))
        else {
            continue;
        };
        if let Some(en) = enum_arcs.get(name).filter(|en| en.closed) {
            if value.field_type == FieldType::Enum || !raw.messages.contains_key(name) {
                value.enum_ty = Some(en.clone());
                value.field_type = FieldType::Enum;
            }
        }
    }
    let lookup: BTreeMap<String, Arc<MessageDescriptor>> = skeletons
        .iter()
        .map(|(k, v)| (k.clone(), Arc::new(v.clone())))
        .collect();
    let mut resolved = BTreeMap::new();
    for (name, mut d) in skeletons {
        for field in d.fields.values_mut() {
            if let Some(tn) = &field.type_name {
                let key = tn.trim_start_matches('.');
                if let Some(target) = lookup.get(key) {
                    check_symbol_visible_from_file(
                        &d.file_name,
                        &target.file_name,
                        key,
                        &symbol_metadata,
                    )?;
                    field.message = Some(target.clone());
                    if target.is_map_entry {
                        field.is_map = true;
                        field.cardinality = Cardinality::Repeated;
                        field.packed = false;
                        field.delimited = false;
                    }
                }
                if field.field_type == FieldType::Enum || field.message.is_none() {
                    if let Some(en) = enum_arcs.get(key) {
                        check_symbol_visible_from_file(
                            &d.file_name,
                            &en.file_name,
                            key,
                            &symbol_metadata,
                        )?;
                        field.enum_ty = Some(en.clone());
                        field.field_type = FieldType::Enum;
                    }
                }
            }
        }
        if d.is_map_entry {
            for field in d.fields.values_mut() {
                field.delimited = false;
            }
        }
        let mut alts = Vec::new();
        for field in d.fields.values() {
            if field.extension_name.is_some() {
                continue;
            }
            if field.field_type == FieldType::Group || field.delimited {
                if let Some(tn) = &field.type_name {
                    let short = tn.rsplit('.').next().unwrap_or(tn);
                    alts.push((short.to_string(), field.number));
                    alts.push((short.to_ascii_lowercase(), field.number));
                }
            }
        }
        for (alt, n) in alts {
            d.fields_by_name.entry(alt).or_insert(n);
        }
        resolved.insert(name, Arc::new(d));
    }
    let parse_tables = ParseTableCache::new(&resolved);
    Ok(PoolInner {
        messages: resolved,
        enums: enum_arcs,
        extensions_by_name: ext_index,
        services: BTreeMap::new(),
        files: BTreeMap::new(),
        public_imports: BTreeMap::new(),
        file_metadata: BTreeMap::new(),
        symbol_metadata,
        oneof_names,
        parse_tables,
    })
}

fn raw_field_to_desc(f: &RawField, parent: RawFeatures, edition2024: bool) -> FieldDescriptor {
    let feat = parent.merge(f.features);
    let mut field_type = FieldType::from_i32(f.ty).unwrap_or(FieldType::Message);
    if f.ty == 0 && !f.type_name.is_empty() {
        field_type = FieldType::Message;
    }
    let cardinality = match f.label {
        3 => Cardinality::Repeated,
        2 => Cardinality::Required,
        _ if feat.presence == 3 => Cardinality::Required,
        _ => Cardinality::Optional,
    };
    let presence = if cardinality == Cardinality::Repeated
        || field_type == FieldType::Message
        || field_type == FieldType::Group
        || f.proto3_optional
        || f.oneof_index.is_some()
        || feat.presence == 1
        || feat.presence == 3
    {
        Presence::Explicit
    } else {
        Presence::Implicit
    };
    let packed = f.packed.unwrap_or(
        cardinality == Cardinality::Repeated
            && field_type.is_packable()
            && feat.repeated_encoding == 1,
    );
    FieldDescriptor {
        name: f.name.clone(),
        number: f.number,
        field_type,
        cardinality,
        presence,
        packed,
        type_name: if f.type_name.is_empty() {
            None
        } else {
            Some(f.type_name.clone())
        },
        json_name: if f.json_name.is_empty() {
            f.name.clone()
        } else {
            f.json_name.clone()
        },
        is_map: false,
        message: None,
        enum_ty: None,
        oneof_index: f.oneof_index,
        // Pre-2024 map decoders use the outer field's UTF-8 flag for string entries.
        utf8_validate: feat.utf8 == 2 && (!edition2024 || field_type == FieldType::String),
        default: f.default_value.clone(),
        extendee: if f.extendee.is_empty() {
            None
        } else {
            Some(f.extendee.clone())
        },
        delimited: field_type == FieldType::Group
            || (feat.message_encoding == 2 && field_type == FieldType::Message),
        extension_name: if f.full_ext_name.is_empty() {
            None
        } else {
            Some(f.full_ext_name.clone())
        },
        options: f.options.clone(),
        comments: f.comments.clone(),
        deprecated: f.deprecated,
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "unit tests assert success paths directly"
    )]

    use super::*;
    use std::sync::LazyLock;

    #[cfg(feature = "rust-out-extensions")]
    #[test]
    fn generated_descriptors_must_agree_on_imports() {
        use crate::runtime::__unstable::DescriptorInfo;

        // Identical roots built against two versions of the same dependency.
        const ROOT: &[u8] = b"\x0a\x01r\x1a\x01d";
        let a = DescriptorInfo {
            descriptor: ROOT,
            deps: &[&DescriptorInfo {
                descriptor: b"\x0a\x01d\x12\x01a",
                deps: &[],
            }],
        };
        let b = DescriptorInfo {
            descriptor: ROOT,
            deps: &[&DescriptorInfo {
                descriptor: b"\x0a\x01d\x12\x01b",
                deps: &[],
            }],
        };
        let missing = DescriptorInfo {
            descriptor: ROOT,
            deps: &[],
        };
        assert!(DescriptorPool::from_rust_out(&[&missing]).is_err());
        assert!(DescriptorPool::from_rust_out(&[&a, &a]).is_ok());
        assert!(DescriptorPool::from_rust_out(&[&b]).is_ok());
        assert!(DescriptorPool::from_rust_out(&[&a, &b]).is_err());
    }

    fn str_field(out: &mut Vec<u8>, number: u32, value: &str) {
        encode_len_field(out, number, value.as_bytes());
    }

    fn var_field(out: &mut Vec<u8>, number: u32, value: u64) {
        encode_tag(out, number, WIRE_VARINT);
        encode_varint(out, value);
    }

    fn msg_field(out: &mut Vec<u8>, number: u32, blob: &[u8]) {
        encode_len_field(out, number, blob);
    }

    // Two hosts with an ordinary bytes field and the same extension range.
    static EXTENSION_HOSTS: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let mut file = Vec::new();
        str_field(&mut file, 1, "hosts.proto");
        for name in ["A", "B"] {
            let mut host = Vec::new();
            str_field(&mut host, 1, name);
            let mut field = Vec::new();
            str_field(&mut field, 1, "id");
            var_field(&mut field, 3, 1);
            var_field(&mut field, 4, 1);
            var_field(&mut field, 5, FieldType::Bytes as u64);
            msg_field(&mut host, 2, &field);
            msg_field(&mut host, 5, &[8, 100, 16, 110]); // [100, 110)
            msg_field(&mut file, 4, &host);
        }
        file
    });

    fn check_extension_conflicts(
        load: impl Fn(&[&'static [u8]]) -> Result<DescriptorPool, ParseError>,
    ) {
        // Independently generated files can disagree on the meaning of a tag.
        static FILES: LazyLock<[Vec<u8>; 5]> = LazyLock::new(|| {
            [
                ("a.proto", ".A", "label", 100, FieldType::String),
                ("b.proto", ".A", "raw", 100, FieldType::Bytes),
                ("c.proto", ".B", "label", 101, FieldType::String),
                ("d.proto", ".B", "data", 100, FieldType::Bytes),
                ("e.proto", ".A", "shadow", 1, FieldType::String),
            ]
            .map(|(filename, host, name, tag, ty)| {
                let mut field = Vec::new();
                str_field(&mut field, 1, name);
                str_field(&mut field, 2, host);
                var_field(&mut field, 3, tag);
                var_field(&mut field, 4, 1);
                var_field(&mut field, 5, ty as u64);
                let mut file = Vec::new();
                str_field(&mut file, 1, filename);
                str_field(&mut file, 2, "p");
                str_field(&mut file, 3, "hosts.proto");
                msg_field(&mut file, 7, &field);
                str_field(&mut file, 12, "editions");
                var_field(&mut file, 14, 1000);
                file
            })
        });
        // The same file emitted with --include_source_info. The comment
        // belongs to the first top-level extension (path 7, 0).
        static DOCUMENTED: LazyLock<Vec<u8>> = LazyLock::new(|| {
            let mut location = Vec::new();
            msg_field(&mut location, 1, &[7, 0]);
            msg_field(&mut location, 2, &[2, 0, 20]);
            str_field(&mut location, 3, "Label");
            let mut info = Vec::new();
            msg_field(&mut info, 1, &location);
            let mut file = Vec::new();
            msg_field(&mut file, 9, &info);
            file.extend_from_slice(&FILES[0]);
            file
        });
        static CHANGED: LazyLock<Vec<u8>> = LazyLock::new(|| {
            let mut file = DOCUMENTED.clone();
            var_field(&mut file, 42, 1); // Even unknown file fields matter.
            file
        });
        // Another independently generated file defines A without the range.
        const SECOND_HOST: &[u8] = b"\x0a\x07z.proto\x22\x03\x0a\x01A";
        const HOST_AS_ENUM: &[u8] = b"\x0a\x07z.proto\x2a\x0a\x0a\x01A\x12\x05\x0a\x01X\x10\x00";
        const OTHER_PACKAGE: &[u8] = b"\x0a\x07a.proto\x12\x01q";
        let [label, raw, alias, data, shadow] = FILES.each_ref().map(Vec::as_slice);
        let pool = load(&[label, data, label]).expect("repeated import and independent hosts");
        let a = pool.get_message("A").expect("host A");
        let b = pool.get_message("B").expect("host B");
        let invalid = [0xa2, 6, 1, 0xff]; // tag 100
        assert!(DynamicMessage::parse_with(a.clone(), &invalid).is_err());
        assert!(DynamicMessage::parse_with(b, &invalid).is_ok());
        assert!(DynamicMessage::parse_with(a, &[0xaa, 6, 1, 0xff]).is_ok()); // unknown 101
        assert!(load(&[raw]).is_ok());
        assert!(load(&[alias]).is_ok());
        let accepted: Vec<_> = [
            ("same tag", &[label, raw][..]),
            ("same tag reversed", &[raw, label]),
            ("same name", &[label, alias]),
            ("same name reversed", &[alias, label]),
            ("ordinary field", &[shadow]),
            ("second host", &[label, SECOND_HOST]),
            ("second host reversed", &[SECOND_HOST, label]),
            ("enum shadows host", &[label, HOST_AS_ENUM]),
            ("enum shadows host reversed", &[HOST_AS_ENUM, label]),
            ("same filename", &[label, OTHER_PACKAGE]),
            ("unknown field", &[label, &CHANGED]),
        ]
        .into_iter()
        .filter_map(|(case, files)| load(files).is_ok().then_some(case))
        .collect();
        assert!(accepted.is_empty(), "accepted conflicts: {accepted:?}");
        for files in [
            [label, DOCUMENTED.as_slice()],
            [DOCUMENTED.as_slice(), label],
        ] {
            let pool = load(&files).expect("source locations do not change the schema");
            let (host, field) = pool.get_extension("p.label").expect("extension");
            assert_eq!(field.comments.leading(), Some("Label"));
            assert!(DynamicMessage::parse_with(host.clone(), &invalid).is_err());
            assert!(DynamicMessage::parse_with(host, &[0xaa, 6, 1, 0xff]).is_ok());
        }
    }

    #[test]
    fn descriptor_set_extension_conflicts() {
        check_extension_conflicts(|files| {
            let mut fds = Vec::new();
            for file in files {
                msg_field(&mut fds, 1, &EXTENSION_HOSTS);
                msg_field(&mut fds, 1, file);
            }
            DescriptorPool::from_file_descriptor_set(&fds)
        });
    }

    #[cfg(feature = "rust-out-extensions")]
    #[test]
    fn embedded_extension_conflicts() {
        use crate::runtime::__unstable::DescriptorInfo;

        static HOSTS: LazyLock<DescriptorInfo> = LazyLock::new(|| DescriptorInfo {
            descriptor: &EXTENSION_HOSTS,
            deps: &[],
        });
        static DEPS: LazyLock<[&DescriptorInfo; 1]> = LazyLock::new(|| [&HOSTS]);
        check_extension_conflicts(|files| {
            let roots: Vec<_> = files
                .iter()
                .map(|descriptor| DescriptorInfo {
                    descriptor,
                    deps: DEPS.as_slice(),
                })
                .collect();
            DescriptorPool::from_rust_out(&roots.iter().collect::<Vec<_>>())
        });
    }

    /// Minimal `FileDescriptorSet` with one file, one message, one enum, and
    /// one service, wire-encoded by hand.
    fn sharing_fds(message_name: &str) -> Vec<u8> {
        let mut field = Vec::new();
        str_field(&mut field, 1, "id");
        var_field(&mut field, 3, 1);
        var_field(&mut field, 4, 1);
        var_field(&mut field, 5, 5);
        let mut message = Vec::new();
        str_field(&mut message, 1, message_name);
        msg_field(&mut message, 2, &field);
        let mut value = Vec::new();
        str_field(&mut value, 1, "RED");
        var_field(&mut value, 2, 0);
        let mut enum_ty = Vec::new();
        str_field(&mut enum_ty, 1, "Color");
        msg_field(&mut enum_ty, 2, &value);
        let mut method = Vec::new();
        str_field(&mut method, 1, "Call");
        str_field(&mut method, 2, ".Shared");
        str_field(&mut method, 3, ".Shared");
        let mut service = Vec::new();
        str_field(&mut service, 1, "Svc");
        msg_field(&mut service, 2, &method);
        let mut file = Vec::new();
        str_field(&mut file, 1, "share.proto");
        msg_field(&mut file, 4, &message);
        msg_field(&mut file, 5, &enum_ty);
        msg_field(&mut file, 6, &service);
        let mut fds = Vec::new();
        msg_field(&mut fds, 1, &file);
        fds
    }

    #[test]
    fn descriptor_slots_match_the_rolling_hash() {
        let input: Vec<_> = (0..=255u8).chain((0..=255u8).rev()).collect();
        for offset in 0..4 {
            let data = &input[offset..];
            let mut hash = 0usize;
            assert_eq!(fds_slot(&[]), 0);
            for (n, byte) in data.iter().enumerate() {
                hash = hash.wrapping_mul(31).wrapping_add(usize::from(*byte));
                assert_eq!(fds_slot(&data[..=n]), hash % POOL_CACHE_SLOTS);
            }
        }
    }

    fn colliding_schemas() -> [Vec<u8>; 2] {
        let first = sharing_fds("Shared");
        let mut other = first.clone();
        let name = other
            .windows(11)
            .position(|w| w == b"share.proto")
            .expect("file name");
        other[name..name + 2].copy_from_slice(b"SH");
        assert_eq!(fds_slot(&first), fds_slot(&other));
        [first, other]
    }

    #[test]
    fn descriptor_slot_collisions_preserve_the_first_registration() {
        // A private slot keeps this test independent of global cache occupancy.
        let slot = OnceLock::new();
        let [first, other] = colliding_schemas();
        assert!(load_pool(&slot, &[0xff]).is_err());
        assert!(slot.get().is_none());
        let owner = load_pool(&slot, &first).expect("first registration");
        assert!(load_pool(&slot, &[0xff]).is_err());
        for _ in 0..2 {
            let fallback = load_pool(&slot, &other).expect("colliding schema");
            assert!(fallback.files.contains_key("SHare.proto"));
            assert!(!fallback.files.contains_key("share.proto"));
            assert!(Arc::ptr_eq(
                &owner,
                &load_pool(&slot, &first).expect("first schema")
            ));
        }
    }

    #[test]
    fn concurrent_cold_types_keep_their_own_tables() {
        let mut pool = DescriptorPool::new();
        let types = ["First", "Second", "Third"]
            .map(|name| pool.register_message(MessageDescriptor::builder(name).build()));
        let start = std::sync::Barrier::new(types.len());
        std::thread::scope(|scope| {
            for desc in &types {
                scope.spawn(|| {
                    start.wait();
                    let table = pool.parse_table_for(desc);
                    assert!(Arc::ptr_eq(table.descriptor(), desc));
                    assert!(Arc::ptr_eq(&table, &pool.parse_table_for(desc)));
                });
            }
        });
    }

    #[test]
    fn concurrent_parse_tables_are_shared_only_by_the_owning_pool() {
        let mut pool = DescriptorPool::new();
        let desc = pool.register_message(MessageDescriptor::builder("study.Shared").build());
        let second = pool.register_message(MessageDescriptor::builder("study.Second").build());
        let later = pool.register_message(MessageDescriptor::builder("study.Later").build());
        let start = std::sync::Barrier::new(4);
        let tables = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let first = pool.parse_table_for(&desc);
                        start.wait();
                        let next = pool.parse_table_for(&second);
                        // Race a cold map entry after filling both inline slots.
                        start.wait();
                        (first, next, pool.parse_table_for(&later))
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("table lookup"))
                .collect::<Vec<_>>()
        });
        let first = pool.parse_table_for(&desc);
        let next = pool.parse_table_for(&second);
        let fallback = pool.parse_table_for(&later);
        for (a, b, c) in tables {
            assert!(Arc::ptr_eq(&first, &a));
            assert!(Arc::ptr_eq(&next, &b));
            assert!(Arc::ptr_eq(&fallback, &c));
        }

        // Cloning shares the cache until a registration splits the pools.
        let mut other = pool.clone();
        assert!(Arc::ptr_eq(&first, &other.parse_table_for(&desc)));
        other.register_message(MessageDescriptor::builder("study.Other").build());
        let separate = other.parse_table_for(&desc);
        assert!(!Arc::ptr_eq(&first, &separate));
        assert!(Arc::ptr_eq(&separate, &other.parse_table_for(&desc)));
        assert!(Arc::ptr_eq(&first, &pool.parse_table_for(&desc)));
    }

    #[test]
    fn replacing_the_first_warmed_type_preserves_other_tables() {
        let mut pool = DescriptorPool::new();
        let schema = |name| MessageDescriptor::builder(name).build();
        let first = pool.register_message(schema("First"));
        let second = pool.register_message(schema("Second"));
        let third = pool.register_message(schema("Third"));
        let retired = Arc::downgrade(&pool.parse_table_for(&first));
        let cached = pool.parse_table_for(&second);
        let fallback = pool.parse_table_for(&third);
        assert!(retired.upgrade().is_some());

        let replacement = pool.register_message(schema("First"));
        assert!(retired.upgrade().is_none());
        // Neither a warm map entry nor the other inline entry should move
        // into the hole left by the retired first type.
        assert!(Arc::ptr_eq(&fallback, &pool.parse_table_for(&third)));
        assert!(Arc::ptr_eq(&cached, &pool.parse_table_for(&second)));
        // The original descriptor is now foreign and must not take the vacant slot.
        let foreign = pool.parse_table_for(&first);
        assert!(!Arc::ptr_eq(&foreign, &pool.parse_table_for(&first)));
        let warmed = pool.parse_table_for(&replacement);
        assert!(Arc::ptr_eq(&warmed, &pool.parse_table_for(&replacement)));
        pool.register_message(schema("Second"));
        assert!(!Arc::ptr_eq(&cached, &pool.parse_table_for(&second)));
        assert!(Arc::ptr_eq(&warmed, &pool.parse_table_for(&replacement)));
    }

    #[test]
    fn replacing_a_later_descriptor_releases_only_its_table() {
        let mut pool = DescriptorPool::new();
        let schema = |i| MessageDescriptor::builder(format!("study.Type{i}")).build();
        let mut types: Vec<_> = (0..64).map(|i| pool.register_message(schema(i))).collect();
        let tables: Vec<_> = types
            .iter()
            .map(|desc| Arc::downgrade(&pool.parse_table_for(desc)))
            .collect();

        let retired = Arc::downgrade(&types[32]);
        types[32] = pool.register_message(schema(32));
        assert!(retired.upgrade().is_none());
        assert!(tables[32].upgrade().is_none());

        let shared = pool.clone();
        let mut split = shared.clone();
        split.register_message(schema(64));
        for (i, desc) in types.iter().enumerate() {
            let table = pool.parse_table_for(desc);
            if i != 32 {
                assert!(Arc::ptr_eq(&table, &tables[i].upgrade().unwrap()));
            }
            assert!(Arc::ptr_eq(&table, &shared.parse_table_for(desc)));
            assert!(!Arc::ptr_eq(&table, &split.parse_table_for(desc)));
        }
    }

    #[test]
    fn concurrent_descriptor_loads_only_share_matching_schemas() {
        let slot = OnceLock::new();
        let [first, other] = colliding_schemas();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for bytes in [&first, &other, &first, &other] {
                let (start, slot) = (&start, &slot);
                let file = if bytes == &first {
                    "share.proto"
                } else {
                    "SHare.proto"
                };
                scope.spawn(move || {
                    start.wait();
                    let loaded = load_pool(slot, bytes).expect("valid schema");
                    let cached = slot.get().expect("initialized");
                    let same_schema = cached.bytes == *bytes;
                    assert_eq!(Arc::ptr_eq(&loaded, &cached.inner), same_schema);
                    assert!(loaded.files.contains_key(file));
                });
            }
        });
    }

    #[test]
    fn identical_bytes_share_one_parsed_pool() {
        // Every generated file embeds the same descriptor bytes; the second
        // and later loads must not re-parse. Shared `Arc`s prove no second
        // parse happened, since a fresh parse would allocate new descriptors.
        let bytes = sharing_fds("Shared");
        let first = DescriptorPool::from_file_descriptor_set(&bytes).expect("parse");
        let second = DescriptorPool::from_file_descriptor_set(&bytes).expect("parse");
        let a_msg = first.get_message("Shared").expect("message");
        let b_msg = second.get_message("Shared").expect("message");
        assert!(Arc::ptr_eq(&a_msg, &b_msg));
        let a_enum = first.get_enum("Color").expect("enum");
        let b_enum = second.get_enum("Color").expect("enum");
        assert!(Arc::ptr_eq(&a_enum, &b_enum));
        let a_svc = first.get_service("Svc").expect("service");
        let b_svc = second.get_service("Svc").expect("service");
        assert!(Arc::ptr_eq(&a_svc, &b_svc));
        let a_file = first.get_file("share.proto").expect("file");
        let b_file = second.get_file("share.proto").expect("file");
        assert!(Arc::ptr_eq(&a_file, &b_file));
    }

    #[test]
    fn distinct_bytes_do_not_share_pools() {
        let one = sharing_fds("One");
        let two = sharing_fds("Two");
        let pool_one = DescriptorPool::from_file_descriptor_set(&one).expect("parse");
        let pool_two = DescriptorPool::from_file_descriptor_set(&two).expect("parse");
        assert!(pool_one.get_message("One").is_some());
        assert!(pool_one.get_message("Two").is_none());
        assert!(pool_two.get_message("Two").is_some());
        assert!(pool_two.get_message("One").is_none());
    }

    #[test]
    fn shared_pool_mutation_is_copy_on_write() {
        let bytes = sharing_fds("Shared");
        let mut first = DescriptorPool::from_file_descriptor_set(&bytes).expect("parse");
        let second = DescriptorPool::from_file_descriptor_set(&bytes).expect("parse");
        assert!(Arc::ptr_eq(
            &first.get_message("Shared").expect("message"),
            &second.get_message("Shared").expect("message"),
        ));
        let extra = MessageDescriptor::builder("Extra").build();
        first.register_message(extra);
        assert!(first.get_message("Extra").is_some());
        // Neither the sibling pool nor the cached entry observes the mutation.
        assert!(second.get_message("Extra").is_none());
        let third = DescriptorPool::from_file_descriptor_set(&bytes).expect("parse");
        assert!(third.get_message("Extra").is_none());
        assert!(Arc::ptr_eq(
            &second.get_message("Shared").expect("message"),
            &third.get_message("Shared").expect("message"),
        ));
    }

    #[test]
    fn malformed_bytes_still_fail_eagerly() {
        assert!(DescriptorPool::from_file_descriptor_set(&[0xff, 0xff, 0xff]).is_err());
        // Empty input stays valid (an empty pool), exactly as before.
        assert!(
            DescriptorPool::from_file_descriptor_set(&[])
                .expect("empty pool")
                .collect_names()
                .is_empty()
        );
        // A failed parse never poisons the cache for later valid input.
        let bytes = sharing_fds("Shared");
        assert!(
            DescriptorPool::from_file_descriptor_set(&bytes)
                .expect("parse")
                .get_message("Shared")
                .is_some()
        );
    }

    #[test]
    fn debug_shape_is_stable() {
        let pool = DescriptorPool::new();
        let rendered = format!("{pool:?}");
        assert!(
            rendered.starts_with("DescriptorPool { messages: "),
            "{rendered}"
        );
    }
}
