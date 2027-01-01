/* C ABI smoke test: includes only the public header and links the static
 * library built from the no_std wrapper. */

#include "openraid.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef union {
    unsigned char bytes[OPENRAID_GEOMETRY_STORAGE_BYTES];
    uint64_t align;
} geometry_storage;

typedef union {
    unsigned char bytes[OPENRAID_SUPERBLOCK_STORAGE_BYTES];
    uint64_t align;
} superblock_storage;

static void test_geometry(void) {
    assert(openraid_geometry_storage_size() <= OPENRAID_GEOMETRY_STORAGE_BYTES);
    assert(openraid_geometry_storage_alignment() <= OPENRAID_GEOMETRY_ALIGNMENT);

    geometry_storage storage;
    openraid_geometry *geometry = NULL;
    assert(openraid_geometry_init(
               storage.bytes,
               sizeof storage.bytes,
               OPENRAID_LEVEL_RAID5,
               4,
               2,
               &geometry) == OPENRAID_OK);
    assert(geometry != NULL);

    uint8_t level = 0;
    uint16_t members = 0;
    uint16_t data_members = 0;
    uint8_t parity_members = 0;
    uint32_t stripe_blocks = 0;
    uint64_t payload = 0;
    uint64_t usable = 0;
    assert(openraid_geometry_level(geometry, &level) == OPENRAID_OK);
    assert(openraid_geometry_members(geometry, &members) == OPENRAID_OK);
    assert(openraid_geometry_data_members(geometry, &data_members) == OPENRAID_OK);
    assert(openraid_geometry_parity_members(geometry, &parity_members) == OPENRAID_OK);
    assert(openraid_geometry_stripe_blocks(geometry, &stripe_blocks) == OPENRAID_OK);
    assert(openraid_geometry_payload_blocks(geometry, &payload) == OPENRAID_OK);
    assert(openraid_geometry_usable_blocks(geometry, 17, &usable) == OPENRAID_OK);
    assert(level == OPENRAID_LEVEL_RAID5);
    assert(members == 4);
    assert(data_members == 3);
    assert(parity_members == 1);
    assert(stripe_blocks == 2);
    assert(payload == 6);
    assert(usable == 48);

    openraid_mapping mapping;
    memset(&mapping, 0, sizeof mapping);
    assert(openraid_geometry_map_lba(geometry, 5, &mapping) == OPENRAID_OK);
    assert(mapping.stripe == 0);
    assert(mapping.data_slot == 2);
    assert(mapping.block_in_stripe == 1);
    uint64_t member_block = 0;
    assert(openraid_geometry_member_block(geometry, &mapping, &member_block) == OPENRAID_OK);
    assert(member_block == 1);

    uint16_t copies[4] = {0};
    size_t count = 0;
    assert(openraid_geometry_data_copies(
               geometry, 0, 0, copies, 4, &count) == OPENRAID_OK);
    assert(count == 1);
    assert(copies[0] == 1);
    assert(openraid_geometry_data_copies(
               geometry, 0, 0, copies, 0, &count) == OPENRAID_ERR_BUFFER_TOO_SMALL);

    openraid_parity_placement placement;
    memset(&placement, 0, sizeof placement);
    assert(openraid_geometry_parity_placement(geometry, 1, &placement) == OPENRAID_OK);
    assert(placement.has_p == 1);
    assert(placement.p_member == 1);
    assert(placement.has_q == 0);

    uint8_t role = 0;
    uint16_t role_slot = 0;
    assert(openraid_geometry_member_role(geometry, 0, 1, &role, &role_slot) == OPENRAID_OK);
    assert(role == OPENRAID_ROLE_DATA);
    assert(role_slot == 0);

    openraid_geometry *invalid = NULL;
    assert(openraid_geometry_init(
               storage.bytes,
               sizeof storage.bytes,
               OPENRAID_LEVEL_RAID5,
               2,
               2,
               &invalid) == OPENRAID_ERR_INVALID_GEOMETRY);
}

static void test_parity_and_recovery(openraid_geometry *geometry) {
    uint8_t d0[8] = {'1', '2', '3', '4', '5', '6', '7', '8'};
    uint8_t d1[8] = {'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'};
    uint8_t d2[8] = {'z', 'z', 'z', 'z', 'z', 'z', 'z', 'z'};
    const uint8_t *blocks[3] = {d0, d1, d2};
    uint8_t p[8] = {0};
    uint8_t q[8] = {0};
    uint8_t expected_p[8];
    for (size_t i = 0; i < 8; i++) {
        expected_p[i] = (uint8_t)(d0[i] ^ d1[i] ^ d2[i]);
    }
    assert(openraid_parity_p(blocks, 3, 8, p) == OPENRAID_OK);
    assert(memcmp(p, expected_p, 8) == 0);
    assert(openraid_parity_q(blocks, 3, 8, q) == OPENRAID_OK);

    uint8_t data_out[24] = {0};
    uint8_t p_out[8] = {0};
    const uint8_t *missing_d0[3] = {NULL, d1, d2};
    assert(openraid_recover_parity_stripe(
               geometry,
               missing_d0,
               p,
               NULL,
               8,
               data_out,
               p_out,
               NULL) == OPENRAID_OK);
    assert(memcmp(data_out, d0, 8) == 0);
    assert(memcmp(p_out, p, 8) == 0);

    uint32_t crc = 0;
    assert(openraid_crc32c((const uint8_t *)"123456789", 9, &crc) == OPENRAID_OK);
    assert(crc == 0xE3069283u);
}

static void test_mirror_recovery(void) {
    geometry_storage storage;
    openraid_geometry *geometry = NULL;
    assert(openraid_geometry_init(
               storage.bytes,
               sizeof storage.bytes,
               OPENRAID_LEVEL_RAID1,
               3,
               1,
               &geometry) == OPENRAID_OK);
    uint8_t data[5] = {'m', 'i', 'r', 'r', '1'};
    const uint8_t *copies[3] = {NULL, data, NULL};
    uint8_t out[5] = {0};
    assert(openraid_recover_mirror_block(geometry, copies, 5, out) == OPENRAID_OK);
    assert(memcmp(out, data, 5) == 0);
    const uint8_t *missing[3] = {NULL, NULL, NULL};
    assert(openraid_recover_mirror_block(
               geometry, missing, 5, out) == OPENRAID_ERR_TOO_MANY_ERASURES);
}

static void test_superblocks(openraid_geometry *geometry) {
    assert(openraid_superblock_storage_size() <= OPENRAID_SUPERBLOCK_STORAGE_BYTES);
    assert(openraid_superblock_storage_alignment() <= OPENRAID_SUPERBLOCK_ALIGNMENT);

    superblock_storage storage;
    openraid_superblock *superblock = NULL;
    const uint8_t array_uuid[16] = {1};
    const uint8_t member_uuid[16] = {2};
    const uint8_t fingerprint[32] = {3};
    assert(openraid_superblock_init(
               storage.bytes,
               sizeof storage.bytes,
               geometry,
               array_uuid,
               member_uuid,
               fingerprint,
               1024,
               7,
               2,
               &superblock) == OPENRAID_OK);
    assert(superblock != NULL);

    uint8_t block[OPENRAID_SUPERBLOCK_SIZE];
    memset(block, 0, sizeof block);
    assert(openraid_superblock_encode(
               superblock, block, sizeof block) == OPENRAID_OK);

    superblock_storage decoded_storage;
    openraid_superblock *decoded = NULL;
    assert(openraid_superblock_decode(
               decoded_storage.bytes,
               sizeof decoded_storage.bytes,
               block,
               sizeof block,
               &decoded) == OPENRAID_OK);
    openraid_superblock_info info;
    memset(&info, 0, sizeof info);
    assert(openraid_superblock_get_info(decoded, &info) == OPENRAID_OK);
    assert(info.generation == 7);
    assert(info.copy_id == 2);
    assert(info.level == OPENRAID_LEVEL_RAID5);
    assert(info.parity_members == 1);
    assert(info.members == 4);
    assert(info.data_members == 3);
    assert(info.stripe_blocks == 2);
    assert(info.member_blocks == 1024);
    assert(info.data_start_block == 16);
    assert(info.data_end_block == 1008);
    assert(memcmp(info.array_uuid, array_uuid, 16) == 0);
    assert(memcmp(info.member_uuid, member_uuid, 16) == 0);
    assert(memcmp(info.device_fingerprint, fingerprint, 32) == 0);

    uint8_t corrupted[OPENRAID_SUPERBLOCK_SIZE];
    memset(corrupted, 0, sizeof corrupted);
    assert(openraid_superblock_decode(
               decoded_storage.bytes,
               sizeof decoded_storage.bytes,
               corrupted,
               sizeof corrupted,
               &decoded) == OPENRAID_ERR_INVALID_METADATA);

    /* Select the newer generation from the two tail copies. */
    superblock_storage copies_storage[4];
    uint8_t copies[4][OPENRAID_SUPERBLOCK_SIZE];
    for (uint16_t copy_id = 0; copy_id < 4; copy_id++) {
        openraid_superblock *copy = NULL;
        uint64_t generation = (copy_id < 2) ? 4 : 5;
        assert(openraid_superblock_init(
                   copies_storage[copy_id].bytes,
                   sizeof copies_storage[copy_id].bytes,
                   geometry,
                   array_uuid,
                   member_uuid,
                   fingerprint,
                   1024,
                   generation,
                   copy_id,
                   &copy) == OPENRAID_OK);
        assert(openraid_superblock_encode(
                   copy, copies[copy_id], sizeof copies[copy_id]) == OPENRAID_OK);
    }
    uint8_t selected[OPENRAID_SUPERBLOCK_SIZE];
    uint8_t valid_mask = 0;
    assert(openraid_select_superblock(
               copies[0],
               copies[1],
               copies[2],
               copies[3],
               selected,
               sizeof selected,
               &valid_mask) == OPENRAID_OK);
    assert(valid_mask == 0x0f);
    openraid_superblock *chosen = NULL;
    assert(openraid_superblock_decode(
               decoded_storage.bytes,
               sizeof decoded_storage.bytes,
               selected,
               sizeof selected,
               &chosen) == OPENRAID_OK);
    assert(openraid_superblock_get_info(chosen, &info) == OPENRAID_OK);
    assert(info.generation == 5);
    assert(info.copy_id == 2);

    assert(openraid_select_superblock(
               copies[0],
               copies[0],
               copies[2],
               copies[3],
               selected,
               sizeof selected,
               &valid_mask) == OPENRAID_ERR_COPY_SET_CONFLICT);
}

int main(void) {
    assert(openraid_abi_version() ==
           ((OPENRAID_ABI_VERSION_MAJOR << 16) | OPENRAID_ABI_VERSION_MINOR));
    assert(strcmp(openraid_status_name(OPENRAID_OK), "ok") == 0);
    assert(strcmp(openraid_status_name(OPENRAID_ERR_INVALID_GEOMETRY),
                  "invalid_geometry") == 0);

    geometry_storage storage;
    openraid_geometry *geometry = NULL;
    assert(openraid_geometry_init(
               storage.bytes,
               sizeof storage.bytes,
               OPENRAID_LEVEL_RAID5,
               4,
               2,
               &geometry) == OPENRAID_OK);

    test_geometry();
    test_parity_and_recovery(geometry);
    test_mirror_recovery();
    test_superblocks(geometry);
    printf("C ABI smoke test passed\n");
    return 0;
}
