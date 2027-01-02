/*
 * Read-only user-client protocol shared by the OpenRAID dext and helper.
 * Selector 0 returns an OpenRAIDUserClientStatus structure through
 * IOConnectCallStructMethod.
 */
#ifndef OPENRAID_USER_CLIENT_PROTOCOL_H
#define OPENRAID_USER_CLIENT_PROTOCOL_H

#include <stdint.h>

#define kOpenRAIDUserClientSelectorGetStatus 0u
#define kOpenRAIDUserClientSelectorReadSector 1u
#define kOpenRAIDUserClientSelectorGetTargetConfig 2u
#define kOpenRAIDUserClientSelectorReadSectorsAsync 3u
#define kOpenRAIDUserClientSelectorCancelRequest 4u
/*
 * Async completion data is a 16-word array:
 *   [0] requestID, [1] status, [2] lba, [3] blocks, [4] payload length,
 *   [5..15] payload bytes (11 words = 88 bytes).
 * Keep the payload bound at 88 bytes so the payload never runs past word 15.
 */
#define kOpenRAIDUserClientAsyncHeaderWords 5u
#define kOpenRAIDUserClientAsyncMaxPayloadBytes 88u
#define kOpenRAIDUserClientMaxAsyncDelayMs 10000u
#define kOpenRAIDUserClientMaxReadBlocks 8u
#define kOpenRAIDUserClientStatusVersion 1u
#define kOpenRAIDUserClientFlagReadOnly 0x1u

typedef struct OpenRAIDUserClientStatus {
    uint64_t version;
    uint64_t capacityBytes;
    uint64_t blockSize;
    uint64_t blockCount;
    uint32_t flags;
    uint32_t reserved;
} OpenRAIDUserClientStatus;

typedef struct OpenRAIDUserClientTargetConfig {
    uint64_t targetID;
    uint64_t lun;
    uint64_t targetCount;
    uint64_t lunCount;
    uint64_t capacityBytes;
    uint64_t blockSize;
    uint32_t flags;
    uint32_t reserved;
} OpenRAIDUserClientTargetConfig;

#endif /* OPENRAID_USER_CLIENT_PROTOCOL_H */
