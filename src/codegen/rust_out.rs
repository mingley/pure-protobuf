//! Adapt the generated message owners and proxies emitted by protoc 35 and 36.

#[path = "rust_out_layout.rs"]
mod layout;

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
    prepare(dir.as_ref(), &mut |_| Ok(()))
}

pub(super) fn prepare(
    dir: &Path,
    customize: &mut impl FnMut(&mut String) -> io::Result<()>,
) -> io::Result<()> {
    visit(dir, &mut |path, source| {
        let mut adjusted = adjust_proxies(source);
        customize(&mut adjusted)?;
        if adjusted != source {
            fs::write(path, adjusted)?;
        }
        Ok(())
    })
}

pub(super) fn visit(
    dir: &Path,
    process: &mut impl FnMut(&Path, &str) -> io::Result<()>,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            visit(&entry.path(), process)?;
        } else if kind.is_file() && entry.file_name().to_string_lossy().ends_with(".u.pb.rs") {
            let path = entry.path();
            let source = fs::read_to_string(&path)?;
            if !source.contains("::__internal::assert_compatible_gencode_version(") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("expected protoc Rust output in {}", path.display()),
                ));
            }
            process(&path, &source)?;
        }
    }
    Ok(())
}

// Match protoc's owner and proxy implementations, including nested and
// keyword-named messages. A mutable proxy always uses its parent's tree.
#[derive(Clone, Copy)]
enum Block {
    Owner,
    View,
    Clone,
    Other,
}

impl Block {
    fn from_header(header: &str) -> Self {
        if header.starts_with("impl ::std::clone::Clone for ") {
            Self::Clone
        } else if header.starts_with("impl<'msg> ")
            && header.ends_with("View<'msg> {")
            && !header.contains(" for ")
        {
            Self::View
        } else if header.starts_with("impl ") && header.ends_with(" {") && !header.contains(" for ")
        {
            Self::Owner
        } else {
            Self::Other
        }
    }
}

// The generated pointer implementations start with a type declaration.
// Insert hooks before it so that a second pass sees no matching declaration.
fn insert_hooks(header: &str, declaration: &str, result: &mut String) {
    let Some(msg) = declaration
        .strip_prefix("type Msg = ")
        .and_then(|s| s.strip_suffix(';'))
    else {
        return;
    };
    let Some(implementation) = header
        .strip_prefix("unsafe impl ::protobuf::__internal::runtime::")
        .and_then(|s| s.strip_suffix(" {"))
    else {
        return;
    };
    let Some((kind, target)) = implementation.split_once(" for ") else {
        return;
    };
    match kind {
        "UpbGetMessagePtrMut" if target == msg => result.push_str(concat!(
            "  fn reset_for_parse(&mut self, _: ::protobuf::__internal::Private) {\n",
            "    self.inner.reset_for_parse();\n",
            "  }\n",
            "  fn try_load_fresh(&mut self, _: ::protobuf::__internal::Private, bytes: &[u8]) -> bool {\n",
            "    self.inner.try_load_fresh(bytes)\n",
            "  }\n",
            "  const OWNED: bool = true;\n",
            "  fn from_inner(_: ::protobuf::__internal::Private, inner: ",
            "::protobuf::__internal::runtime::OwnedMessageInner<Self::Msg>) -> ",
            "::std::result::Result<Self, ::protobuf::__internal::runtime::OwnedMessageInner<Self::Msg>> {\n",
            "    ::std::result::Result::Ok(Self { inner })\n",
            "  }\n",
        )),
        "UpbGetMessagePtr" if target == msg || target.strip_suffix("View<'_>") == Some(msg) => result.push_str(concat!(
            "  fn verified(&self, _: ::protobuf::__internal::Private) -> ",
            "::std::option::Option<(::protobuf::__internal::runtime::MiniTablePtr, &[u8])> {\n",
            "    self.inner.verified()\n",
            "  }\n",
        )),
        _ => {}
    }
}

// Only byte and string arrays can have a direct wire view. Leave the
// generated array access intact as the fallback after editing or merging.
fn repeated_index<'a>(signature: &str, mut lines: impl Iterator<Item = &'a str>) -> Option<u32> {
    if !signature.ends_with("-> ::protobuf::RepeatedView<'_, ::protobuf::ProtoString> {")
        && !signature.ends_with("-> ::protobuf::RepeatedView<'_, ::protobuf::ProtoBytes> {")
    {
        return None;
    }
    if lines.next()?.trim() != "unsafe {"
        || lines.next()?.trim() != "self.inner.ptr().get_array_at_index("
    {
        return None;
    }
    lines.next()?.trim().parse().ok()
}

// Invert upb_generator/minitable/names.cc MangleName. A recursive component
// may initialize several tables together. Only the returned symbol identifies
// this type, and it is independent of Rust module paths and escaped keywords.
fn table_name<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    lines
        .take_while(|line| !line.trim_start().starts_with('}'))
        .find_map(|line| {
            let path = line
                .trim()
                .strip_prefix("::protobuf::__internal::runtime::MiniTableInitPtr(")?
                .strip_suffix("_msg_init.0)")?;
            let (_, symbol) = path.rsplit_once("::")?;
            Some(symbol.replace("__", ".").replace("_0", "_"))
        })
}

fn adjust_proxies(source: &str) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(source.len());
    let mut reborrow = false;
    let mut consuming = false;
    let mut block = Block::Other;
    let mut previous = "";
    let layouts = layout::Layouts::read(source);
    let mut lines = source.split_inclusive('\n');
    let mut number = 0;
    while let Some(line) = lines.next() {
        let code = line.trim();
        number += 1;
        if code.starts_with("fn mini_table()") && previous.starts_with("unsafe impl ") {
            // The `impl` is the line before, and counting starts at zero.
            result.push_str(&layouts.call(number - 2).unwrap_or_default());
        }
        if code.starts_with("impl") || code.starts_with("unsafe impl") {
            block = Block::from_header(code);
        }
        if code.starts_with("type Msg = ") {
            insert_hooks(previous, code, &mut result);
        }
        if code.starts_with("fn mini_table()")
            && previous.starts_with(
                "unsafe impl ::protobuf::__internal::runtime::AssociatedMiniTable for ",
            )
        {
            if let Some(name) = table_name(lines.clone()) {
                let _ = writeln!(result, "  const PROTO_FULL_NAME: &'static str = {name:?};");
            }
        }
        previous = code;
        // A reborrow lasts only as long as the receiver. IntoView consumes
        // its proxy and may transfer the full original lifetime.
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
        } else if consuming && code == "self.inner.as_view().into()" {
            result.push_str(&line.replace(".as_view()", ".into_view()"));
        } else if matches!(block, Block::Clone) && code == "self.as_view().to_owned()" {
            result.push_str("    self.inner.clone_wire().map_or_else(|| self.as_view().to_owned(), |inner| Self { inner })\n");
        } else if matches!(block, Block::Owner | Block::View)
            && code.starts_with("self.inner.ptr().get_string_at_index(")
        {
            result.push_str(&line.replace(".ptr().get_string_at_index(", ".get_string_at_index("));
        } else if matches!(block, Block::Owner) {
            if code.starts_with("self.inner.ptr().has_field_at_index(") {
                result
                    .push_str(&line.replace(".ptr().has_field_at_index(", ".has_field_at_index("));
            } else if code.starts_with("self.inner.ptr().clear_field_at_index(") {
                result.push_str(&line.replace(".ptr()", ".ptr_mut()"));
            } else if code.starts_with("self.inner.ptr().get_message_at_index(") {
                result.push_str(&line.replace(".ptr().get_message_at_index(", ".child_view("));
            } else if code.ends_with("::MessageMutInner::mut_of_owned(&mut self.inner).into()") {
                result.push_str(&line.replace("::mut_of_owned(", "::mut_afresh("));
            } else if code
                == ".map(|ptr| unsafe { ::protobuf::__internal::runtime::MessageViewInner::wrap(ptr).into() })"
            {
                result.push_str("        .map(::std::convert::Into::into)\n");
            } else {
                result.push_str(line);
                if let Some(index) = repeated_index(code, lines.clone()) {
                    let _ = writeln!(
                        result,
                        "    if let ::std::option::Option::Some(view) = self.inner.repeated_bytes({index}) {{ return view; }}"
                    );
                }
            }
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
    fn identify_the_returned_table_even_when_another_message_initializes_it() {
        let input = r#"unsafe impl ::protobuf::__internal::runtime::AssociatedMiniTable for Inner {
  fn mini_table() -> ::protobuf::__internal::runtime::MiniTablePtr {
    <super::Outer as ::protobuf::__internal::runtime::AssociatedMiniTable>::mini_table();
    ::protobuf::__internal::runtime::MiniTableInitPtr(super::outer::p_0kg__Outer___0Inner_msg_init.0)
  }
}"#;
        let adjusted = adjust_proxies(input);
        assert!(adjusted.contains(r#"const PROTO_FULL_NAME: &'static str = "p_kg.Outer._Inner";"#));
        assert_eq!(adjust_proxies(&adjusted), adjusted);
    }

    #[test]
    fn verified_hooks_are_idempotent_and_do_not_rewrite_mutable_proxies() {
        let input = r#"unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtr for Batch {
  type Msg = Batch;
}
unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtr for BatchView<'_> {
  type Msg = Batch;
}
unsafe impl ::protobuf::__internal::runtime::UpbGetMessagePtr for BatchMut<'_> {
  type Msg = Batch;
}
impl Batch {
  pub fn values(&self) -> ::protobuf::RepeatedView<'_, ::protobuf::ProtoBytes> {
    unsafe {
      self.inner.ptr().get_array_at_index(
        12
      )
    }
  }
}
impl<'msg> BatchMut<'msg> {
  pub fn values(&self) -> ::protobuf::RepeatedView<'_, ::protobuf::ProtoBytes> {
    unsafe {
      self.inner.ptr().get_array_at_index(
        12
      )
    }
  }
}"#;
        let adjusted = adjust_proxies(input);
        assert_eq!(adjusted.matches("fn verified(").count(), 2);
        assert_eq!(adjusted.matches("self.inner.repeated_bytes(12)").count(), 1);
        assert_eq!(
            adjusted
                .matches("self.inner.ptr().get_array_at_index(")
                .count(),
            2
        );
        assert_eq!(adjust_proxies(&adjusted), adjusted);
    }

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
        assert_eq!(adjusted.matches("fn try_load_fresh(").count(), 1);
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
