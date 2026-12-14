//! Run as a scratch integration test with default pbrs features.
use pbrs::gencode::TestAllTypesProto3;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};
use std::sync::Arc;

#[test]
fn shared_input_after_empty_run() {
    for len in [1024, 1025, 65536] {
        for with_value in [false, true] {
            // Fill the rest with occurrences of a scalar that cannot retain input.
            let mut wire = vec![0xda, 4, 0];
            if with_value {
                wire.extend([0xda, 4, 1, 7]);
            }
            let rest = len - wire.len();
            if rest % 2 != 0 {
                wire.extend([8, 128, 1]);
            }
            wire.extend([8, 1].repeat((len - wire.len()) / 2));
            assert_eq!(wire.len(), len);
            let owner: Arc<[u8]> = wire.into();
            let weak = Arc::downgrade(&owner);
            let value = TestAllTypesProto3::parse_bytes(Bytes::from_owner(owner)).unwrap();
            let retained = with_value && len == 1024;
            assert_eq!(weak.upgrade().is_some(), retained);
            let mut copy = value.clone();
            drop(value);
            assert_eq!(copy.optional_int32(), 1);
            assert!(copy.packed_int32().iter().eq(with_value.then_some(7)));
            let mut encoded = vec![8, 1];
            if with_value {
                encoded.extend([0xda, 4, 1, 7]);
            }
            assert_eq!(copy.serialize().unwrap(), encoded);
            assert_eq!(weak.upgrade().is_some(), retained);
            copy.packed_int32_mut().push(9);
            assert!(weak.upgrade().is_none());
        }
    }
}
