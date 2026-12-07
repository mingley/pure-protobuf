fn encode_metadata(out: &mut Vec<u8>, metadata: &[(String, Vec<u8>)]) {
    if metadata.is_empty() {
        return;
    }
    // Metadata, Metadata.entry, and both fields within MetadataEntry have
    // one-byte tags. Empty key/value scalars are omitted, but each entry
    // remains a present submessage even when both are empty.
    fn delimited_len(len: usize) -> usize {
        1 + pbrs::rt::varint_len(len as u64) as usize + len
    }
    fn scalar_len(len: usize) -> usize {
        if len == 0 { 0 } else { delimited_len(len) }
    }
    let entry_len = |key: &str, value: &[u8]| scalar_len(key.len()) + scalar_len(value.len());
    let metadata_len = metadata
        .iter()
        .map(|(key, value)| delimited_len(entry_len(key, value)))
        .sum();
    out.reserve(delimited_len(metadata_len));
    tag(out, 1, 2);
    varint(out, metadata_len as u64);
    for (key, value) in metadata {
        tag(out, 1, 2);
        varint(out, entry_len(key, value) as u64);
        string_field(out, 1, key);
        bytes_field(out, 2, value);
    }
}
