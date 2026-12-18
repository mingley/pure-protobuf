//! Five-byte gRPC message prefix.

#[inline]
pub(crate) fn write_uncompressed(head: &mut bytes::BytesMut, len: u32) {
    let [a, b, c, d] = len.to_be_bytes();
    head.extend_from_slice(&[0, a, b, c, d]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn prefix_initializes_exactly_five_bytes_with_and_without_spare_capacity() {
        for offset in 0..8 {
            for spare in [0, 4, 5, 16] {
                for len in [0_u32, 1, 255, 65536, u32::MAX] {
                    let mut head = bytes::BytesMut::with_capacity(offset + spare);
                    head.extend_from_slice(&vec![0xab; offset]);
                    let mut expected = head.to_vec();
                    expected.push(0);
                    expected.extend_from_slice(&len.to_be_bytes());
                    super::write_uncompressed(&mut head, len);
                    assert_eq!(head.as_ref(), expected.as_slice());
                }
            }
        }
    }
}
