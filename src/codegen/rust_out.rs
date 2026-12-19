//! Adapt the generated message owners and proxies emitted by protoc 35 and 36.

use std::{fs, io, path::Path};

/// Prepare a fresh `protoc --rust_out` directory for linking against pbrs.
///
/// Call this after protoc in `build.rs`, before including `generated.rs`.
/// Use a dedicated directory under `OUT_DIR`. Only generated `.u.pb.rs`
/// files in this tree are updated. Calling this twice has no further effect.
/// This shortens mutable proxy borrows and lets a replacement parse release
/// an owned message's previous arena. The native pbrs generator does not
/// need this step.
///
/// ```no_run
/// # fn main() -> std::io::Result<()> {
/// let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
/// // Run protoc with --rust_out pointing at this directory first.
/// pbrs::codegen::prepare_rust_out(&out)?;
/// # Ok(())
/// # }
/// ```
pub fn prepare_rust_out(dir: impl AsRef<Path>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            prepare_rust_out(entry.path())?;
        } else if kind.is_file() && entry.file_name().to_string_lossy().ends_with(".u.pb.rs") {
            let path = entry.path();
            let source = fs::read_to_string(&path)?;
            if !source.contains("::__internal::assert_compatible_gencode_version(") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("expected protoc Rust output in {}", path.display()),
                ));
            }
            let adjusted = adjust_proxies(&source);
            if adjusted != source {
                fs::write(path, adjusted)?;
            }
        }
    }
    Ok(())
}

// The generator uses the original message lifetime even when reborrowing
// a mutable proxy. Shorten those two signatures. Only IntoView owns the
// proxy and can transfer the original lifetime. The runtime types enforce
// this distinction, so an incompatible template fails to compile.
fn adjust_proxies(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut reborrow = false;
    let mut consuming = false;
    let mut impl_target = None;
    for line in source.split_inclusive('\n') {
        let code = line.trim_start();
        // Only the owned impl for X declares `type Msg = X;`. Its mutable
        // proxy has a different target and must keep its parent's arena.
        // Inserting before the type also makes a second pass a no-op.
        if let Some(ty) = impl_target {
            let msg = code
                .trim_end()
                .strip_prefix("type Msg = ")
                .and_then(|s| s.strip_suffix(';'));
            if msg == Some(ty) {
                result.push_str(concat!(
                    "  fn reset_for_parse(&mut self, _: ::protobuf::__internal::Private) {\n",
                    "    self.inner.reset_for_parse();\n",
                    "  }\n",
                ));
            }
        }
        impl_target = code
            .trim_end()
            .strip_prefix("unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtrMut for ")
            .and_then(|s| s.strip_suffix(" {"));
        if code.starts_with("pub fn as_message_mut_inner(")
            || code.starts_with("fn as_mut(&mut self)")
        {
            reborrow = true;
        }
        if code.starts_with("fn into_view<") {
            consuming = true;
        }
        if reborrow && line.contains("->") {
            result.push_str(&line.replace("<'msg,", "<'_,").replace("<'msg>", "<'_>"));
        } else if consuming && code.trim_end() == "self.inner.as_view().into()" {
            result.push_str(&line.replace(".as_view()", ".into_view()"));
        } else {
            result.push_str(line);
        }
        if code.contains('{') {
            reborrow = false;
        }
        if code.starts_with('}') {
            consuming = false;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::adjust_proxies;

    #[test]
    fn only_owners_replace_their_arena_on_a_new_parse() {
        let input = "unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtrMut for FooMut {
  type Msg = FooMut;
}
unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtrMut for FooMutMut<'_> {
  type Msg = FooMut;
}";
        let adjusted = adjust_proxies(input);
        assert_eq!(adjusted.matches("fn reset_for_parse(").count(), 1);
        assert!(adjusted.contains("for FooMut {\n  fn reset_for_parse("));
        assert!(adjusted.contains("for FooMutMut<'_> {\n  type Msg = FooMut;"));
        assert_eq!(adjust_proxies(&adjusted), adjusted);
    }

    #[test]
    fn only_consuming_views_keep_the_original_lifetime() {
        let input = "pub fn as_message_mut_inner(&mut self, _: Private)
            -> MessageMutInner<'msg, Foo> { self.inner.reborrow() }
        fn as_mut(&mut self) -> FooMut<'msg> { self.inner.reborrow().into() }
        fn as_view(&self) -> FooView<'_> {
            self.inner.as_view().into()
        }
        fn into_view<'s>(self) -> FooView<'s> where 'msg: 's {
            self.inner.as_view().into()
        }";
        let adjusted = adjust_proxies(input);
        assert!(adjusted.contains("-> MessageMutInner<'_, Foo>"));
        assert!(adjusted.contains("-> FooMut<'_>"));
        assert_eq!(adjusted.matches("self.inner.as_view()").count(), 1);
        assert_eq!(adjusted.matches("self.inner.into_view()").count(), 1);
        assert_eq!(adjust_proxies(&adjusted), adjusted);
    }
}
