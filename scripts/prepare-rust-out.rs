//! Small standalone driver for the ABI survey and kernel comparisons.
#[path = "../src/codegen/rust_out.rs"]
mod rust_out;

fn main() -> std::io::Result<()> {
    for dir in std::env::args_os().skip(1) {
        rust_out::prepare_rust_out(dir)?;
    }
    Ok(())
}
