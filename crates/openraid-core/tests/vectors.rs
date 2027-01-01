use std::fs;
use std::path::PathBuf;

use openraid_core::{CodeError, Geometry, MemberRole, RaidLevel, parity_p, parity_q};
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

fn level(value: &Value) -> RaidLevel {
    let name = value["level"].as_str().expect("level string");
    RaidLevel::from_name(name).unwrap_or_else(|| panic!("unknown level {name}"))
}

fn geometry(value: &Value) -> Geometry {
    Geometry::new(
        level(value),
        value["members"].as_u64().expect("members") as u16,
        value["stripe_blocks"].as_u64().expect("stripe_blocks") as u32,
    )
    .expect("valid vector geometry")
}

fn optional_u16(value: &Value) -> Option<u16> {
    value.as_u64().map(|number| number as u16)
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

fn encode_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        write!(&mut text, "{byte:02x}").expect("write to string");
    }
    text
}

fn block_references(blocks: &[Vec<u8>]) -> Vec<&[u8]> {
    blocks.iter().map(|block| block.as_slice()).collect()
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn mapping_vectors_match_oracle() {
    for vector in load_vectors("mapping_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let lba = vector["lba"].as_u64().expect("lba");
        let expected_stripe = vector["stripe"].as_u64().expect("stripe");
        let expected_slot = vector["data_slot"].as_u64().expect("data_slot") as u16;
        let expected_block = vector["block_in_stripe"].as_u64().expect("block_in_stripe") as u32;

        let mapping = geometry.map_lba(lba).expect("mapping");
        assert_eq!(mapping.stripe, expected_stripe, "{name}: stripe");
        assert_eq!(mapping.data_slot, expected_slot, "{name}: data slot");
        assert_eq!(
            mapping.block_in_stripe, expected_block,
            "{name}: block in stripe"
        );

        let expected_copies: Vec<u16> = vector["copies"]
            .as_array()
            .expect("copies array")
            .iter()
            .map(|copy| copy.as_u64().expect("copy number") as u16)
            .collect();
        let mut copies = [0u16; 255];
        let copy_count = geometry
            .data_copies(mapping.stripe, mapping.data_slot, &mut copies)
            .expect("data copies");
        assert_eq!(
            &copies[..copy_count],
            expected_copies.as_slice(),
            "{name}: copies"
        );

        let placement = geometry.parity_placement(mapping.stripe);
        assert_eq!(
            placement.p,
            optional_u16(&vector["p_member"]),
            "{name}: P member"
        );
        assert_eq!(
            placement.q,
            optional_u16(&vector["q_member"]),
            "{name}: Q member"
        );
        assert_eq!(
            geometry.member_block(&mapping).expect("member block"),
            vector["block_on_member"].as_u64().expect("block_on_member"),
            "{name}: member block"
        );

        let expected_roles = vector["roles"].as_array().expect("roles array");
        assert_eq!(
            expected_roles.len(),
            usize::from(geometry.members()),
            "{name}: role count"
        );
        for (member, expected) in expected_roles.iter().enumerate() {
            let expected = expected.as_str().expect("role string");
            let actual = geometry
                .member_role(mapping.stripe, member as u16)
                .expect("member role");
            let matches = match expected {
                "p" => actual == MemberRole::ParityP,
                "q" => actual == MemberRole::ParityQ,
                other => other
                    .strip_prefix("data:")
                    .and_then(|slot| slot.parse::<u16>().ok())
                    .is_some_and(|slot| actual == MemberRole::Data(slot)),
            };
            assert!(matches, "{name}: member {member} role");
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn capacity_vectors_match_oracle() {
    for vector in load_vectors("capacity_vectors.json") {
        let geometry = geometry(&vector);
        let member_blocks = vector["member_blocks"].as_u64().expect("member_blocks");
        let expected = vector["expected_usable_blocks"]
            .as_u64()
            .expect("expected usable blocks");
        assert_eq!(
            geometry
                .usable_blocks(member_blocks)
                .expect("usable blocks"),
            expected,
            "{}",
            vector["name"].as_str().unwrap_or("<unnamed>")
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn parity_vectors_match_oracle() {
    for vector in load_vectors("parity_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let data: Vec<Vec<u8>> = vector["data"]
            .as_array()
            .expect("data array")
            .iter()
            .map(decode_hex_value)
            .collect();
        let references = block_references(&data);
        let width = vector["block_bytes"].as_u64().expect("block_bytes") as usize;

        let mut p = vec![0u8; width];
        parity_p(&references, &mut p).expect("P parity");
        assert_eq!(
            encode_hex(&p),
            vector["p"].as_str().expect("P hex"),
            "{name}: P"
        );

        if let Some(expected_q) = vector["q"].as_str() {
            let mut q = vec![0u8; width];
            parity_q(&references, &mut q).expect("Q parity");
            assert_eq!(encode_hex(&q), expected_q, "{name}: Q");
        } else {
            assert_eq!(geometry.parity_members(), 1, "{name}: unexpected Q");
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn recovery_vectors_match_oracle() {
    for vector in load_vectors("recovery_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let data: Vec<Vec<u8>> = vector["data"]
            .as_array()
            .expect("data array")
            .iter()
            .map(decode_hex_value)
            .collect();
        let missing: Vec<usize> = vector["missing_data"]
            .as_array()
            .expect("missing_data")
            .iter()
            .map(|slot| slot.as_u64().expect("missing slot") as usize)
            .collect();
        let p = decode_hex(vector["p_original"].as_str().expect("P hex"));
        let q = vector["q_original"].as_str().map(decode_hex);

        let present_data: Vec<Option<&[u8]>> = data
            .iter()
            .enumerate()
            .map(|(slot, block)| {
                if missing.contains(&slot) {
                    None
                } else {
                    Some(block.as_slice())
                }
            })
            .collect();
        let p_argument = if vector["p_present"].as_bool().expect("p_present") {
            Some(p.as_slice())
        } else {
            None
        };
        let q_argument = if vector["q_present"].as_bool().expect("q_present") {
            q.as_deref()
        } else {
            None
        };

        let recovered = geometry
            .recover_parity_stripe(&present_data, p_argument, q_argument)
            .unwrap_or_else(|error| panic!("{name}: recovery failed: {error:?}"));
        let expected_data: Vec<Vec<u8>> = vector["expected_data"]
            .as_array()
            .expect("expected_data")
            .iter()
            .map(decode_hex_value)
            .collect();
        assert_eq!(recovered.data, expected_data, "{name}: recovered data");
        assert_eq!(
            encode_hex(&recovered.p),
            vector["expected_p"].as_str().expect("expected_p"),
            "{name}: recovered P"
        );
        assert_eq!(
            recovered.q.as_deref().map(encode_hex),
            vector["expected_q"].as_str().map(str::to_owned),
            "{name}: recovered Q"
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn recovery_error_vectors_match_oracle() {
    for vector in load_vectors("recovery_error_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let width = vector["block_bytes"].as_u64().expect("block_bytes") as usize;
        let data_slots = usize::from(geometry.data_members());
        let missing: Vec<usize> = vector["missing_data"]
            .as_array()
            .expect("missing_data")
            .iter()
            .map(|slot| slot.as_u64().expect("missing slot") as usize)
            .collect();
        let blocks: Vec<Vec<u8>> = (0..data_slots).map(|_| vec![0u8; width]).collect();
        let present_data: Vec<Option<&[u8]>> = blocks
            .iter()
            .enumerate()
            .map(|(slot, block)| {
                if missing.contains(&slot) {
                    None
                } else {
                    Some(block.as_slice())
                }
            })
            .collect();
        let p = vec![0u8; width];
        let q = vec![0u8; width];
        let p_argument = if vector["p_present"].as_bool().expect("p_present") {
            Some(p.as_slice())
        } else {
            None
        };
        let q_argument = if vector["q_present"].as_bool().expect("q_present") {
            Some(q.as_slice())
        } else {
            None
        };
        let result = geometry.recover_parity_stripe(&present_data, p_argument, q_argument);
        assert_eq!(
            result.unwrap_err(),
            CodeError::TooManyErasures,
            "{name}: expected TooManyErasures"
        );
        assert_eq!(
            vector["expected_error"].as_str().expect("expected_error"),
            "TooManyErasures",
            "{name}: oracle error kind"
        );
    }
}
