#![no_main]

use libfuzzer_sys::fuzz_target;
use pbrs::{DescriptorPool, DynamicMessage, Serialize};
use pbrs::codegen::generate_from_code_generator_request;
use std::sync::Arc;

const MAX_FUZZ_INPUT_BYTES: usize = 64 * 1024; // 64 KiB
const MAX_NAMES_TO_EXERCISE: usize = 256;
const MAX_MESSAGES_TO_PARSE: usize = 16;
const MAX_GENERATED_FILES: usize = 64;
const MAX_GENERATED_CONTENT_BYTES: usize = 256 * 1024; // 256 KiB

/// Parse and print messages of a hostile schema. The last input byte picks how
/// much of the tail is the message, since a descriptor set may end in unknown
/// fields.
fn fuzz_messages(pool: &DescriptorPool, names: &[String], data: &[u8]) {
    let Some((&len, rest)) = data.split_last() else {
        return;
    };
    let wire = &rest[rest.len().saturating_sub(usize::from(len))..];
    let pool = Arc::new(pool.clone());
    for name in names.iter().take(MAX_MESSAGES_TO_PARSE) {
        let desc = pool.get_message(name).expect("collected message");
        let text = String::from_utf8_lossy(wire);
        let _ = DynamicMessage::from_json_with_pool(desc.clone(), Some(pool.clone()), &text, true);
        let _ = DynamicMessage::from_text_with_pool(desc.clone(), Some(pool.clone()), &text);
        let _ = DynamicMessage::new(desc.clone()).to_json();
        let Ok(message) = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), wire)
        else {
            continue;
        };
        if let Ok(json) = message.to_json() {
            let _ = DynamicMessage::from_json_with_pool(
                desc.clone(),
                Some(pool.clone()),
                &json,
                false,
            );
        }
        if let Ok(text) = message.to_text_with_unknown() {
            let _ = DynamicMessage::from_text_with_pool(desc.clone(), Some(pool.clone()), &text);
        }
        let Ok(bytes) = message.serialize() else {
            continue;
        };
        assert_eq!(bytes.len(), message.serialized_len());
        let again = DynamicMessage::parse_with_pool(desc, Some(pool.clone()), &bytes)
            .expect("re-parsing serialized message must succeed");
        assert_eq!(bytes, again.serialize().expect("serialize again"));
    }
}

pub fn fuzz_descriptors(data: &[u8]) {
    let data = if data.len() > MAX_FUZZ_INPUT_BYTES {
        &data[..MAX_FUZZ_INPUT_BYTES]
    } else {
        data
    };

    // 1. DescriptorPool from raw FileDescriptorSet bytes
    match DescriptorPool::from_file_descriptor_set(data) {
        Ok(pool) => {
            let names = pool.collect_names();
            for name in names.iter().take(MAX_NAMES_TO_EXERCISE) {
                let msg = pool.get_message(name);
                assert!(
                    msg.is_some(),
                    "message from collect_names must be resolvable"
                );
                let with_dot = format!(".{name}");
                let _ = pool.get_message(&with_dot);
            }
            fuzz_messages(&pool, &names, data);
            for enum_name in pool.collect_enum_names().iter().take(MAX_NAMES_TO_EXERCISE) {
                let _ = pool.get_enum(enum_name);
            }
            for svc in pool.collect_services().iter().take(MAX_NAMES_TO_EXERCISE) {
                let _ = pool.get_service(&svc.full_name);
            }
        }
        Err(_err) => {
            // Malformed data safely returns Err without panics or aborts
        }
    }

    // 2. Codegen from raw CodeGeneratorRequest bytes
    match generate_from_code_generator_request(data) {
        Ok(files) => {
            // Bound inspection of generated output to avoid runaway allocations under hostile inputs
            for (filename, content) in files.iter().take(MAX_GENERATED_FILES) {
                assert!(
                    !filename.is_empty(),
                    "generated file name must not be empty"
                );
                let bound = content.len().min(MAX_GENERATED_CONTENT_BYTES);
                let _ = &content[..bound];
            }
        }
        Err(_err) => {
            // Malformed data safely returns Err without panics or aborts
        }
    }
}

fuzz_target!(|data: &[u8]| {
    fuzz_descriptors(data);
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_smoke_descriptors() {
        let empty: &[u8] = b"";
        fuzz_descriptors(empty);

        let random_junk: &[u8] = &[0xff, 0xff, 0x01, 0x02, 0x7f, 0x00];
        fuzz_descriptors(random_junk);

        let differential_fds = include_bytes!("../../tests/fixtures/differential/differential.fds");
        fuzz_descriptors(differential_fds);
    }
}
