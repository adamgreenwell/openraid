#include "COpenRAIDAsync.h"

#include <CoreFoundation/CoreFoundation.h>
#include <string.h>
#include <unistd.h>

#define OPENRAID_SELECTOR_READ_ASYNC 3u
#define OPENRAID_SELECTOR_CANCEL 4u

typedef struct OpenRAIDAsyncContext {
    kern_return_t callResult;
    kern_return_t completionResult;
    uint32_t callbackCount;
    uint32_t argCount;
    uint64_t args[16];
    volatile int done;
} OpenRAIDAsyncContext;

uint64_t openraid_async_arg(const OpenRAIDAsyncResult *result, uint32_t index)
{
    if (!result || index >= 16) return 0;
    return result->args[index];
}

static void openraid_async_callback(void *refcon, IOReturn result, void **args, uint32_t numArgs)
{
    OpenRAIDAsyncContext *ctx = (OpenRAIDAsyncContext *)refcon;
    if (!ctx) {
        return;
    }
    ctx->completionResult = result;
    ctx->argCount = numArgs;
    for (uint32_t i = 0; i < numArgs && i < 16; i++) {
        ctx->args[i] = (uint64_t)(uintptr_t)args[i];
    }
    ctx->callbackCount++;
    ctx->done = 1;
}

// One notification port for the lifetime of the process: it receives every
// async completion, so its run-loop source must stay installed across calls.
static IONotificationPortRef openraid_notification_port(void)
{
    static IONotificationPortRef port = NULL;
    if (!port) {
        port = IONotificationPortCreate(kIOMainPortDefault);
        if (port) {
            CFRunLoopSourceRef source = IONotificationPortGetRunLoopSource(port);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopDefaultMode);
        }
    }
    return port;
}

static int openraid_wait_for_callback(OpenRAIDAsyncContext *ctx, uint32_t timeoutMs)
{
    CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + ((CFAbsoluteTime)timeoutMs / 1000.0);
    while (!ctx->done) {
        CFAbsoluteTime remaining = deadline - CFAbsoluteTimeGetCurrent();
        if (remaining <= 0.0) {
            return 0;
        }
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, remaining > 0.05 ? 0.05 : remaining, false);
    }
    return 1;
}

static void openraid_drain_runloop(uint32_t ms)
{
    CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + ((CFAbsoluteTime)ms / 1000.0);
    while (CFAbsoluteTimeGetCurrent() < deadline) {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, false);
    }
}

static kern_return_t openraid_issue_async(io_connect_t connection,
                                          mach_port_t wakePort,
                                          OpenRAIDAsyncContext *ctx,
                                          uint64_t requestID,
                                          uint64_t lba,
                                          uint64_t blocks,
                                          uint64_t delayMs)
{
    uint64_t input[4] = { requestID, lba, blocks, delayMs };
    io_async_ref64_t asyncRef = { 0 };
    asyncRef[kIOAsyncCalloutFuncIndex] = (uint64_t)(uintptr_t)&openraid_async_callback;
    asyncRef[kIOAsyncCalloutRefconIndex] = (uint64_t)(uintptr_t)ctx;
    return IOConnectCallAsyncScalarMethod(connection, OPENRAID_SELECTOR_READ_ASYNC,
                                          wakePort, asyncRef, kIOAsyncCalloutCount,
                                          input, 4, NULL, NULL);
}

kern_return_t openraid_async_read(io_connect_t connection,
                                  OpenRAIDAsyncMode mode,
                                  uint64_t requestID,
                                  uint64_t lba,
                                  uint64_t blocks,
                                  uint64_t delayMs,
                                  uint32_t timeoutMs,
                                  int32_t cancelAfterMs,
                                  OpenRAIDAsyncResult *out)
{
    if (!out) {
        return kIOReturnBadArgument;
    }
    memset(out, 0, sizeof(*out));
    out->cancelResult = kIOReturnSuccess;

    IONotificationPortRef port = openraid_notification_port();
    if (!port) {
        return kIOReturnNoMemory;
    }
    mach_port_t wakePort = IONotificationPortGetMachPort(port);

    OpenRAIDAsyncContext ctx;
    memset(&ctx, 0, sizeof(ctx));
    OpenRAIDAsyncContext secondCtx;
    memset(&secondCtx, 0, sizeof(secondCtx));

    kern_return_t result = openraid_issue_async(connection, wakePort, &ctx, requestID, lba, blocks, delayMs);
    out->callResult = result;

    if (result == kIOReturnSuccess && mode == OPENRAID_ASYNC_MODE_BUSY) {
        uint64_t secondInput[4] = { requestID + 1, lba, blocks, delayMs };
        io_async_ref64_t secondRef = { 0 };
        secondRef[kIOAsyncCalloutFuncIndex] = (uint64_t)(uintptr_t)&openraid_async_callback;
        secondRef[kIOAsyncCalloutRefconIndex] = (uint64_t)(uintptr_t)&secondCtx;
        out->secondCallResult = IOConnectCallAsyncScalarMethod(connection, OPENRAID_SELECTOR_READ_ASYNC,
                                                               wakePort, secondRef, kIOAsyncCalloutCount,
                                                               secondInput, 4, NULL, NULL);
        if (out->secondCallResult == kIOReturnSuccess) {
            uint64_t cancelID = requestID + 1;
            IOConnectCallScalarMethod(connection, OPENRAID_SELECTOR_CANCEL, &cancelID, 1, NULL, NULL);
        }
    }

    if (result == kIOReturnSuccess && mode == OPENRAID_ASYNC_MODE_CANCEL) {
        if (cancelAfterMs > 0) {
            usleep((useconds_t)cancelAfterMs * 1000);
        }
        uint64_t cancelID = requestID;
        out->cancelResult = IOConnectCallScalarMethod(connection, OPENRAID_SELECTOR_CANCEL, &cancelID, 1, NULL, NULL);
    }

    uint32_t waitMs = timeoutMs;
    if (mode == OPENRAID_ASYNC_MODE_CANCEL && cancelAfterMs >= 0) {
        waitMs = timeoutMs;
    }
    int completed = result == kIOReturnSuccess ? openraid_wait_for_callback(&ctx, waitMs) : 0;

    if (result == kIOReturnSuccess && !completed && mode == OPENRAID_ASYNC_MODE_TIMEOUT) {
        out->timedOut = 1;
        uint64_t cancelID = requestID;
        out->cancelResult = IOConnectCallScalarMethod(connection, OPENRAID_SELECTOR_CANCEL, &cancelID, 1, NULL, NULL);
        completed = openraid_wait_for_callback(&ctx, 1000);
    }

    // Give a late/duplicate completion a chance to show up so callbackCount
    // can prove exactly-once delivery.
    openraid_drain_runloop(100);

    out->completionResult = ctx.completionResult;
    out->callbackCount = ctx.callbackCount;
    out->secondCallbackCount = secondCtx.callbackCount;
    out->argCount = ctx.argCount;
    memcpy(out->args, ctx.args, sizeof(out->args));

    return result;
}
