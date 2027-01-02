// OpenRAID VirtualDisk — Phase 0 software SCSI controller for macOS 27.3+.
//
// This is an evaluation vehicle, not a storage driver: it serves one 64 MiB
// RAM-backed LUN through SCSIControllerDriverKit's software-controller mode.
// That mode (DriverKit 27.3+) skips DMA mapping, and UserCopyDataBuffer() is
// the only supported way for the dext to reach read/write payload.

#include <os/log.h>
#include <stdint.h>
#include <string.h>

#include <DriverKit/IOBufferMemoryDescriptor.h>
#include <DriverKit/IODispatchQueue.h>
#include <DriverKit/IOKitKeys.h>
#include <DriverKit/IOLib.h>
#include <DriverKit/OSBoolean.h>
#include <DriverKit/OSDictionary.h>
#include <DriverKit/OSNumber.h>
#include <DriverKit/storage/IOStorageControllerCharacteristics.h>
#include <SCSIControllerDriverKit/IOSCSIParallelControllerCharacteristics.h>

#include "OpenRAIDVirtualDisk.h"

#define LOG(fmt, ...) os_log(OS_LOG_DEFAULT, "OpenRAIDVirtualDisk: " fmt, ##__VA_ARGS__)

namespace {

constexpr uint64_t kBlockSize = 512;
constexpr uint64_t kBlockCount = 131072; // 64 MiB
constexpr uint64_t kDiskBytes = kBlockSize * kBlockCount;
constexpr uint64_t kMaxTransfer = 1024 * 1024;
constexpr uint64_t kMaxSegments = 256;

} // namespace

struct OpenRAIDVirtualDisk_IVars {
    IODispatchQueue * targets;
    IODispatchQueue * completions;
    uint8_t * storage;
    uint32_t nextTaskID;
    uint64_t tasks;
    uint64_t reads;
    uint64_t writes;
    uint64_t readBytes;
    uint64_t writeBytes;
    uint64_t lastOpcode;
    uint64_t debugLogged;
    uint64_t zeroWriteLogs;
    uint64_t mismatchLogs;
    uint64_t zeroWrites;
    uint64_t zeroReads;
};

static void set_number(OSDictionary * dict, const char * key, uint64_t value)
{
    OSNumber * number = OSNumber::withNumber(value, 64);
    if (number) {
        dict->setObject(key, number);
        number->release();
    }
}

static void publish_stats(OpenRAIDVirtualDisk * dext, OpenRAIDVirtualDisk_IVars * v)
{
    OSDictionary * stats = OSDictionary::withCapacity(8);
    if (!stats) {
        return;
    }
    set_number(stats, "Tasks", v->tasks);
    set_number(stats, "Reads", v->reads);
    set_number(stats, "Writes", v->writes);
    set_number(stats, "ReadBytes", v->readBytes);
    set_number(stats, "WriteBytes", v->writeBytes);
    set_number(stats, "LastOpcode", v->lastOpcode);
    set_number(stats, "ZeroReads", v->zeroReads);
    set_number(stats, "ZeroWrites", v->zeroWrites);
    dext->SetProperties(stats);
    stats->release();
}

static uint64_t read_be(const uint8_t * bytes, int count)
{
    uint64_t value = 0;
    for (int i = 0; i < count; i++) {
        value = (value << 8) | bytes[i];
    }
    return value;
}

static void write_be(uint8_t * bytes, uint64_t value, int count)
{
    for (int i = count - 1; i >= 0; i--) {
        bytes[i] = static_cast<uint8_t>(value);
        value >>= 8;
    }
}

bool OpenRAIDVirtualDisk::init()
{
    LOG("init");
    if (!super::init()) {
        LOG("super::init failed");
        return false;
    }
    ivars = IONewZero(OpenRAIDVirtualDisk_IVars, 1);
    if (!ivars) {
        LOG("ivars allocation failed");
        return false;
    }
    LOG("init ok");
    return true;
}

void OpenRAIDVirtualDisk::free()
{
    if (ivars) {
        if (ivars->storage) {
            IOFree(ivars->storage, kDiskBytes);
        }
        OSSafeReleaseNULL(ivars->targets);
        OSSafeReleaseNULL(ivars->completions);
        IOSafeDeleteNULL(ivars, OpenRAIDVirtualDisk_IVars, 1);
    }
    super::free();
}

kern_return_t IMPL(OpenRAIDVirtualDisk, Start)
{
    LOG("Start entered");
    // The framework dispatches QUEUENAME(AuxiliaryQueue) methods onto this
    // queue, which must exist before the kernel connection is set up.
    IODispatchQueue * auxiliary = nullptr;
    kern_return_t ret = IODispatchQueue::Create("AuxiliaryQueue", 0, 0, &auxiliary);
    if (ret != kIOReturnSuccess) {
        LOG("AuxiliaryQueue create failed: 0x%x", ret);
        return ret;
    }
    ret = SetDispatchQueue("AuxiliaryQueue", auxiliary);
    auxiliary->release();
    if (ret != kIOReturnSuccess) {
        LOG("AuxiliaryQueue set failed: 0x%x", ret);
        return ret;
    }

    ret = IODispatchQueue::Create("OpenRAIDTargets", 0, 0, &ivars->targets);
    if (ret != kIOReturnSuccess) {
        LOG("target queue create failed: 0x%x", ret);
        return ret;
    }
    ret = IODispatchQueue::Create("OpenRAIDCompletions", 0, 0, &ivars->completions);
    if (ret != kIOReturnSuccess) {
        LOG("completion queue create failed: 0x%x", ret);
        return ret;
    }

    ivars->storage = reinterpret_cast<uint8_t *>(IOMallocZero(kDiskBytes));
    if (!ivars->storage) {
        LOG("storage allocation failed");
        return kIOReturnNoMemory;
    }
    ivars->nextTaskID = 1;
    LOG("starting 64 MiB RAM-backed software SCSI controller");
    kern_return_t started = Start(provider, SUPERDISPATCH);
    LOG("super Start returned 0x%x", started);
    return started;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserInitializeController)
{
    LOG("UserInitializeController entered");
    // Declare a software controller before initialization completes. This is
    // what makes the framework skip DMA mapping for every task.
    OSDictionary * hba = OSDictionary::withCapacity(1);
    if (!hba) {
        return kIOReturnNoMemory;
    }
    kern_return_t ret = hba->setObject(kIOPropertySoftwareIOKey, kOSBooleanTrue)
        ? kIOReturnSuccess
        : kIOReturnNoMemory;
    if (ret == kIOReturnSuccess) {
        ret = UserSetHBAProperties(hba);
    }
    hba->release();
    if (ret != kIOReturnSuccess) {
        LOG("UserSetHBAProperties(software) failed: 0x%x", ret);
        return ret;
    }
    LOG("software controller property set");

    OSDictionary * constraints = OSDictionary::withCapacity(8);
    if (!constraints) {
        return kIOReturnNoMemory;
    }
    // Software I/O gives the dext a contiguous copied buffer, so there is no
    // hardware DMA segment limit. Origin buffers from page-straddling user
    // writes (notably the APFS container superblock) can span several
    // segments; reporting a single segment caused the framework to deliver
    // malformed zero-length WRITE(10) requests on macOS 27.3.
    set_number(constraints, kIOMaximumSegmentCountReadKey, kMaxSegments);
    set_number(constraints, kIOMaximumSegmentCountWriteKey, kMaxSegments);
    set_number(constraints, kIOMaximumSegmentByteCountReadKey, kMaxTransfer);
    set_number(constraints, kIOMaximumSegmentByteCountWriteKey, kMaxTransfer);
    set_number(constraints, kIOMinimumSegmentAlignmentByteCountKey, 4);
    set_number(constraints, kIOMaximumSegmentAddressableBitCountKey, 64);
    set_number(constraints, kIOMinimumHBADataAlignmentMaskKey, UINT64_MAX);
    ret = UserReportHBAConstraints(constraints);
    constraints->release();
    if (ret != kIOReturnSuccess) {
        LOG("UserReportHBAConstraints failed: 0x%x", ret);
        return ret;
    }

    // UserReportHBAConstraints ignores per-command byte limits; report them
    // as controller properties so the kernel caps each request.
    OSDictionary * limits = OSDictionary::withCapacity(2);
    if (limits) {
        set_number(limits, kIOMaximumByteCountReadKey, kMaxTransfer);
        set_number(limits, kIOMaximumByteCountWriteKey, kMaxTransfer);
        SetProperties(limits);
        limits->release();
    }
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserStartController)
{
    // UserCreateTargetForID blocks until the target's probe I/O has been
    // served, and that I/O runs on the Default queue. Calling it from this
    // framework callback would deadlock, so create target 0 asynchronously
    // after the controller start has settled.
    retain();
    ivars->targets->DispatchAsync(^{
        IOSleep(2000);
        OSDictionary * properties = OSDictionary::withCapacity(1);
        if (properties) {
            kern_return_t create = UserCreateTargetForID(0, properties);
            LOG("UserCreateTargetForID(0) returned 0x%x", create);
            properties->release();
        }
        publish_stats(this, ivars);
        release();
    });
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, NewUserClient)
{
    (void)type;
    IOService * client = nullptr;
    kern_return_t result = Create(this, "UserClientProperties", &client);
    if (result != kIOReturnSuccess) {
        return result;
    }
    *userClient = OSDynamicCast(IOUserClient, client);
    if (*userClient) {
        return kIOReturnSuccess;
    }
    client->release();
    return kIOReturnError;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserProcessParallelTask)
{
    const uint8_t * cdb = parallelRequest.fCommandDescriptorBlock;
    const uint64_t requested = parallelRequest.fRequestedTransferCount;

    IOBufferMemoryDescriptor * buffer = nullptr;
    uint8_t * data = nullptr;
    uint64_t dataLength = 0;
    const bool needsData = requested > 0 && parallelRequest.fTransferDirection != 0;
    if (needsData) {
        kern_return_t ret = UserCopyDataBuffer(parallelRequest.fTargetID,
                                               parallelRequest.fControllerTaskIdentifier,
                                               &buffer);
        if (ret != kIOReturnSuccess || !buffer) {
            if (buffer) {
                buffer->release();
            }
            *response = kSCSIServiceResponse_SERVICE_DELIVERY_OR_TARGET_FAILURE;
            return ret != kIOReturnSuccess ? ret : kIOReturnNoMemory;
        }
        IOAddressSegment range = {};
        buffer->GetAddressRange(&range);
        data = reinterpret_cast<uint8_t *>(range.address);
        dataLength = range.length < requested ? range.length : requested;
    }

    SCSIUserParallelResponse reply = {};
    reply.version = kScsiUserParallelTaskResponseCurrentVersion1;
    reply.fTargetID = parallelRequest.fTargetID;
    reply.fControllerTaskIdentifier = parallelRequest.fControllerTaskIdentifier;
    reply.fServiceResponse = kSCSIServiceResponse_TASK_COMPLETE;
    reply.fCompletionStatus = kSCSITaskStatus_GOOD;

    uint8_t out[64] = {};
    uint64_t outLength = 0;

    if (ivars->debugLogged < 2000) {
        ivars->debugLogged++;
        LOG("TASK n=%llu op=0x%02x size=%u dir=%u req=%llu dataLen=%llu iovm=0x%llx cdb=%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x",
            ivars->tasks, cdb[0], parallelRequest.fCommandSize, parallelRequest.fTransferDirection,
            requested, dataLength, parallelRequest.fBufferIOVMAddr,
            cdb[0], cdb[1], cdb[2], cdb[3], cdb[4], cdb[5], cdb[6], cdb[7], cdb[8], cdb[9], cdb[10], cdb[11]);
    }

    {
        uint64_t cdbBytes = 0;
        bool isReadWrite = true;
        if (cdb[0] == 0x28 || cdb[0] == 0x2A) {
            cdbBytes = read_be(cdb + 7, 2) * kBlockSize;
        } else if (cdb[0] == 0x88 || cdb[0] == 0x8A) {
            cdbBytes = read_be(cdb + 10, 4) * kBlockSize;
        } else {
            isReadWrite = false;
        }
        if (isReadWrite && cdbBytes != requested && ivars->mismatchLogs < 6) {
            ivars->mismatchLogs++;
            LOG("MISMATCH op=0x%02x size=%u dir=%u req=%llu cdbBytes=%llu cdb=%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x",
                cdb[0], parallelRequest.fCommandSize, parallelRequest.fTransferDirection, requested, cdbBytes,
                cdb[0], cdb[1], cdb[2], cdb[3], cdb[4], cdb[5], cdb[6], cdb[7], cdb[8], cdb[9], cdb[10], cdb[11]);
        }
    }

    auto illegal_request = [&](uint8_t additional_sense_code) {
        reply.fCompletionStatus = kSCSITaskStatus_CHECK_CONDITION;
        reply.fSenseLength = 18;
        reply.fSenseBuffer[0] = 0x70;
        reply.fSenseBuffer[2] = 0x05; // ILLEGAL REQUEST
        reply.fSenseBuffer[7] = 10;
        reply.fSenseBuffer[12] = additional_sense_code;
    };

    auto read_write = [&](uint64_t lba, uint64_t blocks, bool isWrite) {
        if (lba > kBlockCount || blocks > kBlockCount - lba) {
            illegal_request(0x21); // logical block address out of range
            return;
        }
        const uint64_t length = blocks * kBlockSize;
        if (length > dataLength) {
            illegal_request(0x21);
            return;
        }
        const uint64_t offset = lba * kBlockSize;
        if (isWrite) {
            if (blocks == 0) {
                ivars->zeroWrites++;
            }
            if (blocks == 0 && ivars->zeroWriteLogs < 6) {
                ivars->zeroWriteLogs++;
                LOG("ZEROWRITE taskid=%llu req=%llu size=%u dir=%u dataLen=%llu cdb=%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x%02x lba10=%llu blocks10=%llu",
                    parallelRequest.fControllerTaskIdentifier, requested, parallelRequest.fCommandSize, parallelRequest.fTransferDirection, dataLength,
                    cdb[0], cdb[1], cdb[2], cdb[3], cdb[4], cdb[5], cdb[6], cdb[7], cdb[8], cdb[9], cdb[10], cdb[11],
                    read_be(cdb + 2, 4), read_be(cdb + 7, 2));
            }
            memcpy(ivars->storage + offset, data, length);
            ivars->writes++;
            ivars->writeBytes += length;
            if (ivars->writes <= 12) {
                LOG("WRITE lba=%llu blocks=%llu bytes=%llu ok", lba, blocks, length);
            }
        } else {
            if (blocks == 0) {
                ivars->zeroReads++;
            }
            memcpy(data, ivars->storage + offset, length);
            ivars->reads++;
            ivars->readBytes += length;
        }
        reply.fBytesTransferred = length;
    };

    switch (cdb[0]) {
    case 0x00: // TEST UNIT READY
    case 0x1B: // START STOP UNIT
    case 0x1E: // PREVENT ALLOW MEDIUM REMOVAL
    case 0x35: // SYNCHRONIZE CACHE(10)
    case 0x91: // SYNCHRONIZE CACHE(16)
    case 0x2F: // VERIFY(10), treated as a no-op for the RAM disk
        break;
    case 0x03: // REQUEST SENSE
        outLength = 18;
        out[0] = 0x70;
        break;
    case 0x12: // INQUIRY
        if (cdb[1] & 1) {
            illegal_request(0x24); // no VPD pages
            break;
        }
        out[2] = 0x06; // SPC-4
        out[3] = 0x02;
        out[4] = 31;   // additional length
        out[7] = 0x02;
        memcpy(out + 8, "OPENRAID", 8);
        memcpy(out + 16, "Virtual Disk    ", 16);
        memcpy(out + 32, "0001", 4);
        outLength = 36;
        break;
    case 0x25: // READ CAPACITY(10)
        write_be(out, kBlockCount - 1, 4);
        write_be(out + 4, kBlockSize, 4);
        outLength = 8;
        break;
    case 0x9E: // SERVICE ACTION IN(16)
        if ((cdb[1] & 0x1F) != 0x10) {
            illegal_request(0x24);
            break;
        }
        write_be(out, kBlockCount - 1, 8);
        write_be(out + 8, kBlockSize, 4);
        outLength = 32;
        break;
    case 0x1A: // MODE SENSE(6)
        out[0] = 3;
        outLength = 4;
        break;
    case 0x5A: // MODE SENSE(10)
        out[1] = 6;
        outLength = 8;
        break;
    case 0xA0: // REPORT LUNS
        out[3] = 8;
        outLength = 16; // LUN 0 is all zeros
        break;
    case 0x28: // READ(10)
        read_write(read_be(cdb + 2, 4), read_be(cdb + 7, 2), false);
        break;
    case 0x88: // READ(16)
        read_write(read_be(cdb + 2, 8), read_be(cdb + 10, 4), false);
        break;
    case 0x2A: // WRITE(10)
        read_write(read_be(cdb + 2, 4), read_be(cdb + 7, 2), true);
        break;
    case 0x8A: // WRITE(16)
        read_write(read_be(cdb + 2, 8), read_be(cdb + 10, 4), true);
        break;
    default:
        illegal_request(0x20); // invalid command operation code
        break;
    }

    if (outLength > 0 && data) {
        const uint64_t count = outLength < dataLength ? outLength : dataLength;
        memcpy(data, out, count);
        reply.fBytesTransferred = count;
    }

    ivars->tasks++;
    ivars->lastOpcode = cdb[0];

    SCSIUserParallelResponse * heapReply = IONew(SCSIUserParallelResponse, 1);
    if (!heapReply) {
        if (buffer) {
            buffer->release();
        }
        *response = kSCSIServiceResponse_SERVICE_DELIVERY_OR_TARGET_FAILURE;
        return kIOReturnNoMemory;
    }
    *heapReply = reply;

    // The framework releases the data buffer only after the completion
    // callback has run. Complete on a separate queue so this method returns
    // promptly and target creation (which waits for probe I/O) cannot block.
    completion->retain();
    retain();
    ivars->completions->DispatchAsync(^{
        // UserCopyDataBuffer ownership transfers to the dext and must be
        // released no later than the point at which the completion callback
        // is invoked. All copy-in/copy-out work is already finished here.
        if (buffer) {
            buffer->release();
        }
        ParallelTaskCompletion(completion, *heapReply);
        publish_stats(this, ivars);
        IODelete(heapReply, SCSIUserParallelResponse, 1);
        completion->release();
        release();
    });
    *response = kSCSIServiceResponse_Request_In_Process;
    return kIOReturnSuccess;
}

void IMPL(OpenRAIDVirtualDisk, ParallelTaskCompletion)
{
    (void)action;
    (void)response;
}

void IMPL(OpenRAIDVirtualDisk, BundledParallelTaskCompletion)
{
    (void)action;
    (void)parallelResponseSlotIndices;
    (void)parallelResponseSlotIndicesCount;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserReportHBAHighestLogicalUnitNumber)
{
    *value = 0;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserDoesHBASupportSCSIParallelFeature)
{
    (void)theValue;
    *result = false;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserInitializeTargetForID)
{
    (void)targetID;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserDoesHBAPerformAutoSense)
{
    *result = true;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserDoesHBASupportMultiPathing)
{
    *result = false;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserReportInitiatorIdentifier)
{
    *id = 7;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserReportHighestSupportedDeviceID)
{
    *id = 15;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserReportMaximumTaskCount)
{
    *count = 16;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserDoesHBAPerformDeviceManagement)
{
    *result = true;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserGetDMASpecification)
{
    *maxTransferSize = kMaxTransfer;
    *alignment = 4;
    *numAddressBits = 64;
    *segmentType = kDMAOutputSegmentHost64;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserMapHBAData)
{
    *uniqueTaskID = ivars->nextTaskID++;
    return kIOReturnSuccess;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserMapBundledParallelTaskCommandAndResponseBuffers)
{
    (void)parallelCommandIOMemoryDescriptor;
    (void)parallelResponseIOMemoryDescriptor;
    return kIOReturnUnsupported;
}

void IMPL(OpenRAIDVirtualDisk, UserProcessBundledParallelTasks)
{
    (void)parallelRequestSlotIndices;
    (void)parallelRequestSlotIndicesCount;
    (void)completion;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserAbortTaskRequest)
{
    (void)theT;
    (void)theL;
    (void)theQ;
    *response = 0;
    return kIOReturnUnsupported;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserAbortTaskSetRequest)
{
    (void)theT;
    (void)theL;
    *response = 0;
    return kIOReturnUnsupported;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserClearACARequest)
{
    (void)theT;
    (void)theL;
    *response = 0;
    return kIOReturnUnsupported;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserClearTaskSetRequest)
{
    (void)theT;
    (void)theL;
    *response = 0;
    return kIOReturnUnsupported;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserLogicalUnitResetRequest)
{
    (void)theT;
    (void)theL;
    *response = 0;
    return kIOReturnUnsupported;
}

kern_return_t IMPL(OpenRAIDVirtualDisk, UserTargetResetRequest)
{
    (void)theT;
    *response = 0;
    return kIOReturnUnsupported;
}
