//! Local wire peer for upb.py. Read one message, change marker 4, and forward it.
use std::io::{self, Read, Write};
use std::sync::Arc;

use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let fds = std::fs::read(args.next().ok_or("expected descriptor set path")?)?;
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&fds)?);
    let desc = pool
        .get_message("cg14.reference.Cases")
        .ok_or("missing Cases")?;
    let mut wire = Vec::new();
    io::stdin().read_to_end(&mut wire)?;
    let mut message = match args.next().as_deref() {
        Some("pool") => DynamicMessage::parse_with_pool(desc, Some(pool), &wire)?,
        Some("descriptor") => DynamicMessage::parse_with(desc, &wire)?,
        _ => return Err("expected pool or descriptor".into()),
    };
    message.set(4, Value::Uint32(42));
    io::stdout().lock().write_all(&message.serialize()?)?;
    Ok(())
}
