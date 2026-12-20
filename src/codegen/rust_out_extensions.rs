//! Add schema-specific string extension checks to Google's Rust MiniTables.

use crate::{DescriptorPool, runtime::MiniTable};
use std::collections::{BTreeMap, BTreeSet};
use std::{io, path::Path};

const BUILD: &str = "::protobuf::__internal::runtime::build_mini_table(";
const CHECKED: &str = "::protobuf::__internal::runtime::build_mini_table_with_extensions(";

struct Policy {
    host: String,
    tags: Vec<u32>,
    required: bool,
    found: bool,
}

/// Prepare Google Rust bindings and validate their UTF-8 string extensions.
///
/// This includes [`prepare_rust_out`](super::prepare_rust_out). Generate the
/// descriptor set with `--descriptor_set_out` and `--include_imports` from
/// the same inputs as `--rust_out`, including the extension declarations.
/// Pass a dedicated output directory containing bindings for every message
/// that owns a verified string extension in the pool. Each host must occur
/// exactly once. A missing or ambiguous host, an illegal tag number or a
/// verified tag outside its host's extension ranges fails before any files
/// are rewritten. For hosts in other crates, use `RustOutUtf8Extensions` instead.
/// A host with only unchecked extensions can be absent. When present, its
/// declarations prevent a later registration from enabling verification.
///
/// Enable `rust-out-extensions` on the runtime even for unchecked-only hosts.
/// Only the build dependency needs `codegen`. The generated tables borrow
/// static extension policies. Valid extensions round-trip as unknown fields.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
/// let schema = std::fs::read(out.join("schema.pb"))?;
/// let pool = pbrs::DescriptorPool::from_file_descriptor_set(&schema)?;
/// pbrs::codegen::prepare_rust_out_with_extensions(out.join("google"), &pool)?;
/// # Ok(())
/// # }
/// ```
pub fn prepare_rust_out_with_extensions(
    dir: impl AsRef<Path>,
    pool: &DescriptorPool,
) -> io::Result<()> {
    let mut policies = BTreeMap::new();
    for host in pool.collect_names() {
        let message = pool.get_message(&host).expect("name from pool");
        let mut tags = message.verified_string_extensions().map_err(|number| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid extension number {number} for {host}"),
            )
        })?;
        let required = !tags.is_empty();
        // Both passes visit fields in number order. Only encode unchecked
        // declarations that belong to this host's extension ranges.
        for field in message.fields.values() {
            if field.extension_utf8_policy() == Some(false)
                && message.in_extension_range(field.number)
            {
                tags.push(field.number | MiniTable::UNCHECKED_EXTENSION);
            }
        }
        if !tags.is_empty() {
            // upb_generator/minitable/names.cc MangleName. Generated Rust
            // paths vary by protoc version, nesting and reserved names.
            let symbol = host.replace('_', "_0").replace('.', "__");
            policies.insert(
                symbol,
                Policy {
                    host,
                    tags,
                    required,
                    found: false,
                },
            );
        }
    }
    // Check the whole output tree before changing even the first proxy.
    // A second walk keeps memory proportional to the largest binding file.
    super::rust_out::visit(dir.as_ref(), &mut |path, source| {
        validate(path, source, &mut policies)
    })?;
    if let Some(policy) = policies.values().find(|p| p.required && !p.found) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("missing generated MiniTable for {}", policy.host),
        ));
    }
    super::rust_out::prepare(dir.as_ref(), &mut |source| bind(source, &policies))
}

fn assignment(line: &str) -> Option<&str> {
    let path = line.trim_end().strip_suffix("_msg_init.0 =")?;
    path.rsplit_once("::").map(|(_, symbol)| symbol)
}

fn descriptor<'a>(symbol: &str, code: &'a str) -> io::Result<&'a str> {
    code.strip_prefix(BUILD)
        .or_else(|| {
            code.strip_prefix(CHECKED)?
                .strip_prefix("&[")?
                .split_once("], ")
                .map(|(_, rest)| rest)
        })
        .filter(|rest| rest.starts_with('"') && rest.trim_end().ends_with("\");"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected MiniTable constructor for {symbol}"),
            )
        })
}

fn validate(path: &Path, source: &str, policies: &mut BTreeMap<String, Policy>) -> io::Result<()> {
    // protoc 35/36 emit a static and one assignment per message. Recursive
    // groups can initialize a child before declaring it. Match within the
    // file, regardless of its module name or where a build put the bindings.
    let mut declarations = BTreeSet::new();
    let conflict = |symbol: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "duplicate or unmatched MiniTable {symbol} in {}",
                path.display()
            ),
        )
    };
    for symbol in source.lines().filter_map(|line| {
        line.trim_start()
            .strip_prefix("pub(crate) static mut ")?
            .split_once("_msg_init:")
            .map(|(symbol, _)| symbol)
    }) {
        if policies.contains_key(symbol) && !declarations.insert(symbol) {
            return Err(conflict(symbol));
        }
    }
    let mut lines = source.lines().peekable();
    while let Some(symbol) = lines.find_map(assignment) {
        let code = lines.peek().copied().unwrap_or_default().trim_start();
        if let Some(policy) = policies.get_mut(symbol) {
            if policy.found || !declarations.remove(symbol) {
                return Err(conflict(symbol));
            }
            policy.found = true;
        } else if !code.starts_with(CHECKED) {
            continue;
        }
        descriptor(symbol, code)?;
    }
    if let Some(symbol) = declarations.first() {
        return Err(conflict(symbol));
    }
    Ok(())
}

fn bind(source: &mut String, policies: &BTreeMap<String, Policy>) -> io::Result<()> {
    // Protoc 35 and 36 assign to the generated symbol on one line, then
    // call the constructor on the next. Retain the descriptor verbatim.
    if policies.is_empty() && !source.contains(CHECKED) {
        return Ok(());
    }
    let mut target = None;
    let mut output = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        if let Some(symbol) = target.take() {
            let code = line.trim_start();
            let policy = policies.get(symbol);
            if policy.is_some() || code.starts_with(CHECKED) {
                let descriptor = descriptor(symbol, code)?;
                output.push_str(line.strip_suffix(code).unwrap_or_default());
                if let Some(policy) = policy {
                    output.push_str(CHECKED);
                    output.push_str(&format!("&{:?}, ", policy.tags));
                } else {
                    output.push_str(BUILD);
                }
                output.push_str(descriptor);
                continue;
            }
        }
        target = assignment(line);
        output.push_str(line);
    }
    *source = output;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cardinality, FieldDescriptor, FieldType, MessageDescriptor, Presence};
    use std::fs;

    // A recursive group's initializer can precede a nested type's declaration.
    const HEADER: &str = r#"const _: () = ::protobuf::__internal::assert_compatible_gencode_version("4.35.1-release");
"#;
    const INIT: &str = r#"    super::outer::p__Outer__Foo_msg_init.0 =
        ::protobuf::__internal::runtime::build_mini_table("$P");
"#;
    const DECL: &str = r#"pub(crate) static mut p__Outer__Foo_msg_init: ::protobuf::__internal::runtime::MiniTableInitPtr =
    ::protobuf::__internal::runtime::MiniTableInitPtr(::protobuf::__internal::runtime::MiniTablePtr::dangling());
"#;

    fn label(host: &str, number: u32) -> FieldDescriptor {
        let mut field = FieldDescriptor::new(
            format!("label_{number}"),
            number,
            FieldType::String,
            Cardinality::Optional,
            Presence::Explicit,
        );
        field.extendee = Some(host.to_string());
        field.extension_name = Some(format!("{host}.{}", field.name));
        field
    }

    fn schema(hosts: &[&str]) -> DescriptorPool {
        let mut pool = DescriptorPool::new();
        for host in hosts {
            let mut message = MessageDescriptor::builder(*host)
                .field(label(host, 103))
                .build();
            message.extension_ranges.push((103, 104));
            message.file_name = "api/source.proto".into();
            pool.register_message(message);
        }
        pool
    }

    fn scratch(name: &str) -> io::Result<std::path::PathBuf> {
        let root = std::env::temp_dir().join(format!("pbrs-{name}-{}", std::process::id()));
        fs::create_dir(&root)?;
        Ok(root)
    }

    #[test]
    fn verified_extensions_require_legal_numbers_inside_host_ranges() -> io::Result<()> {
        let root = scratch("extension-ranges")?;
        let file = root.join("host.u.pb.rs");
        fs::write(&file, [HEADER, INIT, DECL].concat())?;
        let host = "p.Outer.Foo";
        let mut unchecked = label(host, 130);
        unchecked.utf8_validate = false;
        let mut bytes = label(host, 131);
        bytes.field_type = FieldType::Bytes;
        let mut valid = MessageDescriptor::builder(host)
            .field(label(host, 100))
            .field(label(host, 109))
            .field(label(host, 120))
            .field(unchecked)
            .field(bytes)
            .build();
        valid.extension_ranges = vec![(100, 110), (120, 130)];
        let mut pool = DescriptorPool::new();
        pool.register_message(valid.clone());
        prepare_rust_out_with_extensions(&root, &pool)?;
        let before = fs::read_to_string(&file)?;
        assert!(before.contains("build_mini_table_with_extensions(&[100, 109, 120]"));

        // Start with a valid prepared file. No failing replacement may
        // remove the original checks or publish a partial tag list.
        let all = [(0, u32::MAX)];
        let mut accepted = Vec::new();
        for (number, ranges) in [
            (103, &[][..]),
            (110, &valid.extension_ranges),
            (115, &valid.extension_ranges),
            (130, &valid.extension_ranges),
            (0, &all),
            (19_000, &all),
            (19_999, &all),
            (1 << 29, &all),
        ] {
            let mut message = MessageDescriptor::builder(host)
                .field(label(host, number))
                .build();
            message.extension_ranges = ranges.to_vec();
            pool.register_message(message);
            match prepare_rust_out_with_extensions(&root, &pool) {
                Ok(()) => accepted.push(number),
                Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData),
            }
        }
        let after = fs::read_to_string(file)?;
        fs::remove_dir_all(root)?;
        assert!(
            accepted.is_empty(),
            "accepted invalid extension tags {accepted:?}"
        );
        assert_eq!(after, before);
        Ok(())
    }

    #[test]
    fn unchecked_hosts_are_optional_and_replace_legacy_lists() -> io::Result<()> {
        let root = scratch("unchecked-hosts")?;
        let file = root.join("host.u.pb.rs");
        let legacy = INIT.replace(BUILD, &format!("{CHECKED}&[103], "));
        fs::write(&file, [HEADER, &legacy, DECL].concat())?;
        let hosts = ["p.Outer.Foo", "p.External"];
        let mut pool = schema(&hosts);
        for host in hosts {
            let mut message = (*pool.get_message(host).unwrap()).clone();
            message.fields.get_mut(&103).unwrap().utf8_validate = false;
            pool.register_message(message);
        }
        prepare_rust_out_with_extensions(&root, &pool)?;
        let once = fs::read_to_string(&file)?;
        prepare_rust_out_with_extensions(&root, &pool)?;
        let twice = fs::read_to_string(&file)?;
        prepare_rust_out_with_extensions(&root, &DescriptorPool::new())?;
        let plain = fs::read_to_string(&file)?;
        fs::remove_dir_all(root)?;
        let key = 103 | MiniTable::UNCHECKED_EXTENSION;
        assert!(once.contains(&format!("{CHECKED}&[{key}], ")));
        assert_eq!(twice, once);
        assert_eq!(plain, [HEADER, INIT, DECL].concat());
        Ok(())
    }

    #[test]
    fn malformed_unchecked_numbers_cannot_alias_policy_keys() -> io::Result<()> {
        let root = scratch("unchecked-keys")?;
        let file = root.join("host.u.pb.rs");
        let original = [HEADER, INIT, DECL].concat();
        fs::write(&file, &original)?;
        let host = "p.Outer.Foo";
        let mut pool = schema(&[host]);
        let mut message = (*pool.get_message(host).unwrap()).clone();
        message.extension_ranges = vec![(0, u32::MAX)];
        let flagged = 103 | MiniTable::UNCHECKED_EXTENSION;
        for (key, number) in [
            (0, 0),
            (19_000, 19_000),
            (1 << 29, 1 << 29),
            (flagged, flagged),
            (104, 103), // Same number as the verified field under a different key.
        ] {
            let mut stale = message.clone();
            let mut field = label(host, number);
            field.field_type = FieldType::Bytes;
            stale.fields.insert(key, field);
            pool.register_message(stale);
            let error = prepare_rust_out_with_extensions(&root, &pool).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
        let after = fs::read_to_string(file)?;
        fs::remove_dir_all(root)?;
        assert_eq!(after, original);
        Ok(())
    }

    #[test]
    fn missing_host_leaves_existing_files_untouched() -> io::Result<()> {
        let root = scratch("missing-host")?;
        let source = [HEADER, INIT, DECL].concat();
        let file = root.join("host.u.pb.rs");
        fs::write(&file, &source)?;
        let result = prepare_rust_out_with_extensions(&root, &schema(&["p.Outer.Foo", "p.Bar"]));
        let after = fs::read_to_string(file)?;
        fs::remove_dir_all(root)?;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(after, source);
        Ok(())
    }

    #[test]
    fn duplicate_host_in_another_module_is_ambiguous() -> io::Result<()> {
        let root = scratch("duplicate-host")?;
        let source = [HEADER, INIT, DECL].concat();
        let a = root.join("a.u.pb.rs");
        let b = root.join("nested/reorganized/b.u.pb.rs");
        fs::create_dir_all(b.parent().expect("nested module"))?;
        fs::write(&a, &source)?;
        fs::write(&b, &source)?;
        let pool = schema(&["p.Outer.Foo"]);
        let result = prepare_rust_out_with_extensions(&root, &pool);
        let after = [fs::read_to_string(&a)?, fs::read_to_string(&b)?];
        fs::remove_file(&a)?;
        prepare_rust_out_with_extensions(&root, &pool)?;
        let once = fs::read_to_string(&b)?;
        prepare_rust_out_with_extensions(&root, &pool)?;
        let twice = fs::read_to_string(&b)?;
        fs::remove_dir_all(root)?;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(after.iter().all(|text| text == &source));
        assert!(once.contains("build_mini_table_with_extensions(&[103]"));
        assert_eq!(twice, once);
        Ok(())
    }

    #[test]
    fn a_declaration_in_another_file_cannot_identify_the_host() -> io::Result<()> {
        let root = scratch("split-host")?;
        let a = root.join("a.u.pb.rs");
        let b = root.join("b.u.pb.rs");
        fs::write(&a, [HEADER, INIT].concat())?;
        fs::write(&b, [HEADER, DECL].concat())?;
        let result = prepare_rust_out_with_extensions(&root, &schema(&["p.Outer.Foo"]));
        let after = fs::read_to_string(a)?;
        fs::remove_dir_all(root)?;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(after, [HEADER, INIT].concat());
        Ok(())
    }

    #[test]
    fn repeated_preparation_replaces_only_the_extension_list() -> io::Result<()> {
        let input = concat!(
            "  super::p__Foo_msg_init.0 =\n",
            "    ::protobuf::__internal::runtime::build_mini_table(\"$P\");\n"
        );
        let policies = BTreeMap::from([(
            "p__Foo".to_owned(),
            Policy {
                host: "p.Foo".to_owned(),
                tags: vec![7, 103],
                required: true,
                found: false,
            },
        )]);
        let mut source = input.to_owned();
        bind(&mut source, &policies)?;
        assert!(source.contains("(&[7, 103], \"$P\")"));
        let once = source.clone();
        bind(&mut source, &policies)?;
        assert_eq!(source, once);
        assert!(bind(&mut input.replace("build_mini_table", "unknown"), &policies).is_err());
        bind(&mut source, &BTreeMap::new())?;
        assert_eq!(source, input);
        Ok(())
    }
}
