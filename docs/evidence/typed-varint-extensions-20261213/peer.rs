// Feed Google-encoded messages through the actual plugin's generated bindings.
mod pb {
    include!("rust/test/extensions.rs");
}

use pb::TestExtensions;
use pb::extensions::{BOOL_EXTENSION, I32_EXTENSION, I64_EXTENSION, U32_EXTENSION, U64_EXTENSION};
use pbrs::{Parse, Serialize};
use std::io::{Read, Write};

fn main() {
    let mut wire = Vec::new();
    std::io::stdin().read_to_end(&mut wire).unwrap();
    let mut message = TestExtensions::parse(&wire).unwrap();
    assert_eq!(message.get_extension(&I32_EXTENSION), -1);
    assert_eq!(message.get_extension(&I64_EXTENSION), i64::MIN);
    assert_eq!(message.get_extension(&U32_EXTENSION), u32::MAX);
    assert_eq!(message.get_extension(&U64_EXTENSION), u64::MAX);
    assert!(message.get_extension(&BOOL_EXTENSION));
    assert_eq!(message.serialize().unwrap(), wire);

    message.clear_extension(&I32_EXTENSION);
    message.set_extension(&I64_EXTENSION, 0);
    message.set_extension(&U32_EXTENSION, 0);
    message.set_extension(&U64_EXTENSION, 0);
    message.set_extension(&BOOL_EXTENSION, false);
    std::io::stdout()
        .write_all(&message.serialize().unwrap())
        .unwrap();
}
