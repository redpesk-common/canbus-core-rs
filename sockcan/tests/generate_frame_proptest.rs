use proptest::prelude::*;
use sockcan::prelude::{generate_frame, CanAnyFrame};

const CAN_SFF_MASK: u32 = 0x7FF;
const CAN_EFF_MASK: u32 = 0x1FFF_FFFF;

/// Test helper mirroring the *logical* ID view:
/// what we consider the "pure" identifier (no protocol flag).
fn normalize_can_id_for_api(id: u32) -> u32 {
    if id <= CAN_SFF_MASK {
        id & CAN_SFF_MASK
    } else {
        id & CAN_EFF_MASK
    }
}

proptest! {
    /// For any CAN id and payload length in 0..80:
    ///
    /// - len <= 8:
    ///     * generate_frame() must succeed
    ///     * result must be a classical CAN frame (RawStd)
    ///
    /// - 9 <= len <= 64:
    ///     * generate_frame() must succeed
    ///     * result must be a CAN FD frame (RawFd)
    ///
    /// - len >= 65:
    ///     * generate_frame() must fail (Err)
    #[test]
    fn generate_frame_respects_length_contract(
        id in any::<u32>(),
        len in 0usize..80,
    ) {
        let payload = vec![0u8; len];
        let res = generate_frame(id, &payload[..]);

        match len {
            0..=8 => {
                let frame = res.expect("payload <= 8 bytes must never fail");
                // Check the variant and some basic invariants
                match frame {
                    CanAnyFrame::RawStd(raw) => {
                        // Length must match the payload size
                        let dlc = raw.get_len() as usize;
                        assert_eq!(dlc, len, "classic DLC must match payload length");

                        // ID must be normalized
                        let expected_id = normalize_can_id_for_api(id);
                        assert_eq!(
                            raw.get_id(),
                            expected_id,
                            "classic CAN ID must be normalized as seen by the public API"
                        );
                    }
                    _ => panic!("payload <= 8 bytes must produce a RawStd frame"),
                }
            }

            9..=64 => {
                let frame = res.expect("payload 9..=64 bytes must never fail");
                match frame {
                    CanAnyFrame::RawFd(raw_fd) => {
                        // Length must match the payload size
                        let fd_len = raw_fd.get_len() as usize;
                        assert_eq!(fd_len, len, "FD length must match payload length");

                        // FD get_id() returns the raw kernel id (with protocol flags).
                        // We mask it to compare only the pure identifier bits.
                        let raw_id = raw_fd.get_id();
                        let logical_id = raw_id & CAN_EFF_MASK;
                        let expected_id = normalize_can_id_for_api(id);

                        assert_eq!(
                            logical_id,
                            expected_id,
                            "FD CAN ID lower 29 bits must match the logical identifier as seen by the public API"
                        );
                    }
                    _ => panic!("payload 9..=64 bytes must produce a RawFd frame"),
                }
            }


            _ => {
                // len >= 65
                assert!(
                    res.is_err(),
                    "payload > 64 bytes must always yield an error"
                );
            }
        }
    }
}
