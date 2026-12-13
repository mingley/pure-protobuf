// Read a peer's wire, then construct a fresh message from the selected values.
mod pb {
    include!("integer_extensions.rs");
}

use pb::{Sample, extensions::*};
use pbrs::{Parse, Serialize};
use std::io::{Read, Write};

fn main() {
    let mut wire = Vec::new();
    std::io::stdin().read_to_end(&mut wire).unwrap();
    let mut message = Sample::parse(&wire).unwrap();
    assert_eq!(message.serialize().unwrap(), wire);
    if std::env::args().nth(1).as_deref() == Some("edit") {
        assert_eq!(message.get_extension(&DELTA), -1);
        assert_eq!(message.get_extension(&MASK), 2);
        message.set_extension(&DELTA, -3);
        message.clear_extension(&MASK);
        std::io::stdout()
            .write_all(&message.serialize().unwrap())
            .unwrap();
        return;
    }
    let mut fresh = Sample::new();
    macro_rules! copy {
        ($($id:ident),*) => {$(
            let value = message.get_extension(&$id);
            if message.has_extension(&$id) {
                fresh.set_extension(&$id, value);
            } else {
                assert_eq!(value, $id.default_value());
            }
        )*};
    }
    copy!(DELTA, OFFSET, MASK, BITS, ERROR, SHIFT);
    std::io::stdout()
        .write_all(&fresh.serialize().unwrap())
        .unwrap();
}
