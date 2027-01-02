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

#endif /* OPENRAID_USER_CLIENT_PROTOCOL_H */
