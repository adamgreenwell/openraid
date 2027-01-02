// Read-only user client for the OpenRAID virtual disk spike.
//
// Selector 0 returns the status/geometry structure defined in
// OpenRAIDUserClientProtocol.h. No member I/O or mutating selector is exposed
// by this Phase 0 client.
#include <DriverKit/IOLib.h>
#include <DriverKit/IOTimerDispatchSource.h>
#include <DriverKit/OSData.h>
#include <string.h>
#include <time.h>

#include "OpenRAIDUserClient.h"
#include "OpenRAIDUserClientProtocol.h"

struct OpenRAIDUserClient_IVars {
    IODispatchQueue * queue;
    IOTimerDispatchSource * timer;
    OSAction * timerAction;
    OSAction * pendingAction;
    uint64_t pendingRequestID;
    uint64_t pendingLBA;
    uint64_t pendingBlocks;
    uint64_t pendingDeadline;
    bool pendingActive;
};

bool OpenRAIDUserClient::init()
{
    if (!super::init()) {
        return false;
    }
    ivars = IONewZero(OpenRAIDUserClient_IVars, 1);
    return ivars != nullptr;
}

void OpenRAIDUserClient::free()
{
    if (ivars) {
        OSSafeReleaseNULL(ivars->pendingAction);
        OSSafeReleaseNULL(ivars->timerAction);
        OSSafeReleaseNULL(ivars->timer);
        OSSafeReleaseNULL(ivars->queue);
        IOSafeDeleteNULL(ivars, OpenRAIDUserClient_IVars, 1);
    }
    super::free();
}

kern_return_t IMPL(OpenRAIDUserClient, Start)
{
    kern_return_t result = super::Start(provider, SUPERDISPATCH);
    if (result != kIOReturnSuccess) {
        return result;
    }
    result = CopyDispatchQueue(kIOServiceDefaultQueueName, &ivars->queue);
    if (result == kIOReturnSuccess) {
        result = IOTimerDispatchSource::Create(ivars->queue, &ivars->timer);
    }
    if (result == kIOReturnSuccess) {
        result = CreateActionReadTimerFired(0, &ivars->timerAction);
    }
    if (result == kIOReturnSuccess) {
        result = ivars->timer->SetHandler(ivars->timerAction);
    }
    return result;
}

kern_return_t IMPL(OpenRAIDUserClient, Stop)
{
    if (ivars->pendingActive) {
        OSAction * action = ivars->pendingAction;
        ivars->pendingAction = nullptr;
        ivars->pendingActive = false;
        if (action) {
            uint64_t data[16] = {};
            data[0] = ivars->pendingRequestID;
            data[1] = (uint64_t)kIOReturnAborted;
            AsyncCompletion(action, kIOReturnAborted, data, 16);
            action->release();
        }
    }
    if (ivars->timer) {
        // Cancel() is asynchronous: its callout still dereferences the timer's
        // ivars. Detach the timer from our ivars and hold its Create reference
        // until the cancel handler runs; releasing it earlier crashes the dext
        // on client close.
        IOTimerDispatchSource * timer = ivars->timer;
        ivars->timer = nullptr;
        const kern_return_t cancelResult = timer->Cancel(^{
            timer->release();
        });
        if (cancelResult != kIOReturnSuccess) {
            timer->release();
        }
    }
    return super::Stop(provider, SUPERDISPATCH);
}

void IMPL(OpenRAIDUserClient, ReadTimerFired)
{
    if (!ivars->pendingActive) {
        return;
    }
    const uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    if (now < ivars->pendingDeadline) {
        // A stale wake from a cancelled request can be delivered after the
        // next request has armed a later deadline. Keep the new request
        // pending and re-arm instead of completing it early.
        ivars->timer->WakeAtTime(kIOTimerClockUptimeRaw, ivars->pendingDeadline, 0);
        return;
    }
    OSAction * pending = ivars->pendingAction;
    const uint64_t requestID = ivars->pendingRequestID;
    const uint64_t lba = ivars->pendingLBA;
    const uint64_t blocks = ivars->pendingBlocks;
    ivars->pendingAction = nullptr;
    ivars->pendingActive = false;
    if (!pending) {
        return;
    }
    uint64_t data[16] = {};
    data[0] = requestID;
    data[1] = (uint64_t)kIOReturnSuccess;
    data[2] = lba;
    data[3] = blocks;
    const uint64_t total = blocks * 512ull;
    const uint64_t payload = total < kOpenRAIDUserClientAsyncMaxPayloadBytes ? total : kOpenRAIDUserClientAsyncMaxPayloadBytes;
    data[4] = payload;
    static_assert(kOpenRAIDUserClientAsyncMaxPayloadBytes <=
                  (16u - kOpenRAIDUserClientAsyncHeaderWords) * sizeof(uint64_t),
                  "async payload must fit in the trailing completion words");
    uint8_t * out = reinterpret_cast<uint8_t *>(&data[5]);
    const uint64_t base = lba * 512ull;
    for (uint64_t i = 0; i < payload; i++) {
        out[i] = (uint8_t)(((base + i) * 13ull + 7ull) & 0xFFull);
    }
    AsyncCompletion(pending, kIOReturnSuccess, data, 16);
    pending->release();
}

kern_return_t OpenRAIDUserClient::ExternalMethod(
    uint64_t selector,
    IOUserClientMethodArguments * arguments,
    const IOUserClientMethodDispatch * dispatch,
    OSObject * target,
    void * reference)
{
    (void)dispatch;
    (void)target;
    (void)reference;

    if (!arguments) {
        return kIOReturnBadArgument;
    }
    if (selector == kOpenRAIDUserClientSelectorReadSector) {
        if (!arguments->scalarInput || arguments->scalarInputCount < 2) {
            return kIOReturnBadArgument;
        }
        const uint64_t lba = arguments->scalarInput[0];
        const uint64_t blocks = arguments->scalarInput[1];
        const uint64_t totalBlocks = 64ull * 1024ull * 1024ull / 512ull;
        if (blocks == 0 || blocks > kOpenRAIDUserClientMaxReadBlocks ||
            lba >= totalBlocks || blocks > totalBlocks - lba) {
            return kIOReturnBadArgument;
        }
        const uint64_t byteCount = blocks * 512ull;
        if (arguments->structureOutputMaximumSize < byteCount) {
            return kIOReturnBadArgument;
        }
        uint8_t out[kOpenRAIDUserClientMaxReadBlocks * 512u];
        const uint64_t base = lba * 512ull;
        for (uint64_t i = 0; i < byteCount; i++) {
            out[i] = (uint8_t)(((base + i) * 13ull + 7ull) & 0xFFull);
        }
        arguments->structureOutput = OSData::withBytes(out, (size_t)byteCount);
        if (!arguments->structureOutput) {
            return kIOReturnNoMemory;
        }
        return kIOReturnSuccess;
    }
    if (selector == kOpenRAIDUserClientSelectorReadSectorsAsync) {
        if (!arguments->completion || !arguments->scalarInput || arguments->scalarInputCount < 4) {
            return kIOReturnBadArgument;
        }
        const uint64_t requestID = arguments->scalarInput[0];
        const uint64_t lba = arguments->scalarInput[1];
        const uint64_t blocks = arguments->scalarInput[2];
        const uint64_t delayMs = arguments->scalarInput[3];
        const uint64_t totalBlocks = 64ull * 1024ull * 1024ull / 512ull;
        if (blocks == 0 || blocks > kOpenRAIDUserClientMaxReadBlocks ||
            lba >= totalBlocks || blocks > totalBlocks - lba ||
            delayMs > kOpenRAIDUserClientMaxAsyncDelayMs) {
            return kIOReturnBadArgument;
        }
        if (!ivars->timer || ivars->pendingActive) {
            return kIOReturnBusy;
        }
        ivars->pendingRequestID = requestID;
        ivars->pendingLBA = lba;
        ivars->pendingBlocks = blocks;
        arguments->completion->retain();
        ivars->pendingAction = arguments->completion;
        ivars->pendingActive = true;
        const uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
        const uint64_t deadline = now + delayMs * 1000000ull;
        ivars->pendingDeadline = deadline;
        const kern_return_t result = ivars->timer->WakeAtTime(kIOTimerClockUptimeRaw, deadline, 0);
        if (result != kIOReturnSuccess) {
            OSSafeReleaseNULL(ivars->pendingAction);
            ivars->pendingActive = false;
            return result;
        }
        return kIOReturnSuccess;
    }
    if (selector == kOpenRAIDUserClientSelectorCancelRequest) {
        if (!arguments->scalarInput || arguments->scalarInputCount < 1) {
            return kIOReturnBadArgument;
        }
        const uint64_t requestID = arguments->scalarInput[0];
        if (!ivars->pendingActive || ivars->pendingRequestID != requestID) {
            return kIOReturnNotFound;
        }
        OSAction * action = ivars->pendingAction;
        ivars->pendingAction = nullptr;
        ivars->pendingActive = false;
        // Do not Cancel() the timer source: cancellation permanently disables
        // it. Clearing pending state makes any still-queued wake a no-op, and
        // the next ReadSectorsAsync replaces the scheduled deadline.
        if (!action) {
            return kIOReturnNotFound;
        }
        uint64_t data[16] = {};
        data[0] = requestID;
        data[1] = (uint64_t)kIOReturnAborted;
        AsyncCompletion(action, kIOReturnAborted, data, 16);
        action->release();
        return kIOReturnSuccess;
    }
    if (selector == kOpenRAIDUserClientSelectorGetTargetConfig) {
        if (arguments->structureOutputMaximumSize < sizeof(OpenRAIDUserClientTargetConfig)) {
            return kIOReturnBadArgument;
        }
        OpenRAIDUserClientTargetConfig config = {};
        config.targetID = 0;
        config.lun = 0;
        config.targetCount = 1;
        config.lunCount = 1;
        config.capacityBytes = 64ull * 1024ull * 1024ull;
        config.blockSize = 512;
        config.flags = kOpenRAIDUserClientFlagReadOnly;
        arguments->structureOutput = OSData::withBytes(&config, sizeof(config));
        if (!arguments->structureOutput) {
            return kIOReturnNoMemory;
        }
        return kIOReturnSuccess;
    }
    if (selector != kOpenRAIDUserClientSelectorGetStatus) {
        return kIOReturnUnsupported;
    }
    if (arguments->structureOutputMaximumSize < sizeof(OpenRAIDUserClientStatus)) {
        return kIOReturnBadArgument;
    }

    OpenRAIDUserClientStatus status = {};
    status.version = kOpenRAIDUserClientStatusVersion;
    status.capacityBytes = 64ull * 1024ull * 1024ull;
    status.blockSize = 512;
    status.blockCount = status.capacityBytes / status.blockSize;
    status.flags = kOpenRAIDUserClientFlagReadOnly;

    arguments->structureOutput = OSData::withBytes(&status, sizeof(status));
    if (!arguments->structureOutput) {
        return kIOReturnNoMemory;
    }
    return kIOReturnSuccess;
}
