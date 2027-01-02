// Read-only user client for the OpenRAID virtual disk spike.
//
// Selector 0 returns the status/geometry structure defined in
// OpenRAIDUserClientProtocol.h. No member I/O or mutating selector is exposed
// by this Phase 0 client.
#include <DriverKit/IOLib.h>
#include <DriverKit/OSData.h>
#include <string.h>

#include "OpenRAIDUserClient.h"
#include "OpenRAIDUserClientProtocol.h"

kern_return_t IMPL(OpenRAIDUserClient, Start)
{
    return super::Start(provider, SUPERDISPATCH);
}

kern_return_t IMPL(OpenRAIDUserClient, Stop)
{
    return super::Stop(provider, SUPERDISPATCH);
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
