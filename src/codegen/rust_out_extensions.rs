//! Add schema-specific string extension checks to Google's Rust MiniTables.

use crate::{DescriptorPool, FieldType};
use std::collections::BTreeMap;
use std::{io, path::Path};

struct Policy {
    host: String,
    tags: Vec<u32>,
    applied: bool,
}

/// Prepare Google Rust bindings and validate their UTF-8 string extensions.
///
/// This includes [`prepare_rust_out`](super::prepare_rust_out). Generate the
/// descriptor set with `--descriptor_set_out` and `--include_imports` from
/// the same inputs as `--rust_out`, including the extension declarations.
/// Pass a dedicated output directory containing bindings for every message
/// that owns a verified string extension in the pool. A missing host is an
/// error. For hosts in other crates, use `RustOutUtf8Extensions` instead.
///
/// Enable `rust-out-extensions` on the runtime. Only the build dependency
/// needs `codegen`. The generated tables borrow static field numbers. Valid
/// extensions round-trip as unknown fields.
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
        // The field map is ordered by tag. The descriptor includes the effective
        // UTF-8 policy from the extension declaration, even across imports.
        let tags: Vec<_> = message
            .fields
            .values()
            .filter(|field| {
                field.extension_name.is_some()
                    && field.field_type == FieldType::String
                    && field.utf8_validate
            })
            .map(|field| field.number)
            .collect();
        if !tags.is_empty() {
            // upb_generator/minitable/names.cc MangleName. Generated Rust
            // paths vary by protoc version, nesting and reserved names.
            let symbol = host.replace('_', "_0").replace('.', "__");
            policies.insert(
                symbol,
                Policy {
                    host,
                    tags,
                    applied: false,
                },
            );
        }
    }
    super::rust_out::prepare(dir.as_ref(), &mut |source| bind(source, &mut policies))?;
    if let Some(policy) = policies.values().find(|p| !p.applied) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("missing generated MiniTable for {}", policy.host),
        ));
    }
    Ok(())
}

fn bind(source: &mut String, policies: &mut BTreeMap<String, Policy>) -> io::Result<()> {
    const BUILD: &str = "::protobuf::__internal::runtime::build_mini_table(";
    const CHECKED: &str = "::protobuf::__internal::runtime::build_mini_table_with_extensions(";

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
            let policy = policies.get_mut(symbol);
            if policy.is_some() || code.starts_with(CHECKED) {
                let descriptor = code
                    .strip_prefix(BUILD)
                    .or_else(|| {
                        code.strip_prefix(CHECKED)?
                            .split_once("], ")
                            .map(|(_, rest)| rest)
                    })
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("unexpected MiniTable constructor for {symbol}"),
                        )
                    })?;
                output.push_str(line.strip_suffix(code).unwrap_or_default());
                if let Some(policy) = policy {
                    output.push_str(CHECKED);
                    output.push_str(&format!("&{:?}, ", policy.tags));
                    policy.applied = true;
                } else {
                    output.push_str(BUILD);
                }
                output.push_str(descriptor);
                continue;
            }
        }
        target = line
            .trim_end()
            .strip_suffix("_msg_init.0 =")
            .and_then(|prefix| prefix.rsplit_once("::").map(|(_, symbol)| symbol));
        output.push_str(line);
    }
    *source = output;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_preparation_replaces_only_the_extension_list() -> io::Result<()> {
        let input = concat!(
            "  super::p__Foo_msg_init.0 =\n",
            "    ::protobuf::__internal::runtime::build_mini_table(\"$P\");\n"
        );
        let mut policies = BTreeMap::from([(
            "p__Foo".to_owned(),
            Policy {
                host: "p.Foo".to_owned(),
                tags: vec![7, 103],
                applied: false,
            },
        )]);
        let mut source = input.to_owned();
        bind(&mut source, &mut policies)?;
        assert!(source.contains("(&[7, 103], \"$P\")"));
        let once = source.clone();
        bind(&mut source, &mut policies)?;
        assert_eq!(source, once);
        assert!(
            bind(
                &mut input.replace("build_mini_table", "unknown"),
                &mut policies
            )
            .is_err()
        );
        bind(&mut source, &mut BTreeMap::new())?;
        assert_eq!(source, input);
        Ok(())
    }
}
