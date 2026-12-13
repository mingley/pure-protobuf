// The replay prepends append_reading and its imports from the public guide.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&std::fs::read(
        "extensions.fds",
    )?)?);
    let (host, field) = pool
        .get_extension("third_party_protobuf_rust_test.repeated_i32_extension")
        .unwrap();
    assert_eq!(field.number, 801);
    let mut output = Vec::new();
    for name in std::env::args().skip(1) {
        let wire = std::fs::read(&name)?;
        let mut message = DynamicMessage::parse_with_pool(host.clone(), Some(pool.clone()), &wire)?;
        let before = message.serialize()?;
        assert_eq!(before.len(), message.serialized_len());
        std::fs::write(format!("{name}.before"), &before)?;
        let n = append_reading(&pool, &wire, -7, &mut output)?;
        assert_eq!(n, message.get_repeated(801).unwrap_or_default().len());
        std::fs::write(format!("{name}.after"), &output)?;
        message.clear_extension(801);
        std::fs::write(format!("{name}.clear"), message.serialize()?)?;
    }
    Ok(())
}
