//! MX-01 split of `super`: config (mechanical move, no behavior change).

use super::*;
use crate::error::ParseError;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

/// An error that occurred during protobuf code generation.
#[derive(Debug)]
pub enum CodegenError {
    /// The `protoc` executable was not found in PATH or failed to execute.
    MissingProtoc {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Execution of `protoc` failed with a non-zero exit status.
    ProtocExecution {
        status: std::process::ExitStatus,
        stderr: String,
        protos: Vec<PathBuf>,
    },
    /// An imported proto file could not be found.
    MissingImport {
        import: String,
        proto: PathBuf,
        detail: String,
    },
    /// A protobuf descriptor or CodeGeneratorRequest is malformed or invalid.
    MalformedDescriptor {
        detail: String,
        path: Option<PathBuf>,
    },
    /// The output directory or file could not be created or written.
    UnwritableOutput {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The `OUT_DIR` environment variable was not set and no output directory was specified.
    MissingOutDir,
    /// An I/O error occurred on a specific file path.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// An unknown plugin parameter key was encountered.
    UnknownParameter { key: String, detail: String },
    /// An invalid value was supplied for a recognized plugin parameter.
    InvalidParameter { key: String, detail: String },
    /// Multiple proto files share the same stem in an ambiguous single-file request.
    AmbiguousStem {
        stem: String,
        matches: Vec<(String, String)>,
    },
    /// A requested proto file is not present in the descriptor set.
    UnknownFile {
        file: String,
        available: Vec<(String, String)>,
    },
}

impl CodegenError {
    /// The primary path associated with this error, if any.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::MissingProtoc { path, .. }
            | Self::UnwritableOutput { path, .. }
            | Self::Io { path, .. } => Some(path),
            Self::MissingImport { proto, .. } => Some(proto),
            Self::MalformedDescriptor { path, .. } => path.as_deref(),
            Self::ProtocExecution { protos, .. } => protos.first().map(PathBuf::as_path),
            Self::MissingOutDir
            | Self::UnknownParameter { .. }
            | Self::InvalidParameter { .. }
            | Self::AmbiguousStem { .. }
            | Self::UnknownFile { .. } => None,
        }
    }

    /// The protoc stderr output, if this error was caused by a protoc failure.
    pub fn stderr(&self) -> Option<&str> {
        match self {
            Self::ProtocExecution { stderr, .. } => Some(stderr.as_str()),
            Self::MissingImport { detail, .. } => Some(detail.as_str()),
            _ => None,
        }
    }

    /// The parameter key associated with this error, if any.
    pub fn parameter_key(&self) -> Option<&str> {
        match self {
            Self::UnknownParameter { key, .. } | Self::InvalidParameter { key, .. } => {
                Some(key.as_str())
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for CodegenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingProtoc { path, source } => {
                write!(
                    f,
                    "protoc executable not found or failed to execute at '{}': {}",
                    path.display(),
                    source
                )
            }
            Self::ProtocExecution {
                status,
                stderr,
                protos,
            } => {
                let proto_list = protos
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                if stderr.is_empty() {
                    write!(
                        f,
                        "protoc failed with {status} while compiling [{proto_list}]"
                    )
                } else {
                    write!(
                        f,
                        "protoc failed with {status} while compiling [{proto_list}]:\n{stderr}"
                    )
                }
            }
            Self::MissingImport {
                import,
                proto,
                detail,
            } => {
                write!(
                    f,
                    "missing import '{}' required by '{}':\n{}",
                    import,
                    proto.display(),
                    detail
                )
            }
            Self::MalformedDescriptor { detail, path } => {
                if let Some(p) = path {
                    write!(
                        f,
                        "malformed protobuf descriptor at '{}': {}",
                        p.display(),
                        detail
                    )
                } else {
                    write!(f, "malformed protobuf descriptor: {detail}")
                }
            }
            Self::UnwritableOutput { path, source } => {
                write!(
                    f,
                    "failed to write codegen output to '{}': {}",
                    path.display(),
                    source
                )
            }
            Self::MissingOutDir => {
                f.write_str("OUT_DIR environment variable is not set and no out_dir was configured")
            }
            Self::Io { path, source } => {
                write!(f, "IO error at '{}': {}", path.display(), source)
            }
            Self::UnknownParameter { key, detail } => {
                if detail.is_empty() {
                    write!(f, "unknown codegen parameter: {key}")
                } else {
                    write!(f, "unknown codegen parameter '{key}': {detail}")
                }
            }
            Self::InvalidParameter { key, detail } => {
                if detail.is_empty() {
                    write!(f, "invalid codegen parameter: {key}")
                } else {
                    write!(f, "invalid codegen parameter '{key}': {detail}")
                }
            }
            Self::AmbiguousStem { stem, matches } => {
                write!(f, "ambiguous proto stem '{stem}' across multiple files:")?;
                for (path, pkg) in matches {
                    write!(f, "\n  - {path} (package {pkg})")?;
                }
                write!(
                    f,
                    "\nUse the hierarchical path or include the root mod.rs instead."
                )
            }
            Self::UnknownFile { file, available } => {
                write!(
                    f,
                    "unknown proto file '{file}': not present in the descriptor set."
                )?;
                if !available.is_empty() {
                    write!(f, "\nAvailable files:")?;
                    for (path, pkg) in available {
                        if pkg.is_empty() {
                            write!(f, "\n  - {path}")?;
                        } else {
                            write!(f, "\n  - {path} (package {pkg})")?;
                        }
                    }
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for CodegenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::MissingProtoc { source, .. }
            | Self::UnwritableOutput { source, .. }
            | Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<CodegenError> for ParseError {
    fn from(_: CodegenError) -> Self {
        ParseError
    }
}

// File, package and the public identifier within the type's protobuf scope.
// The latter is distinct from the private flattened name of an emitted type.
pub(crate) type TypeFileIndex = std::collections::BTreeMap<String, (String, String, String)>;

pub(crate) type BoxedFieldIndex =
    std::collections::BTreeMap<String, std::collections::BTreeSet<u32>>;

thread_local! {
    pub(crate) static IDENTS: RefCell<std::collections::BTreeMap<String, String>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    pub(crate) static FIELD_IDENTS: RefCell<std::collections::BTreeMap<u32, std::rc::Rc<str>>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    pub(crate) static FIELD_RAWS: RefCell<std::collections::BTreeMap<u32, std::rc::Rc<str>>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    pub(crate) static STUBS: Cell<StubStyle> = const { Cell::new(StubStyle::Kernel) };
    pub(crate) static EMIT_DEPS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static OWNED_MESSAGE_FIELDS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static SAFE_MESSAGE_DEFAULTS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static ALLOC_ONLY: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BOXED_FIELDS: RefCell<Option<std::sync::Arc<BoxedFieldIndex>>> =
        const { RefCell::new(None) };
    pub(crate) static BOXED_FIELD_NUMBERS: RefCell<std::collections::BTreeSet<u32>> =
        const { RefCell::new(std::collections::BTreeSet::new()) };
    pub(crate) static HAS_BOXED_FIELDS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BTREE_FIELDS: RefCell<Option<std::sync::Arc<TreeFieldIndex>>> =
        const { RefCell::new(None) };
    pub(crate) static BTREE_FIELD_NUMBERS: RefCell<std::collections::BTreeSet<u32>> =
        const { RefCell::new(std::collections::BTreeSet::new()) };
    pub(crate) static HAS_BTREE_FIELDS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BYTES_FIELDS: RefCell<Option<std::sync::Arc<BytesFieldIndex>>> =
        const { RefCell::new(None) };
    pub(crate) static BYTES_FIELD_NUMBERS: RefCell<std::collections::BTreeSet<u32>> =
        const { RefCell::new(std::collections::BTreeSet::new()) };
    pub(crate) static BYTES_SHARED_CHILDREN: RefCell<std::collections::BTreeSet<u32>> =
        const { RefCell::new(std::collections::BTreeSet::new()) };
    pub(crate) static HAS_BYTES_FIELDS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BYTES_ACCESSORS: RefCell<std::collections::BTreeMap<u32, BytesAccessors>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    pub(crate) static ENABLE_TYPE_NAMES: Cell<bool> = const { Cell::new(false) };
    pub(crate) static RETAIN_ENUM_PREFIX: Cell<bool> = const { Cell::new(false) };
    pub(crate) static TYPE_NAME_DOMAINS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    pub(crate) static NO_WKT: Cell<bool> = const { Cell::new(false) };
    pub(crate) static SHARED_POOL: Cell<bool> = const { Cell::new(false) };
    pub(crate) static NO_REFLECT: Cell<bool> = const { Cell::new(false) };
    pub(crate) static EMIT_JSON: Cell<bool> = const { Cell::new(true) };
    pub(crate) static EMIT_TEXT: Cell<bool> = const { Cell::new(true) };
    pub(crate) static BUILD_CLIENT: Cell<bool> = const { Cell::new(true) };
    pub(crate) static BUILD_SERVER: Cell<bool> = const { Cell::new(true) };
    pub(crate) static GENERATE_DEFAULT_STUBS: Cell<bool> = const { Cell::new(true) };
    pub(crate) static USE_ARC_SELF: Cell<bool> = const { Cell::new(false) };
    pub(crate) static DISABLE_COMMENTS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static COMMENT_SELECTORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    pub(crate) static SKIP_DEBUG: Cell<bool> = const { Cell::new(false) };
    pub(crate) static DEBUG_SELECTORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    pub(crate) static TONIC_PROST_LAYOUT: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BUILD_TRANSPORT: Cell<bool> = const { Cell::new(true) };
    pub(crate) static CURRENT_TARGET: RefCell<String> = const { RefCell::new(String::new()) };
    // Package of the current target. Relative type paths start here.
    pub(crate) static CURRENT_PACKAGE: RefCell<String> = const { RefCell::new(String::new()) };
    // Imported type paths depend on the target's local identifier set. Keep
    // their formatting work once per target, separate from local identifiers.
    pub(crate) static TYPE_PATHS: RefCell<std::collections::BTreeMap<String, String>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    // Immutable for one request. Worker threads share the type/file/package
    // index instead of deep-cloning every name and BTreeMap node.
    pub(crate) static TYPE_FILES: RefCell<Option<std::sync::Arc<TypeFileIndex>>> =
        const { RefCell::new(None) };
    pub(crate) static REQUIRED_MESSAGE_TYPES: RefCell<Option<std::sync::Arc<std::collections::BTreeSet<String>>>> =
        const { RefCell::new(None) };
    pub(crate) static EXTERN_PATHS: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static RUNTIME_CRATE: RefCell<Option<Rc<str>>> =
        const { RefCell::new(None) };
    pub(crate) static GRPC_CRATE: RefCell<Option<Rc<str>>> =
        const { RefCell::new(None) };
    pub(crate) static TONIC_CRATE: RefCell<Option<Rc<str>>> =
        const { RefCell::new(None) };
    pub(crate) static CODEC_PATH: RefCell<Option<String>> =
        const { RefCell::new(None) };
    pub(crate) static TYPE_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static MESSAGE_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static ENUM_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static FIELD_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static CLIENT_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static SERVER_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static CLIENT_MOD_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static SERVER_MOD_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
    pub(crate) static TRAIT_ATTRIBUTES: RefCell<Vec<(String, String)>> =
        const { RefCell::new(Vec::new()) };
}

/// An emission prefix whose ordinary path requires no allocation or Rc.
pub(crate) struct RuntimeCratePath(Option<Rc<str>>);

impl RuntimeCratePath {
    fn as_str(&self) -> &str {
        self.0.as_deref().unwrap_or("::pbrs")
    }
}

impl std::fmt::Display for RuntimeCratePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

pub(crate) fn set_runtime_crate_path(path: Option<&str>) {
    let configured = path
        .map(str::trim)
        .filter(|path| !matches!(*path, "pbrs" | "::pbrs"));
    RUNTIME_CRATE.with(|current| {
        *current.borrow_mut() = configured.map(|path| {
            let first = path.split("::").next().unwrap_or_default().trim();
            if path.starts_with("::") || matches!(first, "crate" | "self" | "super") {
                Rc::from(path)
            } else {
                Rc::from(format!("::{path}"))
            }
        });
    });
}

pub(crate) fn runtime_crate_path() -> RuntimeCratePath {
    RuntimeCratePath(RUNTIME_CRATE.with(|current| current.borrow().clone()))
}

/// Resolve a framework-owned static fragment before user paths are formatted.
pub(crate) fn runtime_path(default: &'static str) -> Cow<'static, str> {
    let runtime = runtime_crate_path();
    // Match only complete framework-owned static fragments. User paths and
    // attributes are formatted afterwards. The ordinary and alloc defaults
    // both borrow static text instead of allocating replacement strings.
    let owned = if alloc_only_enabled() {
        match default {
            "::std::boxed::Box" => "::pbrs::__alloc::boxed::Box",
            "::std::string::String" => "::pbrs::__alloc::string::String",
            "::std::vec::Vec" => "::pbrs::__alloc::vec::Vec",
            "::std::sync::OnceLock" => "::pbrs::rt::MemoCell",
            "::std::fmt" => "::core::fmt",
            "::core::option::Option<::std::boxed::Box<::pbrs::rt::LazyStr>>" => {
                "::core::option::Option<::pbrs::__alloc::boxed::Box<::pbrs::rt::LazyStr>>"
            }
            "::core::option::Option<::std::boxed::Box<::pbrs::rt::LazyBytes>>" => {
                "::core::option::Option<::pbrs::__alloc::boxed::Box<::pbrs::rt::LazyBytes>>"
            }
            _ => default,
        }
    } else {
        default
    };
    match runtime.0 {
        None => Cow::Borrowed(owned),
        Some(prefix) => Cow::Owned(owned.replace("::pbrs::", &format!("{prefix}::"))),
    }
}

/// Normalize a framework crate prefix without inspecting user fragments.
fn normalized_rpc_alias(path: Option<&str>, default: &str) -> Option<Rc<str>> {
    path.map(str::trim)
        .filter(|path| *path != default && path.strip_prefix("::") != Some(default))
        .map(|path| {
            let first = path.split("::").next().unwrap_or_default().trim();
            if path.starts_with("::") || matches!(first, "crate" | "self" | "super") {
                Rc::from(path)
            } else {
                Rc::from(format!("::{path}"))
            }
        })
}

pub(crate) fn set_rpc_crate_paths(grpc: Option<&str>, adapter: Option<&str>) {
    GRPC_CRATE.with(|current| *current.borrow_mut() = normalized_rpc_alias(grpc, "pbrs_grpc"));
    TONIC_CRATE.with(|current| {
        *current.borrow_mut() = normalized_rpc_alias(adapter, "protobuf_tonic");
    });
}

/// A native framework path; default emission borrows static text.
pub(crate) struct GrpcCratePath {
    prefix: Option<Rc<str>>,
    suffix: &'static str,
}

impl GrpcCratePath {
    pub(crate) fn with_suffix(&self, suffix: &'static str) -> Self {
        Self {
            prefix: self.prefix.clone(),
            suffix,
        }
    }
}

impl std::fmt::Display for GrpcCratePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.prefix.as_deref().unwrap_or("::pbrs_grpc"))?;
        formatter.write_str(self.suffix)
    }
}

pub(crate) fn grpc_crate_path() -> GrpcCratePath {
    GrpcCratePath {
        prefix: GRPC_CRATE.with(|current| current.borrow().clone()),
        suffix: "",
    }
}

/// The built-in adapter codec; explicit user codec paths are resolved elsewhere.
pub(crate) fn adapter_codec_path() -> Cow<'static, str> {
    TONIC_CRATE.with(|current| match current.borrow().as_deref() {
        None => Cow::Borrowed("::protobuf_tonic::ProtobufCodec"),
        Some(prefix) => Cow::Owned(format!("{prefix}::ProtobufCodec")),
    })
}

#[cfg(test)]
mod runtime_path_tests {
    use super::*;

    #[test]
    fn comment_selectors_replace_roundtrip_and_reset() {
        let mut config = Config::new();
        config.disable_comments_for(["old"]);
        let paths = [".pkg.Parent", "field", " trailing ", "a,b"];
        config.disable_comments_for(paths);
        let parsed =
            parse_plugin_parameter(&config.to_parameter_string()).expect("selector options");
        assert_eq!(parsed.comment_selectors, paths);
        let guard = CodegenStateGuard::new();
        apply_resolved_config(&resolve_options(&parsed));
        assert!(comments_disabled("pkg.Parent", Some("child")));
        assert!(comments_disabled("elsewhere.Parent", Some("field")));
        assert!(!comments_disabled("pkg.Parentish", Some("child")));
        assert!(!comments_disabled("elsewhere.Parent", Some("other_field")));
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(!comments_disabled("pkg.Parent", None)));
        });
        config.disable_comments(true);
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("global override"),
        ));
        assert!(comments_disabled("unselected.Type", None));
        config.disable_comments(false);
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("selected only"),
        ));
        assert!(!comments_disabled("unselected.Type", None));
        assert!(comments_disabled("pkg.Parent", None));
        config.disable_comments_for(core::iter::empty::<&str>());
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("empty reset"),
        ));
        assert!(!comments_disabled("pkg.Parent", None));
        drop(guard);
        assert!(!comments_disabled("pkg.Parent", None));
        for value in [
            "disable_comments_for",
            "disable_comments_for_hex=xx",
            "disable_comments_for_hex=ff",
            "disable_comments_for_hex=0",
        ] {
            assert!(matches!(
                parse_plugin_parameter(value),
                Err(CodegenError::InvalidParameter { .. })
            ));
        }
    }

    #[test]
    fn debug_selectors_replace_escape_and_reset() {
        let mut config = Config::new();
        config.skip_debug_for(["old"]);
        let paths = [".pkg.Parent", "State", " trailing ", "a,b", "a:b", "a=b"];
        config.skip_debug_for(paths).skip_debug(false);
        let params = config.to_parameter_string();
        assert!(params.contains("skip_debug_for=.pkg.Parent"));
        assert!(params.contains("skip_debug_for_hex=612c62"));
        let parsed = parse_plugin_parameter(&params).expect("selector options");
        assert_eq!(parsed.debug_selectors, paths);
        let guard = CodegenStateGuard::new();
        apply_resolved_config(&resolve_options(&parsed));
        assert!(skip_message_debug("pkg.Parent.Nested"));
        assert!(skip_selected_debug("other.State"));
        assert!(!skip_message_debug("pkg.Parentish"));
        assert!(!skip_selected_debug("other.OtherState"));
        assert!(!skip_selected_debug("other.State.VALUE"));
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(!skip_selected_debug("other.State")));
        });
        config.skip_debug(true);
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("global debug switch"),
        ));
        assert!(skip_message_debug("other.Message"));
        assert!(!skip_selected_debug("other.Enum"));
        config
            .skip_debug(false)
            .skip_debug_for(core::iter::empty::<&str>());
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("empty selector list"),
        ));
        assert!(!skip_message_debug("pkg.Parent"));
        assert!(!skip_selected_debug("other.State"));
        config.skip_debug_for(["."]);
        apply_resolved_config(&resolve_options(
            &parse_plugin_parameter(&config.to_parameter_string()).expect("root selector"),
        ));
        assert!(skip_message_debug("other.Message"));
        assert!(skip_selected_debug("other.Enum"));
        drop(guard);
        assert!(!skip_selected_debug("other.Enum"));
        for parameter in [
            "skip_debug_for",
            "skip_debug_for_hex",
            "skip_debug_for_hex=xz",
            "skip_debug_for_hex=ff",
            "skip_debug_for_hex=0",
        ] {
            match parse_plugin_parameter(parameter) {
                Err(CodegenError::InvalidParameter { key, .. }) => {
                    assert_eq!(key, parameter.split('=').next().expect("parameter key"));
                }
                other => panic!("expected invalid selector, got {other:?}"),
            }
        }
    }

    #[test]
    fn alloc_output_profile_paths_options_and_reset() {
        let mut config = Config::new();
        config.alloc_only(true);
        assert_eq!(config.to_parameter_string(), "alloc_only=true");
        let explicit = parse_plugin_parameter(&config.to_parameter_string()).expect("alloc option");
        let resolved = resolve_options(&explicit);
        assert!(resolved.alloc_only && resolved.no_reflect);
        assert_eq!(resolved.stubs, StubStyle::None);
        assert!(!resolved.emit_json && !resolved.emit_text && !resolved.shared_pool);
        assert!(validate_resolved_options(&resolved).is_ok());
        for suffix in [
            "stubs=kernel",
            "stubs=tonic",
            "stubs=compat",
            "no_reflect=false",
            "emit_json=true",
            "emit_text=true",
            "shared_pool=true",
            "shared_descriptor_set=true",
        ] {
            let option = parse_plugin_parameter(&format!("alloc_only=true,{suffix}"))
                .expect("incompatible option is syntactically valid");
            assert!(
                matches!(validate_resolved_options(&resolve_options(&option)),
                Err(CodegenError::InvalidParameter { key, .. }) if key == "alloc_only")
            );
        }
        let guard = CodegenStateGuard::new();
        apply_resolved_config(&resolved);
        assert_eq!(
            runtime_path("::std::boxed::Box"),
            "::pbrs::__alloc::boxed::Box"
        );
        assert!(matches!(
            runtime_path("::std::boxed::Box"),
            Cow::Borrowed(_)
        ));
        assert_eq!(
            runtime_path("::std::sync::OnceLock"),
            "::pbrs::rt::MemoCell"
        );
        assert_eq!(runtime_path("::std::fmt"), "::core::fmt");
        set_runtime_crate_path(Some("crate::runtime"));
        let user = "crate::foreign::std::Owned";
        assert_eq!(
            format!("{}<{user}>", runtime_path("::std::boxed::Box")),
            "crate::runtime::__alloc::boxed::Box<crate::foreign::std::Owned>"
        );
        drop(guard);
        assert!(!alloc_only_enabled());
        assert_eq!(runtime_path("::std::boxed::Box"), "::std::boxed::Box");
        config.alloc_only(false);
        assert_eq!(config.to_parameter_string(), "alloc_only=false");
        assert!(
            !resolve_options(
                &parse_plugin_parameter(&config.to_parameter_string()).expect("false option")
            )
            .alloc_only
        );
        assert!(matches!(parse_plugin_parameter("alloc_only=perhaps"),
            Err(CodegenError::InvalidParameter { key, .. }) if key == "alloc_only"));
    }

    #[test]
    fn rpc_prefixes_normalize_without_rewriting_user_fragments_and_reset() {
        let guard = CodegenStateGuard::new();
        assert!(matches!(adapter_codec_path(), Cow::Borrowed(_)));
        for (configured, expected) in [
            ("rpc_alias", "::rpc_alias"),
            ("::rpc_alias", "::rpc_alias"),
            ("crate::rpc", "crate::rpc"),
            ("self::rpc", "self::rpc"),
            ("super::rpc", "super::rpc"),
        ] {
            set_rpc_crate_paths(Some(configured), Some(configured));
            let native = grpc_crate_path();
            let compat = native.with_suffix("::compat");
            let user = "crate::foreign::pbrs_grpc_extra::Input";
            assert_eq!(
                format!("{native}::Request<{user}>"),
                format!("{expected}::Request<{user}>")
            );
            assert_eq!(
                format!("{compat}::Request<{user}>"),
                format!("{expected}::compat::Request<{user}>")
            );
            assert_eq!(adapter_codec_path(), format!("{expected}::ProtobufCodec"));
        }
        set_rpc_crate_paths(Some("::pbrs_grpc"), Some("protobuf_tonic"));
        assert!(GRPC_CRATE.with(|current| current.borrow().is_none()));
        assert!(matches!(adapter_codec_path(), Cow::Borrowed(_)));
        set_rpc_crate_paths(Some("old_alias"), Some("old_adapter"));
        drop(guard);
        assert_eq!(format!("{}", grpc_crate_path()), "::pbrs_grpc");
        assert!(matches!(adapter_codec_path(), Cow::Borrowed(_)));
    }

    #[test]
    fn framework_prefixes_are_absolute_without_rewriting_user_fragments() {
        let guard = CodegenStateGuard::new();
        assert!(matches!(
            runtime_path("::pbrs::ParseError"),
            Cow::Borrowed(_)
        ));
        for (configured, expected) in [
            ("pb_runtime", "::pb_runtime"),
            ("::pb_runtime", "::pb_runtime"),
            ("crate::runtime", "crate::runtime"),
            ("self::runtime", "self::runtime"),
            ("super::runtime", "super::runtime"),
        ] {
            set_runtime_crate_path(Some(configured));
            let runtime = runtime_crate_path();
            let user = "crate::foreign::pbrs::Child";
            assert_eq!(
                format!("{runtime}::Repeated<{user}>"),
                format!("{expected}::Repeated<{user}>")
            );
            assert_eq!(
                runtime_path("::pbrs::ParseError"),
                format!("{expected}::ParseError")
            );
        }
        drop(guard);
        assert!(matches!(
            runtime_path("::pbrs::ParseError"),
            Cow::Borrowed(_)
        ));
    }
}

pub(crate) struct CodegenStateGuard;

impl CodegenStateGuard {
    pub(crate) fn new() -> Self {
        Self::reset();
        Self
    }

    fn reset() {
        IDENTS.with(|c| c.borrow_mut().clear());
        FIELD_IDENTS.with(|c| c.borrow_mut().clear());
        FIELD_RAWS.with(|c| c.borrow_mut().clear());
        STUBS.with(|c| c.set(StubStyle::Kernel));
        EMIT_DEPS.with(|c| c.set(false));
        OWNED_MESSAGE_FIELDS.with(|c| c.set(false));
        SAFE_MESSAGE_DEFAULTS.with(|c| c.set(false));
        ALLOC_ONLY.with(|c| c.set(false));
        BOXED_FIELDS.with(|c| *c.borrow_mut() = None);
        BOXED_FIELD_NUMBERS.with(|c| c.borrow_mut().clear());
        HAS_BOXED_FIELDS.with(|c| c.set(false));
        BTREE_FIELDS.with(|c| *c.borrow_mut() = None);
        BTREE_FIELD_NUMBERS.with(|c| c.borrow_mut().clear());
        HAS_BTREE_FIELDS.with(|c| c.set(false));
        BYTES_FIELDS.with(|c| *c.borrow_mut() = None);
        BYTES_FIELD_NUMBERS.with(|c| c.borrow_mut().clear());
        BYTES_SHARED_CHILDREN.with(|c| c.borrow_mut().clear());
        HAS_BYTES_FIELDS.with(|c| c.set(false));
        BYTES_ACCESSORS.with(|c| c.borrow_mut().clear());
        ENABLE_TYPE_NAMES.with(|c| c.set(false));
        RETAIN_ENUM_PREFIX.with(|c| c.set(false));
        TYPE_NAME_DOMAINS.with(|c| c.borrow_mut().clear());
        NO_WKT.with(|c| c.set(false));
        SHARED_POOL.with(|c| c.set(false));
        NO_REFLECT.with(|c| c.set(false));
        EMIT_JSON.with(|c| c.set(true));
        EMIT_TEXT.with(|c| c.set(true));
        BUILD_CLIENT.with(|c| c.set(true));
        BUILD_SERVER.with(|c| c.set(true));
        GENERATE_DEFAULT_STUBS.with(|c| c.set(true));
        USE_ARC_SELF.with(|c| c.set(false));
        DISABLE_COMMENTS.with(|c| c.set(false));
        COMMENT_SELECTORS.with(|c| c.borrow_mut().clear());
        SKIP_DEBUG.with(|c| c.set(false));
        DEBUG_SELECTORS.with(|c| c.borrow_mut().clear());
        TONIC_PROST_LAYOUT.with(|c| c.set(false));
        BUILD_TRANSPORT.with(|c| c.set(true));
        CURRENT_TARGET.with(|c| c.borrow_mut().clear());
        CURRENT_PACKAGE.with(|c| c.borrow_mut().clear());
        TYPE_PATHS.with(|c| c.borrow_mut().clear());
        TYPE_FILES.with(|c| *c.borrow_mut() = None);
        REQUIRED_MESSAGE_TYPES.with(|c| *c.borrow_mut() = None);
        EXTERN_PATHS.with(|c| c.borrow_mut().clear());
        RUNTIME_CRATE.with(|c| *c.borrow_mut() = None);
        GRPC_CRATE.with(|c| *c.borrow_mut() = None);
        TONIC_CRATE.with(|c| *c.borrow_mut() = None);
        CODEC_PATH.with(|c| *c.borrow_mut() = None);
        TYPE_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        MESSAGE_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        ENUM_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        FIELD_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        CLIENT_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        SERVER_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        CLIENT_MOD_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        SERVER_MOD_ATTRIBUTES.with(|c| c.borrow_mut().clear());
        TRAIT_ATTRIBUTES.with(|c| c.borrow_mut().clear());
    }
}

impl Drop for CodegenStateGuard {
    fn drop(&mut self) {
        Self::reset();
    }
}

/// Which gRPC service stubs to emit alongside generated messages.
///
/// A `.proto` `service` block turns into client and server types. Which flavour
/// you get depends on which gRPC stack you are using; the two are mutually
/// exclusive because they claim the same `FooClient` / `FooServer` names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stubs {
    /// Messages only.
    None,
    /// `tonic` 0.14 stubs over `protobuf_tonic::ProtobufCodec`.
    /// Select with [`Config::emit_tonic_stubs`].
    Tonic,
    /// Native `pbrs-grpc` stubs. The default. Requires the generating crate
    /// to depend on `pbrs-grpc`. `FooClient` dials with `connect` /
    /// `connect_tls` / `connect_unix` / `from_io`; `FooServer` serves with
    /// `serve` / `serve_tls` / `serve_unix`.
    /// The `protoc-gen-pbrs` plugin uses this default; set
    /// `PURE_PROTOBUF_STUBS=tonic` for tonic stubs.
    #[default]
    Kernel,
}

// The public Stubs selector is exhaustive in pbrs 0.2.0. New generator
// surfaces must not add variants or change discriminants on that API.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StubStyle {
    None,
    Tonic,
    TonicCompat,
    #[default]
    Kernel,
}

impl From<Stubs> for StubStyle {
    fn from(stubs: Stubs) -> Self {
        match stubs {
            Stubs::None => Self::None,
            Stubs::Tonic => Self::Tonic,
            Stubs::Kernel => Self::Kernel,
        }
    }
}

/// Resolve the stub flavour from the active thread-local config.
#[allow(dead_code, reason = "helper for inspecting current stub flavour")]
pub(crate) fn stubs_setting() -> StubStyle {
    STUBS.with(Cell::get)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExplicitOptions {
    stubs: Option<StubStyle>,
    emit_deps: Option<bool>,
    owned_message_fields: Option<bool>,
    safe_message_defaults: Option<bool>,
    alloc_only: Option<bool>,
    boxed_fields: Vec<String>,
    btree_fields: Vec<String>,
    bytes_fields: Vec<String>,
    enable_type_names: Option<bool>,
    retain_enum_prefix: Option<bool>,
    type_name_domains: Vec<(String, String)>,
    no_wkt: Option<bool>,
    shared_pool: Option<bool>,
    shared_descriptor_set: Option<bool>,
    no_reflect: Option<bool>,
    emit_json: Option<bool>,
    emit_text: Option<bool>,
    build_client: Option<bool>,
    build_server: Option<bool>,
    generate_default_stubs: Option<bool>,
    use_arc_self: Option<bool>,
    tonic_prost_layout: Option<bool>,
    build_transport: Option<bool>,
    disable_comments: Option<bool>,
    comment_selectors: Vec<String>,
    skip_debug: Option<bool>,
    debug_selectors: Vec<String>,
    include_file: Option<String>,
    pub(crate) extern_paths: Vec<(String, String)>,
    pub(crate) runtime_crate: Option<String>,
    pub(crate) grpc_crate: Option<String>,
    pub(crate) tonic_crate: Option<String>,
    pub(crate) codec_path: Option<String>,
    pub(crate) type_attributes: Vec<(String, String)>,
    pub(crate) message_attributes: Vec<(String, String)>,
    pub(crate) enum_attributes: Vec<(String, String)>,
    pub(crate) field_attributes: Vec<(String, String)>,
    pub(crate) client_attributes: Vec<(String, String)>,
    pub(crate) server_attributes: Vec<(String, String)>,
    pub(crate) client_mod_attributes: Vec<(String, String)>,
    pub(crate) server_mod_attributes: Vec<(String, String)>,
    pub(crate) trait_attributes: Vec<(String, String)>,
    include_source_info: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedConfig {
    pub(crate) stubs: StubStyle,
    pub(crate) emit_deps: bool,
    pub(crate) owned_message_fields: bool,
    pub(crate) safe_message_defaults: bool,
    pub(crate) alloc_only: bool,
    pub(crate) boxed_fields: Vec<String>,
    pub(crate) btree_fields: Vec<String>,
    pub(crate) bytes_fields: Vec<String>,
    pub(crate) enable_type_names: bool,
    pub(crate) retain_enum_prefix: bool,
    pub(crate) type_name_domains: Vec<(String, String)>,
    pub(crate) no_wkt: bool,
    pub(crate) shared_pool: bool,
    pub(crate) shared_descriptor_set: bool,
    pub(crate) no_reflect: bool,
    pub(crate) emit_json: bool,
    pub(crate) emit_text: bool,
    pub(crate) build_client: bool,
    pub(crate) build_server: bool,
    pub(crate) generate_default_stubs: bool,
    pub(crate) use_arc_self: bool,
    pub(crate) tonic_prost_layout: bool,
    pub(crate) build_transport: bool,
    pub(crate) disable_comments: bool,
    pub(crate) comment_selectors: Vec<String>,
    pub(crate) skip_debug: bool,
    pub(crate) debug_selectors: Vec<String>,
    pub(crate) include_file: String,
    pub(crate) extern_paths: Vec<(String, String)>,
    pub(crate) runtime_crate: Option<String>,
    pub(crate) grpc_crate: Option<String>,
    pub(crate) tonic_crate: Option<String>,
    pub(crate) codec_path: Option<String>,
    pub(crate) type_attributes: Vec<(String, String)>,
    pub(crate) message_attributes: Vec<(String, String)>,
    pub(crate) enum_attributes: Vec<(String, String)>,
    pub(crate) field_attributes: Vec<(String, String)>,
    pub(crate) client_attributes: Vec<(String, String)>,
    pub(crate) server_attributes: Vec<(String, String)>,
    pub(crate) client_mod_attributes: Vec<(String, String)>,
    pub(crate) server_mod_attributes: Vec<(String, String)>,
    pub(crate) trait_attributes: Vec<(String, String)>,
    pub(crate) include_source_info: bool,
}

pub(crate) fn parse_bool_param(key: &str, val: Option<&str>) -> Result<bool, CodegenError> {
    match val {
        None | Some("true") | Some("1") => Ok(true),
        Some("false") | Some("0") => Ok(false),
        Some(other) => Err(CodegenError::InvalidParameter {
            key: key.to_string(),
            detail: format!("expected 'true' or 'false' for '{key}', got '{other}'"),
        }),
    }
}

pub(crate) fn typed_extension_name(value: Option<&str>) -> Result<String, CodegenError> {
    let name = value.unwrap_or_default().trim();
    let name = name.strip_prefix('.').unwrap_or(name);
    if name.is_empty()
        || !name.split('.').all(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    {
        return Err(CodegenError::InvalidParameter {
            key: "typed_extension".into(),
            detail: "expected a fully qualified protobuf extension name".into(),
        });
    }
    Ok(name.to_string())
}

fn parameter_hex(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 2);
    for byte in value.bytes() {
        out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(HEX_DIGITS[usize::from(byte & 15)]));
    }
    out
}

// Builder options share the plugin's comma-separated parameter format.
// Encode both parts when either would be mistaken for a separator.
fn attribute_parameter(key: &str, path: &str, attr: &str) -> String {
    if path.contains([',', '=']) || attr.contains(',') {
        format!("{key}_hex={}={}", parameter_hex(path), parameter_hex(attr))
    } else {
        format!("{key}={path}={attr}")
    }
}

fn decode_parameter_hex(value: &str) -> Result<String, CodegenError> {
    let bad = || CodegenError::InvalidParameter {
        key: "type_name_domain_hex".to_owned(),
        detail: "expected hexadecimal UTF-8 matcher and domain".to_owned(),
    };
    if value.len() % 2 != 0 {
        return Err(bad());
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in value.as_bytes().chunks_exact(2) {
        let high = char::from(pair[0]).to_digit(16).ok_or_else(bad)?;
        let low = char::from(pair[1]).to_digit(16).ok_or_else(bad)?;
        bytes.push((high * 16 + low) as u8);
    }
    String::from_utf8(bytes).map_err(|_| bad())
}

/// Resolve a type URL domain with Prost's exact/suffix/prefix/global priority.
pub(crate) fn type_name_domain(full_name: &str) -> String {
    TYPE_NAME_DOMAINS.with(|domains| {
        let domains = domains.borrow();
        let full = format!(".{}", full_name.trim_start_matches('.'));
        let lookup = |name: &str| {
            domains
                .iter()
                .find(|(matcher, _)| matcher == name)
                .map(|(_, domain)| domain.clone())
        };
        if let Some(domain) = lookup(&full) {
            return domain;
        }
        let mut suffix = full.as_str();
        while let Some((_, rest)) = suffix.split_once('.') {
            if rest.is_empty() {
                break;
            }
            if let Some(domain) = lookup(rest) {
                return domain;
            }
            suffix = rest;
        }
        let mut prefix = full.as_str();
        while let Some((rest, _)) = prefix.rsplit_once('.') {
            if rest.is_empty() {
                break;
            }
            if let Some(domain) = lookup(rest) {
                return domain;
            }
            prefix = rest;
        }
        lookup(".").unwrap_or_default()
    })
}

pub(crate) fn parse_plugin_parameter(parameter: &str) -> Result<ExplicitOptions, CodegenError> {
    let mut explicit = ExplicitOptions::default();
    for item in parameter.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (key, val) = match item.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim())),
            None => (item, None),
        };
        match key {
            "typed_extension" => {
                // Every extension gets an identifier. Accept the selection that
                // earlier versions needed.
                typed_extension_name(val)?;
            }
            "stubs" => {
                let s = match val {
                    Some("kernel") => StubStyle::Kernel,
                    Some("tonic") => StubStyle::Tonic,
                    Some("none") => StubStyle::None,
                    Some("compat" | "tonic_compat" | "tonic-compat") => StubStyle::TonicCompat,
                    Some(other) => {
                        return Err(CodegenError::InvalidParameter {
                            key: "stubs".to_string(),
                            detail: format!(
                                "expected 'kernel', 'tonic', 'compat', or 'none' for 'stubs', got '{other}'"
                            ),
                        });
                    }
                    None => {
                        return Err(CodegenError::InvalidParameter {
                            key: "stubs".to_string(),
                            detail: "expected value for 'stubs' parameter ('kernel', 'tonic', 'compat', or 'none')"
                                .to_string(),
                        });
                    }
                };
                explicit.stubs = Some(s);
            }
            "emit_deps" => {
                explicit.emit_deps = Some(parse_bool_param("emit_deps", val)?);
            }
            "enable_type_names" => {
                explicit.enable_type_names = Some(parse_bool_param("enable_type_names", val)?);
            }
            "retain_enum_prefix" => {
                explicit.retain_enum_prefix = Some(parse_bool_param("retain_enum_prefix", val)?);
            }
            "type_name_domain" | "type_name_domain_hex" => {
                let value = val.and_then(|value| value.split_once('=')).ok_or_else(|| {
                    CodegenError::InvalidParameter {
                        key: key.to_owned(),
                        detail: "expected 'matcher=domain'".to_owned(),
                    }
                })?;
                let (matcher, domain) = if key == "type_name_domain_hex" {
                    (
                        decode_parameter_hex(value.0)?,
                        decode_parameter_hex(value.1)?,
                    )
                } else {
                    (value.0.to_owned(), value.1.to_owned())
                };
                explicit.type_name_domains.push((matcher, domain));
            }
            "owned_message_fields" => {
                explicit.owned_message_fields =
                    Some(parse_bool_param("owned_message_fields", val)?);
            }
            "alloc_only" => {
                explicit.alloc_only = Some(parse_bool_param("alloc_only", val)?);
            }
            "safe_message_defaults" => {
                explicit.safe_message_defaults =
                    Some(parse_bool_param("safe_message_defaults", val)?);
            }
            "boxed" | "boxed_hex" => {
                let value = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: "expected a protobuf field selector".to_string(),
                })?;
                let selector = if key == "boxed_hex" {
                    decode_parameter_hex(value).map_err(|_| CodegenError::InvalidParameter {
                        key: key.to_string(),
                        detail: "expected a hexadecimal UTF-8 field selector".to_string(),
                    })?
                } else {
                    value.to_string()
                };
                explicit.boxed_fields.push(selector);
            }
            "bytes" | "bytes_hex" => {
                let value = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: "expected a protobuf field selector".to_string(),
                })?;
                let selector = if key == "bytes_hex" {
                    decode_parameter_hex(value).map_err(|_| CodegenError::InvalidParameter {
                        key: key.to_string(),
                        detail: "expected a hexadecimal UTF-8 field selector".to_string(),
                    })?
                } else {
                    value.to_string()
                };
                explicit.bytes_fields.push(selector);
            }
            "btree_map" | "btree_map_hex" => {
                let value = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: "expected a protobuf map field selector".to_string(),
                })?;
                let selector = if key == "btree_map_hex" {
                    decode_parameter_hex(value).map_err(|_| CodegenError::InvalidParameter {
                        key: key.to_string(),
                        detail: "expected a hexadecimal UTF-8 field selector".to_string(),
                    })?
                } else {
                    value.to_string()
                };
                explicit.btree_fields.push(selector);
            }
            "no_wkt" => {
                explicit.no_wkt = Some(parse_bool_param("no_wkt", val)?);
            }
            "shared_pool" => {
                explicit.shared_pool = Some(parse_bool_param("shared_pool", val)?);
            }
            "shared_descriptor_set" => {
                explicit.shared_descriptor_set =
                    Some(parse_bool_param("shared_descriptor_set", val)?);
            }
            "no_reflect" => {
                explicit.no_reflect = Some(parse_bool_param("no_reflect", val)?);
            }
            "emit_reflection" => {
                explicit.no_reflect = Some(!parse_bool_param("emit_reflection", val)?);
            }
            "emit_json" => {
                explicit.emit_json = Some(parse_bool_param("emit_json", val)?);
            }
            "emit_text" => {
                explicit.emit_text = Some(parse_bool_param("emit_text", val)?);
            }
            "build_client" => {
                explicit.build_client = Some(parse_bool_param("build_client", val)?);
            }
            "build_server" => {
                explicit.build_server = Some(parse_bool_param("build_server", val)?);
            }
            "generate_default_stubs" => {
                explicit.generate_default_stubs =
                    Some(parse_bool_param("generate_default_stubs", val)?);
            }
            "use_arc_self" => {
                explicit.use_arc_self = Some(parse_bool_param("use_arc_self", val)?);
            }
            "tonic_prost_layout" => {
                explicit.tonic_prost_layout = Some(parse_bool_param("tonic_prost_layout", val)?);
            }
            "build_transport" => {
                explicit.build_transport = Some(parse_bool_param("build_transport", val)?);
            }
            "disable_comments_for" | "disable_comments_for_hex" => {
                let value = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: "expected a protobuf path selector".into(),
                })?;
                let selector = if key == "disable_comments_for_hex" {
                    decode_parameter_hex(value)?
                } else {
                    value.to_owned()
                };
                explicit.comment_selectors.push(selector);
            }
            "disable_comments" => {
                explicit.disable_comments = Some(parse_bool_param("disable_comments", val)?);
            }
            "skip_debug_for" | "skip_debug_for_hex" => {
                let invalid = || CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: "expected a protobuf path selector".into(),
                };
                let value = val.ok_or_else(invalid)?;
                let selector = if key == "skip_debug_for_hex" {
                    decode_parameter_hex(value).map_err(|_| invalid())?
                } else {
                    value.to_owned()
                };
                explicit.debug_selectors.push(selector);
            }
            "skip_debug" => {
                explicit.skip_debug = Some(parse_bool_param("skip_debug", val)?);
            }
            "compile_well_known_types" => {
                explicit.no_wkt = Some(!parse_bool_param("compile_well_known_types", val)?);
            }
            "include_file" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "include_file".to_string(),
                    detail: "expected value for 'include_file'".to_string(),
                })?;
                if val_str.trim().is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "include_file".to_string(),
                        detail: "empty include_file".to_string(),
                    });
                }
                explicit.include_file = Some(val_str.trim().to_string());
            }
            "extern_path" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "extern_path".to_string(),
                    detail: "expected 'proto_path=rust_path' for 'extern_path'".to_string(),
                })?;
                let (proto_path, rust_path) =
                    val_str
                        .split_once('=')
                        .ok_or_else(|| CodegenError::InvalidParameter {
                            key: "extern_path".to_string(),
                            detail: format!(
                                "expected 'proto_path=rust_path' for 'extern_path', got '{val_str}'"
                            ),
                        })?;
                let proto_path = proto_path.trim();
                let rust_path = rust_path.trim();
                if proto_path.is_empty() || rust_path.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "extern_path".to_string(),
                        detail: format!(
                            "invalid empty proto_path or rust_path in 'extern_path={val_str}'"
                        ),
                    });
                }
                let norm_proto = proto_path.trim_start_matches('.');
                if let Some((_, existing_rust)) = explicit
                    .extern_paths
                    .iter()
                    .find(|(p, _)| p.trim_start_matches('.') == norm_proto)
                {
                    if existing_rust != rust_path {
                        return Err(CodegenError::InvalidParameter {
                            key: "extern_path".to_string(),
                            detail: format!(
                                "conflicting mapping for '{proto_path}': already mapped to '{existing_rust}', cannot remap to '{rust_path}'"
                            ),
                        });
                    }
                } else {
                    explicit
                        .extern_paths
                        .push((proto_path.to_string(), rust_path.to_string()));
                }
            }
            "runtime_crate" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "runtime_crate".to_string(),
                    detail: "expected value for 'runtime_crate'".to_string(),
                })?;
                let val_str = val_str.trim();
                if val_str.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "runtime_crate".to_string(),
                        detail: "empty crate alias for 'runtime_crate'".to_string(),
                    });
                }
                if let Some(existing) = &explicit.runtime_crate {
                    if existing != val_str {
                        return Err(CodegenError::InvalidParameter {
                            key: "runtime_crate".to_string(),
                            detail: format!(
                                "conflicting runtime_crate: already set to '{existing}', cannot reset to '{val_str}'"
                            ),
                        });
                    }
                }
                explicit.runtime_crate = Some(val_str.to_string());
            }
            "grpc_crate" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "grpc_crate".to_string(),
                    detail: "expected value for 'grpc_crate'".to_string(),
                })?;
                let val_str = val_str.trim();
                if val_str.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "grpc_crate".to_string(),
                        detail: "empty crate alias for 'grpc_crate'".to_string(),
                    });
                }
                if let Some(existing) = &explicit.grpc_crate {
                    if existing != val_str {
                        return Err(CodegenError::InvalidParameter {
                            key: "grpc_crate".to_string(),
                            detail: format!(
                                "conflicting grpc_crate: already set to '{existing}', cannot reset to '{val_str}'"
                            ),
                        });
                    }
                }
                explicit.grpc_crate = Some(val_str.to_string());
            }
            "tonic_crate" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "tonic_crate".to_string(),
                    detail: "expected value for 'tonic_crate'".to_string(),
                })?;
                let val_str = val_str.trim();
                if val_str.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "tonic_crate".to_string(),
                        detail: "empty crate alias for 'tonic_crate'".to_string(),
                    });
                }
                if let Some(existing) = &explicit.tonic_crate {
                    if existing != val_str {
                        return Err(CodegenError::InvalidParameter {
                            key: "tonic_crate".to_string(),
                            detail: format!(
                                "conflicting tonic_crate: already set to '{existing}', cannot reset to '{val_str}'"
                            ),
                        });
                    }
                }
                explicit.tonic_crate = Some(val_str.to_string());
            }
            "codec_path" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: "codec_path".to_string(),
                    detail: "expected value for 'codec_path'".to_string(),
                })?;
                let val_str = val_str.trim();
                if val_str.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: "codec_path".to_string(),
                        detail: "empty codec path for 'codec_path'".to_string(),
                    });
                }
                explicit.codec_path = Some(val_str.to_string());
            }
            "type_attribute"
            | "message_attribute"
            | "enum_attribute"
            | "field_attribute"
            | "client_attribute"
            | "server_attribute"
            | "client_mod_attribute"
            | "server_mod_attribute"
            | "trait_attribute"
            | "type_attribute_hex"
            | "message_attribute_hex"
            | "enum_attribute_hex"
            | "field_attribute_hex"
            | "client_attribute_hex"
            | "server_attribute_hex"
            | "client_mod_attribute_hex"
            | "server_mod_attribute_hex"
            | "trait_attribute_hex" => {
                let val_str = val.ok_or_else(|| CodegenError::InvalidParameter {
                    key: key.to_string(),
                    detail: format!("expected 'path=attribute' for '{key}'"),
                })?;
                let (path, attr) =
                    val_str
                        .split_once('=')
                        .ok_or_else(|| CodegenError::InvalidParameter {
                            key: key.to_string(),
                            detail: format!(
                                "expected 'path=attribute' for '{key}', got '{val_str}'"
                            ),
                        })?;
                let (path, attr) = if key.ends_with("_hex") {
                    let decode = |value| {
                        decode_parameter_hex(value).map_err(|_| CodegenError::InvalidParameter {
                            key: key.to_string(),
                            detail: "expected hexadecimal UTF-8 path and attribute".to_string(),
                        })
                    };
                    (decode(path)?, decode(attr)?)
                } else {
                    (path.to_string(), attr.to_string())
                };
                let path = path.trim();
                let attr = attr.trim();
                if path.is_empty() || attr.is_empty() {
                    return Err(CodegenError::InvalidParameter {
                        key: key.to_string(),
                        detail: format!("invalid empty path or attribute in '{key}={val_str}'"),
                    });
                }
                match key.strip_suffix("_hex").unwrap_or(key) {
                    "type_attribute" => explicit
                        .type_attributes
                        .push((path.to_string(), attr.to_string())),
                    "message_attribute" => explicit
                        .message_attributes
                        .push((path.to_string(), attr.to_string())),
                    "enum_attribute" => explicit
                        .enum_attributes
                        .push((path.to_string(), attr.to_string())),
                    "field_attribute" => explicit
                        .field_attributes
                        .push((path.to_string(), attr.to_string())),
                    "client_attribute" => explicit
                        .client_attributes
                        .push((path.to_string(), attr.to_string())),
                    "server_attribute" => explicit
                        .server_attributes
                        .push((path.to_string(), attr.to_string())),
                    "client_mod_attribute" => explicit
                        .client_mod_attributes
                        .push((path.to_string(), attr.to_string())),
                    "server_mod_attribute" => explicit
                        .server_mod_attributes
                        .push((path.to_string(), attr.to_string())),
                    "trait_attribute" => explicit
                        .trait_attributes
                        .push((path.to_string(), attr.to_string())),
                    _ => {}
                }
            }
            "include_source_info" | "source_info" | "preserve_comments" => {
                explicit.include_source_info = Some(parse_bool_param(key, val)?);
            }
            other => {
                return Err(CodegenError::UnknownParameter {
                    key: other.to_string(),
                    detail: format!("unrecognized plugin parameter key: '{other}'"),
                });
            }
        }
    }
    Ok(explicit)
}

pub(crate) fn resolve_options(explicit: &ExplicitOptions) -> ResolvedConfig {
    let alloc_only = explicit.alloc_only.unwrap_or(false);
    let tonic_prost_layout = explicit.tonic_prost_layout.unwrap_or(false);
    let stubs = if let Some(s) = explicit.stubs {
        s
    } else if tonic_prost_layout {
        StubStyle::Tonic
    } else if alloc_only {
        StubStyle::None
    } else {
        match std::env::var("PURE_PROTOBUF_STUBS").as_deref() {
            Ok("kernel") => StubStyle::Kernel,
            Ok("tonic") => StubStyle::Tonic,
            Ok("compat" | "tonic_compat" | "tonic-compat") => StubStyle::TonicCompat,
            Ok("none") => StubStyle::None,
            _ => StubStyle::Kernel,
        }
    };
    let emit_deps = if let Some(d) = explicit.emit_deps {
        d
    } else {
        matches!(
            std::env::var("PURE_PROTOBUF_EMIT_DEPS").as_deref(),
            Ok("1") | Ok("true")
        )
    };
    let no_wkt = if let Some(w) = explicit.no_wkt {
        w
    } else {
        match std::env::var("PURE_PROTOBUF_NO_WKT") {
            Ok(v) => !v.is_empty() && v != "0" && v != "false",
            Err(_) => false,
        }
    };
    let shared_pool = if let Some(p) = explicit.shared_pool {
        p
    } else if alloc_only {
        false
    } else {
        matches!(
            std::env::var("PURE_PROTOBUF_SHARED_POOL").as_deref(),
            Ok("1") | Ok("true")
        )
    };
    let no_reflect = if let Some(r) = explicit.no_reflect {
        r
    } else if alloc_only {
        true
    } else {
        matches!(
            std::env::var("PURE_PROTOBUF_NO_REFLECT").as_deref(),
            Ok("1") | Ok("true")
        )
    };
    let emit_json = if let Some(j) = explicit.emit_json {
        j
    } else if alloc_only {
        false
    } else if let Ok(v) = std::env::var("PURE_PROTOBUF_EMIT_JSON") {
        !v.is_empty() && v != "0" && v != "false"
    } else {
        !no_reflect
    };
    let emit_text = if let Some(t) = explicit.emit_text {
        t
    } else if alloc_only {
        false
    } else if let Ok(v) = std::env::var("PURE_PROTOBUF_EMIT_TEXT") {
        !v.is_empty() && v != "0" && v != "false"
    } else {
        !no_reflect
    };
    let build_client = explicit.build_client.unwrap_or(true);
    let build_server = explicit.build_server.unwrap_or(true);
    // tonic-build requires every method unless asked for defaults.
    let generate_default_stubs = explicit
        .generate_default_stubs
        .unwrap_or(!tonic_prost_layout);
    // `connect` needs Tonic's `transport` feature. `protobuf-tonic` enables it,
    // but a build with its own codec may not.
    let build_transport = explicit
        .build_transport
        .unwrap_or(tonic_prost_layout || explicit.codec_path.is_none());
    let use_arc_self = explicit.use_arc_self.unwrap_or(false);
    let disable_comments = explicit.disable_comments.unwrap_or(false);
    let skip_debug = explicit.skip_debug.unwrap_or(false);
    let include_file = explicit
        .include_file
        .clone()
        .unwrap_or_else(|| "mod.rs".to_string());
    let runtime_crate = explicit.runtime_crate.clone().or_else(|| {
        std::env::var("PURE_PROTOBUF_RUNTIME_CRATE")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let grpc_crate = explicit.grpc_crate.clone().or_else(|| {
        std::env::var("PURE_PROTOBUF_GRPC_CRATE")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let tonic_crate = explicit.tonic_crate.clone().or_else(|| {
        std::env::var("PURE_PROTOBUF_TONIC_CRATE")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let include_source_info = if let Some(si) = explicit.include_source_info {
        si
    } else {
        matches!(
            std::env::var("PURE_PROTOBUF_INCLUDE_SOURCE_INFO").as_deref(),
            Ok("1") | Ok("true")
        )
    };
    let mut extern_paths = explicit.extern_paths.clone();
    if tonic_prost_layout && explicit.no_wkt.is_none() {
        // Each package file must stand alone, so well-known types come from
        // the runtime the way prost-build takes them from `prost_types`.
        let runtime = runtime_crate.as_deref().unwrap_or("pbrs");
        let runtime = if runtime.starts_with("::") || runtime.starts_with("crate") {
            runtime.to_string()
        } else {
            format!("::{runtime}")
        };
        for name in BUNDLED_WKT_TYPES {
            let full = format!("google.protobuf.{name}");
            let mapped = explicit.extern_paths.iter().any(|(path, _)| {
                full.strip_prefix(path.trim_start_matches('.'))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            });
            if !mapped {
                extern_paths.push((format!(".{full}"), format!("{runtime}::wkt::{name}")));
            }
        }
    }
    ResolvedConfig {
        stubs,
        emit_deps,
        owned_message_fields: explicit.owned_message_fields.unwrap_or(false),
        safe_message_defaults: explicit.safe_message_defaults.unwrap_or(false),
        alloc_only,
        boxed_fields: explicit.boxed_fields.clone(),
        btree_fields: explicit.btree_fields.clone(),
        bytes_fields: explicit.bytes_fields.clone(),
        enable_type_names: explicit.enable_type_names.unwrap_or(false),
        retain_enum_prefix: explicit.retain_enum_prefix.unwrap_or(false),
        type_name_domains: explicit.type_name_domains.clone(),
        no_wkt,
        shared_pool,
        shared_descriptor_set: explicit.shared_descriptor_set.unwrap_or(false),
        no_reflect,
        emit_json,
        emit_text,
        build_client,
        build_server,
        generate_default_stubs,
        use_arc_self,
        tonic_prost_layout,
        build_transport,
        disable_comments,
        comment_selectors: explicit.comment_selectors.clone(),
        skip_debug,
        debug_selectors: explicit.debug_selectors.clone(),
        include_file,
        extern_paths,
        runtime_crate,
        grpc_crate,
        tonic_crate,
        codec_path: explicit.codec_path.clone(),
        type_attributes: explicit.type_attributes.clone(),
        message_attributes: explicit.message_attributes.clone(),
        enum_attributes: explicit.enum_attributes.clone(),
        field_attributes: explicit.field_attributes.clone(),
        client_attributes: explicit.client_attributes.clone(),
        server_attributes: explicit.server_attributes.clone(),
        client_mod_attributes: explicit.client_mod_attributes.clone(),
        server_mod_attributes: explicit.server_mod_attributes.clone(),
        trait_attributes: explicit.trait_attributes.clone(),
        include_source_info,
    }
}

pub(crate) fn build_client() -> bool {
    BUILD_CLIENT.with(Cell::get)
}

pub(crate) fn build_server() -> bool {
    BUILD_SERVER.with(Cell::get)
}

pub(crate) fn generate_default_stubs() -> bool {
    GENERATE_DEFAULT_STUBS.with(Cell::get)
}

pub(crate) fn use_arc_self() -> bool {
    USE_ARC_SELF.with(Cell::get)
}

pub(crate) fn tonic_prost_layout() -> bool {
    TONIC_PROST_LAYOUT.with(Cell::get)
}

pub(crate) fn build_transport() -> bool {
    BUILD_TRANSPORT.with(Cell::get)
}

pub(crate) fn selective_comments_enabled() -> bool {
    !DISABLE_COMMENTS.with(Cell::get)
        && COMMENT_SELECTORS.with(|selectors| !selectors.borrow().is_empty())
}

pub(crate) fn comments_disabled(owner: &str, member: Option<&str>) -> bool {
    if DISABLE_COMMENTS.with(Cell::get) {
        return true;
    }
    COMMENT_SELECTORS.with(|selectors| {
        let selectors = selectors.borrow();
        if selectors.is_empty() {
            return false;
        }
        // Only construct a field/method path when selectors are active.
        let path = member.map_or_else(
            || Cow::Borrowed(owner),
            |member| Cow::Owned(format!("{owner}.{member}")),
        );
        selectors
            .iter()
            .any(|rule| protobuf_path_matches(rule, &path))
    })
}

pub(crate) fn emit_reflection_enabled() -> bool {
    !NO_REFLECT.with(Cell::get)
}

pub(crate) fn emit_json_enabled() -> bool {
    EMIT_JSON.with(Cell::get)
}

pub(crate) fn emit_text_enabled() -> bool {
    EMIT_TEXT.with(Cell::get)
}

pub(crate) fn skip_message_debug(path: &str) -> bool {
    SKIP_DEBUG.with(Cell::get) || skip_selected_debug(path)
}

pub(crate) fn skip_selected_debug(path: &str) -> bool {
    DEBUG_SELECTORS.with(|selectors| {
        selectors
            .borrow()
            .iter()
            .any(|rule| protobuf_path_matches(rule, path))
    })
}

pub(crate) fn alloc_only_enabled() -> bool {
    ALLOC_ONLY.with(Cell::get)
}

pub(crate) fn validate_resolved_options(resolved: &ResolvedConfig) -> Result<(), CodegenError> {
    if resolved.alloc_only
        && (!resolved.no_reflect
            || resolved.emit_json
            || resolved.emit_text
            || resolved.stubs != StubStyle::None
            || resolved.shared_pool
            || resolved.shared_descriptor_set)
    {
        return Err(CodegenError::InvalidParameter {
            key: "alloc_only".into(),
            detail: "alloc-only output requires reflection, JSON/text, service stubs and shared descriptors to be disabled".into(),
        });
    }
    Ok(())
}

pub(crate) fn safe_message_defaults_enabled() -> bool {
    SAFE_MESSAGE_DEFAULTS.with(Cell::get)
}

pub(crate) fn tonic_codec_path() -> String {
    CODEC_PATH
        .with(|c| c.borrow().clone())
        .unwrap_or_else(|| "ProtobufCodec".to_string())
}

fn attr_path_matches(rule_path: &str, fq_path: &str) -> bool {
    rule_path == "*" || protobuf_path_matches(rule_path, fq_path)
}

pub(crate) fn protobuf_path_matches(rule_path: &str, fq_path: &str) -> bool {
    // A leading dot selects a fully qualified prefix; a relative path
    // selects a suffix. Match whole protobuf name components only.
    if rule_path == "." {
        return true;
    }
    let fq = fq_path.trim_start_matches('.');
    if rule_path.is_empty() || fq.is_empty() {
        return false;
    }
    if let Some(prefix) = rule_path.strip_prefix('.') {
        fq == prefix
            || fq
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    } else {
        fq == rule_path
            || fq
                .strip_suffix(rule_path)
                .is_some_and(|rest| rest.ends_with('.'))
    }
}

#[cfg(test)]
mod attribute_path_tests {
    use super::{CodegenError, Config, attr_path_matches, parameter_hex, parse_plugin_parameter};

    #[test]
    fn attribute_paths_match_protobuf_components() {
        let full = ".pkg.Outer.Inner.value";
        for path in [
            ".",
            "*",
            ".pkg",
            ".pkg.Outer",
            ".pkg.Outer.Inner.value",
            "pkg.Outer.Inner.value",
            "Outer.Inner.value",
            "Inner.value",
            "value",
        ] {
            assert!(attr_path_matches(path, full), "{path} should match {full}");
        }
        for path in [
            "",
            ".other",
            ".pk",
            ".pkg.Out",
            ".pkg.Outer.Inner.values",
            "Outer",
            "pkg.Outer",
            "ner.value",
            "alue",
        ] {
            assert!(
                !attr_path_matches(path, full),
                "{path} must not match {full}"
            );
        }
        assert!(attr_path_matches(".pkg.Outer", "pkg.Outer"));
        assert!(!attr_path_matches(".pkg.Outer", "other.pkg.Outer"));
    }

    #[test]
    fn attribute_parameters_round_trip_builder_and_plugin_values() {
        let mut config = Config::new();
        config
            .type_attribute(".", "#[allow(dead_code, unused_variables)]")
            .type_attribute(".pkg.Foo", "#[doc = \"ordinary\"]")
            .type_attribute(".pkg.Foo", "#[doc = \"Unicode λ, 雪\"]")
            .message_attribute(".pkg,odd=Name", "#[doc = \"message, λ\"]")
            .enum_attribute(".pkg.Mode", "#[allow(dead_code, unused_variables)]")
            .field_attribute("Foo.value", "#[doc = \"field, 雪\"]")
            .client_attribute(".pkg.Service", "#[allow(dead_code, unused_variables)]")
            .server_attribute(".pkg.Service", "#[doc = \"server, λ\"]")
            .client_mod_attribute("pkg", "#[doc = \"client module, λ\"]")
            .server_mod_attribute("pkg", "#[doc = \"server module, λ\"]")
            .trait_attribute("Service", "#[doc = \"trait, λ\"]");

        let parameter = config.to_parameter_string();
        assert!(parameter.contains("type_attribute_hex="));
        assert!(parameter.contains("type_attribute=.pkg.Foo="));
        let parsed = parse_plugin_parameter(&parameter).expect("builder attributes round trip");
        assert_eq!(parsed.type_attributes, config.type_attributes);
        assert_eq!(parsed.message_attributes, config.message_attributes);
        assert_eq!(parsed.enum_attributes, config.enum_attributes);
        assert_eq!(parsed.field_attributes, config.field_attributes);
        assert_eq!(parsed.client_attributes, config.client_attributes);
        assert_eq!(parsed.server_attributes, config.server_attributes);
        assert_eq!(parsed.client_mod_attributes, config.client_mod_attributes);
        assert_eq!(parsed.server_mod_attributes, config.server_mod_attributes);
        assert_eq!(parsed.trait_attributes, config.trait_attributes);

        let path = parameter_hex(".pkg.Service");
        let attr = parameter_hex("#[doc = \"plugin, λ\"]");
        let plugin = format!(
            "client_mod_attribute_hex={path}={attr},server_mod_attribute_hex={path}={attr}"
        );
        let parsed = parse_plugin_parameter(&plugin).expect("encoded module attributes");
        let expected = vec![(
            ".pkg.Service".to_string(),
            "#[doc = \"plugin, λ\"]".to_string(),
        )];
        assert_eq!(parsed.client_mod_attributes, expected);
        assert_eq!(parsed.server_mod_attributes, expected);

        for parameter in [
            "type_attribute_hex=2=23",      // odd-length path
            "message_attribute_hex=gg=23",  // non-hex path
            "enum_attribute_hex=ff=23",     // invalid UTF-8 path
            "field_attribute_hex=2e=ff",    // invalid UTF-8 attribute
            "client_attribute_hex=2e",      // missing separator
            "server_attribute_hex=2e=",     // empty attribute
            "client_mod_attribute_hex==23", // empty path
        ] {
            assert!(
                matches!(
                    parse_plugin_parameter(parameter),
                    Err(CodegenError::InvalidParameter { .. })
                ),
                "invalid encoded option must fail: {parameter}"
            );
        }
    }
}

fn normalize_attr(attr: &str) -> String {
    let trimmed = attr.trim();
    if trimmed.starts_with("#[") || trimmed.starts_with("#!") {
        trimmed.to_string()
    } else {
        format!("#[{trimmed}]")
    }
}

pub(crate) fn emit_attr_lines(
    src: &mut String,
    rules: &[(String, String)],
    fq_path: &str,
    indent: &str,
) {
    for (path, attr) in rules {
        if attr_path_matches(path, fq_path) {
            let _ = writeln!(src, "{indent}{}", normalize_attr(attr));
        }
    }
}

pub(crate) fn emit_type_attributes(src: &mut String, fq_path: &str, indent: &str) {
    TYPE_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
}

pub(crate) fn emit_message_attributes(src: &mut String, fq_path: &str, indent: &str) {
    MESSAGE_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
}

pub(crate) fn emit_enum_attributes(src: &mut String, fq_path: &str, indent: &str) {
    ENUM_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
}

pub(crate) fn has_field_attributes() -> bool {
    FIELD_ATTRIBUTES.with(|rules| !rules.borrow().is_empty())
}

pub(crate) fn emit_field_attributes(src: &mut String, message: &str, field: &str, indent: &str) {
    FIELD_ATTRIBUTES.with(|rules| {
        let path = format!("{message}.{field}");
        emit_attr_lines(src, &rules.borrow(), &path, indent);
    });
}

/// Attributes for a generated client struct. Without service modules, the
/// module attributes land here too.
pub(crate) fn emit_client_attributes(src: &mut String, fq_path: &str, indent: &str) {
    if !tonic_prost_layout() {
        CLIENT_MOD_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
    }
    CLIENT_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
}

/// Attributes for a generated server struct, like [`emit_client_attributes`].
pub(crate) fn emit_server_attributes(src: &mut String, fq_path: &str, indent: &str) {
    if !tonic_prost_layout() {
        SERVER_MOD_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
    }
    SERVER_ATTRIBUTES.with(|rules| emit_attr_lines(src, &rules.borrow(), fq_path, indent));
}

/// Attributes for a `foo_client` module, matched against the package as in
/// tonic-build. A full service path works as well.
pub(crate) fn emit_client_mod_attributes(src: &mut String, package: &str, service: &str) {
    CLIENT_MOD_ATTRIBUTES.with(|rules| emit_either_attrs(src, &rules.borrow(), package, service));
}

/// Attributes for a `foo_server` module, like [`emit_client_mod_attributes`].
pub(crate) fn emit_server_mod_attributes(src: &mut String, package: &str, service: &str) {
    SERVER_MOD_ATTRIBUTES.with(|rules| emit_either_attrs(src, &rules.borrow(), package, service));
}

/// Attributes for a service trait. Its bare name and its full path both match.
pub(crate) fn emit_trait_attributes(src: &mut String, name: &str, service: &str) {
    TRAIT_ATTRIBUTES.with(|rules| emit_either_attrs(src, &rules.borrow(), name, service));
}

fn emit_either_attrs(src: &mut String, rules: &[(String, String)], first: &str, second: &str) {
    for (path, attr) in rules {
        if attr_path_matches(path, first) || attr_path_matches(path, second) {
            let _ = writeln!(src, "{}", normalize_attr(attr));
        }
    }
}

/// Options for [`compile_protos`] and [`Config::compile_descriptor_set`].
///
/// # Configuration precedence
///
/// Every option resolves in the same order, so equivalent [`Config`] and
/// `--pbrs_opt` plugin-parameter inputs select identical options:
///
/// 1. Explicit selection: a [`Config`] builder call or a `--pbrs_opt`
///    `key=value` entry. This always wins and is never silently overridden
///    by ambient environment.
/// 2. `PURE_PROTOBUF_*` environment variable, kept as a legacy-compatibility
///    fallback for existing build scripts (`PURE_PROTOBUF_STUBS`,
///    `PURE_PROTOBUF_EMIT_DEPS`, `PURE_PROTOBUF_NO_WKT`,
///    `PURE_PROTOBUF_SHARED_POOL`, `PURE_PROTOBUF_NO_REFLECT`,
///    `PURE_PROTOBUF_EMIT_JSON`, `PURE_PROTOBUF_EMIT_TEXT`,
///    `PURE_PROTOBUF_RUNTIME_CRATE`, `PURE_PROTOBUF_GRPC_CRATE`,
///    `PURE_PROTOBUF_TONIC_CRATE`, `PURE_PROTOBUF_INCLUDE_SOURCE_INFO`).
///    New code should prefer explicit options.
/// 3. Built-in default (kernel stubs; all other switches off).
///
/// Unknown plugin parameter keys and invalid values are rejected with
/// [`CodegenError::UnknownParameter`] / [`CodegenError::InvalidParameter`]
/// instead of being ignored, and each generation call resolves its own
/// configuration, so sequential or parallel mixed-config calls cannot leak
/// settings into each other.
///
/// Note: `protoc` always attaches source-code info to the descriptors it
/// sends to plugins, while [`Config::compile_protos`] requests it only with
/// [`Config::include_source_info`]; the embedded `FILE_DESCRIPTOR_SET`
/// reflection bytes can therefore differ between entry points even for
/// identical options. All message, enum, and stub output is otherwise
/// byte-identical for equivalent inputs.
#[derive(Clone, Debug, Default)]
pub struct Config {
    typed_extensions: Vec<String>,
    protoc_path: Option<PathBuf>,
    out_dir: Option<PathBuf>,
    stubs: Option<StubStyle>,
    emit_deps: Option<bool>,
    owned_message_fields: Option<bool>,
    safe_message_defaults: Option<bool>,
    alloc_only: Option<bool>,
    boxed_fields: Vec<String>,
    btree_fields: Vec<String>,
    bytes_fields: Vec<String>,
    enable_type_names: Option<bool>,
    retain_enum_prefix: Option<bool>,
    type_name_domains: Vec<(String, String)>,
    no_wkt: Option<bool>,
    shared_pool: Option<bool>,
    shared_descriptor_set: Option<bool>,
    no_reflect: Option<bool>,
    emit_json: Option<bool>,
    emit_text: Option<bool>,
    build_client: Option<bool>,
    build_server: Option<bool>,
    generate_default_stubs: Option<bool>,
    use_arc_self: Option<bool>,
    tonic_prost_layout: Option<bool>,
    build_transport: Option<bool>,
    disable_comments: Option<bool>,
    comment_selectors: Vec<String>,
    skip_debug: Option<bool>,
    debug_selectors: Vec<String>,
    include_file: Option<String>,
    file_descriptor_set_path: Option<PathBuf>,
    emit_rerun_if_changed: Option<bool>,
    protoc_args: Vec<String>,
    pub(crate) extern_paths: Vec<(String, String)>,
    pub(crate) runtime_crate: Option<String>,
    pub(crate) grpc_crate: Option<String>,
    pub(crate) tonic_crate: Option<String>,
    pub(crate) codec_path: Option<String>,
    pub(crate) type_attributes: Vec<(String, String)>,
    pub(crate) message_attributes: Vec<(String, String)>,
    pub(crate) enum_attributes: Vec<(String, String)>,
    pub(crate) field_attributes: Vec<(String, String)>,
    pub(crate) client_attributes: Vec<(String, String)>,
    pub(crate) server_attributes: Vec<(String, String)>,
    pub(crate) client_mod_attributes: Vec<(String, String)>,
    pub(crate) server_mod_attributes: Vec<(String, String)>,
    pub(crate) trait_attributes: Vec<(String, String)>,
    include_source_info: Option<bool>,
}

impl Config {
    pub fn new() -> Self {
        Self::default()
    }

    /// Does nothing. Every extension now has an identifier, see the
    /// [codegen guide](https://github.com/mingley/pure-protobuf/blob/main/docs/guides/codegen.md#read-and-write-typed-extensions).
    #[deprecated(since = "0.3.0", note = "every extension has an `ExtensionId`")]
    pub fn typed_extension(&mut self, name: impl Into<String>) -> &mut Self {
        self.typed_extensions.push(name.into());
        self
    }

    /// Explicitly configure the path to the `protoc` compiler executable.
    ///
    /// If unset, defaults to the `PROTOC` environment variable, or searches `PATH` for `protoc`.
    pub fn protoc_path(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.protoc_path = Some(path.into());
        self
    }

    /// Returns the explicit `protoc` path configured, if any.
    #[must_use]
    pub fn get_protoc_path(&self) -> Option<&Path> {
        self.protoc_path.as_deref()
    }

    /// Resolve the `protoc` executable to use: either the explicit configured path,
    /// or the path from the `PROTOC` environment variable, or `"protoc"` (searching `PATH`).
    #[must_use]
    pub fn resolve_protoc_path(&self) -> PathBuf {
        self.protoc_path
            .clone()
            .or_else(|| {
                std::env::var_os("PROTOC")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| PathBuf::from("protoc"))
    }

    /// Returns the resolved `protoc` executable path.
    #[must_use]
    pub fn selected_protoc_path(&self) -> PathBuf {
        self.resolve_protoc_path()
    }

    /// Query the configured or discovered `protoc` compiler version string (e.g. `libprotoc 29.3`).
    pub fn protoc_version(&self) -> Result<String, CodegenError> {
        let protoc_bin = self.resolve_protoc_path();
        let output = match Command::new(&protoc_bin).arg("--version").output() {
            Ok(o) => o,
            Err(e) => {
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: e,
                });
            }
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if output.status.code() == Some(127)
                && (stderr.is_empty() || stderr.contains("not found"))
            {
                let msg = if stderr.is_empty() {
                    "protoc command failed with exit code 127 (not found or executable failed)"
                        .to_string()
                } else {
                    stderr
                };
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: std::io::Error::new(std::io::ErrorKind::NotFound, msg),
                });
            }
            if output.status.code() == Some(126) {
                let msg = if stderr.is_empty() {
                    "protoc command failed with exit code 126 (permission denied or not executable)"
                        .to_string()
                } else {
                    stderr
                };
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg),
                });
            }
            return Err(CodegenError::ProtocExecution {
                status: output.status,
                stderr,
                protos: Vec::new(),
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(stdout)
    }

    pub fn out_dir(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.out_dir = Some(path.into());
        self
    }

    /// Choose which gRPC stub flavour to emit. Default [`Stubs::Kernel`].
    pub fn stubs(&mut self, stubs: Stubs) -> &mut Self {
        self.stubs = Some(stubs.into());
        self
    }

    /// Emit tonic `FooClient`/`FooServer` stubs.
    ///
    /// Needed because the default is [`Stubs::Kernel`]. `false` means
    /// messages only. Mutually exclusive with [`Self::emit_kernel_stubs`];
    /// the last call wins.
    pub fn emit_tonic_stubs(&mut self, enable: bool) -> &mut Self {
        self.stubs = Some(if enable {
            StubStyle::Tonic
        } else {
            StubStyle::None
        });
        self
    }

    /// Lay the output out like `tonic-prost-build`, so that code written for
    /// it keeps its module paths. Selects Tonic stubs unless another flavour
    /// is set explicitly.
    ///
    /// - Each protobuf package gets one file, `<package>.rs`, for
    ///   `tonic::include_proto!("<package>")`. Packages refer to each other by
    ///   relative path, so they can sit in any parent module.
    /// - Services live in `greeter_client::GreeterClient` and
    ///   `greeter_server::{Greeter, GreeterServer, SERVICE_NAME}`. The trait
    ///   uses `#[tonic::async_trait]`.
    /// - A unary or client-streaming `google.protobuf.Empty` is `()`. Other
    ///   well-known types come from `pbrs::wkt`.
    /// - Imported files are generated too, except `google/protobuf`.
    ///
    /// Without this option, a service's trait, client and server sit next to
    /// its messages. The two traits take different `impl` blocks: this one
    /// needs `#[tonic::async_trait]`, the other a plain `async fn`.
    ///
    /// ```no_run
    /// // build.rs
    /// pbrs::codegen::Config::new()
    ///     .tonic_prost_layout(true)
    ///     .compile_protos(&["proto/helloworld.proto"], &["proto"])
    ///     .expect("codegen");
    /// ```
    pub fn tonic_prost_layout(&mut self, enable: bool) -> &mut Self {
        self.tonic_prost_layout = Some(enable);
        self
    }

    /// Emit `connect` on Tonic clients. It needs Tonic's `transport` feature.
    ///
    /// On by default, except when [`Self::codec_path`] replaces the
    /// `protobuf-tonic` codec outside [`Self::tonic_prost_layout`].
    pub fn build_transport(&mut self, enable: bool) -> &mut Self {
        self.build_transport = Some(enable);
        self
    }

    /// Emit tonic-shaped service stubs over the native `pbrs-grpc` transport.
    pub fn tonic_compat(&mut self, enable: bool) -> &mut Self {
        self.stubs = Some(if enable {
            StubStyle::TonicCompat
        } else {
            StubStyle::Kernel
        });
        self
    }

    /// Emit native `pbrs-grpc` `FooClient`/`FooServer` stubs.
    ///
    /// This is the default for [`Config::new`] / [`compile_protos`]. Pass
    /// `true` to be explicit; `false` is messages only. The generating crate
    /// must depend on `pbrs-grpc`. `FooClient` gets the same dialers as
    /// `Channel` (`connect`, `connect_tls`, `connect_unix`, `from_io`, and
    /// the lazy/`_with` variants) and the same overlays, including
    /// `https_scheme` for already-encrypted `from_io` streams and `origin`
    /// for `:authority`. Read those
    /// overlays with `scheme` / `authority` / `grpc_user_agent` /
    /// `rpc_timeout` / `waits_for_ready` / `compresses_outbound` /
    /// `gzip_level` / `accepts_compressed` / `concurrent_rpc_limit` / `stream_buffer_size` / `send_buffer_size` / `limits` / `config`.
    /// Methods you omit on the generated `Foo` trait answer `UNIMPLEMENTED`.
    /// Mutually exclusive with [`Self::emit_tonic_stubs`]; the last call wins.
    ///
    /// ```no_run
    /// // build.rs
    /// pbrs::codegen::compile_protos(&["proto/hello.proto"], &["proto"])
    ///     .expect("codegen");
    /// ```
    pub fn emit_kernel_stubs(&mut self, enable: bool) -> &mut Self {
        self.stubs = Some(if enable {
            StubStyle::Kernel
        } else {
            StubStyle::None
        });
        self
    }

    /// Emit imported non-WKT messages into the same generated file.
    ///
    /// Needed for `grpc.testing.test.proto`, which imports
    /// `messages.proto` / `empty.proto`. `PURE_PROTOBUF_EMIT_DEPS=1`
    /// remains the plugin/env equivalent.
    pub fn emit_deps(&mut self, enable: bool) -> &mut Self {
        self.emit_deps = Some(enable);
        self
    }

    /// Emit [`crate::Name`] implementations with message names and type URLs.
    ///
    /// This is opt-in. The existing [`crate::MessageName`] and generated
    /// `FULL_NAME` constants remain available regardless of this setting.
    /// `pbrs::wkt::Any::from_msg` uses the configured URL when packing a message.
    /// The separate `pbrs_grpc::pb::Any::pack_with` accepts this URL explicitly;
    /// its ordinary `pack` method keeps its Google domain default.
    /// The plugin equivalent is `enable_type_names=true`.
    pub fn enable_type_names(&mut self) -> &mut Self {
        self.enable_type_names = Some(true);
        self
    }

    /// Keep the enum's name prefix in generated associated value constants.
    ///
    /// By default `STATE_READY` is exposed as `State::Ready`. Enabling
    /// this option exposes `State::StateReady` instead. The open-enum integer
    /// representation, protobuf spelling, numeric values and aliases are unchanged.
    /// The plugin equivalent is `retain_enum_prefix=true`.
    pub fn retain_enum_prefix(&mut self) -> &mut Self {
        self.retain_enum_prefix = Some(true);
        self
    }

    /// Set the domain used by [`crate::Name::type_url`] for matching messages.
    ///
    /// Call [`Self::enable_type_names`] to emit the trait. Matching follows
    /// Prost's order: exact fully-qualified name, suffixes, package/parent
    /// prefixes, then `.` for every message. The first rule for the selected
    /// matcher wins. An unmatched message uses an empty domain, producing
    /// `/package.Message`. Domains are used verbatim, including trailing `/`.
    /// The plugin spelling is `type_name_domain=matcher=domain`.
    pub fn type_name_domain<I, S, D>(&mut self, paths: I, domain: D) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
        D: AsRef<str>,
    {
        for path in paths {
            self.type_name_domains
                .push((path.as_ref().to_owned(), domain.as_ref().to_owned()));
        }
        self
    }

    /// Construct singular message fields during parsing instead of on first access.
    ///
    /// Defaults to `false`. Enable this profile when applications read or mutate
    /// most nested fields. The default profile defers nested construction and
    /// can use less work and memory when those fields stay unread. Both profiles
    /// preserve protobuf semantics, validation and recursion limits.
    ///
    /// This changes the generated storage layout, not the message accessors.
    /// Imported or extern-mapped child types keep their own generated layout;
    /// use this profile for those schemas too to construct complete trees in
    /// one pass. Untouched nested messages are serialized from their owned
    /// fields rather than reusing their original wire representation.
    /// A compact size cache leaves sizes at least `u32::MAX` uncached; message
    /// sizes are still computed and returned as `u64` without truncation.
    /// The protoc plugin equivalent is `owned_message_fields=true`.
    pub fn owned_message_fields(&mut self, enable: bool) -> &mut Self {
        self.owned_message_fields = Some(enable);
        self
    }

    /// Initialize generated message fields through their `Default` implementations.
    ///
    /// Defaults to `false`. Enabling this profile removes the generated
    /// zero-initialization blocks and their `unsafe_code` allowance, so the
    /// bindings can be included in a crate with `#![forbid(unsafe_code)]`.
    /// Runtime dependencies retain their own implementations and lint policy.
    ///
    /// The message layout, accessors and wire format stay unchanged. Ordinary
    /// generation keeps its existing initialization strategy; this profile can
    /// change construction and consumer-build costs. Imported types retain the
    /// profile with which they were generated.
    ///
    /// The protoc plugin equivalent is `safe_message_defaults=true`.
    pub fn safe_message_defaults(&mut self, enable: bool) -> &mut Self {
        self.safe_message_defaults = Some(enable);
        self
    }

    /// Store matched singular message fields as eagerly parsed `Box` values.
    ///
    /// The default layout stores these fields lazily behind an indirection.
    /// Selecting a field replaces that lazy metadata with `Option<Box<T>>`;
    /// the generated accessors remain unchanged. This can help when the
    /// application always reads that child, without selecting the owned
    /// profile for every singular message field.
    /// Selected children serialize from their fields instead of forwarding
    /// their original child wire. Unread selected fields also do more work
    /// during parsing, so this is a workload choice rather than a speed guarantee.
    ///
    /// Matching follows Prost: `.` selects all fields, a leading dot matches
    /// a qualified prefix, and a relative path matches a suffix. Real oneof
    /// paths include the oneof name, for example `Parent.choice.child`.
    /// Repeated fields and maps are unchanged. Groups and fields generated
    /// with [`Self::owned_message_fields`] are already eagerly boxed.
    /// Child types retain the layout with which they were generated.
    ///
    /// The protoc plugin equivalent is `boxed=Parent.child`. Repeated calls
    /// add selectors; the option does not expose Prost-style public fields.
    pub fn boxed<P: AsRef<str>>(&mut self, path: P) -> &mut Self {
        self.boxed_fields.push(path.as_ref().to_string());
        self
    }

    /// Use eager, shared-buffer storage for matching protobuf `bytes` fields.
    ///
    /// Paths match protobuf names: `.` selects all fields, a leading-dot path
    /// selects a package/message/field prefix, and a relative path selects a
    /// suffix on whole name components. Oneof members use the containing
    /// message's field path, without the oneof name. Map byte values match
    /// `Parent.value`, following prost-build 0.14's synthetic value path.
    /// Each call replaces the previous selection; an empty iterator clears it.
    ///
    /// Borrowed getters stay `&[u8]`. Selected fields gain a `_shared` getter
    /// returning a cheap [`crate::ProtoBytes`] clone (with a numeric suffix if
    /// that name is occupied), and presence fields also gain `_shared_opt`.
    /// Repeated/map shared getters take an index/key and return `Option<ProtoBytes>`.
    /// [`crate::ProtoBytes::as_shared`] exposes the retained `bytes::Bytes`.
    /// Selected repeated/map values use [`crate::ProtoBytes`] in their views.
    /// Shared input retains payload windows, including small fields; this can
    /// retain the entire input frame. Borrowed input copies the payload.
    /// Affected direct-value structs receive valid field initialization.
    /// Newly generated parents pass shared input through selected child trees;
    /// older or differently configured eager parents may still copy child
    /// payloads. This does not change the child's selected storage or values.
    ///
    /// Plugin parameters are `bytes=Parent.data` and `bytes_hex=<utf8-hex>`.
    pub fn bytes<I, S>(&mut self, paths: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.bytes_fields = paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect();
        self
    }

    /// Use unique ordered storage for matching protobuf map fields.
    ///
    /// `.` selects every map, qualified paths select package/message/field
    /// prefixes, and relative paths select suffixes on whole name components.
    /// Match the map field itself, such as `Parent.lookup`, rather than a
    /// synthetic entry or value field. Each call replaces the previous paths;
    /// an empty iterator clears the selection, matching prost-build 0.14.
    ///
    /// Selected fields use [`crate::TreeMap`] and ordered view/mutator types.
    /// Duplicate keys replace the previous value; removing a key erases it.
    /// Newly generated singular ancestor paths become eager so their writes
    /// reach the selected maps. Older or differently configured lazy parents
    /// retain their original wire until mutation and can still emit unsorted
    /// or duplicate entries. Existing [`crate::rt::LazyMsg::wire_bytes`] behavior
    /// and ordinary [`crate::Map`] storage are unchanged.
    ///
    /// Plugin parameters are `btree_map=Parent.lookup` and `btree_map_hex=<utf8-hex>`.
    pub fn btree_map<I, S>(&mut self, paths: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.btree_fields = paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect();
        self
    }

    /// Disable emission of Well-Known Types (WKTs).
    pub fn no_wkt(&mut self, enable: bool) -> &mut Self {
        self.no_wkt = Some(enable);
        self
    }

    /// Use the bundled conformance pool instead of embedding the FileDescriptorSet.
    pub fn shared_pool(&mut self, enable: bool) -> &mut Self {
        self.shared_pool = Some(enable);
        self
    }

    /// Share embedded descriptor bytes and one lazy pool across generated files.
    ///
    /// This is an explicit opt-in for reflective multi-file generation. Include
    /// the generated root registry at crate root, or supply its reserved
    /// `__pbrs_shared_descriptors` module there when using flat includes.
    /// Single-file and reflection-free generation remain unchanged. Active
    /// sharing cannot be combined with [`Self::shared_pool`].
    pub fn shared_descriptor_set(&mut self, enable: bool) -> &mut Self {
        self.shared_descriptor_set = Some(enable);
        self
    }

    /// Skip embedding FileDescriptorSet and JSON/text methods for lightweight accessors.
    pub fn no_reflect(&mut self, enable: bool) -> &mut Self {
        self.no_reflect = Some(enable);
        if enable {
            self.emit_json.get_or_insert(false);
            self.emit_text.get_or_insert(false);
        }
        self
    }

    /// Emit reflection descriptor bytes and descriptor-backed helpers.
    ///
    /// This is the positive form of [`Self::no_reflect`]. Disabling
    /// reflection does not remove binary parse/serialize APIs. JSON/text
    /// methods default off with reflection disabled, but can be controlled
    /// independently with [`Self::emit_json`] and [`Self::emit_text`].
    pub fn emit_reflection(&mut self, enable: bool) -> &mut Self {
        self.no_reflect = Some(!enable);
        self
    }

    /// Emit generated JSON helpers. Default `true` unless reflection is disabled.
    pub fn emit_json(&mut self, enable: bool) -> &mut Self {
        self.emit_json = Some(enable);
        self
    }

    /// Emit generated text-format helpers. Default `true` unless reflection is disabled.
    pub fn emit_text(&mut self, enable: bool) -> &mut Self {
        self.emit_text = Some(enable);
        self
    }

    /// Emit generated client stubs. Default `true` when service stubs are enabled.
    pub fn build_client(&mut self, enable: bool) -> &mut Self {
        self.build_client = Some(enable);
        self
    }

    /// Emit generated server traits and server wrappers. Default `true` when service stubs are enabled.
    pub fn build_server(&mut self, enable: bool) -> &mut Self {
        self.build_server = Some(enable);
        self
    }

    /// Generate default service methods returning `UNIMPLEMENTED`.
    ///
    /// This applies to native `pbrs-grpc` stubs, where it is enabled by
    /// default, and to [`Self::tonic_prost_layout`], where it is off by default
    /// and replaces `FooStream` associated types with `tonic`'s `BoxStream`.
    pub fn generate_default_stubs(&mut self, enable: bool) -> &mut Self {
        self.generate_default_stubs = Some(enable);
        self
    }

    /// Use `Arc<Self>` receivers in generated service traits where supported.
    ///
    /// [`Self::tonic_prost_layout`] traits support it. The other modes accept
    /// it for API parity and keep `&self`.
    pub fn use_arc_self(&mut self, enable: bool) -> &mut Self {
        self.use_arc_self = Some(enable);
        self
    }

    /// Disable source-comment emission from generated Rust.
    ///
    /// Synthetic documentation that explains generated APIs may still be
    /// emitted; this mirrors `prost-build`'s source-comment suppression.
    pub fn disable_comments(&mut self, enable: bool) -> &mut Self {
        self.disable_comments = Some(enable);
        self
    }

    /// Suppress source comments on matching protobuf packages, types or members.
    ///
    /// Replaces the previous selector list. `.` selects everything; qualified
    /// paths select prefixes and relative paths select suffixes, on whole name
    /// components. An empty list resets this selection. The existing
    /// [`Self::disable_comments`] global switch still overrides all selectors.
    /// Synthetic API documentation and explicit user attributes are unchanged.
    /// The plugin uses repeated `disable_comments_for=path` parameters.
    pub fn disable_comments_for<I, S>(&mut self, paths: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.comment_selectors = paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect();
        self
    }

    /// Suppress the automatic `Debug` derive for all generated message storage.
    ///
    /// Native messages still implement `Message: Debug`. Supply a custom
    /// `Debug` implementation for each affected public message type.
    pub fn skip_debug(&mut self, enable: bool) -> &mut Self {
        self.skip_debug = Some(enable);
        self
    }

    /// Suppress the generated `Debug` implementation for matching messages and enums.
    ///
    /// Replaces the previous paths. A leading dot selects a qualified prefix,
    /// relative paths select suffixes, and `.` selects every type. An empty
    /// list resets the selectors. Matching uses protobuf names.
    ///
    /// Supply a custom `Debug` implementation for each selected message, as
    /// required by `Message: Debug`. Selected enums also need `Debug` when
    /// another type's generated derive requires it. Native oneofs are stored
    /// as message fields and have no separate type to select.
    ///
    /// The plugin accepts repeated `skip_debug_for=path` parameters.
    /// The existing global [`Self::skip_debug`] switch also applies to messages.
    pub fn skip_debug_for<I, S>(&mut self, paths: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.debug_selectors = paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect();
        self
    }

    /// Select whether Well-Known Types are generated.
    ///
    /// This is the prost-build shaped inverse of [`Self::no_wkt`].
    pub fn compile_well_known_types(&mut self, enable: bool) -> &mut Self {
        self.no_wkt = Some(!enable);
        self
    }

    /// Write the root module include file under this relative file name.
    ///
    /// Default is `mod.rs`.
    pub fn include_file(&mut self, path: impl Into<String>) -> &mut Self {
        self.include_file = Some(path.into());
        self
    }

    /// Also write the compiled `FileDescriptorSet` bytes to `path`.
    pub fn file_descriptor_set_path(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.file_descriptor_set_path = Some(path.into());
        self
    }

    /// Control Cargo `rerun-if-changed` and `rerun-if-env-changed` emission.
    ///
    /// Defaults to `true`.
    pub fn emit_rerun_if_changed(&mut self, enable: bool) -> &mut Self {
        self.emit_rerun_if_changed = Some(enable);
        self
    }

    /// Add an extra argument passed to `protoc` before input files.
    pub fn protoc_arg(&mut self, arg: impl Into<String>) -> &mut Self {
        self.protoc_args.push(arg.into());
        self
    }

    /// Map a protobuf package or message path to an external Rust type or module path.
    pub fn extern_path(
        &mut self,
        proto_path: impl Into<String>,
        rust_path: impl Into<String>,
    ) -> &mut Self {
        self.extern_paths
            .push((proto_path.into(), rust_path.into()));
        self
    }

    /// Generate messages for the explicit alloc-only runtime profile.
    ///
    /// This emits core/alloc paths and runtime-owned default cells. It defaults
    /// to no reflection, JSON/text helpers or service stubs, overriding ambient
    /// defaults for those options. Explicit incompatible options are rejected.
    /// Generation still runs on a standard-library host; use this output with
    /// a target dependency selecting `default-features = false, features = ["alloc-only"]`.
    /// The plugin equivalent is `alloc_only=true`. Calling with `false` restores
    /// ordinary output; it does not change the other explicit options.
    pub fn alloc_only(&mut self, enable: bool) -> &mut Self {
        self.alloc_only = Some(enable);
        self
    }

    /// Override the runtime crate path (default: "pbrs").
    pub fn runtime_crate(&mut self, crate_name: impl Into<String>) -> &mut Self {
        self.runtime_crate = Some(crate_name.into());
        self
    }

    /// Override the native pbrs-grpc crate path (default: "::pbrs_grpc").
    pub fn grpc_crate(&mut self, rust_path: impl Into<String>) -> &mut Self {
        self.grpc_crate = Some(rust_path.into());
        self
    }

    /// Override the protobuf-tonic crate path (default: "protobuf_tonic").
    pub fn tonic_crate(&mut self, rust_path: impl Into<String>) -> &mut Self {
        self.tonic_crate = Some(rust_path.into());
        self
    }

    /// Override the Tonic stub codec type path. Default `protobuf_tonic::ProtobufCodec`.
    pub fn codec_path(&mut self, rust_path: impl Into<String>) -> &mut Self {
        self.codec_path = Some(rust_path.into());
        self
    }

    /// Add a Rust attribute to all generated messages or enums matching `path`.
    ///
    /// A leading `.` matches a fully qualified protobuf name prefix, a relative
    /// path matches a suffix, and `.` matches every name. Matching is on whole
    /// name components. Repeated calls add attributes in their call order.
    pub fn type_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.type_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated messages matching `path`.
    /// See [`Self::type_attribute`] for selector matching.
    pub fn message_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.message_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated enums matching `path`.
    /// See [`Self::type_attribute`] for selector matching.
    pub fn enum_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.enum_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated storage fields matching `path`.
    /// See [`Self::type_attribute`] for selector matching. pbrs fields are
    /// private storage, including fields placed in a separate cold struct.
    pub fn field_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.field_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated clients matching service `path`.
    pub fn client_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.client_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated `foo_client` modules.
    ///
    /// `path` matches the package or the service. Without
    /// [`Self::tonic_prost_layout`] there is no module, and the attribute goes
    /// on the client struct of a matching service.
    pub fn client_mod_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.client_mod_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated servers matching service `path`.
    pub fn server_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.server_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated `foo_server` modules, like
    /// [`Self::client_mod_attribute`].
    pub fn server_mod_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.server_mod_attributes.push((path.into(), attr.into()));
        self
    }

    /// Add a Rust attribute to generated Tonic service traits.
    ///
    /// `path` matches the service name, with or without its package.
    pub fn trait_attribute(
        &mut self,
        path: impl Into<String>,
        attr: impl Into<String>,
    ) -> &mut Self {
        self.trait_attributes.push((path.into(), attr.into()));
        self
    }

    /// Include source code info (locations and comments) in generated descriptors and code.
    pub fn include_source_info(&mut self, enable: bool) -> &mut Self {
        self.include_source_info = Some(enable);
        self
    }

    /// Alias for [`Self::include_source_info`].
    pub fn preserve_comments(&mut self, enable: bool) -> &mut Self {
        self.include_source_info(enable)
    }

    fn to_parameter_string(&self) -> String {
        let mut opts = Vec::new();
        for name in &self.typed_extensions {
            opts.push(format!("typed_extension={name}"));
        }
        if let Some(stubs) = self.stubs {
            match stubs {
                StubStyle::Kernel => opts.push("stubs=kernel".to_string()),
                StubStyle::Tonic => opts.push("stubs=tonic".to_string()),
                StubStyle::TonicCompat => opts.push("stubs=compat".to_string()),
                StubStyle::None => opts.push("stubs=none".to_string()),
            }
        }
        if let Some(emit_deps) = self.emit_deps {
            opts.push(format!("emit_deps={emit_deps}"));
        }
        if let Some(enable_type_names) = self.enable_type_names {
            opts.push(format!("enable_type_names={enable_type_names}"));
        }
        if let Some(retain_enum_prefix) = self.retain_enum_prefix {
            opts.push(format!("retain_enum_prefix={retain_enum_prefix}"));
        }
        for (matcher, domain) in &self.type_name_domains {
            // The plugin parameter list uses commas and trims whitespace.
            // An encoded form preserves arbitrary Config strings losslessly.
            if matcher.contains([',', '='])
                || matcher.trim() != matcher
                || domain.contains(',')
                || domain.trim() != domain
            {
                opts.push(format!(
                    "type_name_domain_hex={}={}",
                    parameter_hex(matcher),
                    parameter_hex(domain)
                ));
            } else {
                opts.push(format!("type_name_domain={matcher}={domain}"));
            }
        }
        if let Some(alloc_only) = self.alloc_only {
            opts.push(format!("alloc_only={alloc_only}"));
        }
        if let Some(owned_message_fields) = self.owned_message_fields {
            opts.push(format!("owned_message_fields={owned_message_fields}"));
        }
        if let Some(safe_message_defaults) = self.safe_message_defaults {
            opts.push(format!("safe_message_defaults={safe_message_defaults}"));
        }
        for selector in &self.boxed_fields {
            if selector.contains(',') || selector.trim() != selector {
                opts.push(format!("boxed_hex={}", parameter_hex(selector)));
            } else {
                opts.push(format!("boxed={selector}"));
            }
        }
        for selector in &self.bytes_fields {
            if selector.contains(',') || selector.trim() != selector {
                opts.push(format!("bytes_hex={}", parameter_hex(selector)));
            } else {
                opts.push(format!("bytes={selector}"));
            }
        }
        for selector in &self.btree_fields {
            if selector.contains(',') || selector.trim() != selector {
                opts.push(format!("btree_map_hex={}", parameter_hex(selector)));
            } else {
                opts.push(format!("btree_map={selector}"));
            }
        }
        if let Some(no_wkt) = self.no_wkt {
            opts.push(format!("no_wkt={no_wkt}"));
        }
        if let Some(shared_pool) = self.shared_pool {
            opts.push(format!("shared_pool={shared_pool}"));
        }
        if let Some(shared_descriptor_set) = self.shared_descriptor_set {
            opts.push(format!("shared_descriptor_set={shared_descriptor_set}"));
        }
        if let Some(no_reflect) = self.no_reflect {
            opts.push(format!("no_reflect={no_reflect}"));
        }
        if let Some(emit_json) = self.emit_json {
            opts.push(format!("emit_json={emit_json}"));
        }
        if let Some(emit_text) = self.emit_text {
            opts.push(format!("emit_text={emit_text}"));
        }
        if let Some(build_client) = self.build_client {
            opts.push(format!("build_client={build_client}"));
        }
        if let Some(build_server) = self.build_server {
            opts.push(format!("build_server={build_server}"));
        }
        if let Some(generate_default_stubs) = self.generate_default_stubs {
            opts.push(format!("generate_default_stubs={generate_default_stubs}"));
        }
        if let Some(use_arc_self) = self.use_arc_self {
            opts.push(format!("use_arc_self={use_arc_self}"));
        }
        if let Some(tonic_prost_layout) = self.tonic_prost_layout {
            opts.push(format!("tonic_prost_layout={tonic_prost_layout}"));
        }
        if let Some(build_transport) = self.build_transport {
            opts.push(format!("build_transport={build_transport}"));
        }
        for selector in &self.comment_selectors {
            if selector.contains(',') || selector.trim() != selector {
                opts.push(format!(
                    "disable_comments_for_hex={}",
                    parameter_hex(selector)
                ));
            } else {
                opts.push(format!("disable_comments_for={selector}"));
            }
        }
        if let Some(disable_comments) = self.disable_comments {
            opts.push(format!("disable_comments={disable_comments}"));
        }
        for selector in &self.debug_selectors {
            if selector.contains([',', ':', '=']) || selector.trim() != selector {
                opts.push(format!("skip_debug_for_hex={}", parameter_hex(selector)));
            } else {
                opts.push(format!("skip_debug_for={selector}"));
            }
        }
        if let Some(skip_debug) = self.skip_debug {
            opts.push(format!("skip_debug={skip_debug}"));
        }
        if let Some(include_file) = &self.include_file {
            opts.push(format!("include_file={include_file}"));
        }
        for (proto, rust) in &self.extern_paths {
            opts.push(format!("extern_path={proto}={rust}"));
        }
        if let Some(rc) = &self.runtime_crate {
            opts.push(format!("runtime_crate={rc}"));
        }
        if let Some(gc) = &self.grpc_crate {
            opts.push(format!("grpc_crate={gc}"));
        }
        if let Some(tc) = &self.tonic_crate {
            opts.push(format!("tonic_crate={tc}"));
        }
        if let Some(codec) = &self.codec_path {
            opts.push(format!("codec_path={codec}"));
        }
        for (path, attr) in &self.type_attributes {
            opts.push(attribute_parameter("type_attribute", path, attr));
        }
        for (path, attr) in &self.message_attributes {
            opts.push(attribute_parameter("message_attribute", path, attr));
        }
        for (path, attr) in &self.enum_attributes {
            opts.push(attribute_parameter("enum_attribute", path, attr));
        }
        for (path, attr) in &self.field_attributes {
            opts.push(attribute_parameter("field_attribute", path, attr));
        }
        for (path, attr) in &self.client_attributes {
            opts.push(attribute_parameter("client_attribute", path, attr));
        }
        for (path, attr) in &self.server_attributes {
            opts.push(attribute_parameter("server_attribute", path, attr));
        }
        for (path, attr) in &self.client_mod_attributes {
            opts.push(attribute_parameter("client_mod_attribute", path, attr));
        }
        for (path, attr) in &self.server_mod_attributes {
            opts.push(attribute_parameter("server_mod_attribute", path, attr));
        }
        for (path, attr) in &self.trait_attributes {
            opts.push(attribute_parameter("trait_attribute", path, attr));
        }
        if let Some(si) = self.include_source_info {
            opts.push(format!("include_source_info={si}"));
        }
        opts.join(",")
    }

    fn output_dir(&self) -> Result<PathBuf, CodegenError> {
        let out = match &self.out_dir {
            Some(p) => p.clone(),
            None => {
                let var = std::env::var("OUT_DIR").map_err(|_| CodegenError::MissingOutDir)?;
                PathBuf::from(var)
            }
        };
        std::fs::create_dir_all(&out).map_err(|source| CodegenError::UnwritableOutput {
            path: out.clone(),
            source,
        })?;
        Ok(out)
    }

    /// Write Rust output from a precompiled `FileDescriptorSet`, without invoking `protoc`.
    ///
    /// `descriptor_set` is a path to a checked-in or prebuilt descriptor set
    /// containing the requested proto files and their imports (for example,
    /// produced with `protoc --include_imports`). `files_to_generate` accepts
    /// proto names in the set or paths under `includes`, just like
    /// [`Self::compile_protos`]. The descriptor set is always tracked for Cargo
    /// rebuilds; any available source and imported proto files under `includes`
    /// are also tracked, but are not required at generation time.
    ///
    /// Configuration, output layout, and errors match [`Self::compile_protos`].
    /// Source locations and comments must already be present in the descriptor
    /// set; [`Self::include_source_info`] cannot add them after compilation.
    ///
    /// ```no_run
    /// pbrs::codegen::Config::new()
    ///     .emit_kernel_stubs(false)
    ///     .compile_descriptor_set("proto/schema.fds", &["message.proto"], &["proto"])
    ///     .expect("generate from descriptor set");
    /// ```
    pub fn compile_descriptor_set(
        &self,
        descriptor_set: impl AsRef<Path>,
        files_to_generate: &[impl AsRef<Path>],
        includes: &[impl AsRef<Path>],
    ) -> Result<(), CodegenError> {
        for name in &self.typed_extensions {
            typed_extension_name(Some(name))?;
        }
        let param = self.to_parameter_string();
        if !param.is_empty() {
            parse_plugin_parameter(&param)?;
        }
        let out = self.output_dir()?;
        let descriptor_set = descriptor_set.as_ref();
        let bytes = std::fs::read(descriptor_set).map_err(|source| CodegenError::Io {
            path: descriptor_set.to_path_buf(),
            source,
        })?;
        if let Some(path) = &self.file_descriptor_set_path {
            write_descriptor_set_bytes(path, &bytes)?;
        }
        let names: Vec<String> = files_to_generate
            .iter()
            .map(|p| resolve_proto_rel_path(p.as_ref(), includes))
            .collect();
        let files = generate_from_file_descriptor_set_with_parameter(
            &bytes,
            &names,
            if param.is_empty() { None } else { Some(&param) },
            true,
        )
        .map_err(|error| match error {
            CodegenError::MalformedDescriptor { detail, .. } => CodegenError::MalformedDescriptor {
                detail,
                path: Some(descriptor_set.to_path_buf()),
            },
            other => other,
        })?;

        if self.emit_rerun_if_changed.unwrap_or(true) {
            emit_codegen_config_rerun_if_env_changed();
            let mut seen_canonical = std::collections::BTreeSet::new();
            emit_rerun_if_changed(descriptor_set, &mut seen_canonical);
            emit_descriptor_source_rerun_if_changed(&bytes, includes, &mut seen_canonical);
        }
        for (name, src) in files {
            write_file_atomic_if_changed(&out.join(name), &src)?;
        }
        Ok(())
    }

    pub fn compile_protos(
        &self,
        protos: &[impl AsRef<Path>],
        includes: &[impl AsRef<Path>],
    ) -> Result<(), CodegenError> {
        for name in &self.typed_extensions {
            typed_extension_name(Some(name))?;
        }
        let param = self.to_parameter_string();
        if !param.is_empty() {
            parse_plugin_parameter(&param)?;
        }
        let out = self.output_dir()?;

        if self.emit_rerun_if_changed.unwrap_or(true) {
            println!("cargo:rerun-if-env-changed=PROTOC");
            emit_codegen_config_rerun_if_env_changed();
        }

        let mut seen_canonical = std::collections::BTreeSet::new();
        let mut sorted_protos: Vec<PathBuf> =
            protos.iter().map(|p| p.as_ref().to_path_buf()).collect();
        sorted_protos.sort();
        sorted_protos.dedup();

        if self.emit_rerun_if_changed.unwrap_or(true) {
            for p in &sorted_protos {
                emit_rerun_if_changed(p, &mut seen_canonical);
            }
        }

        let protoc_bin = self.resolve_protoc_path();
        let fds_path = out.join("pbrs.fds");
        let mut cmd = Command::new(&protoc_bin);
        cmd.arg("--include_imports");
        if self.include_source_info.unwrap_or(false)
            || matches!(
                std::env::var("PURE_PROTOBUF_INCLUDE_SOURCE_INFO").as_deref(),
                Ok("1") | Ok("true")
            )
        {
            cmd.arg("--include_source_info");
        }
        let mut fds_arg = std::ffi::OsString::from("--descriptor_set_out=");
        fds_arg.push(fds_path.as_os_str());
        cmd.arg(fds_arg);
        for inc in includes {
            cmd.arg("-I").arg(inc.as_ref());
        }
        for arg in &self.protoc_args {
            cmd.arg(arg);
        }
        for p in &sorted_protos {
            let rel = resolve_proto_rel_path(p, includes);
            if !rel.is_empty() && !Path::new(&rel).is_absolute() {
                cmd.arg(&rel);
            } else {
                cmd.arg(p);
            }
        }
        let output = match cmd.output() {
            Ok(o) => o,
            Err(e) => {
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: e,
                });
            }
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if output.status.code() == Some(127)
                && (stderr.is_empty() || stderr.contains("not found"))
            {
                let msg = if stderr.is_empty() {
                    "protoc command failed with exit code 127 (not found or executable failed)"
                        .to_string()
                } else {
                    stderr
                };
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: std::io::Error::new(std::io::ErrorKind::NotFound, msg),
                });
            }
            if output.status.code() == Some(126) {
                let msg = if stderr.is_empty() {
                    "protoc command failed with exit code 126 (permission denied or not executable)"
                        .to_string()
                } else {
                    stderr
                };
                return Err(CodegenError::MissingProtoc {
                    path: protoc_bin,
                    source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg),
                });
            }
            if let Some((import_name, proto_file)) = parse_missing_import(&stderr) {
                return Err(CodegenError::MissingImport {
                    import: import_name,
                    proto: missing_import_source(proto_file, protos, includes),
                    detail: stderr,
                });
            }
            return Err(CodegenError::ProtocExecution {
                status: output.status,
                stderr,
                protos: protos.iter().map(|p| p.as_ref().to_path_buf()).collect(),
            });
        }
        let bytes = std::fs::read(&fds_path).map_err(|e| CodegenError::Io {
            path: fds_path.clone(),
            source: e,
        })?;
        if let Some(path) = &self.file_descriptor_set_path {
            write_descriptor_set_bytes(path, &bytes)?;
        }

        if self.emit_rerun_if_changed.unwrap_or(true) {
            emit_descriptor_source_rerun_if_changed(&bytes, includes, &mut seen_canonical);
        }
        let names: Vec<String> = sorted_protos
            .iter()
            .map(|p| resolve_proto_rel_path(p.as_ref(), includes))
            .collect();
        let files = generate_from_file_descriptor_set_with_parameter(
            &bytes,
            &names,
            if param.is_empty() { None } else { Some(&param) },
            false,
        );
        let files = match files {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&fds_path);
                return Err(match e {
                    CodegenError::MalformedDescriptor { detail, path: None } => {
                        CodegenError::MalformedDescriptor {
                            detail,
                            path: Some(fds_path.clone()),
                        }
                    }
                    other => other,
                });
            }
        };
        for (name, src) in files {
            let target_path = out.join(name);
            write_file_atomic_if_changed(&target_path, &src)?;
        }
        let _ = std::fs::remove_file(&fds_path);
        Ok(())
    }
}

pub(crate) fn write_descriptor_set_bytes(path: &Path, bytes: &[u8]) -> Result<(), CodegenError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CodegenError::UnwritableOutput {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(path, bytes).map_err(|source| CodegenError::UnwritableOutput {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn emit_codegen_config_rerun_if_env_changed() {
    println!("cargo:rerun-if-env-changed=PURE_PROTOBUF_*");
    for var in &[
        "PURE_PROTOBUF_STUBS",
        "PURE_PROTOBUF_EMIT_DEPS",
        "PURE_PROTOBUF_NO_WKT",
        "PURE_PROTOBUF_SHARED_POOL",
        "PURE_PROTOBUF_NO_REFLECT",
        "PURE_PROTOBUF_EMIT_JSON",
        "PURE_PROTOBUF_EMIT_TEXT",
        "PURE_PROTOBUF_RUNTIME_CRATE",
        "PURE_PROTOBUF_GRPC_CRATE",
        "PURE_PROTOBUF_TONIC_CRATE",
        "PURE_PROTOBUF_INCLUDE_SOURCE_INFO",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
}

pub(crate) fn emit_rerun_if_changed(
    path: &Path,
    seen_canonical: &mut std::collections::BTreeSet<PathBuf>,
) {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if seen_canonical.insert(canon) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

pub(crate) fn emit_descriptor_source_rerun_if_changed(
    bytes: &[u8],
    includes: &[impl AsRef<Path>],
    seen_canonical: &mut std::collections::BTreeSet<PathBuf>,
) {
    for name in extract_fds_file_names(bytes) {
        let clean_name = name.trim_start_matches('/').trim_start_matches("./");
        let mut resolved = None;
        if Path::new(&name).is_absolute() && Path::new(&name).exists() {
            resolved = Some(PathBuf::from(&name));
        } else {
            for inc in includes {
                let candidate = inc.as_ref().join(clean_name);
                if candidate.exists() {
                    resolved = Some(candidate);
                    break;
                }
            }
            if resolved.is_none() {
                let direct = Path::new(clean_name);
                if direct.exists() {
                    resolved = Some(direct.to_path_buf());
                }
            }
        }
        if let Some(path) = resolved {
            emit_rerun_if_changed(&path, seen_canonical);
        }
    }
}

pub(crate) fn write_file_atomic_if_changed(
    target_path: &Path,
    content: &str,
) -> Result<bool, CodegenError> {
    if let Some(parent) = target_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CodegenError::UnwritableOutput {
            path: parent.to_path_buf(),
            source: e,
        })?;
    }

    if let Ok(existing) = std::fs::read(target_path) {
        if existing == content.as_bytes() {
            return Ok(false);
        }
    }

    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output");

    pub(crate) static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}_{count}"));

    if let Err(e) = std::fs::write(&tmp_path, content) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CodegenError::UnwritableOutput {
            path: target_path.to_path_buf(),
            source: e,
        });
    }

    if let Err(e) = std::fs::rename(&tmp_path, target_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CodegenError::UnwritableOutput {
            path: target_path.to_path_buf(),
            source: e,
        });
    }

    Ok(true)
}

#[cfg(test)]
mod owned_message_profile_tests {
    use super::*;
    use crate::wire::{encode_len_field, encode_tag, encode_varint};

    fn number(out: &mut Vec<u8>, field: u32, value: u64) {
        encode_tag(out, field, 0);
        encode_varint(out, value);
    }

    pub(super) fn request(parameter: &str) -> Vec<u8> {
        let mut request = Vec::new();
        encode_len_field(&mut request, 2, parameter.as_bytes());
        for index in 0..2 {
            let file_name = format!("profile_{index}.proto");
            let package = format!("profile.p{index}");
            encode_len_field(&mut request, 1, file_name.as_bytes());
            let mut child = Vec::new();
            encode_len_field(&mut child, 1, b"Child");
            let mut value = Vec::new();
            encode_len_field(&mut value, 1, b"value");
            number(&mut value, 3, 1);
            number(&mut value, 4, 1);
            number(&mut value, 5, 5);
            encode_len_field(&mut child, 2, &value);
            let mut parent = Vec::new();
            encode_len_field(&mut parent, 1, b"Parent");
            let mut nested = Vec::new();
            encode_len_field(&mut nested, 1, b"child");
            number(&mut nested, 3, 1);
            number(&mut nested, 4, 1);
            number(&mut nested, 5, 11);
            encode_len_field(&mut nested, 6, format!(".{package}.Child").as_bytes());
            encode_len_field(&mut parent, 2, &nested);
            let mut file = Vec::new();
            encode_len_field(&mut file, 1, file_name.as_bytes());
            encode_len_field(&mut file, 2, package.as_bytes());
            encode_len_field(&mut file, 4, &child);
            encode_len_field(&mut file, 4, &parent);
            encode_len_field(&mut file, 12, b"proto3");
            encode_len_field(&mut request, 15, &file);
        }
        request
    }

    #[test]
    fn builder_and_plugin_resolve_the_owned_layout_explicitly() {
        let mut config = Config::new();
        assert!(config.to_parameter_string().is_empty());
        assert!(!resolve_options(&ExplicitOptions::default()).owned_message_fields);
        config.owned_message_fields(true);
        assert_eq!(config.to_parameter_string(), "owned_message_fields=true");
        let explicit = parse_plugin_parameter(&config.to_parameter_string()).expect("owned option");
        assert!(resolve_options(&explicit).owned_message_fields);
        config.owned_message_fields(false);
        let explicit = parse_plugin_parameter(&config.to_parameter_string()).expect("lazy option");
        assert!(!resolve_options(&explicit).owned_message_fields);
        assert!(matches!(
            parse_plugin_parameter("owned_message_fields=perhaps"),
            Err(CodegenError::InvalidParameter { key, .. }) if key == "owned_message_fields"
        ));
    }

    #[test]
    fn encoded_attribute_reaches_generated_plugin_output() {
        let attribute = "#[doc = \"commas, quotes and λ\"]";
        let parameter = format!(
            "stubs=none,type_attribute_hex={}={}",
            parameter_hex("."),
            parameter_hex(attribute)
        );
        let files = crate::codegen::generate_from_code_generator_request(&request(&parameter))
            .expect("generate with encoded plugin attribute");
        let sources: Vec<_> = files.iter().filter(|(name, _)| name != "mod.rs").collect();
        assert_eq!(sources.len(), 2);
        assert!(sources.iter().all(|(_, source)| source.contains(attribute)));
    }

    #[test]
    fn layout_selection_does_not_leak_between_requests_or_targets() {
        let generate = |parameter: &str| {
            crate::codegen::generate_from_code_generator_request(&request(parameter))
                .expect("generate profile")
        };
        let default = generate("stubs=none");
        let owned = generate("stubs=none,owned_message_fields=true");
        let source_files = |files: &Vec<(String, String)>| {
            files
                .iter()
                .filter(|(name, _)| name != "mod.rs")
                .map(|(_, source)| source.clone())
                .collect::<Vec<_>>()
        };
        let lazy_sources = source_files(&default);
        let owned_sources = source_files(&owned);
        assert_eq!(lazy_sources.len(), 2);
        assert_eq!(owned_sources.len(), 2);
        assert!(
            lazy_sources
                .iter()
                .all(|source| source.contains("child: ::pbrs::rt::LazyMsg<Child>"))
        );
        assert!(owned_sources.iter().all(|source| {
            source.contains("child: ::core::option::Option<::std::boxed::Box<Child>>")
        }));
        assert!(
            lazy_sources
                .iter()
                .all(|source| source.contains("cached_size: ::pbrs::rt::CachedSize,"))
        );
        assert!(
            owned_sources
                .iter()
                .all(|source| source.contains("cached_size: ::pbrs::rt::CachedSize32,"))
        );
        assert_eq!(default, generate("stubs=none,owned_message_fields=false"));
        assert_eq!(default, generate("stubs=none"));
        assert!(!OWNED_MESSAGE_FIELDS.with(Cell::get));
    }

    #[test]
    fn worker_state_and_guard_reset_the_layout_profile() {
        let resolved = resolve_options(
            &parse_plugin_parameter("owned_message_fields=true").expect("owned option"),
        );
        std::thread::spawn(move || {
            assert!(!OWNED_MESSAGE_FIELDS.with(Cell::get));
            {
                let _guard = CodegenStateGuard::new();
                crate::codegen::apply_resolved_config(&resolved);
                assert!(OWNED_MESSAGE_FIELDS.with(Cell::get));
            }
            assert!(!OWNED_MESSAGE_FIELDS.with(Cell::get));
        })
        .join()
        .expect("profile worker");
        assert!(!OWNED_MESSAGE_FIELDS.with(Cell::get));
    }
}

#[cfg(test)]
mod safe_message_default_tests {
    use super::*;

    #[test]
    fn builder_and_plugin_resolve_safe_message_defaults_explicitly() {
        let mut config = Config::new();
        assert!(!resolve_options(&ExplicitOptions::default()).safe_message_defaults);
        config.safe_message_defaults(true);
        assert_eq!(config.to_parameter_string(), "safe_message_defaults=true");
        let explicit =
            parse_plugin_parameter(&config.to_parameter_string()).expect("safe defaults");
        assert!(resolve_options(&explicit).safe_message_defaults);
        config.safe_message_defaults(false);
        let explicit =
            parse_plugin_parameter(&config.to_parameter_string()).expect("ordinary defaults");
        assert!(!resolve_options(&explicit).safe_message_defaults);
        assert!(matches!(
            parse_plugin_parameter("safe_message_defaults=perhaps"),
            Err(CodegenError::InvalidParameter { key, .. }) if key == "safe_message_defaults"
        ));
    }

    #[test]
    fn default_policy_applies_to_all_targets_without_leaking_between_requests() {
        let generate = |parameter: &str| {
            crate::codegen::generate_from_code_generator_request(
                &super::owned_message_profile_tests::request(parameter),
            )
            .expect("generate default policy")
        };
        let ordinary = generate("stubs=none");
        for suffix in ["", ",owned_message_fields=true", ",skip_debug=true"] {
            let safe = generate(&format!("stubs=none,safe_message_defaults=true{suffix}"));
            let sources: Vec<_> = safe.iter().filter(|(name, _)| name != "mod.rs").collect();
            assert_eq!(sources.len(), 2);
            for (_, source) in sources {
                assert!(source.contains("derive(::core::default::Default)"));
                assert!(!source.contains("zeroed_message()"));
                assert!(!source.contains("allow(unsafe_code"));
            }
            assert!(!SAFE_MESSAGE_DEFAULTS.with(Cell::get));
        }
        assert_eq!(ordinary, generate("stubs=none,safe_message_defaults=false"));
        assert_eq!(ordinary, generate("stubs=none"));
        assert!(
            ordinary
                .iter()
                .any(|(_, source)| source.contains("zeroed_message()"))
        );
        let resolved = resolve_options(
            &parse_plugin_parameter("safe_message_defaults=true").expect("safe default option"),
        );
        std::thread::spawn(move || {
            assert!(!SAFE_MESSAGE_DEFAULTS.with(Cell::get));
            {
                let _guard = CodegenStateGuard::new();
                crate::codegen::apply_resolved_config(&resolved);
                assert!(SAFE_MESSAGE_DEFAULTS.with(Cell::get));
            }
            assert!(!SAFE_MESSAGE_DEFAULTS.with(Cell::get));
        })
        .join()
        .expect("default policy worker");
    }
}

#[cfg(test)]
mod type_name_config_tests {
    use super::*;

    #[test]
    fn builders_and_plugin_preserve_name_options_and_domain_strings() {
        let mut config = Config::new();
        config
            .enable_type_names()
            .retain_enum_prefix()
            .type_name_domain([".", ".pkg.Foo"], "types.example")
            .type_name_domain([".pkg.WithEscapes"], "  λ,\"quoted\"/\\domain  ");
        let explicit = parse_plugin_parameter(&config.to_parameter_string()).expect("name options");
        let resolved = resolve_options(&explicit);
        assert!(resolved.enable_type_names);
        assert!(resolved.retain_enum_prefix);
        assert_eq!(resolved.type_name_domains, config.type_name_domains);
        assert!(parse_plugin_parameter("type_name_domain=missing_separator").is_err());
        assert!(parse_plugin_parameter("type_name_domain_hex=00=ff").is_err());
        assert!(parse_plugin_parameter("type_name_domain_hex=.=00").is_err());
        assert!(parse_plugin_parameter("enable_type_names=maybe").is_err());
        assert!(parse_plugin_parameter("retain_enum_prefix=maybe").is_err());
    }

    #[test]
    fn domain_selection_uses_exact_then_suffix_then_prefix_then_global() {
        let _guard = CodegenStateGuard::new();
        let rules = [
            (".", "global"),
            (".pkg", "package"),
            (".pkg.Outer", "parent"),
            ("Inner", "short suffix"),
            ("Outer.Inner", "long suffix"),
            (".pkg.Outer.Inner", "exact"),
            (".pkg.Outer.Inner", "later duplicate"),
        ];
        TYPE_NAME_DOMAINS.with(|domains| {
            *domains.borrow_mut() = rules
                .iter()
                .map(|(p, d)| (p.to_string(), d.to_string()))
                .collect()
        });
        assert_eq!(type_name_domain("pkg.Outer.Inner"), "exact");
        TYPE_NAME_DOMAINS.with(|domains| {
            domains
                .borrow_mut()
                .retain(|(p, _)| p != ".pkg.Outer.Inner")
        });
        assert_eq!(type_name_domain("pkg.Outer.Inner"), "long suffix");
        TYPE_NAME_DOMAINS.with(|domains| domains.borrow_mut().retain(|(p, _)| p != "Outer.Inner"));
        assert_eq!(type_name_domain("pkg.Outer.Inner"), "short suffix");
        TYPE_NAME_DOMAINS.with(|domains| domains.borrow_mut().retain(|(p, _)| p != "Inner"));
        assert_eq!(type_name_domain("pkg.Outer.Inner"), "parent");
        assert_eq!(type_name_domain("pkg.Other"), "package");
        assert_eq!(type_name_domain("elsewhere.Other"), "global");
        TYPE_NAME_DOMAINS.with(|domains| domains.borrow_mut().clear());
        assert_eq!(type_name_domain("Bare"), "");
    }

    #[test]
    fn guard_and_workers_reset_names_and_enum_prefixes() {
        let resolved = resolve_options(
            &parse_plugin_parameter(
                "enable_type_names=true,retain_enum_prefix=true,type_name_domain=.=example.com",
            )
            .expect("name options"),
        );
        std::thread::spawn(move || {
            {
                let _guard = CodegenStateGuard::new();
                crate::codegen::apply_resolved_config(&resolved);
                assert!(ENABLE_TYPE_NAMES.with(Cell::get));
                assert_eq!(type_name_domain("pkg.Foo"), "example.com");
                let values = crate::codegen::rust_enum_values(
                    "State",
                    &[(0, "STATE_READY".into()), (0, "STATE_ALIAS".into())],
                );
                assert_eq!(values[0].name, "StateReady");
                assert_eq!(values[0].aliases, ["StateAlias"]);
            }
            assert!(!ENABLE_TYPE_NAMES.with(Cell::get));
            assert!(!RETAIN_ENUM_PREFIX.with(Cell::get));
            assert_eq!(type_name_domain("pkg.Foo"), "");
            let values = crate::codegen::rust_enum_values("State", &[(0, "STATE_READY".into())]);
            assert_eq!(values[0].name, "Ready");
        })
        .join()
        .expect("name worker");
    }
}

#[cfg(test)]
mod boxed_profile_tests {
    use super::*;

    #[test]
    fn boxed_builder_and_plugin_preserve_selectors() {
        let paths = [
            ".pkg.Parent.child",
            "Parent.choice.child",
            "child",
            ".",
            "*",
            "",
            " .pkg.Parent.child ",
            "unknown, selector",
            "unknown=selector",
        ];
        let mut config = Config::new();
        for path in paths {
            config.boxed(path);
        }
        let parameter = config.to_parameter_string();
        assert!(parameter.contains("boxed_hex="));
        let parsed = parse_plugin_parameter(&parameter).expect("boxed selectors");
        assert_eq!(parsed.boxed_fields, paths);
        assert_eq!(resolve_options(&parsed).boxed_fields, paths);
        for invalid in ["boxed", "boxed_hex=0", "boxed_hex=gg", "boxed_hex=ff"] {
            assert!(matches!(
                parse_plugin_parameter(invalid),
                Err(CodegenError::InvalidParameter { .. })
            ));
        }
    }

    #[test]
    fn boxed_selection_changes_only_the_selected_message_and_resets() {
        let generate = |parameter: &str| {
            crate::codegen::generate_from_code_generator_request(
                &super::owned_message_profile_tests::request(parameter),
            )
            .expect("boxed generation")
        };
        let baseline = generate("stubs=none");
        let selected = generate("stubs=none,boxed=.profile.p0.Parent.child");
        let source = |files: &Vec<(String, String)>, parent: &str| {
            files
                .iter()
                .find(|(_, source)| source.contains(&format!("The `{parent}` protobuf message")))
                .map(|(_, source)| source.clone())
                .expect("parent source")
        };
        let selected_parent = source(&selected, "profile.p0.Parent");
        assert!(
            selected_parent.contains("child: ::core::option::Option<::std::boxed::Box<Child>>")
        );
        assert!(selected_parent.contains("cached_size: ::pbrs::rt::CachedSize,"));
        // The selected Child contains only an int32 and needs no backing owner.
        assert!(selected_parent.contains("let mut sw = ::core::option::Option::None;"));
        assert!(!selected_parent.contains("wire.as_ref().map(|source| source.window(s, e))"));
        assert!(
            source(&selected, "profile.p1.Parent").contains("child: ::pbrs::rt::LazyMsg<Child>")
        );
        assert_eq!(baseline, generate("stubs=none,boxed=*"));
        assert_eq!(baseline, generate("stubs=none,boxed="));
        assert_eq!(baseline, generate("stubs=none"));
        assert!(!HAS_BOXED_FIELDS.with(Cell::get));
        assert!(BOXED_FIELDS.with(|fields| fields.borrow().is_none()));
    }
}

#[cfg(test)]
mod btree_profile_tests {
    use super::*;

    #[test]
    fn ordered_selection_replaces_and_roundtrips_plugin_selectors() {
        let paths = [
            ".pkg.Data.lookup",
            "Data.lookup",
            ".",
            "*",
            "",
            " comma,selector ",
            "equal=selector",
        ];
        let mut config = Config::new();
        config.btree_map(["discarded"]).btree_map(paths);
        let parameter = config.to_parameter_string();
        assert!(parameter.contains("btree_map_hex="));
        let parsed = parse_plugin_parameter(&parameter).expect("ordered selectors");
        assert_eq!(parsed.btree_fields, paths);
        assert_eq!(resolve_options(&parsed).btree_fields, paths);
        config.btree_map(std::iter::empty::<&str>());
        assert!(config.to_parameter_string().is_empty());
        for invalid in [
            "btree_map",
            "btree_map_hex=0",
            "btree_map_hex=gg",
            "btree_map_hex=ff",
        ] {
            assert!(matches!(
                parse_plugin_parameter(invalid),
                Err(CodegenError::InvalidParameter { .. })
            ));
        }
    }
}

#[cfg(test)]
mod bytes_profile_tests {
    use super::*;

    #[test]
    fn bytes_selection_replaces_and_roundtrips_plugin_selectors() {
        let paths = [
            ".pkg.Data.payload",
            "Data.payload",
            ".",
            "*",
            "",
            " comma,selector ",
            "equal=selector",
        ];
        let mut config = Config::new();
        config.bytes(["discarded"]);
        config.bytes(paths);
        let parsed =
            parse_plugin_parameter(&config.to_parameter_string()).expect("bytes selectors");
        assert_eq!(parsed.bytes_fields, paths);
        assert_eq!(resolve_options(&parsed).bytes_fields, paths);
        config.bytes(std::iter::empty::<&str>());
        assert!(config.to_parameter_string().is_empty());
        for invalid in ["bytes", "bytes_hex=0", "bytes_hex=gg", "bytes_hex=ff"] {
            assert!(matches!(
                parse_plugin_parameter(invalid),
                Err(CodegenError::InvalidParameter { .. })
            ));
        }
    }

    #[test]
    fn explicit_json_and_text_flags_reach_generated_methods() {
        for enabled in [false, true] {
            let mut config = Config::new();
            config
                .emit_reflection(false)
                .emit_json(enabled)
                .emit_text(enabled);
            let parameter = config.to_parameter_string();
            let parsed = parse_plugin_parameter(&parameter).expect("codec flags");
            assert_eq!(parsed.emit_json, Some(enabled));
            assert_eq!(parsed.emit_text, Some(enabled));
            let output = crate::codegen::generate_from_code_generator_request(
                &super::owned_message_profile_tests::request(&format!("stubs=none,{parameter}")),
            )
            .expect("codec generation");
            let message_sources: Vec<_> = output
                .iter()
                .filter(|(_, source)| source.contains("pub struct Child"))
                .collect();
            assert_eq!(message_sources.len(), 2);
            for (_, source) in message_sources {
                assert_eq!(source.contains("pub fn to_json("), enabled);
                assert_eq!(source.contains("pub fn from_json("), enabled);
                assert_eq!(source.contains("pub fn to_text("), enabled);
                assert_eq!(source.contains("pub fn from_text("), enabled);
            }
        }
        let config = Config::new();
        assert!(config.to_parameter_string().is_empty());
    }
}
