use std::ffi::CStr;
use std::ptr;

use openraid_core::{parity_p, parity_q};
use openraid_ffi::*;

#[repr(align(8))]
struct GeometryStorage([u8; 128]);

#[repr(align(8))]
struct SuperblockStorage([u8; 128]);

fn init_geometry(
    storage: &mut GeometryStorage,
    level: u8,
    members: u16,
    stripe_blocks: u32,
) -> Result<*mut OpenRaidGeometry, i32> {
    let mut handle = ptr::null_mut();
    let status = unsafe {
        openraid_geometry_init(
            storage.0.as_mut_ptr().cast(),
            storage.0.len(),
            level,
            members,
            stripe_blocks,
            &mut handle,
        )
    };
    if status == OPENRAID_OK {
        Ok(handle)
    } else {
        Err(status)
    }
}

fn init_superblock(
    storage: &mut SuperblockStorage,
    geometry: *const OpenRaidGeometry,
    generation: u64,
    copy_id: u16,
    member_uuid_byte: u8,
) -> Result<*mut OpenRaidSuperblock, i32> {
    let array_uuid = [1u8; 16];
    let member_uuid = [member_uuid_byte; 16];
    let fingerprint = [3u8; 32];
    let mut handle = ptr::null_mut();
    let status = unsafe {
        openraid_superblock_init(
            storage.0.as_mut_ptr().cast(),
            storage.0.len(),
            geometry,
            array_uuid.as_ptr(),
            member_uuid.as_ptr(),
            fingerprint.as_ptr(),
            1024,
            generation,
            copy_id,
            &mut handle,
        )
    };
    if status == OPENRAID_OK {
        Ok(handle)
    } else {
        Err(status)
    }
}

#[test]
fn version_storage_and_status_names_are_stable() {
    assert_eq!(openraid_abi_version(), 0x0001_0000);
    assert!(openraid_geometry_storage_size() <= OPENRAID_GEOMETRY_STORAGE_BYTES);
    assert!(openraid_geometry_storage_alignment() <= OPENRAID_GEOMETRY_ALIGNMENT);
    assert!(openraid_superblock_storage_size() <= OPENRAID_SUPERBLOCK_STORAGE_BYTES);
    assert!(openraid_superblock_storage_alignment() <= OPENRAID_SUPERBLOCK_ALIGNMENT);

    let expected = [
        (OPENRAID_OK, "ok"),
        (OPENRAID_ERR_INVALID_ARGUMENT, "invalid_argument"),
        (OPENRAID_ERR_INVALID_GEOMETRY, "invalid_geometry"),
        (OPENRAID_ERR_ARITHMETIC_OVERFLOW, "arithmetic_overflow"),
        (OPENRAID_ERR_OUT_OF_RANGE, "out_of_range"),
        (OPENRAID_ERR_BLOCK_LENGTH, "block_length"),
        (OPENRAID_ERR_TOO_MANY_ERASURES, "too_many_erasures"),
        (OPENRAID_ERR_INVALID_METADATA, "invalid_metadata"),
        (OPENRAID_ERR_BUFFER_TOO_SMALL, "buffer_too_small"),
        (OPENRAID_ERR_UNSUPPORTED, "unsupported"),
        (OPENRAID_ERR_COUNT_MISMATCH, "count_mismatch"),
        (OPENRAID_ERR_COPY_COUNT, "copy_count"),
        (OPENRAID_ERR_MISSING_PARITY, "missing_parity"),
        (OPENRAID_ERR_OUTPUT_LENGTH, "output_length"),
        (OPENRAID_ERR_MISSING_OUTPUT, "missing_output"),
        (OPENRAID_ERR_NO_VALID_COPIES, "no_valid_copies"),
        (OPENRAID_ERR_COPY_SET_CONFLICT, "copy_set_conflict"),
        (OPENRAID_ERR_INTERNAL, "internal"),
    ];
    for (status, name) in expected {
        let actual = unsafe { CStr::from_ptr(openraid_status_name(status)) };
        assert_eq!(actual.to_str().expect("utf8"), name);
    }
    let unknown = unsafe { CStr::from_ptr(openraid_status_name(999)) };
    assert_eq!(unknown.to_str().expect("utf8"), "unknown");
}

#[test]
fn geometry_queries_mapping_and_roles() {
    let mut storage = GeometryStorage([0; 128]);
    let geometry = init_geometry(&mut storage, 4, 4, 2).expect("RAID 5 geometry");

    let mut level = 0u8;
    let mut members = 0u16;
    let mut stripe_blocks = 0u32;
    let mut data_members = 0u16;
    let mut parity_members = 0u8;
    let mut copies = 0u16;
    let mut payload = 0u64;
    let mut stripe_bytes = 0u64;
    let mut usable = 0u64;
    unsafe {
        assert_eq!(openraid_geometry_level(geometry, &mut level), OPENRAID_OK);
        assert_eq!(
            openraid_geometry_members(geometry, &mut members),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_stripe_blocks(geometry, &mut stripe_blocks),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_data_members(geometry, &mut data_members),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_parity_members(geometry, &mut parity_members),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_copies_per_data_block(geometry, &mut copies),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_payload_blocks(geometry, &mut payload),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_stripe_bytes(geometry, &mut stripe_bytes),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_geometry_usable_blocks(geometry, 17, &mut usable),
            OPENRAID_OK
        );
    }
    assert_eq!(
        (
            level,
            members,
            stripe_blocks,
            data_members,
            parity_members,
            copies,
            payload,
            stripe_bytes,
            usable
        ),
        (4, 4, 2, 3, 1, 1, 6, 8192, 48)
    );

    let mut mapping = OpenRaidMapping {
        stripe: 0,
        data_slot: 0,
        block_in_stripe: 0,
    };
    unsafe {
        assert_eq!(
            openraid_geometry_map_lba(geometry, 5, &mut mapping),
            OPENRAID_OK
        );
    }
    assert_eq!(
        mapping,
        OpenRaidMapping {
            stripe: 0,
            data_slot: 2,
            block_in_stripe: 1
        }
    );
    let mut member_block = 0u64;
    unsafe {
        assert_eq!(
            openraid_geometry_member_block(geometry, &mapping, &mut member_block),
            OPENRAID_OK
        );
    }
    assert_eq!(member_block, 1);

    let mut copies_out = [0u16; 4];
    let mut count = 0usize;
    unsafe {
        assert_eq!(
            openraid_geometry_data_copies(geometry, 0, 0, copies_out.as_mut_ptr(), 4, &mut count),
            OPENRAID_OK
        );
    }
    assert_eq!(count, 1);
    assert_eq!(copies_out[0], 1);
    unsafe {
        assert_eq!(
            openraid_geometry_data_copies(geometry, 0, 0, copies_out.as_mut_ptr(), 0, &mut count),
            OPENRAID_ERR_BUFFER_TOO_SMALL
        );
    }

    let mut placement = OpenRaidParityPlacement {
        p_member: 0,
        q_member: 0,
        has_p: 0,
        has_q: 0,
    };
    unsafe {
        assert_eq!(
            openraid_geometry_parity_placement(geometry, 1, &mut placement),
            OPENRAID_OK
        );
    }
    assert_eq!(
        placement,
        OpenRaidParityPlacement {
            p_member: 1,
            q_member: 0,
            has_p: 1,
            has_q: 0
        }
    );

    let mut kind = 0u8;
    let mut slot = 0u16;
    unsafe {
        assert_eq!(
            openraid_geometry_member_role(geometry, 0, 1, &mut kind, &mut slot),
            OPENRAID_OK
        );
    }
    assert_eq!((kind, slot), (OPENRAID_ROLE_DATA, 0));
    unsafe {
        assert_eq!(
            openraid_geometry_member_role(geometry, 0, 0, &mut kind, &mut slot),
            OPENRAID_OK
        );
    }
    assert_eq!((kind, slot), (OPENRAID_ROLE_PARITY_P, 0));
}

#[test]
fn geometry_init_and_queries_reject_bad_arguments() {
    let mut storage = GeometryStorage([0; 128]);
    assert_eq!(
        init_geometry(&mut storage, 4, 2, 2),
        Err(OPENRAID_ERR_INVALID_GEOMETRY)
    );
    assert_eq!(
        init_geometry(&mut storage, 99, 4, 2),
        Err(OPENRAID_ERR_INVALID_GEOMETRY)
    );
    assert_eq!(
        init_geometry(&mut storage, 5, 4, 3),
        Err(OPENRAID_ERR_INVALID_GEOMETRY)
    );
    let mut handle = ptr::null_mut();
    unsafe {
        assert_eq!(
            openraid_geometry_init(ptr::null_mut(), 128, 4, 4, 2, &mut handle),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_geometry_init(storage.0.as_mut_ptr().cast(), 1, 4, 4, 2, &mut handle),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_geometry_init(storage.0.as_mut_ptr().cast(), 128, 4, 4, 2, ptr::null_mut()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }
    #[repr(align(8))]
    struct MisalignedBuffer([u8; 129]);
    let mut misaligned = MisalignedBuffer([0; 129]);
    let misaligned_ptr = unsafe { misaligned.0.as_mut_ptr().add(1) };
    unsafe {
        assert_eq!(
            openraid_geometry_init(misaligned_ptr.cast(), 128, 4, 4, 2, &mut handle),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }
    let geometry = init_geometry(&mut storage, 4, 4, 2).expect("geometry");
    let mut value = 0u64;
    let mut members_out = 0u16;
    unsafe {
        assert_eq!(
            openraid_geometry_usable_blocks(geometry, u64::MAX, &mut value),
            OPENRAID_ERR_ARITHMETIC_OVERFLOW
        );
        assert_eq!(
            openraid_geometry_members(ptr::null(), &mut members_out),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_geometry_members(geometry, ptr::null_mut()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }
}

#[test]
fn parity_generation_and_crc32c_use_caller_buffers() {
    let data: [Vec<u8>; 2] = [b"abcdefgh".to_vec(), b"ABCDEFGH".to_vec()];
    let pointers = [data[0].as_ptr(), data[1].as_ptr()];
    let mut p = [0u8; 8];
    let mut q = [0u8; 8];
    unsafe {
        assert_eq!(
            openraid_parity_p(pointers.as_ptr(), 2, 8, p.as_mut_ptr()),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_parity_q(pointers.as_ptr(), 2, 8, q.as_mut_ptr()),
            OPENRAID_OK
        );
    }
    let refs: [&[u8]; 2] = [&data[0], &data[1]];
    let mut expected_p = [0u8; 8];
    let mut expected_q = [0u8; 8];
    parity_p(&refs, &mut expected_p).expect("P");
    parity_q(&refs, &mut expected_q).expect("Q");
    assert_eq!(p, expected_p);
    assert_eq!(q, expected_q);

    let empty: [u8; 0] = [];
    let empty_pointers = [empty.as_ptr(), empty.as_ptr()];
    unsafe {
        assert_eq!(
            openraid_parity_p(empty_pointers.as_ptr(), 2, 0, ptr::null_mut()),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_parity_q(empty_pointers.as_ptr(), 2, 0, ptr::null_mut()),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_parity_p(ptr::null(), 2, 8, p.as_mut_ptr()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_parity_p(pointers.as_ptr(), 0, 8, p.as_mut_ptr()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_parity_p(pointers.as_ptr(), 2, 8, ptr::null_mut()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        let with_null = [data[0].as_ptr(), ptr::null()];
        assert_eq!(
            openraid_parity_p(with_null.as_ptr(), 2, 8, p.as_mut_ptr()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }

    let mut crc = 0u32;
    unsafe {
        assert_eq!(
            openraid_crc32c(b"123456789".as_ptr(), 9, &mut crc),
            OPENRAID_OK
        );
    }
    assert_eq!(crc, 0xE306_9283);
    unsafe {
        assert_eq!(openraid_crc32c(ptr::null(), 0, &mut crc), OPENRAID_OK);
        assert_eq!(crc, 0);
        assert_eq!(
            openraid_crc32c(ptr::null(), 1, &mut crc),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_crc32c(b"x".as_ptr(), 1, ptr::null_mut()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }
}

#[test]
fn mirror_recovery_uses_caller_buffers() {
    let mut storage = GeometryStorage([0; 128]);
    let geometry = init_geometry(&mut storage, 2, 3, 1).expect("RAID 1 geometry");
    let data = b"mirror-me";
    let copies = [data.as_ptr(), ptr::null(), ptr::null()];
    let mut out = [0u8; 9];
    unsafe {
        assert_eq!(
            openraid_recover_mirror_block(geometry, copies.as_ptr(), 9, out.as_mut_ptr()),
            OPENRAID_OK
        );
    }
    assert_eq!(&out, data);

    let missing = [ptr::null::<u8>(); 3];
    unsafe {
        assert_eq!(
            openraid_recover_mirror_block(geometry, missing.as_ptr(), 9, out.as_mut_ptr()),
            OPENRAID_ERR_TOO_MANY_ERASURES
        );
        assert_eq!(
            openraid_recover_mirror_block(geometry, ptr::null(), 9, out.as_mut_ptr()),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }

    let empty: [u8; 0] = [];
    let empty_copies = [empty.as_ptr(), ptr::null(), ptr::null()];
    unsafe {
        assert_eq!(
            openraid_recover_mirror_block(geometry, empty_copies.as_ptr(), 0, ptr::null_mut()),
            OPENRAID_OK
        );
    }

    let mut raid6_storage = GeometryStorage([0; 128]);
    let raid6 = init_geometry(&mut raid6_storage, 5, 4, 2).expect("RAID 6 geometry");
    unsafe {
        assert_eq!(
            openraid_recover_mirror_block(raid6, copies.as_ptr(), 9, out.as_mut_ptr()),
            OPENRAID_ERR_UNSUPPORTED
        );
    }
}

#[test]
fn parity_recovery_writes_recovered_stripe_to_caller_buffers() {
    let mut storage = GeometryStorage([0; 128]);
    let geometry = init_geometry(&mut storage, 5, 4, 2).expect("RAID 6 geometry");
    let data: [Vec<u8>; 2] = [b"12345678".to_vec(), b"abcdefgh".to_vec()];
    let refs: [&[u8]; 2] = [&data[0], &data[1]];
    let mut p = [0u8; 8];
    let mut q = [0u8; 8];
    parity_p(&refs, &mut p).expect("P");
    parity_q(&refs, &mut q).expect("Q");

    // One missing data block, both parity blocks present.
    let blocks = [ptr::null::<u8>(), data[1].as_ptr()];
    let mut data_out = [0u8; 16];
    let mut p_out = [0u8; 8];
    let mut q_out = [0u8; 8];
    unsafe {
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                blocks.as_ptr(),
                p.as_ptr(),
                q.as_ptr(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_OK
        );
    }
    assert_eq!(&data_out[..8], &data[0][..]);
    assert_eq!(&data_out[8..], &data[1][..]);
    assert_eq!(p_out, p);
    assert_eq!(q_out, q);

    // Both data blocks missing, recovered from P and Q.
    let missing = [ptr::null::<u8>(), ptr::null::<u8>()];
    let mut data_out = [0u8; 16];
    let mut p_out = [0u8; 8];
    let mut q_out = [0u8; 8];
    unsafe {
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                missing.as_ptr(),
                p.as_ptr(),
                q.as_ptr(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_OK
        );
    }
    assert_eq!(&data_out[..8], &data[0][..]);
    assert_eq!(&data_out[8..], &data[1][..]);

    // One missing data block with P missing: recover through Q.
    let blocks = [ptr::null::<u8>(), data[1].as_ptr()];
    let mut data_out = [0u8; 16];
    let mut p_out = [0u8; 8];
    let mut q_out = [0u8; 8];
    unsafe {
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                blocks.as_ptr(),
                ptr::null(),
                q.as_ptr(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_OK
        );
    }
    assert_eq!(&data_out[..8], &data[0][..]);

    // Argument and output errors.
    unsafe {
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                blocks.as_ptr(),
                p.as_ptr(),
                q.as_ptr(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                ptr::null_mut(),
            ),
            OPENRAID_ERR_MISSING_OUTPUT
        );
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                ptr::null(),
                p.as_ptr(),
                q.as_ptr(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
        assert_eq!(
            openraid_recover_parity_stripe(
                geometry,
                missing.as_ptr(),
                ptr::null(),
                ptr::null(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_ERR_TOO_MANY_ERASURES
        );
    }

    let mut raid5_storage = GeometryStorage([0; 128]);
    let raid5 = init_geometry(&mut raid5_storage, 4, 4, 2).expect("RAID 5 geometry");
    let three = [
        b"12345678".as_ptr(),
        b"abcdefgh".as_ptr(),
        b"zzzzzzzz".as_ptr(),
    ];
    let mut data_out = [0u8; 24];
    unsafe {
        assert_eq!(
            openraid_recover_parity_stripe(
                raid5,
                three.as_ptr(),
                p.as_ptr(),
                ptr::null(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                q_out.as_mut_ptr(),
            ),
            OPENRAID_ERR_UNSUPPORTED
        );
        assert_eq!(
            openraid_recover_parity_stripe(
                raid5,
                three.as_ptr(),
                p.as_ptr(),
                ptr::null(),
                8,
                data_out.as_mut_ptr(),
                p_out.as_mut_ptr(),
                ptr::null_mut(),
            ),
            OPENRAID_OK
        );
    }
    assert_eq!(&data_out[..8], b"12345678");
}

#[test]
fn superblock_round_trip_and_copy_selection() {
    let mut geometry_storage = GeometryStorage([0; 128]);
    let geometry = init_geometry(&mut geometry_storage, 4, 4, 2).expect("RAID 5 geometry");

    let mut storage = SuperblockStorage([0; 128]);
    let superblock = init_superblock(&mut storage, geometry, 7, 2, 0x22).expect("superblock init");
    let mut block = [0u8; 4096];
    unsafe {
        assert_eq!(
            openraid_superblock_encode(superblock, block.as_mut_ptr(), 4096),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_superblock_encode(superblock, block.as_mut_ptr(), 100),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }

    let mut decoded_storage = SuperblockStorage([0; 128]);
    let mut decoded = ptr::null_mut();
    unsafe {
        assert_eq!(
            openraid_superblock_decode(
                decoded_storage.0.as_mut_ptr().cast(),
                128,
                block.as_ptr(),
                4096,
                &mut decoded,
            ),
            OPENRAID_OK
        );
    }
    let mut info = OpenRaidSuperblockInfo {
        generation: 0,
        flags: 0,
        copy_id: 0,
        level: 0,
        parity_members: 0,
        members: 0,
        data_members: 0,
        reserved0: 0,
        stripe_blocks: 0,
        member_blocks: 0,
        data_start_block: 0,
        data_end_block: 0,
        array_uuid: [0; 16],
        member_uuid: [0; 16],
        device_fingerprint: [0; 32],
    };
    unsafe {
        assert_eq!(
            openraid_superblock_get_info(decoded, &mut info),
            OPENRAID_OK
        );
    }
    assert_eq!(info.generation, 7);
    assert_eq!(info.copy_id, 2);
    assert_eq!(info.level, 4);
    assert_eq!(info.parity_members, 1);
    assert_eq!(info.members, 4);
    assert_eq!(info.data_members, 3);
    assert_eq!(info.stripe_blocks, 2);
    assert_eq!(info.member_blocks, 1024);
    assert_eq!(info.data_start_block, 16);
    assert_eq!(info.data_end_block, 1008);
    assert_eq!(info.array_uuid, [1u8; 16]);
    assert_eq!(info.member_uuid, [0x22u8; 16]);
    assert_eq!(info.device_fingerprint, [3u8; 32]);

    let mut invalid = [0u8; 4096];
    invalid[0] = b'X';
    unsafe {
        assert_eq!(
            openraid_superblock_decode(
                decoded_storage.0.as_mut_ptr().cast(),
                128,
                invalid.as_ptr(),
                4096,
                &mut decoded,
            ),
            OPENRAID_ERR_INVALID_METADATA
        );
        assert_eq!(
            openraid_superblock_decode(
                decoded_storage.0.as_mut_ptr().cast(),
                128,
                block.as_ptr(),
                10,
                &mut decoded,
            ),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }

    // Build four physical copies: older head copies and newer tail copies.
    let mut storages = [
        SuperblockStorage([0; 128]),
        SuperblockStorage([0; 128]),
        SuperblockStorage([0; 128]),
        SuperblockStorage([0; 128]),
    ];
    let mut blocks = [[0u8; 4096]; 4];
    for (copy_id, (storage, block)) in storages.iter_mut().zip(blocks.iter_mut()).enumerate() {
        let generation = if copy_id < 2 { 4 } else { 5 };
        let handle =
            init_superblock(storage, geometry, generation, copy_id as u16, 0x22).expect("copy");
        unsafe {
            assert_eq!(
                openraid_superblock_encode(handle, block.as_mut_ptr(), 4096),
                OPENRAID_OK
            );
        }
    }
    let mut selected = [0u8; 4096];
    let mut valid_mask = 0u8;
    unsafe {
        assert_eq!(
            openraid_select_superblock(
                blocks[0].as_ptr(),
                blocks[1].as_ptr(),
                blocks[2].as_ptr(),
                blocks[3].as_ptr(),
                selected.as_mut_ptr(),
                4096,
                &mut valid_mask,
            ),
            OPENRAID_OK
        );
    }
    assert_eq!(valid_mask, 0b1111);
    let mut selection_storage = SuperblockStorage([0; 128]);
    let mut selection_handle = ptr::null_mut();
    unsafe {
        assert_eq!(
            openraid_superblock_decode(
                selection_storage.0.as_mut_ptr().cast(),
                128,
                selected.as_ptr(),
                4096,
                &mut selection_handle,
            ),
            OPENRAID_OK
        );
        assert_eq!(
            openraid_superblock_get_info(selection_handle, &mut info),
            OPENRAID_OK
        );
    }
    assert_eq!(info.generation, 5);
    assert_eq!(info.copy_id, 2);

    let duplicate = blocks;
    unsafe {
        assert_eq!(
            openraid_select_superblock(
                duplicate[0].as_ptr(),
                duplicate[0].as_ptr(),
                duplicate[2].as_ptr(),
                duplicate[3].as_ptr(),
                selected.as_mut_ptr(),
                4096,
                &mut valid_mask,
            ),
            OPENRAID_ERR_COPY_SET_CONFLICT
        );
        assert_eq!(
            openraid_select_superblock(
                invalid.as_ptr(),
                invalid.as_ptr(),
                invalid.as_ptr(),
                invalid.as_ptr(),
                selected.as_mut_ptr(),
                4096,
                &mut valid_mask,
            ),
            OPENRAID_ERR_NO_VALID_COPIES
        );
    }
}

#[test]
fn superblock_init_rejects_invalid_inputs() {
    let mut geometry_storage = GeometryStorage([0; 128]);
    let geometry = init_geometry(&mut geometry_storage, 4, 4, 2).expect("geometry");
    let mut storage = SuperblockStorage([0; 128]);
    let mut handle = ptr::null_mut();
    let array_uuid = [1u8; 16];
    let zero_uuid = [0u8; 16];
    let fingerprint = [3u8; 32];
    let zero_fingerprint = [0u8; 32];
    unsafe {
        assert_eq!(
            openraid_superblock_init(
                storage.0.as_mut_ptr().cast(),
                128,
                geometry,
                zero_uuid.as_ptr(),
                array_uuid.as_ptr(),
                fingerprint.as_ptr(),
                1024,
                1,
                0,
                &mut handle,
            ),
            OPENRAID_ERR_INVALID_METADATA
        );
        assert_eq!(
            openraid_superblock_init(
                storage.0.as_mut_ptr().cast(),
                128,
                geometry,
                array_uuid.as_ptr(),
                array_uuid.as_ptr(),
                zero_fingerprint.as_ptr(),
                1024,
                1,
                0,
                &mut handle,
            ),
            OPENRAID_ERR_INVALID_METADATA
        );
        assert_eq!(
            openraid_superblock_init(
                storage.0.as_mut_ptr().cast(),
                128,
                geometry,
                array_uuid.as_ptr(),
                array_uuid.as_ptr(),
                fingerprint.as_ptr(),
                63,
                1,
                0,
                &mut handle,
            ),
            OPENRAID_ERR_INVALID_METADATA
        );
        assert_eq!(
            openraid_superblock_init(
                storage.0.as_mut_ptr().cast(),
                128,
                geometry,
                array_uuid.as_ptr(),
                array_uuid.as_ptr(),
                fingerprint.as_ptr(),
                1024,
                0,
                0,
                &mut handle,
            ),
            OPENRAID_ERR_INVALID_METADATA
        );
        assert_eq!(
            openraid_superblock_init(
                storage.0.as_mut_ptr().cast(),
                128,
                ptr::null(),
                array_uuid.as_ptr(),
                array_uuid.as_ptr(),
                fingerprint.as_ptr(),
                1024,
                1,
                0,
                &mut handle,
            ),
            OPENRAID_ERR_INVALID_ARGUMENT
        );
    }
}
