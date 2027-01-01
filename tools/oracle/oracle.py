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


def parity_geometries():
    for geometry in geometries():
        if geometry.parity_count:
            yield geometry


def build_parity_vectors():
    vectors = []
    for geometry in parity_geometries():
        stripe = 1 if geometry.members > 1 else 0
        data = make_data(geometry.data_members, 48, geometry.members)
        vectors.append(
            {
                "name": f"{geometry.level}-n{geometry.members}-s{geometry.stripe_blocks}",
                "level": geometry.level,
                "members": geometry.members,
                "stripe_blocks": geometry.stripe_blocks,
                "block_bytes": 48,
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
        data = make_data(geometry.data_members, 48, geometry.members + 7)
        if geometry.parity_count == 1:
            vectors.append(recovery_entry(geometry, "one-data", data, [0], True, False))
            vectors.append(recovery_entry(geometry, "parity-missing", data, [], False, False))
        else:
            vectors.append(recovery_entry(geometry, "one-data-p", data, [0], True, True))
            vectors.append(recovery_entry(geometry, "one-data-q", data, [0], False, True))
            vectors.append(recovery_entry(geometry, "one-data-q-missing", data, [0], True, False))
            vectors.append(recovery_entry(geometry, "two-data", data, [0, 1], True, True))
            vectors.append(recovery_entry(geometry, "both-parity-missing", data, [], False, False))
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


def generate(out_dir: Path):
    out_dir.mkdir(parents=True, exist_ok=True)
    outputs = {
        "mapping_vectors.json": build_mapping_vectors(),
        "capacity_vectors.json": build_capacity_vectors(),
        "parity_vectors.json": build_parity_vectors(),
        "recovery_vectors.json": build_recovery_vectors(),
        "recovery_error_vectors.json": build_recovery_error_vectors(),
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
