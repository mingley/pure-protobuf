// build.sh appends the shared measurement code and process CPU clock.
#[cfg(feature = "native")]
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
#[cfg(feature = "peer")]
use prost::Message;
#[cfg(feature = "peer")]
use prost_reflect::{DescriptorPool, DeserializeOptions, DynamicMessage};
#[cfg(feature = "native")]
use std::sync::Arc;
use std::{fs, hint::black_box};
#[cfg(feature = "measure-alloc")]
mod meter;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mode = &args[1];
    let cases = fs::read_to_string("cases.txt").unwrap();
    let mut lines: Vec<_> = cases.lines().filter(|s| !s.starts_with('#')).collect();
    if args[2] == "reverse" {
        lines.reverse();
    }
    let pools = ["grpc", "legacy"].map(|name| {
        let bytes = fs::read(format!("{name}.fds")).unwrap();
        #[cfg(feature = "native")]
        return Arc::new(DescriptorPool::from_file_descriptor_set(&bytes).unwrap());
        #[cfg(feature = "peer")]
        return DescriptorPool::decode(bytes.as_slice()).unwrap();
    });
    for line in lines {
        let mut fields = line.splitn(6, ' ');
        let [key, schema, policy, native, peer, input] =
            std::array::from_fn(|_| fields.next().unwrap());
        let ignore = policy == "ignore";
        assert!(ignore || policy == "strict");
        let (pool, name) = match schema {
            "grpc" => (&pools[0], "grpc.testing.SimpleRequest"),
            "legacy" => (
                &pools[1],
                "protobuf_test_messages.proto3.TestAllTypesProto3",
            ),
            _ => panic!("{schema}"),
        };
        #[cfg(feature = "native")]
        let (read, expected) = {
            let desc = pool.get_message(name).unwrap();
            let _ = peer;
            (
                move || {
                    DynamicMessage::from_json_with_pool(
                        desc.clone(),
                        Some(pool.clone()),
                        black_box(input),
                        ignore,
                    )
                },
                native,
            )
        };
        #[cfg(feature = "peer")]
        let (read, expected) = {
            let desc = pool.get_message_by_name(name).unwrap();
            let options = DeserializeOptions::new().deny_unknown_fields(!ignore);
            (
                move || {
                    let mut de = serde_json::Deserializer::from_str(black_box(input));
                    let msg =
                        DynamicMessage::deserialize_with_options(desc.clone(), &mut de, &options)?;
                    de.end()?;
                    Ok::<_, serde_json::Error>(msg)
                },
                peer,
            )
        };
        let actual = match read() {
            Ok(msg) => {
                #[cfg(feature = "native")]
                let wire = msg.serialize().unwrap();
                #[cfg(feature = "peer")]
                let wire = msg.encode_to_vec();
                if wire.is_empty() {
                    "empty".to_owned()
                } else {
                    wire.iter().map(|b| format!("{b:02x}")).collect()
                }
            }
            Err(e) => {
                #[cfg(feature = "native")]
                assert_eq!(e.to_string(), "parse error");
                #[cfg(feature = "peer")]
                assert!(e.to_string().contains("unrecognized field name"), "{e}");
                "err".to_owned()
            }
        };
        assert_eq!(actual, expected, "{key}");
        #[cfg(feature = "native")]
        let parse = || pbrs::json::parse(black_box(input));
        #[cfg(feature = "native")]
        assert_eq!(parse().is_err(), key == "FieldNameDuplicate", "{key}");
        if mode == "check" {
            println!("{key} {actual}");
            continue;
        }
        // No cross-library timings for failures or different returned messages.
        #[cfg(feature = "peer")]
        if native != peer || peer == "err" {
            continue;
        }
        measure(key, mode, 1, |_, _| drop(black_box(read())));
        #[cfg(feature = "native")]
        measure(&format!("parse.{key}"), mode, 1, |_, _| {
            drop(black_box(parse()))
        });
    }
}
