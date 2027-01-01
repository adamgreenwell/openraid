/*
 * OpenRAID C ABI v1.0
 *
 * Small, freestanding boundary for platform adapters. The library does not
 * allocate memory, does not call the operating system, and does not unwind
 * across this boundary (release builds abort on panic).
 *
 * Ownership and lifetime
 * ----------------------
 * - Every handle lives in storage supplied by the caller. The init/decode
 *   functions write into that storage and return a pointer to it. The handle
 *   is valid until the caller overwrites or frees the storage.
 * - Use openraid_geometry_storage_size()/alignment() or the *_STORAGE_BYTES /
 *   *_ALIGNMENT macros to size storage. Storage must be aligned to the stated
 *   alignment.
 * - All input and output buffers are caller-owned. The library never retains
 *   a pointer after a call returns. Output buffers must not overlap input
 *   buffers.
 * - A NULL data-block entry means "missing". A present zero-length block must
 *   still use a non-NULL pointer. Output pointers may be NULL only where a
 *   zero length makes no storage necessary, except that q_out for a two-parity
 *   level is always required, even for a zero-length block.
 * - Mapping and member-block values are data-area-relative, as defined by the
 *   portable core. For ODF v1 an adapter adds the member's data_start_block.
 *
 * Threading
 * ---------
 * The library has no global state. Separate calls are independent and may run
 * on different threads when they use disjoint handles and buffers. A handle is
 * immutable after init/decode and may be shared read-only across threads. The
 * caller is responsible for synchronizing writes to its own storage and
 * buffers.
 *
 * Errors
 * ------
 * Every fallible call returns an int32_t status. OPENRAID_OK is zero; other
 * values are stable for ABI v1. openraid_status_name() gives a static string.
 * Calls do not return partially recovered data as success.
 *
 * ABI versioning
 * --------------
 * openraid_abi_version() returns (major << 16) | minor. A field or function is
 * only added with a compatible minor bump; a layout or semantic break requires
 * a new major version. Do not call a function newer than the reported minor.
 */

#ifndef OPENRAID_H
#define OPENRAID_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define OPENRAID_ABI_VERSION_MAJOR 1u
#define OPENRAID_ABI_VERSION_MINOR 0u

#define OPENRAID_BLOCK_SIZE 4096u
#define OPENRAID_SUPERBLOCK_SIZE 4096u

/* Upper bounds for stack storage; query the runtime functions for the exact
 * size on the current toolchain. */
#define OPENRAID_GEOMETRY_STORAGE_BYTES 16u
#define OPENRAID_GEOMETRY_ALIGNMENT 8u
#define OPENRAID_SUPERBLOCK_STORAGE_BYTES 128u
#define OPENRAID_SUPERBLOCK_ALIGNMENT 8u

typedef int32_t openraid_status;

#define OPENRAID_OK ((openraid_status)0)
#define OPENRAID_ERR_INVALID_ARGUMENT ((openraid_status)1)
#define OPENRAID_ERR_INVALID_GEOMETRY ((openraid_status)2)
#define OPENRAID_ERR_ARITHMETIC_OVERFLOW ((openraid_status)3)
#define OPENRAID_ERR_OUT_OF_RANGE ((openraid_status)4)
#define OPENRAID_ERR_BLOCK_LENGTH ((openraid_status)5)
#define OPENRAID_ERR_TOO_MANY_ERASURES ((openraid_status)6)
#define OPENRAID_ERR_INVALID_METADATA ((openraid_status)7)
#define OPENRAID_ERR_BUFFER_TOO_SMALL ((openraid_status)8)
#define OPENRAID_ERR_UNSUPPORTED ((openraid_status)9)
#define OPENRAID_ERR_COUNT_MISMATCH ((openraid_status)10)
#define OPENRAID_ERR_COPY_COUNT ((openraid_status)11)
#define OPENRAID_ERR_MISSING_PARITY ((openraid_status)12)
#define OPENRAID_ERR_OUTPUT_LENGTH ((openraid_status)13)
#define OPENRAID_ERR_MISSING_OUTPUT ((openraid_status)14)
#define OPENRAID_ERR_NO_VALID_COPIES ((openraid_status)15)
#define OPENRAID_ERR_COPY_SET_CONFLICT ((openraid_status)16)
#define OPENRAID_ERR_INTERNAL ((openraid_status)17)

typedef struct openraid_geometry openraid_geometry;
typedef struct openraid_superblock openraid_superblock;

/* RAID level codes, matching ODF v1. */
#define OPENRAID_LEVEL_NONRAID 0u
#define OPENRAID_LEVEL_RAID0 1u
#define OPENRAID_LEVEL_RAID1 2u
#define OPENRAID_LEVEL_RAID4 3u
#define OPENRAID_LEVEL_RAID5 4u
#define OPENRAID_LEVEL_RAID6 5u
#define OPENRAID_LEVEL_RAID6PLUS 6u
#define OPENRAID_LEVEL_RAID10 7u

/* Member role kinds returned by openraid_geometry_member_role(). */
#define OPENRAID_ROLE_DATA 0u
#define OPENRAID_ROLE_PARITY_P 1u
#define OPENRAID_ROLE_PARITY_Q 2u

typedef struct openraid_mapping {
    uint64_t stripe;
    uint16_t data_slot;
    uint32_t block_in_stripe;
} openraid_mapping;

typedef struct openraid_parity_placement {
    uint16_t p_member;
    uint16_t q_member;
    uint8_t has_p;
    uint8_t has_q;
} openraid_parity_placement;

typedef struct openraid_superblock_info {
    uint64_t generation;
    uint64_t flags;
    uint16_t copy_id;
    uint8_t level;
    uint8_t parity_members;
    uint16_t members;
    uint16_t data_members;
    uint16_t reserved0;
    uint32_t stripe_blocks;
    uint64_t member_blocks;
    uint64_t data_start_block;
    uint64_t data_end_block;
    uint8_t array_uuid[16];
    uint8_t member_uuid[16];
    uint8_t device_fingerprint[32];
} openraid_superblock_info;

/* Version and diagnostics. */
uint32_t openraid_abi_version(void);
const char *openraid_status_name(openraid_status status);

/* Handle storage requirements. */
size_t openraid_geometry_storage_size(void);
size_t openraid_geometry_storage_alignment(void);
size_t openraid_superblock_storage_size(void);
size_t openraid_superblock_storage_alignment(void);

/* Geometry handles. */
openraid_status openraid_geometry_init(
    void *storage,
    size_t storage_size,
    uint8_t level_code,
    uint16_t members,
    uint32_t stripe_blocks,
    openraid_geometry **out_geometry);

openraid_status openraid_geometry_level(
    const openraid_geometry *geometry,
    uint8_t *out_level_code);
openraid_status openraid_geometry_members(
    const openraid_geometry *geometry,
    uint16_t *out_members);
openraid_status openraid_geometry_stripe_blocks(
    const openraid_geometry *geometry,
    uint32_t *out_stripe_blocks);
openraid_status openraid_geometry_data_members(
    const openraid_geometry *geometry,
    uint16_t *out_data_members);
openraid_status openraid_geometry_parity_members(
    const openraid_geometry *geometry,
    uint8_t *out_parity_members);
openraid_status openraid_geometry_copies_per_data_block(
    const openraid_geometry *geometry,
    uint16_t *out_copies);
openraid_status openraid_geometry_payload_blocks(
    const openraid_geometry *geometry,
    uint64_t *out_blocks);
openraid_status openraid_geometry_stripe_bytes(
    const openraid_geometry *geometry,
    uint64_t *out_bytes);
openraid_status openraid_geometry_usable_blocks(
    const openraid_geometry *geometry,
    uint64_t member_blocks,
    uint64_t *out_usable_blocks);

/* Mapping, copy, parity placement, and member role queries. */
openraid_status openraid_geometry_map_lba(
    const openraid_geometry *geometry,
    uint64_t lba,
    openraid_mapping *out_mapping);
openraid_status openraid_geometry_member_block(
    const openraid_geometry *geometry,
    const openraid_mapping *mapping,
    uint64_t *out_member_block);
openraid_status openraid_geometry_data_copies(
    const openraid_geometry *geometry,
    uint64_t stripe,
    uint16_t data_slot,
    uint16_t *out_members,
    size_t out_capacity,
    size_t *out_count);
openraid_status openraid_geometry_parity_placement(
    const openraid_geometry *geometry,
    uint64_t stripe,
    openraid_parity_placement *out_placement);
openraid_status openraid_geometry_member_role(
    const openraid_geometry *geometry,
    uint64_t stripe,
    uint16_t member,
    uint8_t *out_kind,
    uint16_t *out_data_slot);

/* Parity generation: data_blocks has data_count non-NULL entries of block_len
 * bytes; out receives block_len bytes. */
openraid_status openraid_parity_p(
    const uint8_t *const *data_blocks,
    size_t data_count,
    size_t block_len,
    uint8_t *out);
openraid_status openraid_parity_q(
    const uint8_t *const *data_blocks,
    size_t data_count,
    size_t block_len,
    uint8_t *out);

/* Mirror recovery: copies has copies_per_data_block() entries; NULL means
 * missing. out receives block_len bytes. */
openraid_status openraid_recover_mirror_block(
    const openraid_geometry *geometry,
    const uint8_t *const *copies,
    size_t block_len,
    uint8_t *out);

/* Parity stripe recovery into caller-owned buffers.
 * data_blocks has data_members() entries (NULL = missing); p and q are NULL
 * when missing. data_out receives data_members() * block_len bytes; p_out
 * receives block_len bytes; q_out receives block_len bytes for two-parity
 * levels and must be NULL for one-parity levels. */
openraid_status openraid_recover_parity_stripe(
    const openraid_geometry *geometry,
    const uint8_t *const *data_blocks,
    const uint8_t *p,
    const uint8_t *q,
    size_t block_len,
    uint8_t *data_out,
    uint8_t *p_out,
    uint8_t *q_out);

/* CRC32C (Castagnoli) of a byte range. */
openraid_status openraid_crc32c(
    const uint8_t *data,
    size_t length,
    uint32_t *out_crc);

/* ODF superblocks. */
openraid_status openraid_superblock_init(
    void *storage,
    size_t storage_size,
    const openraid_geometry *geometry,
    const uint8_t *array_uuid,
    const uint8_t *member_uuid,
    const uint8_t *device_fingerprint,
    uint64_t member_blocks,
    uint64_t generation,
    uint16_t copy_id,
    openraid_superblock **out_superblock);
openraid_status openraid_superblock_decode(
    void *storage,
    size_t storage_size,
    const uint8_t *block,
    size_t block_len,
    openraid_superblock **out_superblock);
openraid_status openraid_superblock_encode(
    const openraid_superblock *superblock,
    uint8_t *out_block,
    size_t out_block_len);
openraid_status openraid_superblock_get_info(
    const openraid_superblock *superblock,
    openraid_superblock_info *out_info);

/* Choose the highest-generation valid superblock from the four physical
 * slots (head A, head B, tail A, tail B), copy it to out_block, and report
 * which slots were valid as a bit mask. */
openraid_status openraid_select_superblock(
    const uint8_t *head_a,
    const uint8_t *head_b,
    const uint8_t *tail_a,
    const uint8_t *tail_b,
    uint8_t *out_block,
    size_t out_block_len,
    uint8_t *out_valid_mask);

#ifdef __cplusplus
}
#endif

#endif /* OPENRAID_H */
