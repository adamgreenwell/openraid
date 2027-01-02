// Read-only user client for the OpenRAID virtual disk spike.
//
// Selector 0 returns the status/geometry structure defined in
// OpenRAIDUserClientProtocol.h. No member I/O or mutating selector is exposed
// by this Phase 0 client.
#include <DriverKit/IOLib.h>
#include <DriverKit/OSData.h>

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
