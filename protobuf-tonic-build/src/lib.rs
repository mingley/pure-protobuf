#![doc = include_str!("../README.md")]

use std::io;
use std::path::Path;

// Everything tonic-prost-build exports stays available under this crate's
// name. The functions defined below shadow the originals.
pub use tonic_prost_build::*;

const DERIVE: &str = "#[derive(::protobuf_tonic::FastMessage)]";
const CODEC: &str = "::protobuf_tonic::FastProstCodec";

/// Starts a [`Builder`] whose messages derive `protobuf_tonic::FastMessage`
/// and whose services use `protobuf_tonic::FastProstCodec`.
///
/// This is `tonic_prost_build`'s own builder, so every option works as it
/// does there. A later [`Builder::codec_path`] call replaces the codec.
#[must_use]
pub fn configure() -> Builder {
    // Prost applies message attributes to structs, and enum attributes to
    // both oneofs and enumerations. Together they reach each type once.
    tonic_prost_build::configure()
        .message_attribute(".", DERIVE)
        .enum_attribute(".", DERIVE)
        .codec_path(CODEC)
}

/// Adds the `protobuf_tonic::FastMessage` derive to a `prost_build::Config`.
///
/// Use this when a build script calls `prost_build` directly. Do not pass the
/// result to a [`Builder`] from [`configure`], which adds the derive itself.
pub fn accelerate(config: &mut Config) -> &mut Config {
    config
        .message_attribute(".", DERIVE)
        .enum_attribute(".", DERIVE)
}

/// Compiles one `.proto` file with the default options.
///
/// The include directory is the file's parent folder.
///
/// # Errors
///
/// Returns an error if the path has no parent folder, `protoc` fails, or the
/// output cannot be written.
pub fn compile_protos(proto: impl AsRef<Path>) -> io::Result<()> {
    let path = proto.as_ref();
    let include = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "proto file should reside in a directory",
        )
    })?;
    configure().compile_protos(&[path], &[include])
}

/// Compiles a file descriptor set with the default options.
///
/// # Errors
///
/// Returns an error if the output cannot be written.
pub fn compile_fds(fds: FileDescriptorSet) -> io::Result<()> {
    configure().compile_fds(fds)
}
