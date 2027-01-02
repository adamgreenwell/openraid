#ifndef OPENRAID_ASYNC_CLIENT_H
#define OPENRAID_ASYNC_CLIENT_H

#include <IOKit/IOKitLib.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum OpenRAIDAsyncMode {
    OPENRAID_ASYNC_MODE_NORMAL = 0,
    OPENRAID_ASYNC_MODE_CANCEL = 1,
    OPENRAID_ASYNC_MODE_TIMEOUT = 2,
    OPENRAID_ASYNC_MODE_BUSY = 3,
} OpenRAIDAsyncMode;

typedef struct OpenRAIDAsyncResult {
    kern_return_t callResult;
    kern_return_t secondCallResult;
    kern_return_t cancelResult;
    kern_return_t completionResult;
    uint32_t callbackCount;
    uint32_t secondCallbackCount;
    uint32_t argCount;
    uint64_t args[16];
    uint32_t timedOut;
    uint32_t reserved;
} OpenRAIDAsyncResult;

uint64_t openraid_async_arg(const OpenRAIDAsyncResult *result, uint32_t index);

// Exercises selectors 3 (ReadSectorsAsync) and 4 (CancelRequest).
// mode: normal, cancel (cancelAfterMs after start), timeout (timeoutMs then
// cancel), busy (issue a second async request while the first is pending).
// requestID/lba/blocks/delayMs are passed to selector 3.
kern_return_t openraid_async_read(io_connect_t connection,
                                  OpenRAIDAsyncMode mode,
                                  uint64_t requestID,
                                  uint64_t lba,
                                  uint64_t blocks,
                                  uint64_t delayMs,
                                  uint32_t timeoutMs,
                                  int32_t cancelAfterMs,
                                  OpenRAIDAsyncResult *out);

#ifdef __cplusplus
}
#endif

#endif
