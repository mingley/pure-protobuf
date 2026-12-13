// Read the original wire order, then write a fresh instance in field order.
mod pb {
    include!("rust/test/extensions.rs");
}

use pb::TestExtensions;
use pb::extensions::{F32_EXTENSION, F64_EXTENSION};
use pbrs::{Parse, Serialize};
use std::io::{Read, Write};

fn main() {
    let mut wire = Vec::new();
    std::io::stdin().read_to_end(&mut wire).unwrap();
    let message = TestExtensions::parse(&wire).unwrap();
    assert!(message.has_extension(&F32_EXTENSION));
    assert!(message.has_extension(&F64_EXTENSION));
    assert_eq!(message.serialize().unwrap(), wire);

    let mut copy = TestExtensions::new();
    copy.set_extension(&F32_EXTENSION, message.get_extension(&F32_EXTENSION));
    copy.set_extension(&F64_EXTENSION, message.get_extension(&F64_EXTENSION));
    std::io::stdout()
        .write_all(&copy.serialize().unwrap())
        .unwrap();
}
