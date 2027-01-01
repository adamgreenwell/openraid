#![no_main]

use libfuzzer_sys::fuzz_target;
use openraid_core::{SUPERBLOCK_SIZE, Superblock, crc32c};

// Field-level fuzzing of the ODF superblock validator. Input bytes become the
// first 4092 bytes of a block and the checksum is recomputed, so mutations get
// past the checksum gate and exercise geometry, bounds, flags, and reserved
// region validation.
fuzz_target!(|data: &[u8]| {
    let mut block = [0u8; SUPERBLOCK_SIZE];
    let used = data.len().min(SUPERBLOCK_SIZE - 4);
    block[..used].copy_from_slice(&data[..used]);
    let checksum = crc32c(&block[..SUPERBLOCK_SIZE - 4]);
    block[SUPERBLOCK_SIZE - 4..].copy_from_slice(&checksum.to_le_bytes());
    if let Ok(value) = Superblock::decode(&block) {
        let encoded = value.encode().expect("accepted superblock must re-encode");
        assert_eq!(
            &encoded[..],
            &block[..],
            "decoder accepted a non-canonical superblock"
        );
    }
});
