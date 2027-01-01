#![no_main]

use libfuzzer_sys::fuzz_target;
use openraid_core::{SUPERBLOCK_SIZE, Superblock};

// Raw byte fuzzing of the ODF superblock decoder. Every length other than a
// full superblock must be rejected. An accepted block must encode back to the
// exact same bytes, because ODF v1 is a canonical encoding.
fuzz_target!(|data: &[u8]| {
    match Superblock::decode(data) {
        Ok(block) => {
            assert_eq!(data.len(), SUPERBLOCK_SIZE);
            let encoded = block.encode().expect("accepted superblock must re-encode");
            assert_eq!(
                &encoded[..],
                data,
                "decoder accepted a non-canonical superblock"
            );
        }
        Err(_) => {}
    }
});
