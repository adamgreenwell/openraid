use std::fs;
use std::path::PathBuf;

use openraid_core::{
    COPY_PUBLISH_ORDER, DATA_START_BLOCK, FormatError, Geometry, GeometryError, RaidLevel,
    Superblock, copy_block, crc32c,
};
use serde_json::Value;

fn load_vectors(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors")
        .join(name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", path.display()))
}

fn decode_hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "hex string has odd length");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex byte"))
        .collect()
}

fn decode_hex_value(value: &Value) -> Vec<u8> {
    decode_hex(value.as_str().expect("hex string"))
}

fn level(value: &Value) -> RaidLevel {
    RaidLevel::from_name(value["level"].as_str().expect("level")).expect("known level")
}

fn geometry(value: &Value) -> Geometry {
    Geometry::new(
        level(value),
        value["members"].as_u64().expect("members") as u16,
        value["stripe_blocks"].as_u64().expect("stripe_blocks") as u32,
    )
    .expect("valid geometry")
}

fn array<const N: usize>(value: &Value) -> [u8; N] {
    decode_hex_value(value)
        .try_into()
        .unwrap_or_else(|bytes: Vec<u8>| panic!("expected {N} bytes, got {}", bytes.len()))
}

#[test]
fn superblock_vectors_encode_and_decode() {
    for vector in load_vectors("odf_superblock_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let member_blocks = vector["member_blocks"].as_u64().expect("member_blocks");
        let generation = vector["generation"].as_u64().expect("generation");
        let copy_id = vector["copy_id"].as_u64().expect("copy_id") as u16;
        let array_uuid: [u8; 16] = array(&vector["array_uuid"]);
        let member_uuid: [u8; 16] = array(&vector["member_uuid"]);
        let fingerprint: [u8; 32] = array(&vector["device_fingerprint"]);
        let expected = decode_hex_value(&vector["block_hex"]);

        let superblock = Superblock::new(
            geometry,
            array_uuid,
            member_uuid,
            fingerprint,
            member_blocks,
            generation,
            copy_id,
        )
        .unwrap_or_else(|error| panic!("{name}: construction failed: {error:?}"));
        let encoded = superblock
            .encode()
            .unwrap_or_else(|error| panic!("{name}: encode failed: {error:?}"));
        assert_eq!(
            encoded.as_slice(),
            expected.as_slice(),
            "{name}: encoded bytes"
        );

        let decoded =
            Superblock::decode(&expected).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(decoded, superblock, "{name}: decoded value");
        assert_eq!(
            decoded.data_start_block, DATA_START_BLOCK,
            "{name}: data start"
        );
        assert_eq!(
            decoded.data_end_block,
            member_blocks - 16,
            "{name}: data end"
        );
        assert_eq!(
            decoded.data_blocks(),
            member_blocks - 32,
            "{name}: data blocks"
        );
        assert_eq!(
            decoded.usable_blocks().expect("usable blocks"),
            geometry
                .usable_blocks(member_blocks - 32)
                .expect("geometry capacity"),
            "{name}: usable capacity"
        );
        assert_eq!(
            copy_block(copy_id as u8, member_blocks).expect("copy block"),
            match copy_id {
                0 => 0,
                1 => 1,
                2 => member_blocks - 2,
                3 => member_blocks - 1,
                _ => unreachable!(),
            },
            "{name}: copy placement"
        );
    }
}

#[test]
fn corrupt_superblock_vectors_are_rejected() {
    for vector in load_vectors("odf_corrupt_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let block = decode_hex_value(&vector["block_hex"]);
        let expected = vector["expected_error"].as_str().expect("expected_error");
        let actual = Superblock::decode(&block).expect_err("corrupt block must fail");
        let matches = match expected {
            "InvalidLength" => actual == FormatError::InvalidLength,
            "InvalidMagic" => actual == FormatError::InvalidMagic,
            "UnsupportedVersion" => actual == FormatError::UnsupportedVersion,
            "UnsupportedHeaderSize" => actual == FormatError::UnsupportedHeaderSize,
            "ChecksumMismatch" => actual == FormatError::ChecksumMismatch,
            "UnsupportedBlockSize" => actual == FormatError::UnsupportedBlockSize,
            "InvalidRaidLevel" => actual == FormatError::InvalidRaidLevel,
            "Geometry(NotEnoughMembers)" => {
                actual == FormatError::Geometry(GeometryError::NotEnoughMembers)
            }
            "GeometryFieldMismatch" => actual == FormatError::GeometryFieldMismatch,
            "UnsupportedFlags" => actual == FormatError::UnsupportedFlags,
            "InvalidGeneration" => actual == FormatError::InvalidGeneration,
            "InvalidCopyId" => actual == FormatError::InvalidCopyId,
            "ZeroUuid" => actual == FormatError::ZeroUuid,
            "ZeroFingerprint" => actual == FormatError::ZeroFingerprint,
            "InvalidMemberBlocks" => actual == FormatError::InvalidMemberBlocks,
            "InvalidDataBounds" => actual == FormatError::InvalidDataBounds,
            "NonZeroReserved" => actual == FormatError::NonZeroReserved,
            other => panic!("{name}: unknown expected error {other}"),
        };
        assert!(matches, "{name}: expected {expected}, got {actual:?}");
    }
}

#[test]
fn copy_placement_and_publication_order_are_fixed() {
    assert_eq!(COPY_PUBLISH_ORDER, [3, 2, 1, 0]);
    assert_eq!(copy_block(0, 64).unwrap(), 0);
    assert_eq!(copy_block(1, 64).unwrap(), 1);
    assert_eq!(copy_block(2, 64).unwrap(), 62);
    assert_eq!(copy_block(3, 64).unwrap(), 63);
    assert_eq!(copy_block(4, 64), Err(FormatError::InvalidCopyId));
    assert_eq!(copy_block(0, 63), Err(FormatError::InvalidMemberBlocks));
}

#[test]
fn superblock_constructor_rejects_unsafe_inputs() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 16).expect("valid geometry");
    let uuid = [1u8; 16];
    let fingerprint = [2u8; 32];
    assert_eq!(
        Superblock::new(geometry, uuid, uuid, fingerprint, 1_000, 0, 0),
        Err(FormatError::InvalidGeneration)
    );
    assert_eq!(
        Superblock::new(geometry, uuid, uuid, fingerprint, 1_000, 1, 4),
        Err(FormatError::InvalidCopyId)
    );
    assert_eq!(
        Superblock::new(geometry, [0u8; 16], uuid, fingerprint, 1_000, 1, 0),
        Err(FormatError::ZeroUuid)
    );
    assert_eq!(
        Superblock::new(geometry, uuid, uuid, [0u8; 32], 1_000, 1, 0),
        Err(FormatError::ZeroFingerprint)
    );
    assert_eq!(
        Superblock::new(geometry, uuid, uuid, fingerprint, 63, 1, 0),
        Err(FormatError::InvalidMemberBlocks)
    );
    let too_large_stripe = Geometry::new(RaidLevel::Raid5, 4, 64).expect("valid geometry");
    assert_eq!(
        Superblock::new(too_large_stripe, uuid, uuid, fingerprint, 64, 1, 0),
        Err(FormatError::InvalidMemberBlocks)
    );
}

#[test]
fn crc32c_check_value_and_reserved_region_are_checked() {
    assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 16).expect("valid geometry");
    let superblock = Superblock::new(geometry, [1u8; 16], [2u8; 16], [3u8; 32], 1_000, 1, 0)
        .expect("valid superblock");
    let mut block = superblock.encode().expect("encode");
    let checksum_index = block.len() - 4;
    let expected = crc32c(&block[..checksum_index]);
    assert_eq!(
        u32::from_le_bytes(block[checksum_index..].try_into().unwrap()),
        expected
    );
    block[200] = 1;
    let checksum = crc32c(&block[..checksum_index]);
    block[checksum_index..].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(
        Superblock::decode(&block),
        Err(FormatError::NonZeroReserved)
    );
}
