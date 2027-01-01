#!/usr/bin/env python3
"""Independent Python oracle for OpenRAID mapping and parity vectors.

This file intentionally shares no code with the Rust implementation. It is a
small, direct transcription of the published RAID semantics and is used to
generate the JSON conformance vectors checked into the core test tree.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

BLOCK_SIZE = 4096
GF_POLY = 0x11D
ALPHA = 0x02

LEVELS = ("nonraid", "raid0", "raid1", "raid4", "raid5", "raid6", "raid6plus", "raid10")
RAID_CODES = {
    "nonraid": 0,
    "raid0": 1,
    "raid1": 2,
    "raid4": 3,
    "raid5": 4,
    "raid6": 5,
    "raid6plus": 6,
    "raid10": 7,
}
SUPERBLOCK_SIZE = 4096
CHECKSUM_OFFSET = SUPERBLOCK_SIZE - 4
CRC32C_POLY = 0x82F63B78


def gf_mul(a: int, b: int) -> int:
    product = 0
    for _ in range(8):
        if b & 1:
            product ^= a
        high = a & 0x80
        a = (a << 1) & 0xFF
        if high:
            a ^= 0x1D
        b >>= 1
    return product


def gf_pow(base: int, exponent: int) -> int:
    result = 1
    while exponent:
        if exponent & 1:
            result = gf_mul(result, base)
        base = gf_mul(base, base)
        exponent >>= 1
    return result


def gf_inv(value: int) -> int:
    if value == 0:
        raise ZeroDivisionError("zero has no multiplicative inverse")
    return gf_pow(value, 254)


def coefficient(slot: int) -> int:
    return gf_pow(ALPHA, slot)


def splitmix64(state: int) -> tuple[int, int]:
    state = (state + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
    value = state
    value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
    value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
    value ^= value >> 31
    return state, value


def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ CRC32C_POLY
            else:
                crc >>= 1
    return (~crc) & 0xFFFFFFFF


def parity_p(data_blocks: list[bytes]) -> bytes:
    if not data_blocks:
        raise ValueError("no data blocks")
    width = len(data_blocks[0])
    output = bytearray(width)
    for block in data_blocks:
        if len(block) != width:
            raise ValueError("block length mismatch")
        for index, value in enumerate(block):
            output[index] ^= value
    return bytes(output)


def parity_q(data_blocks: list[bytes]) -> bytes:
    if not data_blocks:
        raise ValueError("no data blocks")
    width = len(data_blocks[0])
    output = bytearray(width)
    for slot, block in enumerate(data_blocks):
        if len(block) != width:
            raise ValueError("block length mismatch")
        scale = coefficient(slot)
        for index, value in enumerate(block):
            output[index] ^= gf_mul(scale, value)
    return bytes(output)


class Geometry:
    def __init__(self, level: str, members: int, stripe_blocks: int):
        if level not in LEVELS:
            raise ValueError(f"unknown level: {level}")
        if stripe_blocks <= 0 or stripe_blocks & (stripe_blocks - 1):
            raise ValueError("stripe_blocks must be a positive power of two")
        if not 1 <= members <= 255:
            raise ValueError("invalid member count")
        if level == "nonraid" and members != 1:
            raise ValueError("nonraid requires one member")
        if level in ("raid0", "raid1") and members < 2:
            raise ValueError("not enough members")
        if level in ("raid4", "raid5") and members < 3:
            raise ValueError("not enough members")
        if level in ("raid6", "raid6plus") and members < 4:
            raise ValueError("not enough members")
        if level == "raid10" and (members < 4 or members % 2):
            raise ValueError("raid10 requires an even count of at least four")
        self.level = level
        self.members = members
        self.stripe_blocks = stripe_blocks

    @property
    def data_members(self) -> int:
        if self.level in ("nonraid", "raid1"):
            return 1
        if self.level == "raid0":
            return self.members
        if self.level in ("raid4", "raid5"):
            return self.members - 1
        if self.level in ("raid6", "raid6plus"):
            return self.members - 2
        if self.level == "raid10":
            return self.members // 2
        raise AssertionError(self.level)

    @property
    def parity_count(self) -> int:
        if self.level in ("raid4", "raid5"):
            return 1
        if self.level in ("raid6", "raid6plus"):
            return 2
        return 0

    @property
    def copies(self) -> int:
        if self.level == "raid1":
            return self.members
        if self.level == "raid10":
            return 2
        return 1

    @property
    def payload_blocks(self) -> int:
        return self.data_members * self.stripe_blocks

    def usable_blocks(self, member_blocks: int) -> int:
        complete_stripes = member_blocks // self.stripe_blocks
        return complete_stripes * self.payload_blocks

    def map_lba(self, lba: int) -> tuple[int, int, int]:
        stripe = lba // self.payload_blocks
        within = lba % self.payload_blocks
        data_slot = within // self.stripe_blocks
        block_in_stripe = within % self.stripe_blocks
        return stripe, data_slot, block_in_stripe

    def primary_member(self, stripe: int, data_slot: int) -> int:
        if not 0 <= data_slot < self.data_members:
            raise ValueError("invalid data slot")
        n = self.members
        p = stripe % n
        if self.level in ("nonraid", "raid1"):
            return 0
        if self.level in ("raid0", "raid4", "raid6plus", "raid10"):
            return data_slot
        if self.level == "raid5":
            return (p + 1 + data_slot) % n
        if self.level == "raid6":
            return (p + 2 + data_slot) % n
        raise AssertionError(self.level)

    def data_copies(self, stripe: int, data_slot: int) -> list[int]:
        primary = self.primary_member(stripe, data_slot)
        if self.level == "raid1":
            return list(range(self.members))
        if self.level == "raid10":
            return [primary, primary + self.members // 2]
        return [primary]

    def parity_placement(self, stripe: int) -> tuple[int | None, int | None]:
        n = self.members
        if self.level == "raid4":
            return n - 1, None
        if self.level == "raid5":
            return stripe % n, None
        if self.level == "raid6":
            p = stripe % n
            return p, (p + 1) % n
        if self.level == "raid6plus":
            return n - 2, n - 1
        return None, None

    def block_on_member(self, stripe: int, block_in_stripe: int) -> int:
        return stripe * self.stripe_blocks + block_in_stripe

    def member_role(self, stripe: int, member: int) -> str:
        if not 0 <= member < self.members:
            raise ValueError("invalid member")
        p_member, q_member = self.parity_placement(stripe)
        if member == p_member:
            return "p"
        if member == q_member:
            return "q"
        n = self.members
        p = stripe % n
        if self.level in ("nonraid", "raid1"):
            slot = 0
        elif self.level in ("raid0", "raid4", "raid6plus"):
            slot = member
        elif self.level == "raid5":
            slot = (member + n - p - 1) % n
        elif self.level == "raid6":
            slot = (member + n - p - 2) % n
        elif self.level == "raid10":
            half = n // 2
            slot = member if member < half else member - half
        else:
            raise AssertionError(self.level)
        return f"data:{slot}"

    def plan_range(self, lba: int, block_count: int, access: str) -> list[dict]:
        """Describe every member extent touched by a logical range.

        Data extents list each mirror copy separately, in ascending stripe,
        data-slot, and copy order. A write additionally lists the full P and
        then Q stripe units for every touched stripe.
        """
        if access not in ("read", "write"):
            raise ValueError("access must be read or write")
        if block_count == 0:
            return []
        end = lba + block_count
        payload = self.payload_blocks
        stripe_blocks = self.stripe_blocks
        first_stripe = lba // payload
        last_stripe = (end - 1) // payload
        extents = []
        for stripe in range(first_stripe, last_stripe + 1):
            stripe_base = stripe * payload
            stripe_end = stripe_base + payload
            local_start = max(lba, stripe_base) - stripe_base
            local_end = min(end, stripe_end) - stripe_base
            first_slot = local_start // stripe_blocks
            last_slot = (local_end - 1) // stripe_blocks
            for slot in range(first_slot, last_slot + 1):
                slot_base = slot * stripe_blocks
                unit_start = max(local_start, slot_base) - slot_base
                unit_end = min(local_end, slot_base + stripe_blocks) - slot_base
                member_block = stripe * stripe_blocks + unit_start
                for member in self.data_copies(stripe, slot):
                    extents.append(
                        {
                            "member": member,
                            "start_block": member_block,
                            "block_count": unit_end - unit_start,
                            "role": "Data",
                        }
                    )
            if access == "write":
                p_member, q_member = self.parity_placement(stripe)
                base_block = stripe * stripe_blocks
                if p_member is not None:
                    extents.append(
                        {
                            "member": p_member,
                            "start_block": base_block,
                            "block_count": stripe_blocks,
                            "role": "ParityP",
                        }
                    )
                if q_member is not None:
                    extents.append(
                        {
                            "member": q_member,
                            "start_block": base_block,
                            "block_count": stripe_blocks,
                            "role": "ParityQ",
                        }
                    )
        return extents


def geometries():
    """Small representative matrix used for conformance vectors."""
    member_counts = {
        "nonraid": [1],
        "raid0": [2, 4, 5],
        "raid1": [2, 4],
        "raid4": [3, 4],
        "raid5": [3, 4, 5],
        "raid6": [4, 5],
        "raid6plus": [4, 6],
        "raid10": [4, 6],
    }
    for level in LEVELS:
        for members in member_counts[level]:
            for stripe_blocks in (1, 2, 4):
                yield Geometry(level, members, stripe_blocks)


def make_data(data_slots: int, width: int, seed: int) -> list[bytes]:
    return [
        bytes(((slot * 53 + index * 17 + 0x31 + seed * 11) & 0xFF) for index in range(width))
        for slot in range(data_slots)
    ]


def hex_blocks(blocks: list[bytes]) -> list[str]:
    return [block.hex() for block in blocks]


def build_mapping_vectors():
    vectors = []
    for geometry in geometries():
        stripes = sorted({0, 1, geometry.members - 1, geometry.members})
        block_offsets = sorted({0, geometry.stripe_blocks - 1})
        for stripe in stripes:
            p_member, q_member = geometry.parity_placement(stripe)
            for data_slot in range(geometry.data_members):
                for block_in_stripe in block_offsets:
                    lba = (
                        stripe * geometry.payload_blocks
                        + data_slot * geometry.stripe_blocks
                        + block_in_stripe
                    )
                    mapped_stripe, mapped_slot, mapped_block = geometry.map_lba(lba)
                    assert (mapped_stripe, mapped_slot, mapped_block) == (
                        stripe,
                        data_slot,
                        block_in_stripe,
                    )
                    copies = geometry.data_copies(stripe, data_slot)
                    roles = [
                        geometry.member_role(stripe, member)
                        for member in range(geometry.members)
                    ]
                    vectors.append(
                        {
                            "name": (
                                f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}"
                                f"-st{stripe}-slot{data_slot}-b{block_in_stripe}"
                            ),
                            "level": geometry.level,
                            "members": geometry.members,
                            "stripe_blocks": geometry.stripe_blocks,
                            "lba": lba,
                            "stripe": stripe,
                            "data_slot": data_slot,
                            "block_in_stripe": block_in_stripe,
                            "copies": copies,
                            "p_member": p_member,
                            "q_member": q_member,
                            "block_on_member": geometry.block_on_member(stripe, block_in_stripe),
                            "roles": roles,
                        }
                    )
    return vectors


def build_capacity_vectors():
    vectors = []
    for geometry in geometries():
        member_blocks = geometry.stripe_blocks * 6 + (geometry.stripe_blocks - 1)
        vectors.append(
            {
                "name": f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}",
                "level": geometry.level,
                "members": geometry.members,
                "stripe_blocks": geometry.stripe_blocks,
                "member_blocks": member_blocks,
                "expected_usable_blocks": geometry.usable_blocks(member_blocks),
            }
        )
    return vectors


def plan_member_blocks(geometry) -> int:
    return geometry.stripe_blocks * 8 + geometry.stripe_blocks - 1


def build_plan_vectors():
    vectors = []
    geometry_index = 0
    for geometry in geometries():
        member_blocks = plan_member_blocks(geometry)
        capacity = geometry.usable_blocks(member_blocks)
        payload = geometry.payload_blocks
        stripe_blocks = geometry.stripe_blocks
        named = [
            ("zero-start", min(5, capacity), 0),
            ("zero-at-capacity", capacity, 0),
            ("first-block", 0, 1),
            ("last-block", capacity - 1, 1),
            ("full-stripe", 0, payload),
            ("cross-slot", stripe_blocks - 1, stripe_blocks + 1),
            ("cross-stripe", payload - 1, 2),
            ("span-three-stripes", stripe_blocks - 1, payload + stripe_blocks + 1),
            ("tail-aligned", capacity - stripe_blocks, stripe_blocks),
            ("mid-multi-stripe", payload, payload * 2),
        ]
        cases = [(name, lba, count) for name, lba, count in named]
        state = 0xA5A5_5A5A_1234_5678 ^ (geometry_index * 0x9E37_79B9_7F4A_7C15)
        for index in range(8):
            state, raw_count = splitmix64(state)
            upper = min(capacity, payload * 2 + stripe_blocks)
            count = 1 + raw_count % upper
            state, raw_lba = splitmix64(state)
            lba = raw_lba % (capacity - count + 1)
            state, raw_access = splitmix64(state)
            access = "write" if raw_access & 1 else "read"
            cases.append((f"random-{index}", lba, count))
            vectors.append(
                {
                    "name": (
                        f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}"
                        f"-{cases[-1][0]}"
                    ),
                    "level": geometry.level,
                    "members": geometry.members,
                    "stripe_blocks": geometry.stripe_blocks,
                    "member_blocks": member_blocks,
                    "lba": lba,
                    "block_count": count,
                    "access": access,
                    "capacity": capacity,
                    "extents": geometry.plan_range(lba, count, access),
                }
            )
        for name, lba, count in cases[:-8]:
            for access in ("read", "write"):
                vectors.append(
                    {
                        "name": (
                            f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}"
                            f"-{name}-{access}"
                        ),
                        "level": geometry.level,
                        "members": geometry.members,
                        "stripe_blocks": geometry.stripe_blocks,
                        "member_blocks": member_blocks,
                        "lba": lba,
                        "block_count": count,
                        "access": access,
                        "capacity": capacity,
                        "extents": geometry.plan_range(lba, count, access),
                    }
                )
        geometry_index += 1
    return vectors


def build_plan_error_vectors():
    vectors = []
    for geometry in geometries():
        member_blocks = plan_member_blocks(geometry)
        capacity = geometry.usable_blocks(member_blocks)
        cases = [
            ("beyond-capacity", capacity, 1, "read", member_blocks, "RangeOutOfCapacity"),
            (
                "crossing-capacity",
                capacity - 1,
                2,
                "write",
                member_blocks,
                "RangeOutOfCapacity",
            ),
            (
                "empty-capacity",
                0,
                1,
                "read",
                geometry.stripe_blocks - 1,
                "RangeOutOfCapacity",
            ),
            (
                "lba-overflow",
                0xFFFF_FFFF_FFFF_FFFF,
                2,
                "read",
                member_blocks,
                "ArithmeticOverflow",
            ),
        ]
        max_u64 = 0xFFFF_FFFF_FFFF_FFFF
        if geometry.stripe_blocks == 1 and geometry.payload_blocks > 1:
            cases.append(
                (
                    "capacity-overflow",
                    0,
                    1,
                    "read",
                    max_u64,
                    "ArithmeticOverflow",
                )
            )
        for name, lba, count, access, blocks, expected_error in cases:
            vectors.append(
                {
                    "name": (
                        f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}-{name}"
                    ),
                    "level": geometry.level,
                    "members": geometry.members,
                    "stripe_blocks": geometry.stripe_blocks,
                    "member_blocks": blocks,
                    "lba": lba,
                    "block_count": count,
                    "access": access,
                    "expected_error": expected_error,
                }
            )
    return vectors


def parity_geometries():
    for geometry in geometries():
        if geometry.parity_count:
            yield geometry


def build_parity_vectors():
    vectors = []
    for geometry in parity_geometries():
        for width in (0, 1, 17, 48, 255):
            data = make_data(geometry.data_members, width, geometry.members + width)
            vectors.append(
                {
                    "name": (
                        f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}"
                        f"-w{width}"
                    ),
                    "level": geometry.level,
                    "members": geometry.members,
                    "stripe_blocks": geometry.stripe_blocks,
                    "block_bytes": width,
                    "data": hex_blocks(data),
                    "p": parity_p(data).hex(),
                    "q": parity_q(data).hex() if geometry.parity_count == 2 else None,
                }
            )
    return vectors


def recovery_entry(geometry, name, data, missing_data, p_present, q_present):
    p = parity_p(data)
    q = parity_q(data) if geometry.parity_count == 2 else None
    return {
        "name": f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}-{name}",
        "level": geometry.level,
        "members": geometry.members,
        "stripe_blocks": geometry.stripe_blocks,
        "block_bytes": len(data[0]),
        "data": hex_blocks(data),
        "p_original": p.hex(),
        "q_original": q.hex() if q is not None else None,
        "missing_data": missing_data,
        "p_present": p_present,
        "q_present": q_present,
        "expected_data": hex_blocks(data),
        "expected_p": p.hex(),
        "expected_q": q.hex() if q is not None else None,
    }


def build_recovery_vectors():
    vectors = []
    for geometry in parity_geometries():
        if geometry.stripe_blocks not in (1, 2):
            continue
        for width in (0, 1, 17, 48):
            data = make_data(geometry.data_members, width, geometry.members + 7 + width)
            suffix = f"-w{width}"
            if geometry.parity_count == 1:
                vectors.append(
                    recovery_entry(geometry, f"one-data{suffix}", data, [0], True, False)
                )
                vectors.append(
                    recovery_entry(
                        geometry, f"parity-missing{suffix}", data, [], False, False
                    )
                )
            else:
                vectors.append(
                    recovery_entry(geometry, f"one-data-p{suffix}", data, [0], True, True)
                )
                vectors.append(
                    recovery_entry(geometry, f"one-data-q{suffix}", data, [0], False, True)
                )
                vectors.append(
                    recovery_entry(
                        geometry, f"one-data-q-missing{suffix}", data, [0], True, False
                    )
                )
                vectors.append(
                    recovery_entry(geometry, f"two-data{suffix}", data, [0, 1], True, True)
                )
                vectors.append(
                    recovery_entry(
                        geometry, f"both-parity-missing{suffix}", data, [], False, False
                    )
                )
    return vectors


def build_recovery_error_vectors():
    vectors = []
    for geometry in parity_geometries():
        if geometry.stripe_blocks != 2:
            continue
        if geometry.parity_count == 1:
            vectors.append(
                {
                    "name": f"{geometry.level}-n{geometry.members}-two-data",
                    "level": geometry.level,
                    "members": geometry.members,
                    "stripe_blocks": geometry.stripe_blocks,
                    "block_bytes": 48,
                    "missing_data": [0, 1],
                    "p_present": True,
                    "q_present": False,
                    "expected_error": "TooManyErasures",
                }
            )
        else:
            if geometry.data_members >= 3:
                vectors.append(
                    {
                        "name": f"{geometry.level}-n{geometry.members}-three-data",
                        "level": geometry.level,
                        "members": geometry.members,
                        "stripe_blocks": geometry.stripe_blocks,
                        "block_bytes": 48,
                        "missing_data": [0, 1, 2],
                        "p_present": True,
                        "q_present": True,
                        "expected_error": "TooManyErasures",
                    }
                )
            vectors.append(
                {
                    "name": f"{geometry.level}-n{geometry.members}-two-data-p-missing",
                    "level": geometry.level,
                    "members": geometry.members,
                    "stripe_blocks": geometry.stripe_blocks,
                    "block_bytes": 48,
                    "missing_data": [0, 1],
                    "p_present": False,
                    "q_present": True,
                    "expected_error": "TooManyErasures",
                }
            )
    return vectors


def put_u16(buffer: bytearray, offset: int, value: int) -> None:
    buffer[offset : offset + 2] = value.to_bytes(2, "little")


def put_u32(buffer: bytearray, offset: int, value: int) -> None:
    buffer[offset : offset + 4] = value.to_bytes(4, "little")


def put_u64(buffer: bytearray, offset: int, value: int) -> None:
    buffer[offset : offset + 8] = value.to_bytes(8, "little")


def build_superblock(
    level: str,
    members: int,
    stripe_blocks: int,
    generation: int,
    copy_id: int,
    member_blocks: int,
    array_uuid: bytes,
    member_uuid: bytes,
    fingerprint: bytes,
) -> bytes:
    geometry = Geometry(level, members, stripe_blocks)
    buffer = bytearray(SUPERBLOCK_SIZE)
    buffer[0:8] = b"OPENRAID"
    put_u16(buffer, 8, 1)
    put_u16(buffer, 10, 0)
    put_u32(buffer, 12, SUPERBLOCK_SIZE)
    put_u64(buffer, 16, generation)
    put_u64(buffer, 24, 0)
    buffer[32:48] = array_uuid
    buffer[48:64] = member_uuid
    buffer[64:96] = fingerprint
    put_u64(buffer, 96, member_blocks)
    put_u64(buffer, 104, 16)
    put_u64(buffer, 112, member_blocks - 16)
    put_u32(buffer, 120, stripe_blocks)
    put_u32(buffer, 124, BLOCK_SIZE)
    put_u16(buffer, 128, members)
    put_u16(buffer, 130, geometry.data_members)
    buffer[132] = RAID_CODES[level]
    buffer[133] = geometry.parity_count
    put_u16(buffer, 134, copy_id)
    reseal(buffer)
    return bytes(buffer)


def reseal(buffer: bytearray) -> None:
    checksum = crc32c(bytes(buffer[:CHECKSUM_OFFSET]))
    put_u32(buffer, CHECKSUM_OFFSET, checksum)


def deterministic_uuid(seed: int, width: int = 16) -> bytes:
    return bytes(((seed * 29 + index * 17 + 3) & 0xFF) for index in range(width))


def build_odf_superblock_vectors():
    specs = [
        ("nonraid", 1, 16),
        ("raid0", 4, 8),
        ("raid1", 2, 16),
        ("raid4", 5, 16),
        ("raid5", 4, 16),
        ("raid6", 6, 16),
        ("raid6plus", 6, 16),
        ("raid10", 6, 8),
        ("raid6", 6, 16),
        ("raid5", 4, 16),
    ]
    vectors = []
    for index, (level, members, stripe_blocks) in enumerate(specs):
        generation = 1 + index * 7
        copy_id = index % 4
        member_blocks = 1_000_000 + index * 17
        array_uuid = deterministic_uuid(index + 1)
        member_uuid = deterministic_uuid(index + 101)
        fingerprint = deterministic_uuid(index + 201, 32)
        block = build_superblock(
            level,
            members,
            stripe_blocks,
            generation,
            copy_id,
            member_blocks,
            array_uuid,
            member_uuid,
            fingerprint,
        )
        vectors.append(
            {
                "name": f"{level}-n{members}-s{stripe_blocks}-g{generation}-c{copy_id}",
                "level": level,
                "members": members,
                "stripe_blocks": stripe_blocks,
                "generation": generation,
                "copy_id": copy_id,
                "member_blocks": member_blocks,
                "array_uuid": array_uuid.hex(),
                "member_uuid": member_uuid.hex(),
                "device_fingerprint": fingerprint.hex(),
                "block_hex": block.hex(),
            }
        )
    return vectors


def corrupt_block(base: bytes, name: str, mutate, *, reseal_checksum: bool = True):
    buffer = bytearray(base)
    mutate(buffer)
    if reseal_checksum:
        reseal(buffer)
    return {"name": name, "block_hex": bytes(buffer).hex(), "expected_error": name}


def build_odf_corrupt_vectors():
    base = build_superblock(
        "raid5",
        4,
        16,
        3,
        0,
        1_000_000,
        deterministic_uuid(1),
        deterministic_uuid(101),
        deterministic_uuid(201, 32),
    )
    vectors = []

    def add(name, mutate, reseal_checksum=True, block=None):
        if block is not None:
            vectors.append({"name": name, "block_hex": block.hex(), "expected_error": name})
        else:
            vectors.append(
                corrupt_block(base, name, mutate, reseal_checksum=reseal_checksum)
            )

    add("InvalidMagic", lambda b: b.__setitem__(0, ord("X")))
    add("UnsupportedVersion", lambda b: put_u16(b, 8, 2))
    add("UnsupportedHeaderSize", lambda b: put_u32(b, 12, 2048))
    add("ChecksumMismatch", lambda b: b.__setitem__(200, b[200] ^ 0x01), reseal_checksum=False)
    add("UnsupportedBlockSize", lambda b: put_u32(b, 124, 512))
    add("InvalidRaidLevel", lambda b: b.__setitem__(132, 99))
    add("Geometry(NotEnoughMembers)", lambda b: put_u16(b, 128, 2))
    add("GeometryFieldMismatch", lambda b: put_u16(b, 130, 2))
    add("UnsupportedFlags", lambda b: put_u64(b, 24, 1))
    add("InvalidGeneration", lambda b: put_u64(b, 16, 0))
    add("InvalidCopyId", lambda b: put_u16(b, 134, 4))
    add("ZeroUuid", lambda b: b.__setitem__(slice(32, 48), bytes(16)))
    add("ZeroFingerprint", lambda b: b.__setitem__(slice(64, 96), bytes(32)))
    add(
        "InvalidMemberBlocks",
        lambda b: (put_u64(b, 96, 63), put_u64(b, 112, 47)),
    )
    add("InvalidDataBounds", lambda b: put_u64(b, 104, 15))
    add("NonZeroReserved", lambda b: b.__setitem__(200, 1))
    add("InvalidLength", lambda b: None, reseal_checksum=False, block=base[:100])
    return vectors


def generate(out_dir: Path):
    out_dir.mkdir(parents=True, exist_ok=True)
    outputs = {
        "mapping_vectors.json": build_mapping_vectors(),
        "capacity_vectors.json": build_capacity_vectors(),
        "parity_vectors.json": build_parity_vectors(),
        "recovery_vectors.json": build_recovery_vectors(),
        "recovery_error_vectors.json": build_recovery_error_vectors(),
        "plan_vectors.json": build_plan_vectors(),
        "plan_error_vectors.json": build_plan_error_vectors(),
        "odf_superblock_vectors.json": build_odf_superblock_vectors(),
        "odf_corrupt_vectors.json": build_odf_corrupt_vectors(),
    }
    for filename, vectors in outputs.items():
        (out_dir / filename).write_text(json.dumps(vectors, indent=2) + "\n")
        print(f"{filename}: {len(vectors)} vectors")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parents[2]
        / "crates"
        / "openraid-core"
        / "tests"
        / "vectors",
    )
    args = parser.parse_args()
    generate(args.out_dir)


if __name__ == "__main__":
    main()
